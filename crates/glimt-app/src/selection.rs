//! Selecting text with the pointer: what is selected, from where to where.

use glimt_core::PageText;
use std::ops::Range;

/// A place in the text: page, and byte offset in the page's text.
pub type Place = (usize, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Character,
    Word,
    Line,
}

impl Unit {
    /// By number of clicks in a row; after three it starts over.
    pub fn of_clicks(clicks: usize) -> Self {
        match clicks % 3 {
            1 => Self::Character,
            2 => Self::Word,
            _ => Self::Line,
        }
    }
}

/// What a press at `point` covers by itself.
fn covered(unit: Unit, text: &PageText, point: (f32, f32)) -> Option<Range<u32>> {
    match unit {
        Unit::Character => text.caret(point).map(|at| at..at),
        Unit::Word => text.word_at(point),
        Unit::Line => text.line_at(point),
    }
}

/// A press of the button, and the selection that grows from it.
#[derive(Debug, Clone)]
pub struct Drag {
    /// Where it began: a page and a point on it.
    pub from: (usize, (f32, f32)),
    pub unit: Unit,
    /// What was covered there. Not known until the page's text has arrived.
    anchor: Option<(Place, Place)>,
}

impl Drag {
    pub fn new(from: (usize, (f32, f32)), unit: Unit) -> Self {
        let anchor = None;
        Self { from, unit, anchor }
    }

    /// Continues a selection that begins at `place`.
    pub fn extend(place: Place, to: (usize, (f32, f32))) -> Self {
        Self {
            from: to,
            unit: Unit::Character,
            anchor: Some((place, place)),
        }
    }

    /// The selection when the pointer is at `to`. `text` gives the text of a
    /// page if it is known.
    pub fn select<'a>(
        &mut self,
        to: (usize, (f32, f32)),
        text: impl Fn(usize) -> Option<&'a PageText>,
    ) -> Option<Selection> {
        let cover = |(page, point): (usize, (f32, f32))| {
            let range = covered(self.unit, text(page)?, point)?;
            Some(((page, range.start), (page, range.end)))
        };
        if self.anchor.is_none() {
            self.anchor = cover(self.from);
        }
        let anchor = self.anchor?;
        let head = cover(to)?;
        Some(Selection {
            start: anchor.0.min(head.0),
            end: anchor.1.max(head.1),
            anchor: if head.0 < anchor.0 {
                anchor.1
            } else {
                anchor.0
            },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    start: Place,
    end: Place,
    /// The end that stays when the selection is extended.
    pub anchor: Place,
}

impl Selection {
    pub fn all(pages: usize) -> Self {
        Self {
            start: (0, 0),
            end: (pages.saturating_sub(1), u32::MAX),
            anchor: (0, 0),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    pub fn pages(&self) -> std::ops::RangeInclusive<usize> {
        self.start.0..=self.end.0
    }

    /// The selected part of the text on `page`.
    pub fn on_page(&self, page: usize) -> Option<Range<u32>> {
        if !self.pages().contains(&page) {
            return None;
        }
        let start = if page == self.start.0 {
            self.start.1
        } else {
            0
        };
        let end = if page == self.end.0 {
            self.end.1
        } else {
            u32::MAX
        };
        (start < end).then_some(start..end)
    }

    /// The selected part of `text`, which is all the text on `page`.
    pub fn part<'a>(&self, page: usize, text: &'a str) -> &'a str {
        let Some(range) = self.on_page(page) else {
            return "";
        };
        let end = (range.end as usize).min(text.len());
        text.get(range.start as usize..end).unwrap_or("")
    }
}

/// Longer selections are not searched for.
const LONGEST_QUERY: usize = 100;

/// Selected text as something to search for: on one line, and without the
/// hyphens that only divide words between lines.
pub fn as_query(selected: &str) -> Option<String> {
    let mut query = String::new();
    for line in selected.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let divided = query.strip_suffix(['-', '\u{ad}', '\u{2010}']);
        let divided = divided.filter(|q| q.ends_with(char::is_alphabetic));
        match divided.map(str::len) {
            Some(len) if line.starts_with(char::is_lowercase) => query.truncate(len),
            _ if query.is_empty() => {}
            _ => query.push(' '),
        }
        query.push_str(line);
        if query.chars().count() > LONGEST_QUERY {
            return None;
        }
    }
    crate::search::is_query(&query).then_some(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glimt_core::Quad;

    /// One line "ett två" with characters 10 wide.
    fn page() -> PageText {
        let mut page = PageText::default();
        for (i, c) in "ett två".chars().enumerate() {
            let x = i as f32 * 10.0;
            let at = page.text.len() as u32;
            let corners = [(x, 0.0), (x + 10.0, 0.0), (x + 10.0, 12.0), (x, 12.0)];
            page.chars.push((at, Quad(corners)));
            page.text.push(c);
        }
        page.text.push('\n');
        page
    }

    fn drag(unit: Unit, from: (usize, f32), to: (usize, f32)) -> Selection {
        let text = page();
        let at = |(page, x): (usize, f32)| (page, (x, 5.0));
        let mut drag = Drag::new(at(from), unit);
        drag.select(at(to), |_| Some(&text))
            .unwrap_or_else(|| panic!("nothing selected"))
    }

    #[test]
    fn forwards_backwards_and_by_word() {
        let text = page().text;
        let there = drag(Unit::Character, (0, 1.0), (0, 21.0));
        let back = drag(Unit::Character, (0, 21.0), (0, 1.0));
        assert_eq!(there.part(0, &text), "et");
        assert_eq!(back.part(0, &text), "et");
        assert_eq!((there.anchor.1, back.anchor.1), (0, 2));
        assert!(drag(Unit::Character, (0, 1.0), (0, 2.0)).is_empty());

        assert_eq!(drag(Unit::Word, (0, 15.0), (0, 15.0)).part(0, &text), "ett");
        // The word where it began stays selected in both directions.
        for (from, to) in [(15.0, 55.0), (55.0, 15.0)] {
            let words = drag(Unit::Word, (0, from), (0, to));
            assert_eq!(words.part(0, &text), "ett två");
        }
        assert_eq!(Unit::of_clicks(3), Unit::Line);
        assert_eq!(Unit::of_clicks(4), Unit::Character);
    }

    #[test]
    fn over_pages() {
        let text = page().text;
        let s = drag(Unit::Character, (2, 21.0), (0, 39.0));
        assert_eq!(s.pages(), 0..=2);
        assert_eq!(s.part(0, &text), "två\n");
        assert_eq!(s.part(1, &text), "ett två\n");
        assert_eq!(s.part(2, &text), "et");
        assert_eq!(s.part(3, &text), "");
        assert_eq!(Selection::all(3).part(2, &text), "ett två\n");
    }

    #[test]
    fn selected_text_becomes_a_query() {
        let query = |s| as_query(s).unwrap_or_default();
        assert_eq!(query(" pump \n"), "pump");
        assert_eq!(query("två\nrader"), "två rader");
        assert_eq!(query("avlopps-\nvatten"), "avloppsvatten");
        assert_eq!(query("DN-\n200"), "DN- 200");
        assert_eq!(as_query(" \n"), None);
        assert_eq!(as_query(&"ord ".repeat(40)), None);
    }

    #[test]
    fn waits_for_the_text() {
        let text = page();
        let mut drag = Drag::new((0, (1.0, 5.0)), Unit::Character);
        assert_eq!(drag.select((1, (21.0, 5.0)), |_| None), None);
        let late = drag.select((1, (21.0, 5.0)), |_| Some(&text));
        assert_eq!(late.map(|s| s.pages()), Some(0..=1));
    }
}
