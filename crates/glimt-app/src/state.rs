//! What Glimt remembers between runs, in a small text file (decision D-019).
//! Nothing else is written to disk.
//!
//! On Windows there are two (D-033): choices in the folder that some
//! workplaces copy to a server, and what tells which documents have been
//! read in the one that stays on the computer.
//!
//! One setting per line, name first. Lines that make no sense are skipped, so
//! a damaged file costs at most what was damaged.
//!
//! The files whose place is remembered are not named: each is known by a
//! SHA-256 of its path, and the place is used only if a second one, of path,
//! size and time of change, still matches. Only the few recent files shown
//! when nothing is open, and the open tabs, are kept as paths.

use crate::bookmarks::{self, Mark};
use crate::language::Language;
use crate::look::PageMode;
use crate::panel::Panel;
use crate::policy::Locks;
use crate::view::{Fit, Place};
use eframe::egui::{pos2, vec2, Pos2, ThemePreference, Vec2};
use glimt_core::FileStamp;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Files whose position is remembered. The oldest is forgotten first.
const MAX_FILES: usize = 200;
const MAX_TABS: usize = 100;
/// Files offered when none is open.
pub const MAX_RECENT: usize = 8;
/// A larger file is not ours. Has room for all bookmarks with long names.
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const FILE_NAME: &str = "glimt.conf";
const HISTORY_NAME: &str = "history.conf";
const HEADER: &str = "glimt 1\n";
/// Changes are written at most this often.
const SAVE_EVERY: Duration = Duration::from_secs(1);
/// The longest that writing may delay the end of the program.
const LAST_SAVE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub position: Option<Pos2>,
    pub size: Vec2,
    pub maximized: bool,
}

/// Says which file without naming it.
pub type Fingerprint = u128;

/// Who the file is: the same until it is moved.
pub fn file_key(path: &str) -> Fingerprint {
    fingerprint(path.as_bytes())
}

/// The file as it is: changes when it is changed.
pub fn file_version(path: &str, stamp: FileStamp) -> Fingerprint {
    let text = format!("{path}\0{}\0{}", stamp.size, stamp.modified);
    fingerprint(text.as_bytes())
}

/// A file that has been read, and where in it the reader was.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub key: Fingerprint,
    pub version: Fingerprint,
    /// Seconds since 1970.
    pub used: u64,
    pub place: Place,
}

/// The zoom of a document that has not been read before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartZoom {
    Width,
    Page,
    Actual,
}

/// What the reader has chosen. Says nothing about documents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choices {
    /// `None` follows the system.
    pub language: Option<Language>,
    pub theme: ThemePreference,
    /// `None` follows the theme.
    pub pages: Option<PageMode>,
    /// Whether the recent files are kept at all.
    pub show_recent: bool,
    /// Whether it is kept where in each file the reader was.
    pub places: bool,
    /// Whether the tabs come back the next time.
    pub reopen: bool,
    /// Whether the system may pass copied text on to other devices.
    pub share: bool,
    /// Less motion than the system asks for.
    pub still: bool,
    pub zoom: StartZoom,
    /// Whether the side panel is open at the start. `None`: as it was.
    pub start_panel: Option<bool>,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            language: None,
            theme: ThemePreference::System,
            pages: None,
            show_recent: true,
            places: true,
            reopen: true,
            share: false,
            still: false,
            zoom: StartZoom::Width,
            start_panel: None,
        }
    }
}

impl Choices {
    /// What to write when the file on disk says `disk`: what was changed here
    /// since `before`, and else what another Glimt may have changed.
    fn merged(self, before: Self, disk: Self) -> Self {
        fn pick<T: PartialEq>(now: T, before: T, disk: T) -> T {
            if now == before {
                disk
            } else {
                now
            }
        }
        Self {
            language: pick(self.language, before.language, disk.language),
            theme: pick(self.theme, before.theme, disk.theme),
            pages: pick(self.pages, before.pages, disk.pages),
            show_recent: pick(self.show_recent, before.show_recent, disk.show_recent),
            places: pick(self.places, before.places, disk.places),
            reopen: pick(self.reopen, before.reopen, disk.reopen),
            share: pick(self.share, before.share, disk.share),
            still: pick(self.still, before.still, disk.still),
            zoom: pick(self.zoom, before.zoom, disk.zoom),
            start_panel: pick(self.start_panel, before.start_panel, disk.start_panel),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub choices: Choices,
    /// What the organisation has turned off. Never written.
    pub locks: Locks,
    /// When the history was last cleared, in seconds since 1970. What is
    /// older is not kept, even if another Glimt still has it.
    pub cleared: u64,
    pub panel: Option<Panel>,
    /// Only what the reader has chosen.
    pub panel_width: Option<f32>,
    pub window: Option<Window>,
    pub tabs: Vec<String>,
    pub active: usize,
    /// The last run had not yet got through reopening its tabs.
    pub restoring: bool,
    /// The latest first.
    pub files: Vec<Read>,
    /// Paths, the latest first.
    pub recent: Vec<String>,
    /// In the order of [`bookmarks::tidy`].
    pub bookmarks: Vec<Mark>,
}

const THEMES: [(&str, ThemePreference); 3] = [
    ("system", ThemePreference::System),
    ("light", ThemePreference::Light),
    ("dark", ThemePreference::Dark),
];
const MODES: [(&str, PageMode); 3] = [
    ("normal", PageMode::Normal),
    ("inverted", PageMode::Inverted),
    ("sepia", PageMode::Sepia),
];
const ZOOMS: [(&str, StartZoom); 3] = [
    ("width", StartZoom::Width),
    ("page", StartZoom::Page),
    ("actual", StartZoom::Actual),
];
/// The names of what is in [`Choices`].
const CHOICES: [&str; 10] = [
    "language",
    "theme",
    "pages",
    "recent-list",
    "places",
    "reopen",
    "share-copied",
    "motion",
    "start-zoom",
    "start-panel",
];
/// The search panel is not remembered, since the search is not.
const PANELS: [(&str, Panel); 3] = [
    ("pages", Panel::Pages),
    ("outline", Panel::Outline),
    ("bookmarks", Panel::Bookmarks),
];
const FITS: [(&str, Fit); 3] = [
    ("width", Fit::Width),
    ("page", Fit::Page),
    ("free", Fit::Free),
];

fn value<T: Copy>(names: &[(&str, T)], name: &str) -> Option<T> {
    names.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

fn name<T: PartialEq>(names: &[(&'static str, T)], value: &T) -> Option<&'static str> {
    names.iter().find(|(_, v)| v == value).map(|(n, _)| *n)
}

/// A path fills the rest of its line, whatever it contains.
fn escape(path: &str) -> String {
    path.replace('%', "%25")
        .replace('\n', "%0A")
        .replace('\r', "%0D")
}

fn unescape(text: &str) -> String {
    text.replace("%0A", "\n")
        .replace("%0D", "\r")
        .replace("%25", "%")
}

impl State {
    fn parse(text: &str) -> Self {
        let mut state = Self::default();
        for line in text.lines() {
            let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
            match name {
                "language" => state.choices.language = Language::from_code(rest),
                "theme" => {
                    state.choices.theme = value(&THEMES, rest).unwrap_or(state.choices.theme)
                }
                "pages" => state.choices.pages = value(&MODES, rest),
                "panel" => state.panel = value(&PANELS, rest),
                "panel-width" => {
                    let width = rest.parse().ok().filter(|w: &f32| w.is_finite());
                    state.panel_width = width;
                }
                "window" => state.window = parse_window(rest).or(state.window),
                "restoring" => state.restoring = true,
                "active" => state.active = rest.parse().unwrap_or(0),
                "tab" if !rest.is_empty() && state.tabs.len() < MAX_TABS => {
                    state.tabs.push(unescape(rest));
                }
                "read" => state.files.extend(parse_file(rest)),
                "bookmark" | "unmarked" => {
                    let removed = name == "unmarked";
                    state.bookmarks.extend(Mark::parse(rest, removed));
                }
                "recent" if !rest.is_empty() && state.recent.len() < MAX_RECENT => {
                    let path = unescape(rest);
                    // Earlier versions noted attachments from Apple Mail.
                    if !crate::drops::is_temporary(Path::new(&path)) {
                        state.recent.push(path);
                    }
                }
                "recent-list" => state.choices.show_recent = rest != "off",
                // Each stays as it is by default unless the text is exact.
                "places" => state.choices.places = rest != "off",
                "reopen" => state.choices.reopen = rest != "off",
                "share-copied" => state.choices.share = rest == "on",
                "motion" => state.choices.still = rest == "less",
                "start-zoom" => {
                    let zoom = value(&ZOOMS, rest);
                    state.choices.zoom = zoom.unwrap_or(state.choices.zoom);
                }
                "start-panel" => {
                    state.choices.start_panel = value(&[("open", true), ("closed", false)], rest);
                }
                "cleared" => state.cleared = rest.parse().unwrap_or(0),
                _ => {}
            }
        }
        state.active = state.active.min(state.tabs.len().saturating_sub(1));
        state.tidy();
        state
    }

    /// Everything, for one file.
    fn format(&self) -> String {
        let mut out = String::from(HEADER);
        // Writing to a string cannot fail.
        let _ = self.write_choices(&mut out);
        let _ = self.write_history(&mut out);
        out
    }

    /// Choices, which say nothing about documents.
    fn write_choices(&self, out: &mut String) -> std::fmt::Result {
        let c = &self.choices;
        if let Some(name) = name(&THEMES, &c.theme) {
            writeln!(out, "theme {name}")?;
        }
        if let Some(name) = c.pages.and_then(|p| name(&MODES, &p)) {
            writeln!(out, "pages {name}")?;
        }
        let start_zoom = match c.zoom {
            StartZoom::Width => None,
            StartZoom::Page => Some("page"),
            StartZoom::Actual => Some("actual"),
        };
        let start_panel = c.start_panel.map(|on| if on { "open" } else { "closed" });
        // Only what differs from the default.
        for (name, value) in [
            ("language", c.language.map(Language::code)),
            ("recent-list", (!c.show_recent).then_some("off")),
            ("places", (!c.places).then_some("off")),
            ("reopen", (!c.reopen).then_some("off")),
            ("share-copied", c.share.then_some("on")),
            ("motion", c.still.then_some("less")),
            ("start-zoom", start_zoom),
            ("start-panel", start_panel),
        ] {
            if let Some(value) = value {
                writeln!(out, "{name} {value}")?;
            }
        }
        Ok(())
    }

    fn write_history(&self, out: &mut String) -> std::fmt::Result {
        if let Some(name) = self.panel.and_then(|p| name(&PANELS, &p)) {
            writeln!(out, "panel {name}")?;
        }
        if let Some(width) = self.panel_width {
            writeln!(out, "panel-width {width:.0}")?;
        }
        if let Some(w) = self.window {
            let state = if w.maximized { "maximized" } else { "normal" };
            write!(out, "window {state} {} {}", w.size.x, w.size.y)?;
            if let Some(p) = w.position {
                write!(out, " {} {}", p.x, p.y)?;
            }
            writeln!(out)?;
        }
        if self.cleared > 0 {
            writeln!(out, "cleared {}", self.cleared)?;
        }
        if self.restoring {
            writeln!(out, "restoring")?;
        }
        writeln!(out, "active {}", self.active)?;
        for tab in &self.tabs {
            writeln!(out, "tab {}", escape(tab))?;
        }
        for path in &self.recent {
            writeln!(out, "recent {}", escape(path))?;
        }
        for f in &self.files {
            let p = f.place;
            let fit = name(&FITS, &p.fit).unwrap_or("width");
            write!(out, "read {:032x} {:032x} {} ", f.key, f.version, f.used)?;
            writeln!(out, "{} {:.2} {fit} {:.4}", p.page, p.offset, p.zoom)?;
        }
        for mark in &self.bookmarks {
            writeln!(out, "{mark}")?;
        }
        Ok(())
    }

    /// What applies: the reader's choice, unless the organisation has turned
    /// it off.
    pub fn keeps_recent(&self) -> bool {
        self.choices.show_recent && !self.locks.recent
    }

    pub fn keeps_places(&self) -> bool {
        self.choices.places && !self.locks.places
    }

    /// Only the organisation can turn this off.
    pub fn keeps_bookmarks(&self) -> bool {
        !self.locks.bookmarks
    }

    pub fn reopens(&self) -> bool {
        self.choices.reopen && !self.locks.reopen
    }

    pub fn shares(&self) -> bool {
        self.choices.share && !self.locks.share
    }

    /// One entry per file, the latest first, and not too many. Nothing that
    /// is not to be kept.
    pub fn tidy(&mut self) {
        let cleared = self.cleared;
        self.files.retain(|f| f.used > cleared);
        if !self.keeps_places() {
            self.files.clear();
        }
        self.bookmarks.retain(|m| m.changed > cleared);
        if !self.keeps_bookmarks() {
            self.bookmarks.clear();
        }
        bookmarks::tidy(&mut self.bookmarks);
        if !self.reopens() {
            self.tabs.clear();
            self.active = 0;
            self.restoring = false;
        }
        self.files.sort_by_key(|f| std::cmp::Reverse(f.used));
        let mut seen = HashSet::new();
        self.files.retain(|f| seen.insert(f.key));
        self.files.truncate(MAX_FILES);
        if self.keeps_recent() {
            let mut seen = HashSet::new();
            self.recent.retain(|p| seen.insert(p.clone()));
            self.recent.truncate(MAX_RECENT);
        } else {
            self.recent.clear();
        }
    }

    /// What to write when the file on disk says `disk`. Another Glimt may
    /// have written there (on Windows each opened file starts one). If `own`
    /// is false, only the files read here are added.
    fn merged(mut self, disk: Self, own: bool, before: Choices) -> Self {
        let choices = self.choices.merged(before, disk.choices);
        let (cleared, locks) = (self.cleared.max(disk.cleared), self.locks);
        if disk.cleared > self.cleared {
            // Another Glimt was told to forget.
            self.recent.clear();
        }
        // Sorting is stable: at the same second, what is known here wins.
        self.files.extend(disk.files.iter().cloned());
        self.bookmarks.extend(disk.bookmarks.iter().cloned());
        if disk.cleared == cleared {
            self.recent.extend(disk.recent.iter().cloned());
        }
        if !own {
            self = Self {
                files: self.files,
                recent: self.recent,
                bookmarks: self.bookmarks,
                ..disk
            };
        }
        self.choices = choices;
        self.cleared = cleared;
        self.locks = locks;
        self.tidy();
        self
    }
}

fn parse_window(text: &str) -> Option<Window> {
    let (state, rest) = text.split_once(' ')?;
    let numbers: Vec<f32> = rest.split(' ').map_while(|n| n.parse().ok()).collect();
    let size = match numbers[..] {
        [w, h, ..] => vec2(w, h),
        _ => return None,
    };
    let position = match numbers[..] {
        [_, _, x, y] => Some(pos2(x, y)).filter(|p| p.x.abs() < 1e5 && p.y.abs() < 1e5),
        _ => None,
    };
    let sane = |v: f32| (100.0..20_000.0).contains(&v);
    (sane(size.x) && sane(size.y)).then_some(Window {
        position,
        size,
        maximized: state == "maximized",
    })
}

fn parse_file(text: &str) -> Option<Read> {
    let mut parts = text.split(' ');
    let mut next = || parts.next();
    let hex = |text: &str| u128::from_str_radix(text, 16).ok();
    let key = hex(next()?)?;
    let version = hex(next()?)?;
    let used = next()?.parse().ok()?;
    let place = Place {
        page: next()?.parse().ok()?,
        offset: next()?.parse().ok().filter(|v: &f64| v.is_finite())?,
        fit: value(&FITS, next()?)?,
        zoom: next()?.parse().ok().filter(|v: &f64| v.is_finite())?,
    };
    Some(Read {
        key,
        version,
        used,
        place,
    })
}

/// The first 128 bits of the SHA-256 of `data` (FIPS 180-4).
fn fingerprint(data: &[u8]) -> Fingerprint {
    let digest = sha256(data);
    let mut first = [0; 16];
    first.copy_from_slice(&digest[..16]);
    u128::from_be_bytes(first)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0; 32];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *bytes = word.to_be_bytes();
    }
    out
}

/// Where things are kept.
#[derive(Debug, Clone)]
struct Files {
    choices: PathBuf,
    /// `None` if everything is in the first.
    history: Option<PathBuf>,
}

impl Files {
    fn one(dir: &Path) -> Self {
        Self {
            choices: dir.join(FILE_NAME),
            history: None,
        }
    }

    fn two(choices: &Path, history: &Path) -> Self {
        Self {
            choices: choices.join(FILE_NAME),
            history: Some(history.join(HISTORY_NAME)),
        }
    }

    fn read(&self) -> State {
        let first = State::parse(&read(&self.choices).unwrap_or_default());
        let Some(text) = self.history.as_deref().and_then(read) else {
            // The first may be from before there were two.
            return first;
        };
        let mut state = State::parse(&text);
        state.choices = first.choices;
        // From a Glimt older than the two files, run after this one.
        state.files.extend(first.files);
        state.recent.extend(first.recent);
        state.tidy();
        state
    }

    /// Whether documents are mentioned where only choices should be.
    fn misplaced(&self) -> bool {
        self.history.is_some()
            && read(&self.choices).is_some_and(|text| {
                text.lines()
                    .skip(1)
                    .any(|l| !CHOICES.contains(&l.split(' ').next().unwrap_or("")))
            })
    }

    fn write(&self, state: &State) -> Result<(), String> {
        let put = |path: &Path, text: &str| {
            write(path, text).map_err(|e| format!("could not write {}: {e}", path.display()))
        };
        let Some(history) = &self.history else {
            return put(&self.choices, &state.format());
        };
        // Writing to strings cannot fail.
        let (mut first, mut second) = (String::from(HEADER), String::from(HEADER));
        let _ = state.write_choices(&mut first);
        let _ = state.write_history(&mut second);
        // This one before the other loses what it may still have of it.
        put(history, &second)?;
        if read(&self.choices).as_deref() == Some(&first) {
            return Ok(());
        }
        put(&self.choices, &first)
    }
}

/// `GLIMT_CONFIG_DIR` comes first, for tests.
fn places() -> Option<Files> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(dir) = var("GLIMT_CONFIG_DIR") {
        return Some(Files::one(Path::new(&dir)));
    }
    if cfg!(windows) {
        let folder = |name| Some(PathBuf::from(var(name)?).join("Glimt"));
        return Some(Files::two(&folder("APPDATA")?, &folder("LOCALAPPDATA")?));
    }
    let home = PathBuf::from(var("HOME")?);
    Some(Files::one(&if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Glimt")
    } else {
        home.join(".config/glimt")
    }))
}

fn read(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    let result = std::fs::File::open(path).and_then(|f| f.take(MAX_BYTES).read_to_end(&mut bytes));
    match result {
        Ok(_) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("glimt: could not read {}: {e}", path.display());
            }
            None
        }
    }
}

/// Replaces the file in one step: after a crash there is the old one or the
/// new one, never half of either.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let temporary = path.with_extension(format!("conf.{}.tmp", std::process::id()));
    let result = std::fs::File::create(&temporary)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// The bookmarks on disk, and when the history there was last cleared.
type Known = (u64, Vec<Mark>);

/// Writes each state, or only reads if there is none. Another Glimt may have
/// added bookmarks, so both answer with those on disk.
fn writer(
    files: &Files,
    own: bool,
    mut before: Choices,
    states: &Receiver<Option<Box<State>>>,
    known: &Sender<Known>,
) {
    while let Ok(mut state) = states.recv() {
        // Only the latest matters.
        while let Ok(newer) = states.try_recv() {
            state = newer.or(state);
        }
        let mut disk = files.read();
        if let Some(state) = state {
            let choices = state.choices;
            disk = state.merged(disk, own, before);
            before = choices;
            if let Err(e) = files.write(&disk) {
                eprintln!("glimt: {e}");
            }
        }
        let _ = known.send((disk.cleared, disk.bookmarks));
    }
}

struct Writer {
    states: Sender<Option<Box<State>>>,
    known: Receiver<Known>,
    /// Ends when the thread has.
    done: Receiver<()>,
}

/// Since 1970.
fn seconds() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| t.as_secs())
}

/// The state in use, written by a thread of its own when it changes.
pub struct Store {
    pub state: State,
    saved: State,
    sent: Option<Instant>,
    /// `None` when nothing is to be written.
    writer: Option<Writer>,
    /// Files that were open when the history was cleared. They are noted
    /// again once they have been opened again.
    unnoted: HashSet<Fingerprint>,
}

impl Store {
    /// Remembers nothing: for measurements and tests.
    pub fn off() -> Self {
        Self {
            state: State::default(),
            saved: State::default(),
            sent: None,
            writer: None,
            unnoted: HashSet::new(),
        }
    }

    /// Reads the user's file.
    pub fn open() -> Self {
        match places() {
            Some(files) => {
                let own = crate::external::first_instance();
                Self::open_files(files, own, crate::policy::locks())
            }
            None => {
                eprintln!("glimt: no place for settings");
                Self::off()
            }
        }
    }

    #[cfg(test)]
    pub fn open_in(dir: &Path, own: bool) -> Self {
        Self::open_files(Files::one(dir), own, Locks::default())
    }

    /// `own` is whether this is the only Glimt running, or else the first.
    /// Others do not take over its tabs.
    fn open_files(files: Files, own: bool, locks: Locks) -> Self {
        let mut state = files.read();
        let before = state.clone();
        state.locks = locks;
        state.tidy();
        // Goes at once, not when something happens to change: documents in
        // the wrong file, and what the organisation has turned off since.
        let tidied = State {
            locks: before.locks,
            ..state.clone()
        };
        let rewrite = files.misplaced() || tidied != before;
        let choices = state.choices;
        if !own {
            state.tabs.clear();
            state.restoring = false;
        }
        let (send, receive) = channel();
        let (finished, done) = channel::<()>();
        let (tell, known) = channel();
        let thread = std::thread::Builder::new().name("glimt-state".into());
        let spawned = thread.spawn(move || {
            writer(&files, own, choices, &receive, &tell);
            drop(finished);
        });
        if let Err(e) = &spawned {
            eprintln!("glimt: settings will not be saved: {e}");
        }
        if rewrite {
            let _ = send.send(Some(Box::new(state.clone())));
        }
        Self {
            saved: state.clone(),
            state,
            sent: None,
            writer: spawned.is_ok().then_some(Writer {
                states: send,
                known,
                done,
            }),
            unnoted: HashSet::new(),
        }
    }

    /// Notes where the reader is in a file.
    pub fn remember(&mut self, path: &str, stamp: FileStamp, place: Place) {
        let key = file_key(path);
        if self.unnoted.contains(&key) {
            return;
        }
        let state = &mut self.state;
        if state.keeps_recent() && state.recent.first().is_none_or(|p| p != path) {
            state.recent.retain(|p| p != path);
            state.recent.insert(0, path.to_owned());
            state.recent.truncate(MAX_RECENT);
        }
        if !state.keeps_places() {
            return;
        }
        let cleared = state.cleared;
        let files = &mut state.files;
        if let Some(first) = files.first() {
            if first.key == key && first.place == place {
                return;
            }
        }
        let version = file_version(path, stamp);
        files.retain(|f| f.key != key);
        // Stays first even if the clock was set back.
        let used = seconds()
            .max(cleared + 1)
            .max(files.first().map_or(0, |f| f.used));
        files.insert(
            0,
            Read {
                key,
                version,
                used,
                place,
            },
        );
        files.truncate(MAX_FILES);
    }

    /// What is known about a file. Check `version` before use.
    pub fn find(&self, path: &str) -> Option<&Read> {
        let key = file_key(path);
        self.state.files.iter().find(|f| f.key == key)
    }

    /// Stops keeping, or starts keeping, the list of recent files.
    pub fn show_recent(&mut self, show: bool) {
        self.state.choices.show_recent = show;
        self.state.tidy();
    }

    /// A file is being opened, and may be noted from now on.
    pub fn opened(&mut self, path: &str) {
        self.unnoted.remove(&file_key(path));
        if let Some(writer) = &self.writer {
            // It may have got bookmarks in another Glimt.
            let _ = writer.states.send(None);
        }
    }

    /// The pages of a file that have a bookmark, and its name.
    pub fn bookmarks(&self, path: &str) -> BTreeMap<usize, String> {
        let key = file_key(path);
        let marks = self.state.bookmarks.iter().filter(|m| m.key == key);
        let named = marks.filter_map(|m| Some((m.page, m.name.clone()?)));
        named.collect()
    }

    pub fn bookmark_count(&self) -> usize {
        let marks = &self.state.bookmarks;
        marks.iter().filter(|m| m.name.is_some()).count()
    }

    /// Adds, renames or (without a name) removes the bookmark on a page. The
    /// reader asks for it, so it is kept also right after a clearing.
    pub fn bookmark(&mut self, path: &str, page: usize, name: Option<String>) {
        let key = file_key(path);
        let state = &mut self.state;
        let same = |m: &&Mark| m.key == key && m.page == page;
        let before = state.bookmarks.iter().find(same).map_or(0, |m| m.changed);
        // Later than before even if the clock was set back.
        let changed = seconds().max(state.cleared + 1).max(before + 1);
        state.bookmarks.push(Mark {
            key,
            page,
            changed,
            name,
        });
        state.tidy();
    }

    /// Takes in bookmarks from other Glimts. Returns whether there were any.
    pub fn poll(&mut self) -> bool {
        let latest = self.writer.as_ref().and_then(|w| w.known.try_iter().last());
        let Some((cleared, disk)) = latest else {
            return false;
        };
        if !self.state.keeps_bookmarks() {
            return false;
        }
        let before = &self.state.bookmarks;
        let own = before.iter().filter(|m| m.changed > cleared);
        let mut all: Vec<Mark> = own.chain(&disk).cloned().collect();
        all.retain(|m| m.changed > self.state.cleared);
        bookmarks::tidy(&mut all);
        if all == *before {
            return false;
        }
        if all == disk && self.saved.bookmarks == *before {
            // Nothing new to write.
            self.saved.bookmarks.clone_from(&all);
        }
        self.state.bookmarks = all;
        true
    }

    /// Forgets the bookmarks, the recent files and where the reader was in every file. Those
    /// that are open now are not noted until they are opened again.
    pub fn clear_history<'a>(&mut self, open: impl Iterator<Item = &'a str>) {
        self.unnoted.extend(open.map(file_key));
        let files = self.state.files.iter().map(|f| f.used);
        let marks = self.state.bookmarks.iter().map(|m| m.changed);
        let latest = files.chain(marks).max();
        self.state.cleared = seconds().max(latest.unwrap_or(0));
        self.state.files.clear();
        self.state.recent.clear();
        self.state.bookmarks.clear();
    }

    /// Saves changes, though not too often. Returns when to call again.
    pub fn save(&mut self) -> Option<Duration> {
        let writer = self.writer.as_ref()?;
        if self.state == self.saved {
            return None;
        }
        let since = self.sent.map_or(SAVE_EVERY, |t| t.elapsed());
        if let Some(wait) = SAVE_EVERY.checked_sub(since).filter(|w| !w.is_zero()) {
            return Some(wait);
        }
        self.saved = self.state.clone();
        self.sent = Some(Instant::now());
        let _ = writer.states.send(Some(Box::new(self.saved.clone())));
        None
    }

    /// Saves now, and waits until it is done.
    pub fn finish(&mut self) {
        let Some(Writer { states, done, .. }) = self.writer.take() else {
            return;
        };
        if self.state != self.saved {
            let _ = states.send(Some(Box::new(self.state.clone())));
        }
        drop(states);
        // Ends with an error when the thread has.
        let _ = done.recv_timeout(LAST_SAVE);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let name = format!("glimt-state-{}-{name}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join(FILE_NAME)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn stored(dir: &Dir) -> State {
        Files::one(&dir.0).read()
    }

    const STAMP: FileStamp = FileStamp {
        size: 105_394_060,
        modified: 1_766_170_000_123,
    };

    fn place(page: usize) -> Place {
        Place {
            page,
            offset: -12.25,
            fit: Fit::Free,
            zoom: 1.5,
        }
    }

    fn entry(path: &str, used: u64) -> Read {
        Read {
            key: file_key(path),
            version: file_version(path, STAMP),
            used,
            place: place(7),
        }
    }

    fn marked(page: usize, name: Option<&str>) -> Mark {
        Mark {
            key: file_key("/b.pdf"),
            page,
            changed: 10,
            name: name.map(str::to_owned),
        }
    }

    fn full() -> State {
        State {
            choices: Choices {
                language: Some(Language::English),
                theme: ThemePreference::Dark,
                pages: Some(PageMode::Sepia),
                share: true,
                still: true,
                zoom: StartZoom::Actual,
                start_panel: Some(false),
                ..Choices::default()
            },
            locks: Locks::default(),
            cleared: 5,
            panel: Some(Panel::Outline),
            panel_width: Some(300.0),
            window: Some(Window {
                position: Some(pos2(-1200.5, 30.0)),
                size: vec2(1100.0, 800.0),
                maximized: true,
            }),
            tabs: vec!["/a b/Årsrapport 50%.pdf".into(), "C:\\x\ny.pdf".into()],
            active: 1,
            restoring: true,
            files: vec![entry("/odd %0A\n name.pdf", 20), entry("/b.pdf", 10)],
            recent: vec!["/odd %0A\n name.pdf".into(), "/b.pdf".into()],
            bookmarks: vec![marked(3, Some("Pumpar 50 %")), marked(9, None)],
        }
    }

    #[test]
    fn everything_survives_a_round_trip() {
        assert_eq!(State::parse(&full().format()), full());
        assert_eq!(State::parse(&State::default().format()), State::default());
    }

    #[test]
    fn damage_costs_only_what_is_damaged() {
        let text = full().format();
        // Cut off anywhere, at worst inside a character.
        for end in 0..text.len() {
            State::parse(&String::from_utf8_lossy(&text.as_bytes()[..end]));
        }
        let state = State::parse(
            "glimt 9\n\0\u{1}\nwindow normal NaN 5\nwindow normal 1e30 10 1 1\nactive 99\n\
             read 1 2\nread 1 2 3 4 inf width 1\nread a b c d e f g\npages purple\n\
             file 1 2 3 4 5 width 1 /old.pdf\n\
             tab \ntab /ok.pdf\ntheme dark\nfuture thing\n",
        );
        let expected = State {
            choices: Choices {
                theme: ThemePreference::Dark,
                ..Choices::default()
            },
            tabs: vec!["/ok.pdf".into()],
            ..State::default()
        };
        assert_eq!(state, expected);
    }

    #[test]
    fn the_oldest_files_are_forgotten() {
        let mut store = Store::off();
        for i in 0..MAX_FILES + 5 {
            store.remember(&format!("/{i}.pdf"), STAMP, place(i));
        }
        store.remember("/100.pdf", STAMP, place(1));
        let files = &store.state.files;
        assert_eq!(files.len(), MAX_FILES);
        assert_eq!(
            (files[0].key, files[0].place.page),
            (file_key("/100.pdf"), 1)
        );
        assert!(store.find("/4.pdf").is_none() && store.find("/5.pdf").is_some());
        assert_eq!(State::parse(&store.state.format()).files, *files);
    }

    #[test]
    fn saved_in_one_step_and_read_back() {
        let dir = Dir::new("save");
        let mut store = Store::open_in(&dir.0, true);
        assert_eq!(store.state, State::default());
        store.state = full();
        assert_eq!(store.save(), None);
        store.state.active = 0;
        // Too soon: later, or when finishing.
        assert!(store.save().is_some());
        store.finish();
        let expected = State {
            active: 0,
            ..full()
        };
        assert_eq!(stored(&dir), expected);
        let names: Vec<_> = std::fs::read_dir(&dir.0).unwrap().collect();
        assert_eq!(names.len(), 1, "no temporary file left: {names:?}");
    }

    #[test]
    fn documents_are_not_mentioned_among_the_choices() {
        let (roaming, local) = (Dir::new("roaming"), Dir::new("local"));
        let files = Files::two(&roaming.0, &local.0);
        let history = local.0.join(HISTORY_NAME);
        let choices = || std::fs::read_to_string(roaming.file()).unwrap();
        // As left by a Glimt with one file.
        std::fs::create_dir_all(&roaming.0).unwrap();
        std::fs::write(roaming.file(), full().format()).unwrap();

        // Moved by starting Glimt, though nothing is changed.
        let mut store = Store::open_files(files.clone(), true, Locks::default());
        assert_eq!(store.state, full());
        store.finish();
        assert_eq!(choices(), "glimt 1\ntheme dark\npages sepia\nlanguage en\nshare-copied on\nmotion less\nstart-zoom actual\nstart-panel closed\n");
        assert!(!files.misplaced());
        assert_eq!(files.read(), full());

        // The older one is used again, and then this one.
        let mut older = State::default();
        older.recent.push("/older.pdf".into());
        older.files.push(entry("/older.pdf", 99));
        std::fs::write(roaming.file(), older.format()).unwrap();
        let mut store = Store::open_files(files.clone(), true, Locks::default());
        assert_eq!(store.state.tabs, full().tabs);
        assert_eq!(store.state.files.len(), 3);
        store.show_recent(false);
        store.finish();
        assert_eq!(choices(), "glimt 1\ntheme system\nrecent-list off\n");
        let text = std::fs::read_to_string(&history).unwrap();
        assert!(!text.contains("recent"), "{text}");
        assert!(files.read().recent.is_empty());
    }

    #[test]
    fn nothing_is_lost_when_the_history_cannot_be_written() {
        let (roaming, blocked) = (Dir::new("kept"), Dir::new("blocked"));
        std::fs::create_dir_all(&roaming.0).unwrap();
        std::fs::write(roaming.file(), full().format()).unwrap();
        std::fs::write(&blocked.0, "a file, not a folder").unwrap();
        let mut store =
            Store::open_files(Files::two(&roaming.0, &blocked.0), true, Locks::default());
        store.finish();
        let _ = std::fs::remove_file(&blocked.0);
        assert_eq!(stored(&roaming), full());
    }

    #[test]
    fn unusable_files_are_replaced() {
        let dir = Dir::new("damaged");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.file(), [0xFF, 0xFE, 0, 1, 2, b'\n', 0xC3]).unwrap();
        let mut store = Store::open_in(&dir.0, true);
        assert_eq!(store.state, State::default());
        store.state.choices.theme = ThemePreference::Light;
        store.finish();
        assert_eq!(stored(&dir).choices.theme, ThemePreference::Light);

        // A place that cannot be written to is no reason to stop.
        let mut store = Store::open_in(&dir.file().join("under-a-file"), true);
        store.state.choices.theme = ThemePreference::Dark;
        store.finish();
    }

    #[test]
    fn two_at_once_keep_each_others_files() {
        let dir = Dir::new("two");
        let mut first = Store::open_in(&dir.0, true);
        first.state = full();
        first.save();
        first.finish();
        let mut first = Store::open_in(&dir.0, true);
        let mut second = Store::open_in(&dir.0, false);
        assert!(second.state.tabs.is_empty(), "tabs belong to the first");
        second.state.choices.theme = ThemePreference::Light;
        second.remember("/second.pdf", STAMP, place(3));
        second.finish();
        let disk = stored(&dir);
        assert_eq!(disk.tabs, full().tabs);
        // What is chosen in any window is kept, and nothing else changes.
        let expected = Choices {
            theme: ThemePreference::Light,
            ..full().choices
        };
        assert_eq!(disk.choices, expected);

        first.remember("/first.pdf", STAMP, place(4));
        first.finish();
        let paths: Vec<_> = stored(&dir).files.into_iter().map(|f| f.key).collect();
        for path in ["/first.pdf", "/second.pdf", "/b.pdf"] {
            assert!(paths.contains(&file_key(path)), "{path}");
        }
    }

    #[test]
    fn a_choice_in_one_window_is_not_undone_by_another() {
        let dir = Dir::new("choices");
        let mut first = Store::open_in(&dir.0, true);
        first.state.choices.share = true;
        first.finish();
        let mut first = Store::open_in(&dir.0, true);
        let mut second = Store::open_in(&dir.0, false);
        second.state.choices.share = false;
        second.finish();
        // The first still has it on, but changes something else.
        assert!(first.state.choices.share);
        first.state.choices.still = true;
        first.finish();
        let choices = stored(&dir).choices;
        assert!(!choices.share && choices.still);
    }

    #[test]
    fn a_cleared_history_does_not_come_back() {
        let dir = Dir::new("cleared");
        let mut first = Store::open_in(&dir.0, true);
        first.remember("/old.pdf", STAMP, place(1));
        first.remember("/open.pdf", STAMP, place(1));
        first.finish();
        let mut first = Store::open_in(&dir.0, true);
        let mut second = Store::open_in(&dir.0, false);
        first.clear_history(["/open.pdf"].into_iter());
        // Still open: noted only when it is opened again.
        first.remember("/open.pdf", STAMP, place(2));
        first.finish();
        let disk = stored(&dir);
        assert!(disk.files.is_empty() && disk.recent.is_empty(), "{disk:?}");
        // The other window has it all in memory.
        assert_eq!(second.state.files.len(), 2);
        second.state.choices.still = true;
        second.finish();
        let disk = stored(&dir);
        assert!(disk.files.is_empty() && disk.recent.is_empty(), "{disk:?}");

        let mut third = Store::open_in(&dir.0, true);
        third.opened("/open.pdf");
        third.remember("/open.pdf", STAMP, place(3));
        third.finish();
        let disk = stored(&dir);
        assert_eq!((disk.files.len(), disk.recent.len()), (1, 1));
    }

    /// On Windows each file opened from its folder may start a Glimt.
    #[test]
    fn bookmarks_from_two_windows_are_all_kept() {
        let dir = Dir::new("bookmarks");
        let mut first = Store::open_in(&dir.0, true);
        first.bookmark("/a.pdf", 1, Some("ett".into()));
        first.finish();
        let mut first = Store::open_in(&dir.0, true);
        let mut second = Store::open_in(&dir.0, false);
        second.bookmark("/a.pdf", 2, Some(String::new()));
        second.bookmark("/a.pdf", 1, None);
        second.finish();
        // The first learns of it when it opens the file.
        assert_eq!(first.bookmarks("/a.pdf").len(), 1);
        first.opened("/a.pdf");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !first.poll() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let pages = |s: &Store| s.bookmarks("/a.pdf").into_keys().collect::<Vec<_>>();
        assert_eq!(pages(&first), [2]);
        assert_eq!(first.save(), None);
        assert_eq!(first.state, first.saved);
        first.bookmark("/a.pdf", 3, Some("tre".into()));
        first.finish();
        assert_eq!(pages(&Store::open_in(&dir.0, true)), [2, 3]);

        // Cleared in one window, they do not come back from another.
        let mut third = Store::open_in(&dir.0, true);
        let mut fourth = Store::open_in(&dir.0, false);
        third.clear_history(std::iter::empty());
        // This one is asked for afterwards.
        third.bookmark("/b.pdf", 5, Some(String::new()));
        third.finish();
        fourth.state.choices.still = true;
        fourth.finish();
        let after = Store::open_in(&dir.0, true);
        assert!(pages(&after).is_empty());
        assert_eq!(after.bookmark_count(), 1);
    }

    #[test]
    fn what_is_turned_off_is_not_kept() {
        let dir = Dir::new("locked");
        let mut store = Store::open_in(&dir.0, true);
        store.state = full();
        store.finish();
        let locks = Locks {
            print: false,
            share: true,
            recent: true,
            places: true,
            reopen: true,
            bookmarks: true,
        };
        // An organisation turns it off: what there was goes at once.
        let mut store = Store::open_files(Files::one(&dir.0), true, locks);
        let state = &store.state;
        assert!(!state.shares() && !state.keeps_recent());
        store.remember("/new.pdf", STAMP, place(1));
        store.finish();
        let disk = stored(&dir);
        assert!(disk.files.is_empty() && disk.recent.is_empty() && disk.tabs.is_empty());
        assert!(disk.bookmarks.is_empty());
        // The reader's own choices are there if it is allowed again.
        assert_eq!(disk.choices, full().choices);
    }

    #[test]
    fn sha256_as_published() {
        let hex = |d: [u8; 32]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let cases = [
            (
                &b""[..],
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
        ];
        for (data, expected) in cases {
            assert_eq!(hex(sha256(data)), expected);
        }
        let million = vec![b'a'; 1_000_000];
        assert_eq!(
            hex(sha256(&million)),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn read_files_are_not_named() {
        let mut store = Store::off();
        store.show_recent(false);
        store.remember("/hemlig/rapport.pdf", STAMP, place(3));
        let text = store.state.format();
        assert!(
            !text.contains("hemlig") && !text.contains("rapport"),
            "{text}"
        );
        assert!(!text.contains(&STAMP.size.to_string()), "{text}");
        let found = store.find("/hemlig/rapport.pdf").unwrap();
        assert_eq!(found.version, file_version("/hemlig/rapport.pdf", STAMP));
        let changed = FileStamp {
            modified: STAMP.modified + 1,
            ..STAMP
        };
        assert_ne!(found.version, file_version("/hemlig/rapport.pdf", changed));
        assert_eq!(State::parse(&text).files, store.state.files);
    }

    #[test]
    fn recent_files_can_be_turned_off() {
        let mut store = Store::off();
        for i in 0..MAX_RECENT + 3 {
            store.remember(&format!("/{i}.pdf"), STAMP, place(1));
        }
        store.remember("/2.pdf", STAMP, place(2));
        assert_eq!(store.state.recent.len(), MAX_RECENT);
        assert_eq!(store.state.recent[0], "/2.pdf");
        store.show_recent(false);
        store.remember("/new.pdf", STAMP, place(1));
        let state = State::parse(&store.state.format());
        assert!(state.recent.is_empty() && !state.choices.show_recent);
        // The places are still known.
        assert!(store.find("/new.pdf").is_some() && store.find("/2.pdf").is_some());
    }
}
