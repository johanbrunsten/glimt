//! Text extraction, indexing and searching in real files.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{spawn, Worker};
use glimt_core::{
    CancelToken, DocumentWorker, Event, MuPdfEngine, PageHits, PageText, PdfDocument, PdfEngine,
    PreparedPage, Query, SearchProgress, Source,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(30);

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/search.pdf")
}

fn open(path: &Path) -> Worker {
    let worker = spawn(MuPdfEngine, path.to_path_buf());
    assert!(matches!(
        worker.wait_event(WAIT),
        Some(Event::Opened { .. })
    ));
    worker
}

/// All progress of search `id` until it is finished.
fn results(worker: &DocumentWorker, id: u64) -> (Vec<PageHits>, SearchProgress) {
    let mut found = Vec::new();
    loop {
        match worker.wait_event(WAIT).expect("search did not finish") {
            Event::Search(mut progress) if progress.id == id => {
                found.append(&mut progress.found);
                if progress.finished {
                    return (found, progress);
                }
            }
            _ => {}
        }
    }
}

fn count(worker: &DocumentWorker, text: &str, whole_words: bool) -> usize {
    let id = worker.search(Query::new(text, whole_words), 0);
    let (found, progress) = results(worker, id);
    assert_eq!(progress.searched, progress.in_order);
    found.iter().map(|p| p.hits.len()).sum()
}

/// A document with "Sida N" and "ord" on each page.
struct Numbered(PathBuf);

impl Numbered {
    fn new(name: &str, pages: usize) -> Self {
        let mut data = String::from(
            "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n3 0 obj\n\
             << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
        );
        let kids: String = (0..pages).map(|i| format!("{} 0 R ", 2 * i + 4)).collect();
        data += &format!("2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {pages} >>\nendobj\n");
        for i in 0..pages {
            let text = format!("BT /F 12 Tf 50 700 Td (Sida {} ord) Tj ET", i + 1);
            let n = 2 * i + 4;
            data += &format!(
                "{n} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {} 0 R \
                 /Resources << /Font << /F 3 0 R >> >> >>\nendobj\n{} 0 obj\n<< /Length {} >>\n\
                 stream\n{text}\nendstream\nendobj\n",
                n + 1,
                n + 1,
                text.len()
            );
        }
        data += "trailer\n<< /Root 1 0 R >>\n";
        let file = format!("glimt-{}-{name}.pdf", std::process::id());
        let path = std::env::temp_dir().join(file);
        std::fs::write(&path, data).unwrap();
        Self(path)
    }
}

impl Drop for Numbered {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn finds_text_as_it_is_read() {
    let worker = open(&fixture());
    // Per page; the file has the same text on three pages.
    for (text, whole_words, expected) in [
        ("avloppsvatten", false, 2),
        ("AVLOPPS-VATTEN", false, 1),
        ("e-post", false, 1),
        ("epost", false, 1),
        ("åtgärder för översyn", false, 1),
        ("atgarder", false, 0),
        ("finansiering", false, 1),
        ("ﬁnansiering", false, 1),
        ("vår del", false, 1),
        ("var del", false, 0),
        ("far", false, 1),
        ("pump", false, 1),
        ("pump", true, 0),
        ("pumpstationen", true, 1),
    ] {
        assert_eq!(
            count(&worker, text, whole_words),
            3 * expected,
            "{text} {whole_words}"
        );
    }
}

fn prepared(index: usize) -> impl PreparedPage {
    let doc = MuPdfEngine.open(Source::Path(&fixture()), None).unwrap();
    doc.prepare_page(index, &CancelToken::default()).unwrap()
}

/// The found words are where the ink is, also on rotated and cropped pages.
#[test]
fn hits_are_where_the_words_are() {
    let query = Query::new("avloppsvatten", false).unwrap();
    for page in 0..3 {
        let page = prepared(page);
        let PageText { text, chars } = page.text().unwrap();
        let index = glimt_core::IndexedPage::new(text.clone());
        let hits = index.search(&query, 10);
        let text = PageText { text, chars };
        let scale = 4.0;
        let image = page
            .render(scale, page.size().pixels(scale), &CancelToken::default())
            .unwrap();

        // The second one is divided over two lines.
        let quads: Vec<_> = hits.iter().map(|h| text.quads(h.range())).collect();
        assert_eq!(quads.iter().map(Vec::len).collect::<Vec<_>>(), [1, 2]);
        for quad in quads.into_iter().flatten() {
            let (l, t, r, b) = quad.bounds();
            assert!(l >= 0.0 && t >= 0.0, "{quad:?}");
            assert!(r <= page.size().width && b <= page.size().height);
            let dark = |l: f32, t: f32, r: f32, b: f32| {
                let (mut dark, mut all) = (0, 0);
                for y in (t * scale) as u32..(b * scale) as u32 {
                    for x in (l * scale) as u32..(r * scale) as u32 {
                        all += 1;
                        dark += u32::from(image.pixel(x, y).is_some_and(|p| p[0] < 128));
                    }
                }
                f64::from(dark) / f64::from(all)
            };
            assert!(dark(l, t, r, b) > 0.08, "no text at {quad:?}");
            // Beside the start of the line there is nothing.
            let upright = r - l > b - t;
            let beside = if upright {
                dark(l - 8.0, t, l - 1.0, b)
            } else {
                dark(l, t - 8.0, r, t - 1.0)
            };
            let first_on_line = hits[0].start == 0;
            assert!(first_on_line);
            if quad == text.quads(hits[0].range())[0] {
                assert!(beside < 0.01, "text beside {quad:?}");
            }
        }
    }
}

#[test]
fn text_of_a_wanted_page_arrives() {
    let worker = open(&fixture());
    worker.want_text(vec![1]);
    loop {
        if let Event::Text { page, text } = worker.wait_event(WAIT).unwrap() {
            assert_eq!(page, 1);
            assert!(text.text.starts_with("Avloppsvatten leds"));
            assert_eq!(text.chars[0].0, 0);
            return;
        }
    }
}

#[test]
fn search_starts_at_the_given_page_and_covers_all() {
    let file = Numbered::new("order", 300);
    let worker = open(&file.0);
    let id = worker.search(Query::new("ord", true), 200);
    let mut pages = Vec::new();
    let mut in_order = 0;
    loop {
        let Event::Search(progress) = worker.wait_event(WAIT).unwrap() else {
            continue;
        };
        assert_eq!(progress.id, id);
        pages.extend(progress.found.iter().map(|p| p.page));
        assert!(progress.in_order >= in_order);
        in_order = progress.in_order;
        // Everything up to `in_order` has really been reported.
        for i in 0..in_order {
            assert!(pages.contains(&((200 + i) % 300)));
        }
        if progress.finished {
            break;
        }
    }
    pages.sort_unstable();
    assert_eq!(pages, (0..300).collect::<Vec<_>>());
    assert_eq!(count(&worker, "sida 137", true), 1);
    assert_eq!(count(&worker, "sida 1", false), 1 + 10 + 100);
}

/// Each keystroke replaces the search; only the last one matters.
#[test]
fn a_new_search_replaces_the_old_one() {
    let file = Numbered::new("replace", 200);
    let worker = open(&file.0);
    let mut id = 0;
    for text in ["s", "si", "sid", "sida", "sida 2", "sida 20"] {
        id = worker.search(Query::new(text, false), 0);
    }
    let (found, _) = results(&worker, id);
    let pages: Vec<_> = found.iter().map(|p| p.page).collect();
    assert_eq!(pages, [19, 199]);

    // Stopped: nothing more arrives for it.
    worker.search(Query::new("ord", false), 0);
    let stopped = worker.search(None, 0);
    while let Some(event) = worker.wait_event(Duration::from_millis(200)) {
        if let Event::Search(progress) = event {
            assert!(progress.id < stopped);
        }
    }
}

#[test]
fn the_whole_document_is_indexed_without_a_search() {
    let file = Numbered::new("index", 100);
    let worker = open(&file.0);
    loop {
        if let Event::Indexed { text, memory, .. } = worker.wait_event(WAIT).unwrap() {
            assert!(text > 100 * "Sida 1 ord".len());
            assert!(memory > text);
            return;
        }
    }
}

/// In the background the text is read too, also by several at once.
#[test]
fn documents_in_the_background_are_indexed() {
    let file = Numbered::new("background", 60);
    let workers: Vec<_> = (0..4).map(|_| open(&file.0)).collect();
    for worker in &workers {
        worker.set_background(true);
    }
    for worker in &workers {
        while !matches!(worker.wait_event(WAIT).unwrap(), Event::Indexed { .. }) {}
        assert_eq!(count(worker, "sida 37", true), 1);
    }
}
