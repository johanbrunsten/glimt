//! One background thread per open document. The engine's document type is
//! not `Send`, so it is created, used and dropped on this thread; the UI
//! only exchanges messages with it and never blocks.
//!
//! Every engine call runs inside `catch_unwind`, so a Rust panic costs one
//! job. (A segfault in the engine's C code cannot be caught.)
//!
//! M1 scope: a single thread. The render pool with abortable jobs and the
//! choice of threading model come in M2.

use crate::engine::{EngineError, PageSize, PdfDocument, PdfEngine, RgbaImage, Source};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// PDF object trees can nest deeply and MuPDF recurses in C; the default
/// 2 MiB thread stack is smaller than the main thread's.
const STACK_SIZE: usize = 8 * 1024 * 1024;

/// Progress reported to the UI, in order.
#[derive(Debug)]
pub enum Event {
    /// Waiting for [`DocumentWorker::submit_password`]. `retry` is true when
    /// the previous password was wrong.
    NeedsPassword { retry: bool },
    /// The document is open.
    Opened { page_count: usize, took: Duration },
    /// A page was rendered to fit the requested box.
    Rendered(PageImage),
    /// One page failed; the document stays usable.
    PageFailed { page: usize, error: EngineError },
    /// The document could not be opened. Terminal.
    Failed(EngineError),
}

/// A rendered page and how it was made.
#[derive(Debug)]
pub struct PageImage {
    pub page: usize,
    pub size: PageSize,
    /// The pixel box it was fitted to.
    pub fit: (u32, u32),
    pub image: RgbaImage,
    pub took: Duration,
}

enum Command {
    Password(String),
    Render { page: usize, fit: (u32, u32) },
}

/// Handle to a document thread. Dropping it ends the thread after the job in
/// progress.
pub struct DocumentWorker {
    commands: Sender<Command>,
    events: Receiver<Event>,
}

impl DocumentWorker {
    /// Starts opening `path`. `wake` is called after each event is queued.
    pub fn spawn<E>(
        engine: E,
        path: PathBuf,
        wake: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self>
    where
        E: PdfEngine + Send + 'static,
    {
        let (commands, command_rx) = channel();
        let (event_tx, events) = channel();
        std::thread::Builder::new()
            .name("glimt-document".into())
            .stack_size(STACK_SIZE)
            .spawn(move || {
                let emit = |event| {
                    let delivered = event_tx.send(event).is_ok();
                    if delivered {
                        wake();
                    }
                    delivered
                };
                run(&engine, &path, &command_rx, &emit);
            })?;
        Ok(Self { commands, events })
    }

    /// Answers [`Event::NeedsPassword`].
    pub fn submit_password(&self, password: String) {
        // A send error means the thread is gone; it has then already
        // reported why.
        let _ = self.commands.send(Command::Password(password));
    }

    /// Renders `page` as large as fits in `fit` pixels. Newer requests
    /// replace ones that have not started. May be called before the document
    /// is open.
    pub fn render_fit(&self, page: usize, fit: (u32, u32)) {
        let _ = self.commands.send(Command::Render { page, fit });
    }

    /// The next event, if any. Never blocks.
    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Waits for the next event (tests and tools, not the UI thread).
    pub fn wait_event(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }
}

fn run<E: PdfEngine>(
    engine: &E,
    path: &std::path::Path,
    commands: &Receiver<Command>,
    emit: &dyn Fn(Event) -> bool,
) {
    let mut password: Option<String> = None;
    // A render request that arrived while waiting for a password.
    let mut queued = None;
    let doc = loop {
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
                let took = t.elapsed();
                if !emit(Event::Opened { page_count, took }) {
                    return;
                }
                break doc;
            }
            Err(EngineError::NeedsPassword) => false,
            Err(EngineError::WrongPassword) => true,
            Err(e) => {
                emit(Event::Failed(e));
                return;
            }
        };
        if !emit(Event::NeedsPassword { retry }) {
            return;
        }
        password = loop {
            match commands.recv() {
                Ok(Command::Password(p)) => break Some(p),
                Ok(Command::Render { page, fit }) => queued = Some((page, fit)),
                Err(_) => return,
            }
        };
    };
    drop(password);

    loop {
        let mut job = queued.take();
        if job.is_none() {
            match commands.recv() {
                Ok(Command::Render { page, fit }) => job = Some((page, fit)),
                Ok(Command::Password(_)) => continue,
                Err(_) => return,
            }
        }
        // Only the newest request matters.
        while let Ok(command) = commands.try_recv() {
            if let Command::Render { page, fit } = command {
                job = Some((page, fit));
            }
        }
        let Some((page, fit)) = job else { continue };
        let event = match guarded(|| render(&doc, page, fit)) {
            Ok(image) => Event::Rendered(image),
            Err(error) => Event::PageFailed { page, error },
        };
        if !emit(event) {
            return;
        }
    }
}

fn render(doc: &impl PdfDocument, page: usize, fit: (u32, u32)) -> Result<PageImage, EngineError> {
    let t = Instant::now();
    let size = doc.page_size(page)?;
    let scale = size.fit_scale(fit.0, fit.1).ok_or_else(|| {
        EngineError::Render(format!("degenerate page size {size:?} or box {fit:?}"))
    })?;
    let image = doc.render_page(page, scale)?;
    Ok(PageImage {
        page,
        size,
        fit,
        image,
        took: t.elapsed(),
    })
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
