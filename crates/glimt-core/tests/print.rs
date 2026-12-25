//! Pages drawn for a printer.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use glimt_core::selftest::SELFTEST_PDF;
use glimt_core::{finish_threads, Detail, DocumentWorker, EngineError, Event, Input};
use glimt_core::{MuPdfEngine, PageSize, Strip};
use std::path::Path;
use std::time::Duration;

const LONG: Duration = Duration::from_secs(30);

fn open(input: Input) -> DocumentWorker {
    let worker = DocumentWorker::spawn(MuPdfEngine, input, || {}).unwrap();
    while !matches!(worker.wait_event(LONG).unwrap(), Event::Opened { .. }) {}
    worker
}

fn search_pdf() -> Input {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/search.pdf");
    Input::File(path)
}

fn strips(strips: impl Iterator<Item = Result<Strip, EngineError>>) -> Vec<Strip> {
    strips.map(Result::unwrap).collect()
}

#[test]
fn text_is_grey_sharp_and_on_the_paper() {
    let worker = open(search_pdf());
    let printer = worker.printer().unwrap();
    let page = strips(printer.page(0, PageSize::A4, Detail::Paper(Some(600))));
    assert_eq!(page.len(), 1);
    let (left, top, right, bottom) = page[0].area;
    assert!(left > 0.0 && top > 0.0 && right < 595.0 && bottom < 842.0);
    assert!(page[0].grey);
    assert_eq!(page[0].pixels.len() as u32, page[0].width * page[0].height);
    // 600 dots to the inch, with black among them.
    let dpi = page[0].width as f32 / (right - left) * 72.0;
    assert!((dpi - 600.0).abs() < 1.0, "{dpi}");
    assert!(page[0].pixels.contains(&0));
}

#[test]
fn colour_is_kept() {
    let worker = open(Input::Memory(SELFTEST_PDF.to_vec()));
    let printer = worker.printer().unwrap();
    let page = strips(printer.page(0, PageSize::A4, Detail::Preview));
    assert!(page.iter().any(|s| !s.grey));
}

#[test]
fn printing_goes_on_when_the_document_is_closed() {
    let worker = open(search_pdf());
    let printer = worker.printer().unwrap();
    drop(worker);
    for page in [2, 1, 0] {
        assert!(!strips(printer.page(page, PageSize::A4, Detail::Preview)).is_empty());
    }
    drop(printer);
    assert!(finish_threads(LONG));
}

#[test]
fn a_page_that_is_missing_or_given_up_does_not_stop_the_next() {
    let worker = open(search_pdf());
    let printer = worker.printer().unwrap();
    let mut missing = printer.page(99, PageSize::A4, Detail::Preview);
    assert!(matches!(
        missing.next(),
        Some(Err(EngineError::PageOutOfRange { .. }))
    ));
    assert!(missing.next().is_none());
    // Not waited for.
    drop(printer.page(0, PageSize::A4, Detail::Paper(None)));
    assert!(!strips(printer.page(1, PageSize::A4, Detail::Preview)).is_empty());
}
