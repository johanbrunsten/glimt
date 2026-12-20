//! The table of contents and links of real files, also broken ones.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::spawn;
use glimt_core::{Action, Event, MuPdfEngine, PdfDocument, PdfEngine, Source};
use std::time::Duration;

/// Three A4 pages (objects 10 to 12), the second cropped by 100 points all
/// around. `outline` is the body of objects from 20 on, `annots` goes on the
/// first page.
fn pdf(outline: &str, annots: &str) -> Vec<u8> {
    format!(
        "%PDF-1.4\n\
         1 0 obj\n<< /Type /Catalog /Pages 2 0 R /Outlines 20 0 R\n\
         /Dests << /kapitel [11 0 R /XYZ 100 642 0] >> >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [10 0 R 11 0 R 12 0 R] /Count 3\n\
         /MediaBox [0 0 595 842] >>\nendobj\n\
         10 0 obj\n<< /Type /Page /Parent 2 0 R /Annots [{annots}] >>\nendobj\n\
         11 0 obj\n<< /Type /Page /Parent 2 0 R /CropBox [100 100 495 742] >>\nendobj\n\
         12 0 obj\n<< /Type /Page /Parent 2 0 R >>\nendobj\n\
         {outline}trailer\n<< /Root 1 0 R >>\n"
    )
    .into_bytes()
}

fn link(action: &str) -> String {
    format!("<< /Type /Annot /Subtype /Link /Rect [50 742 150 762] {action} >>\n")
}

fn uri(address: &str) -> String {
    link(&format!("/A << /S /URI /URI ({address}) >>"))
}

fn open(data: &[u8]) -> impl PdfDocument {
    MuPdfEngine.open(Source::Bytes(data), None).unwrap()
}

fn to(page: usize, y: f32) -> Option<Action> {
    Some(Action::Page { page, y: Some(y) })
}

const OUTLINE: &str = "\
    20 0 obj\n<< /First 21 0 R /Last 25 0 R >>\nendobj\n\
    21 0 obj\n<< /Title (Inledning) /Next 22 0 R /Dest [10 0 R /XYZ 0 742 0] >>\nendobj\n\
    22 0 obj\n<< /Title <FEFF00C50074006700E400720064> /Next 25 0 R /First 23 0 R /Last 24 0 R\n\
    /Count 2 /Dest /kapitel >>\nendobj\n\
    23 0 obj\n<< /Next 24 0 R /Dest [12 0 R /Fit] >>\nendobj\n\
    24 0 obj\n<< /Title (Utan plats) >>\nendobj\n\
    25 0 obj\n<< /Title (Fel plats) /Dest /finns_inte >>\nendobj\n";

#[test]
fn outline_in_order_with_missing_parts() {
    let items = open(&pdf(OUTLINE, "")).outline().unwrap();
    let brief: Vec<_> = items
        .iter()
        .map(|i| (i.title.as_str(), i.depth, i.open))
        .collect();
    assert_eq!(
        brief,
        [
            ("Inledning", 0, false),
            ("Åtgärd", 0, true),
            // No title at all.
            ("", 1, false),
            ("Utan plats", 1, false),
            ("Fel plats", 0, false),
        ]
    );
    assert_eq!(items[0].action, to(0, 100.0));
    // Measured from the corner of the cropped page.
    assert_eq!(items[1].action, to(1, 100.0));
    assert!(matches!(
        items[2].action,
        Some(Action::Page { page: 2, .. })
    ));
    assert_eq!(items[3].action, None);
    assert_eq!(items[4].action, None);
}

#[test]
fn an_endless_outline_ends() {
    for outline in [
        "20 0 obj\n<< /First 21 0 R >>\nendobj\n21 0 obj\n<< /Title (a) /Next 21 0 R >>\nendobj\n",
        "20 0 obj\n<< /First 21 0 R >>\nendobj\n21 0 obj\n<< /Title (a) /First 20 0 R >>\nendobj\n",
        "20 0 obj\n<< /First 21 0 R >>\nendobj\n21 0 obj\n<< /Title (a) /First 21 0 R >>\nendobj\n",
        "20 0 obj\n(skräp)\nendobj\n",
    ] {
        let doc = open(&pdf(outline, ""));
        if let Ok(items) = doc.outline() {
            assert!(items.len() <= 100_000);
        }
        assert_eq!(doc.page_count().unwrap(), 3);
    }
}

#[test]
fn links_with_their_places_and_targets() {
    let annots = [
        link("/Dest [12 0 R /XYZ 0 500 0]"),
        uri("https://example.com/a?b=1"),
        uri("mailto:nn@example.com"),
        uri("javascript:alert(1)"),
        link("/A << /S /JavaScript /JS (app.alert\\(1\\)) >>"),
        link("/A << /S /Launch /F (calc.exe) >>"),
        link("/Dest /finns_inte"),
        link("/Dest [99 0 R /Fit]"),
        link("/A << /S /GoTo /D (kapitel) >>"),
    ];
    let doc = open(&pdf("", &annots.concat()));
    let links = doc.links(0).unwrap();
    assert!(links.iter().all(|l| l.area == (50.0, 80.0, 150.0, 100.0)));
    assert!(links[0].contains((60.0, 90.0)) && !links[0].contains((60.0, 110.0)));

    let mut pages = Vec::new();
    let mut addresses = Vec::new();
    for link in &links {
        match &link.action {
            Action::Page { page, .. } => pages.push(*page),
            Action::Uri(uri) => addresses.push(uri.as_str()),
        }
    }
    pages.sort_unstable();
    // MuPDF takes a page that does not exist for the first.
    assert_eq!(pages, [0, 1, 2]);
    addresses.sort_unstable();
    // What may be opened is for the app to decide; here only that scripts
    // never turn into something else.
    let (files, others): (Vec<&str>, Vec<&str>) =
        addresses.iter().partition(|a| a.starts_with("file:"));
    assert_eq!(
        others,
        [
            "https://example.com/a?b=1",
            "javascript:alert(1)",
            "mailto:nn@example.com"
        ]
    );
    assert!(files.iter().all(|f| f.contains("calc.exe")), "{files:?}");
    assert!(doc.links(1).unwrap().is_empty());
    assert!(doc.links(3).is_err());
}

#[test]
fn they_arrive_from_the_worker() {
    let path = std::env::temp_dir().join(format!("glimt-{}-links.pdf", std::process::id()));
    std::fs::write(&path, pdf(OUTLINE, &uri("https://example.com/"))).unwrap();
    let w = spawn(MuPdfEngine, path.clone());
    let (mut outline, mut links, mut indexed) = (None, None, false);
    while outline.is_none() || links.is_none() || !indexed {
        match w.wait_event(Duration::from_secs(30)).unwrap() {
            Event::Opened { .. } => w.want_links(vec![0]),
            Event::Outline { items, .. } => outline = Some(items.len()),
            Event::Links { page, links: found } => links = Some((page, found.len())),
            Event::Indexed { .. } => indexed = true,
            _ => {}
        }
    }
    assert_eq!((outline, links), (Some(5), Some((0, 1))));
    assert!(w.indexed(2).is_some() && w.indexed(3).is_none());
    drop(w);
    let _ = std::fs::remove_file(path);
}
