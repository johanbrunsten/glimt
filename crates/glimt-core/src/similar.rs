//! What nearly matches (D-036): the words of the query in any order near each
//! other, in other forms, or misspelt. Plain rules for Swedish and English,
//! without word lists. What matches exactly is found by `index.rs`, and is
//! never repeated here.
//!
//! A word of the query is like a word of the text when
//!
//! * the text's word contains it: "pump" and "pumpstation",
//! * they differ in their ending: "ledningar" and "avloppsledningen",
//! * they differ by a slip or two, if the word is long enough: "avlop", or
//! * they differ only in accents: "atgard" and "åtgärd".
//!
//! Numbers must be the same, since 2023 is not nearly 2024.

use crate::index::{is_hyphen, is_word, Hit};
use std::ops::Range;
use unicode_normalization::char::decompose_canonical;

/// A place that nearly matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Similar {
    /// From the first word to the last.
    pub span: Hit,
    /// The words that were found, in reading order.
    pub words: Vec<Hit>,
}

/// The words may be at most this many words apart, about three lines.
const NEAR: usize = 30;
/// With more words than this only exact matches are looked for.
const MAX_WORDS: usize = 8;
/// Longer than this is not a word that someone has written.
const MAX_LETTERS: usize = 48;
/// Shorter words must be found as they are.
const MIN_LETTERS: usize = 4;

/// Left out of the query if there are other words in it.
const COMMON: [&str; 36] = [
    "och", "i", "på", "av", "för", "med", "en", "ett", "den", "det", "de", "att", "som", "till",
    "från", "om", "är", "vid", "the", "of", "and", "a", "an", "to", "in", "on", "for", "with",
    "by", "is", "at", "or", "as", "it", "be", "eller",
];

/// Endings that may follow three letters or more.
const ENDINGS: [&str; 40] = [
    "a", "e", "s", "ad", "ade", "an", "ande", "ar", "are", "aren", "arna", "arnas", "ars", "as",
    "at", "ats", "ed", "en", "ens", "er", "erna", "ernas", "ers", "es", "et", "ets", "ing", "ings",
    "na", "ns", "or", "orna", "ornas", "ors", "te", "ies", "y", "ly", "des", "ts",
];
/// Endings that need four, or "bar" would become "barnet". Most are for words
/// that lose a vowel: "vatten" and "vattnet", "nyckel" and "nycklar".
const LONG_ENDINGS: [&str; 24] = [
    "n", "r", "t", "el", "eln", "els", "ern", "lar", "larna", "len", "larnas", "nar", "narna",
    "nen", "net", "nets", "rar", "rarna", "ren", "ret", "rarnas", "narnas", "ernas", "lars",
];
const LONGEST_ENDING: usize = 6;

/// Without accents: å and ä become a.
fn plain(c: char) -> char {
    match c {
        _ if c.is_ascii() => c,
        'ø' => 'o',
        'æ' => 'a',
        _ => {
            let mut first = None;
            decompose_canonical(c, |d| {
                first.get_or_insert(d);
            });
            first.unwrap_or(c)
        }
    }
}

/// A bit for each kind of letter, to tell quickly that words differ.
fn letters(word: &[char]) -> u64 {
    word.iter().fold(0, |bits, c| bits | 1 << (*c as u32 % 64))
}

fn is_ending(rest: &[char], stem: usize) -> bool {
    let is = |ending: &&str| {
        ending.len() == rest.len() && ending.bytes().zip(rest).all(|(b, c)| char::from(b) == *c)
    };
    rest.is_empty()
        || rest.len() <= LONGEST_ENDING
            && (stem >= 3 && ENDINGS.iter().any(is) || stem >= 4 && LONG_ENDINGS.iter().any(is))
}

/// How many slips a word of this length may have. With one in five letters,
/// "starta" became "svart" and "snart".
fn slips(letters: usize) -> usize {
    match letters {
        0..6 => 0,
        6..10 => 1,
        _ => 2,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stem {
    text: Vec<char>,
    letters: u64,
}

/// One word of the query.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Word {
    /// As written, but for hyphens.
    text: Vec<char>,
    plain: Vec<char>,
    /// The word, and what is left without each ending it may have.
    /// Empty if it must be found as it is.
    stems: Vec<Stem>,
    whole: bool,
}

/// The words to look for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    words: Vec<Word>,
}

/// A word of the text, reused from one to the next.
#[derive(Default)]
struct Token {
    text: Vec<char>,
    plain: Vec<char>,
}

/// The next word at or after `from`. A hyphen inside a word belongs to it, as
/// does a point or comma inside a number.
fn next_word(text: &str, from: usize, token: &mut Token) -> Option<Range<usize>> {
    token.text.clear();
    token.plain.clear();
    let rest = &text[from..];
    let start = from + rest.char_indices().find(|(_, c)| is_word(*c))?.0;
    let mut end = start;
    let mut chars = text[start..].char_indices().peekable();
    let mut before = ' ';
    while let Some((i, c)) = chars.next() {
        if is_word(c) {
            token.text.push(c);
            token.plain.push(plain(c));
            end = start + i + c.len_utf8();
        } else {
            let after = chars.peek().map_or(' ', |(_, c)| *c);
            let digits = before.is_ascii_digit() && after.is_ascii_digit();
            if is_hyphen(c) && is_word(after) {
                // Left out: "e-post" is like "epost".
            } else if matches!(c, '.' | ',') && digits {
                token.text.push(c);
                token.plain.push(c);
            } else {
                break;
            }
        }
        before = c;
    }
    Some(start..end)
}

impl Word {
    fn new(token: &Token, whole: bool) -> Self {
        let (text, plain) = (token.text.clone(), token.plain.clone());
        let mut stems: Vec<Stem> = Vec::new();
        if !whole && text.len() >= MIN_LETTERS && !text.iter().any(|c| c.is_numeric()) {
            for end in (3..=plain.len()).rev() {
                if is_ending(&plain[end..], end) {
                    let text = plain[..end].to_vec();
                    let letters = letters(&text);
                    stems.push(Stem { text, letters });
                }
            }
        }
        Self {
            text,
            plain,
            stems,
            whole,
        }
    }

    /// `letters` are those of the token.
    fn is_like(&self, token: &Token, letters: u64) -> bool {
        if self.whole {
            return token.text == self.text;
        }
        let Some(shortest) = self.stems.last() else {
            return self.is_in(&token.text);
        };
        if token.plain.len() < shortest.text.len().saturating_sub(2) {
            return false;
        }
        contains(&token.plain, &self.plain)
            || self.stems.iter().any(|stem| stem.is_like(token, letters))
    }

    /// Whether a short word or a number is in the token as it is.
    fn is_in(&self, token: &[char]) -> bool {
        let len = self.text.len();
        if len < 3 && !self.text.iter().any(|c| c.is_numeric()) {
            return token.starts_with(&self.text);
        }
        // Not inside a longer number.
        let splits = |a: Option<&char>, b: Option<&char>| {
            let number = |c: Option<&char>| c.is_some_and(|c| c.is_numeric());
            number(a) && number(b)
        };
        (0..(token.len() + 1).saturating_sub(len)).any(|i| {
            let end = i + len;
            token[i..end] == self.text[..]
                && !splits(i.checked_sub(1).and_then(|i| token.get(i)), token.get(i))
                && !splits(token.get(end - 1), token.get(end))
        })
    }
}

fn contains(text: &[char], wanted: &[char]) -> bool {
    text.len() >= wanted.len() && text.windows(wanted.len()).any(|w| w == wanted)
}

impl Stem {
    fn is_like(&self, token: &Token, letters: u64) -> bool {
        let (stem, token) = (&self.text[..], &token.plain[..]);
        let slips = slips(stem.len());
        if (self.letters & !letters).count_ones() as usize > slips
            || token.len() + slips < stem.len()
        {
            return false;
        }
        // At the end of a compound, spelt right.
        if stem.len() >= 4 {
            let mut places = 1..(token.len() + 1).saturating_sub(stem.len());
            if places.any(|i| {
                let end = i + stem.len();
                token[i..end] == *stem && is_ending(&token[end..], stem.len())
            }) {
                return true;
            }
        }
        // Few get the first letter wrong, and "katten" is not "vatten". The
        // first two may have changed places.
        let begins = token[0] == stem[0] || token.len() > 1 && token[..2] == [stem[1], stem[0]];
        begins && token.len() <= stem.len() + slips + LONGEST_ENDING && differs(stem, token, slips)
    }
}

/// Whether `token` is `stem` and an ending, with at most `slips` letters
/// wrong, missing, added or swapped with the next (optimal string alignment).
fn differs(stem: &[char], token: &[char], slips: usize) -> bool {
    if slips == 0 {
        return token.starts_with(stem) && is_ending(&token[stem.len()..], stem.len());
    }
    const ROOM: usize = MAX_LETTERS + 1;
    if token.len() >= ROOM {
        return false;
    }
    let mut rows = [[0u8; ROOM]; 3];
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j as u8;
    }
    let width = token.len() + 1;
    for (i, a) in stem.iter().enumerate() {
        // `rows[now]` is for the first i + 1 letters of the stem.
        let (now, last, older) = ((i + 1) % 3, i % 3, (i + 2) % 3);
        rows[now][0] = i as u8 + 1;
        let mut least = rows[now][0];
        for (j, b) in token.iter().enumerate() {
            let mut cost = rows[last][j] + u8::from(a != b);
            cost = cost.min(rows[last][j + 1] + 1).min(rows[now][j] + 1);
            if i > 0 && j > 0 && *a == token[j - 1] && stem[i - 1] == *b {
                cost = cost.min(rows[older][j - 1] + 1);
            }
            rows[now][j + 1] = cost;
            least = least.min(cost);
        }
        if usize::from(least) > slips {
            return false;
        }
    }
    let row = &rows[stem.len() % 3][..width];
    (0..width).any(|j| usize::from(row[j]) <= slips && is_ending(&token[j..], j))
}

impl Pattern {
    /// `None` if only what matches exactly can be found.
    pub fn new(folded: &str, whole_words: bool) -> Option<Self> {
        let mut words: Vec<Word> = Vec::new();
        let (mut token, mut from) = (Token::default(), 0);
        while let Some(at) = next_word(folded, from, &mut token) {
            from = at.end;
            if token.text.len() > MAX_LETTERS || words.len() > 2 * MAX_WORDS {
                return None;
            }
            let word = Word::new(&token, whole_words);
            if !words.contains(&word) {
                words.push(word);
            }
        }
        let is_common = |w: &Word| {
            let text: String = w.text.iter().collect();
            COMMON.contains(&text.as_str())
        };
        if words.iter().any(|w| !is_common(w)) {
            words.retain(|w| !is_common(w));
        }
        let alone = words.len() == 1 && words[0].stems.is_empty();
        (!words.is_empty() && words.len() <= MAX_WORDS && !alone).then_some(Self { words })
    }

    /// The first `limit` places in `text`. `place` tells where in the original
    /// a word is, or `None` if it is part of an exact match.
    pub fn find(
        &self,
        text: &str,
        limit: usize,
        place: impl Fn(Range<usize>) -> Option<Hit>,
    ) -> Vec<Similar> {
        let mut out = Vec::new();
        // The numbers of its first and last word, and the place itself.
        let mut best: Option<(usize, usize, Similar)> = None;
        // Where each word of the query was last seen: (number of the word in
        // the text, place).
        let mut seen: Vec<Option<(usize, Hit)>> = vec![None; self.words.len()];
        let (mut token, mut from, mut number) = (Token::default(), 0, 0);
        while let Some(at) = next_word(text, from, &mut token) {
            from = at.end;
            number += 1;
            if token.text.len() > MAX_LETTERS {
                continue;
            }
            let letters = letters(&token.plain);
            let mut hit = None;
            for (word, seen) in self.words.iter().zip(&mut seen) {
                if word.is_like(&token, letters) {
                    if hit.is_none() {
                        hit = place(at.clone());
                    }
                    let Some(hit) = hit else { break };
                    *seen = Some((number, hit));
                }
            }
            if hit.is_none() {
                continue;
            }
            let all: Option<Vec<(usize, Hit)>> = seen.iter().copied().collect();
            let Some(mut all) = all else { continue };
            all.sort_unstable_by_key(|(number, _)| *number);
            all.dedup();
            let (first, last) = (all[0], all[all.len() - 1]);
            if last.0 - first.0 > NEAR {
                continue;
            }
            // Of those that overlap, the one where the words are closest.
            if let Some((from, to, _)) = &best {
                if first.0 <= *to && last.0 - first.0 >= to - from {
                    continue;
                }
                if first.0 > *to {
                    out.extend(best.take().map(|(.., found)| found));
                    if out.len() == limit {
                        return out;
                    }
                }
            }
            let found = Similar {
                span: Hit {
                    start: first.1.start,
                    end: last.1.end,
                },
                words: all.into_iter().map(|(_, hit)| hit).collect(),
            };
            best = Some((first.0, last.0, found));
        }
        out.extend(best.map(|(.., found)| found));
        out
    }
}

#[cfg(test)]
mod tests {
    use crate::{IndexedPage, Query};

    /// The words found by each match that is not exact.
    fn find(text: &str, query: &str, whole_words: bool) -> Vec<Vec<String>> {
        let page = IndexedPage::new(text.to_owned());
        let Some(query) = Query::new(query, whole_words) else {
            return Vec::new();
        };
        let exact = page.search(&query, usize::MAX);
        let word = |r: std::ops::Range<u32>| text[r.start as usize..r.end as usize].to_owned();
        page.similar(&query, &exact, usize::MAX)
            .into_iter()
            .map(|s| s.words.iter().map(|w| word(w.range())).collect())
            .collect()
    }

    fn like(text: &str, query: &str) -> bool {
        !find(text, query, false).is_empty()
    }

    #[test]
    fn other_forms_of_a_word() {
        for forms in [
            &[
                "ledning",
                "ledningar",
                "ledningen",
                "ledningarna",
                "ledningens",
            ][..],
            &["rör", "röret", "rören"],
            &["vatten", "vattnet", "vattnets"],
            &["nyckel", "nycklar", "nyckeln", "nycklarna"],
            &["cylinder", "cylindrar", "cylindern"],
            &["telefon", "telefonen", "telefoner"],
            &["miljö", "miljön", "miljöer"],
            &["hand", "händer"],
            &["pump", "pumps", "pumped", "pumping"],
            &["pipe", "pipes"],
            &["company", "companies"],
        ] {
            for query in forms.iter().filter(|q| q.chars().count() >= 4) {
                for text in forms.iter().filter(|t| !t.contains(query)) {
                    assert!(like(text, query), "{query} should find {text}");
                }
            }
        }
        assert!(like("en avloppsledning", "ledningar"));
        assert!(like("avloppsvattnet", "vatten"));
    }

    #[test]
    fn slips_and_accents() {
        for (query, text) in [
            ("avlepp", "avlopp"),
            ("avlpop", "avlopp"),
            ("vatetn", "vatten"),
            ("avloppsledingar", "avloppsledningen"),
            ("atgard", "åtgärd"),
            ("atgarder", "åtgärden"),
            ("resume", "résumé"),
            ("epost", "e-post"),
        ] {
            assert!(like(text, query), "{query} should find {text}");
        }
    }

    #[test]
    fn what_is_not_similar() {
        for (query, text) in [
            // Another first letter, or too short to guess.
            ("vatten", "katten"),
            ("hand", "land"),
            ("far", "får"),
            ("bara", "barnet"),
            ("ledning", "lösning"),
            ("starta", "svart"),
            ("fönstret", "först"),
            ("programmet", "programfilen"),
            // Numbers are exact, also in a longer one.
            ("2023", "2024"),
            ("dn200", "dn2000"),
            ("brunn 12", "brunn 123"),
            ("rör 3,5", "rör 5,3"),
        ] {
            assert!(!like(text, query), "{query} should not find {text}");
        }
    }

    #[test]
    fn words_in_any_order() {
        let text = "Flödet mättes i juni. Mätning av flöde görs varje år.";
        assert_eq!(find(text, "flöde mätning", false), [["Mätning", "flöde"]]);
        // "av" says nothing.
        assert_eq!(find(text, "flöde av mätning", false).len(), 1);
        assert_eq!(
            find("vatten och avlopp", "avlop vattnet", false),
            [["vatten", "avlopp"]]
        );
        // Both in one word.
        assert_eq!(
            find("ett avloppsvatten", "vatten avlopp", false),
            [["avloppsvatten"]]
        );
        assert_eq!(find("rör dn200 pe", "pe dn 200", false).len(), 1);
        let far = format!("flöde {} mätning", "ord ".repeat(40));
        assert!(!like(&far, "mätning flöde"));
    }

    #[test]
    fn exact_matches_are_not_repeated() {
        assert!(!like("avloppsvatten avlopp", "avlopp"));
        assert_eq!(find("avlopp avlop", "avlopp", false), [["avlop"]]);
        assert_eq!(
            find(
                "vatten och avlopp, avlopp och vatten",
                "vatten och avlopp",
                false
            ),
            [["avlopp", "vatten"]]
        );
    }

    #[test]
    fn whole_words_are_not_guessed() {
        assert!(find("ledningar avlop", "ledning", true).is_empty());
        assert!(find("avloppsvatten flöde", "flöde vatten", true).is_empty());
        assert_eq!(find("vatten, flöde", "flöde vatten", true).len(), 1);
    }

    #[test]
    fn over_line_ends() {
        let text = "avlopps-\nledningen";
        assert_eq!(find(text, "ledningar", false), [[text]]);
        assert_eq!(find("flöde\nmätning", "mätning flöde", false).len(), 1);
    }

    #[test]
    fn matches_are_limited() {
        let page = IndexedPage::new("avlop ".repeat(50));
        let query = Query::new("avlopp", false).unwrap_or_else(|| panic!("query"));
        assert_eq!(page.similar(&query, &[], 7).len(), 7);
    }
}
