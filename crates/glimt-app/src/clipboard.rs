//! Text to and from the system clipboard.
//!
//! eframe can do this itself, but then brings code for pictures along (TIFF,
//! JPEG and PNG on macOS) that Glimt never uses, 0.7 MB of it (D-025). Without
//! that, egui-winit has a clipboard of its own that only works inside the
//! program. What it pastes is replaced here by what the system has.

use eframe::egui::{Event, OutputCommand};

/// Kept in egui-winit's own clipboard. It reports a paste only when that is
/// not empty; what it holds does not matter.
const FILLED: &str = "x";

/// The clipboard of the system.
pub trait System {
    fn text(&mut self) -> Result<String, String>;
    /// `share` lets the system pass it on to the user's other devices.
    fn set_text(&mut self, text: String, share: bool) -> Result<(), String>;
}

impl System for arboard::Clipboard {
    fn text(&mut self) -> Result<String, String> {
        match self.get_text() {
            Ok(text) => Ok(text),
            // Empty, or holds something other than text.
            Err(arboard::Error::ContentNotAvailable) => Ok(String::new()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Unless `share`, it stays on this computer (D-033).
    #[cfg(windows)]
    fn set_text(&mut self, text: String, share: bool) -> Result<(), String> {
        use arboard::SetExtWindows;
        if share {
            return self.set().text(text).map_err(|e| e.to_string());
        }
        self.set().exclude_from_cloud().text(text).map_err(|e| {
            // It may be there, but without the mark.
            let _ = self.clear();
            e.to_string()
        })
    }

    #[cfg(target_os = "macos")]
    fn set_text(&mut self, text: String, share: bool) -> Result<(), String> {
        crate::macos_open::copy(&text, share)
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn set_text(&mut self, text: String, _: bool) -> Result<(), String> {
        arboard::Clipboard::set_text(self, text).map_err(|e| e.to_string())
    }
}

/// Stands between egui and the system.
pub struct Clipboard {
    /// None if the system has no clipboard: copying then works inside Glimt.
    system: Option<Box<dyn System>>,
    filled: bool,
}

impl Clipboard {
    pub fn open() -> Self {
        match arboard::Clipboard::new() {
            Ok(system) => Self::over(Some(Box::new(system))),
            Err(e) => {
                eprintln!("glimt: no clipboard: {e}");
                Self::over(None)
            }
        }
    }

    fn over(system: Option<Box<dyn System>>) -> Self {
        Self {
            system,
            filled: false,
        }
    }

    /// Before egui sees the input: pastes what the system has.
    pub fn paste(&mut self, events: &mut Vec<Event>) {
        let Some(system) = &mut self.system else {
            return;
        };
        events.retain_mut(|event| {
            let Event::Paste(text) = event else {
                return true;
            };
            match system.text() {
                Ok(found) => *text = found.replace("\r\n", "\n"),
                Err(e) => {
                    eprintln!("glimt: could not paste: {e}");
                    return false;
                }
            }
            !text.is_empty()
        });
    }

    /// After egui has run: gives the system what was copied.
    pub fn copy(&mut self, commands: &mut Vec<OutputCommand>, share: bool) {
        let Some(system) = &mut self.system else {
            return;
        };
        for command in commands.iter_mut() {
            if let OutputCommand::CopyText(text) = command {
                let copied = std::mem::replace(text, FILLED.into());
                if let Err(e) = system.set_text(copied, share) {
                    eprintln!("glimt: could not copy: {e}");
                }
            }
        }
        if !self.filled {
            self.filled = true;
            commands.push(OutputCommand::CopyText(FILLED.into()));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Never the real one: tests must not touch what the user has copied.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Option<String>>>);

    impl System for Fake {
        fn text(&mut self) -> Result<String, String> {
            self.0.lock().unwrap().clone().ok_or("locked".into())
        }
        fn set_text(&mut self, text: String, _: bool) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(text);
            Ok(())
        }
    }

    fn pasted(clipboard: &mut Clipboard) -> Vec<Event> {
        let mut events = vec![Event::Paste(FILLED.into()), Event::Copy];
        clipboard.paste(&mut events);
        events
    }

    #[test]
    fn copies_to_and_pastes_from_the_system() {
        let system = Fake::default();
        let mut clipboard = Clipboard::over(Some(Box::new(system.clone())));

        // The first frame makes pasting possible without touching the system.
        let mut commands = vec![];
        clipboard.copy(&mut commands, false);
        assert_eq!(commands, [OutputCommand::CopyText(FILLED.into())]);
        assert_eq!(*system.0.lock().unwrap(), None);

        let mut commands = vec![OutputCommand::CopyText("två\nrader".into())];
        clipboard.copy(&mut commands, false);
        assert_eq!(system.0.lock().unwrap().as_deref(), Some("två\nrader"));
        assert_eq!(commands, [OutputCommand::CopyText(FILLED.into())]);

        // Another program copies something.
        *system.0.lock().unwrap() = Some("från\r\nannat".into());
        assert_eq!(
            pasted(&mut clipboard),
            [Event::Paste("från\nannat".into()), Event::Copy]
        );
    }

    #[test]
    fn pastes_nothing_when_there_is_no_text() {
        let system = Fake::default();
        let mut clipboard = Clipboard::over(Some(Box::new(system.clone())));
        assert_eq!(pasted(&mut clipboard), [Event::Copy], "cannot be read");
        *system.0.lock().unwrap() = Some(String::new());
        assert_eq!(pasted(&mut clipboard), [Event::Copy], "empty");
    }

    #[test]
    fn without_a_system_clipboard_copying_works_inside_glimt() {
        let mut clipboard = Clipboard::over(None);
        let mut commands = vec![OutputCommand::CopyText("text".into())];
        clipboard.copy(&mut commands, false);
        assert_eq!(commands, [OutputCommand::CopyText("text".into())]);
        assert_eq!(pasted(&mut clipboard).len(), 2);
    }
}
