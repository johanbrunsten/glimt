//! Measurement and smoke-test hooks, driven by flags and environment
//! variables. Inactive in normal use, apart from timing lines on stdout.

use crate::document::OpenTiming;
use eframe::egui::{self, ColorImage, ViewportCommand};
use std::path::PathBuf;
use std::time::Duration;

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
        "first_page_ms={:.1} open={:.1} render={:.1} upload={:.1} pages={pages}",
        ms(shown),
        ms(t.open),
        ms(t.render),
        ms(t.upload)
    );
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
    fn bmp_layout() {
        let b = bmp(&ColorImage::filled([2, 3], egui::Color32::RED));
        assert_eq!(b.len(), 54 + 2 * 3 * 4);
        assert_eq!(&b[54..58], &[0, 0, 255, 255]);
    }
}
