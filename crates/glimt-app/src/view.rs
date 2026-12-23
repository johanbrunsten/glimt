//! Geometry of the reading view: where every page is, and what scrolling
//! and zooming do to that. Pure arithmetic, no drawing.
//!
//! The position is stored as a page and an offset inside it, not as a
//! distance from the top. Page sizes that become known later, and zooming,
//! therefore never move what the reader is looking at. Distances are `f64`:
//! at high zoom a long document is tens of millions of points tall, more
//! than an `f32` resolves.

use eframe::egui::Vec2;
use glimt_core::PageSize;
use std::ops::Range;

/// Space around and between pages, in UI points at every zoom.
pub const GAP: f64 = 16.0;
/// Space after the last page for the controls that float over the pages, so
/// that they never hide its end: drawings have their title there.
pub const ROOM: f64 = 56.0;
/// The part of a screen that Space scrolls.
const SCREEN_STEP: f64 = 0.9;
pub const MIN_ZOOM: f64 = 0.1;
pub const MAX_ZOOM: f64 = 32.0;

/// UI points per PDF point at "100 %": a PDF point is 1/72 inch, a UI point
/// is 1/72 inch on macOS and 1/96 inch on Windows.
pub const ACTUAL_SIZE: f64 = if cfg!(target_os = "macos") {
    1.0
} else {
    96.0 / 72.0
};

/// Zoom steps of the buttons and shortcuts, relative to [`ACTUAL_SIZE`].
const STEPS: [f64; 22] = [
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 6.0, 8.0,
    12.0, 16.0, 24.0, 32.0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Width,
    Page,
    /// The zoom was chosen by the reader.
    Free,
}

/// A page's place in the viewport, in UI points from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where the reader is in a document, independent of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub page: usize,
    /// How far down in the page the top edge is, in PDF points.
    pub offset: f64,
    pub fit: Fit,
    /// Only matters with [`Fit::Free`].
    pub zoom: f64,
}

/// All that scrolling and zooming change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    page: usize,
    offset: f64,
    pan: f64,
    pub zoom: f64,
    fit: Fit,
}

/// The way from one zoom to another, so that it can be shown.
#[derive(Debug, Clone, Copy)]
pub struct Motion {
    pub end: Position,
    from_zoom: f64,
    /// How much of the way is done, from 0 to 1, and how fast it goes.
    done: f64,
    speed: f64,
    /// The page to follow, and where it is at the start and at the end:
    /// from the middle of the window and from its top edge.
    page: usize,
    from: (f64, f64),
    to: (f64, f64),
}

impl Motion {
    /// Higher is faster: 90 % of the way in 3.9 / this many seconds.
    const STIFFNESS: f64 = 28.0;

    /// Moves like a spring that does not swing: soft start, soft stop.
    /// Returns whether there is any way left.
    pub fn advance(&mut self, seconds: f64) -> bool {
        let w = Self::STIFFNESS;
        let left = self.done - 1.0;
        let pull = self.speed + w * left;
        let fade = (-w * seconds).exp();
        self.done = 1.0 + (left + pull * seconds) * fade;
        self.speed = (self.speed - w * pull * seconds) * fade;
        (1.0 - self.done).abs() > 0.002
    }
}

pub struct View {
    sizes: Vec<PageSize>,
    /// `above[i]`: total height of the pages before `i`, in PDF points.
    above: Vec<f64>,
    viewport: Vec2,
    zoom: f64,
    fit: Fit,
    /// The page at the top edge of the viewport...
    page: usize,
    /// ...and how far down in it the edge is, in PDF points. Negative in
    /// the gap above it.
    offset: f64,
    /// Horizontal distance from the middle of the pages to the middle of the
    /// viewport, in PDF points.
    pan: f64,
    /// Extra space after the last page.
    pub room: f64,
}

impl View {
    /// A document whose pages all have the size of the first, for now.
    pub fn new(page_count: usize, first: PageSize) -> Self {
        let mut view = Self {
            sizes: vec![first; page_count.max(1)],
            above: Vec::new(),
            viewport: Vec2::ZERO,
            zoom: ACTUAL_SIZE,
            fit: Fit::Width,
            page: 0,
            offset: 0.0,
            pan: 0.0,
            room: 0.0,
        };
        view.stack(0);
        view.scroll_to(0.0);
        view
    }

    /// Sets the sizes of the pages from `first` on.
    pub fn set_sizes(&mut self, first: usize, sizes: &[PageSize]) {
        let mut changed = false;
        for (known, new) in self.sizes.iter_mut().skip(first).zip(sizes) {
            changed |= known != new;
            *known = *new;
        }
        if changed {
            self.stack(first);
            self.scroll_to(self.y());
        }
    }

    fn stack(&mut self, from: usize) {
        self.above.truncate(from + 1);
        if self.above.is_empty() {
            self.above.push(0.0);
        }
        for i in self.above.len() - 1..self.sizes.len() {
            self.above
                .push(self.above[i] + f64::from(self.sizes[i].height));
        }
    }

    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }

    pub fn size(&self, page: usize) -> PageSize {
        self.sizes[page]
    }

    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    pub fn fit(&self) -> Fit {
        self.fit
    }

    pub fn viewport(&self) -> Vec2 {
        self.viewport
    }

    /// Distance from the top of the document to the top of `page`.
    fn top(&self, page: usize) -> f64 {
        self.above[page] * self.zoom + GAP * (page + 1) as f64
    }

    pub fn total_height(&self) -> f64 {
        self.top(self.sizes.len()) + self.room
    }

    /// The width that can be scrolled over: the widest page on screen.
    pub fn total_width(&self) -> f64 {
        let widest = self
            .visible()
            .map(|i| f64::from(self.sizes[i].width))
            .fold(0.0, f64::max);
        widest * self.zoom + 2.0 * GAP
    }

    /// Distance from the top of the document to the top of the viewport.
    pub fn y(&self) -> f64 {
        self.top(self.page) + self.offset * self.zoom
    }

    /// Distance from the left edge of the widest page to the viewport's.
    pub fn x(&self) -> f64 {
        (self.total_width() - f64::from(self.viewport.x)) / 2.0 + self.pan * self.zoom
    }

    pub fn max_y(&self) -> f64 {
        (self.total_height() - f64::from(self.viewport.y)).max(0.0)
    }

    pub fn max_x(&self) -> f64 {
        (self.total_width() - f64::from(self.viewport.x)).max(0.0)
    }

    /// The page at distance `y` from the top; a gap belongs to the page
    /// below it.
    fn page_at(&self, y: f64) -> usize {
        let last = self.sizes.len() - 1;
        let (mut low, mut high) = (0, last);
        while low < high {
            let middle = (low + high) / 2;
            let bottom = self.top(middle + 1) - GAP;
            if bottom <= y {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    pub fn scroll_to(&mut self, y: f64) {
        let y = y.clamp(0.0, self.max_y());
        self.page = self.page_at(y);
        self.offset = (y - self.top(self.page)) / self.zoom;
        self.clamp_pan();
    }

    pub fn scroll_by(&mut self, dy: f64) {
        self.scroll_to(self.y() + dy);
    }

    pub fn scroll_to_x(&mut self, x: f64) {
        let centred = (self.total_width() - f64::from(self.viewport.x)) / 2.0;
        self.pan = (x - centred) / self.zoom;
        self.clamp_pan();
    }

    pub fn pan_by(&mut self, dx: f64) {
        self.pan += dx / self.zoom;
        self.clamp_pan();
    }

    fn clamp_pan(&mut self) {
        let most = self.max_x() / 2.0 / self.zoom;
        self.pan = self.pan.clamp(-most, most);
    }

    pub fn position(&self) -> Position {
        Position {
            page: self.page,
            offset: self.offset,
            pan: self.pan,
            zoom: self.zoom,
            fit: self.fit,
        }
    }

    pub fn set_position(&mut self, to: Position) {
        (self.page, self.offset, self.pan) = (to.page, to.offset, to.pan);
        (self.zoom, self.fit) = (to.zoom, to.fit);
    }

    /// The way here from `start`. Goes back there.
    /// `before` is the way it was on, which this one goes on from without a
    /// jerk.
    pub fn motion_from(&mut self, start: Position, before: Option<Motion>) -> Motion {
        let end = self.position();
        let page = self.current_page();
        let to = (self.pan * self.zoom, self.place(page).y);
        self.set_position(start);
        let from = (self.pan * self.zoom, self.place(page).y);
        // The same change of the zoom per second, as part of the new way.
        let way = (end.zoom / start.zoom).ln();
        let speed = before.map_or(0.0, |b| b.speed * (b.end.zoom / b.from_zoom).ln());
        let speed = if way.abs() > 1e-3 { speed / way } else { 0.0 };
        Motion {
            end,
            from_zoom: start.zoom,
            done: 0.0,
            speed: speed.clamp(-Motion::STIFFNESS, Motion::STIFFNESS),
            page,
            from,
            to,
        }
    }

    /// Shows how far the motion has come.
    pub fn move_along(&mut self, motion: &Motion) {
        let part = motion.done;
        let (from, to) = (motion.from_zoom, motion.end.zoom);
        self.zoom = from * (to / from).powf(part);
        self.fit = motion.end.fit;
        // In step with the zoom, one point of the page stands still.
        let part = if (to - from).abs() > from * 1e-6 {
            (self.zoom - from) / (to - from)
        } else {
            part
        };
        let between = |a: f64, b: f64| a + (b - a) * part;
        self.pan = between(motion.from.0, motion.to.0) / self.zoom;
        let slack = (f64::from(self.viewport.y) - self.total_height()).max(0.0);
        let top = between(motion.from.1, motion.to.1);
        self.scroll_to(self.top(motion.page) + slack / 2.0 - top);
    }

    /// How far Space goes from `y`: with whole pages to the same place on the
    /// next one, else a little less than a screen, so that the last lines
    /// are still there.
    pub fn screen_step(&self, y: f64, down: bool) -> f64 {
        if self.fit != Fit::Page {
            return f64::from(self.viewport.y) * SCREEN_STEP;
        }
        let page = self.page_at(y.max(0.0) + 0.5);
        let page = if down { page } else { page.saturating_sub(1) };
        f64::from(self.sizes[page].height) * self.zoom + GAP
    }

    /// Where the top edge is after [`Self::go_to_page`].
    fn page_start(&self, page: usize) -> f64 {
        (self.top(page) - GAP).clamp(0.0, self.max_y())
    }

    /// The distance to the start of the next or previous page, when already
    /// on the way `ahead`.
    pub fn page_step(&self, ahead: f64, down: bool) -> f64 {
        let page = if ahead == 0.0 {
            self.current_page()
        } else {
            self.page_at(self.y() + ahead + 0.5)
        };
        let page = if down {
            (page + 1).min(self.sizes.len() - 1)
        } else {
            page.saturating_sub(1)
        };
        self.page_start(page) - self.y()
    }

    pub fn reading_place(&self) -> Place {
        // Rounded, so that arithmetic alone does not count as moving.
        let round = |v: f64, digits: f64| (v * digits).round() / digits;
        Place {
            page: self.page,
            offset: round(self.offset, 100.0),
            fit: self.fit,
            zoom: round(self.zoom, 10_000.0),
        }
    }

    /// Goes back to a place. It may come from another version of the file.
    pub fn restore(&mut self, place: Place) {
        self.fit = place.fit;
        if place.fit == Fit::Free {
            self.zoom = place.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        } else {
            self.apply_fit(place.fit, place.page.min(self.sizes.len() - 1));
        }
        let page = place.page.min(self.sizes.len() - 1);
        self.page = page;
        self.offset = place
            .offset
            .clamp(-GAP / self.zoom, f64::from(self.sizes[page].height));
        self.scroll_to(self.y());
    }

    pub fn go_to_page(&mut self, page: usize) {
        self.scroll_to(self.top(page.min(self.sizes.len() - 1)) - GAP);
    }

    /// Puts a place `y` PDF points down on a page near the top edge.
    pub fn go_to_place(&mut self, page: usize, y: f32) {
        let page = page.min(self.sizes.len() - 1);
        let y = f64::from(y.clamp(0.0, self.sizes[page].height));
        self.scroll_to(self.top(page) + y * self.zoom - GAP);
    }

    /// The page at a point in the viewport, and the place on it in PDF
    /// points from its corner. The place may be outside the page.
    pub fn page_point(&self, at: Vec2) -> (usize, (f32, f32)) {
        let slack = (f64::from(self.viewport.y) - self.total_height()).max(0.0);
        let page = self.page_at(self.y() + f64::from(at.y) - slack / 2.0);
        let placed = self.place(page);
        let x = (f64::from(at.x) - placed.x) / self.zoom;
        let y = (f64::from(at.y) - placed.y) / self.zoom;
        (page, (x as f32, y as f32))
    }

    /// Brings part of a page, in PDF points from its corner, into view with
    /// some space around it. Does not move if it already is.
    pub fn show_area(&mut self, page: usize, (left, top, right, bottom): (f32, f32, f32, f32)) {
        let height = f64::from(self.viewport.y);
        let start = self.top(page) + f64::from(top) * self.zoom;
        let end = self.top(page) + f64::from(bottom) * self.zoom;
        let margin = (height * 0.1).min(48.0);
        let y = self.y();
        if start < y + margin || end > y + height - margin {
            // A third from the top: what follows matters more.
            self.scroll_to(start - height / 3.0);
        }
        let width = f64::from(self.viewport.x);
        let placed = self.place(page);
        let start = placed.x + f64::from(left) * self.zoom;
        let end = placed.x + f64::from(right) * self.zoom;
        if start < 0.0 || end > width {
            self.pan_by((start + end) / 2.0 - width / 2.0);
        }
    }

    /// The page to name in "page x of y": the one in the middle, except that
    /// a page whose top was navigated to counts even if it is short.
    pub fn current_page(&self) -> usize {
        if self.offset * self.zoom <= 0.0 && self.offset * self.zoom >= -GAP - 0.5 {
            return self.page;
        }
        self.page_at(self.y() + f64::from(self.viewport.y) / 2.0)
    }

    pub fn visible(&self) -> Range<usize> {
        self.within(0.0, 0.0)
    }

    /// Pages on screen or at most `above`/`below` points outside it.
    pub fn within(&self, above: f64, below: f64) -> Range<usize> {
        let y = self.y();
        let first = self.page_at((y - above).max(0.0));
        let end = y + f64::from(self.viewport.y) + below;
        let mut last = first + 1;
        while last < self.sizes.len() && self.top(last) < end {
            last += 1;
        }
        first..last
    }

    pub fn place(&self, page: usize) -> Placed {
        let size = self.sizes[page];
        let (width, height) = (
            f64::from(size.width) * self.zoom,
            f64::from(size.height) * self.zoom,
        );
        // A document shorter than the window is centred in it.
        let slack = (f64::from(self.viewport.y) - self.total_height()).max(0.0);
        Placed {
            x: f64::from(self.viewport.x) / 2.0 - width / 2.0 - self.pan * self.zoom,
            y: self.top(page) - self.y() + slack / 2.0,
            width,
            height,
        }
    }

    /// Adapts to the window. The top edge stays where it is in the text.
    pub fn resize(&mut self, viewport: Vec2) {
        if self.viewport == viewport {
            return;
        }
        let page = self.current_page();
        self.viewport = viewport;
        match self.fit {
            Fit::Free => self.scroll_to(self.y()),
            fit => self.apply_fit(fit, page),
        }
    }

    /// The actual size, before anything has been shown.
    pub fn zoom_to_start(&mut self) {
        self.fit = Fit::Free;
        self.zoom = ACTUAL_SIZE;
        self.scroll_to(0.0);
    }

    pub fn set_fit(&mut self, fit: Fit) {
        let page = self.current_page();
        self.fit = fit;
        self.apply_fit(fit, page);
    }

    fn apply_fit(&mut self, fit: Fit, page: usize) {
        let size = self.sizes[page];
        let room = |v: f32| (f64::from(v) - 2.0 * GAP).max(1.0);
        let by_width = room(self.viewport.x) / f64::from(size.width);
        let zoom = match fit {
            Fit::Free => return,
            Fit::Width => by_width,
            Fit::Page => {
                let height = self.viewport.y - self.room as f32;
                by_width.min(room(height) / f64::from(size.height))
            }
        };
        self.pan = 0.0;
        self.change_zoom(zoom, Vec2::ZERO);
        if fit == Fit::Page {
            self.go_to_page(page);
        }
    }

    /// Zooms so that what is under `focus`, a point in the viewport, stays
    /// there.
    pub fn zoom_at(&mut self, zoom: f64, focus: Vec2) {
        self.fit = Fit::Free;
        self.change_zoom(zoom, focus);
    }

    fn change_zoom(&mut self, zoom: f64, focus: Vec2) {
        let zoom = zoom.clamp(MIN_ZOOM * ACTUAL_SIZE, MAX_ZOOM * ACTUAL_SIZE);
        let old = self.zoom;
        let at = self.y() + f64::from(focus.y);
        let page = self.page_at(at);
        let inside = at - self.top(page);
        // Gaps do not grow, so a focus in one keeps its distance as it is.
        let inside = if inside < 0.0 {
            inside
        } else {
            inside / old * zoom
        };
        let from_middle = f64::from(focus.x - self.viewport.x / 2.0);
        self.zoom = zoom;
        self.pan += from_middle / old - from_middle / zoom;
        self.scroll_to(self.top(page) + inside - f64::from(focus.y));
    }

    /// The next larger or smaller zoom step.
    pub fn step(&self, larger: bool) -> f64 {
        let now = self.zoom / ACTUAL_SIZE;
        let next = if larger {
            STEPS.iter().find(|s| **s > now * 1.01)
        } else {
            STEPS.iter().rev().find(|s| **s < now * 0.99)
        };
        next.map_or(self.zoom, |s| s * ACTUAL_SIZE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Vec2 = Vec2::new(800.0, 600.0);

    fn view(pages: usize) -> View {
        let mut v = View::new(pages, PageSize::A4);
        v.resize(WINDOW);
        v
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn fit_width_then_page() {
        let mut v = view(10);
        assert!(close(v.zoom(), (800.0 - 32.0) / 595.0));
        assert!(close(v.place(0).x, GAP) && close(v.place(0).y, GAP));
        v.go_to_page(4);
        v.set_fit(Fit::Page);
        assert!(close(v.zoom(), (600.0 - 32.0) / 842.0));
        assert_eq!(v.current_page(), 4);
        assert!(close(v.place(4).y, GAP));
        assert_eq!(v.visible(), 4..5);
    }

    #[test]
    fn scrolling_stops_at_the_ends() {
        let mut v = view(3);
        v.scroll_by(-100.0);
        assert!(close(v.y(), 0.0));
        v.scroll_by(1e9);
        assert!(close(v.y(), v.max_y()));
        let last = v.place(2);
        assert!(close(last.y + last.height, 600.0 - GAP));
        assert_eq!(v.current_page(), 2);
    }

    #[test]
    fn short_documents_are_centred() {
        let mut v = view(1);
        v.zoom_at(0.5, Vec2::ZERO);
        let p = v.place(0);
        assert!(close(p.x, (800.0 - p.width) / 2.0));
        assert!(close(p.y, (600.0 - p.height) / 2.0));
        assert!(close(v.max_y(), 0.0) && close(v.max_x(), 0.0));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut v = view(1000);
        v.zoom_at(2.0, WINDOW / 2.0);
        v.go_to_page(700);
        v.scroll_by(900.0);
        let focus = Vec2::new(600.0, 150.0);
        let spot = |v: &View| {
            let page = v.page_at(v.y() + f64::from(focus.y));
            let p = v.place(page);
            (
                page,
                (f64::from(focus.x) - p.x) / v.zoom(),
                (f64::from(focus.y) - p.y) / v.zoom(),
            )
        };
        let before = spot(&v);
        for zoom in [2.7, 9.0, 31.0, 4.0] {
            v.zoom_at(zoom, focus);
            let after = spot(&v);
            assert_eq!(before.0, after.0);
            assert!((before.1 - after.1).abs() < 1e-3, "{before:?} {after:?}");
            assert!((before.2 - after.2).abs() < 1e-3, "{before:?} {after:?}");
        }
    }

    #[test]
    fn late_page_sizes_do_not_move_the_text() {
        let mut v = view(1000);
        v.go_to_page(500);
        v.scroll_by(300.0);
        let before = v.place(500);
        let large = PageSize {
            width: 1191.0,
            height: 842.0,
        };
        v.set_sizes(1, &[large; 300]);
        assert_eq!(v.page_count(), 1000);
        let after = v.place(500);
        assert!(close(before.y, after.y) && close(before.x, after.x));
        // And the stack is consistent.
        v.go_to_page(1);
        assert_eq!(v.current_page(), 1);
        let (one, two) = (v.place(1), v.place(2));
        assert!(close(one.y + one.height + GAP, two.y));
    }

    #[test]
    fn every_page_can_be_reached() {
        let mut v = view(50);
        for page in 0..50 {
            v.go_to_page(page);
            assert!(v.visible().contains(&page));
            if page < 49 {
                assert_eq!(v.current_page(), page);
            }
        }
    }

    #[test]
    fn steps() {
        let mut v = view(1);
        v.zoom_at(ACTUAL_SIZE, Vec2::ZERO);
        assert!(close(v.step(true), 1.1 * ACTUAL_SIZE));
        assert!(close(v.step(false), 0.9 * ACTUAL_SIZE));
        v.zoom_at(1000.0, Vec2::ZERO);
        assert!(close(v.zoom(), MAX_ZOOM * ACTUAL_SIZE));
        assert!(close(v.step(true), v.zoom()));
    }
}
