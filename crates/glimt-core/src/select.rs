//! From a point on a page to its text: what the pointer selects.
//!
//! Positions are byte offsets in [`PageText::text`], always between two
//! characters.

use crate::engine::{PageText, Quad};
use std::ops::Range;

/// A line of text as a box along its own reading direction.
struct Baseline {
    origin: (f32, f32),
    /// Unit vectors along and across the line.
    along: (f32, f32),
    across: (f32, f32),
    length: f32,
    height: f32,
}

fn direction(from: (f32, f32), to: (f32, f32), fallback: (f32, f32)) -> ((f32, f32), f32) {
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    let length = x.hypot(y);
    if length > 1e-6 {
        ((x / length, y / length), length)
    } else {
        (fallback, 0.0)
    }
}

impl Baseline {
    fn new(first: &Quad, last: &Quad) -> Self {
        let origin = first.0[0];
        let (along, length) = direction(origin, last.0[1], (1.0, 0.0));
        let (across, height) = direction(origin, first.0[3], (-along.1, along.0));
        Self {
            origin,
            along,
            across,
            length,
            height,
        }
    }

    /// Distance from the start of the line, measured along it.
    fn along(&self, (x, y): (f32, f32)) -> f32 {
        (x - self.origin.0) * self.along.0 + (y - self.origin.1) * self.along.1
    }

    /// How far outside the line's box the point is.
    fn distance(&self, point: (f32, f32)) -> f32 {
        let (x, y) = (point.0 - self.origin.0, point.1 - self.origin.1);
        let across = x * self.across.0 + y * self.across.1;
        let outside = |v: f32, size: f32| (-v).max(v - size).max(0.0);
        outside(self.along(point), self.length).hypot(outside(across, self.height))
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Class {
    Word,
    Space,
    Other,
}

fn class(c: char) -> Class {
    let combining = ('\u{300}'..='\u{36f}').contains(&c);
    if c.is_alphanumeric() || c == '_' || combining {
        Class::Word
    } else if c.is_whitespace() {
        Class::Space
    } else {
        Class::Other
    }
}

impl PageText {
    /// The offset after the character that starts at `at`.
    fn after(&self, at: u32) -> u32 {
        let next = self.text.get(at as usize..).and_then(|t| t.chars().next());
        at + next.map_or(0, |c| c.len_utf8() as u32)
    }

    /// The line nearest to `point` as a range in `chars`, its geometry, and
    /// how far away it is.
    fn nearest_line(&self, point: (f32, f32)) -> Option<(Range<usize>, Baseline, f32)> {
        let mut best: Option<(Range<usize>, Baseline, f32)> = None;
        let mut start = 0;
        for i in 1..=self.chars.len() {
            let same_line = self.chars.get(i).is_some_and(|(at, _)| {
                let between = self.chars[i - 1].0 as usize..*at as usize;
                self.text.get(between).is_some_and(|t| !t.contains('\n'))
            });
            if same_line {
                continue;
            }
            let line = Baseline::new(&self.chars[start].1, &self.chars[i - 1].1);
            let distance = line.distance(point);
            if best.as_ref().is_none_or(|(_, _, d)| distance < *d) {
                best = Some((start..i, line, distance));
            }
            start = i;
        }
        best
    }

    /// The position between two characters nearest to `point`. `None` if
    /// the page has no text.
    pub fn caret(&self, point: (f32, f32)) -> Option<u32> {
        let (range, line, _) = self.nearest_line(point)?;
        let x = line.along(point);
        let chars = self.chars.get(range)?;
        let middle = |q: &Quad| (line.along(q.0[0]) + line.along(q.0[1])) / 2.0;
        match chars.iter().rev().find(|(_, quad)| middle(quad) <= x) {
            Some((at, _)) => Some(self.after(*at)),
            None => chars.first().map(|(at, _)| *at),
        }
    }

    /// The start of the character at or nearest to `point`.
    fn char_near(&self, point: (f32, f32)) -> Option<u32> {
        let (range, line, _) = self.nearest_line(point)?;
        let x = line.along(point);
        let chars = self.chars.get(range)?;
        let found = chars.iter().rev().find(|(_, q)| line.along(q.0[0]) <= x);
        found.or(chars.first()).map(|(at, _)| *at)
    }

    /// Whether there is text at `point`.
    pub fn is_text(&self, point: (f32, f32)) -> bool {
        self.nearest_line(point).is_some_and(|(_, _, d)| d <= 0.0)
    }

    /// The word at `point`, or the run of spaces or signs there.
    pub fn word_at(&self, point: (f32, f32)) -> Option<Range<u32>> {
        let at = self.char_near(point)? as usize;
        let kind = class(self.text.get(at..)?.chars().next()?);
        let part = |c: &char| *c != '\n' && class(*c) == kind;
        let before: usize = (self.text.get(..at)?.chars().rev())
            .take_while(part)
            .map(char::len_utf8)
            .sum();
        let after: usize = (self.text.get(at..)?.chars())
            .take_while(part)
            .map(char::len_utf8)
            .sum();
        Some((at - before) as u32..(at + after) as u32)
    }

    /// The line at `point`, without its end.
    pub fn line_at(&self, point: (f32, f32)) -> Option<Range<u32>> {
        let (range, ..) = self.nearest_line(point)?;
        let chars = self.chars.get(range)?;
        Some(chars.first()?.0..self.after(chars.last()?.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of characters 10 wide and 12 high, 20 apart, with corners
    /// moved by `turn`.
    fn page(lines: &[&str], turn: impl Fn((f32, f32)) -> (f32, f32)) -> PageText {
        let mut page = PageText::default();
        for (row, line) in lines.iter().enumerate() {
            for (column, c) in line.chars().enumerate() {
                let (x, y) = (column as f32 * 10.0, row as f32 * 20.0);
                let corners = [(x, y), (x + 10.0, y), (x + 10.0, y + 12.0), (x, y + 12.0)];
                let at = page.text.len() as u32;
                page.chars.push((at, Quad(corners.map(&turn))));
                page.text.push(c);
            }
            page.text.push('\n');
        }
        page
    }

    fn slice(page: &PageText, range: Option<Range<u32>>) -> &str {
        let range = range.unwrap_or(0..0);
        &page.text[range.start as usize..range.end as usize]
    }

    #[test]
    fn carets_are_between_characters() {
        let p = page(&["åäö", "abc"], |p| p);
        for (point, expected) in [
            ((1.0, 5.0), 0),
            ((6.0, 5.0), 2),
            ((14.0, 5.0), 2),
            ((500.0, 5.0), 6),
            ((-50.0, 25.0), 7),
            ((16.0, 25.0), 9),
            // Between the lines: the nearest one.
            ((16.0, 13.0), 4),
            ((16.0, 19.0), 9),
            ((0.0, 900.0), 7),
        ] {
            assert_eq!(p.caret(point), Some(expected), "{point:?}");
        }
        assert_eq!(PageText::default().caret((0.0, 0.0)), None);
    }

    #[test]
    fn words_and_lines() {
        let p = page(&["vår e-post, 12", "slut"], |p| p);
        assert_eq!(slice(&p, p.word_at((15.0, 5.0))), "vår");
        assert_eq!(slice(&p, p.word_at((35.0, 5.0))), " ");
        assert_eq!(slice(&p, p.word_at((75.0, 5.0))), "post");
        assert_eq!(slice(&p, p.word_at((105.0, 5.0))), ",");
        assert_eq!(slice(&p, p.word_at((900.0, 5.0))), "12");
        assert_eq!(slice(&p, p.word_at((5.0, 25.0))), "slut");
        assert_eq!(slice(&p, p.line_at((15.0, 5.0))), "vår e-post, 12");
        assert!(p.is_text((15.0, 5.0)) && !p.is_text((15.0, 16.0)));
    }

    #[test]
    fn turned_text() {
        // A quarter turn: text runs downwards.
        let p = page(&["abc def", "xyz"], |(x, y)| (100.0 - y, x));
        assert_eq!(slice(&p, p.word_at((95.0, 45.0))), "def");
        assert_eq!(p.caret((95.0, 16.0)), Some(2));
        assert_eq!(slice(&p, p.line_at((75.0, 5.0))), "xyz");
    }
}
