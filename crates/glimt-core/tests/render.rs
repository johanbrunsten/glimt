//! Tiles, cancellation and scheduling.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::spawn;
use glimt_core::selftest::SELFTEST_PDF;
use glimt_core::{
    CancelToken, DocumentWorker, EngineError, Event, MuPdfEngine, PageSize, PageText, PdfDocument,
    PdfEngine, PixelRect, PreparedPage, RenderJob, RgbaImage, Source,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

fn rect(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

/// A one-page PDF with the given content stream.
fn pdf(content: &str) -> Vec<u8> {
    // No xref table: MuPDF rebuilds it.
    format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] \
         /Contents 4 0 R >>\nendobj\n\
         4 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n\
         trailer\n<< /Root 1 0 R >>\n",
        content.len()
    )
    .into_bytes()
}

#[test]
fn tiles_join_into_exactly_the_whole_page() {
    let doc = MuPdfEngine.open(Source::Bytes(SELFTEST_PDF), None).unwrap();
    let cancel = CancelToken::default();
    let page = doc.prepare_page(0, &cancel).unwrap();
    let scale = 2.37;
    let all = page.size().pixels(scale);
    let whole = page.render(scale, all, &cancel).unwrap();
    assert_eq!((whole.width, whole.height), (all.width, all.height));

    const SIDE: u32 = 256;
    for y in (0..all.height).step_by(SIDE as usize) {
        for x in (0..all.width).step_by(SIDE as usize) {
            let area = rect(x, y, SIDE.min(all.width - x), SIDE.min(all.height - y));
            let tile = page.render(scale, area, &cancel).unwrap();
            for ty in 0..area.height {
                for tx in 0..area.width {
                    assert_eq!(
                        tile.pixel(tx, ty),
                        whole.pixel(x + tx, y + ty),
                        "({}, {})",
                        x + tx,
                        y + ty
                    );
                }
            }
        }
    }
}

/// Cancels at many points of a page drawn inside nested clips. Cancelling
/// with a clip open used to be able to end the process; see `mupdf_raw`.
#[test]
fn cancelling_inside_clips_is_harmless() {
    let mut content = String::from("q 10 10 380 380 re W n q 20 20 m 380 20 l 200 380 l h W n\n");
    for i in 0..1_000 {
        let (x, y) = (i % 350, (i * 7) % 350);
        content += &format!("{x} {y} m {} {} {} {y} {y} {x} c S\n", y + 50, x, x + 40);
    }
    content += "Q Q\n";
    let data = pdf(&content);
    let doc = MuPdfEngine.open(Source::Bytes(&data), None).unwrap();
    let page = doc.prepare_page(0, &CancelToken::default()).unwrap();
    let area = page.size().pixels(3.0);

    let t = Instant::now();
    page.render(3.0, area, &CancelToken::default()).unwrap();
    let full = t.elapsed();

    let mut cancelled = 0;
    for step in 0..20 {
        let cancel = CancelToken::default();
        let result = std::thread::scope(|s| {
            let job = s.spawn(|| page.render(3.0, area, &cancel));
            std::thread::sleep(full * step / 20);
            cancel.cancel();
            job.join().unwrap()
        });
        match result {
            Err(EngineError::Cancelled) => cancelled += 1,
            Ok(_) => {}
            Err(e) => panic!("{e}"),
        }
    }
    assert!(cancelled > 10, "only {cancelled} of 20 were cancelled");

    // Cancelled before it starts, when interpreting as well.
    let cancel = CancelToken::default();
    cancel.cancel();
    assert!(matches!(
        doc.prepare_page(0, &cancel),
        Err(EngineError::Cancelled)
    ));
}

#[test]
fn clips_left_open_by_the_page_are_harmless() {
    let data = pdf("q 10 10 380 380 re W n q 20 20 300 300 re W n 1 0 0 rg 0 0 400 400 re f");
    let doc = MuPdfEngine.open(Source::Bytes(&data), None).unwrap();
    let image = doc.render_page(0, 1.0).unwrap();
    assert_eq!(image.pixel(200, 200), Some([255, 0, 0, 255]));
    assert_eq!(image.pixel(5, 5), Some([255, 255, 255, 255]));
}

/// An engine whose pages take as long to render as the test decides.
#[derive(Clone, Default)]
struct SlowEngine(Arc<Slow>);

#[derive(Default)]
struct Slow {
    open_gate: Mutex<bool>,
    changed: Condvar,
    cancelled: AtomicUsize,
    finished: AtomicUsize,
    /// Page numbers, in the order they were prepared.
    prepared: Mutex<Vec<usize>>,
}

impl Slow {
    fn prepared(&self) -> Vec<usize> {
        self.prepared.lock().unwrap().clone()
    }
}

struct SlowDocument(Arc<Slow>);
struct SlowPage(Arc<Slow>);

impl PdfEngine for SlowEngine {
    type Document = SlowDocument;
    fn open(&self, _: Source<'_>, _: Option<&str>) -> Result<SlowDocument, EngineError> {
        Ok(SlowDocument(self.0.clone()))
    }
}

impl PdfDocument for SlowDocument {
    type Page = SlowPage;
    fn page_count(&self) -> Result<usize, EngineError> {
        Ok(100)
    }
    fn page_size(&self, _: usize) -> Result<PageSize, EngineError> {
        Ok(PageSize::A4)
    }
    fn prepare_page(&self, page: usize, _: &CancelToken) -> Result<SlowPage, EngineError> {
        self.0.prepared.lock().unwrap().push(page);
        Ok(SlowPage(self.0.clone()))
    }
}

impl PreparedPage for SlowPage {
    fn text(&self) -> Result<PageText, EngineError> {
        Ok(PageText::default())
    }

    fn size(&self) -> PageSize {
        PageSize::A4
    }
    fn render(&self, _: f32, _: PixelRect, c: &CancelToken) -> Result<RgbaImage, EngineError> {
        let mut open = self.0.open_gate.lock().unwrap();
        while !*open {
            if c.is_cancelled() {
                self.0.cancelled.fetch_add(1, Ordering::SeqCst);
                return Err(EngineError::Cancelled);
            }
            let wait = Duration::from_millis(1);
            open = self.0.changed.wait_timeout(open, wait).unwrap().0;
        }
        self.0.finished.fetch_add(1, Ordering::SeqCst);
        Ok(RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![255; 4],
        })
    }
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn rendered(w: &DocumentWorker) -> RenderJob {
    loop {
        match w.wait_event(Duration::from_secs(30)) {
            Some(Event::Rendered { job, .. }) => return job,
            Some(
                Event::Opened { .. }
                | Event::Sizes { .. }
                | Event::Outline { .. }
                | Event::Pictures { .. }
                | Event::Indexed { .. },
            ) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn unwanted_jobs_are_cancelled_and_nothing_is_done_twice() {
    let engine = SlowEngine::default();
    let slow = engine.0.clone();
    let w = spawn(engine, "x".into());
    let job = |page| RenderJob::new(page, 1.0, rect(0, 0, 10, 10));

    // Scroll past page 1 while it is being rendered.
    w.want(vec![job(1)]);
    until("page 1 prepared", || slow.prepared().contains(&1));
    std::thread::sleep(Duration::from_millis(20));
    // Indexing waits while a page is being rendered.
    let before = slow.prepared();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(slow.prepared(), before);
    w.want(vec![job(2)]);
    until("page 1 cancelled", || {
        slow.cancelled.load(Ordering::SeqCst) == 1
    });

    // Repeating the wish, as the UI does every frame, changes nothing.
    for _ in 0..50 {
        w.want(vec![job(2)]);
    }
    *slow.open_gate.lock().unwrap() = true;
    slow.changed.notify_all();
    until("page 2 finished", || {
        slow.finished.load(Ordering::SeqCst) == 1
    });
    // Done but not received yet: still not repeated.
    for _ in 0..50 {
        w.want(vec![job(2)]);
    }
    assert_eq!(rendered(&w), job(2));
    assert_eq!(slow.finished.load(Ordering::SeqCst), 1);

    // Received, then wanted again (evicted by the UI): done again, from the
    // page that is still prepared.
    w.want(vec![job(2)]);
    assert_eq!(rendered(&w), job(2));
    // Afterwards the rest are indexed, also without preparing a page twice.
    until("indexed", || slow.prepared().len() >= 100);
    let mut prepared = slow.prepared();
    prepared.sort_unstable();
    assert_eq!(prepared, (0..100).collect::<Vec<_>>());
}

#[test]
fn reports_every_page_size() {
    let w = spawn(SlowEngine::default(), "x".into());
    let mut known = 1;
    while known < 100 {
        match w.wait_event(Duration::from_secs(30)) {
            Some(Event::Sizes { first, sizes }) => {
                assert_eq!(first, known);
                known += sizes.len();
            }
            Some(Event::Opened { page_count, .. }) => assert_eq!(page_count, 100),
            Some(Event::Outline { .. } | Event::Pictures { .. } | Event::Indexed { .. }) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(known, 100);
}

/// Pictures are found where they are seen: the second is cropped.
#[test]
fn finds_pictures() {
    let content = "q 300 0 0 200 60 420 cm /I Do Q \
                   q 400 520 100 60 re W n 200 0 0 125 350 480 cm /I Do Q 0 0 50 50 re f";
    let pdf = format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R\n\
         /Resources << /XObject << /I 5 0 R >> >> >>\nendobj\n\
         4 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n\
         5 0 obj\n<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8\n\
         /ColorSpace /DeviceGray /Length 1 >>\nstream\nA\nendstream\nendobj\n\
         trailer\n<< /Root 1 0 R >>\n",
        content.len()
    );
    let doc = MuPdfEngine
        .open(Source::Bytes(pdf.as_bytes()), None)
        .unwrap();
    let page = doc.prepare_page(0, &CancelToken::default()).unwrap();
    let mut found: Vec<_> = page.pictures().unwrap();
    found.iter_mut().for_each(|a| {
        *a = (a.0.round(), a.1.round(), a.2.round(), a.3.round());
    });
    assert_eq!(
        found,
        [(60.0, 222.0, 360.0, 422.0), (400.0, 262.0, 500.0, 322.0)]
    );
}

/// A JPEG 2000 image with more parts than it declares. The OpenJPEG that
/// MuPDF 1.27.2 comes with writes outside its memory; `vendor/mupdf-sys.patch`
/// fixes that. Without the patch this usually ends the test program.
/// The image is from pdf.js (`bug_jpx.pdf`, Apache-2.0).
#[test]
fn survives_a_damaged_jpeg_2000_image() {
    const IMAGE: &str = "\
    ff4fff5100290000000000800000004000000000000000000000004000000040000000000000\
    00000001070101ff52000c00000001000004040001ff5c00044040ff64002500014372656174\
    6564206279204f70656e4a5045472076657273696f6e20322e352e34ff55000c004000000100\
    00000100ff90000a00000000001b0000ff93df8050115054afff7fe989607fff90000a000000\
    00000e0100ff93ff90000a00000000000e0200ff93ff90000a00010000001b0001ff93df8050\
    115054afff7fe989607fffd9";
    let pdf = format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R\n\
         /Resources << /XObject << /I 5 0 R >> >> >>\nendobj\n\
         4 0 obj\n<< /Length 29 >>\nstream\nq 128 0 0 64 20 20 cm /I Do Q\nendstream\nendobj\n\
         5 0 obj\n<< /Type /XObject /Subtype /Image /Width 128 /Height 64 /BitsPerComponent 8\n\
         /ColorSpace /DeviceGray /Filter [/ASCIIHexDecode /JPXDecode] /Length {} >>\n\
         stream\n{IMAGE}>\nendstream\nendobj\n\
         trailer\n<< /Root 1 0 R >>\n",
        IMAGE.len() + 1
    );
    for _ in 0..40 {
        let doc = MuPdfEngine
            .open(Source::Bytes(pdf.as_bytes()), None)
            .unwrap();
        let token = CancelToken::default();
        let page = doc.prepare_page(0, &token).unwrap();
        let image = page.render(2.0, rect(0, 0, 400, 400), &token).unwrap();
        assert_eq!(image.width, 400);
    }
}

/// A few hundred bytes that ask for 40,000 x 40,000 pixels in four colours.
#[test]
fn refuses_to_use_gigabytes_of_memory() {
    let pdf = "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R\n\
         /Resources << /XObject << /I 5 0 R >> >> >>\nendobj\n\
         4 0 obj\n<< /Length 30 >>\nstream\nq 200 0 0 200 0 0 cm /I Do Q  \nendstream\nendobj\n\
         5 0 obj\n<< /Type /XObject /Subtype /Image /Width 40000 /Height 40000\n\
         /BitsPerComponent 8 /ColorSpace /DeviceCMYK /Length 4 >>\n\
         stream\nABCD\nendstream\nendobj\n\
         trailer\n<< /Root 1 0 R >>\n";
    let doc = MuPdfEngine
        .open(Source::Bytes(pdf.as_bytes()), None)
        .unwrap();
    let token = CancelToken::default();
    let page = doc.prepare_page(0, &token).unwrap();
    let t = Instant::now();
    // With or without the image: what matters is that it ends, and soon.
    let _ = page.render(200.0, rect(0, 0, 500, 500), &token);
    assert!(t.elapsed() < Duration::from_secs(10));
}

/// One page filled by a JPEG image of 900 x 900 pixels, as from a scanner.
fn scanned() -> Vec<u8> {
    const IMAGE: &[u8] = include_bytes!("data/scan.jpg");
    let head = format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 600] /Contents 4 0 R\n\
         /Resources << /XObject << /I 5 0 R >> >> >>\nendobj\n\
         4 0 obj\n<< /Length 30 >>\nstream\nq 600 0 0 600 0 0 cm /I Do Q  \nendstream\nendobj\n\
         5 0 obj\n<< /Type /XObject /Subtype /Image /Width 900 /Height 900 /BitsPerComponent 8\n\
         /ColorSpace /DeviceRGB /Filter /DCTDecode /Length {} >>\nstream\n",
        IMAGE.len()
    );
    let tail: &[u8] = b"\nendstream\nendobj\ntrailer\n<< /Root 1 0 R >>\n";
    [head.as_bytes(), IMAGE, tail].concat()
}

/// Scanned pages are unpacked whole (D-026). The tiles must still look like
/// parts of the page, whichever comes first.
#[test]
fn tiles_of_a_scanned_page_join() {
    let doc = MuPdfEngine.open(Source::Bytes(&scanned()), None).unwrap();
    let c = CancelToken::default();
    let page = doc.prepare_page(0, &c).unwrap();
    assert!(page.shares_picture(1.5, true) && page.shares_picture(3.0, false));
    assert!(!page.shares_picture(0.2, false), "small enough to be quick");

    for scale in [1.0, 1.5, 2.0] {
        let whole = page.size().pixels(scale);
        let all = page.render(scale, whole, &c).unwrap();
        assert!(all.pixels.chunks(4).any(|p| p[0] < 80), "has ink");
        let side = whole.width / 2;
        for (x, y) in [(side, side), (0, 0), (side, 0), (0, side)] {
            let tile = page.render(scale, rect(x, y, side, side), &c).unwrap();
            for ty in 0..side {
                for tx in 0..side {
                    let (a, b) = (tile.pixel(tx, ty), all.pixel(x + tx, y + ty));
                    let (a, b) = (a.unwrap(), b.unwrap());
                    let same = a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2);
                    assert!(same, "{scale}: {a:?} {b:?} at {x}+{tx}, {y}+{ty}");
                }
            }
        }
    }

    let text = MuPdfEngine.open(Source::Bytes(SELFTEST_PDF), None).unwrap();
    assert!(!text.prepare_page(0, &c).unwrap().shares_picture(3.0, false));
}

/// Pages that all start with a picture to unpack.
#[derive(Clone, Default)]
struct ScanEngine(Arc<Scans>);

#[derive(Default)]
struct Scans {
    open_gate: Mutex<bool>,
    changed: Condvar,
    started: Mutex<Vec<PixelRect>>,
    unpacked: AtomicUsize,
    /// Tiles are quick on their own in the first view.
    fax: bool,
}

impl PdfEngine for ScanEngine {
    type Document = ScanEngine;
    fn open(&self, _: Source<'_>, _: Option<&str>) -> Result<ScanEngine, EngineError> {
        Ok(self.clone())
    }
}

impl PdfDocument for ScanEngine {
    type Page = ScanEngine;
    fn page_count(&self) -> Result<usize, EngineError> {
        Ok(3)
    }
    fn page_size(&self, _: usize) -> Result<PageSize, EngineError> {
        Ok(PageSize::A4)
    }
    fn prepare_page(&self, _: usize, _: &CancelToken) -> Result<ScanEngine, EngineError> {
        Ok(self.clone())
    }
}

impl PreparedPage for ScanEngine {
    fn text(&self) -> Result<PageText, EngineError> {
        Ok(PageText::default())
    }
    fn size(&self) -> PageSize {
        PageSize::A4
    }
    fn shares_picture(&self, _: f32, first_view: bool) -> bool {
        !(self.0.fax && first_view)
    }
    fn unpack(&self, _: f32, _: &CancelToken) -> Result<(), EngineError> {
        self.0.unpacked.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn render(&self, _: f32, area: PixelRect, _: &CancelToken) -> Result<RgbaImage, EngineError> {
        self.0.started.lock().unwrap().push(area);
        let mut open = self.0.open_gate.lock().unwrap();
        while !*open {
            open = self.0.changed.wait(open).unwrap();
        }
        Ok(RgbaImage {
            width: 1,
            height: 1,
            pixels: vec![255; 4],
        })
    }
}

#[test]
fn one_tile_unpacks_the_picture_while_previews_go_on() {
    let engine = ScanEngine::default();
    let scans = engine.0.clone();
    let w = spawn(engine, "x".into());
    let tile = |page, x| RenderJob::new(page, 1.0, rect(x, 0, 10, 10));
    let preview = RenderJob::new(2, 0.5, PageSize::A4.pixels(0.5));
    let jobs = vec![tile(0, 0), tile(0, 10), tile(0, 20), tile(1, 30), preview];
    w.want(jobs.clone());

    let started = || scans.started.lock().unwrap().clone();
    until("two started", || started().len() >= 2);
    std::thread::sleep(Duration::from_millis(50));
    let now = started();
    assert_eq!(now.len(), 2, "{now:?}");
    assert!(now.contains(&jobs[0].area) && now.contains(&preview.area));

    // The others follow, and nothing is forgotten.
    *scans.open_gate.lock().unwrap() = true;
    scans.changed.notify_all();
    let mut left = jobs;
    while !left.is_empty() {
        let job = rendered(&w);
        left.retain(|j| *j != job);
    }
    assert_eq!(scans.unpacked.load(Ordering::SeqCst), 2, "once per page");
}

/// Fax pictures are only unpacked whole once the reader sees something.
#[test]
fn the_first_view_of_a_fax_waits_for_nothing() {
    let engine = ScanEngine(Arc::new(Scans {
        fax: true,
        open_gate: Mutex::new(true),
        ..Default::default()
    }));
    let scans = engine.0.clone();
    let w = spawn(engine, "x".into());
    let tile = |x| RenderJob::new(0, 1.0, rect(x, 0, 10, 10));
    let unpacked = || scans.unpacked.load(Ordering::SeqCst);

    w.want(vec![tile(0), tile(10)]);
    rendered(&w);
    rendered(&w);
    assert_eq!(unpacked(), 0);

    w.first_view_done();
    w.want(vec![tile(20), tile(30)]);
    rendered(&w);
    rendered(&w);
    assert_eq!(unpacked(), 1);
}

/// A scanned drawing in fax compression (CCITT group 4) looks the same
/// before and after it is unpacked whole.
#[test]
fn fax_pictures_look_the_same_when_unpacked() {
    let (width, height) = (2480, 3508);
    // First row: 64 white, 64 black, the rest white. The others: the same.
    let mut bits = String::from("001 11011 00110101 0000001111 0000110111 1").replace(' ', "");
    bits.push_str(&"111".repeat(height - 1));
    bits.push_str("000000000001000000000001");
    let hex: String = bits
        .as_bytes()
        .chunks(4)
        .map(|c| {
            let digit = c.iter().fold(0, |n, b| n * 2 + u32::from(b - b'0'));
            char::from_digit(digit << (4 - c.len()), 16).unwrap()
        })
        .collect();
    let pdf = format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 620 877] /Contents 4 0 R\n\
         /Resources << /XObject << /I 5 0 R >> >> >>\nendobj\n\
         4 0 obj\n<< /Length 30 >>\nstream\nq 620 0 0 877 0 0 cm /I Do Q  \nendstream\nendobj\n\
         5 0 obj\n<< /Type /XObject /Subtype /Image /Width {width} /Height {height}\n\
         /BitsPerComponent 1 /ColorSpace /DeviceGray /Filter [/ASCIIHexDecode /CCITTFaxDecode]\n\
         /DecodeParms [null << /K -1 /Columns {width} >>] /Length {} >>\n\
         stream\n{hex}>\nendstream\nendobj\ntrailer\n<< /Root 1 0 R >>\n",
        hex.len() + 1
    );
    let doc = MuPdfEngine
        .open(Source::Bytes(pdf.as_bytes()), None)
        .unwrap();
    let c = CancelToken::default();
    let page = doc.prepare_page(0, &c).unwrap();
    assert!(page.shares_picture(4.0, false) && !page.shares_picture(4.0, true));

    let areas = [rect(0, 0, 512, 512), rect(0, 2560, 512, 512)];
    let draw = || areas.map(|a| page.render(4.0, a, &c).unwrap());
    let before = draw();
    page.unpack(4.0, &c).unwrap();
    let after = draw();
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(a.pixel(96, 300), Some([0, 0, 0, 255]));
        assert_eq!(a.pixel(300, 300), Some([255; 4]));
        let same = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 2;
        assert!(a.pixels.iter().zip(&b.pixels).all(same));
    }
}
