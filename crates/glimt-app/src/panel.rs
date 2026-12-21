//! The side panel: thumbnails, table of contents and search.

use crate::document::Document;
use crate::look::Look;
use crate::{strings, theme};
use eframe::egui::{
    self, pos2, scroll_area::ScrollAreaOutput, text::LayoutJob, vec2, Align, Align2, Color32,
    FontId, Layout, Rect, RichText, Sense, Shape, Stroke, StrokeKind, TextFormat,
};
use glimt_core::{Action as Target, OutlineItem};
use std::collections::HashSet;

pub const WIDTH: f32 = 280.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Pages,
    Outline,
    Search,
}

/// Shows the choice of panel and the close button. Returns the new choice;
/// `Some(None)` closes.
pub fn header(ui: &mut egui::Ui, shown: Panel) -> Option<Option<Panel>> {
    let mut choice = None;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (panel, name) in [
            (Panel::Pages, strings::PANEL_PAGES),
            (Panel::Outline, strings::PANEL_OUTLINE),
            (Panel::Search, strings::SEARCH),
        ] {
            if ui.selectable_label(shown == panel, name).clicked() {
                choice = Some(Some(panel));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = egui::Button::new("×").min_size(vec2(24.0, 24.0));
            let close = ui.add(button.frame(false));
            if close.on_hover_text(strings::PANEL_CLOSE).clicked() {
                choice = Some(None);
            }
        });
    });
    ui.add_space(4.0);
    ui.separator();
    choice
}

/// Largest side of a thumbnail, and the height of a row of them.
const THUMBNAIL: f32 = 150.0;
const THUMBNAIL_ROW: f32 = THUMBNAIL + 30.0;
const COLUMNS: usize = 2;
/// Names of the lists, for [`Shown`]. They go with the id of the document,
/// except the matches: all documents share that list.
pub const PAGES: &str = "pages";
pub const OUTLINE: &str = "outline";
pub const HITS: &str = "hits";

/// All pages, two in a row. `follow` brings the page being read into view.
/// Returns whether a page was clicked.
pub fn pages(ui: &mut egui::Ui, doc: &mut Document, look: &Look, follow: bool) -> bool {
    let Some(view) = &doc.view else { return false };
    let (count, current) = (view.page_count(), view.current_page());
    let side = THUMBNAIL * ui.ctx().pixels_per_point().min(2.0);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("thumbnails", doc.id))
        .auto_shrink(false);
    let rows = count.div_ceil(COLUMNS);
    if follow {
        // Not drawn before, or for another document: nothing is in view.
        let shown = Shown::load(ui.ctx(), (PAGES, doc.id)).unwrap_or(Shown {
            offset: f32::INFINITY,
            height: ui.available_height(),
        });
        if let Some(offset) = shown.reveal(current / COLUMNS, THUMBNAIL_ROW, rows) {
            area = area.vertical_scroll_offset(offset);
        }
    }
    let mut clicked = None;
    let output = area.show_rows(ui, THUMBNAIL_ROW, rows, |ui, rows| {
        for row in rows {
            let size = vec2(ui.available_width(), THUMBNAIL_ROW);
            let (rect, _) = ui.allocate_exact_size(size, Sense::empty());
            let width = rect.width() / COLUMNS as f32;
            for column in 0..COLUMNS {
                let page = row * COLUMNS + column;
                if page < count {
                    let min = rect.min + vec2(width * column as f32, 0.0);
                    let cell = Rect::from_min_size(min, vec2(width, THUMBNAIL_ROW));
                    if thumbnail(ui, doc, look, page, cell, page == current, side) {
                        clicked = Some(page);
                    }
                }
            }
        }
    });
    Shown::store(ui.ctx(), (PAGES, doc.id), &output);
    if let Some(page) = clicked {
        doc.go_to_page(page);
    }
    clicked.is_some()
}

/// The part of a list that was in view the last time it was drawn.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub offset: f32,
    pub height: f32,
}

impl Shown {
    pub fn load(ctx: &egui::Context, list: (&'static str, u64)) -> Option<Self> {
        ctx.data(|d| d.get_temp(egui::Id::unique(("list", list))))
    }

    pub fn store<R>(ctx: &egui::Context, list: (&'static str, u64), output: &ScrollAreaOutput<R>) {
        let shown = Self {
            offset: output.state.unclamped_offset().y,
            height: output.inner_rect.height(),
        };
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("list", list)), shown));
    }

    /// Where to scroll to bring `row` to the middle. `None` if all of it is
    /// in view already. Never past the end, from where the list would spring
    /// back.
    pub fn reveal(self, row: usize, row_height: f32, rows: usize) -> Option<f32> {
        let top = row as f32 * row_height;
        let end = self.offset + self.height;
        if top >= self.offset - 0.5 && top + row_height <= end + 0.5 {
            return None;
        }
        let last = (rows as f32 * row_height - self.height).max(0.0);
        Some((top - (self.height - row_height) / 2.0).clamp(0.0, last))
    }
}

#[allow(clippy::too_many_arguments)]
fn thumbnail(
    ui: &mut egui::Ui,
    doc: &mut Document,
    look: &Look,
    page: usize,
    cell: Rect,
    current: bool,
    side: f32,
) -> bool {
    let Some(size) = doc.view.as_ref().map(|v| v.size(page)) else {
        return false;
    };
    let id = ui.scope_id().with(("thumbnail", page));
    let response = ui.interact(cell, id, Sense::click());
    let label = strings::page_number(page + 1);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, current, label.clone())
    });

    let room = vec2(cell.width() - 16.0, THUMBNAIL - 8.0);
    let scale = (room.x / size.width).min(room.y / size.height);
    let paper = vec2(size.width, size.height) * scale;
    let middle = pos2(cell.center().x, cell.min.y + 6.0 + room.y / 2.0);
    let frame = Rect::from_center_size(middle, paper);
    let texture = doc.thumbnail(page, side);
    let visuals = ui.visuals();
    let painter = ui.painter();
    painter.rect_filled(frame, 0.0, look.paper());
    if let Some(texture) = texture {
        if look.has(texture) {
            let tile = [(texture, frame)];
            look.draw(painter, &tile, frame, doc.pictures(page), scale);
        } else {
            ui.ctx().request_repaint();
        }
    }
    let stroke = if current || response.has_focus() {
        Stroke::new(2.0, theme::accent(visuals))
    } else if response.hovered() {
        Stroke::new(1.0, visuals.strong_text_color())
    } else {
        visuals.widgets.noninteractive.bg_stroke
    };
    painter.rect_stroke(frame, 0.0, stroke, StrokeKind::Outside);
    let color = if current {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    painter.text(
        pos2(middle.x, cell.min.y + THUMBNAIL + 10.0),
        Align2::CENTER_CENTER,
        page + 1,
        FontId::proportional(11.0),
        color,
    );
    response.clicked()
}

/// The table of contents and which of its parts are folded.
pub struct Outline {
    items: Vec<OutlineItem>,
    folded: HashSet<usize>,
}

const OUTLINE_ROW: f32 = 26.0;
const INDENT: f32 = 14.0;
/// Deeper entries are not indented further, or there is no room for text.
const MAX_INDENT: usize = 8;

impl Outline {
    pub fn new(items: Vec<OutlineItem>) -> Self {
        let folded = items.iter().enumerate();
        let folded = folded.filter(|(_, i)| !i.open).map(|(n, _)| n).collect();
        Self { items, folded }
    }

    fn is_parent(&self, number: usize) -> bool {
        let depth = |n: usize| self.items.get(n).map_or(0, |i| i.depth);
        depth(number + 1) > depth(number)
    }

    pub fn toggle(&mut self, number: usize) {
        if !self.folded.remove(&number) {
            self.folded.insert(number);
        }
    }

    /// The entries that are not inside a folded one.
    pub fn visible(&self) -> Vec<usize> {
        let mut visible = Vec::new();
        let mut hidden_below = usize::MAX;
        for (number, item) in self.items.iter().enumerate() {
            if item.depth > hidden_below {
                continue;
            }
            hidden_below = if self.folded.contains(&number) {
                item.depth
            } else {
                usize::MAX
            };
            visible.push(number);
        }
        visible
    }

    pub fn target(&self, number: usize) -> Option<Target> {
        self.items.get(number)?.action.clone()
    }

    /// The last of `rows` that begins on `page` or before it.
    fn section(&self, rows: &[usize], page: usize) -> Option<usize> {
        let begins = |n: &usize| match self.items[*n].action {
            Some(Target::Page { page, .. }) => Some((page, *n)),
            _ => None,
        };
        let before = rows.iter().filter_map(begins).filter(|(p, _)| *p <= page);
        before.max().map(|(_, n)| n)
    }
}

/// The table of contents. A click goes there.
pub fn outline(ui: &mut egui::Ui, doc: &mut Document) {
    let page = doc.view.as_ref().map_or(0, |v| v.current_page());
    let id = doc.id;
    let Some(outline) = &mut doc.outline else {
        ui.label(RichText::new(strings::OUTLINE_LOADING).weak());
        return;
    };
    if outline.items.is_empty() {
        ui.label(RichText::new(strings::OUTLINE_EMPTY).weak());
        return;
    }
    let rows = outline.visible();
    let section = outline.section(&rows, page);
    let (mut chosen, mut toggled) = (None, None);
    ui.spacing_mut().item_spacing.y = 0.0;
    let output = egui::ScrollArea::vertical()
        .id_salt(("outline", id))
        .auto_shrink(false)
        .show_rows(ui, OUTLINE_ROW, rows.len(), |ui, range| {
            for number in rows.get(range).unwrap_or_default() {
                let (click, fold) = entry(ui, outline, *number, section == Some(*number));
                if fold {
                    toggled = Some(*number);
                } else if click {
                    chosen = Some(*number);
                }
            }
        });
    Shown::store(ui.ctx(), (OUTLINE, id), &output);
    if let Some(number) = toggled {
        outline.toggle(number);
    } else if let Some(number) = chosen {
        doc.go_to_entry(number);
    }
}

/// One entry. Returns whether it, and whether its triangle, was clicked.
fn entry(ui: &mut egui::Ui, outline: &Outline, number: usize, current: bool) -> (bool, bool) {
    let item = &outline.items[number];
    let parent = outline.is_parent(number);
    let open = !outline.folded.contains(&number);
    let size = vec2(ui.available_width(), OUTLINE_ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let title = if item.title.trim().is_empty() {
        strings::UNTITLED
    } else {
        item.title.trim()
    };
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, current, title));

    let left = rect.min.x + item.depth.min(MAX_INDENT) as f32 * INDENT;
    let triangle = Rect::from_min_size(pos2(left, rect.min.y), vec2(20.0, OUTLINE_ROW));
    let fold = parent && {
        let fold = ui.interact(triangle, response.id.with("fold"), Sense::click());
        fold.widget_info(|| {
            let name = if open { strings::FOLD } else { strings::UNFOLD };
            egui::WidgetInfo::labeled(egui::Role::Button, true, name)
        });
        fold.clicked()
    };

    let visuals = ui.visuals();
    let fill = if current {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    let color = if current {
        visuals.strong_text_color()
    } else if item.action.is_some() {
        visuals.text_color()
    } else {
        visuals.weak_text_color()
    };
    let painter = ui.painter();
    painter.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 4.0, fill);
    if parent {
        let c = triangle.center();
        let points = if open {
            [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
        } else {
            [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)]
        };
        let points = points.map(|p| c + p).to_vec();
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
    let start = left + 20.0;
    let font = FontId::proportional(13.0);
    let title = title.replace(char::is_whitespace, " ");
    let mut job = LayoutJob::single_section(title.clone(), TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.max.x - 6.0 - start).max(20.0));
    let galley = painter.layout_job(job);
    let cut = galley.elided;
    let y = rect.center().y - galley.size().y / 2.0;
    painter.galley(pos2(start, y), galley, color);
    let clicked = response.clicked() && item.action.is_some();
    if cut {
        response.on_hover_text(title);
    }
    (clicked, fold)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(items: &[(usize, bool, Option<usize>)]) -> Outline {
        let item = |(depth, open, page): &(usize, bool, Option<usize>)| OutlineItem {
            title: String::new(),
            depth: *depth,
            open: *open,
            action: page.map(|page| Target::Page { page, y: None }),
        };
        Outline::new(items.iter().map(item).collect())
    }

    #[test]
    fn folding_hides_everything_inside() {
        let mut o = outline(&[
            (0, true, Some(0)),
            (1, false, Some(1)),
            (2, false, Some(2)),
            (3, false, Some(3)),
            (1, false, Some(5)),
            (0, false, Some(9)),
        ]);
        assert_eq!(o.visible(), [0, 1, 4, 5]);
        assert!(o.is_parent(1) && !o.is_parent(3) && !o.is_parent(5));
        // Page 4 is in the folded entry 3: its nearest visible parent.
        assert_eq!(o.section(&o.visible(), 4), Some(1));
        o.toggle(1);
        assert_eq!(o.visible(), [0, 1, 2, 4, 5]);
        assert_eq!(o.section(&o.visible(), 4), Some(2));
        o.toggle(0);
        assert_eq!(o.visible(), [0, 5]);
        assert_eq!(o.section(&o.visible(), 8), Some(0));
        assert_eq!(outline(&[(0, true, None)]).section(&[0], 8), None);
    }
}
