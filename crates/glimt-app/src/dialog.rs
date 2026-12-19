//! The native "open file" dialog, without blocking the UI thread.

use crate::strings;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// A dialog that is open, or `None` inside when it is not.
#[derive(Default)]
pub struct FileDialog {
    result: Option<Receiver<Option<PathBuf>>>,
}

impl FileDialog {
    /// Shows the dialog attached to the window. Does nothing if already open.
    pub fn open(&mut self, frame: &eframe::Frame, ctx: &egui::Context) {
        if self.result.is_some() {
            return;
        }
        // macOS requires the panel to be created here, on the main thread;
        // the returned future may be awaited anywhere.
        let picked = rfd::AsyncFileDialog::new()
            .set_title(strings::DIALOG_TITLE)
            .add_filter(strings::DIALOG_FILTER, &["pdf"])
            .set_parent(frame)
            .pick_file();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let waiter = std::thread::Builder::new()
            .name("glimt-dialog".into())
            .spawn(move || {
                let path = pollster::block_on(picked).map(|f| f.path().to_path_buf());
                let _ = tx.send(path);
                ctx.request_repaint();
            });
        match waiter {
            Ok(_) => self.result = Some(rx),
            Err(e) => eprintln!("glimt: could not start dialog thread: {e}"),
        }
    }

    /// The chosen path, once, after the user confirms the dialog.
    pub fn take_result(&mut self) -> Option<PathBuf> {
        match self.result.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => None,
            Ok(path) => {
                self.result = None;
                path
            }
            Err(TryRecvError::Disconnected) => {
                self.result = None;
                None
            }
        }
    }
}
