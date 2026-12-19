//! UI-side state of one document: its worker, the reading view, the tile
//! cache and the password prompt.

use crate::app::ACCENT;
use crate::search::{Action, Search};
use crate::strings;
use crate::tiles::{self, TileCache, PAPER};
use crate::view::{Fit, Placed, View, ACTUAL_SIZE};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Key, Modifiers, Rect, Sense, Shape,
    Stroke, Vec2,
};
use glimt_core::{DocumentWorker, EngineError, Event, MuPdfEngine, Quad, RenderJob};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long the zoom must be stable before pages are rendered for it.
/// Meanwhile the existing tiles are stretched.
const ZOOM_DEBOUNCE: Duration = Duration::from_millis(80);
/// Show a page as a blurry preview if it is not sharp within this time.
const PREVIEW_AFTER: Duration = Duration::from_millis(100);
/// Texture data handed to the GPU per frame, at least one tile.
const UPLOAD_PER_FRAME: usize = 24 * 1024 * 1024;
/// Previews are kept ready for this many pages in each direction.
const PREVIEW_PAGES: usize = 6;
/// Matches are located this many pages before they scroll into view.
const MARKED_PAGES: usize = 2;
/// Points per press of an arrow key.
const ARROW_STEP: f64 = 80.0;
const SCROLLBAR: f32 = 10.0;

/// The time from "open" to the first page, by stage.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenTiming {
    pub open: Duration,
    /// From opened to ready to show.
    pub render: Duration,
}

pub struct PasswordPrompt {
    pub input: String,
    pub retry: bool,
    /// Submitted, waiting for the worker.
    pub submitted: bool,
    pub focus: bool,
}

/// How much of what is on screen has been rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    /// Some page has nothing to show yet.
    Blank,
    /// Some page is shown as a preview or stretched.
    Blurry,
    Sharp,
}

pub struct Document {
    pub path: PathBuf,
    pub name: String,
    pub requested: Instant,
    pub view: Option<View>,
    pub password: Option<PasswordPrompt>,
    pub timing: OpenTiming,
    pub quality: Quality,
    pub search: Search,
    worker: DocumentWorker,
    opened: Option<Instant>,
    cache: TileCache,
    failed: HashSet<usize>,
    /// The jobs last sent to the worker.
    wanted: Vec<RenderJob>,
    /// Pixels per PDF point that tiles are rendered for. Follows the zoom
    /// with a delay.
    scale: Option<f32>,
    /// Tiles at this scale fill in until new ones are ready.
    old_scale: Option<f32>,
    /// A scale differing from `scale`, and since when.
    pending: Option<(f32, Instant)>,
    /// Distance left to scroll smoothly.
    glide: f64,
    /// +1.0 when last scrolled down, -1.0 when up.
    direction: f64,
    last_y: f64,
    /// Scrollbar thumbs, to be painted on top of the pages.
    thumbs: Vec<(Rect, Color32)>,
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
            view: None,
            password: None,
            timing: OpenTiming::default(),
            quality: Quality::Blank,
            search: Search::default(),
            worker,
            opened: None,
            cache: TileCache::default(),
            failed: HashSet::new(),
            wanted: Vec::new(),
            scale: None,
            old_scale: None,
            pending: None,
            glide: 0.0,
            direction: 1.0,
            last_y: 0.0,
            thumbs: Vec::new(),
        })
    }

    /// Handles worker events. `Err` means the document could not be opened.
    pub fn poll(&mut self, ctx: &egui::Context) -> Result<(), EngineError> {
        let mut uploaded = 0;
        while uploaded < UPLOAD_PER_FRAME {
            let Some(event) = self.worker.try_event() else {
                return Ok(());
            };
            match event {
                Event::NeedsPassword { retry } => {
                    self.password = Some(PasswordPrompt {
                        input: String::new(),
                        retry,
                        submitted: false,
                        focus: true,
                    });
                }
                Event::Opened {
                    page_count,
                    first_size,
                    took,
                } => {
                    self.password = None;
                    self.opened = Some(Instant::now());
                    self.timing.open = took;
                    self.view = Some(View::new(page_count, first_size));
                }
                Event::Sizes { first, sizes } => {
                    if let Some(view) = &mut self.view {
                        view.set_sizes(first, &sizes);
                    }
                }
                Event::Rendered { job, image, .. } => {
                    uploaded += tiles::bytes(&job);
                    self.cache.insert(ctx, job, &image);
                }
                Event::PageFailed { page, error } => {
                    eprintln!(
                        "glimt: page {} of {}: {error}",
                        page + 1,
                        self.path.display()
                    );
                    self.failed.insert(page);
                }
                Event::Text { page, text } => self.search.receive_text(page, text),
                Event::Indexed { text, .. } => self.search.indexed = Some(text),
                Event::Search(progress) => {
                    let pages = self.page_count();
                    self.search.receive(progress, pages);
                }
                Event::Failed(error) => return Err(error),
            }
        }
        // More may be waiting.
        ctx.request_repaint();
        Ok(())
    }

    pub fn page_count(&self) -> usize {
        self.view.as_ref().map_or(0, View::page_count)
    }

    /// Whether to show the document: when its first screen is sharp, or
    /// blurry if sharp takes too long.
    pub fn is_ready(&mut self, ctx: &egui::Context) -> bool {
        let Some(opened) = self.opened else {
            return false;
        };
        let waited = opened.elapsed();
        let ready = match self.quality {
            Quality::Sharp => true,
            Quality::Blurry => waited >= PREVIEW_AFTER,
            Quality::Blank => false,
        };
        if ready {
            self.timing.render = waited;
        } else if let Some(wait) = PREVIEW_AFTER.checked_sub(waited) {
            ctx.request_repaint_after(wait);
        }
        ready
    }

    pub fn submit_password(&mut self) {
        if let Some(prompt) = &mut self.password {
            prompt.submitted = true;
            self.worker
                .submit_password(std::mem::take(&mut prompt.input));
        }
    }

    /// Texture memory in use.
    pub fn texture_bytes(&self) -> usize {
        self.cache.bytes()
    }

    pub fn go_to_page(&mut self, page: usize) {
        self.glide = 0.0;
        if let Some(view) = &mut self.view {
            view.go_to_page(page);
        }
    }

    pub fn set_fit(&mut self, fit: Fit) {
        if let Some(view) = &mut self.view {
            view.set_fit(fit);
        }
    }

    /// Opens the search panel, or moves the keyboard back to it.
    pub fn open_search(&mut self) {
        let reopened = !std::mem::replace(&mut self.search.open, true);
        self.search.focus = true;
        if reopened {
            // The last query is still in the field.
            self.search_action(Action::Changed);
        }
    }

    pub fn search_action(&mut self, action: Action) {
        match action {
            Action::Changed => {
                let page = self.view.as_ref().map_or(0, View::current_page);
                self.search.start(&self.worker, page);
            }
            Action::Next => self.search.step(true),
            Action::Previous => self.search.step(false),
            Action::Choose(number) => self.search.choose(number),
            Action::Close => self.search.close(&self.worker),
        }
    }

    /// Goes to the chosen match when its place is known.
    fn reveal_match(&mut self) {
        let (Some(view), Some((page, quads))) = (&mut self.view, self.search.take_reveal()) else {
            return;
        };
        self.glide = 0.0;
        let all = quads
            .iter()
            .map(Quad::bounds)
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        match all {
            Some(area) => view.show_area(page, area),
            None => view.go_to_page(page),
        }
    }

    /// Zooms around the middle of the window.
    pub fn zoom_to(&mut self, zoom: f64) {
        if let Some(view) = &mut self.view {
            view.zoom_at(zoom, view.viewport() / 2.0);
        }
    }

    pub fn zoom_step(&mut self, larger: bool) {
        if let Some(zoom) = self.view.as_ref().map(|v| v.step(larger)) {
            self.zoom_to(zoom);
        }
    }

    pub fn zoom_to_actual_size(&mut self) {
        self.zoom_to(ACTUAL_SIZE);
    }

    /// Applies wheel, trackpad, scrollbar and (if `keys`) keyboard input.
    pub fn interact(&mut self, ui: &mut egui::Ui, area: Rect, keys: bool) {
        let Some(view) = &mut self.view else { return };
        let (hover, scroll, zoom, dt) = ui.input(|i| {
            (
                i.pointer.hover_pos().filter(|p| area.contains(*p)),
                i.smooth_scroll_delta(),
                i.zoom_delta(),
                f64::from(i.stable_dt).min(0.1),
            )
        });
        if let Some(pointer) = hover.filter(|_| keys) {
            if zoom != 1.0 {
                view.zoom_at(view.zoom() * f64::from(zoom), pointer - area.min);
            }
            if scroll != Vec2::ZERO {
                self.glide = 0.0;
                view.scroll_by(-f64::from(scroll.y));
                view.pan_by(-f64::from(scroll.x));
            }
        }

        if keys && !ui.ctx().egui_wants_keyboard_input() {
            let screen = f64::from(area.height()) * 0.9;
            let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
            let none = Modifiers::NONE;
            let mut glide = 0.0;
            if pressed(Modifiers::SHIFT, Key::Space) || pressed(none, Key::PageUp) {
                glide -= screen;
            }
            if pressed(none, Key::Space) || pressed(none, Key::PageDown) {
                glide += screen;
            }
            if pressed(none, Key::ArrowUp) {
                glide -= ARROW_STEP;
            }
            if pressed(none, Key::ArrowDown) {
                glide += ARROW_STEP;
            }
            if pressed(none, Key::ArrowLeft) {
                view.pan_by(-ARROW_STEP);
            }
            if pressed(none, Key::ArrowRight) {
                view.pan_by(ARROW_STEP);
            }
            if glide != 0.0 {
                // Turning around takes effect at once.
                if glide.signum() != self.glide.signum() {
                    self.glide = 0.0;
                }
                self.glide += glide;
            }
            if pressed(none, Key::Home) {
                self.glide = 0.0;
                view.scroll_to(0.0);
            }
            if pressed(none, Key::End) {
                self.glide = 0.0;
                view.scroll_to(view.max_y());
            }
        }
        if self.glide != 0.0 {
            // Covers 95 % of the distance in about 150 ms.
            let step = self.glide * (1.0 - (-20.0 * dt).exp());
            let step = if self.glide.abs() < 0.5 {
                self.glide
            } else {
                step
            };
            self.glide -= step;
            view.scroll_by(step);
            ui.ctx().request_repaint();
        }

        self.thumbs.clear();
        let thumbs = &mut self.thumbs;
        if let Some(y) = scrollbar(ui, area, true, view.y(), view.max_y(), thumbs) {
            self.glide = 0.0;
            view.scroll_to(y);
        }
        if let Some(x) = scrollbar(ui, area, false, view.x(), view.max_x(), thumbs) {
            view.scroll_to_x(x);
        }
    }

    /// Lays out for `area` and asks the worker for what is missing.
    pub fn update(&mut self, ctx: &egui::Context, area: Rect) {
        let Some(view) = &mut self.view else { return };
        view.resize(area.size());
        self.reveal_match();
        let Some(view) = &self.view else { return };
        if self.search.open {
            let visible = view.visible();
            let near = visible.start.saturating_sub(MARKED_PAGES)
                ..(visible.end + MARKED_PAGES).min(view.page_count());
            self.search.want_texts(&self.worker, near);
        }
        let y = view.y();
        if y != self.last_y {
            self.direction = (y - self.last_y).signum();
            self.last_y = y;
        }

        let ppp = f64::from(ctx.pixels_per_point());
        let exact = (view.zoom() * ppp) as f32;
        match (self.scale, self.pending) {
            (Some(scale), _) if scale == exact => self.pending = None,
            (None, _) => self.scale = Some(exact),
            (Some(_), Some((scale, since))) if scale == exact => {
                match ZOOM_DEBOUNCE.checked_sub(since.elapsed()) {
                    Some(wait) if !wait.is_zero() => ctx.request_repaint_after(wait),
                    _ => {
                        self.old_scale = self.scale.replace(exact);
                        self.pending = None;
                    }
                }
            }
            _ => {
                self.pending = Some((exact, Instant::now()));
                ctx.request_repaint_after(ZOOM_DEBOUNCE);
            }
        }
        self.plan();
    }

    /// Lists everything wanted, most urgent first, and measures `quality`.
    fn plan(&mut self) {
        let (Some(view), Some(scale)) = (&self.view, self.scale) else {
            return;
        };
        let steady = self.pending.is_none();
        let (cache, failed) = (&mut self.cache, &self.failed);
        let height = f64::from(view.viewport().y);
        let width = f64::from(view.viewport().x);
        let visible = view.visible();

        // What fills in while sharp tiles are missing.
        let mut previews = Vec::new();
        let mut sharp = Vec::new();
        let mut on_screen = HashSet::new();
        let mut blank = false;
        let mut used = 0;
        // Tiles of one page in the strip of `above`/`below` points around the
        // window, with their distance from its middle.
        let strip = |page: usize, above: f64, below: f64, scale: f32| {
            let p = view.place(page);
            // Pixels of the page at `scale` per UI point on screen.
            let k = f64::from(scale) / view.zoom();
            let whole = view.size(page).pixels(scale);
            let x = (-p.x * k, (width - p.x) * k);
            let y = ((-above - p.y) * k, (height + below - p.y) * k);
            tiles::grid(whole, x, y).map(move |area| {
                let middle = p.y + f64::from(area.y + area.height / 2) / k;
                let distance = (middle - height / 2.0).abs();
                (distance, RenderJob::new(page, scale, area))
            })
        };

        for page in visible.clone().filter(|p| !failed.contains(p)) {
            let preview = tiles::preview(page, view.size(page));
            let has_preview = cache.touch(&preview);
            if !has_preview && scale > preview.scale() {
                previews.push(preview);
            }
            used += tiles::bytes(&preview);
            if let Some(old) = self.old_scale {
                for (_, job) in strip(page, 0.0, 0.0, old) {
                    cache.touch(&job);
                }
            }
            let mut complete = true;
            for (distance, job) in strip(page, 0.0, 0.0, scale) {
                used += tiles::bytes(&job);
                on_screen.insert(job);
                if !cache.touch(&job) {
                    complete = false;
                    sharp.push((distance, job));
                }
            }
            blank |= !has_preview && !complete;
        }
        self.quality = if blank {
            Quality::Blank
        } else if !steady || !sharp.is_empty() {
            Quality::Blurry
        } else {
            Quality::Sharp
        };

        let by_distance = |list: &mut Vec<(f64, RenderJob)>| {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
        };
        let mut jobs = previews;
        // While the zoom changes, sharp tiles would be outdated when done.
        if steady {
            by_distance(&mut sharp);
            jobs.extend(sharp.iter().map(|(_, job)| *job));

            // One window ahead, half a window behind.
            let (above, below) = if self.direction > 0.0 {
                (height / 2.0, height)
            } else {
                (height, height / 2.0)
            };
            let mut ahead = Vec::new();
            for page in view.within(above, below) {
                if !failed.contains(&page) {
                    ahead.extend(strip(page, above, below, scale));
                }
            }
            by_distance(&mut ahead);
            for (_, job) in ahead {
                if on_screen.contains(&job) {
                    continue;
                }
                used += tiles::bytes(&job);
                if used > tiles::BUDGET {
                    break;
                }
                if !cache.touch(&job) {
                    jobs.push(job);
                }
            }
        }
        for distance in 1..=PREVIEW_PAGES {
            let below = visible.end - 1 + distance;
            let above = visible.start.checked_sub(distance);
            for page in [Some(below), above].into_iter().flatten() {
                if page < view.page_count() && !failed.contains(&page) {
                    let job = tiles::preview(page, view.size(page));
                    if !cache.touch(&job) {
                        jobs.push(job);
                    }
                }
            }
        }
        cache.end_frame(tiles::BUDGET);
        if jobs != self.wanted {
            self.wanted.clone_from(&jobs);
            self.worker.want(jobs);
        }
    }

    /// Paints the visible pages in `area`.
    pub fn paint(&self, ui: &egui::Ui, area: Rect) {
        let (Some(view), Some(scale)) = (&self.view, self.scale) else {
            return;
        };
        let ppp = f64::from(ui.ctx().pixels_per_point());
        let painter = ui.painter_at(area);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let steady = self.pending.is_none();

        for page in view.visible() {
            let size = view.size(page);
            let placed = view.place(page);
            let frame = page_frame(area, placed, ppp);
            painter.rect_filled(frame.expand(1.0), 0.0, Color32::from_black_alpha(48));
            painter.rect_filled(frame, 0.0, PAPER);
            if self.failed.contains(&page) {
                painter.text(
                    frame.intersect(area).center(),
                    Align2::CENTER_CENTER,
                    strings::PAGE_FAILED,
                    FontId::proportional(14.0),
                    Color32::from_gray(96),
                );
                continue;
            }

            let layer = |scale: f32| {
                let whole = size.pixels(scale);
                let k = f64::from(scale) / view.zoom();
                let x = (-placed.x * k, (f64::from(area.width()) - placed.x) * k);
                let y = (-placed.y * k, (f64::from(area.height()) - placed.y) * k);
                tiles::grid(whole, x, y).map(move |t| (whole, RenderJob::new(page, scale, t)))
            };
            let complete = steady && layer(scale).all(|(_, j)| self.cache.texture(&j).is_some());
            let mut layers = Vec::new();
            if !complete {
                let preview = tiles::preview(page, size);
                layers.push((preview.area, preview));
                layers.extend(self.old_scale.into_iter().flat_map(&layer));
            }
            layers.extend(layer(scale));
            for (whole, job) in layers {
                if let Some(texture) = self.cache.texture(&job) {
                    let exact = steady && job.scale() == scale;
                    let rect = tile_rect(frame, whole, job.area, exact.then_some(ppp));
                    painter.image(texture, rect, uv, Color32::WHITE);
                }
            }
            self.paint_marks(
                &painter.with_clip_rect(frame.intersect(area)),
                page,
                frame.min,
            );
        }
        for (thumb, color) in &self.thumbs {
            painter.rect_filled(*thumb, CornerRadius::same(4), *color);
        }
    }
}

impl Document {
    /// Marks the matches on a page whose corner is at `corner`.
    fn paint_marks(&self, painter: &egui::Painter, page: usize, corner: egui::Pos2) {
        let Some(view) = &self.view else { return };
        let zoom = view.zoom() as f32;
        for (quad, chosen) in self.search.marks(page) {
            let points = quad.0.map(|(x, y)| corner + vec2(x, y) * zoom).to_vec();
            // Light enough that black text keeps its contrast.
            let (fill, stroke) = if chosen {
                (
                    ACCENT.gamma_multiply(0.4),
                    Stroke::new(2.0, Color32::from_rgb(0x9A, 0x5B, 0x00)),
                )
            } else {
                (ACCENT.gamma_multiply(0.3), Stroke::NONE)
            };
            painter.add(Shape::convex_polygon(points, fill, stroke));
        }
    }
}

/// The page's rectangle on screen, starting on a whole physical pixel.
fn page_frame(area: Rect, p: Placed, ppp: f64) -> Rect {
    let snap = |v: f64| ((v * ppp).round() / ppp) as f32;
    let min = pos2(
        snap(f64::from(area.min.x) + p.x),
        snap(f64::from(area.min.y) + p.y),
    );
    Rect::from_min_size(min, vec2(p.width as f32, p.height as f32))
}

/// Where a tile of a page `whole` pixels large goes in `frame`. With
/// `exact` pixels per point its texels map 1:1 to the screen's pixels.
fn tile_rect(
    frame: Rect,
    whole: glimt_core::PixelRect,
    tile: glimt_core::PixelRect,
    exact: Option<f64>,
) -> Rect {
    let (kx, ky) = match exact {
        Some(ppp) => (1.0 / ppp, 1.0 / ppp),
        None => (
            f64::from(frame.width()) / f64::from(whole.width),
            f64::from(frame.height()) / f64::from(whole.height),
        ),
    };
    let corner = |x: u32, y: u32| {
        pos2(
            (f64::from(frame.min.x) + f64::from(x) * kx) as f32,
            (f64::from(frame.min.y) + f64::from(y) * ky) as f32,
        )
    };
    Rect::from_min_max(
        corner(tile.x, tile.y),
        corner(tile.x + tile.width, tile.y + tile.height),
    )
}

/// A scrollbar over the edge of `area`. Returns the new position if it was
/// dragged or clicked, and adds the thumb to `thumbs`.
fn scrollbar(
    ui: &mut egui::Ui,
    area: Rect,
    vertical: bool,
    at: f64,
    max: f64,
    thumbs: &mut Vec<(Rect, Color32)>,
) -> Option<f64> {
    if max < 1.0 {
        return None;
    }
    let track = if vertical {
        Rect::from_min_max(pos2(area.max.x - SCROLLBAR, area.min.y), area.max)
    } else {
        let end = vec2(SCROLLBAR, 0.0);
        Rect::from_min_max(pos2(area.min.x, area.max.y - SCROLLBAR), area.max - end)
    };
    let length = f64::from(if vertical {
        track.height()
    } else {
        track.width()
    });
    let thumb = (length * length / (length + max)).max(32.0).min(length);
    let free = (length - thumb).max(1.0);

    let id = ui.scope_id().with(("scrollbar", vertical));
    let response = ui.interact(track, id, Sense::click_and_drag());
    let pointer = response.interact_pointer_pos().map(|p| {
        f64::from(if vertical {
            p.y - track.min.y
        } else {
            p.x - track.min.x
        })
    });
    let mut offset = (at / max).clamp(0.0, 1.0) * free;
    let mut moved = None;
    if let Some(pointer) = pointer {
        // Where in the thumb it was grabbed; a press beside it centres it.
        let grab = ui.ctx().data_mut(|d| {
            let grab = d.get_temp_mut_or_insert_with(id, || {
                let inside = pointer - offset;
                if (0.0..thumb).contains(&inside) {
                    inside
                } else {
                    thumb / 2.0
                }
            });
            *grab
        });
        offset = (pointer - grab).clamp(0.0, free);
        moved = Some(offset / free * max);
    } else {
        ui.ctx().data_mut(|d| d.remove_temp::<f64>(id));
    }

    let active = response.hovered() || response.dragged();
    let (from, to) = (offset as f32, (offset + thumb) as f32);
    let inset = if active { 2.0 } else { 3.0 };
    let rect = if vertical {
        Rect::from_min_max(
            pos2(track.min.x + inset, track.min.y + from),
            pos2(track.max.x - inset, track.min.y + to),
        )
    } else {
        Rect::from_min_max(
            pos2(track.min.x + from, track.min.y + inset),
            pos2(track.min.x + to, track.max.y - inset),
        )
    };
    // Over both white pages and the background, so grey in either theme.
    let color = Color32::from_rgba_unmultiplied(120, 120, 120, if active { 220 } else { 140 });
    thumbs.push((rect, color));
    moved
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
    use glimt_core::{PageSize, PixelRect};

    #[test]
    fn exact_tiles_land_on_whole_pixels() {
        let ppp = 2.0;
        let area = Rect::from_min_size(pos2(0.0, 40.0), vec2(800.0, 560.0));
        let placed = Placed {
            x: 16.3,
            y: -733.21,
            width: 768.0,
            height: 1086.8,
        };
        let frame = page_frame(area, placed, ppp);
        let scale = (768.0 / 595.0 * ppp) as f32;
        let whole = PageSize::A4.pixels(scale);
        let mut right = None;
        for tile in tiles::grid(whole, (0.0, 1e9), (0.0, 1e9)) {
            let r = tile_rect(frame, whole, tile, Some(ppp)) * ppp as f32;
            assert!((r.min - r.min.round()).length() < 1e-3, "{r:?}");
            assert!((r.width() - tile.width as f32).abs() < 1e-2);
            if tile.x > 0 {
                assert_eq!(right, Some(r.min.x), "no seam");
            }
            right = Some(r.max.x);
        }
    }

    #[test]
    fn stretched_tiles_fill_the_frame() {
        let frame = Rect::from_min_size(pos2(10.0, 20.0), vec2(300.0, 400.0));
        let whole = PixelRect {
            x: 0,
            y: 0,
            width: 512,
            height: 700,
        };
        assert_eq!(tile_rect(frame, whole, whole, None), frame);
    }
}
