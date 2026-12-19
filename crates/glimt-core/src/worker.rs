//! Background threads of one open document (decision D-011).
//!
//! * The *document thread* owns the engine's document, which is not `Send`.
//!   It opens the file, interprets pages and reads page sizes.
//! * A few *render threads* rasterise interpreted pages, one tile each.
//!
//! The UI never blocks. Each frame it states everything it wants, most
//! urgent first ([`DocumentWorker::want`]); jobs it no longer wants are
//! cancelled, also while they run. Results arrive as [`Event`]s.
//!
//! Every engine call runs inside `catch_unwind`, so a Rust panic costs one
//! page. (A segfault in the engine's C code cannot be caught.)

use crate::cancel::CancelToken;
use crate::engine::{
    EngineError, PageSize, PdfDocument, PdfEngine, PixelRect, PreparedPage, RgbaImage, Source,
};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// PDF object trees can nest deeply and MuPDF recurses in C; the default
/// 2 MiB thread stack is smaller than the main thread's.
const STACK_SIZE: usize = 8 * 1024 * 1024;
/// More threads do not make light pages faster (they compete for MuPDF's
/// glyph cache) but cost memory on heavy ones. See D-011.
const MAX_RENDER_THREADS: usize = 4;
/// Interpreted pages kept beyond the wanted ones.
const SPARE_PAGES: usize = 8;
/// Page sizes read between checks for more urgent work.
const SIZE_BATCH: usize = 64;

/// One piece of a page at one scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderJob {
    pub page: usize,
    /// `f32::to_bits` of the scale, so that jobs can be compared.
    scale: u32,
    pub area: PixelRect,
}

impl RenderJob {
    pub fn new(page: usize, scale: f32, area: PixelRect) -> Self {
        Self {
            page,
            scale: scale.to_bits(),
            area,
        }
    }

    pub fn scale(&self) -> f32 {
        f32::from_bits(self.scale)
    }
}

/// Progress reported to the UI.
#[derive(Debug)]
pub enum Event {
    /// Waiting for [`DocumentWorker::submit_password`]. `retry` is true when
    /// the previous password was wrong.
    NeedsPassword { retry: bool },
    /// The document is open. Until [`Event::Sizes`] says otherwise, assume
    /// that every page is as large as the first.
    Opened {
        page_count: usize,
        first_size: PageSize,
        took: Duration,
    },
    /// Sizes of the pages from `first` on.
    Sizes { first: usize, sizes: Vec<PageSize> },
    /// A wanted job is done.
    Rendered {
        job: RenderJob,
        image: RgbaImage,
        took: Duration,
    },
    /// A page cannot be shown; the document stays usable.
    PageFailed { page: usize, error: EngineError },
    /// The document could not be opened. Terminal.
    Failed(EngineError),
}

enum Prepared {
    Ready(Arc<dyn PreparedPage>),
    Failed,
}

struct Running {
    id: u64,
    job: RenderJob,
    cancel: CancelToken,
}

#[derive(Default)]
struct State {
    closed: bool,
    password: Option<String>,
    /// Jobs not started, most urgent first.
    wanted: Vec<RenderJob>,
    running: Vec<Running>,
    next_id: u64,
    /// Finished, but the UI has not seen the result yet.
    undelivered: HashSet<RenderJob>,
    preparing: Option<(usize, CancelToken)>,
    pages: HashMap<usize, Prepared>,
    /// Ready pages, least recently wanted first.
    recent: Vec<usize>,
}

impl State {
    fn close(&mut self) {
        self.closed = true;
        self.wanted.clear();
        for running in &self.running {
            running.cancel.cancel();
        }
        if let Some((_, cancel)) = &self.preparing {
            cancel.cancel();
        }
    }

    fn is_wanted(&self, page: usize) -> bool {
        self.wanted.iter().any(|j| j.page == page)
            || self.running.iter().any(|r| r.job.page == page)
    }

    /// Drops interpreted pages that have not been wanted for a while.
    fn evict(&mut self) {
        let mut spare = self.recent.len().saturating_sub(SPARE_PAGES);
        let mut i = 0;
        while spare > 0 && i < self.recent.len() {
            let page = self.recent[i];
            if self.is_wanted(page) {
                i += 1;
            } else {
                self.recent.remove(i);
                self.pages.remove(&page);
                spare -= 1;
            }
        }
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    document_work: Condvar,
    render_work: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn wait<'a>(condition: &Condvar, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
    condition
        .wait(state)
        .unwrap_or_else(PoisonError::into_inner)
}

/// Sends events and wakes the UI.
#[derive(Clone)]
struct Emitter {
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Emitter {
    fn emit(&self, event: Event) {
        // A send error means that the UI dropped the document.
        if self.events.send(event).is_ok() {
            (self.wake)();
        }
    }
}

/// Handle to a document's threads. Dropping it cancels their work; they end
/// on their own.
pub struct DocumentWorker {
    shared: Arc<Shared>,
    events: Receiver<Event>,
}

impl Drop for DocumentWorker {
    fn drop(&mut self) {
        self.shared.lock().close();
        self.shared.document_work.notify_all();
        self.shared.render_work.notify_all();
    }
}

impl DocumentWorker {
    /// Starts opening `path`. `wake` is called after each event is queued.
    pub fn spawn<E>(
        engine: E,
        path: PathBuf,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self>
    where
        E: PdfEngine + Send + 'static,
    {
        let shared = Arc::new(Shared::default());
        let (tx, events) = channel();
        let emitter = Emitter {
            events: tx,
            wake: Arc::new(wake),
        };
        let for_thread = shared.clone();
        thread("glimt-document", move || {
            document_thread(&engine, &path, &for_thread, &emitter);
        })?;
        Ok(Self { shared, events })
    }

    /// Answers [`Event::NeedsPassword`].
    pub fn submit_password(&self, password: String) {
        self.shared.lock().password = Some(password);
        self.shared.document_work.notify_all();
    }

    /// Replaces everything wanted so far with `jobs`, most urgent first.
    /// Jobs that are running or done but not yet received are not repeated.
    pub fn want(&self, jobs: Vec<RenderJob>) {
        let mut state = self.shared.lock();
        let keep: HashSet<RenderJob> = jobs.iter().copied().collect();
        for running in &state.running {
            if !keep.contains(&running.job) {
                running.cancel.cancel();
            }
        }
        if let Some((page, cancel)) = &state.preparing {
            if !jobs.iter().any(|j| j.page == *page) {
                cancel.cancel();
            }
        }
        let mut seen = HashSet::new();
        for job in &jobs {
            if seen.insert(job.page) {
                if let Some(i) = state.recent.iter().position(|p| *p == job.page) {
                    let page = state.recent.remove(i);
                    state.recent.push(page);
                }
            }
        }
        state.wanted = jobs;
        let State {
            wanted,
            running,
            undelivered,
            ..
        } = &mut *state;
        wanted.retain(|job| {
            !undelivered.contains(job)
                && !running
                    .iter()
                    .any(|r| r.job == *job && !r.cancel.is_cancelled())
        });
        let work = !state.wanted.is_empty();
        drop(state);
        if work {
            self.shared.document_work.notify_all();
            self.shared.render_work.notify_all();
        }
    }

    /// The next event, if any. Never blocks.
    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok().map(|e| self.received(e))
    }

    /// Waits for the next event (tests and tools, not the UI thread).
    pub fn wait_event(&self, timeout: Duration) -> Option<Event> {
        let event = self.events.recv_timeout(timeout).ok();
        event.map(|e| self.received(e))
    }

    fn received(&self, event: Event) -> Event {
        if let Event::Rendered { job, .. } = &event {
            self.shared.lock().undelivered.remove(job);
        }
        event
    }
}

fn thread(name: &str, body: impl FnOnce() + Send + 'static) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(name.into())
        .stack_size(STACK_SIZE)
        .spawn(body)
}

fn document_thread<E: PdfEngine>(engine: &E, path: &Path, shared: &Arc<Shared>, out: &Emitter) {
    let Some((doc, page_count, first_size)) = open(engine, path, shared, out) else {
        return;
    };
    let count = std::thread::available_parallelism()
        .map_or(2, |n| n.get().saturating_sub(1))
        .clamp(1, MAX_RENDER_THREADS);
    let mut render_threads = Vec::new();
    for _ in 0..count {
        let (shared, out) = (shared.clone(), out.clone());
        match thread("glimt-render", move || render_thread(&shared, &out)) {
            Ok(handle) => render_threads.push(handle),
            Err(e) => eprintln!("glimt: could not start render thread: {e}"),
        }
    }
    if render_threads.is_empty() {
        let message = "no render threads".into();
        return out.emit(Event::Failed(EngineError::Panicked(message)));
    }

    serve(&doc, page_count, first_size, shared, out);

    // Interpreted pages may refer to the document, so it goes last.
    for handle in render_threads {
        let _ = handle.join();
    }
    shared.lock().pages.clear();
}

/// Opens the document, asking for a password as many times as it takes.
fn open<E: PdfEngine>(
    engine: &E,
    path: &Path,
    shared: &Shared,
    out: &Emitter,
) -> Option<(E::Document, usize, PageSize)> {
    let mut password: Option<String> = None;
    loop {
        let t = Instant::now();
        let opened = guarded(|| {
            let doc = engine.open(Source::Path(path), password.as_deref())?;
            match doc.page_count()? {
                0 => Err(EngineError::Open("document has no pages".into())),
                pages => Ok((doc, pages)),
            }
        });
        let retry = match opened {
            Ok((doc, page_count)) => {
                // A bad first page is reported when it is prepared.
                let first_size = guarded(|| doc.page_size(0))
                    .ok()
                    .filter(|s| plausible(*s))
                    .unwrap_or(PageSize::A4);
                out.emit(Event::Opened {
                    page_count,
                    first_size,
                    took: t.elapsed(),
                });
                return Some((doc, page_count, first_size));
            }
            Err(EngineError::NeedsPassword) => false,
            Err(EngineError::WrongPassword) => true,
            Err(e) => {
                out.emit(Event::Failed(e));
                return None;
            }
        };
        out.emit(Event::NeedsPassword { retry });
        let mut state = shared.lock();
        password = loop {
            if state.closed {
                return None;
            }
            match state.password.take() {
                Some(p) => break Some(p),
                None => state = wait(&shared.document_work, state),
            }
        };
    }
}

fn plausible(size: PageSize) -> bool {
    let ok = |v: f32| v.is_finite() && v > 0.0;
    ok(size.width) && ok(size.height)
}

/// Prepares wanted pages, and reads page sizes when there is nothing else.
fn serve(
    doc: &impl PdfDocument,
    page_count: usize,
    first_size: PageSize,
    shared: &Shared,
    out: &Emitter,
) {
    let mut sized = 1;
    loop {
        let mut state = shared.lock();
        let next = loop {
            if state.closed {
                return;
            }
            let unprepared = |j: &&RenderJob| !state.pages.contains_key(&j.page);
            if let Some(job) = state.wanted.iter().find(unprepared) {
                break Some(job.page);
            }
            if sized < page_count {
                break None;
            }
            state = wait(&shared.document_work, state);
        };

        let Some(page) = next else {
            drop(state);
            let end = (sized + SIZE_BATCH).min(page_count);
            let sizes = (sized..end)
                .map(|i| {
                    guarded(|| doc.page_size(i))
                        .ok()
                        .filter(|s| plausible(*s))
                        .unwrap_or(first_size)
                })
                .collect();
            out.emit(Event::Sizes {
                first: sized,
                sizes,
            });
            sized = end;
            continue;
        };

        let cancel = CancelToken::default();
        state.preparing = Some((page, cancel.clone()));
        drop(state);
        let result = guarded(|| doc.prepare_page(page, &cancel));

        let mut state = shared.lock();
        state.preparing = None;
        match result {
            Ok(prepared) => {
                state
                    .pages
                    .insert(page, Prepared::Ready(Arc::new(prepared)));
                state.recent.push(page);
                state.evict();
                drop(state);
                shared.render_work.notify_all();
            }
            // Wanted again later: it is then prepared from the start.
            Err(EngineError::Cancelled) => {}
            Err(error) => {
                fail_page(&mut state, page);
                drop(state);
                out.emit(Event::PageFailed { page, error });
            }
        }
    }
}

/// Stops all work on a page for good.
fn fail_page(state: &mut State, page: usize) {
    state.pages.insert(page, Prepared::Failed);
    state.recent.retain(|p| *p != page);
    state.wanted.retain(|j| j.page != page);
}

fn render_thread(shared: &Shared, out: &Emitter) {
    let mut state = shared.lock();
    loop {
        if state.closed {
            return;
        }
        let next =
            state
                .wanted
                .iter()
                .enumerate()
                .find_map(|(i, job)| match state.pages.get(&job.page) {
                    Some(Prepared::Ready(page)) => Some((i, page.clone())),
                    _ => None,
                });
        let Some((i, page)) = next else {
            state = wait(&shared.render_work, state);
            continue;
        };
        let job = state.wanted.remove(i);
        let cancel = CancelToken::default();
        let id = state.next_id;
        state.next_id += 1;
        state.running.push(Running {
            id,
            job,
            cancel: cancel.clone(),
        });
        drop(state);

        let t = Instant::now();
        let result = guarded(|| page.render(job.scale(), job.area, &cancel));
        let took = t.elapsed();
        // Before the lock: freeing a large page takes time.
        drop(page);

        state = shared.lock();
        state.running.retain(|r| r.id != id);
        let event = match result {
            // Cancelled too late to matter: the work is done, but nobody
            // is waiting for it.
            Ok(_) if cancel.is_cancelled() => continue,
            Ok(image) => {
                state.undelivered.insert(job);
                Event::Rendered { job, image, took }
            }
            Err(EngineError::Cancelled) => continue,
            Err(error) => {
                let known = matches!(state.pages.get(&job.page), Some(Prepared::Failed));
                fail_page(&mut state, job.page);
                if known {
                    continue;
                }
                Event::PageFailed {
                    page: job.page,
                    error,
                }
            }
        };
        drop(state);
        out.emit(event);
        state = shared.lock();
    }
}

/// Runs an engine call, turning a panic into an error.
fn guarded<T>(f: impl FnOnce() -> Result<T, EngineError>) -> Result<T, EngineError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_owned());
        Err(EngineError::Panicked(message))
    })
}
