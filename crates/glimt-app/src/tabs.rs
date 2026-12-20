//! The open documents and the row of tabs above them.

use crate::document::Document;
use crate::{strings, theme};
use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, Align2, CursorIcon, FontId, Id, PointerButton, Rect, Sense,
    Stroke, TextFormat,
};
use std::path::Path;

pub const HEIGHT: f32 = 34.0;
const WIDEST: f32 = 220.0;
const NARROWEST: f32 = 96.0;
const CLOSE: f32 = 18.0;

#[derive(Default)]
pub struct Tabs {
    list: Vec<Document>,
    /// Less than the number of tabs, or 0.
    active: usize,
    /// Bring the active tab into view in the row.
    reveal: bool,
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
        self.list.iter().position(|d| d.path == path)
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
    fn title(&self, number: usize) -> String {
        let doc = &self.list[number];
        let same = self.list.iter().filter(|d| d.name == doc.name).count();
        let folder = doc.path.parent().and_then(Path::file_name);
        match folder.filter(|_| same > 1) {
            Some(folder) => strings::name_in_folder(&doc.name, &folder.to_string_lossy()),
            None => doc.name.clone(),
        }
    }

    /// Shows the row. Returns what the reader did.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<TabAction> {
        let mut action = None;
        let count = self.list.len();
        let width = (ui.available_width() / count.max(1) as f32).clamp(NARROWEST, WIDEST);
        ui.spacing_mut().item_spacing.x = 0.0;
        egui::ScrollArea::horizontal()
            .id_salt("tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                let size = vec2(width * count as f32, HEIGHT);
                let (row, _) = ui.allocate_exact_size(size, Sense::empty());
                for number in 0..count {
                    let min = row.min + vec2(width * number as f32, 0.0);
                    let rect = Rect::from_min_size(min, vec2(width, HEIGHT));
                    if let Some(a) = self.tab(ui, number, rect, row) {
                        action = Some(a);
                    }
                    if number == self.active && std::mem::take(&mut self.reveal) {
                        ui.scroll_to_rect(rect, None);
                    }
                }
            });
        action
    }

    fn tab(&self, ui: &mut egui::Ui, number: usize, rect: Rect, row: Rect) -> Option<TabAction> {
        let doc = &self.list[number];
        let active = number == self.active;
        let title = self.title(number);
        // By document, so that a drag goes on when the tab changes place.
        let id = Id::unique(("tab", doc.id));
        let response = ui.interact(rect, id, Sense::click_and_drag());
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Tab, true, active, title.clone())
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
        let accent = theme::accent(visuals);
        let (fill, color) = if active {
            (visuals.panel_fill, visuals.strong_text_color())
        } else if hovered {
            (visuals.widgets.hovered.weak_bg_fill, visuals.text_color())
        } else {
            (egui::Color32::TRANSPARENT, visuals.weak_text_color())
        };
        let line = visuals.widgets.noninteractive.bg_stroke;
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        painter.rect_filled(rect, 0.0, fill);
        if active {
            let top = Rect::from_min_size(rect.min, vec2(rect.width(), 2.0));
            painter.rect_filled(top, 0.0, accent);
        }
        painter.vline(rect.max.x - 0.5, rect.y_range().shrink(8.0), line);
        if response.has_focus() {
            let stroke = Stroke::new(1.5, accent);
            painter.rect_stroke(rect.shrink(2.0), 3.0, stroke, egui::StrokeKind::Inside);
        }

        let room = rect.width() - 12.0 - CLOSE - 10.0;
        let format = TextFormat::simple(FontId::proportional(13.0), color);
        let mut job = LayoutJob::single_section(title, format);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = painter.layout_job(job);
        let y = rect.center().y - galley.size().y / 2.0;
        painter.galley(pos2(rect.min.x + 12.0, y), galley, color);

        if active || hovered {
            let center = pos2(rect.max.x - 6.0 - CLOSE / 2.0, rect.center().y);
            let area = Rect::from_center_size(center, vec2(CLOSE, CLOSE));
            // A drag that passes over it is not a press on it.
            let close = ui.interact(area, id.with("close"), Sense::click());
            close.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, strings::CLOSE_TAB)
            });
            if close.hovered() {
                let fill = ui.visuals().widgets.hovered.bg_fill;
                painter.rect_filled(area, 4.0, fill);
            }
            let font = FontId::proportional(15.0);
            painter.text(center, Align2::CENTER_CENTER, "×", font, color);
            if close.clicked() {
                action = Some(TabAction::Close(number));
            } else if close.is_pointer_button_down_on() {
                action = None;
            }
        }
        response.on_hover_text(doc.path.to_string_lossy());
        action
    }
}
