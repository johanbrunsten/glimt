//! The search of one document: the query, the matches so far, the chosen
//! one, and the panel that shows them.

use crate::strings;
use eframe::egui::{
    self, text::LayoutJob, vec2, Align, Color32, FontId, Key, Layout, Modifiers, RichText, Sense,
    TextFormat,
};
use glimt_core::{DocumentWorker, Hit, PageHits, PageText, Quad, Query, SearchProgress};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

pub const PANEL_WIDTH: f32 = 280.0;
const ROW: f32 = 46.0;
/// Characters of context before and after a match in the list.
const BEFORE: usize = 16;
const AFTER: usize = 80;

/// What the reader did in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Changed,
    Next,
    Previous,
    /// A row in the list.
    Choose(usize),
    Close,
}

struct Found {
    hits: PageHits,
    /// Number of matches on earlier pages.
    first: usize,
}

#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub input: String,
    pub whole_words: bool,
    /// Move the keyboard to the field and select its text.
    pub focus: bool,
    /// The search last sent to the worker.
    id: u64,
    /// The search that the matches below are from.
    shown: Option<u64>,
    running: bool,
    /// Sorted by page.
    found: Vec<Found>,
    total: usize,
    searched: usize,
    capped: bool,
    /// The page the reader was on; the first match from there is chosen.
    from: usize,
    /// Number of the chosen match.
    chosen: Option<usize>,
    /// Scroll the list to the chosen match.
    scroll_list: bool,
    /// The page and match to bring into view when its place is known.
    pub reveal: Option<(usize, Hit)>,
    /// Text with positions, for the pages on screen.
    texts: HashMap<usize, Arc<PageText>>,
    /// Pages last asked for.
    asked: Vec<usize>,
    /// The document's text: bytes, once it is all indexed.
    pub indexed: Option<usize>,
}

impl Search {
    /// Sends the query to the worker. Matches of the old one stay until the
    /// first report of the new one, so that nothing flickers while typing.
    pub fn start(&mut self, worker: &DocumentWorker, page: usize) {
        let query = Query::new(&self.input, self.whole_words);
        self.running = query.is_some();
        self.from = page;
        self.reveal = None;
        if query.is_none() {
            self.clear();
        }
        self.id = worker.search(query, page);
    }

    pub fn close(&mut self, worker: &DocumentWorker) {
        self.open = false;
        self.running = false;
        self.reveal = None;
        self.clear();
        self.id = worker.search(None, 0);
    }

    fn clear(&mut self) {
        self.found.clear();
        self.total = 0;
        self.searched = 0;
        self.capped = false;
        self.chosen = None;
    }

    pub fn receive(&mut self, progress: SearchProgress, pages: usize) {
        if progress.id != self.id {
            return;
        }
        if self.shown.replace(progress.id) != Some(progress.id) {
            self.clear();
        }
        let chosen = self.chosen.and_then(|n| self.hit(n));
        self.searched = progress.searched;
        self.capped = progress.capped;
        self.running = !progress.finished;
        if !progress.found.is_empty() {
            self.found.extend(
                progress
                    .found
                    .into_iter()
                    .map(|hits| Found { hits, first: 0 }),
            );
            self.found.sort_by_key(|f| f.hits.page);
            self.total = 0;
            for found in &mut self.found {
                found.first = self.total;
                self.total += found.hits.hits.len();
            }
        }
        match chosen {
            // Matches on earlier pages change its number.
            Some((page, hit)) => {
                self.chosen = self
                    .found
                    .iter()
                    .find(|f| f.hits.page == page)
                    .and_then(|f| Some(f.first + f.hits.hits.iter().position(|h| *h == hit)?));
            }
            None => self.choose_first(progress.in_order, pages),
        }
    }

    /// Chooses the first match from where the reader was, once it is
    /// certain that there is none before it.
    fn choose_first(&mut self, in_order: usize, pages: usize) {
        let distance = |f: &Found| (f.hits.page + pages - self.from) % pages.max(1);
        let nearest = self.found.iter().min_by_key(|f| distance(f));
        if let Some(found) = nearest.filter(|f| distance(f) < in_order || !self.running) {
            self.choose(found.first);
        }
    }

    pub fn choose(&mut self, number: usize) {
        if let Some((page, hit)) = self.hit(number) {
            self.chosen = Some(number);
            self.reveal = Some((page, hit));
            self.scroll_list = true;
        }
    }

    /// The next or previous match, starting over at the end.
    pub fn step(&mut self, forward: bool) {
        let Some(chosen) = self.chosen.filter(|_| self.total > 0) else {
            return;
        };
        let step = if forward { 1 } else { self.total - 1 };
        self.choose((chosen + step) % self.total);
    }

    fn on_page(&self, page: usize) -> Option<&Found> {
        let i = self
            .found
            .binary_search_by_key(&page, |f| f.hits.page)
            .ok()?;
        self.found.get(i)
    }

    fn locate(&self, number: usize) -> Option<(&Found, Hit)> {
        let i = self.found.partition_point(|f| f.first <= number);
        let found = self.found.get(i.checked_sub(1)?)?;
        Some((found, *found.hits.hits.get(number - found.first)?))
    }

    fn hit(&self, number: usize) -> Option<(usize, Hit)> {
        self.locate(number).map(|(f, hit)| (f.hits.page, hit))
    }

    /// (number of the chosen match from 1, number of matches).
    #[cfg(test)]
    pub fn position(&self) -> (usize, usize) {
        (self.chosen.map_or(0, |n| n + 1), self.total)
    }

    #[cfg(test)]
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Asks for the positions on pages that show matches, and forgets those
    /// no longer near the screen.
    pub fn want_texts(&mut self, worker: &DocumentWorker, near: Range<usize>) {
        let reveal = self.reveal.map(|(page, _)| page);
        self.texts
            .retain(|page, _| near.contains(page) || reveal == Some(*page));
        let mut pages: Vec<usize> = reveal.into_iter().collect();
        pages.extend(near.filter(|p| Some(*p) != reveal && self.on_page(*p).is_some()));
        pages.retain(|page| !self.texts.contains_key(page));
        if pages != self.asked {
            self.asked.clone_from(&pages);
            worker.want_text(pages);
        }
    }

    pub fn receive_text(&mut self, page: usize, text: Arc<PageText>) {
        self.texts.insert(page, text);
        // If it has been asked for anew since, the answer is the same.
        self.asked.retain(|p| *p != page);
    }

    /// Where the match to reveal is, once known. Empty if it has no place.
    pub fn take_reveal(&mut self) -> Option<(usize, Vec<Quad>)> {
        let (page, hit) = self.reveal?;
        let quads = self.texts.get(&page)?.quads(hit.range());
        self.reveal = None;
        Some((page, quads))
    }

    /// The areas to mark on `page`, and whether each is the chosen match.
    pub fn marks(&self, page: usize) -> Vec<(Quad, bool)> {
        let (Some(found), Some(text)) = (self.on_page(page), self.texts.get(&page)) else {
            return Vec::new();
        };
        let chosen = self.chosen.and_then(|n| n.checked_sub(found.first));
        let hits = found.hits.hits.iter().enumerate();
        hits.flat_map(|(i, hit)| {
            let quads = text.quads(hit.range()).into_iter();
            quads.map(move |q| (q, Some(i) == chosen))
        })
        .collect()
    }

    /// Shows the panel. Returns what the reader did.
    pub fn panel(&mut self, ui: &mut egui::Ui, pages: usize) -> Option<Action> {
        let mut action = None;
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close = ui
                    .add(
                        egui::Button::new("×")
                            .min_size(vec2(24.0, 24.0))
                            .frame(false),
                    )
                    .on_hover_text(strings::with_shortcut(strings::SEARCH_CLOSE, "Esc"));
                if close.clicked() {
                    action = Some(Action::Close);
                }
                if let Some(a) = self.field(ui) {
                    action = Some(a);
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut self.whole_words, strings::WHOLE_WORDS)
                .changed()
            {
                action = Some(Action::Changed);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let any = self.total > 0;
                for (down, hint, shortcut, a) in [
                    (true, strings::NEXT_HIT, "Enter", Action::Next),
                    (
                        false,
                        strings::PREVIOUS_HIT,
                        strings::SHIFT_ENTER,
                        Action::Previous,
                    ),
                ] {
                    let button = arrow_button(ui, any, down, hint)
                        .on_hover_text(strings::with_shortcut(hint, shortcut));
                    if button.clicked() {
                        action = Some(a);
                    }
                }
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new(self.status(pages)).weak());
        ui.add_space(4.0);
        ui.separator();
        if let Some(number) = self.list(ui) {
            action = Some(Action::Choose(number));
        }
        action
    }

    fn field(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut action = None;
        let id = egui::Id::unique("search-field");
        // Before the field sees them, or Enter would take the keyboard away.
        if ui.memory(|m| m.has_focus(id)) {
            let pressed = |m, key| ui.input_mut(|i| i.consume_key(m, key));
            if pressed(Modifiers::SHIFT, Key::Enter) {
                action = Some(Action::Previous);
            } else if pressed(Modifiers::NONE, Key::Enter) {
                action = Some(Action::Next);
            }
        }
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.input)
                .id(id)
                .hint_text(strings::SEARCH_HINT)
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.focus) {
            field.request_focus();
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let end = egui::text::CCursor::new(self.input.chars().count());
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
        if field.changed() {
            action = Some(Action::Changed);
        }
        action
    }

    /// One line: the count, or why there is none.
    fn status(&self, pages: usize) -> String {
        if self.indexed == Some(0) {
            return strings::NO_TEXT.into();
        }
        if Query::new(&self.input, false).is_none() {
            return String::new();
        }
        let mut status = match (self.total, self.running) {
            (0, true) => String::new(),
            (0, false) => return strings::NO_HITS.into(),
            (total, _) => strings::hits(self.chosen.map(|n| n + 1), total, self.capped),
        };
        if self.running {
            if !status.is_empty() {
                status.push_str(" · ");
            }
            status.push_str(&strings::searching(self.searched, pages));
        }
        status
    }

    fn list(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let mut clicked = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if std::mem::take(&mut self.scroll_list) {
            if let Some(chosen) = self.chosen {
                let middle = (ui.available_height() - ROW) / 2.0;
                area = area.vertical_scroll_offset((chosen as f32 * ROW - middle).max(0.0));
            }
        }
        area.show_rows(ui, ROW, self.total, |ui, rows| {
            for number in rows {
                let Some((found, hit)) = self.locate(number) else {
                    continue;
                };
                let chosen = self.chosen == Some(number);
                let page = found.hits.page + 1;
                if row(ui, chosen, page, found.hits.source.text(), hit) {
                    clicked = Some(number);
                }
            }
        });
        clicked
    }
}

/// A button with an arrow up or down, drawn since the font has none.
fn arrow_button(ui: &mut egui::Ui, enabled: bool, down: bool, name: &str) -> egui::Response {
    let button = egui::Button::new("").min_size(vec2(24.0, 24.0));
    let response = ui.add_enabled(enabled, button);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let color = if enabled {
        ui.style().interact(&response).text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let y = if down { 2.5 } else { -2.5 };
    let points = [vec2(-5.0, -y), vec2(0.0, y), vec2(5.0, -y)];
    let points = points.map(|p| response.rect.center() + p).to_vec();
    ui.painter()
        .add(egui::Shape::line(points, egui::Stroke::new(1.5, color)));
    response
}

/// One match in the list: page number and the text around it.
fn row(ui: &mut egui::Ui, chosen: bool, page: usize, text: &str, hit: Hit) -> bool {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (before, found, after) = snippet(text, hit);
    let label = format!("{} {page}: {before}{found}{after}", strings::PAGE);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, chosen, label.clone())
    });
    let visuals = ui.visuals();
    let fill = if chosen {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    let (weak, normal, strong) = (
        visuals.weak_text_color(),
        visuals.text_color(),
        visuals.strong_text_color(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 4.0, fill);

    let inner = rect.shrink2(vec2(8.0, 6.0));
    let number = strings::page_number(page);
    let color = if chosen { strong } else { weak };
    painter.text(
        inner.min,
        egui::Align2::LEFT_TOP,
        number,
        FontId::proportional(11.0),
        color,
    );
    let mut job = LayoutJob::default();
    let font = FontId::proportional(13.0);
    let plain = TextFormat::simple(font.clone(), if chosen { strong } else { normal });
    let marked = TextFormat {
        font_id: FontId::new(13.0, egui::FontFamily::Name(crate::fonts::MEDIUM.into())),
        color: strong,
        underline: egui::Stroke::new(1.5, crate::app::ACCENT),
        ..Default::default()
    };
    job.append(&before, 0.0, plain.clone());
    job.append(&found, 0.0, marked);
    job.append(&after, 0.0, plain);
    job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
    let galley = painter.layout_job(job);
    painter.galley(inner.min + vec2(0.0, 16.0), galley, normal);
    response.clicked()
}

/// A match with the text around it, on one line.
fn snippet(text: &str, hit: Hit) -> (String, String, String) {
    let (start, end) = (hit.start as usize, hit.end as usize);
    let part = |range: Range<usize>| text.get(range).unwrap_or_default();
    let one_line = |s: &str| {
        let mut line = String::new();
        for c in s.chars() {
            let c = if c.is_whitespace() { ' ' } else { c };
            if !(c == ' ' && line.ends_with(' ')) {
                line.push(c);
            }
        }
        line
    };

    let head = part(0..start);
    let from = head
        .char_indices()
        .rev()
        .nth(BEFORE - 1)
        .map_or(0, |(i, _)| i);
    let mut before = one_line(&head[from..]);
    if from > 0 {
        // Not from the middle of a word, if there is a whole one.
        if let Some(space) = before.trim_end().find(' ') {
            before.drain(..=space);
        }
        before.insert(0, '…');
    }
    let tail = part(end..text.len());
    let to = tail
        .char_indices()
        .nth(AFTER)
        .map_or(tail.len(), |(i, _)| i);
    (
        before.trim_start().to_owned(),
        one_line(part(start..end)),
        one_line(&tail[..to]).trim_end().to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use glimt_core::IndexedPage;

    fn of(text: &str, query: &str) -> (String, String, String) {
        let page = IndexedPage::new(text.to_owned());
        let query = Query::new(query, false).unwrap_or_else(|| panic!("query"));
        snippet(text, page.search(&query, 1)[0])
    }

    #[test]
    fn snippets() {
        let s = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        assert_eq!(of("ett två tre\n", "två"), s("ett ", "två", " tre"));
        assert_eq!(of("två", "två"), s("", "två", ""));
        assert_eq!(
            of("en lång\nrad före som kortas av här\nträff\nslut", "träff"),
            s("…kortas av här ", "träff", " slut")
        );
        assert_eq!(of("avlopps-\nvatten", "avloppsvatten").1, "avlopps- vatten");
        let long = of(&format!("{}x{}", "å".repeat(99), "ö".repeat(999)), "x");
        assert_eq!(long.0.chars().count(), BEFORE + 1);
        assert_eq!(long.2.chars().count(), AFTER);
    }

    fn progress(id: u64, pages: &[usize], searched: usize, in_order: usize) -> SearchProgress {
        let query = Query::new("a", false).unwrap_or_else(|| panic!("query"));
        let found = pages.iter().map(|page| {
            let source = Arc::new(IndexedPage::new("a a".into()));
            let hits = source.search(&query, 10);
            PageHits {
                page: *page,
                source,
                hits,
            }
        });
        SearchProgress {
            id,
            found: found.collect(),
            searched,
            in_order,
            finished: searched == 10,
            capped: false,
        }
    }

    #[test]
    fn chooses_the_first_match_from_where_the_reader_was() {
        let mut s = Search {
            from: 5,
            running: true,
            ..Search::default()
        };
        // Page 1 was indexed first, but page 5 and on may still have some.
        s.receive(progress(0, &[1], 3, 0), 10);
        assert_eq!((s.position(), s.reveal), ((0, 2), None));
        s.receive(progress(0, &[7], 6, 3), 10);
        assert_eq!(s.position(), (3, 4));
        assert_eq!(s.reveal.map(|r| r.0), Some(7));
        // More matches before it change its number, not the choice.
        s.receive(progress(0, &[0, 9], 10, 10), 10);
        assert_eq!(s.position(), (5, 8));
        for (forward, number) in [(true, 6), (true, 7), (true, 8), (true, 1), (false, 8)] {
            s.step(forward);
            assert_eq!(s.position().0, number);
        }
        assert!(!s.is_running());
    }

    #[test]
    fn old_reports_are_ignored_and_new_ones_replace() {
        let mut s = Search::default();
        s.receive(progress(0, &[1, 2], 10, 10), 10);
        assert_eq!(s.position(), (1, 4));
        s.id = 1;
        s.receive(progress(0, &[3], 10, 10), 10);
        assert_eq!(s.position(), (1, 4));
        s.receive(progress(1, &[4], 5, 5), 10);
        assert_eq!(s.position(), (1, 2));
    }
}
