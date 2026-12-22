//! Files on their way in. Most are paths. An attachment dragged from a mail
//! program is not a file yet: the program hands over its name and contents
//! (`windows_drop.rs`), or writes it where we say (`macos_open.rs`). It is
//! then opened from memory and leaves nothing behind (D-029).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The largest attachment that is read into memory.
pub const LARGEST: u64 = 1 << 30;

#[derive(Debug)]
pub enum Incoming {
    File(PathBuf),
    Attachment {
        name: String,
        /// `Err` if the other program did not hand it over.
        contents: Result<Vec<u8>, String>,
    },
}

static ARRIVED: Mutex<Vec<Incoming>> = Mutex::new(Vec::new());
static HOVERING: AtomicBool = AtomicBool::new(false);
static WAKE: OnceLock<eframe::egui::Context> = OnceLock::new();

/// Lets files that arrive wake the UI.
pub fn set_context(ctx: eframe::egui::Context) {
    let _ = WAKE.set(ctx);
}

fn wake() {
    if let Some(ctx) = WAKE.get() {
        ctx.request_repaint();
    }
}

/// Notes files that were dropped. From any thread.
pub fn arrive(files: Vec<Incoming>) {
    let mut arrived = ARRIVED.lock().unwrap_or_else(PoisonError::into_inner);
    arrived.extend(files);
    drop(arrived);
    wake();
}

/// Takes what has arrived since the last call.
pub fn take() -> Vec<Incoming> {
    std::mem::take(&mut *ARRIVED.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Notes whether something that can be dropped is held over the window.
pub fn hover(on: bool) {
    if HOVERING.swap(on, Ordering::Relaxed) != on {
        wake();
    }
}

pub fn hovering() -> bool {
    HOVERING.load(Ordering::Relaxed)
}

/// The name to show for an attachment: never a path, never empty. Other
/// programs choose it, so it is only ever shown.
pub fn shown_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !c.is_control()).collect();
    match clean.trim() {
        "" => crate::strings::ATTACHMENT.into(),
        name => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_never_paths() {
        assert_eq!(shown_name("Årsrapport.pdf"), "Årsrapport.pdf");
        assert_eq!(shown_name("..\\..\\a/b\\c.pdf"), "c.pdf");
        assert_eq!(shown_name("a\n\u{0}.pdf "), "a.pdf");
        assert_eq!(shown_name("mapp/"), crate::strings::ATTACHMENT);
    }
}
