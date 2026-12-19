//! UI-side state of one document: its worker thread, the rendered page and
//! the password prompt. M1 shows the first page only.

use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle, TextureOptions, Vec2};
use glimt_core::{DocumentWorker, EngineError, Event, MuPdfEngine, PageImage, PageSize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long the window size must be stable before the page is re-rendered.
/// Meanwhile the existing texture is stretched.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(100);

/// The time from "open" to the first page, by stage.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenTiming {
    pub open: Duration,
    pub render: Duration,
    pub upload: Duration,
}

pub struct PasswordPrompt {
    pub input: String,
    pub retry: bool,
    /// Submitted, waiting for the worker.
    pub submitted: bool,
    pub focus: bool,
}

pub enum Page {
    /// Nothing to show yet.
    Waiting,
    Image {
        texture: TextureHandle,
        size: PageSize,
    },
    Failed,
}

pub struct Document {
    pub path: PathBuf,
    pub name: String,
    pub requested: Instant,
    pub page_count: usize,
    pub page: Page,
    pub password: Option<PasswordPrompt>,
    pub timing: OpenTiming,
    worker: DocumentWorker,
    requested_fit: Option<(u32, u32)>,
    /// A size differing from `requested_fit`, and since when.
    pending_fit: Option<((u32, u32), Instant)>,
}

impl Document {
    /// Starts opening `path` in the background.
    pub fn open(path: PathBuf, ctx: &egui::Context) -> std::io::Result<Self> {
        let requested = Instant::now();
        let ctx = ctx.clone();
        let worker =
            DocumentWorker::spawn(MuPdfEngine, path.clone(), move || ctx.request_repaint())?;
        Ok(Self {
            name: file_name(&path),
            path,
            requested,
            page_count: 0,
            page: Page::Waiting,
            password: None,
            timing: OpenTiming::default(),
            worker,
            requested_fit: None,
            pending_fit: None,
        })
    }

    /// Handles worker events. `Err` means the document could not be opened.
    pub fn poll(&mut self, ctx: &egui::Context) -> Result<(), EngineError> {
        while let Some(event) = self.worker.try_event() {
            match event {
                Event::NeedsPassword { retry } => {
                    self.password = Some(PasswordPrompt {
                        input: String::new(),
                        retry,
                        submitted: false,
                        focus: true,
                    });
                }
                Event::Opened { page_count, took } => {
                    self.password = None;
                    self.page_count = page_count;
                    self.timing.open = took;
                }
                Event::Rendered(page) => self.show(ctx, &page),
                Event::PageFailed { page, error } => {
                    eprintln!(
                        "glimt: page {} of {}: {error}",
                        page + 1,
                        self.path.display()
                    );
                    // Keep an earlier good image if only a re-render failed.
                    if matches!(self.page, Page::Waiting) {
                        self.page = Page::Failed;
                    }
                }
                Event::Failed(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn show(&mut self, ctx: &egui::Context, page: &PageImage) {
        let t = Instant::now();
        let dims = [page.image.width as usize, page.image.height as usize];
        // Pages are opaque, so premultiplied equals unmultiplied.
        let image = ColorImage::from_rgba_premultiplied(dims, &page.image.pixels);
        let texture = ctx.load_texture("page", image, TextureOptions::LINEAR);
        if matches!(self.page, Page::Waiting) {
            self.timing.render = page.took;
            self.timing.upload = t.elapsed();
        }
        self.page = Page::Image {
            texture,
            size: page.size,
        };
    }

    /// Whether there is something to show: a page, or a page error.
    pub fn is_ready(&self) -> bool {
        !matches!(self.page, Page::Waiting)
    }

    pub fn submit_password(&mut self) {
        if let Some(prompt) = &mut self.password {
            prompt.submitted = true;
            self.worker
                .submit_password(std::mem::take(&mut prompt.input));
        }
    }

    /// Asks for the first page to be rendered to fit `fit` pixels, at once
    /// the first time and debounced while the window is being resized.
    pub fn request_fit(&mut self, fit: (u32, u32), ctx: &egui::Context) {
        if self.requested_fit == Some(fit) {
            self.pending_fit = None;
            return;
        }
        if self.requested_fit.is_some() {
            let since = match self.pending_fit {
                Some((size, since)) if size == fit => since,
                _ => {
                    let now = Instant::now();
                    self.pending_fit = Some((fit, now));
                    now
                }
            };
            if let Some(wait) = RESIZE_DEBOUNCE.checked_sub(since.elapsed()) {
                ctx.request_repaint_after(wait);
                return;
            }
        }
        self.pending_fit = None;
        self.requested_fit = Some(fit);
        self.worker.render_fit(0, fit);
    }

    /// Paints the page centred in `area`. Does nothing without an image.
    pub fn paint(&self, ui: &egui::Ui, area: Rect) {
        let Page::Image { texture, size } = &self.page else {
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let fit = fit_box(area, ppp, usize::MAX);
        let Some(scale) = size.fit_scale(fit.0, fit.1) else {
            return;
        };
        // Use the texture's own size when it matches, so that texels map 1:1
        // to screen pixels; stretch it while a re-render is on its way.
        let wanted = Vec2::new(size.width, size.height) * scale;
        let native = texture.resolution_vec2();
        let px = if (native - wanted).abs().max_elem() <= 2.0 {
            native
        } else {
            wanted
        };
        let min = ((area.center().to_vec2() * ppp - px / 2.0).round() / ppp).to_pos2();
        let rect = Rect::from_min_size(min, px / ppp);
        let painter = ui.painter();
        painter.rect_filled(rect.expand(1.0), 0.0, Color32::from_black_alpha(48));
        painter.image(
            texture.id(),
            rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

/// `area` in whole physical pixels, within what one texture can hold.
pub fn fit_box(area: Rect, pixels_per_point: f32, max_texture_side: usize) -> (u32, u32) {
    // Rounding outwards can make a rendered page one pixel larger.
    let max = max_texture_side.saturating_sub(1).max(1) as f32;
    let px = |points: f32| (points * pixels_per_point).floor().clamp(1.0, max) as u32;
    (px(area.width()), px(area.height()))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_box_is_physical_pixels_within_texture_limit() {
        let area = Rect::from_min_size(egui::pos2(0.0, 40.0), Vec2::new(800.4, 600.0));
        assert_eq!(fit_box(area, 2.0, 8192), (1600, 1200));
        assert_eq!(fit_box(area, 2.0, 1024), (1023, 1023));
        let nothing = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(-5.0, 0.0));
        assert_eq!(fit_box(nothing, 2.0, 8192), (1, 1));
    }
}
