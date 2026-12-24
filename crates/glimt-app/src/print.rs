//! Printing through the system's own dialog (D-040). Nothing goes to a
//! printer before the reader has said so there.
//!
//! macOS: `macos_open.rs`. Windows: `windows_print.rs`. Both ask a [`Job`] for
//! the pages, which it draws in the colours of the document, however they look
//! on screen.

use crate::strings;
use eframe::egui;
use glimt_core::{Detail, EngineError, PagePrinter, PageSize, Strip};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How far a job has come.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// The dialog is open.
    Asking,
    /// Page `page` of `of` is on its way.
    Printing {
        page: usize,
        of: usize,
    },
    Ended(Result<(), String>),
}

/// One document on its way to a printer.
pub struct Job {
    printer: PagePrinter,
    pub pages: usize,
    /// The page being read, from 0.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub current: usize,
    /// It is wider than it is high.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub wide: bool,
    /// Print to this PDF file, without asking (smoke tests).
    pub output: Option<PathBuf>,
    phase: Mutex<Phase>,
    failed: Mutex<Vec<usize>>,
    cancelled: AtomicBool,
    begun: AtomicUsize,
    ctx: egui::Context,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Job {
    pub fn new(
        printer: PagePrinter,
        (current, pages): (usize, usize),
        wide: bool,
        output: Option<PathBuf>,
        ctx: egui::Context,
    ) -> Arc<Self> {
        Arc::new(Self {
            printer,
            pages,
            current,
            wide,
            output,
            phase: Mutex::new(Phase::Asking),
            failed: Mutex::default(),
            cancelled: AtomicBool::new(false),
            begun: AtomicUsize::new(0),
            ctx,
        })
    }

    pub fn phase(&self) -> Phase {
        lock(&self.phase).clone()
    }

    pub fn set_phase(&self, phase: Phase) {
        *lock(&self.phase) = phase;
        self.ctx.request_repaint();
    }

    /// The number of the page now begun, among those chosen.
    pub fn count_page(&self) -> usize {
        self.begun.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Asks for it to stop. What has reached the printer is not taken back.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.printer.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Draws a page (from 0), a strip at a time. What cannot be drawn is left
    /// out and told of afterwards. An error is one of `put`.
    pub fn draw(
        &self,
        page: usize,
        room: PageSize,
        detail: Detail,
        mut put: impl FnMut(Strip) -> Result<(), String>,
    ) -> Result<(), String> {
        for strip in self.printer.page(page, room, detail) {
            match strip {
                Ok(strip) => put(strip)?,
                Err(EngineError::Cancelled) if self.is_cancelled() => {}
                Err(e) => {
                    eprintln!("glimt: page {} could not be printed: {e}", page + 1);
                    if detail != Detail::Preview {
                        lock(&self.failed).push(page);
                    }
                }
            }
        }
        Ok(())
    }

    /// What the reader is to be told when the job has ended: a title and a
    /// text. `None` if all went well.
    pub fn complaint(&self) -> Option<(String, String)> {
        let Phase::Ended(result) = self.phase() else {
            return None;
        };
        if self.is_cancelled() {
            return None;
        }
        if let Err(e) = result {
            eprintln!("glimt: could not print: {e}");
            return Some((
                strings::PRINT_FAILED.to_string(),
                strings::PRINT_FAILED_TEXT.to_string(),
            ));
        }
        let mut failed = std::mem::take(&mut *lock(&self.failed));
        failed.sort_unstable();
        failed.dedup();
        let title = strings::PRINT_INCOMPLETE.to_string();
        (!failed.is_empty()).then(|| (title, strings::pages_not_printed(&failed)))
    }
}

/// Opens the dialog and prints what is chosen there. Returns at once.
pub fn start(job: &Arc<Job>, frame: &eframe::Frame) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let _ = frame;
        crate::macos_open::print(job)
    }
    #[cfg(windows)]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = frame.window_handle().map_err(|e| e.to_string())?;
        match handle.as_raw() {
            RawWindowHandle::Win32(window) => {
                crate::windows_print::start(job.clone(), window.hwnd.get())
            }
            _ => Err("unknown kind of window".into()),
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (job, frame);
        Err("not on this system".into())
    }
}
