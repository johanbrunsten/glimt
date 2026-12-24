//! Files on their way in. Most are paths. An attachment dragged from a mail
//! program is not a file yet: the program hands over its name and contents
//! (`windows_drop.rs`), or writes it where we say (`macos_open.rs`). It is
//! then opened from memory and leaves nothing behind (D-029).

use std::path::{Path, PathBuf};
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

/// Whether a file is in a folder where a mail program puts attachments for
/// a while: Apple Mail drags such a file, and all of them open one on a
/// double click. It is an attachment to the reader, and gone some day.
pub fn is_temporary(path: &Path) -> bool {
    // Split here, since the name may come from a file of another system.
    let path = path.to_string_lossy().to_lowercase();
    let mut folders: Vec<&str> = path.split(['/', '\\']).collect();
    folders.pop();
    let one = |name: &str| folders.contains(&name);
    one("mail downloads")
        || one("com.microsoft.outlook")
        || one("content.outlook")
        || folders.windows(2).any(|f| f == ["olk", "attachments"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_mail_programs_are_temporary() {
        for path in [
            "/Users/a/Library/Containers/com.apple.mail/Data/Library/Mail Downloads/6A28/b.pdf",
            "/Users/a/Library/Containers/com.microsoft.Outlook/Data/tmp/b.pdf",
            r"C:\Users\a\AppData\Local\Microsoft\Windows\INetCache\Content.Outlook\X1\b.pdf",
            r"C:\Users\a\AppData\Local\Microsoft\Olk\Attachments\ooa-1\b.pdf",
        ] {
            assert!(is_temporary(Path::new(path)), "{path}");
        }
        for path in [
            "/Users/a/Downloads/b.pdf",
            "/Users/a/Documents/Mail Downloads",
            r"C:\Users\a\Attachments\b.pdf",
        ] {
            assert!(!is_temporary(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn names_are_never_paths() {
        assert_eq!(shown_name("Årsrapport.pdf"), "Årsrapport.pdf");
        assert_eq!(shown_name("..\\..\\a/b\\c.pdf"), "c.pdf");
        assert_eq!(shown_name("a\n\u{0}.pdf "), "a.pdf");
        assert_eq!(shown_name("mapp/"), crate::strings::ATTACHMENT.get());
    }
}
