//! What Glimt remembers between runs, in one small text file (decision
//! D-019). Nothing else is written to disk.
//!
//! One setting per line, name first. Lines that make no sense are skipped, so
//! a damaged file costs at most what was damaged.

use crate::look::PageMode;
use crate::panel::Panel;
use crate::view::{Fit, Place};
use eframe::egui::{pos2, vec2, Pos2, ThemePreference, Vec2};
use glimt_core::FileStamp;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Files whose position is remembered. The oldest is forgotten first.
const MAX_FILES: usize = 200;
const MAX_TABS: usize = 100;
/// A larger file is not ours.
const MAX_BYTES: u64 = 1024 * 1024;
const FILE_NAME: &str = "glimt.conf";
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

/// A file that has been read, and where in it the reader was.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub path: String,
    pub stamp: FileStamp,
    /// Seconds since 1970.
    pub used: u64,
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub theme: ThemePreference,
    /// `None` follows the theme.
    pub pages: Option<PageMode>,
    pub panel: Option<Panel>,
    pub window: Option<Window>,
    pub tabs: Vec<String>,
    pub active: usize,
    /// The last run had not yet got through reopening its tabs.
    pub restoring: bool,
    /// The latest first.
    pub files: Vec<Read>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            pages: None,
            panel: None,
            window: None,
            tabs: Vec::new(),
            active: 0,
            restoring: false,
            files: Vec::new(),
        }
    }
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
/// The search panel is not remembered, since the search is not.
const PANELS: [(&str, Panel); 2] = [("pages", Panel::Pages), ("outline", Panel::Outline)];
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
                "theme" => state.theme = value(&THEMES, rest).unwrap_or(state.theme),
                "pages" => state.pages = value(&MODES, rest),
                "panel" => state.panel = value(&PANELS, rest),
                "window" => state.window = parse_window(rest).or(state.window),
                "restoring" => state.restoring = true,
                "active" => state.active = rest.parse().unwrap_or(0),
                "tab" if !rest.is_empty() && state.tabs.len() < MAX_TABS => {
                    state.tabs.push(unescape(rest));
                }
                "file" => state.files.extend(parse_file(rest)),
                _ => {}
            }
        }
        state.active = state.active.min(state.tabs.len().saturating_sub(1));
        state.tidy();
        state
    }

    fn format(&self) -> String {
        let mut out = String::from("glimt 1\n");
        // Writing to a string cannot fail.
        let _ = self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) -> std::fmt::Result {
        if let Some(name) = name(&THEMES, &self.theme) {
            writeln!(out, "theme {name}")?;
        }
        if let Some(name) = self.pages.and_then(|p| name(&MODES, &p)) {
            writeln!(out, "pages {name}")?;
        }
        if let Some(name) = self.panel.and_then(|p| name(&PANELS, &p)) {
            writeln!(out, "panel {name}")?;
        }
        if let Some(w) = self.window {
            let state = if w.maximized { "maximized" } else { "normal" };
            write!(out, "window {state} {} {}", w.size.x, w.size.y)?;
            if let Some(p) = w.position {
                write!(out, " {} {}", p.x, p.y)?;
            }
            writeln!(out)?;
        }
        if self.restoring {
            writeln!(out, "restoring")?;
        }
        writeln!(out, "active {}", self.active)?;
        for tab in &self.tabs {
            writeln!(out, "tab {}", escape(tab))?;
        }
        for f in &self.files {
            let (s, p) = (f.stamp, f.place);
            let fit = name(&FITS, &p.fit).unwrap_or("width");
            write!(out, "file {} {} {} ", s.size, s.modified, f.used)?;
            write!(out, "{} {:.2} {fit} {:.4} ", p.page, p.offset, p.zoom)?;
            writeln!(out, "{}", escape(&f.path))?;
        }
        Ok(())
    }

    /// One entry per file, the latest first, and not too many.
    fn tidy(&mut self) {
        self.files.sort_by_key(|f| std::cmp::Reverse(f.used));
        let mut seen = HashSet::new();
        self.files.retain(|f| seen.insert(f.path.clone()));
        self.files.truncate(MAX_FILES);
    }

    /// What to write when the file on disk says `disk`. Another Glimt may
    /// have written there (on Windows each opened file starts one). If `own`
    /// is false, only the files read here are added.
    fn merged(mut self, disk: Self, own: bool) -> Self {
        // Sorting is stable: at the same second, what is known here wins.
        self.files.extend(disk.files.iter().cloned());
        if !own {
            self = Self {
                files: self.files,
                ..disk
            };
        }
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
    let mut parts = text.splitn(8, ' ');
    let mut next = || parts.next();
    let stamp = FileStamp {
        size: next()?.parse().ok()?,
        modified: next()?.parse().ok()?,
    };
    let used = next()?.parse().ok()?;
    let place = Place {
        page: next()?.parse().ok()?,
        offset: next()?.parse().ok().filter(|v: &f64| v.is_finite())?,
        fit: value(&FITS, next()?)?,
        zoom: next()?.parse().ok().filter(|v: &f64| v.is_finite())?,
    };
    let path = unescape(next().filter(|p| !p.is_empty())?);
    Some(Read {
        path,
        stamp,
        used,
        place,
    })
}

/// Where the file is. `GLIMT_CONFIG_DIR` comes first, for tests.
fn directory() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    if let Some(dir) = var("GLIMT_CONFIG_DIR") {
        return Some(dir.into());
    }
    if cfg!(windows) {
        return Some(PathBuf::from(var("APPDATA")?).join("Glimt"));
    }
    let home = PathBuf::from(var("HOME")?);
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Glimt")
    } else {
        home.join(".config/glimt")
    })
}

fn read(path: &Path) -> State {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    let result = std::fs::File::open(path).and_then(|f| f.take(MAX_BYTES).read_to_end(&mut bytes));
    match result {
        Ok(_) => State::parse(&String::from_utf8_lossy(&bytes)),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("glimt: could not read {}: {e}", path.display());
            }
            State::default()
        }
    }
}

/// Replaces the file in one step: after a crash there is the old one or the
/// new one, never half of either.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!("{FILE_NAME}.{}.tmp", std::process::id()));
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

fn writer(path: &Path, own: bool, states: &Receiver<State>) {
    while let Ok(mut state) = states.recv() {
        // Only the latest matters.
        while let Ok(newer) = states.try_recv() {
            state = newer;
        }
        let text = state.merged(read(path), own).format();
        if let Err(e) = write(path, &text) {
            eprintln!("glimt: could not write {}: {e}", path.display());
        }
    }
}

/// The state in use, written by a thread of its own when it changes.
pub struct Store {
    pub state: State,
    saved: State,
    sent: Option<Instant>,
    /// `None` when nothing is to be written.
    writer: Option<(Sender<State>, Receiver<()>)>,
}

impl Store {
    /// Remembers nothing: for measurements and tests.
    pub fn off() -> Self {
        Self {
            state: State::default(),
            saved: State::default(),
            sent: None,
            writer: None,
        }
    }

    /// Reads the user's file.
    pub fn open() -> Self {
        match directory() {
            Some(dir) => Self::open_in(&dir, crate::external::first_instance()),
            None => {
                eprintln!("glimt: no place for settings");
                Self::off()
            }
        }
    }

    /// `own` is whether this is the only Glimt running, or else the first.
    /// Others do not take over its tabs.
    pub fn open_in(dir: &Path, own: bool) -> Self {
        let path = dir.join(FILE_NAME);
        let mut state = read(&path);
        if !own {
            state.tabs.clear();
            state.restoring = false;
        }
        let (send, receive) = channel();
        let (finished, done) = channel::<()>();
        let thread = std::thread::Builder::new().name("glimt-state".into());
        let spawned = thread.spawn(move || {
            writer(&path, own, &receive);
            drop(finished);
        });
        if let Err(e) = &spawned {
            eprintln!("glimt: settings will not be saved: {e}");
        }
        Self {
            saved: state.clone(),
            state,
            sent: None,
            writer: spawned.is_ok().then_some((send, done)),
        }
    }

    /// Notes where the reader is in a file.
    pub fn remember(&mut self, path: &str, stamp: FileStamp, place: Place) {
        let files = &mut self.state.files;
        if let Some(first) = files.first() {
            if first.path == path && first.stamp == stamp && first.place == place {
                return;
            }
        }
        files.retain(|f| f.path != path);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let used = now.map_or(0, |t| t.as_secs());
        // Stays first even if the clock was set back.
        let used = used.max(files.first().map_or(0, |f| f.used));
        files.insert(
            0,
            Read {
                path: path.to_owned(),
                stamp,
                used,
                place,
            },
        );
        files.truncate(MAX_FILES);
    }

    /// What is known about a file.
    pub fn find(&self, path: &str) -> Option<&Read> {
        self.state.files.iter().find(|f| f.path == path)
    }

    /// Saves changes, though not too often. Returns when to call again.
    pub fn save(&mut self) -> Option<Duration> {
        let (writer, _) = self.writer.as_ref()?;
        if self.state == self.saved {
            return None;
        }
        let since = self.sent.map_or(SAVE_EVERY, |t| t.elapsed());
        if let Some(wait) = SAVE_EVERY.checked_sub(since).filter(|w| !w.is_zero()) {
            return Some(wait);
        }
        self.saved = self.state.clone();
        self.sent = Some(Instant::now());
        let _ = writer.send(self.saved.clone());
        None
    }

    /// Saves now, and waits until it is done.
    pub fn finish(&mut self) {
        let Some((writer, done)) = self.writer.take() else {
            return;
        };
        if self.state != self.saved {
            let _ = writer.send(self.state.clone());
        }
        drop(writer);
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
            path: path.into(),
            stamp: STAMP,
            used,
            place: place(7),
        }
    }

    fn full() -> State {
        State {
            theme: ThemePreference::Dark,
            pages: Some(PageMode::Sepia),
            panel: Some(Panel::Outline),
            window: Some(Window {
                position: Some(pos2(-1200.5, 30.0)),
                size: vec2(1100.0, 800.0),
                maximized: true,
            }),
            tabs: vec!["/a b/Årsrapport 50%.pdf".into(), "C:\\x\ny.pdf".into()],
            active: 1,
            restoring: true,
            files: vec![entry("/odd %0A\n name.pdf", 20), entry("/b.pdf", 10)],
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
             file 1 2\nfile 1 2 3 4 inf width 1 /x\nfile a b c d e f g h\npages purple\n\
             tab \ntab /ok.pdf\ntheme dark\nfuture thing\n",
        );
        let expected = State {
            theme: ThemePreference::Dark,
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
        assert_eq!((&*files[0].path, files[0].place.page), ("/100.pdf", 1));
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
        assert_eq!(read(&dir.file()), expected);
        let names: Vec<_> = std::fs::read_dir(&dir.0).unwrap().collect();
        assert_eq!(names.len(), 1, "no temporary file left: {names:?}");
    }

    #[test]
    fn unusable_files_are_replaced() {
        let dir = Dir::new("damaged");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.file(), [0xFF, 0xFE, 0, 1, 2, b'\n', 0xC3]).unwrap();
        let mut store = Store::open_in(&dir.0, true);
        assert_eq!(store.state, State::default());
        store.state.theme = ThemePreference::Light;
        store.finish();
        assert_eq!(read(&dir.file()).theme, ThemePreference::Light);

        // A place that cannot be written to is no reason to stop.
        let mut store = Store::open_in(&dir.file().join("under-a-file"), true);
        store.state.theme = ThemePreference::Dark;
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
        second.state.theme = ThemePreference::Light;
        second.remember("/second.pdf", STAMP, place(3));
        second.finish();
        let disk = read(&dir.file());
        assert_eq!((disk.tabs, disk.theme), (full().tabs, full().theme));

        first.remember("/first.pdf", STAMP, place(4));
        first.finish();
        let paths: Vec<_> = read(&dir.file())
            .files
            .into_iter()
            .map(|f| f.path)
            .collect();
        for path in ["/first.pdf", "/second.pdf", "/b.pdf"] {
            assert!(paths.iter().any(|p| p == path), "{path} in {paths:?}");
        }
    }
}
