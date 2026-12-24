//! The open documents and the row of tabs above them.

use crate::document::Document;
use crate::{icons, strings, theme};
use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, CursorIcon, FontId, Id, PointerButton, Rect, Sense,
    TextFormat,
};
use std::path::Path;

pub const HEIGHT: f32 = 34.0;
const WIDEST: f32 = 240.0;
/// Between two tabs.
const SPACE: f32 = 4.0;
const NARROWEST: f32 = 96.0;
const CLOSE: f32 = 18.0;
/// Where the row goes on past its end, the last part fades.
const FADE: f32 = 28.0;
/// The paper clip of an attachment.
const CLIP: f32 = 14.0;

#[derive(Default)]
pub struct Tabs {
    list: Vec<Document>,
    /// Less than the number of tabs, or 0.
    active: usize,
    /// Bring the active tab into view in the row.
    reveal: bool,
    /// Where the first tab was last drawn.
    first: Option<Rect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabAction {
    Select(usize),
    Close(usize),
    Move(usize, usize),
}

impl Tabs {
    pub fn current(&self) -> Option<&Document> {
        self.list.get(self.active)
    }

    pub fn current_mut(&mut self) -> Option<&mut Document> {
        self.list.get_mut(self.active)
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        self.list.iter_mut()
    }

    pub fn position(&self, path: &Path) -> Option<usize> {
        self.list.iter().position(|d| d.file() == Some(path))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Document> {
        self.list.iter()
    }

    /// Adds a document and perhaps shows it. One from the last session goes
    /// where it was among the others from there, the rest go last.
    pub fn add(&mut self, mut doc: Document, show: bool) {
        let before = |other: &Document| match (doc.slot, other.slot) {
            (Some(slot), Some(other)) => other > slot,
            (Some(_), None) => true,
            (None, _) => false,
        };
        let at = self.list.iter().position(before).unwrap_or(self.list.len());
        let first = self.list.is_empty();
        if !first && !show {
            doc.suspend();
        }
        self.list.insert(at, doc);
        if !first && at <= self.active {
            self.active += 1;
        }
        if show || first {
            self.select(at);
        }
    }

    pub fn select(&mut self, number: usize) {
        if number < self.list.len() && number != self.active {
            if let Some(old) = self.current_mut() {
                old.suspend();
            }
            self.active = number;
        }
        self.reveal = true;
    }

    /// The next or previous one, starting over at the end.
    pub fn step(&mut self, forward: bool) {
        let count = self.list.len();
        if count > 1 {
            let step = if forward { 1 } else { count - 1 };
            self.select((self.active + step) % count);
        }
    }

    /// Closing the active tab shows the one after it, or else the last.
    pub fn close(&mut self, number: usize) {
        if number >= self.list.len() {
            return;
        }
        self.list.remove(number);
        if number < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.list.len().saturating_sub(1));
        self.reveal = true;
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.active = 0;
    }

    /// Moves a tab. The same document stays active.
    pub fn shift(&mut self, from: usize, to: usize) {
        if from.max(to) >= self.list.len() {
            return;
        }
        let doc = self.list.remove(from);
        self.list.insert(to, doc);
        let active = self.active;
        self.active = if active == from {
            to
        } else if from < active && active <= to {
            active - 1
        } else if to <= active && active < from {
            active + 1
        } else {
            active
        };
    }

    /// The name on a tab: with its folder if another has the same name.
    pub fn title(&self, number: usize) -> String {
        let doc = &self.list[number];
        let same = self.list.iter().filter(|d| d.name == doc.name).count();
        let folder = doc.path.parent().and_then(Path::file_name);
        match folder.filter(|_| same > 1) {
            Some(folder) => strings::name_in_folder(&doc.name, &folder.to_string_lossy()),
            None => doc.name.clone(),
        }
    }

    /// The width the row would like to have.
    pub fn width(&self) -> f32 {
        WIDEST * self.list.len() as f32
    }

    /// Where a tab was last drawn.
    #[cfg(test)]
    pub fn place(&self, number: usize) -> Rect {
        let first = self.first.unwrap_or(Rect::NOTHING);
        first.translate(vec2(first.width() * number as f32, 0.0))
    }

    /// Whether all tabs show at once in a row of this width.
    pub fn fit(&self, room: f32) -> bool {
        NARROWEST * self.list.len() as f32 <= room
    }

    /// The names of all, for when they do not. Returns the one chosen.
    pub fn list(&self, ui: &mut egui::Ui, just_opened: bool) -> Option<TabAction> {
        let mut action = None;
        ui.set_max_width(420.0);
        ui.spacing_mut().button_padding.x = 10.0;
        let height = (ui.ctx().content_rect().height() - 120.0).clamp(120.0, 560.0);
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                for (number, doc) in self.list.iter().enumerate() {
                    let active = number == self.active;
                    let button = egui::Button::new(self.title(number))
                        .selected(active)
                        .min_size(vec2(200.0, 28.0))
                        .truncate();
                    let row = ui.add(button).on_hover_text(whole_name(doc));
                    if active && just_opened {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        action = Some(TabAction::Select(number));
                    }
                }
            });
        action
    }

    /// Shows the row, on a ground of this colour. Returns what the reader did.
    pub fn show(&mut self, ui: &mut egui::Ui, ground: egui::Color32) -> Option<TabAction> {
        let mut action = None;
        let count = self.list.len();
        let width = (ui.available_width() / count.max(1) as f32).clamp(NARROWEST, WIDEST);
        ui.spacing_mut().item_spacing.x = 0.0;
        // An ordinary mouse wheel moves the row too.
        ui.style_mut().always_scroll_the_only_direction = true;
        let shown = egui::ScrollArea::horizontal()
            .id_salt("tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                let size = vec2(width * count as f32, HEIGHT);
                let (row, _) = ui.allocate_exact_size(size, Sense::empty());
                for number in 0..count {
                    let min = row.min + vec2(width * number as f32, 0.0);
                    let rect = Rect::from_min_size(min, vec2(width, HEIGHT));
                    if number == 0 {
                        self.first = Some(rect);
                    }
                    if let Some(a) = self.tab(ui, number, rect, row) {
                        action = Some(a);
                    }
                    if number == self.active && std::mem::take(&mut self.reveal) {
                        // Clear of the part that fades.
                        ui.scroll_to_rect(rect.expand2(vec2(FADE, 0.0)), None);
                    }
                }
            });
        let (area, before) = (shown.inner_rect, shown.state.clamped_offset().x);
        let after = shown.content_size.x - area.width() - before;
        for (more, edge, inwards) in [(before, area.min.x, FADE), (after, area.max.x, -FADE)] {
            // Not at once, but as the row begins to move.
            let part = (more / FADE).clamp(0.0, 1.0);
            if part > 0.0 {
                fade(
                    ui.painter(),
                    area,
                    edge,
                    inwards,
                    ground.gamma_multiply(part),
                );
            }
        }
        action
    }

    fn tab(&self, ui: &mut egui::Ui, number: usize, rect: Rect, row: Rect) -> Option<TabAction> {
        let doc = &self.list[number];
        let active = number == self.active;
        let title = self.title(number);
        let attached = doc.saved_at().is_none();
        // By document, so that a drag goes on when the tab changes place.
        let id = Id::unique(("tab", doc.id));
        let response = ui.interact(rect, id, Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Tab,
                true,
                active,
                if attached {
                    strings::attachment_hint(&title)
                } else {
                    title.clone()
                },
            )
        });
        let mut action = None;
        if response.is_pointer_button_down_on() && !active {
            action = Some(TabAction::Select(number));
        }
        if response.clicked() {
            action = Some(TabAction::Select(number));
        }
        if response.clicked_by(PointerButton::Middle) {
            action = Some(TabAction::Close(number));
        }
        if let Some(pointer) = response
            .interact_pointer_pos()
            .filter(|_| response.dragged_by(PointerButton::Primary))
        {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            let at = ((pointer.x - row.min.x) / rect.width()).max(0.0) as usize;
            let to = at.min(self.list.len() - 1);
            if to != number {
                action = Some(TabAction::Move(number, to));
            }
        }
        let hovered = ui.rect_contains_pointer(rect);

        let visuals = ui.visuals();
        let (fill, color) = if active {
            (theme::tab(visuals), visuals.strong_text_color())
        } else if hovered {
            (visuals.widgets.hovered.weak_bg_fill, visuals.text_color())
        } else {
            (egui::Color32::TRANSPARENT, visuals.weak_text_color())
        };
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let pill = Rect::from_min_max(rect.min, rect.max - vec2(SPACE, 0.0));
        painter.rect_filled(pill, 9.0, fill);
        if !active {
            let edge = egui::Stroke::new(1.0, theme::tab_edge(visuals));
            painter.rect_stroke(pill, 9.0, edge, egui::StrokeKind::Inside);
        }
        if response.has_focus() {
            icons::focus_ring(&painter, pill, visuals);
        }

        let mut left = pill.min.x + 12.0;
        if attached {
            // It is not there the next time Glimt starts.
            let center = pos2(left + CLIP / 2.0, pill.center().y);
            icons::Icon::Clip.paint(&painter, center, CLIP, color);
            left += CLIP + 5.0;
        }
        let room = pill.max.x - left - CLOSE - 12.0;
        let family = if active {
            egui::FontFamily::Name(crate::fonts::MEDIUM.into())
        } else {
            egui::FontFamily::Proportional
        };
        let format = TextFormat::simple(FontId::new(13.0, family), color);
        let mut job = LayoutJob::single_section(title, format);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = painter.layout_job(job);
        let y = pill.center().y - galley.size().y / 2.0;
        painter.galley(pos2(left, y), galley, color);

        if active || hovered {
            let center = pos2(pill.max.x - 7.0 - CLOSE / 2.0, pill.center().y);
            let area = Rect::from_center_size(center, vec2(CLOSE, CLOSE));
            // A drag that passes over it is not a press on it.
            let close = ui.interact(area, id.with("close"), Sense::click());
            close.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, strings::CLOSE_TAB)
            });
            if close.hovered() {
                let fill = ui.visuals().widgets.active.bg_fill;
                painter.rect_filled(area, 5.0, fill);
            }
            if close.has_focus() {
                icons::focus_ring(&painter, area, ui.visuals());
            }
            icons::cross(&painter, center, color);
            if close.clicked() {
                action = Some(TabAction::Close(number));
            } else if close.is_pointer_button_down_on() {
                action = None;
            }
        }
        response.on_hover_text(whole_name(doc));
        action
    }
}

/// Where a document is, or that it is an attachment.
fn whole_name(doc: &Document) -> String {
    match doc.saved_at() {
        Some(path) => path.to_string_lossy().into_owned(),
        None => strings::attachment_hint(&doc.name),
    }
}

/// Covers what is at the edge, less and less further in.
fn fade(painter: &egui::Painter, area: Rect, edge: f32, inwards: f32, color: egui::Color32) {
    let mut mesh = egui::Mesh::default();
    for (x, color) in [(edge, color), (edge + inwards, egui::Color32::TRANSPARENT)] {
        mesh.colored_vertex(pos2(x, area.min.y), color);
        mesh.colored_vertex(pos2(x, area.max.y), color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
}
