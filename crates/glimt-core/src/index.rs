//! The text of one page, prepared for searching, and the matching rules.
//!
//! Page text and query are *folded* the same way and then compared:
//!
//! * Case is ignored, and compatible forms are equal (NFKC): "ﬁ" is "fi".
//! * Å, ä and ö are letters of their own: "a" does not match "å", but "å"
//!   matches however it is encoded.
//! * Any run of spaces and line breaks equals one space.
//! * A hyphen at the end of a line is optional, since the text cannot tell
//!   whether it belongs to the word: "avlopps-\nvatten" matches both
//!   "avloppsvatten" and "avlopps-vatten".
//!
//! Limitation: accents are only combined with their letter if they follow it
//! in the text. Some old PDFs place them as separate characters elsewhere.
//! Matches do not continue on the next page.
//!
//! What only nearly matches is found by `similar.rs`.

use crate::similar::{Pattern, Similar};
use std::iter::once;
use std::ops::Range;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::{is_nfkc_quick, IsNormalized, UnicodeNormalization};

/// A match, as a byte range of [`IndexedPage::text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub start: u32,
    pub end: u32,
}

impl Hit {
    pub fn range(self) -> Range<u32> {
        self.start..self.end
    }
}

/// What to look for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    folded: String,
    whole_words: bool,
    similar: Option<Pattern>,
}

impl Query {
    /// `None` if there is nothing to look for.
    pub fn new(text: &str, whole_words: bool) -> Option<Self> {
        let folded = Folded::new(text.trim(), false).text;
        let folded = folded.trim_end();
        (!folded.is_empty()).then(|| Self {
            folded: folded.to_owned(),
            whole_words,
            similar: Pattern::new(folded, whole_words),
        })
    }
}

/// A page's text as extracted and as searched.
#[derive(Debug, Default)]
pub struct IndexedPage {
    text: String,
    folded: Folded,
}

#[derive(Debug, Default)]
struct Folded {
    text: String,
    /// (offset in the folded text, offset in the original), where the
    /// distance between the two changes. Usually only a few per page.
    map: Vec<(u32, u32)>,
    /// Where in the folded text a hyphen and line break were left out.
    hyphens: Vec<u32>,
}

pub(crate) fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2011}')
}

/// Invisible characters that only control line breaks and joining.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}'
    )
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Bytes of the first character of `s` with its combining marks.
fn cluster_len(s: &str) -> usize {
    s.char_indices()
        .skip(1)
        .find(|(_, c)| c.is_ascii() || canonical_combining_class(*c) == 0)
        .map_or(s.len(), |(i, _)| i)
}

impl Folded {
    /// With `join_lines`, hyphens at line ends become optional.
    fn new(source: &str, join_lines: bool) -> Self {
        let mut out = Self {
            text: String::with_capacity(source.len()),
            ..Self::default()
        };
        let mut at = 0;
        while let Some(c) = source[at..].chars().next() {
            let rest = &source[at + c.len_utf8()..];
            if c.is_whitespace() {
                out.push_space(at);
                at = source.len() - rest.trim_start().len();
                continue;
            }
            if is_hyphen(c) || is_invisible(c) {
                let next = rest.trim_start();
                let breaks = join_lines
                    && rest[..rest.len() - next.len()].contains('\n')
                    && next.chars().next().is_some_and(is_word)
                    && out.text.chars().next_back().is_some_and(is_word);
                if is_invisible(c) {
                    // A soft hyphen is certain to split a word.
                    let rest = if breaks && c == '\u{ad}' { next } else { rest };
                    at = source.len() - rest.len();
                } else if breaks {
                    out.hyphens.push(out.text.len() as u32);
                    at = source.len() - next.len();
                } else {
                    out.push('-', at);
                    at += c.len_utf8();
                }
                continue;
            }
            let end = at + cluster_len(&source[at..]);
            let cluster = &source[at..end];
            if cluster.len() == c.len_utf8()
                && (c.is_ascii() || is_nfkc_quick(once(c)) == IsNormalized::Yes)
            {
                out.push_lowercase(c, at);
            } else {
                for c in cluster.nfkc() {
                    if c.is_whitespace() {
                        out.push_space(at);
                    } else {
                        out.push_lowercase(c, at);
                    }
                }
            }
            at = end;
        }
        out
    }

    fn push(&mut self, c: char, source: usize) {
        let at = self.text.len();
        if self.source(at) != source {
            self.map.push((at as u32, source as u32));
        }
        self.text.push(c);
    }

    fn push_lowercase(&mut self, c: char, source: usize) {
        if c.is_ascii() {
            self.push(c.to_ascii_lowercase(), source);
        } else {
            for c in c.to_lowercase() {
                self.push(c, source);
            }
        }
    }

    fn push_space(&mut self, source: usize) {
        if !self.text.is_empty() && !self.text.ends_with(' ') {
            self.push(' ', source);
        }
    }

    /// Where in the original the folded character at `at` comes from.
    fn source(&self, at: usize) -> usize {
        let i = self
            .map
            .partition_point(|(folded, _)| *folded as usize <= at);
        let (folded, source) = i.checked_sub(1).map_or((0, 0), |i| self.map[i]);
        source as usize + at - folded as usize
    }

    fn hyphen_at(&self, at: usize) -> bool {
        self.hyphens.binary_search(&(at as u32)).is_ok()
    }

    /// The first match at or after `from`.
    fn find(&self, query: &str, from: usize) -> Option<Range<usize>> {
        let Some(hyphen) = query.find('-') else {
            let start = from + self.text[from..].find(query)?;
            return Some(start..start + query.len());
        };
        let head = &query[..hyphen];
        let mut from = from;
        loop {
            let start = if head.is_empty() {
                let i = self.hyphens.partition_point(|h| (*h as usize) < from);
                let optional = self.hyphens.get(i).map(|h| *h as usize);
                let real = self.text[from..].find('-').map(|i| from + i);
                [optional, real].into_iter().flatten().min()?
            } else {
                from + self.text[from..].find(head)?
            };
            if let Some(end) = self.matches_at(query, start) {
                return Some(start..end);
            }
            from = self.after(start)?;
        }
    }

    /// The end of the match if `query` matches from `start`, where hyphens
    /// in the query may stand for those left out of the text.
    fn matches_at(&self, query: &str, start: usize) -> Option<usize> {
        let mut at = start;
        let mut wanted = query.chars().peekable();
        while let Some(c) = wanted.next() {
            if self.text[at..].starts_with(c) {
                at += c.len_utf8();
            } else if c == '-' && self.hyphen_at(at) {
                // The line break was left out too: "vatten-\noch".
                wanted.next_if_eq(&' ');
            } else {
                return None;
            }
        }
        (at > start).then_some(at)
    }

    /// The start of the character after the one at `at`.
    fn after(&self, at: usize) -> Option<usize> {
        self.text[at..].chars().next().map(|c| at + c.len_utf8())
    }

    /// Whether a word may start or end at `at`.
    fn is_boundary(&self, at: usize) -> bool {
        let before = self.text[..at].chars().next_back().is_some_and(is_word);
        let after = self.text[at..].chars().next().is_some_and(is_word);
        !(before && after) || self.hyphen_at(at)
    }
}

impl IndexedPage {
    /// `text` has `\n` at the end of each line.
    pub fn new(text: String) -> Self {
        let mut folded = Folded::new(&text, true);
        folded.text.shrink_to_fit();
        folded.map.shrink_to_fit();
        folded.hyphens.shrink_to_fit();
        Self { text, folded }
    }

    /// The text as extracted.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Memory used, in bytes.
    pub fn bytes(&self) -> usize {
        let f = &self.folded;
        size_of::<Self>()
            + self.text.capacity()
            + f.text.capacity()
            + f.map.capacity() * size_of::<(u32, u32)>()
            + f.hyphens.capacity() * size_of::<u32>()
    }

    /// The first `limit` matches, which do not overlap.
    pub fn search(&self, query: &Query, limit: usize) -> Vec<Hit> {
        let folded = &self.folded;
        let mut hits = Vec::new();
        let mut from = 0;
        while hits.len() < limit {
            let Some(found) = folded.find(&query.folded, from) else {
                break;
            };
            if query.whole_words
                && !(folded.is_boundary(found.start) && folded.is_boundary(found.end))
            {
                match folded.after(found.start) {
                    Some(next) => from = next,
                    None => break,
                }
                continue;
            }
            from = found.end;
            hits.push(self.hit(found));
        }
        hits
    }

    /// The first `limit` places that nearly match, without those in `exact`,
    /// which is what [`Self::search`] found.
    pub fn similar(&self, query: &Query, exact: &[Hit], limit: usize) -> Vec<Similar> {
        let Some(pattern) = &query.similar else {
            return Vec::new();
        };
        pattern.find(&self.folded.text, limit, |word| {
            let hit = self.hit(word);
            let next = exact.partition_point(|e| e.end <= hit.start);
            let free = exact.get(next).is_none_or(|e| e.start >= hit.end);
            free.then_some(hit)
        })
    }

    fn hit(&self, found: Range<usize>) -> Hit {
        let last = self.folded.text[found.clone()]
            .char_indices()
            .next_back()
            .map_or(found.start, |(i, _)| found.start + i);
        let last = self.folded.source(last);
        Hit {
            start: self.folded.source(found.start) as u32,
            end: (last + cluster_len(&self.text[last..])) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, query: &str, whole_words: bool) -> Vec<String> {
        let page = IndexedPage::new(text.to_owned());
        let Some(query) = Query::new(query, whole_words) else {
            return Vec::new();
        };
        page.search(&query, usize::MAX)
            .into_iter()
            .map(|h| text[h.start as usize..h.end as usize].to_owned())
            .collect()
    }

    fn any(text: &str, query: &str) -> Vec<String> {
        find(text, query, false)
    }

    const NONE: [&str; 0] = [];

    #[test]
    fn case_is_ignored() {
        assert_eq!(any("Avlopp AVLOPP avlopp", "aVlopp").len(), 3);
        assert_eq!(any("ÅTGÄRD åtgärd", "Åtgärd"), ["ÅTGÄRD", "åtgärd"]);
    }

    #[test]
    fn swedish_letters_are_their_own() {
        assert_eq!(any("får far fär för", "far"), ["far"]);
        assert_eq!(any("får far fär för", "får"), ["får"]);
        assert_eq!(any("öl ol", "o"), ["o"]);
        // However they are encoded, in the text and in the query.
        assert_eq!(any("fa\u{30a}r far", "får"), ["fa\u{30a}r"]);
        assert_eq!(any("får", "fa\u{30a}r"), ["får"]);
        assert_eq!(any("fa\u{30a}r", "far"), NONE);
        assert_eq!(any("fa\u{30a}r", "fa"), NONE);
    }

    #[test]
    fn compatible_forms_are_equal() {
        assert_eq!(any("en ﬁnal", "final"), ["ﬁnal"]);
        assert_eq!(any("en ﬁnal", "i"), ["ﬁ"], "part of a ligature");
        assert_eq!(any("ﬁ final", "ﬁ"), ["ﬁ", "fi"]);
        assert_eq!(any("area 5 m² x", "m2 x"), ["m² x"]);
        assert_eq!(any("ＡＢＣ", "abc"), ["ＡＢＣ"]);
    }

    #[test]
    fn spaces_and_line_breaks_are_equal() {
        assert_eq!(any("en\nlång  \n rad", "en lång rad"), ["en\nlång  \n rad"]);
        assert_eq!(any("10\u{a0}000 kr", "10 000"), ["10\u{a0}000"]);
        assert_eq!(any("enlång", "en lång"), NONE);
        assert_eq!(any("ett ord", "  ett  "), ["ett"]);
    }

    #[test]
    fn hyphens_at_line_ends_are_optional() {
        let text = "allt avlopps-\nvatten här";
        assert_eq!(any(text, "avloppsvatten"), ["avlopps-\nvatten"]);
        assert_eq!(any(text, "avlopps-vatten"), ["avlopps-\nvatten"]);
        assert_eq!(any(text, "avloppsvatten här"), ["avlopps-\nvatten här"]);
        assert_eq!(any("e-\npost och e-post", "e-post").len(), 2);
        assert_eq!(any("e-\npost och e-post", "epost"), ["e-\npost"]);
        assert_eq!(any("avlopps- \nvatten", "avloppsvatten").len(), 1);
        assert_eq!(any("vatten-\noch avlopp", "vatten- och"), ["vatten-\noch"]);
        // Both kinds in one query.
        let both = "avlopps-\nvatten via e-\npost";
        assert_eq!(any(both, "avloppsvatten via e-post"), [both]);
        assert_eq!(any(both, "-post"), ["post"]);
    }

    #[test]
    fn other_hyphens_count() {
        assert_eq!(any("e-post", "epost"), NONE);
        assert_eq!(any("e\u{2011}post", "e-post"), ["e\u{2011}post"]);
        assert_eq!(any("lista:\n-\nett", "ett"), ["ett"]);
        assert_eq!(any("slut -\nnytt", "slut - nytt"), ["slut -\nnytt"]);
        assert_eq!(any("a-b-c", "-"), ["-", "-"]);
        // Soft hyphens are never part of the word.
        assert_eq!(any("av\u{ad}lopp", "avlopp"), ["av\u{ad}lopp"]);
        assert_eq!(any("av\u{ad}\nlopp", "avlopp"), ["av\u{ad}\nlopp"]);
    }

    #[test]
    fn whole_words() {
        let text = "vatten avloppsvatten vattnet vatten, (vatten) vattenå";
        assert_eq!(find(text, "vatten", true).len(), 3);
        assert_eq!(find(text, "vatten", false).len(), 5);
        assert_eq!(find("e-post", "post", true), ["post"]);
        assert_eq!(find("vatten-\noch", "och", true), ["och"]);
        assert_eq!(find("avlopps-\nvatten", "avloppsvatten", true).len(), 1);
        assert_eq!(find("5 % av", "%", true), ["%"]);
        assert_eq!(find("aa aaa aa", "aa", true), ["aa", "aa"]);
    }

    #[test]
    fn nothing_to_look_for() {
        assert_eq!(Query::new("", false), None);
        assert_eq!(Query::new(" \t ", true), None);
        assert_eq!(Query::new("\u{ad}", true), None);
        assert_eq!(any("", "a"), NONE);
    }

    #[test]
    fn hits_do_not_overlap_and_are_limited() {
        assert_eq!(any("aaaa", "aa").len(), 2);
        let page = IndexedPage::new("a ".repeat(100));
        let query = Query::new("a", false).unwrap_or_else(|| panic!("query"));
        assert_eq!(page.search(&query, 7).len(), 7);
    }

    /// Odd input must neither panic nor give ranges inside a character.
    #[test]
    fn any_text_is_safe() {
        let parts = [
            "a", "-", "\n", " ", "å", "\u{30a}", "ﬁ", "\u{ad}", "\u{2011}", "İ", "¨", "½",
            "\u{1100}", "\u{1161}", "😀", "\u{fdfa}", "_", "\u{feff}",
        ];
        let mut seed = 1u32;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n
        };
        for _ in 0..20_000 {
            let mut make = |n: usize| -> String {
                (0..random(n)).map(|_| parts[random(parts.len())]).collect()
            };
            let (text, query) = (make(14), make(4));
            let page = IndexedPage::new(text.clone());
            for whole in [false, true] {
                let Some(query) = Query::new(&query, whole) else {
                    continue;
                };
                let mut last = 0;
                for hit in page.search(&query, 100) {
                    assert!(hit.start < hit.end, "{text:?} {query:?}");
                    assert!(hit.start >= last || hit.end >= last);
                    assert!(text.get(hit.start as usize..hit.end as usize).is_some());
                    last = hit.end;
                }
                let exact = page.search(&query, 100);
                for hit in page.similar(&query, &exact, 100) {
                    for word in hit.words.iter().chain([&hit.span]) {
                        assert!(word.start < word.end, "{text:?} {query:?}");
                        assert!(text.get(word.start as usize..word.end as usize).is_some());
                    }
                }
            }
        }
    }
}
