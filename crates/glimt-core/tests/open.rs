//! Opening real files through the worker thread: the good case, every error
//! the UI distinguishes, passwords, and damaged input.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use glimt_core::selftest::SELFTEST_PDF;
use glimt_core::{
    DocumentWorker, EngineError, Event, MuPdfEngine, PageSize, PdfDocument, PdfEngine, RgbaImage,
    Source,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const FIT: (u32, u32) = (596, 2000);

/// A directory removed at the end of the test.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("glimt-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn worker(path: &Path) -> DocumentWorker {
    let w = DocumentWorker::spawn(MuPdfEngine, path.to_path_buf(), || {}).unwrap();
    w.render_fit(0, FIT);
    w
}

fn next(w: &DocumentWorker) -> Event {
    w.wait_event(Duration::from_secs(30))
        .expect("worker sent no event")
}

fn open_error(path: &Path) -> EngineError {
    match next(&worker(path)) {
        Event::Failed(e) => e,
        other => panic!("expected failure, got {other:?}"),
    }
}

fn encrypted() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/encrypted.pdf")
}

#[test]
fn opens_and_renders_first_page_from_non_ascii_path() {
    let dir = TempDir::new("åäö mapp");
    let w = worker(&dir.file("Årsrapport för Öland 日本.pdf", SELFTEST_PDF));
    assert!(matches!(next(&w), Event::Opened { page_count: 1, .. }));
    let Event::Rendered(page) = next(&w) else {
        panic!("not rendered")
    };
    // 298x420 pt in a 596 px wide box: exactly twice the size.
    assert_eq!((page.image.width, page.image.height), (596, 840));
    let amber = page.image.pixel(100, 180).unwrap();
    assert!(amber[0] > 200 && amber[2] < 80, "{amber:?}");
}

#[test]
fn distinguishes_open_errors() {
    let dir = TempDir::new("errors");
    assert!(matches!(
        open_error(&dir.0.join("missing.pdf")),
        EngineError::NotFound
    ));
    assert!(matches!(open_error(&dir.0), EngineError::NotPdf));
    assert!(matches!(
        open_error(&dir.file("empty.pdf", b"")),
        EngineError::Empty
    ));
    assert!(matches!(
        open_error(&dir.file("text.pdf", b"This is not a PDF at all.\n")),
        EngineError::NotPdf
    ));
    assert!(matches!(
        open_error(&dir.file("stub.pdf", b"%PDF-1.7\n")),
        EngineError::Open(_)
    ));
}

#[cfg(unix)]
#[test]
fn unreadable_file_is_access_denied() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("denied");
    let path = dir.file("secret.pdf", SELFTEST_PDF);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(matches!(open_error(&path), EngineError::AccessDenied));
}

#[test]
fn password_wrong_then_right() {
    let w = worker(&encrypted());
    assert!(matches!(next(&w), Event::NeedsPassword { retry: false }));
    w.submit_password("fel".into());
    assert!(matches!(next(&w), Event::NeedsPassword { retry: true }));
    w.submit_password("nul\0byte".into());
    assert!(matches!(next(&w), Event::NeedsPassword { retry: true }));
    w.submit_password("glimt".into());
    assert!(matches!(next(&w), Event::Opened { page_count: 1, .. }));
    // The render requested before the password was known still happens, and
    // the decrypted page has text on it.
    let Event::Rendered(page) = next(&w) else {
        panic!("not rendered")
    };
    let dark = page.image.pixels.chunks(4).filter(|p| p[0] < 100).count();
    assert!(dark > 1000, "only {dark} dark pixels");
}

/// Truncating at every length must give a page or an error, never a panic
/// or a hang.
#[test]
fn survives_truncation() {
    let dir = TempDir::new("truncated");
    let mut opened = 0;
    for len in (1..SELFTEST_PDF.len()).step_by(7) {
        let path = dir.file("t.pdf", &SELFTEST_PDF[..len]);
        match next(&worker(&path)) {
            Event::Opened { .. } => opened += 1,
            Event::Failed(EngineError::Panicked(m)) => panic!("panicked at {len}: {m}"),
            Event::Failed(_) => {}
            other => panic!("unexpected at {len}: {other:?}"),
        }
    }
    assert!(opened > 0, "repair never succeeded");
}

struct PanickingEngine;
struct PanickingDocument;

impl PdfEngine for PanickingEngine {
    type Document = PanickingDocument;
    fn open(&self, source: Source<'_>, _: Option<&str>) -> Result<Self::Document, EngineError> {
        match source {
            Source::Path(p) if p == Path::new("open") => panic!("boom"),
            _ => Ok(PanickingDocument),
        }
    }
}

impl PdfDocument for PanickingDocument {
    fn page_count(&self) -> Result<usize, EngineError> {
        Ok(2)
    }
    fn page_size(&self, _: usize) -> Result<PageSize, EngineError> {
        Ok(PageSize {
            width: 1.0,
            height: 1.0,
        })
    }
    fn render_page(&self, index: usize, _: f32) -> Result<RgbaImage, EngineError> {
        assert!(index != 0, "bad page");
        Ok(RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![255; 4],
        })
    }
}

#[test]
fn panics_cost_one_job_only() {
    let w = DocumentWorker::spawn(PanickingEngine, "open".into(), || {}).unwrap();
    assert!(matches!(next(&w), Event::Failed(EngineError::Panicked(m)) if m == "boom"));

    let w = DocumentWorker::spawn(PanickingEngine, "page".into(), || {}).unwrap();
    assert!(matches!(next(&w), Event::Opened { page_count: 2, .. }));
    w.render_fit(0, (10, 10));
    assert!(matches!(
        next(&w),
        Event::PageFailed {
            page: 0,
            error: EngineError::Panicked(_)
        }
    ));
    w.render_fit(1, (10, 10));
    assert!(matches!(next(&w), Event::Rendered(_)));
}
