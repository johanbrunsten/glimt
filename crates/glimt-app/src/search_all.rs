//! The search of all tabs. Every document searches by itself, as it does
//! alone; this puts the matches together in one list, by document.

use crate::panel::{Shown, HITS};
use crate::search::{self, Counts, Tally, ROW};
use crate::strings;
use crate::tabs::Tabs;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Matches shown of each document, until the reader asks for all.
const FEW: usize = 3;
const LIST: (&str, u64) = (HITS, 1);

#[derive(Default)]
pub struct SearchAll {
    /// The reader's choice. It counts only while there are several tabs.
    pub on: bool,
    pub input: String,
    pub whole_words: bool,
    /// Documents with all their matches in the list.
    expanded: HashSet<u64>,
    /// The first match in the list of the others.
    starts: HashMap<u64, usize>,
}

/// What the reader clicked in the list: a match in a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub tab: usize,
    pub number: usize,
}

/// The rows of one document.
struct Group {
    tab: usize,
    id: u64,
    exact: usize,
    shown: Range<usize>,
    /// A last row that shows all matches (true) or fewer.
    more: Option<bool>,
}

impl Group {
    /// The similar ones have a title above them, if there are exact ones.
    fn titled(&self) -> bool {
        self.exact > 0 && self.shown.end > self.exact
    }

    fn rows(&self) -> usize {
        1 + self.shown.len() + usize::from(self.titled()) + usize::from(self.more.is_some())
    }

    fn row(&self, row: usize) -> Row {
        let Some(mut at) = row.checked_sub(1) else {
            return Row::Document;
        };
        if self.titled() {
            let title = self.exact.saturating_sub(self.shown.start);
            if at == title {
                return Row::Similar;
            }
            at -= usize::from(at > title);
        }
        match self.shown.clone().nth(at) {
            Some(number) => Row::Match(number),
            None => Row::More,
        }
    }

    fn row_of(&self, number: usize) -> usize {
        1 + number.saturating_sub(self.shown.start)
            + usize::from(self.titled() && number >= self.exact)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Row {
    Document,
    Similar,
    Match(usize),
    More,
}

impl SearchAll {
    /// A new query: the list starts over.
    pub fn set(&mut self, input: &str, whole_words: bool) {
        self.input = input.to_owned();
        self.whole_words = whole_words;
        self.expanded.clear();
        self.starts.clear();
    }

    /// The count and the list. Returns the match that was clicked.
    pub fn panel(&mut self, ui: &mut egui::Ui, tabs: &mut Tabs) -> Option<Place> {
        let scroll = tabs.current_mut().is_some_and(|d| d.search.take_scroll());
        let tabs = &*tabs;
        let silent: Vec<&str> = tabs
            .iter()
            .filter(|d| d.search.indexed == Some(0))
            .map(|d| d.name.as_str())
            .collect();
        let status = if silent.len() == tabs.len() {
            strings::NO_TEXT_ANYWHERE.to_string()
        } else if search::is_query(&self.input) {
            tally(tabs).text()
        } else {
            String::new()
        };
        ui.label(egui::RichText::new(status).weak());
        if !silent.is_empty() && silent.len() < tabs.len() {
            // Or a scanned document would seem to have been searched.
            let text = egui::RichText::new(strings::without_text(silent.len()));
            ui.label(text.weak()).on_hover_text(silent.join("\n"));
        }
        ui.add_space(4.0);
        ui.separator();
        if !search::is_query(&self.input) || silent.len() == tabs.len() {
            return None;
        }

        let groups = self.groups(tabs);
        let rows = groups.iter().map(Group::rows).sum();
        let mut area = egui::ScrollArea::vertical()
            .id_salt("all tabs")
            .auto_shrink(false);
        ui.spacing_mut().item_spacing.y = 0.0;
        if scroll {
            let shown = Shown::load(ui.ctx(), LIST).unwrap_or(Shown {
                offset: 0.0,
                height: ui.available_height(),
            });
            let row = chosen_row(&groups, tabs);
            if let Some(offset) = row.and_then(|row| shown.reveal(row, ROW, rows)) {
                area = area.vertical_scroll_offset(offset);
            }
        }
        let mut clicked = None;
        let output = area.show_rows(ui, ROW, rows, |ui, rows| {
            for number in rows {
                let Some((group, row)) = find(&groups, number) else {
                    continue;
                };
                let Some(doc) = tabs.iter().nth(group.tab) else {
                    continue;
                };
                match row {
                    Row::Document => {
                        let count = doc.search.found_in_all();
                        search::heading(ui, &tabs.title(group.tab), &count, number > 0);
                    }
                    Row::Similar => doc.search.similar_heading(ui),
                    Row::Match(number) => {
                        // Every document has a chosen one, but only one is shown.
                        let shown = group.tab == tabs.active();
                        if doc.search.row(ui, number, shown) {
                            let tab = group.tab;
                            clicked = Some(Place { tab, number });
                        }
                    }
                    Row::More => {
                        let all = group.more == Some(true);
                        let text = if all {
                            strings::show_all(doc.search.counts().sum())
                        } else {
                            strings::SHOW_FEWER.to_string()
                        };
                        if search::link(ui, &text) {
                            if all {
                                self.expanded.insert(group.id);
                            } else {
                                self.expanded.remove(&group.id);
                            }
                        }
                    }
                }
            }
        });
        Shown::store(ui.ctx(), LIST, &output);
        clicked
    }

    fn groups(&mut self, tabs: &Tabs) -> Vec<Group> {
        let mut groups = Vec::new();
        for (tab, doc) in tabs.iter().enumerate() {
            let counts = doc.search.counts();
            let all = counts.sum();
            if all == 0 {
                continue;
            }
            let (shown, more) = if all <= FEW + 1 {
                (0..all, None)
            } else if self.expanded.contains(&doc.id) {
                (0..all, Some(false))
            } else {
                let chosen = doc.search.chosen();
                let start = self.starts.entry(doc.id).or_default();
                let shown = few(counts, chosen, *start);
                *start = shown.start;
                (shown, Some(true))
            };
            groups.push(Group {
                tab,
                id: doc.id,
                exact: counts.exact,
                shown,
                more,
            });
        }
        groups
    }
}

/// Which matches to show of a document with many: of one kind, and with the
/// chosen one among them. The list moves no more than it has to.
fn few(counts: Counts, chosen: Option<usize>, start: usize) -> Range<usize> {
    let similar = match chosen {
        Some(chosen) => chosen >= counts.exact,
        None => counts.exact == 0,
    };
    let (from, to) = if similar {
        (counts.exact, counts.sum())
    } else {
        (0, counts.exact)
    };
    let last = to.saturating_sub(FEW).max(from);
    let mut start = start.clamp(from, last);
    if let Some(chosen) = chosen {
        start = start.min(chosen).max((chosen + 1).saturating_sub(FEW));
    }
    start..(start + FEW).min(to)
}

fn find(groups: &[Group], mut row: usize) -> Option<(&Group, Row)> {
    for group in groups {
        if row < group.rows() {
            return Some((group, group.row(row)));
        }
        row -= group.rows();
    }
    None
}

fn chosen_row(groups: &[Group], tabs: &Tabs) -> Option<usize> {
    let chosen = tabs.current()?.search.chosen()?;
    let at = groups.iter().position(|g| g.tab == tabs.active())?;
    let group = &groups[at];
    let before: usize = groups[..at].iter().map(Group::rows).sum();
    group
        .shown
        .contains(&chosen)
        .then(|| before + group.row_of(chosen))
}

/// The whole search on one line. The exact matches of all documents are
/// numbered first, and then the similar ones, as in one document.
fn tally(tabs: &Tabs) -> Tally {
    let mut sum = Tally::default();
    for doc in tabs.iter() {
        let one = doc.search.tally(doc.page_count());
        sum.counts.exact += one.counts.exact;
        sum.counts.similar += one.counts.similar;
        sum.capped |= one.capped;
        sum.similar_capped |= one.similar_capped;
        sum.running |= one.running;
        sum.searched += one.searched;
        sum.pages += one.pages;
    }
    let chosen = tabs.current().and_then(|d| d.search.chosen());
    sum.chosen = chosen.map(|n| overall(&counts(tabs), tabs.active(), n));
    sum
}

pub fn counts(tabs: &Tabs) -> Vec<Counts> {
    tabs.iter().map(|d| d.search.counts()).collect()
}

/// The number among all matches of match `number` in `tab`.
fn overall(counts: &[Counts], tab: usize, number: usize) -> usize {
    let exact = counts[tab].exact;
    if number < exact {
        let before: usize = counts[..tab].iter().map(|c| c.exact).sum();
        before + number
    } else {
        let all: usize = counts.iter().map(|c| c.exact).sum();
        let before: usize = counts[..tab].iter().map(|c| c.similar).sum();
        all + before + number - exact
    }
}

/// The reverse of [`overall`].
fn place(counts: &[Counts], mut number: usize) -> Option<Place> {
    for (tab, c) in counts.iter().enumerate() {
        if number < c.exact {
            return Some(Place { tab, number });
        }
        number -= c.exact;
    }
    for (tab, c) in counts.iter().enumerate() {
        if number < c.similar {
            let number = c.exact + number;
            return Some(Place { tab, number });
        }
        number -= c.similar;
    }
    None
}

/// The next or previous match in any tab: all exact ones come before the
/// similar. With none chosen, the first from the shown tab on.
pub fn step(
    counts: &[Counts],
    active: usize,
    chosen: Option<usize>,
    forward: bool,
) -> Option<Place> {
    let all: usize = counts.iter().map(Counts::sum).sum();
    if all == 0 {
        return None;
    }
    let next = match chosen {
        Some(number) => {
            let step = if forward { 1 } else { all - 1 };
            overall(counts, active, number) + step
        }
        None => {
            let exact: usize = counts.iter().map(|c| c.exact).sum();
            let before = |of: fn(&Counts) -> usize| counts[..active].iter().map(of).sum::<usize>();
            let first = match before(|c| c.exact) {
                _ if exact == 0 => before(|c| c.similar),
                n if n < exact => n,
                _ => 0,
            };
            first + if forward { 0 } else { all - 1 }
        }
    };
    place(counts, next % all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(of: &[(usize, usize)]) -> Vec<Counts> {
        let one = |&(exact, similar): &(usize, usize)| Counts { exact, similar };
        of.iter().map(one).collect()
    }

    #[test]
    fn steps_through_the_exact_ones_of_all_tabs_first() {
        let counts = counts(&[(2, 1), (0, 0), (1, 2)]);
        let order = [(0, 0), (0, 1), (2, 0), (0, 2), (2, 1), (2, 2)];
        for (i, &(tab, number)) in order.iter().enumerate() {
            assert_eq!(overall(&counts, tab, number), i);
            let there = |(tab, number)| Some(Place { tab, number });
            let next = order[(i + 1) % order.len()];
            assert_eq!(step(&counts, tab, Some(number), true), there(next));
            let (tab, number) = next;
            assert_eq!(step(&counts, tab, Some(number), false), there(order[i]));
        }
    }

    #[test]
    fn the_first_step_starts_from_the_shown_tab() {
        let first = |of: &[(usize, usize)], active| {
            step(&counts(of), active, None, true).map(|p| (p.tab, p.number))
        };
        assert_eq!(first(&[(2, 0), (0, 3), (1, 0)], 1), Some((2, 0)));
        assert_eq!(first(&[(2, 0), (0, 3)], 1), Some((0, 0)));
        assert_eq!(first(&[(0, 2), (0, 3)], 1), Some((1, 0)));
        assert_eq!(first(&[(0, 2), (0, 0)], 1), Some((0, 0)));
        assert_eq!(first(&[(0, 0), (0, 0)], 1), None);
    }

    #[test]
    fn a_few_of_many_with_the_chosen_one_among_them() {
        let many = Counts {
            exact: 20,
            similar: 9,
        };
        assert_eq!(few(many, None, 0), 0..3);
        assert_eq!(few(many, Some(2), 0), 0..3);
        assert_eq!(few(many, Some(3), 0), 1..4);
        assert_eq!(few(many, Some(19), 1), 17..20);
        assert_eq!(few(many, Some(20), 17), 20..23);
        assert_eq!(few(many, Some(28), 20), 26..29);
        assert_eq!(few(many, Some(0), 26), 0..3);
        let similar = Counts {
            exact: 0,
            similar: 9,
        };
        assert_eq!(few(similar, None, 0), 0..3);
        let one = Counts {
            exact: 1,
            similar: 9,
        };
        assert_eq!(few(one, None, 0), 0..1);
    }

    #[test]
    fn rows_of_a_document() {
        let group = |exact, shown, more| Group {
            tab: 0,
            id: 1,
            exact,
            shown,
            more,
        };
        let rows = |g: &Group| (0..g.rows()).map(|r| g.row(r)).collect::<Vec<_>>();
        use Row::{Document, Match, More, Similar};
        let both = group(1, 0..3, None);
        assert_eq!(
            rows(&both),
            [Document, Match(0), Similar, Match(1), Match(2)]
        );
        // Guesses never look exact, also when only they are shown.
        let part = group(1, 2..4, Some(true));
        assert_eq!(rows(&part), [Document, Similar, Match(2), Match(3), More]);
        for g in [&both, &part] {
            for n in g.shown.clone() {
                assert_eq!(g.row(g.row_of(n)), Match(n));
            }
        }
        // Here the heading says it.
        assert_eq!(rows(&group(0, 0..1, None)), [Document, Match(0)]);
    }
}
