//! Background threads of one open document (decision D-011).
//!
//! * The *document thread* owns the engine's document, which is not `Send`.
//!   It opens the file, interprets pages and reads page sizes.
//! * A few *render threads* rasterise interpreted pages, one tile each.
//! * The *text thread* extracts text: first for pages on screen
//!   ([`DocumentWorker::want_text`]), then for the search index.
//! * The *search thread* looks for the latest query in the pages indexed so
//!   far, and in the rest as they come (decision D-015).
//!
//! Indexing starts by itself but waits while pages are being rendered,
//! unless a search needs it. Documents in the background are indexed one at
//! a time, while no other document is being rendered (decision D-018).
//!
//! The UI never blocks. Each frame it states everything it wants, most
//! urgent first ([`DocumentWorker::want`]); jobs it no longer wants are
//! cancelled, also while they run. Results arrive as [`Event`]s.
//!
//! Every engine call runs inside `catch_unwind`, so a Rust panic costs one
//! page. (A segfault in the engine's C code cannot be caught.)

use crate::cancel::CancelToken;
use crate::engine::{
    Area, EngineError, Link, OutlineItem, PageSize, PageText, PdfDocument, PdfEngine, PixelRect,
    PreparedPage, RgbaImage, Source,
};
use crate::index::{Hit, IndexedPage, Query};
use crate::print::{print_thread, PagePrinter};
use crate::similar::Similar;
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, UNIX_EPOCH};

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
/// Interpreted pages waiting for the text thread.
const TEXT_QUEUE: usize = 4;
/// A search stops here; no reader goes through more.
pub const MAX_HITS: usize = 100_000;
/// The same for what nearly matches.
pub const MAX_SIMILAR: usize = 10_000;
/// Pages taken by the search thread at a time, and the longest it goes
/// without reporting.
const SEARCH_BATCH: usize = 64;
const REPORT_EVERY: Duration = Duration::from_millis(8);

/// How often a document in the background asks whether it is its turn.
const TURN_EVERY: Duration = Duration::from_millis(10);

/// Documents in the foreground with something to render.
static RENDERING: AtomicUsize = AtomicUsize::new(0);
/// Whether a document in the background is interpreting a page.
static TURN_TAKEN: AtomicBool = AtomicBool::new(false);

/// The right to interpret a page for the index.
struct Turn {
    background: bool,
}

impl Turn {
    fn take(background: bool) -> Option<Self> {
        let free = !background
            || RENDERING.load(Ordering::Relaxed) == 0 && !TURN_TAKEN.swap(true, Ordering::Acquire);
        free.then_some(Self { background })
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.background {
            TURN_TAKEN.store(false, Ordering::Release);
        }
    }
}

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

    /// Whether other jobs may use the picture that this one unpacks. Not
    /// those that render the whole page in one piece, such as previews.
    fn shares_picture(&self, page: &dyn PreparedPage, first_view: bool) -> bool {
        self.area != page.size().pixels(self.scale())
            && page.shares_picture(self.scale(), first_view)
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
        /// `None` if the system does not say.
        stamp: Option<FileStamp>,
    },
    /// Sizes of the pages from `first` on.
    Sizes { first: usize, sizes: Vec<PageSize> },
    /// A wanted job is done.
    Rendered {
        job: RenderJob,
        image: RgbaImage,
        took: Duration,
    },
    /// Where a page has pictures. Comes once, with the first rendered part.
    Pictures { page: usize, areas: Vec<Area> },
    /// A page cannot be shown; the document stays usable.
    PageFailed { page: usize, error: EngineError },
    /// Text asked for with [`DocumentWorker::want_text`]. Empty if it could
    /// not be extracted.
    Text { page: usize, text: Arc<PageText> },
    /// Links asked for with [`DocumentWorker::want_links`].
    Links { page: usize, links: Vec<Link> },
    /// The table of contents. Comes once, when all page sizes are known.
    Outline {
        items: Vec<OutlineItem>,
        took: Duration,
    },
    /// Every page is indexed.
    Indexed {
        /// Since the document was opened.
        took: Duration,
        /// Bytes of text in the whole document.
        text: usize,
        /// Memory used by the index, in bytes.
        memory: usize,
    },
    /// Progress of the latest search.
    Search(SearchProgress),
    /// The document could not be opened. Terminal.
    Failed(EngineError),
}

/// The matches on one page, in reading order; at least one of either kind.
#[derive(Debug, Clone)]
pub struct PageHits {
    pub page: usize,
    pub source: Arc<IndexedPage>,
    pub hits: Vec<Hit>,
    /// What nearly matches.
    pub similar: Vec<Similar>,
}

#[derive(Debug)]
pub struct SearchProgress {
    /// From [`DocumentWorker::search`].
    pub id: u64,
    /// Matches not reported before.
    pub found: Vec<PageHits>,
    /// Pages searched so far.
    pub searched: usize,
    /// How many pages in a row have been searched, from the page where the
    /// search started and on past the end of the document.
    pub in_order: usize,
    pub finished: bool,
    /// Stopped at [`MAX_HITS`].
    pub capped: bool,
}

/// Where a page is on its way into the index.
#[derive(Debug, Clone)]
enum Slot {
    Missing,
    Working,
    Done(Arc<IndexedPage>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// Rendering, or text for the screen.
    Show,
    Index,
}

struct Search {
    id: u64,
    query: Query,
    /// The page to start from.
    from: usize,
}

/// A page to be printed, or why it cannot be.
type ToPrint = Result<Arc<dyn PreparedPage>, EngineError>;

enum Prepared {
    Ready(Arc<dyn PreparedPage>),
    Failed,
}

struct Running {
    id: u64,
    job: RenderJob,
    cancel: CancelToken,
    /// Unpacks a picture that other jobs wait for.
    unpacks: bool,
}

#[derive(Default)]
struct State {
    closed: bool,
    /// Printers that still need the document.
    printers: usize,
    /// The worker is gone; close when the last printer is.
    abandoned: bool,
    /// Pages that printers wait for.
    wanted_print: VecDeque<(usize, Sender<ToPrint>)>,
    /// Not on screen.
    background: bool,
    /// The reader has seen something sharp.
    seen: bool,
    /// Pages whose pictures have been reported, or are about to be.
    pictured: HashSet<usize>,
    /// Counted in [`RENDERING`].
    counted: bool,
    password: Option<String>,
    /// Jobs not started, most urgent first.
    wanted: Vec<RenderJob>,
    running: Vec<Running>,
    /// The page and scale whose shared picture was unpacked last. Older ones
    /// may no longer be in the engine's cache.
    unpacked: Option<(usize, u32)>,
    next_id: u64,
    /// Finished, but the UI has not seen the result yet.
    undelivered: HashSet<RenderJob>,
    preparing: Option<(usize, Purpose, CancelToken)>,
    pages: HashMap<usize, Prepared>,
    /// Ready pages, least recently wanted first.
    recent: Vec<usize>,
    /// Pages whose text the UI waits for, most urgent first.
    wanted_text: Vec<usize>,
    /// Pages whose links the UI waits for.
    wanted_links: VecDeque<usize>,
    index: Vec<Slot>,
    /// Where to look for the next page to index.
    index_from: usize,
    unindexed: usize,
    /// Interpreted pages to be indexed.
    index_queue: VecDeque<(usize, Arc<dyn PreparedPage>)>,
    search: Option<Search>,
}

impl Drop for State {
    fn drop(&mut self) {
        if self.counted {
            RENDERING.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl State {
    /// Takes the most urgent job that can start now, with its page and
    /// whether it unpacks a picture that others wait for.
    ///
    /// Only one picture is unpacked at a time (D-026): the other threads
    /// then have time for previews, and memory use stays low.
    fn next_job(&mut self) -> Option<(RenderJob, Arc<dyn PreparedPage>, bool)> {
        // Unpacking cannot be interrupted. What nobody waits for any more
        // must not hold up the pages now on screen.
        let mut unpacking = self.running.iter().filter(|r| r.unpacks);
        let busy = unpacking.any(|r| !r.cancel.is_cancelled());
        let (i, page, unpacks) = self.wanted.iter().enumerate().find_map(|(i, job)| {
            let Some(Prepared::Ready(page)) = self.pages.get(&job.page) else {
                return None;
            };
            let key = (job.page, job.scale);
            let unpacks = self.unpacked != Some(key) && job.shares_picture(&**page, !self.seen);
            // One that was cancelled may still be about to finish this one.
            let under_way = |r: &Running| r.unpacks && (r.job.page, r.job.scale) == key;
            let wait = unpacks && (busy || self.running.iter().any(under_way));
            (!wait).then(|| (i, page.clone(), unpacks))
        })?;
        Some((self.wanted.remove(i), page, unpacks))
    }

    /// The job that would report the pictures of `page` did not finish.
    fn pictured_again(&mut self, page: usize, first: bool) {
        if first {
            self.pictured.remove(&page);
        }
    }

    /// To be called when `wanted`, `running` or `background` has changed.
    fn count(&mut self) {
        let rendering = !(self.wanted.is_empty() && self.running.is_empty());
        let counted = rendering && !self.background;
        if counted != self.counted {
            self.counted = counted;
            if counted {
                RENDERING.fetch_add(1, Ordering::Relaxed);
            } else {
                RENDERING.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }

    fn close(&mut self) {
        self.closed = true;
        self.wanted.clear();
        self.wanted_text.clear();
        self.wanted_links.clear();
        self.wanted_print.clear();
        self.index_queue.clear();
        self.search = None;
        self.count();
        for running in &self.running {
            running.cancel.cancel();
        }
        if let Some((_, _, cancel)) = &self.preparing {
            cancel.cancel();
        }
    }

    fn is_wanted(&self, page: usize) -> bool {
        self.wanted.iter().any(|j| j.page == page)
            || self.running.iter().any(|r| r.job.page == page)
            || self.wanted_text.contains(&page)
    }

    /// The most urgent page that must be interpreted to be shown.
    fn unprepared(&self) -> Option<usize> {
        let mut wanted = self
            .wanted
            .iter()
            .map(|j| j.page)
            .chain(self.wanted_text.iter().copied());
        wanted.find(|page| !self.pages.contains_key(page))
    }

    /// Cancels the interpretation of a page that is no longer wanted, or
    /// that stands in the way of a more urgent one.
    fn cancel_preparing(&self) {
        if let Some((page, purpose, cancel)) = &self.preparing {
            let keep = match purpose {
                Purpose::Show => self.is_wanted(*page),
                Purpose::Index => {
                    self.unprepared().is_none_or(|p| p == *page)
                        && self.wanted_links.is_empty()
                        && self.wanted_print.is_empty()
                }
            };
            if !keep {
                cancel.cancel();
            }
        }
    }

    /// Takes the next page to index, if this is the time for it.
    fn next_to_index(&mut self) -> Option<usize> {
        let idle = self.wanted.is_empty() && self.running.is_empty();
        if self.abandoned
            || self.unindexed == 0
            || self.index_queue.len() >= TEXT_QUEUE
            || !(idle || self.search.is_some())
        {
            return None;
        }
        let count = self.index.len();
        let page = (0..count)
            .map(|i| (self.index_from + i) % count)
            .find(|page| matches!(self.index[*page], Slot::Missing))?;
        self.index[page] = Slot::Working;
        self.index_from = page + 1;
        Some(page)
    }

    /// Puts back a page whose interpretation was cancelled.
    fn retry_index(&mut self, page: usize) {
        self.index[page] = Slot::Missing;
        self.index_from = page;
    }

    /// Returns whether this was the last page.
    fn indexed(&mut self, page: usize, text: IndexedPage) -> bool {
        self.index[page] = Slot::Done(Arc::new(text));
        self.unindexed -= 1;
        self.unindexed == 0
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
pub(crate) struct Shared {
    state: Mutex<State>,
    document_work: Condvar,
    render_work: Condvar,
    text_work: Condvar,
    search_work: Condvar,
    /// The id of the latest search, to stop an outdated one without a lock.
    latest_search: AtomicU64,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        self.lock().close();
        self.document_work.notify_all();
        self.render_work.notify_all();
        self.text_work.notify_all();
        self.search_work.notify_all();
        self.latest_search.fetch_add(1, Ordering::Relaxed);
    }

    /// Waits for a page to be interpreted.
    pub(crate) fn page_to_print(&self, page: usize) -> ToPrint {
        let (sender, receiver) = channel();
        let mut state = self.lock();
        if let Some(Prepared::Ready(ready)) = state.pages.get(&page) {
            return Ok(ready.clone());
        }
        if !state.closed {
            state.wanted_print.push_back((page, sender));
            state.cancel_preparing();
        }
        drop(state);
        self.document_work.notify_all();
        receiver.recv().unwrap_or(Err(EngineError::Cancelled))
    }
}

/// Keeps the document open for a printer.
struct Hold(Arc<Shared>);

impl Hold {
    fn new(shared: &Arc<Shared>) -> Self {
        shared.lock().printers += 1;
        Self(shared.clone())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.printers -= 1;
        let last = state.abandoned && state.printers == 0;
        drop(state);
        if last {
            self.0.close();
        }
    }
}

fn wait<'a>(condition: &Condvar, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
    condition
        .wait(state)
        .unwrap_or_else(PoisonError::into_inner)
}

fn wait_briefly<'a>(condition: &Condvar, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
    condition
        .wait_timeout(state, TURN_EVERY)
        .unwrap_or_else(PoisonError::into_inner)
        .0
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

/// Document threads of closed documents, which may still be running.
static CLOSING: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Waits until every closed document has let go of its threads and its file,
/// but not longer than `limit`. Returns whether they have.
///
/// Call this before the process ends. Returning from `main` tears down the C
/// runtime, and a thread that is inside MuPDF at that moment can crash the
/// process (decision D-017).
pub fn finish_threads(limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        let mut closing = CLOSING.lock().unwrap_or_else(PoisonError::into_inner);
        join_finished(&mut closing);
        if closing.is_empty() {
            return true;
        }
        drop(closing);
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Never waits for work, only for threads on their way out.
fn join_finished(closing: &mut Vec<JoinHandle<()>>) {
    for i in (0..closing.len()).rev() {
        if closing[i].is_finished() {
            // Also waits for the thread's MuPDF context to be freed.
            let _ = closing.swap_remove(i).join();
        }
    }
}

/// Handle to a document's threads. Dropping it cancels their work; they end
/// on their own (see [`finish_threads`]).
pub struct DocumentWorker {
    shared: Arc<Shared>,
    events: Receiver<Event>,
    /// Ends last of the document's threads.
    thread: Option<JoinHandle<()>>,
}

impl Drop for DocumentWorker {
    fn drop(&mut self) {
        self.want(Vec::new());
        self.want_text(Vec::new());
        self.want_links(Vec::new());
        self.search(None, 0);
        let mut state = self.shared.lock();
        state.abandoned = true;
        let printing = state.printers > 0;
        drop(state);
        if !printing {
            self.shared.close();
        }
        let mut closing = CLOSING.lock().unwrap_or_else(PoisonError::into_inner);
        join_finished(&mut closing);
        closing.extend(self.thread.take());
    }
}

/// What to open.
#[derive(Debug, Clone)]
pub enum Input {
    File(PathBuf),
    /// All of a document that is not a file, such as a mail attachment.
    Memory(Vec<u8>),
}

impl From<PathBuf> for Input {
    fn from(path: PathBuf) -> Self {
        Self::File(path)
    }
}

impl DocumentWorker {
    /// Starts opening `input`. `wake` is called after each event is queued.
    pub fn spawn<E>(
        engine: E,
        input: impl Into<Input>,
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
        let input = input.into();
        let thread = thread("glimt-document", move || {
            document_thread(&engine, input, &for_thread, &emitter);
        })?;
        Ok(Self {
            shared,
            events,
            thread: Some(thread),
        })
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
        state.count();
        state.cancel_preparing();
        drop(state);
        // Also when nothing is wanted: then there is time for indexing.
        self.shared.document_work.notify_all();
        self.shared.render_work.notify_all();
    }

    /// Says whether the document is out of sight. Its text is then read when
    /// that disturbs nobody.
    pub fn set_background(&self, background: bool) {
        let mut state = self.shared.lock();
        state.background = background;
        state.count();
        drop(state);
        self.shared.document_work.notify_all();
    }

    /// To be called when everything on screen is sharp for the first time.
    pub fn first_view_done(&self) {
        self.shared.lock().seen = true;
    }

    /// Replaces the pages whose text is wanted, most urgent first. The text
    /// arrives as [`Event::Text`].
    pub fn want_text(&self, pages: Vec<usize>) {
        let mut state = self.shared.lock();
        state.wanted_text = pages;
        state.cancel_preparing();
        drop(state);
        self.shared.document_work.notify_all();
        self.shared.text_work.notify_all();
    }

    /// Replaces the pages whose links are wanted. They arrive as
    /// [`Event::Links`].
    pub fn want_links(&self, pages: Vec<usize>) {
        let mut state = self.shared.lock();
        state.wanted_links = pages.into();
        state.cancel_preparing();
        drop(state);
        self.shared.document_work.notify_all();
    }

    /// Something that draws the pages for a printer. The document stays open
    /// until it is dropped, and so do its threads.
    pub fn printer(&self) -> std::io::Result<PagePrinter> {
        let (requests, receiver) = channel();
        let hold = Hold::new(&self.shared);
        let thread = thread("glimt-print", move || print_thread(&hold.0, &receiver))?;
        let mut closing = CLOSING.lock().unwrap_or_else(PoisonError::into_inner);
        closing.push(thread);
        Ok(PagePrinter::new(requests))
    }

    /// The text of a page, if it has been indexed yet.
    pub fn indexed(&self, page: usize) -> Option<Arc<IndexedPage>> {
        match self.shared.lock().index.get(page) {
            Some(Slot::Done(text)) => Some(text.clone()),
            _ => None,
        }
    }

    /// Replaces the current search. Pages are searched from page `from`
    /// on, and then from the first. Returns the id of the search; `None`
    /// as query only stops the current one.
    pub fn search(&self, query: Option<Query>, from: usize) -> u64 {
        let mut state = self.shared.lock();
        let id = self.shared.latest_search.fetch_add(1, Ordering::Relaxed) + 1;
        if query.is_some() {
            state.index_from = from;
        }
        state.search = query.map(|query| Search { id, query, from });
        drop(state);
        self.shared.document_work.notify_all();
        self.shared.search_work.notify_all();
        id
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

fn document_thread<E: PdfEngine>(engine: &E, input: Input, shared: &Arc<Shared>, out: &Emitter) {
    let Some((doc, page_count, first_size)) = open(engine, input, shared, out) else {
        return;
    };
    let opened = Instant::now();
    {
        let mut state = shared.lock();
        state.index = vec![Slot::Missing; page_count];
        state.unindexed = page_count;
    }
    let count = std::thread::available_parallelism()
        .map_or(2, |n| n.get().saturating_sub(1))
        .clamp(1, MAX_RENDER_THREADS);
    let mut threads = Vec::new();
    for _ in 0..count {
        let (shared, out) = (shared.clone(), out.clone());
        match thread("glimt-render", move || render_thread(&shared, &out)) {
            Ok(handle) => threads.push(handle),
            Err(e) => eprintln!("glimt: could not start render thread: {e}"),
        }
    }
    if threads.is_empty() {
        let message = "no render threads".into();
        return out.emit(Event::Failed(EngineError::Panicked(message)));
    }

    // Without these the document can still be read.
    let (for_text, for_search) = (shared.clone(), shared.clone());
    let (text_out, search_out) = (out.clone(), out.clone());
    match thread("glimt-text", move || {
        text_thread(&for_text, &text_out, opened)
    }) {
        Ok(handle) => threads.push(handle),
        Err(e) => eprintln!("glimt: could not start text thread: {e}"),
    }
    match thread("glimt-search", move || {
        search_thread(&for_search, &search_out);
    }) {
        Ok(handle) => threads.push(handle),
        Err(e) => eprintln!("glimt: could not start search thread: {e}"),
    }

    serve(&doc, page_count, first_size, shared, out);

    // Interpreted pages may refer to the document, so it goes last.
    for handle in threads {
        let _ = handle.join();
    }
    let mut state = shared.lock();
    state.pages.clear();
    state.index_queue.clear();
}

/// Opens the document, asking for a password as many times as it takes.
fn open<E: PdfEngine>(
    engine: &E,
    input: Input,
    shared: &Shared,
    out: &Emitter,
) -> Option<(E::Document, usize, PageSize)> {
    let mut password: Option<String> = None;
    // Before reading: a change after this gives a different stamp next time.
    let (source, stamp) = match &input {
        Input::File(path) => (Source::Path(path), FileStamp::of(path)),
        // The engine keeps its own copy, and this one goes once it is open.
        Input::Memory(bytes) => (Source::Bytes(bytes), None),
    };
    loop {
        let t = Instant::now();
        let opened = guarded(|| {
            let doc = engine.open(source, password.as_deref())?;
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
                    stamp,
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

/// Tells whether a file is still the same one, without reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
}

impl FileStamp {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let age = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            size: meta.len(),
            modified: u64::try_from(age.as_millis()).ok()?,
        })
    }
}

/// What the document thread does next.
enum Task {
    Prepare(usize, Purpose),
    Links(usize),
    Print(usize, Sender<ToPrint>),
    Sizes,
    Outline,
}

/// Prepares wanted pages, and reads the rest when there is nothing else.
fn serve(
    doc: &impl PdfDocument,
    page_count: usize,
    first_size: PageSize,
    shared: &Shared,
    out: &Emitter,
) {
    let mut sized = 1;
    let mut outlined = false;
    loop {
        let mut my_turn = None;
        let mut state = shared.lock();
        let next = loop {
            if state.closed {
                return;
            }
            if let Some(page) = state.unprepared() {
                break Task::Prepare(page, Purpose::Show);
            }
            if let Some(page) = state.wanted_links.pop_front() {
                break Task::Links(page);
            }
            if let Some((page, printer)) = state.wanted_print.pop_front() {
                break Task::Print(page, printer);
            }
            if sized < page_count {
                break Task::Sizes;
            }
            if !outlined {
                break Task::Outline;
            }
            let turn = Turn::take(state.background);
            if let Some(page) = turn.as_ref().and_then(|_| state.next_to_index()) {
                match state.pages.get(&page) {
                    Some(Prepared::Ready(ready)) => {
                        let ready = ready.clone();
                        state.index_queue.push_back((page, ready));
                        shared.text_work.notify_all();
                        continue;
                    }
                    // The text thread handles failed pages too.
                    _ => {
                        my_turn = turn;
                        break Task::Prepare(page, Purpose::Index);
                    }
                }
            }
            drop(turn);
            state = if state.background && state.unindexed > 0 {
                wait_briefly(&shared.document_work, state)
            } else {
                wait(&shared.document_work, state)
            };
        };

        let (page, purpose) = match next {
            Task::Prepare(page, purpose) => (page, purpose),
            Task::Links(page) => {
                drop(state);
                // A page whose links cannot be read has none.
                let links = guarded(|| doc.links(page)).unwrap_or_default();
                out.emit(Event::Links { page, links });
                continue;
            }
            Task::Print(page, printer) => {
                drop(state);
                let prepared = guarded(|| doc.prepare_page(page, &CancelToken::default()));
                let _ = printer.send(prepared.map(|p| Arc::new(p) as Arc<dyn PreparedPage>));
                continue;
            }
            Task::Outline => {
                drop(state);
                outlined = true;
                let t = Instant::now();
                let items = guarded(|| doc.outline()).unwrap_or_default();
                let took = t.elapsed();
                out.emit(Event::Outline { items, took });
                continue;
            }
            Task::Sizes => {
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
            }
        };

        let cancel = CancelToken::default();
        state.preparing = Some((page, purpose, cancel.clone()));
        drop(state);
        let result = guarded(|| doc.prepare_page(page, &cancel));
        drop(my_turn);

        let mut state = shared.lock();
        state.preparing = None;
        match result {
            Ok(prepared) => {
                let prepared: Arc<dyn PreparedPage> = Arc::new(prepared);
                if purpose == Purpose::Index {
                    state.index_queue.push_back((page, prepared.clone()));
                }
                // A page being indexed may have become wanted meanwhile.
                if purpose == Purpose::Show || state.is_wanted(page) {
                    state.pages.insert(page, Prepared::Ready(prepared));
                    state.recent.push(page);
                    state.evict();
                }
                drop(state);
                shared.render_work.notify_all();
                shared.text_work.notify_all();
            }
            // Wanted again later: it is then prepared from the start.
            Err(EngineError::Cancelled) => {
                if purpose == Purpose::Index {
                    state.retry_index(page);
                }
            }
            Err(error) => {
                if purpose == Purpose::Index {
                    // Reported when somebody wants to see the page.
                    state.index_queue.push_back((page, Arc::new(NoText)));
                } else {
                    fail_page(&mut state, page);
                }
                drop(state);
                shared.text_work.notify_all();
                if purpose == Purpose::Show {
                    out.emit(Event::PageFailed { page, error });
                }
            }
        }
    }
}

/// Stands in for a page that could not be interpreted, in the index.
struct NoText;

impl PreparedPage for NoText {
    fn size(&self) -> PageSize {
        PageSize::A4
    }

    fn render(
        &self,
        _scale: f32,
        _area: PixelRect,
        _cancel: &CancelToken,
    ) -> Result<RgbaImage, EngineError> {
        Err(EngineError::Render("no page".into()))
    }

    fn text(&self) -> Result<PageText, EngineError> {
        Ok(PageText::default())
    }
}

/// Stops all work on a page for good.
fn fail_page(state: &mut State, page: usize) {
    state.pages.insert(page, Prepared::Failed);
    state.recent.retain(|p| *p != page);
    state.wanted.retain(|j| j.page != page);
    state.count();
}

fn render_thread(shared: &Shared, out: &Emitter) {
    let mut state = shared.lock();
    loop {
        if state.closed {
            return;
        }
        let Some((job, page, unpacks)) = state.next_job() else {
            state = wait(&shared.render_work, state);
            continue;
        };
        let cancel = CancelToken::default();
        let id = state.next_id;
        state.next_id += 1;
        let first = state.pictured.insert(job.page);
        state.running.push(Running {
            id,
            job,
            cancel: cancel.clone(),
            unpacks,
        });
        drop(state);

        let t = Instant::now();
        let result = guarded(|| {
            if unpacks {
                page.unpack(job.scale(), &cancel)?;
            }
            page.render(job.scale(), job.area, &cancel)
        });
        let took = t.elapsed();
        let pictures = first.then(|| guarded(|| page.pictures()).unwrap_or_default());
        // Before the lock: freeing a large page takes time.
        drop(page);

        state = shared.lock();
        state.running.retain(|r| r.id != id);
        state.count();
        if unpacks {
            if result.is_ok() {
                state.unpacked = Some((job.page, job.scale));
            }
            // Those that waited for the picture, or for their turn.
            shared.render_work.notify_all();
        }
        if state.running.is_empty() && state.wanted.is_empty() {
            // Time for indexing.
            shared.document_work.notify_all();
        }
        let event = match result {
            // Cancelled too late to matter: the work is done, but nobody
            // is waiting for it.
            Ok(_) if cancel.is_cancelled() => {
                state.pictured_again(job.page, first);
                continue;
            }
            Ok(image) => {
                state.undelivered.insert(job);
                Event::Rendered { job, image, took }
            }
            Err(EngineError::Cancelled) => {
                state.pictured_again(job.page, first);
                continue;
            }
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
        if let Some(areas) = pictures {
            let page = job.page;
            out.emit(Event::Pictures { page, areas });
        }
        out.emit(event);
        state = shared.lock();
    }
}

fn text_thread(shared: &Shared, out: &Emitter, opened: Instant) {
    let (mut total, mut memory) = (0, 0);
    let mut state = shared.lock();
    loop {
        if state.closed {
            return;
        }
        let known = |page: &usize| state.pages.contains_key(page);
        if let Some(i) = state.wanted_text.iter().position(known) {
            let page = state.wanted_text.remove(i);
            let prepared = match state.pages.get(&page) {
                Some(Prepared::Ready(prepared)) => Some(prepared.clone()),
                _ => None,
            };
            drop(state);
            let text = prepared
                .and_then(|p| guarded(|| p.text()).ok())
                .unwrap_or_default();
            out.emit(Event::Text {
                page,
                text: Arc::new(text),
            });
            state = shared.lock();
        } else if let Some((page, prepared)) = state.index_queue.pop_front() {
            drop(state);
            shared.document_work.notify_all();
            let indexed = guarded(|| Ok(IndexedPage::new(prepared.text()?.text)));
            drop(prepared);
            // A page without readable text has no matches.
            let indexed = indexed.unwrap_or_default();
            total += indexed.text().trim().len();
            memory += indexed.bytes();
            state = shared.lock();
            let last = state.indexed(page, indexed);
            shared.search_work.notify_all();
            if last {
                drop(state);
                out.emit(Event::Indexed {
                    took: opened.elapsed(),
                    text: total,
                    memory,
                });
                state = shared.lock();
            }
        } else {
            state = wait(&shared.text_work, state);
        }
    }
}

/// How far the search thread has come with one query.
struct Progress {
    id: u64,
    query: Query,
    from: usize,
    /// By page.
    searched: Vec<bool>,
    count: usize,
    in_order: usize,
    hits: usize,
    similar: usize,
    finished: bool,
    reported: bool,
}

impl Progress {
    fn new(search: &Search, pages: usize) -> Self {
        Self {
            id: search.id,
            query: search.query.clone(),
            from: search.from.min(pages.saturating_sub(1)),
            searched: vec![false; pages],
            count: 0,
            in_order: 0,
            hits: 0,
            similar: 0,
            finished: false,
            reported: false,
        }
    }

    /// Indexed pages not searched yet, in search order.
    fn next_pages(&self, index: &[Slot]) -> Vec<(usize, Arc<IndexedPage>)> {
        let pages = index.len();
        (self.in_order..pages)
            .map(|i| (self.from + i) % pages)
            .filter(|page| !self.searched[*page])
            .filter_map(|page| match &index[page] {
                Slot::Done(text) => Some((page, text.clone())),
                _ => None,
            })
            .take(SEARCH_BATCH)
            .collect()
    }

    fn done_with(&mut self, page: usize) {
        self.searched[page] = true;
        self.count += 1;
        let pages = self.searched.len();
        while self.in_order < pages && self.searched[(self.from + self.in_order) % pages] {
            self.in_order += 1;
        }
    }
}

fn search_thread(shared: &Shared, out: &Emitter) {
    let mut progress: Option<Progress> = None;
    let mut state = shared.lock();
    loop {
        if state.closed {
            return;
        }
        let Some(search) = &state.search else {
            progress = None;
            state = wait(&shared.search_work, state);
            continue;
        };
        let current = match progress.take() {
            Some(p) if p.id == search.id => p,
            _ => Progress::new(search, state.index.len()),
        };
        let current = progress.insert(current);
        let pages = if current.finished {
            Vec::new()
        } else {
            current.next_pages(&state.index)
        };
        // The first report tells the UI that older matches are outdated.
        if pages.is_empty() && current.reported {
            state = wait(&shared.search_work, state);
            continue;
        }
        drop(state);
        if search_pages(current, pages, shared, out).is_none() {
            progress = None;
        }
        state = shared.lock();
    }
}

/// Searches `pages` and reports. `None` if there is a newer search.
fn search_pages(
    progress: &mut Progress,
    pages: Vec<(usize, Arc<IndexedPage>)>,
    shared: &Shared,
    out: &Emitter,
) -> Option<()> {
    let started = Instant::now();
    let mut found = Vec::new();
    for (page, source) in pages {
        if shared.latest_search.load(Ordering::Relaxed) != progress.id {
            return None;
        }
        let room = MAX_HITS - progress.hits;
        let room_similar = MAX_SIMILAR - progress.similar;
        let (hits, similar) = guarded(|| {
            let hits = source.search(&progress.query, room);
            let similar = if room_similar > 0 && hits.len() < room {
                source.similar(&progress.query, &hits, room_similar)
            } else {
                Vec::new()
            };
            Ok((hits, similar))
        })
        .unwrap_or_default();
        progress.hits += hits.len();
        progress.similar += similar.len();
        progress.done_with(page);
        if !hits.is_empty() || !similar.is_empty() {
            found.push(PageHits {
                page,
                source,
                hits,
                similar,
            });
        }
        if progress.hits == MAX_HITS || started.elapsed() >= REPORT_EVERY {
            break;
        }
    }
    let capped = progress.hits == MAX_HITS;
    progress.finished = capped || progress.count == progress.searched.len();
    progress.reported = true;
    out.emit(Event::Search(SearchProgress {
        id: progress.id,
        found,
        searched: progress.count,
        in_order: progress.in_order,
        finished: progress.finished,
        capped,
    }));
    Some(())
}

/// Runs an engine call, turning a panic into an error.
pub(crate) fn guarded<T>(f: impl FnOnce() -> Result<T, EngineError>) -> Result<T, EngineError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_owned());
        Err(EngineError::Panicked(message))
    })
}
