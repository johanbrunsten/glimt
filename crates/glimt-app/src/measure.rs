//! Measurement and smoke-test hooks, driven by flags and environment
//! variables. Inactive in normal use, apart from timing lines on stdout.

use crate::document::{Document, OpenTiming, Quality};
use eframe::egui::{self, ColorImage, ViewportCommand};
use glimt_core::{DocumentWorker, Event, MuPdfEngine, Query};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `--measure-open N`: opens one file repeatedly in a running window.
pub struct OpenSeries {
    pub path: PathBuf,
    remaining: u32,
    shown: Vec<f64>,
}

impl OpenSeries {
    pub fn new(path: PathBuf, runs: u32) -> Self {
        Self {
            path,
            remaining: runs,
            shown: Vec::new(),
        }
    }

    /// Records a run. Returns whether to open the file again.
    pub fn record(&mut self, shown: Duration) -> bool {
        self.shown.push(ms(shown));
        self.remaining = self.remaining.saturating_sub(1);
        if self.remaining > 0 {
            return true;
        }
        if let Some((min, median, max)) = summary(&self.shown) {
            println!(
                "first_page median={median:.1} ms min={min:.1} max={max:.1} first={:.1} n={}",
                self.shown[0],
                self.shown.len()
            );
        }
        false
    }
}

/// Logs the time from the open request until the page was on screen.
pub fn log_first_page(shown: Duration, t: &OpenTiming, pages: usize) {
    println!(
        "first_page_ms={:.1} open={:.1} render={:.1} pages={pages}",
        ms(shown),
        ms(t.open),
        ms(t.render)
    );
}

/// `--measure-scroll`: drives the view of the open document and reports how
/// smooth it was. One step per frame.
#[derive(Default)]
pub struct ScrollTest {
    phase: usize,
    started: Option<Instant>,
    last: Option<Instant>,
    intervals: Vec<f64>,
    cpu: Vec<f64>,
    blank: usize,
    blurry: usize,
    start_zoom: f64,
    steps: usize,
    jumps: Vec<f64>,
    jumped: Option<Instant>,
    seed: usize,
    peak_textures: usize,
}

/// Name, seconds, and points per second.
const SCROLLS: [(&str, f64, f64); 2] =
    [("scroll_slow", 4.0, 1500.0), ("scroll_fast", 4.0, 15_000.0)];
const ZOOM_SECONDS: f64 = 4.0;
const JUMPS: usize = 30;
const JUMP_TIMEOUT: Duration = Duration::from_secs(10);

impl ScrollTest {
    /// Moves the view. `cpu` is the CPU time of the previous frame in
    /// seconds. Returns whether the test is finished.
    pub fn step(&mut self, doc: &mut Document, cpu: Option<f32>) -> bool {
        let now = Instant::now();
        let started = *self.started.get_or_insert(now);
        let first = self.last.is_none();
        let dt = self.last.replace(now).map_or(0.0, |l| ms(now - l));
        self.peak_textures = self.peak_textures.max(doc.texture_bytes());
        let quality = doc.quality;
        if self.phase == SCROLLS.len() + 1 {
            // As with the buttons: four quick steps in, a rest, and out.
            let t = (now - started).as_secs_f64();
            if self.steps <= (t / 0.15) as usize {
                match self.steps % 16 {
                    0..4 => doc.zoom_step(true),
                    8..12 => doc.zoom_step(false),
                    _ => {}
                }
                self.steps += 1;
            }
        }
        let Some(view) = &mut doc.view else {
            return true;
        };
        if !first {
            self.intervals.push(dt);
            self.cpu.extend(cpu.map(|s| f64::from(s) * 1e3));
            self.blank += usize::from(quality == Quality::Blank);
            self.blurry += usize::from(quality == Quality::Blurry);
        }
        let t = (now - started).as_secs_f64();

        if let Some((name, seconds, speed)) = SCROLLS.get(self.phase) {
            view.scroll_by(speed * dt / 1e3);
            // Start over at the end of short documents.
            if view.y() >= view.max_y() {
                view.scroll_to(0.0);
            }
            if t >= *seconds {
                self.report(name);
            }
        } else if self.phase == SCROLLS.len() {
            if first {
                self.start_zoom = view.zoom();
            }
            // Half to double size and back, once per second.
            let zoom = self.start_zoom * (t * std::f64::consts::TAU).sin().exp2();
            view.zoom_at(zoom, view.viewport() / 2.0);
            if t >= ZOOM_SECONDS {
                view.zoom_at(self.start_zoom, view.viewport() / 2.0);
                self.report("zoom");
            }
        } else if self.phase == SCROLLS.len() + 1 {
            if t >= ZOOM_SECONDS {
                view.zoom_at(self.start_zoom, view.viewport() / 2.0);
                self.report("zoom_steps");
            }
        } else {
            let pages = view.page_count();
            let arrived = match self.jumped {
                None => quality == Quality::Sharp || t > JUMP_TIMEOUT.as_secs_f64(),
                Some(at) => {
                    let done = quality == Quality::Sharp || now - at > JUMP_TIMEOUT;
                    if done {
                        self.jumps.push(ms(now - at));
                    }
                    done
                }
            };
            if self.jumps.len() == JUMPS {
                if let Some((min, median, max)) = summary(&self.jumps) {
                    println!(
                        "jump_sharp median={median:.1} ms min={min:.1} max={max:.1} n={JUMPS}"
                    );
                }
                self.report("jump_frames");
                println!(
                    "texture_peak_mb={:.0}",
                    self.peak_textures as f64 / 1048576.0
                );
                return true;
            }
            if arrived {
                self.seed = (self.seed * 1103 + 12_347) % 1_000_003;
                view.go_to_page(self.seed % pages);
                self.jumped = Some(now);
            }
        }
        false
    }

    fn report(&mut self, name: &str) {
        let n = self.intervals.len().max(1);
        let share = |count: usize| count as f64 * 100.0 / n as f64;
        // Two refreshes or more at 60 Hz.
        let late = self.intervals.iter().filter(|i| **i > 25.0).count();
        println!(
            "{name} fps={:.1} late={:.1}% interval_p50={:.1} p99={:.1} max={:.1} ms \
             cpu_p50={:.1} p99={:.1} max={:.1} ms blurry={:.1}% blank={:.1}% frames={n}",
            n as f64 * 1e3 / self.intervals.iter().sum::<f64>().max(1.0),
            share(late),
            percentile(&self.intervals, 0.5),
            percentile(&self.intervals, 0.99),
            percentile(&self.intervals, 1.0),
            percentile(&self.cpu, 0.5),
            percentile(&self.cpu, 0.99),
            percentile(&self.cpu, 1.0),
            share(self.blurry),
            share(self.blank),
        );
        *self = Self {
            phase: self.phase + 1,
            start_zoom: self.start_zoom,
            peak_textures: self.peak_textures,
            ..Self::default()
        };
    }
}

/// `--measure-tabs`: goes round the tabs and times how long it takes until
/// each is sharp on screen. First at once, while the text of the others is
/// being read, then when all of it is.
#[derive(Default)]
pub struct TabTest {
    since: Option<Instant>,
    times: Vec<f64>,
    rested: bool,
}

impl TabTest {
    /// One step per frame. Returns whether the test is finished.
    pub fn step(&mut self, tabs: &mut crate::tabs::Tabs) -> bool {
        const SWITCHES: usize = 30;
        let Some(doc) = tabs.current() else {
            return true;
        };
        if doc.quality != Quality::Sharp {
            return false;
        }
        if let Some(since) = self.since.take() {
            self.times.push(ms(since.elapsed()));
        }
        if self.times.len() == SWITCHES {
            if let Some((min, median, max)) = summary(&self.times) {
                let name = if self.rested {
                    "tab_switch"
                } else {
                    "tab_switch_reading"
                };
                let tabs = tabs.len();
                println!(
                    "{name} median={median:.1} ms min={min:.1} max={max:.1} tabs={tabs} n={SWITCHES}"
                );
            }
            if self.rested {
                return true;
            }
            self.times.clear();
            self.rested = true;
        }
        if self.rested && tabs.iter_mut().any(|d| d.search.indexed.is_none()) {
            return false;
        }
        self.since = Some(Instant::now());
        tabs.step(true);
        false
    }
}

/// `--measure-search`: times the index and the search, without a window.
pub fn search(path: &Path, text: &str) -> Result<(), String> {
    const RUNS: usize = 20;
    let query = |text: &str| Query::new(text, false).ok_or("nothing to search for");
    let wait = |worker: &DocumentWorker| {
        worker
            .wait_event(Duration::from_secs(300))
            .ok_or("timed out".to_owned())
    };
    let open = || -> Result<(DocumentWorker, usize), String> {
        let worker = DocumentWorker::spawn(MuPdfEngine, path.to_path_buf(), || {})
            .map_err(|e| e.to_string())?;
        loop {
            match wait(&worker)? {
                Event::Opened { page_count, .. } => return Ok((worker, page_count)),
                Event::Failed(e) => return Err(e.to_string()),
                Event::NeedsPassword { .. } => return Err("needs a password".into()),
                _ => {}
            }
        }
    };

    // The search starts as soon as the file is open: nothing is indexed.
    let mut first = Vec::new();
    for _ in 0..5 {
        let (worker, _) = open()?;
        let started = Instant::now();
        worker.search(Some(query(text)?), 0);
        loop {
            if let Event::Search(progress) = wait(&worker)? {
                if !progress.found.is_empty() {
                    first.push(ms(started.elapsed()));
                }
                if progress.finished || !progress.found.is_empty() {
                    break;
                }
            }
        }
    }
    if let Some((_, median, max)) = summary(&first) {
        println!("first_hit median={median:.1} ms max={max:.1}");
    }

    let (worker, pages) = open()?;
    loop {
        if let Event::Indexed { took, text, memory } = wait(&worker)? {
            println!(
                "index took={:.1} ms pages={pages} pages_per_s={:.0} text_kb={} memory_kb={}",
                ms(took),
                pages as f64 / took.as_secs_f64(),
                text / 1024,
                memory / 1024
            );
            break;
        }
    }
    // "e" is about as common as it gets.
    for (name, text) in [("search", text), ("search_common", "e")] {
        let (mut times, mut hits, mut similar) = (Vec::new(), 0, 0);
        for _ in 0..RUNS {
            let started = Instant::now();
            let id = worker.search(Some(query(text)?), 0);
            (hits, similar) = (0, 0);
            loop {
                if let Event::Search(progress) = wait(&worker)? {
                    if progress.id == id {
                        hits += progress.found.iter().map(|p| p.hits.len()).sum::<usize>();
                        similar += progress
                            .found
                            .iter()
                            .map(|p| p.similar.len())
                            .sum::<usize>();
                        if progress.finished {
                            break;
                        }
                    }
                }
            }
            times.push(ms(started.elapsed()));
        }
        if let Some((_, median, max)) = summary(&times) {
            println!(
                "{name} median={median:.2} ms max={max:.2} hits={hits} similar={similar} n={RUNS}"
            );
        }
    }
    Ok(())
}

fn percentile(values: &[f64], p: f64) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let i = (v.len().saturating_sub(1) as f64 * p).round() as usize;
    v.get(i).copied().unwrap_or(0.0)
}

/// Saves the window's own content to `path`, then closes the window.
pub fn screenshot_and_close(ctx: &egui::Context, path: PathBuf) {
    let on_done = ctx.clone();
    let callback = egui::ScreenshotCallback::new(move |image: std::sync::Arc<ColorImage>| {
        match std::fs::write(&path, bmp(&image)) {
            Ok(()) => println!("screenshot={}", path.display()),
            Err(e) => eprintln!("glimt: could not save screenshot: {e}"),
        }
        on_done.send_viewport_cmd(ViewportCommand::Close);
    });
    ctx.send_viewport_cmd(ViewportCommand::Screenshot(callback));
    ctx.request_repaint();
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// (min, median, max)
fn summary(values: &[f64]) -> Option<(f64, f64, f64)> {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    let median = if v.len().is_multiple_of(2) {
        (v.get(mid.checked_sub(1)?)? + v.get(mid)?) / 2.0
    } else {
        *v.get(mid)?
    };
    Some((*v.first()?, median, *v.last()?))
}

/// Encodes as an uncompressed top-down 32-bit BMP: no image crate needed.
fn bmp(image: &ColorImage) -> Vec<u8> {
    const HEADER: u32 = 54;
    let (w, h) = (image.width() as u32, image.height() as u32);
    let data = w * h * 4;
    let mut out = Vec::with_capacity((HEADER + data) as usize);
    out.extend_from_slice(b"BM");
    for v in [HEADER + data, 0, HEADER, 40, w, h.wrapping_neg()] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&[1, 0, 32, 0]); // 1 plane, 32 bits per pixel
    for v in [0, data, 2835, 2835, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for p in image.pixels() {
        out.extend_from_slice(&[p.b(), p.g(), p.r(), 255]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_of_odd_and_even() {
        assert_eq!(summary(&[3.0, 1.0, 2.0]), Some((1.0, 2.0, 3.0)));
        assert_eq!(summary(&[4.0, 1.0, 2.0, 3.0]), Some((1.0, 2.5, 4.0)));
        assert_eq!(summary(&[]), None);
    }

    #[test]
    fn percentiles() {
        let v: Vec<f64> = (0..=100).rev().map(f64::from).collect();
        assert_eq!(percentile(&v, 0.5), 50.0);
        assert_eq!(percentile(&v, 0.99), 99.0);
        assert_eq!(percentile(&v, 1.0), 100.0);
        assert_eq!(percentile(&[], 0.5), 0.0);
    }

    #[test]
    fn bmp_layout() {
        let b = bmp(&ColorImage::filled([2, 3], egui::Color32::RED));
        assert_eq!(b.len(), 54 + 2 * 3 * 4);
        assert_eq!(&b[54..58], &[0, 0, 255, 255]);
    }
}
