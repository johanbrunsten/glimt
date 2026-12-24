//! The side panel: thumbnails, table of contents, bookmarks and search.

use crate::document::Document;
use crate::icons::Icon;
use crate::look::{Look, PageMode};
use crate::strings::{self, Text};
use crate::{icons, theme};
use eframe::egui::{
    self, pos2, scroll_area::ScrollAreaOutput, text::LayoutJob, vec2, Align2, Color32, FontId,
    Rect, RichText, Sense, Shape, Stroke, StrokeKind, TextFormat,
};
use glimt_core::{Action as Target, OutlineItem};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Pages,
    Outline,
    Bookmarks,
    Search,
}

/// The width of the panel, the same for all of them. The reader can change
/// it within limits.
pub const WIDTH: f32 = 250.0;
const NARROWEST: f32 = 216.0;
pub const HEADER: f32 = 34.0;
const WIDEST: f32 = 420.0;

/// A width that is allowed in a window of this width.
pub fn allowed_width(width: f32, window: f32) -> f32 {
    let most = WIDEST.min(window / 2.0).max(NARROWEST);
    if width.is_finite() {
        width.clamp(NARROWEST, most)
    } else {
        WIDTH
    }
}

/// Shows the choice of panel. Returns the new one.
pub fn header(ui: &mut egui::Ui, shown: Panel) -> Option<Panel> {
    const PANELS: [Panel; 4] = [
        Panel::Pages,
        Panel::Outline,
        Panel::Bookmarks,
        Panel::Search,
    ];
    let names = [
        strings::PANEL_PAGES,
        strings::PANEL_OUTLINE,
        strings::BOOKMARKS,
        strings::SEARCH,
    ];
    // Four names do not fit. They show when pointed at.
    let icons = [Icon::Pages, Icon::Outline, Icon::Bookmark, Icon::Search];
    let place = PANELS.iter().position(|p| *p == shown).unwrap_or(0);
    choose(ui, &names, &icons, place).map(|n| PANELS[n])
}

/// A row of names, of which one is chosen. Returns the new one.
pub fn segments(ui: &mut egui::Ui, names: &[Text], shown: usize) -> Option<usize> {
    choose(ui, names, &[], shown)
}

/// Shows `icons` instead of the names, if there are any.
fn choose(ui: &mut egui::Ui, names: &[Text], icons: &[Icon], shown: usize) -> Option<usize> {
    let mut choice = None;
    let size = vec2(ui.available_width(), HEADER);
    let (row, _) = ui.allocate_exact_size(size, Sense::empty());
    let sunken = theme::sunken(ui.visuals());
    ui.painter().rect_filled(row, 9.0, sunken);
    let inner = row.shrink(3.0);
    let width = inner.width() / names.len() as f32;
    // The mark slides to the one that is chosen.
    let time = ui.style().animation_time * 0.75;
    let id = ui.scope_id().with("chosen panel");
    let place = ui.ctx().animate_value_with_time(id, shown as f32, time);
    let mark = Rect::from_min_size(
        inner.min + vec2(width * place, 0.0),
        vec2(width, inner.height()),
    );
    let raised = theme::raised_choice(ui.visuals());
    ui.painter().rect_filled(mark, 7.0, raised);
    for (n, name) in names.iter().enumerate() {
        let min = inner.min + vec2(width * n as f32, 0.0);
        let rect = Rect::from_min_size(min, vec2(width, inner.height()));
        let id = ui.scope_id().with(("panel", n));
        let response = ui.interact(rect, id, Sense::click());
        let active = shown == n;
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, *name));
        let visuals = ui.visuals();
        let color = if active || response.hovered() {
            visuals.strong_text_color()
        } else {
            visuals.weak_text_color()
        };
        let painter = ui.painter();
        if response.has_focus() {
            icons::focus_ring(painter, rect, visuals);
        }
        let font = FontId::new(13.0, egui::FontFamily::Name(crate::fonts::MEDIUM.into()));
        match icons.get(n) {
            Some(icon) => icon.paint(painter, rect.center(), 17.0, color),
            None => {
                painter.text(rect.center(), Align2::CENTER_CENTER, name, font, color);
            }
        }
        if response.clicked() {
            choice = Some(n);
        }
        if !icons.is_empty() {
            response.on_hover_text(*name);
        }
    }
    ui.add_space(8.0);
    choice
}

/// Largest side of a thumbnail, and the height of a row of them.
const THUMBNAIL: f32 = 150.0;
const THUMBNAIL_ROW: f32 = THUMBNAIL + 34.0;
/// With room for two of this width, the pages are shown two and two.
const THUMBNAIL_COLUMN: f32 = 140.0;
/// Names of the lists, for [`Shown`]. They go with the id of the document,
/// except the matches: all documents share that list.
pub const PAGES: &str = "pages";
pub const OUTLINE: &str = "outline";
pub const HITS: &str = "hits";

/// All pages. `follow` brings the page being read into view.
/// Returns whether a page was clicked.
pub fn pages(ui: &mut egui::Ui, doc: &mut Document, look: &Look, follow: bool) -> bool {
    let Some(view) = &doc.view else { return false };
    let (count, current) = (view.page_count(), view.current_page());
    let side = THUMBNAIL * ui.ctx().pixels_per_point().min(2.0);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("thumbnails", doc.id))
        .auto_shrink(false);
    let columns = if ui.available_width() >= 2.0 * THUMBNAIL_COLUMN {
        2
    } else {
        1
    };
    let rows = count.div_ceil(columns);
    // Other columns, other rows: find the page again.
    let id = egui::Id::unique("thumbnail columns");
    let before = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(id, columns), columns));
    if follow || before != columns {
        // Not drawn before, or for another document: nothing is in view.
        let shown = Shown::load(ui.ctx(), (PAGES, doc.id)).unwrap_or(Shown {
            offset: f32::INFINITY,
            height: ui.available_height(),
        });
        if let Some(offset) = shown.reveal(current / columns, THUMBNAIL_ROW, rows) {
            area = area.vertical_scroll_offset(offset);
        }
    }
    let mut clicked = None;
    let output = area.show_rows(ui, THUMBNAIL_ROW, rows, |ui, rows| {
        for row in rows {
            let size = vec2(ui.available_width(), THUMBNAIL_ROW);
            let (line, _) = ui.allocate_exact_size(size, Sense::empty());
            let size = vec2(size.x / columns as f32, size.y);
            for column in 0..columns {
                let page = row * columns + column;
                if page >= count {
                    break;
                }
                let corner = line.min + vec2(size.x * column as f32, 0.0);
                let cell = Rect::from_min_size(corner, size);
                if thumbnail(ui, doc, look, page, cell, page == current, side) {
                    clicked = Some(page);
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
    let marked = doc.marks.contains_key(&page);
    let mut label = strings::page_number(page + 1);
    if marked {
        label = strings::bookmarked(&label);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, current, label.clone())
    });

    let room = vec2(cell.width() - 32.0, THUMBNAIL - 8.0);
    let scale = (room.x / size.width).min(room.y / size.height);
    let paper = vec2(size.width, size.height) * scale;
    let middle = pos2(cell.center().x, cell.min.y + 9.0 + room.y / 2.0);
    let frame = Rect::from_center_size(middle, paper);
    let texture = doc.thumbnail(page, side);
    let visuals = ui.visuals();
    let painter = ui.painter();
    if current {
        let area = cell.shrink2(vec2(6.0, 1.0));
        painter.rect_filled(area, 10.0, visuals.selection.bg_fill);
    }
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
    if marked {
        let corner = frame.right_top() - vec2(8.0, 0.0);
        let dark = look.mode == PageMode::Inverted;
        crate::bookmarks::ribbon(painter, corner, vec2(10.0, 16.0), dark);
    }
    let color = if current {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    };
    painter.text(
        pos2(middle.x, cell.min.y + THUMBNAIL + 18.0),
        Align2::CENTER_CENTER,
        page + 1,
        FontId::proportional(12.0),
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
        strings::UNTITLED.get()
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
    painter.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 7.0, fill);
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
