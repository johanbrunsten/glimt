//! The search of one document: the query, the matches so far, the chosen
//! one, and the panel that shows them.

use crate::icons::{self, Icon};
use crate::panel::{Shown, HITS};
use crate::strings;
use crate::texts::Texts;
use eframe::egui::{
    self, text::LayoutJob, vec2, Align, Color32, FontId, Key, Layout, Modifiers, RichText, Sense,
    TextFormat,
};
use glimt_core::worker::MAX_SIMILAR;
use glimt_core::{DocumentWorker, Hit, PageHits, Quad, Query, SearchProgress};
use std::ops::Range;

pub const ROW: f32 = 46.0;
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
    /// Search all tabs, or only this document.
    Everywhere(bool),
}

/// Which match is chosen by itself.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    #[default]
    First,
    /// Other tabs may have exact ones if this has none.
    FirstExact,
    /// Another tab is shown, and the place in this one is to stay.
    None,
}

/// The choice between one document and all tabs, if there is one.
#[derive(Debug, Clone, Copy)]
pub struct Scope {
    pub all: bool,
    /// Whether there are matches in any tab.
    pub any: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub exact: usize,
    pub similar: usize,
}

impl Counts {
    pub fn sum(&self) -> usize {
        self.exact + self.similar
    }
}

/// How far a search has come.
#[derive(Default)]
pub struct Tally {
    pub counts: Counts,
    pub capped: bool,
    pub similar_capped: bool,
    pub running: bool,
    pub searched: usize,
    pub pages: usize,
    pub chosen: Option<usize>,
}

impl Tally {
    /// One line: the count, or that there is none.
    pub fn text(&self) -> String {
        let Counts { exact, similar } = self.counts;
        let chosen_similar = self.chosen.and_then(|n| n.checked_sub(exact));
        let mut status = match (exact, self.running) {
            (0, true) => String::new(),
            (0, false) if similar == 0 => return strings::NO_HITS.into(),
            (0, false) => strings::NO_EXACT.into(),
            (total, _) => {
                let chosen = self.chosen.filter(|n| *n < total);
                strings::hits(chosen.map(|n| n + 1), total, self.capped)
            }
        };
        // On one line also while searching: the similar ones can wait.
        let room = !self.running || exact == 0 || chosen_similar.is_some();
        if similar > 0 && room {
            if !status.is_empty() {
                status.push_str(" · ");
            }
            let chosen = chosen_similar.map(|n| n + 1);
            status.push_str(&strings::similar(chosen, similar, self.similar_capped));
        }
        if self.running {
            if !status.is_empty() {
                status.push_str(" · ");
            }
            status.push_str(&strings::searching(self.searched, self.pages));
        }
        status
    }
}

/// Whether there is anything to search for in `input`.
pub fn is_query(input: &str) -> bool {
    Query::new(input, false).is_some()
}

struct Found {
    hits: PageHits,
    /// Number of matches on earlier pages.
    first: usize,
    /// The same for those that are not exact.
    first_similar: usize,
}

/// How a match is marked on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Chosen,
    Exact,
    Similar,
}

#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub input: String,
    pub whole_words: bool,
    /// Move the keyboard to the field and select its text.
    pub focus: bool,
    /// For the next search that is started.
    pub pick: Pick,
    /// The search last sent to the worker.
    id: u64,
    /// The search that the matches below are from.
    shown: Option<u64>,
    running: bool,
    /// Sorted by page.
    found: Vec<Found>,
    /// Exact matches. They are numbered first, from 0, and then the similar.
    total: usize,
    similar: usize,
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
        self.similar = 0;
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
            self.found
                .extend(progress.found.into_iter().map(|hits| Found {
                    hits,
                    first: 0,
                    first_similar: 0,
                }));
            self.found.sort_by_key(|f| f.hits.page);
            (self.total, self.similar) = (0, 0);
            for found in &mut self.found {
                (found.first, found.first_similar) = (self.total, self.similar);
                self.total += found.hits.hits.len();
                self.similar += found.hits.similar.len();
            }
        }
        match chosen {
            // Matches on earlier pages change its number.
            Some((page, hit)) => {
                self.chosen = self.on_page(page).and_then(|f| {
                    let exact = f.hits.hits.iter().position(|h| *h == hit);
                    let similar = || f.hits.similar.iter().position(|s| s.span == hit);
                    exact
                        .map(|i| f.first + i)
                        .or_else(|| Some(self.total + f.first_similar + similar()?))
                });
            }
            None => self.choose_first(progress.in_order, pages),
        }
    }

    /// Chooses the first match from where the reader was, once it is
    /// certain that there is none before it. One that is only similar has to
    /// wait until there is no exact one anywhere.
    fn choose_first(&mut self, in_order: usize, pages: usize) {
        let distance = |f: &Found| (f.hits.page + pages - self.from) % pages.max(1);
        if self.pick == Pick::None {
            return;
        }
        let exact = self.found.iter().filter(|f| !f.hits.hits.is_empty());
        if let Some(found) = exact.min_by_key(|f| distance(f)) {
            if distance(found) < in_order || !self.running {
                self.choose(found.first);
            }
        } else if !self.running && self.pick == Pick::First {
            if let Some(found) = self.found.iter().min_by_key(|f| distance(f)) {
                self.choose(found.first_similar);
            }
        }
    }

    /// Chooses a match that was clicked. The list stays where it is.
    pub fn choose_clicked(&mut self, number: usize) {
        self.choose(number);
        self.scroll_list = false;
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
        let all = self.count();
        let Some(chosen) = self.chosen.filter(|_| all > 0) else {
            // Not chosen by itself while all tabs were searched.
            if !self.running {
                self.choose(0);
            }
            return;
        };
        let step = if forward { 1 } else { all - 1 };
        self.choose((chosen + step) % all);
    }

    /// All matches, of both kinds.
    fn count(&self) -> usize {
        self.total + self.similar
    }

    /// Whether the search found something on `page`.
    pub fn has_hits(&self, page: usize) -> bool {
        self.on_page(page).is_some()
    }

    fn on_page(&self, page: usize) -> Option<&Found> {
        let i = self
            .found
            .binary_search_by_key(&page, |f| f.hits.page)
            .ok()?;
        self.found.get(i)
    }

    /// Where a match is, and the words to mark in it.
    fn locate(&self, number: usize) -> Option<(&Found, Hit, &[Hit])> {
        // Pages without any have the same number as the next page.
        if let Some(number) = number.checked_sub(self.total) {
            let i = self.found.partition_point(|f| f.first_similar <= number);
            let found = self.found.get(i.checked_sub(1)?)?;
            let similar = found.hits.similar.get(number - found.first_similar)?;
            return Some((found, similar.span, &similar.words));
        }
        let i = self.found.partition_point(|f| f.first <= number);
        let found = self.found.get(i.checked_sub(1)?)?;
        let hit = found.hits.hits.get(number - found.first)?;
        Some((found, *hit, std::slice::from_ref(hit)))
    }

    fn hit(&self, number: usize) -> Option<(usize, Hit)> {
        self.locate(number).map(|(f, hit, _)| (f.hits.page, hit))
    }

    #[cfg(test)]
    pub fn similar(&self) -> usize {
        self.similar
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

    /// Where the match to reveal is, once known. Empty if it has no place.
    pub fn take_reveal(&mut self, texts: &Texts) -> Option<(usize, Vec<Quad>)> {
        let (page, hit) = self.reveal?;
        let quads = texts.get(page)?.quads(hit.range());
        self.reveal = None;
        Some((page, quads))
    }

    /// The areas to mark on `page`.
    pub fn marks(&self, page: usize, texts: &Texts) -> Vec<(Quad, Mark)> {
        let (Some(found), Some(text)) = (self.on_page(page), texts.get(page)) else {
            return Vec::new();
        };
        let mark = |number: usize, other: Mark| {
            if self.chosen == Some(number) {
                Mark::Chosen
            } else {
                other
            }
        };
        let hits = found.hits.hits.iter().enumerate();
        let exact = hits.map(|(i, hit)| (*hit, mark(found.first + i, Mark::Exact)));
        let similar = found.hits.similar.iter().enumerate();
        let similar = similar.flat_map(|(i, s)| {
            let mark = mark(self.total + found.first_similar + i, Mark::Similar);
            s.words.iter().map(move |word| (*word, mark))
        });
        exact
            .chain(similar)
            .flat_map(|(hit, mark)| text.quads(hit.range()).into_iter().map(move |q| (q, mark)))
            .collect()
    }

    pub fn counts(&self) -> Counts {
        Counts {
            exact: self.total,
            similar: self.similar,
        }
    }

    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// Whether the list is to scroll to the chosen match.
    pub fn take_scroll(&mut self) -> bool {
        std::mem::take(&mut self.scroll_list)
    }

    pub fn tally(&self, pages: usize) -> Tally {
        Tally {
            counts: self.counts(),
            capped: self.capped,
            similar_capped: self.similar >= MAX_SIMILAR,
            running: self.running,
            searched: self.searched,
            pages,
            chosen: self.chosen,
        }
    }

    /// What was found, for the list of all tabs.
    pub fn found_in_all(&self) -> String {
        Tally {
            running: false,
            chosen: None,
            ..self.tally(0)
        }
        .text()
    }

    /// Shows the field and the choices. Returns what the reader did.
    pub fn head(&mut self, ui: &mut egui::Ui, scope: Option<Scope>) -> Option<Action> {
        let mut action = None;
        let all = scope.is_some_and(|s| s.all);
        if let Some(a) = self.field(ui, all) {
            action = Some(a);
        }
        if scope.is_some() {
            ui.add_space(8.0);
            let names = [strings::SCOPE_ONE, strings::SCOPE_ALL];
            let chosen = ui.push_id("scope", |ui| {
                crate::panel::segments(ui, &names, usize::from(all))
            });
            if let Some(n) = chosen.inner.filter(|n| *n != usize::from(all)) {
                action = Some(Action::Everywhere(n == 1));
            }
        } else {
            ui.add_space(4.0);
        }
        let row = vec2(ui.available_width(), icons::BUTTON);
        let layout = Layout::left_to_right(Align::Center);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            let whole = ui.scope(|ui| {
                crate::theme::outline_choices(ui);
                ui.checkbox(&mut self.whole_words, strings::WHOLE_WORDS)
                    .on_hover_text(strings::WHOLE_WORDS_HINT)
            });
            if whole.inner.changed() {
                action = Some(Action::Changed);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let any = scope.map_or(self.count() > 0, |s| s.any);
                for (icon, hint, shortcut, a) in [
                    (Icon::Down, strings::NEXT_HIT, "Enter", Action::Next),
                    (
                        Icon::Up,
                        strings::PREVIOUS_HIT,
                        &strings::SHIFT_ENTER,
                        Action::Previous,
                    ),
                ] {
                    let button = icons::button(ui, icon, &hint, false, any)
                        .on_hover_text(strings::with_shortcut(&hint, shortcut));
                    if button.clicked() {
                        action = Some(a);
                    }
                }
            });
        });
        ui.add_space(4.0);
        action
    }

    /// Shows the count and the list of this document's matches.
    pub fn rest(&mut self, ui: &mut egui::Ui, pages: usize) -> Option<Action> {
        ui.label(RichText::new(self.status(pages)).weak());
        ui.add_space(4.0);
        ui.separator();
        self.list(ui).map(Action::Choose)
    }

    fn field(&mut self, ui: &mut egui::Ui, all: bool) -> Option<Action> {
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
                .hint_text(if all {
                    strings::SEARCH_HINT_ALL
                } else {
                    strings::SEARCH_HINT
                })
                .margin(egui::Margin {
                    left: 32,
                    right: 8,
                    top: 8,
                    bottom: 8,
                })
                .desired_width(f32::INFINITY),
        );
        let visuals = ui.visuals();
        let center = field.rect.left_center() + vec2(17.0, 0.0);
        Icon::Search.paint(ui.painter(), center, 15.0, visuals.weak_text_color());
        if !field.has_focus() {
            let line = visuals.widgets.noninteractive.bg_stroke;
            ui.painter()
                .rect_stroke(field.rect, 7.0, line, egui::StrokeKind::Inside);
        }
        if std::mem::take(&mut self.focus) {
            field.request_focus();
            select_all(ui.ctx(), id, &self.input);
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
        if !is_query(&self.input) {
            return String::new();
        }
        self.tally(pages).text()
    }

    fn list(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let mut clicked = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        // The similar ones have a title of their own above them.
        let rows = self.count() + usize::from(self.similar > 0);
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if std::mem::take(&mut self.scroll_list) {
            let shown = Shown::load(ui.ctx(), (HITS, 0)).unwrap_or(Shown {
                offset: 0.0,
                height: ui.available_height(),
            });
            let row = self.chosen.map(|n| n + usize::from(n >= self.total));
            let offset = row.and_then(|row| shown.reveal(row, ROW, rows));
            if let Some(offset) = offset {
                area = area.vertical_scroll_offset(offset);
            }
        }
        let output = area.show_rows(ui, ROW, rows, |ui, rows| {
            for row_number in rows {
                if row_number == self.total && self.similar > 0 {
                    self.similar_heading(ui);
                    continue;
                }
                let number = row_number - usize::from(row_number > self.total);
                if self.row(ui, number, true) {
                    clicked = Some(number);
                }
            }
        });
        Shown::store(ui.ctx(), (HITS, 0), &output);
        clicked
    }

    /// The title above the matches that are not exact.
    pub fn similar_heading(&self, ui: &mut egui::Ui) {
        let text = strings::similar_title(self.similar, self.similar >= MAX_SIMILAR);
        title(ui, &text, self.total > 0);
    }

    /// Match `number` in the list. Returns whether it was clicked.
    pub fn row(&self, ui: &mut egui::Ui, number: usize, show_chosen: bool) -> bool {
        let Some((found, _, words)) = self.locate(number) else {
            return false;
        };
        let chosen = show_chosen && self.chosen == Some(number);
        let page = found.hits.page + 1;
        row(ui, chosen, page, found.hits.source.text(), words)
    }
}

/// The name of a document and what was found in it, as high as a row.
pub fn heading(ui: &mut egui::Ui, name: &str, count: &str, line_above: bool) {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let label = format!("{name}: {count}");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    let visuals = ui.visuals();
    let painter = ui.painter();
    if line_above {
        let line = visuals.widgets.noninteractive.bg_stroke;
        painter.hline(rect.x_range(), rect.top() + 2.0, line);
    }
    let medium = FontId::new(13.0, egui::FontFamily::Name(crate::fonts::MEDIUM.into()));
    let format = TextFormat::simple(medium, visuals.strong_text_color());
    let mut job = LayoutJob::single_section(name.to_owned(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 16.0);
    let galley = painter.layout_job(job);
    let cut = galley.elided;
    let at = rect.min + vec2(8.0, 9.0);
    painter.galley(at, galley, visuals.text_color());
    painter.text(
        at + vec2(0.0, 17.0),
        egui::Align2::LEFT_TOP,
        count,
        FontId::proportional(12.0),
        visuals.weak_text_color(),
    );
    if cut {
        response.on_hover_text(name);
    }
}

/// A row that changes the list. Returns whether it was clicked.
pub fn link(ui: &mut egui::Ui, text: &str) -> bool {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let visuals = ui.visuals();
    let inner = rect.shrink2(vec2(0.0, 7.0));
    if response.hovered() {
        let fill = visuals.widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(inner, 8.0, fill);
    }
    if response.has_focus() {
        icons::focus_ring(ui.painter(), inner, visuals);
    }
    ui.painter().text(
        rect.left_center() + vec2(8.0, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        FontId::new(13.0, egui::FontFamily::Name(crate::fonts::MEDIUM.into())),
        crate::theme::accent(visuals),
    );
    response.clicked()
}

/// Selects all of `text` in the field with this id.
pub fn select_all(ctx: &egui::Context, id: egui::Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
    state.cursor.set_char_range(Some(all));
    state.store(ctx, id);
}

/// A heading in the list, as high as a row.
fn title(ui: &mut egui::Ui, text: &str, line_above: bool) {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    let visuals = ui.visuals();
    if line_above {
        let line = visuals.widgets.noninteractive.bg_stroke;
        ui.painter().hline(rect.x_range(), rect.top() + 10.0, line);
    }
    ui.painter().text(
        rect.left_bottom() + vec2(8.0, -6.0),
        egui::Align2::LEFT_BOTTOM,
        text,
        FontId::new(13.0, egui::FontFamily::Name(crate::fonts::MEDIUM.into())),
        visuals.text_color(),
    );
}

/// One match in the list: page number and the text around it, with `words`
/// marked.
fn row(ui: &mut egui::Ui, chosen: bool, page: usize, text: &str, words: &[Hit]) -> bool {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let parts = snippet(text, words);
    let line: String = parts.iter().map(|(part, _)| part.as_str()).collect();
    let label = format!("{} {page}: {line}", strings::PAGE);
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
    painter.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 8.0, fill);

    let inner = rect.shrink2(vec2(8.0, 6.0));
    let number = strings::page_number(page);
    let color = if chosen { strong } else { weak };
    painter.text(
        inner.min,
        egui::Align2::LEFT_TOP,
        number,
        FontId::proportional(12.0),
        color,
    );
    let mut job = LayoutJob::default();
    let font = FontId::proportional(13.0);
    let plain = TextFormat::simple(font.clone(), if chosen { strong } else { normal });
    let marked = TextFormat {
        font_id: FontId::new(13.0, egui::FontFamily::Name(crate::fonts::MEDIUM.into())),
        color: strong,
        underline: egui::Stroke::new(1.5, crate::theme::accent(visuals)),
        ..Default::default()
    };
    for (part, is_word) in &parts {
        let format = if *is_word { &marked } else { &plain };
        job.append(part, 0.0, format.clone());
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
    let galley = painter.layout_job(job);
    painter.galley(inner.min + vec2(0.0, 16.0), galley, normal);
    response.clicked()
}

/// A match with the text around it, on one line: the parts, and whether each
/// is one of `words`.
fn snippet(text: &str, words: &[Hit]) -> Vec<(String, bool)> {
    let (Some(first), Some(last)) = (words.first(), words.last()) else {
        return Vec::new();
    };
    let (start, end) = (first.start as usize, last.end as usize);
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
        .nth(if words.len() > 1 { 0 } else { BEFORE - 1 })
        .map_or(0, |(i, _)| i);
    let mut before = one_line(&head[from..]);
    if from > 0 {
        // Not from the middle of a word, if there is a whole one.
        if let Some(space) = before.trim_end().find(' ') {
            before.drain(..=space);
        }
        if before.trim().is_empty() {
            before.clear();
        }
        before.insert(0, '…');
    }
    let tail = part(end..text.len());
    let to = tail
        .char_indices()
        .nth(AFTER)
        .map_or(tail.len(), |(i, _)| i);
    let mut out = vec![(before.trim_start().to_owned(), false)];
    let mut at = start;
    for word in words {
        let (from, to) = (word.start as usize, word.end as usize);
        if at < from {
            out.push((between(&one_line(part(at..from))), false));
        }
        out.push((one_line(part(from..to)), true));
        at = to;
    }
    out.push((one_line(&tail[..to]).trim_end().to_owned(), false));
    out
}

/// Shortens what is between two words, so that both can be seen.
fn between(text: &str) -> String {
    const MOST: usize = 14;
    if text.chars().count() <= MOST {
        return text.to_owned();
    }
    let head = text.char_indices().nth(MOST / 2).map_or(0, |(i, _)| i);
    let tail = text.char_indices().nth_back(MOST / 2).map_or(0, |(i, _)| i);
    // At whole words, if there are any.
    let head = text[..head].rfind(' ').map_or(head, |i| i + 1);
    let tail = text[tail..].find(' ').map_or(tail, |i| tail + i);
    format!("{}…{}", &text[..head], &text[tail..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use glimt_core::IndexedPage;
    use std::sync::Arc;

    fn of(text: &str, query: &str) -> (String, String, String) {
        let page = IndexedPage::new(text.to_owned());
        let query = Query::new(query, false).unwrap_or_else(|| panic!("query"));
        let mut parts = snippet(text, &page.search(&query, 1)).into_iter();
        let mut next = || parts.next().unwrap_or_default().0;
        (next(), next(), next())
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

    #[test]
    fn the_count_is_short_while_searching() {
        let mut tally = Tally {
            counts: Counts {
                exact: 7026,
                similar: 4,
            },
            searched: 58,
            pages: 100,
            running: true,
            ..Default::default()
        };
        assert_eq!(tally.text(), "7\u{a0}026 träffar · söker, 58 %");
        tally.running = false;
        assert_eq!(tally.text(), "7\u{a0}026 träffar · 4 liknande");
        tally.counts.exact = 0;
        tally.running = true;
        assert_eq!(tally.text(), "4 liknande · söker, 58 %");
    }

    #[test]
    fn snippets_of_several_words() {
        let text = "En mätning som gjordes under hela den långa sommaren av allt flöde i ån";
        let page = IndexedPage::new(text.to_owned());
        let query = Query::new("flöde mätning", false).unwrap_or_else(|| panic!("query"));
        let parts = snippet(text, &page.similar(&query, &[], 1)[0].words);
        let line: String = parts.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(line, "…mätning som … allt flöde i ån");
        let marked = parts.iter().filter(|(_, m)| *m).map(|(p, _)| p.as_str());
        assert_eq!(marked.collect::<Vec<_>>(), ["mätning", "flöde"]);
    }

    /// Exact matches come first, whatever page they are on.
    #[test]
    fn similar_ones_come_after_the_exact() {
        let query = Query::new("avlopp", false).unwrap_or_else(|| panic!("query"));
        let found = |page: usize, text: &str| {
            let source = Arc::new(IndexedPage::new(text.into()));
            let hits = source.search(&query, 10);
            let similar = source.similar(&query, &hits, 10);
            PageHits {
                page,
                source,
                hits,
                similar,
            }
        };
        let report = |found, searched| SearchProgress {
            id: 0,
            found,
            searched,
            in_order: searched,
            finished: searched == 10,
            capped: false,
        };
        let mut s = Search {
            input: "avlopp".into(),
            running: true,
            ..Search::default()
        };
        // Only a similar one so far: there may be an exact one later.
        s.receive(report(vec![found(0, "avlop")], 1), 10);
        assert_eq!((s.position(), s.similar(), s.reveal), ((0, 0), 1, None));
        let more = vec![found(3, "avlopp"), found(4, "avlop avlopp avlepp")];
        s.receive(report(more, 10), 10);
        assert_eq!((s.position(), s.similar()), ((1, 2), 3));
        assert_eq!(s.status(10), "1 av 2 · 3 liknande");
        let mut pages = Vec::new();
        for _ in 0..5 {
            pages.push(s.reveal.map(|r| r.0));
            s.step(true);
        }
        assert_eq!(pages, [Some(3), Some(4), Some(0), Some(4), Some(4)]);
        assert_eq!(s.position().0, 1, "round to the first");
        s.step(false);
        assert_eq!(s.status(10), "2 träffar · liknande 3 av 3");
        // A chosen similar one stays chosen when there are more exact ones.
        s.receive(report(vec![found(1, "avlopp")], 10), 10);
        assert_eq!(s.status(10), "3 träffar · liknande 3 av 3");
        // Without any exact one, the nearest similar is chosen.
        let mut s = Search {
            input: "avlopp".into(),
            from: 5,
            ..Search::default()
        };
        s.receive(report(vec![found(2, "avlop"), found(7, "avlepp")], 10), 10);
        assert_eq!(s.reveal.map(|r| r.0), Some(7));
        assert_eq!(s.status(10), "Inga exakta · liknande 2 av 2");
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
                similar: Vec::new(),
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
