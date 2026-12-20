//! Shared by the tests that run a [`DocumentWorker`].

use glimt_core::{finish_threads, DocumentWorker, PdfEngine};
use std::ops::Deref;
use std::path::PathBuf;
use std::time::Duration;

/// A worker whose threads have ended when the test is over, so that none of
/// them is inside MuPDF when the test program ends (decision D-017).
pub struct Worker(DocumentWorker, #[allow(dead_code)] Finish);

struct Finish;

impl Drop for Finish {
    // Fields are dropped in order, so the worker is already closed.
    fn drop(&mut self) {
        let finished = finish_threads(Duration::from_secs(30));
        assert!(finished || std::thread::panicking(), "threads still run");
    }
}

impl Deref for Worker {
    type Target = DocumentWorker;
    fn deref(&self) -> &DocumentWorker {
        &self.0
    }
}

pub fn spawn<E: PdfEngine + Send + 'static>(engine: E, path: PathBuf) -> Worker {
    let worker = DocumentWorker::spawn(engine, path, || {}).unwrap();
    Worker(worker, Finish)
}
