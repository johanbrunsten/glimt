//! Bookmarks (D-039): at most one on each page, with a name if the reader
//! gives it one. Kept with what Glimt remembers (`state.rs`), never in the
//! PDF. Here are the rules for keeping them, and the list in the side panel.

use crate::document::Document;
use crate::icons::{self, Icon};
use crate::state::Fingerprint;
use crate::strings::{self, Text};
use crate::{search, theme};
use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, Align2, Color32, FontId, Key, Painter, Pos2, Rect, RichText,
    Sense, Shape, TextFormat, Vec2,
};
use std::cmp::Reverse;

/// For all files together. The oldest are forgotten first.
const MAX_MARKS: usize = 10_000;
/// Removed ones are remembered for a while, or another Glimt that still has
/// them would bring them back.
const MAX_REMOVED: usize = 1_000;
const LONGEST_NAME: usize = 120;

/// A bookmark as it is kept. The file is not named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub key: Fingerprint,
    pub page: usize,
    /// Seconds since 1970.
    pub changed: u64,
    /// `None` if it has been removed. Empty if it has no name of its own.
    pub name: Option<String>,
}

impl Mark {
    /// What `Display` writes, without the word before it.
    pub fn parse(text: &str, removed: bool) -> Option<Self> {
        let mut parts = text.splitn(4, ' ');
        Some(Self {
            key: Fingerprint::from_str_radix(parts.next()?, 16).ok()?,
            page: parts.next()?.parse().ok()?,
            changed: parts.next()?.parse().ok()?,
            name: (!removed).then(|| clean(parts.next().unwrap_or_default())),
        })
    }
}

impl std::fmt::Display for Mark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (key, page, changed) = (self.key, self.page, self.changed);
        match self.name.as_deref() {
            None => write!(f, "unmarked {key:032x} {page} {changed}"),
            Some("") => write!(f, "bookmark {key:032x} {page} {changed}"),
            Some(name) => write!(f, "bookmark {key:032x} {page} {changed} {name}"),
        }
    }
}

/// A name on one line, and not too long.
pub fn clean(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    let name: String = words.join(" ").chars().take(LONGEST_NAME).collect();
    name.trim_end().into()
}

/// One for each page: what was done last. Of two done in the same second, the
/// first in the list.
pub fn tidy(marks: &mut Vec<Mark>) {
    marks.sort_by_key(|m| (m.key, m.page, Reverse(m.changed)));
    marks.dedup_by_key(|m| (m.key, m.page));
    for (removed, most) in [(false, MAX_MARKS), (true, MAX_REMOVED)] {
        let of_kind = |m: &Mark| m.name.is_none() == removed;
        let mut times: Vec<u64> = marks
            .iter()
            .filter(|m| of_kind(m))
            .map(|m| m.changed)
            .collect();
        if times.len() > most {
            times.sort_unstable_by_key(|t| Reverse(*t));
            let last = times[most - 1];
            let mut room = most;
            marks.retain(|m| {
                let keep = !of_kind(m) || (m.changed >= last && room > 0);
                room -= usize::from(keep && of_kind(m));
                keep
            });
        }
    }
}

/// A name being typed.
pub struct Renaming {
    page: usize,
    text: String,
    /// The field is to get the keyboard.
    focus: bool,
}

/// What the reader did in the list.
#[derive(Debug, PartialEq, Eq)]
pub enum Act {
    /// Adds or removes the bookmark on this page.
    Toggle(usize),
    Rename(usize, String),
}

const ROW: f32 = 44.0;

/// The bookmarks of the document. `note` says why they are not kept.
pub fn panel(ui: &mut egui::Ui, doc: &mut Document, note: Option<Text>) -> Option<Act> {
    let view = doc.view.as_ref()?;
    let (count, current) = (view.page_count(), view.current_page());
    let mut act = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    let marked = doc.marks.contains_key(&current);
    if search::link(ui, &strings::bookmark_page(current + 1, marked)) {
        act = Some(Act::Toggle(current));
    }
    if let Some(note) = note {
        ui.add(egui::Label::new(RichText::new(note).weak().size(12.0)).wrap());
        ui.add_space(8.0);
    }
    // The file may have become shorter.
    let marks: Vec<(usize, String)> = doc
        .marks
        .range(..count)
        .map(|(page, name)| (*page, name.clone()))
        .collect();
    if marks.is_empty() {
        let keys = crate::commands::Command::Bookmark.shortcuts().first();
        let keys = keys
            .map(|k| ui.ctx().format_shortcut(k))
            .unwrap_or_default();
        let text = strings::no_bookmarks(&keys);
        ui.add(egui::Label::new(RichText::new(text).weak()).wrap());
        return act;
    }
    let mut renaming = doc.renaming.take();
    let mut typing = false;
    let mut go = None;
    egui::ScrollArea::vertical()
        .id_salt(("bookmarks", doc.id))
        .auto_shrink(false)
        .show_rows(ui, ROW, marks.len(), |ui, rows| {
            for (page, name) in marks.get(rows).unwrap_or_default() {
                if let Some(r) = renaming.as_mut().filter(|r| r.page == *page) {
                    typing = field(ui, r);
                    continue;
                }
                match row(ui, *page, name, *page == current) {
                    Some(Click::Go) => go = Some(*page),
                    Some(Click::Remove) => act = Some(Act::Toggle(*page)),
                    Some(Click::Rename) => {
                        renaming = Some(Renaming {
                            page: *page,
                            text: name.clone(),
                            focus: true,
                        });
                        typing = true;
                        ui.ctx().request_repaint();
                    }
                    None => {}
                }
            }
        });
    if typing {
        doc.renaming = renaming;
    } else if let Some(r) = renaming {
        // Done: Enter or a click elsewhere. Escape leaves the name as it was.
        if !ui.input(|i| i.key_pressed(Key::Escape)) {
            act = act.or(Some(Act::Rename(r.page, clean(&r.text))));
        }
    }
    if let Some(page) = go {
        doc.go_to_page(page);
    }
    act
}

/// The name as a text field. Returns whether it is still being typed.
fn field(ui: &mut egui::Ui, renaming: &mut Renaming) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::empty());
    let id = egui::Id::unique("bookmark name");
    let edit = egui::TextEdit::singleline(&mut renaming.text)
        .id(id)
        .char_limit(LONGEST_NAME)
        .hint_text(strings::page_number(renaming.page + 1))
        .margin(vec2(8.0, 6.0));
    let response = ui.put(rect.shrink2(vec2(0.0, 6.0)), edit);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::TextInput, true, strings::BOOKMARK_NAME)
    });
    if std::mem::take(&mut renaming.focus) {
        response.request_focus();
        search::select_all(ui.ctx(), id, &renaming.text);
        return true;
    }
    response.has_focus()
}

enum Click {
    Go,
    Rename,
    Remove,
}

fn row(ui: &mut egui::Ui, page: usize, name: &str, current: bool) -> Option<Click> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let number = strings::page_number(page + 1);
    let label = if name.is_empty() {
        number.clone()
    } else {
        format!("{name}, {number}")
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, current, label.clone())
    });
    // The buttons lie on the row, and show when it is pointed at.
    let place = |n: f32| {
        let center = rect.right_center() - vec2(18.0 + n * 28.0, 0.0);
        Rect::from_center_size(center, Vec2::splat(26.0))
    };
    let button = |place: Rect, what: &str, text: Text| {
        let button = ui.interact(place, response.id.with(what), Sense::click());
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
        button
    };
    let rename = button(place(1.0), "rename", strings::RENAME_BOOKMARK);
    let remove = button(place(0.0), "remove", strings::REMOVE_BOOKMARK);
    let pointed = response.contains_pointer();
    let shown = pointed || rename.has_focus() || remove.has_focus() || response.has_focus();

    let visuals = ui.visuals();
    let painter = ui.painter();
    let fill = if current {
        visuals.selection.bg_fill
    } else if pointed {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    let inner = rect.shrink2(vec2(0.0, 1.0));
    painter.rect_filled(inner, 8.0, fill);
    if response.has_focus() {
        icons::focus_ring(painter, inner, visuals);
    }
    if shown {
        for (button, icon) in [(&rename, Some(Icon::Pencil)), (&remove, None)] {
            let color = if button.hovered() || button.has_focus() {
                painter.rect_filled(button.rect, 6.0, visuals.widgets.hovered.bg_fill);
                visuals.strong_text_color()
            } else {
                visuals.weak_text_color()
            };
            if button.has_focus() {
                icons::focus_ring(painter, button.rect, visuals);
            }
            match icon {
                Some(icon) => icon.paint(painter, button.rect.center(), 15.0, color),
                None => icons::cross(painter, button.rect.center(), color),
            }
        }
    }
    let strong = if current {
        visuals.strong_text_color()
    } else {
        visuals.text_color()
    };
    let end = if shown { place(1.0).min.x } else { rect.max.x } - 6.0;
    let start = rect.min.x + 10.0;
    let title = if name.is_empty() { &number } else { name };
    let font = FontId::proportional(13.0);
    let mut job = LayoutJob::single_section(title.to_owned(), TextFormat::simple(font, strong));
    job.wrap = egui::text::TextWrapping::truncate_at_width((end - start).max(20.0));
    let galley = painter.layout_job(job);
    let cut = galley.elided;
    let y = if name.is_empty() {
        rect.center().y - galley.size().y / 2.0
    } else {
        painter.text(
            pos2(start, rect.max.y - 6.0),
            Align2::LEFT_BOTTOM,
            number,
            FontId::proportional(12.0),
            if current {
                strong
            } else {
                visuals.weak_text_color()
            },
        );
        rect.min.y + 6.0
    };
    painter.galley(pos2(start, y), galley, strong);

    let click = if rename.clicked() {
        Some(Click::Rename)
    } else if remove.clicked() {
        Some(Click::Remove)
    } else {
        response.clicked().then_some(Click::Go)
    };
    rename.on_hover_text(strings::RENAME_BOOKMARK);
    remove.on_hover_text(strings::REMOVE_BOOKMARK);
    if cut {
        response.on_hover_text(name);
    }
    click
}

/// The mark on a page, hanging from its upper edge. `corner` is the upper
/// right of the mark.
pub fn ribbon(painter: &Painter, corner: Pos2, size: Vec2, dark_paper: bool) {
    let color = theme::bookmark(dark_paper);
    let middle = corner.x - size.x / 2.0;
    let notch = corner.y + size.y * 0.75;
    let end = corner.y + size.y;
    // Triangles, since only convex shapes can be filled as one. Without the
    // soft edges of those, there is no seam in the middle.
    let left = corner.x - size.x;
    let mut mesh = egui::Mesh::default();
    for (x, y) in [
        (left, corner.y),
        (corner.x, corner.y),
        (corner.x, end),
        (middle, notch),
        (left, end),
    ] {
        mesh.colored_vertex(pos2(x, y), color);
    }
    for [a, b, c] in [[0, 1, 3], [1, 2, 3], [0, 3, 4]] {
        mesh.add_triangle(a, b, c);
    }
    painter.add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(page: usize, changed: u64, name: Option<&str>) -> Mark {
        Mark {
            key: 7,
            page,
            changed,
            name: name.map(str::to_owned),
        }
    }

    #[test]
    fn written_and_read_back() {
        for m in [
            mark(3, 9, Some("")),
            mark(0, 1, Some("Pumpar 50% klart")),
            mark(4, 2, None),
        ] {
            let text = m.to_string();
            let (word, rest) = text.split_once(' ').unwrap_or_default();
            assert_eq!(Mark::parse(rest, word == "unmarked"), Some(m));
        }
        for damaged in ["", "x 1 2", "7 1", "7 -1 2 a", "7 1 x"] {
            assert_eq!(Mark::parse(damaged, false), None, "{damaged}");
        }
        assert_eq!(clean(" a\n\tb\u{0} "), "a b");
        assert_eq!(clean(&"å".repeat(500)).chars().count(), LONGEST_NAME);
    }

    #[test]
    fn the_latest_change_to_each_page_wins() {
        let mut marks = vec![
            mark(1, 5, Some("här")),
            mark(2, 5, Some("borta")),
            mark(1, 5, Some("samtidigt")),
            mark(2, 6, None),
            mark(3, 1, Some("")),
        ];
        tidy(&mut marks);
        let expected = [
            mark(1, 5, Some("här")),
            mark(2, 6, None),
            mark(3, 1, Some("")),
        ];
        assert_eq!(marks, expected);
    }

    #[test]
    fn there_is_a_limit() {
        let kind = |removed: bool| (!removed).then_some("");
        let mut marks: Vec<_> = (0..MAX_MARKS + 9)
            .map(|n| mark(n, n as u64, kind(false)))
            .chain((0..MAX_REMOVED + 9).map(|n| mark(100_000 + n, n as u64, kind(true))))
            .collect();
        tidy(&mut marks);
        assert_eq!(marks.len(), MAX_MARKS + MAX_REMOVED);
        assert_eq!((marks[0].page, marks[MAX_MARKS].page), (9, 100_009));
    }
}
