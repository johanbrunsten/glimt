//! The eframe application: receives files from every source, opens them in
//! the background and shows the document with its toolbar.

use crate::bookmarks;
use crate::clipboard::Clipboard;
use crate::commands::{self, Command, Item, Status};
use crate::context::{Choice, Context};
use crate::dialog::FileDialog;
use crate::document::Document;
use crate::drops::Incoming;
use crate::external::{self, Address};
use crate::icons::{self, Icon};
use crate::look::{Look, PageMode};
use crate::measure::{self, OpenSeries, ScrollTest, TabTest};
use crate::panel::{self, Panel};
use crate::print::{self, Job, Phase};
use crate::search::{Action, Pick, Scope};
use crate::search_all::{self, Place, SearchAll};
use crate::settings::{Act, Settings};
use crate::state::{Store, Window};
use crate::tabs::{self, TabAction, Tabs};
use crate::view::{Fit, View, ACTUAL_SIZE};
use crate::{fonts, language, strings, theme};
use eframe::egui::{
    self, Align, FontFamily, FontId, Key, KeyboardShortcut, Layout, Modifiers, RichText, Sense,
    Stroke, StrokeKind, ThemePreference, ViewportCommand,
};
use glimt_core::EngineError;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Escape);
/// The row with the tabs, above the pages.
const BAR: f32 = 48.0;
/// Always free in that row to move the window by, where it is the title bar.
const GRIP: f32 = 56.0;
/// Around the controls that float over the pages.
const FLOAT: f32 = 12.0;
/// Opening usually finishes sooner than this; saying "Öppnar…" would flicker.
const OPENING_NOTICE_DELAY: Duration = Duration::from_millis(250);
/// If Glimt crashes sooner than this after reopening its tabs, it does not
/// reopen them by itself the next time.
const RESTORE_TRIAL: Duration = Duration::from_secs(10);
/// Files offered when none is open.
const RECENT: usize = crate::state::MAX_RECENT;
/// Frames to wait in `--measure-open` so that startup work is not measured.
const MEASURE_WARMUP_FRAMES: u64 = 10;

/// Launch options decided in `main`.
pub struct LaunchOptions {
    pub started: Instant,
    pub exit_after_first_frame: bool,
    /// Close after this long (smoke tests of file-open paths).
    pub smoke_duration: Option<Duration>,
    /// Save the window's content here before closing a smoke test.
    pub smoke_screenshot: Option<PathBuf>,
    /// Search for this in the first document (smoke tests).
    pub smoke_search: Option<String>,
    /// It is to search all tabs.
    pub smoke_search_all: bool,
    /// Paste, write that to stdout, then copy this (smoke tests).
    pub smoke_clipboard: Option<String>,
    /// Open the file this many times, report timings and close.
    pub measure_open: Option<u32>,
    /// Scroll, zoom and jump in the file, report and close.
    pub measure_scroll: bool,
    /// Go round the tabs, report and close.
    pub measure_tabs: bool,
    /// Show this panel from the start (smoke tests).
    pub smoke_panel: Option<String>,
    /// Look as on Windows and click there, or press a key through the
    /// system's menu (smoke tests).
    pub smoke_menu: Option<String>,
    /// Drop this file as a mail program would (smoke tests, macOS).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub smoke_drop: Option<PathBuf>,
    /// Print to this PDF file, or open the dialog if it is "dialog" (smoke
    /// tests).
    pub smoke_print: Option<PathBuf>,
    /// Use this theme or page mode (smoke tests).
    pub smoke_look: Option<String>,
    pub files: Vec<PathBuf>,
}

/// An open that failed, shown until dismissed.
struct OpenError {
    title: String,
    message: String,
}

impl OpenError {
    fn new(file: &str, message: &str) -> Self {
        Self {
            title: strings::open_failed_title(file),
            message: message.into(),
        }
    }
}

/// A file waiting to be opened.
struct Waiting {
    file: Incoming,
    /// Its number among the tabs of the last session, if it comes from there.
    slot: Option<usize>,
    /// Whether to switch to it.
    show: bool,
}

/// The row at the top of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TopRow {
    pub height: f32,
    /// Where the system's window buttons end, if they are in the row. Then
    /// the row is also what the window is moved by.
    pub buttons: Option<f32>,
    /// Whether the row goes on above the side panel, with the button for it.
    pub over_panel: bool,
}

impl TopRow {
    pub const PLAIN: Self = Self {
        height: BAR,
        buttons: None,
        over_panel: false,
    };
}

/// A link out of the document that the reader clicked.
enum Leaving {
    Ask(Address),
    /// Of a kind that is never opened.
    Blocked(String),
    Failed(Address),
}

pub struct GlimtApp {
    opts: LaunchOptions,
    frames: u64,
    dialog: FileDialog,
    clipboard: Clipboard,
    tabs: Tabs,
    /// The document being opened. The current one stays visible until it is
    /// ready.
    opening: Option<Document>,
    /// Files to open after that, one at a time.
    queue: VecDeque<Waiting>,
    /// Whether the document being opened is to be shown.
    opening_shown: bool,
    /// Files from the last session that could not be opened.
    lost: Vec<String>,
    /// When the tabs of the last session were open again.
    restored: Option<Instant>,
    /// Tabs not reopened, because Glimt crashed the last time it tried.
    held_back: Vec<String>,
    look: Look,
    store: Store,
    search_all: SearchAll,
    /// The side panel, if it is shown.
    panel: Option<Panel>,
    /// What the panel showed before the search.
    before_search: Option<Panel>,
    /// What the side panel shows while it goes away.
    last_panel: Panel,
    /// The right edge of the side panel, once it is all there.
    panel_edge: Option<f32>,
    /// The right edge of what shows of it.
    panel_right: f32,
    /// The page last followed in the thumbnails, and of which document.
    followed: Option<(u64, usize)>,
    leaving: Option<Leaving>,
    /// The list of shortcuts is shown.
    help: bool,
    settings: Option<Settings>,
    printing: Option<Arc<Job>>,
    /// The window is to close when that is done.
    closing: bool,
    /// The system asks for less motion.
    system_still: bool,
    error: Option<OpenError>,
    /// The frame that first painted a new document, until its time is logged.
    painted_in_frame: Option<u64>,
    series: Option<OpenSeries>,
    scroll_test: Option<ScrollTest>,
    tab_test: Option<TabTest>,
    /// The page number being typed.
    page_input: Option<String>,
    focus_page_input: bool,
    /// Every file received, for smoke tests.
    received: Vec<String>,
    /// As on Windows 11: no menu bar, but a button for the menu.
    fluent: bool,
    top: TopRow,
    /// The colour the title bar was given.
    #[cfg(windows)]
    title_fill: Option<egui::Color32>,
    /// The list of all documents was open in the last frame.
    listing: bool,
    /// The menu of a right click on the pages.
    context: Option<Context>,
    /// A smoke test has pressed or dropped what it was to.
    rehearsed: bool,
    /// Keys to pretend were pressed, from a menu to a text field.
    inject: Vec<egui::Event>,
}

impl GlimtApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mut opts: LaunchOptions,
        mut store: Store,
    ) -> Self {
        // eframe calls this once the window and the wgpu device exist.
        crate::phase("window_and_gpu_ready");
        cc.egui_ctx.set_fonts(fonts::definitions());
        theme::install(&cc.egui_ctx);
        match opts.smoke_look.as_deref() {
            Some("light") => store.state.choices.theme = ThemePreference::Light,
            Some("dark") => store.state.choices.theme = ThemePreference::Dark,
            Some("sepia") => store.state.choices.pages = Some(PageMode::Sepia),
            Some("inverted") => store.state.choices.pages = Some(PageMode::Inverted),
            _ => {}
        }
        cc.egui_ctx.set_theme(store.state.choices.theme);
        let system_still = external::reduced_motion();
        set_motion(&cc.egui_ctx, system_still || store.state.choices.still);
        // Cmd/Ctrl and +/- zoom the document, not the interface.
        cc.egui_ctx
            .options_mut(|options| options.zoom_with_keyboard = false);
        #[cfg(target_os = "macos")]
        crate::macos_open::set_repaint_context(cc.egui_ctx.clone());
        crate::drops::set_context(cc.egui_ctx.clone());

        if let Some(rs) = &cc.wgpu_render_state {
            let info = rs.adapter.get_info();
            eprintln!(
                "glimt: adapter selected: {} ({:?}, {:?})",
                info.name, info.backend, info.device_type
            );
        }
        let files = std::mem::take(&mut opts.files);
        let mut app = Self {
            frames: 0,
            dialog: FileDialog::default(),
            clipboard: Clipboard::open(),
            tabs: Tabs::default(),
            opening: None,
            queue: VecDeque::new(),
            opening_shown: true,
            lost: Vec::new(),
            restored: None,
            held_back: Vec::new(),
            look: Look::new(cc.wgpu_render_state.as_ref()),
            panel: match store.state.choices.start_panel {
                None => store.state.panel,
                Some(true) => store.state.panel.or(Some(Panel::Pages)),
                Some(false) => None,
            },
            store,
            before_search: None,
            last_panel: Panel::Pages,
            panel_edge: None,
            panel_right: 0.0,
            followed: None,
            search_all: SearchAll::default(),
            leaving: None,
            help: opts.smoke_panel.as_deref() == Some("help"),
            settings: opts
                .smoke_panel
                .as_deref()
                .and_then(|p| p.strip_prefix("settings-"))
                .map(Settings::at),
            printing: None,
            closing: false,
            system_still,
            error: None,
            painted_in_frame: None,
            series: None,
            scroll_test: opts.measure_scroll.then(ScrollTest::default),
            tab_test: opts.measure_tabs.then(TabTest::default),
            page_input: None,
            focus_page_input: false,
            received: Vec::new(),
            top: TopRow::PLAIN,
            #[cfg(windows)]
            title_fill: None,
            listing: false,
            context: None,
            rehearsed: false,
            fluent: cfg!(not(target_os = "macos"))
                || opts
                    .smoke_menu
                    .as_deref()
                    .is_some_and(|m| m == "more" || m == "look" || m.starts_with("click:")),
            inject: Vec::new(),
            opts,
        };
        match (app.opts.measure_open, files.first()) {
            (Some(runs), Some(file)) => app.series = Some(OpenSeries::new(file.clone(), runs)),
            _ => {
                app.restore(files.is_empty());
                let files = files.into_iter().map(Incoming::File).collect();
                app.receive(files, &cc.egui_ctx);
            }
        }
        crate::phase("app_created");
        app
    }

    /// Lines up the tabs of the last session, the active one first. With
    /// `show` it is also shown.
    fn restore(&mut self, show: bool) {
        let state = &mut self.store.state;
        if std::mem::replace(&mut state.restoring, false) {
            self.held_back = std::mem::take(&mut state.tabs);
        } else {
            let (tabs, active) = (state.tabs.clone(), state.active);
            self.reopen(&tabs, active, show);
        }
    }

    fn reopen(&mut self, tabs: &[String], active: usize, show: bool) {
        let waiting = |(slot, path): (usize, &String)| Waiting {
            file: Incoming::File(path.into()),
            slot: Some(slot),
            show: show && slot == active,
        };
        self.queue.extend(tabs.iter().enumerate().map(waiting));
        self.queue
            .make_contiguous()
            .sort_by_key(|w| w.slot.is_some_and(|s| s != active));
        self.store.state.restoring = !tabs.is_empty();
        self.store.save();
    }

    /// Whether tabs of the last session remain to be opened.
    fn is_restoring(&self) -> bool {
        self.queue.iter().any(|w| w.slot.is_some())
            || self.opening.as_ref().is_some_and(|d| d.slot.is_some())
    }

    /// Opens `files` in tabs, in order and before any from the last session.
    fn receive(&mut self, files: Vec<Incoming>, ctx: &egui::Context) {
        let first = self.queue.iter().take_while(|w| w.slot.is_none()).count();
        for (at, file) in (first..).zip(files) {
            let file = match file {
                Incoming::File(path) => {
                    self.received
                        .push(format!("received_file={}", path.display()));
                    // Only makes it absolute, without touching the file.
                    Incoming::File(std::path::absolute(&path).unwrap_or(path))
                }
                Incoming::Attachment { name, contents } => {
                    let size = contents.as_ref().map_or(0, Vec::len);
                    self.received
                        .push(format!("received_attachment={name} bytes={size}"));
                    Incoming::Attachment { name, contents }
                }
            };
            let waiting = Waiting {
                file,
                slot: None,
                show: true,
            };
            self.queue.insert(at, waiting);
        }
        self.open_next(ctx);
    }

    /// Starts opening the next file, unless something is in the way.
    fn open_next(&mut self, ctx: &egui::Context) {
        while self.opening.is_none() && self.error.is_none() {
            let Some(next) = self.queue.pop_front() else {
                break;
            };
            let open = match &next.file {
                Incoming::File(path) => self.tabs.position(path),
                Incoming::Attachment { .. } => None,
            };
            match open {
                Some(number) if next.show => self.tab_action(TabAction::Select(number), ctx),
                Some(_) => {}
                None => {
                    self.open(next.file, ctx);
                    self.opening_shown = next.show;
                    if let Some(doc) = &mut self.opening {
                        doc.slot = next.slot;
                    }
                }
            }
        }
        if !self.lost.is_empty() && self.error.is_none() && !self.is_restoring() {
            self.error = Some(OpenError {
                title: strings::LOST_TITLE.into(),
                message: strings::lost_files(&std::mem::take(&mut self.lost)),
            });
        }
    }

    fn tab_action(&mut self, action: TabAction, ctx: &egui::Context) {
        match action {
            TabAction::Select(number) => self.tabs.select(number),
            TabAction::Close(number) => self.tabs.close(number),
            TabAction::Move(from, to) => return self.tabs.shift(from, to),
        }
        self.tab_changed(ctx);
    }

    /// Adapts the window to the tab that is now shown.
    fn tab_changed(&mut self, ctx: &egui::Context) {
        let title = match self.tabs.current() {
            Some(doc) => strings::window_title(&doc.name),
            None => strings::APP_NAME.into(),
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
        self.page_input = None;
        self.context = None;
        self.painted_in_frame = None;
        self.sync_search();
        if let Some(doc) = self.tabs.current_mut() {
            // The search panel is shared, the searches are not.
            if self.panel == Some(Panel::Search) && !doc.search.open {
                doc.open_search();
                doc.search.focus = false;
            }
        }
        ctx.request_repaint();
    }

    /// Shows a panel, or none. The search ends when its panel is closed, but
    /// not when another one is chosen.
    fn set_panel(&mut self, panel: Option<Panel>) {
        if panel == Some(Panel::Search) {
            if self.panel != panel {
                self.before_search = self.panel;
            }
        } else if panel.is_none() && self.panel == Some(Panel::Search) {
            for doc in self.tabs.iter_mut().filter(|d| d.search.open) {
                doc.search_action(Action::Close);
            }
        }
        self.panel = panel;
        self.followed = None;
        let all = self.searches_all();
        if let (Some(Panel::Search), Some(doc)) = (panel, self.tabs.current_mut()) {
            if !doc.search.open {
                if self.search_all.on {
                    // It may have been opened after the last search.
                    doc.search.input.clone_from(&self.search_all.input);
                    doc.search.whole_words = self.search_all.whole_words;
                }
                doc.search.pick = if all { Pick::FirstExact } else { Pick::First };
            }
            doc.open_search();
        }
        self.sync_search();
    }

    /// Whether the search is of all tabs. One tab is searched by itself.
    fn searches_all(&self) -> bool {
        self.search_all.on && self.tabs.len() > 1
    }

    /// Lets every tab search for the same. Tabs may have been added since the
    /// query was typed.
    fn sync_search(&mut self) {
        let open = self.panel == Some(Panel::Search) || self.tabs.iter().any(|d| d.search.open);
        if !open || !self.searches_all() {
            return;
        }
        let SearchAll {
            input, whole_words, ..
        } = &self.search_all;
        for doc in self.tabs.iter_mut() {
            let search = &mut doc.search;
            if search.open && search.input == *input && search.whole_words == *whole_words {
                continue;
            }
            search.open = true;
            search.input.clone_from(input);
            search.whole_words = *whole_words;
            search.pick = Pick::None;
            doc.search_action(Action::Changed);
        }
    }

    fn search_panel(&mut self, ui: &mut egui::Ui) {
        let all = self.searches_all();
        let scope = (self.tabs.len() > 1).then(|| Scope {
            all,
            any: if all {
                self.tabs.iter().any(|d| d.search.counts().sum() > 0)
            } else {
                let doc = self.tabs.current();
                doc.is_some_and(|d| d.search.counts().sum() > 0)
            },
        });
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        let pages = doc.page_count();
        let mut action = doc.search.head(ui, scope);
        let ctx = ui.ctx().clone();
        if all {
            if let Some(place) = self.search_all.panel(ui, &mut self.tabs) {
                self.go_to_hit(place, true, &ctx);
                return;
            }
        } else if let Some(a) = doc.search.rest(ui, pages) {
            action = Some(a);
        }
        if let Some(action) = action {
            self.search_action(action, &ctx);
        }
    }

    fn search_action(&mut self, action: Action, ctx: &egui::Context) {
        let all = self.searches_all();
        match action {
            Action::Everywhere(on) => {
                self.search_all.on = on;
                let active = self.tabs.active();
                if let (true, Some(doc)) = (on, self.tabs.current()) {
                    let search = &doc.search;
                    self.search_all.set(&search.input, search.whole_words);
                    self.sync_search();
                } else {
                    for (n, doc) in self.tabs.iter_mut().enumerate() {
                        doc.search.pick = Pick::First;
                        if n != active && doc.search.open {
                            doc.search_action(Action::Close);
                        }
                    }
                }
                if let Some(doc) = self.tabs.current_mut() {
                    doc.search.focus = true;
                }
                ctx.request_repaint();
            }
            Action::Next | Action::Previous if all => {
                let counts = search_all::counts(&self.tabs);
                let chosen = self.tabs.current().and_then(|d| d.search.chosen());
                let forward = action == Action::Next;
                let to = search_all::step(&counts, self.tabs.active(), chosen, forward);
                if let Some(place) = to {
                    self.go_to_hit(place, false, ctx);
                }
            }
            _ => {
                let Some(doc) = self.tabs.current_mut() else {
                    return;
                };
                if action == Action::Changed {
                    doc.search.pick = if all { Pick::FirstExact } else { Pick::First };
                    // Also while there is only one tab.
                    if self.search_all.on {
                        let search = &doc.search;
                        self.search_all.set(&search.input, search.whole_words);
                    }
                }
                doc.search_action(action);
                self.sync_search();
            }
        }
    }

    /// Shows a match in any tab.
    fn go_to_hit(&mut self, place: Place, clicked: bool, ctx: &egui::Context) {
        if place.tab != self.tabs.active() {
            self.tabs.select(place.tab);
            self.tab_changed(ctx);
        }
        if let Some(doc) = self.tabs.current_mut() {
            if clicked {
                doc.search.choose_clicked(place.number);
            } else {
                doc.search.choose(place.number);
            }
        }
        ctx.request_repaint();
    }

    fn toggle_panel(&mut self) {
        let panel = match self.panel {
            Some(_) => None,
            None => Some(Panel::Pages),
        };
        self.set_panel(panel);
    }

    /// Ends the search. Its panel gives way to the one before.
    fn close_search(&mut self) {
        if self.panel == Some(Panel::Search) {
            self.set_panel(None);
            self.panel = self.before_search.take();
        } else {
            let (all, active) = (self.searches_all(), self.tabs.active());
            for (n, doc) in self.tabs.iter_mut().enumerate() {
                if doc.search.open && (all || n == active) {
                    doc.search_action(Action::Close);
                }
            }
        }
    }

    fn open(&mut self, file: Incoming, ctx: &egui::Context) {
        self.error = None;
        let (name, opened) = match file {
            Incoming::File(path) => {
                let opened = Document::open(path.clone(), ctx).map(|mut doc| {
                    if let Some(path) = path.to_str() {
                        self.store.opened(path);
                    }
                    let known = path.to_str().and_then(|p| self.store.find(p));
                    doc.start_zoom = self.store.state.choices.zoom;
                    doc.resume = known.map(|k| (k.version, k.place));
                    if let Some(path) = saved_path(&doc) {
                        doc.marks = self.store.bookmarks(path);
                    }
                    doc
                });
                (path.to_string_lossy().into_owned(), opened)
            }
            Incoming::Attachment { name, contents } => match contents {
                Ok(contents) => {
                    let opened = Document::open_attachment(&name, contents, ctx).map(|mut doc| {
                        doc.start_zoom = self.store.state.choices.zoom;
                        doc
                    });
                    (name, opened)
                }
                Err(e) => {
                    eprintln!("glimt: attachment not received: {e}");
                    self.error = Some(OpenError::new(&name, &strings::ATTACHMENT_FAILED));
                    return;
                }
            },
        };
        match opened {
            Ok(doc) => {
                self.opening = Some(doc);
                self.opening_shown = true;
            }
            Err(e) => {
                eprintln!("glimt: could not start document thread: {e}");
                let message = strings::open_error(&EngineError::Panicked(String::new()));
                self.error = Some(OpenError::new(&name, message));
            }
        }
    }

    fn collect_files(&mut self, ctx: &egui::Context) {
        let mut files = crate::drops::take();
        #[cfg(target_os = "macos")]
        files.extend(
            crate::macos_open::take_pending()
                .into_iter()
                .map(Incoming::File),
        );
        files.extend(self.dialog.take_result().map(Incoming::File));
        ctx.input(|i| {
            files.extend(
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Incoming::File),
            );
        });
        self.receive(files, ctx);
    }

    fn poll_documents(&mut self, ctx: &egui::Context) {
        for doc in self.tabs.iter_mut() {
            // A terminal failure only happens while opening.
            let _ = doc.poll(ctx);
        }
        self.open_next(ctx);
        let Some(mut doc) = self.opening.take() else {
            return;
        };
        match doc.poll(ctx) {
            Err(error) => {
                eprintln!("glimt: {}: {error}", doc.path.display());
                println!("open_error={error}");
                if doc.slot.is_some() {
                    self.lost.push(doc.path.to_string_lossy().into_owned());
                    ctx.request_repaint();
                } else {
                    self.error = Some(OpenError::new(&doc.name, strings::open_error(&error)));
                }
                if self.series.take().is_some() {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Ok(()) => self.opening = Some(doc),
        }
    }

    /// `ui` for frame N+1 starts after frame N was submitted to the GPU, so
    /// the start of the next frame marks "on screen" (modulo the compositor).
    fn timing(&mut self, ctx: &egui::Context) {
        self.frames += 1;
        if self.frames == 1 {
            ctx.request_repaint();
        } else if self.frames == 2 {
            let t = self.opts.started.elapsed();
            println!("first_frame_ms={:.1}", t.as_secs_f64() * 1e3);
            if self.opts.exit_after_first_frame {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }

        if self.painted_in_frame.is_some_and(|n| n < self.frames) {
            self.painted_in_frame = None;
            if let Some(doc) = self.tabs.current() {
                let shown = doc.requested.elapsed();
                measure::log_first_page(shown, &doc.timing, doc.page_count());
                if let Some(series) = &mut self.series {
                    if series.record(shown) {
                        let path = series.path.clone();
                        self.tabs.clear();
                        self.open(Incoming::File(path), ctx);
                    } else {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
            }
        }
        if let Some(series) = &self.series {
            if self.frames < MEASURE_WARMUP_FRAMES {
                ctx.request_repaint();
            } else if self.frames == MEASURE_WARMUP_FRAMES {
                let path = series.path.clone();
                self.open(Incoming::File(path), ctx);
            }
        }

        if let Some(limit) = self.opts.smoke_duration {
            let elapsed = self.opts.started.elapsed();
            if elapsed >= limit {
                self.opts.smoke_duration = None;
                for f in &self.received {
                    println!("{f}");
                }
                if self.opts.smoke_menu.is_some() {
                    println!("menu_open={}", egui::Popup::is_any_open(ctx));
                    let size = ctx.content_rect().size();
                    println!("panel={:?} top={:?} size={size:?}", self.panel, self.top);
                    #[cfg(target_os = "macos")]
                    for menu in crate::macos_open::menu_titles() {
                        println!("menu_bar={menu}");
                    }
                }
                match self.opts.smoke_screenshot.take() {
                    Some(path) => measure::screenshot_and_close(ctx, path),
                    None => ctx.send_viewport_cmd(ViewportCommand::Close),
                }
            } else {
                ctx.request_repaint_after(limit - elapsed);
            }
        }
    }

    /// Presses what a smoke test asks for, once the window has settled.
    fn smoke_input(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        const SETTLED: u64 = 40;
        let menu = self.opts.smoke_menu.is_some();
        let print = self.opts.smoke_print.is_some();
        if self.rehearsed || !(menu || print || self.opts.smoke_drop.is_some()) {
            return;
        }
        // A slow computer does not get that far in time.
        let half = self.opts.smoke_duration.map(|limit| limit / 2);
        let late = half.is_some_and(|half| self.opts.started.elapsed() >= half);
        let opening = self.opening.is_some() || !self.queue.is_empty();
        if (self.frames < SETTLED || opening) && !late {
            ctx.request_repaint();
            return;
        }
        self.rehearsed = true;
        if let Some(file) = self.opts.smoke_print.clone() {
            let output = (file != Path::new("dialog")).then_some(file);
            self.print(output, ctx, frame);
            println!("print_started={}", self.printing.is_some());
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(file) = &self.opts.smoke_drop {
                if let Err(e) = crate::macos_open::rehearse_drop(file) {
                    eprintln!("glimt: rehearsed drop: {e}");
                }
            }
        }
        let Some(what) = self.opts.smoke_menu.as_deref() else {
            return;
        };
        #[cfg(target_os = "macos")]
        if let Some(key) = what.strip_prefix("key:").and_then(|k| k.chars().next()) {
            crate::macos_open::press_key(key);
        }
        #[cfg(target_os = "macos")]
        if let Some((x, y)) = what
            .strip_prefix("mouse:")
            .and_then(|at| at.split_once(','))
        {
            if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
                crate::macos_open::click(x, y);
            }
        }
        if what == "fullscreen" {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
        }
        // On selected text, or on what is there.
        let selected = what.strip_prefix("selected:");
        if let (Some(_), Some(doc)) = (selected, self.tabs.current_mut()) {
            doc.select_all();
        }
        let (what, clicked) = match selected.or(what.strip_prefix("right:")) {
            Some(at) => (format!("click:{at}"), egui::PointerButton::Secondary),
            None => (what.to_owned(), egui::PointerButton::Primary),
        };
        let what = what.as_str();
        let at = what
            .strip_prefix("click:")
            .and_then(|at| at.split_once(','))
            .and_then(|(x, y)| Some(egui::pos2(x.parse().ok()?, y.parse().ok()?)));
        // Buttons at the right end of the bar, counted from the right.
        let button = |number: f32| {
            let right = ctx.content_rect().max.x - FLOAT - icons::BUTTON / 2.0;
            let x = right - number * (icons::BUTTON + 6.0);
            egui::pos2(x, self.top.height / 2.0)
        };
        let named = match what {
            "more" => Some(button(0.0)),
            "look" => Some(button(1.0)),
            _ => None,
        };
        if let Some(pos) = at.or(named) {
            println!("click={pos:?} window={:?}", ctx.content_rect().size());
            // A window at rest would not notice it.
            ctx.request_repaint();
            self.inject.push(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                self.inject.push(egui::Event::PointerButton {
                    pos,
                    button: clicked,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
        }
    }

    /// What is possible now, for the menus and the shortcuts.
    fn status(&self, modal_open: bool, typing: bool) -> Status {
        let doc = self.tabs.current();
        let state = &self.store.state;
        let mut status = Status::default();
        for command in commands::ALL {
            let enabled = match command {
                Command::Copy | Command::SelectAll if typing => true,
                _ if modal_open => false,
                Command::Copy => doc.is_some_and(|d| d.selection.is_some()),
                Command::NextHit | Command::PreviousHit => doc.is_some_and(|d| d.search.open),
                Command::NextTab | Command::PreviousTab => self.tabs.len() > 1,
                Command::SelectAll
                | Command::Search
                | Command::Panel
                | Command::ZoomIn
                | Command::ZoomOut
                | Command::ActualSize
                | Command::FitWidth
                | Command::FitPage
                | Command::GoToPage
                | Command::Bookmark => doc.is_some(),
                Command::Print => self.printing.is_none() && doc.is_some_and(|d| d.view.is_some()),
                Command::ShowRecent => !state.locks.recent,
                _ => true,
            };
            let fit = doc.and_then(|d| d.view.as_ref()).map(|v| v.fit());
            let checked = match command {
                Command::Panel => self.panel.is_some() && doc.is_some(),
                Command::FitWidth => fit == Some(Fit::Width),
                Command::FitPage => fit == Some(Fit::Page),
                Command::PagesAuto => state.choices.pages.is_none(),
                Command::PagesNormal => state.choices.pages == Some(PageMode::Normal),
                Command::PagesInverted => state.choices.pages == Some(PageMode::Inverted),
                Command::PagesSepia => state.choices.pages == Some(PageMode::Sepia),
                Command::ThemeSystem => state.choices.theme == ThemePreference::System,
                Command::ThemeLight => state.choices.theme == ThemePreference::Light,
                Command::ThemeDark => state.choices.theme == ThemePreference::Dark,
                Command::ShowRecent => state.keeps_recent(),
                Command::Bookmark => doc.is_some_and(|d| {
                    let page = d.view.as_ref().map(View::current_page);
                    page.is_some_and(|p| d.marks.contains_key(&p))
                }),
                _ => false,
            };
            status.enabled |= u64::from(enabled) << command.tag();
            status.checked |= u64::from(checked) << command.tag();
        }
        for number in 0..state.recent.len() {
            let tag = Command::Recent(number).tag();
            status.enabled |= u64::from(!modal_open) << tag;
        }
        status
    }

    /// Does what a menu, a button or a shortcut says.
    fn run(&mut self, command: Command, ctx: &egui::Context, frame: &eframe::Frame) {
        let set_pages = |app: &mut Self, mode| app.store.state.choices.pages = mode;
        let set_theme = |app: &mut Self, theme| {
            app.store.state.choices.theme = theme;
            ctx.set_theme(theme);
        };
        match command {
            Command::Open => self.dialog.open(frame, ctx),
            Command::Recent(number) => {
                if let Some(path) = self.store.state.recent.get(number) {
                    self.receive(vec![Incoming::File(path.into())], ctx);
                }
            }
            Command::CloseTab if self.tabs.len() == 0 => {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Command::CloseTab => {
                self.tab_action(TabAction::Close(self.tabs.active()), ctx);
            }
            Command::NextTab | Command::PreviousTab => {
                self.tabs.step(command == Command::NextTab);
                self.tab_changed(ctx);
            }
            Command::Print => self.print(None, ctx, frame),
            Command::Panel => self.toggle_panel(),
            Command::Search => self.set_panel(Some(Panel::Search)),
            Command::GoToPage => self.focus_page_input = true,
            Command::Bookmark => {
                let view = self.tabs.current().and_then(|d| d.view.as_ref());
                if let Some(page) = view.map(View::current_page) {
                    self.toggle_bookmark(page);
                }
            }
            Command::Help => self.help = true,
            Command::Settings => self.settings = Some(Settings::default()),
            Command::PagesAuto => set_pages(self, None),
            Command::PagesNormal => set_pages(self, Some(PageMode::Normal)),
            Command::PagesInverted => set_pages(self, Some(PageMode::Inverted)),
            Command::PagesSepia => set_pages(self, Some(PageMode::Sepia)),
            Command::ThemeSystem => set_theme(self, ThemePreference::System),
            Command::ThemeLight => set_theme(self, ThemePreference::Light),
            Command::ThemeDark => set_theme(self, ThemePreference::Dark),
            Command::ShowRecent => {
                let show = !self.store.state.keeps_recent();
                self.store.show_recent(show);
            }
            // To whatever has the keyboard: a text field or the document.
            Command::Copy => self.inject.push(egui::Event::Copy),
            Command::SelectAll if ctx.egui_wants_keyboard_input() => {
                for shortcut in command.shortcuts() {
                    self.inject.push(egui::Event::Key {
                        key: shortcut.logical_key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers {
                            command: true,
                            ..shortcut.modifiers
                        },
                    });
                }
            }
            Command::NextHit => self.search_action(Action::Next, ctx),
            Command::PreviousHit => self.search_action(Action::Previous, ctx),
            _ => self.run_on_document(command),
        }
        ctx.request_repaint();
    }

    /// Opens the system's dialog for the current document.
    fn print(&mut self, output: Option<PathBuf>, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.store.state.locks.print {
            self.error = Some(OpenError {
                title: strings::PRINT_LOCKED.to_string(),
                message: strings::LOCKED.to_string(),
            });
            return;
        }
        let doc = self.tabs.current();
        let Some((doc, view)) = doc.and_then(|d| Some((d, d.view.as_ref()?))) else {
            return;
        };
        let page = view.current_page();
        let size = view.size(page);
        let pages = (page, view.page_count());
        let wide = size.width > size.height;
        let started = doc.printer().map_err(|e| e.to_string()).and_then(|p| {
            let job = Job::new(p, pages, wide, output, ctx.clone());
            print::start(&job, frame)?;
            Ok(job)
        });
        match started {
            Ok(job) => self.printing = Some(job),
            Err(e) => {
                eprintln!("glimt: could not print: {e}");
                self.error = Some(OpenError {
                    title: strings::PRINT_FAILED.to_string(),
                    message: strings::PRINT_FAILED_TEXT.to_string(),
                });
            }
        }
    }

    /// Follows what is being printed. The window stays until it is done, as
    /// the pages come from here.
    fn follow_printing(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        if crate::macos_open::take_quit() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let Some(job) = &self.printing else { return };
        let phase = job.phase();
        if let Phase::Ended(_) = &phase {
            println!("printed={phase:?}");
            if let Some((title, message)) = job.complaint() {
                self.error = Some(OpenError { title, message });
            }
            self.printing = None;
            if std::mem::take(&mut self.closing) && self.error.is_none() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.closing = matches!(phase, Phase::Printing { .. });
        }
    }

    /// How far the printing has come, over the pages.
    fn printing_note(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.printing else { return };
        let Phase::Printing { page, of } = job.phase() else {
            return;
        };
        let text = strings::printing_page(page, of);
        if self.closing {
            let mut stay = false;
            let modal = modal(ctx, "printing").show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(medium(&strings::PRINT_UNFINISHED, 16.0));
                ui.add_space(6.0);
                ui.label(strings::PRINT_CLOSES);
                ui.label(RichText::new(text).weak());
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    stay = ui.button(strings::KEEP_OPEN).clicked();
                    if ui.button(strings::PRINT_STOP).clicked() {
                        job.cancel();
                    }
                });
            });
            if stay || modal.should_close() {
                self.closing = false;
            }
            return;
        }
        egui::Area::new(egui::Id::unique("printing"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, [0.0, self.top.height + 12.0])
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(text);
                        ui.add_space(6.0);
                        if ui.button(strings::PRINT_STOP).clicked() {
                            job.cancel();
                        }
                    });
                });
            });
    }

    /// Whether bookmarks in this document are kept when it is closed.
    fn keeps_bookmarks(&self, doc: &Document) -> bool {
        self.store.state.keeps_bookmarks() && saved_path(doc).is_some()
    }

    fn toggle_bookmark(&mut self, page: usize) {
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        let name = match doc.marks.get(&page) {
            Some(name) => {
                doc.old_names.insert(page, name.clone());
                None
            }
            None => Some(doc.old_names.remove(&page).unwrap_or_default()),
        };
        self.set_bookmark(page, name);
    }

    /// Adds, renames or (without a name) removes a bookmark.
    fn set_bookmark(&mut self, page: usize, name: Option<String>) {
        let Some(doc) = self.tabs.current() else {
            return;
        };
        if let Some(path) = saved_path(doc).filter(|_| self.keeps_bookmarks(doc)) {
            self.store.bookmark(path, page, name);
            self.load_bookmarks();
        } else if let Some(doc) = self.tabs.current_mut() {
            // Until the tab is closed.
            match name {
                Some(name) => doc.marks.insert(page, name),
                None => doc.marks.remove(&page),
            };
        }
    }

    /// Shows what is kept, in every tab.
    fn load_bookmarks(&mut self) {
        if !self.store.state.keeps_bookmarks() {
            return;
        }
        for doc in self.tabs.iter_mut().chain(&mut self.opening) {
            if let Some(marks) = saved_path(doc).map(|p| self.store.bookmarks(p)) {
                doc.marks = marks;
            }
        }
    }

    fn bookmark_panel(&mut self, ui: &mut egui::Ui) {
        let locked = !self.store.state.keeps_bookmarks();
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        let note = if locked {
            Some(strings::BOOKMARKS_LOCKED)
        } else {
            let attached = saved_path(doc).is_none();
            attached.then_some(strings::BOOKMARKS_ATTACHMENT)
        };
        match bookmarks::panel(ui, doc, note) {
            Some(bookmarks::Act::Toggle(page)) => self.toggle_bookmark(page),
            Some(bookmarks::Act::Rename(page, name))
                if doc.marks.get(&page).is_some_and(|old| *old != name) =>
            {
                self.set_bookmark(page, Some(name));
            }
            _ => {}
        }
    }

    fn run_on_document(&mut self, command: Command) {
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        match command {
            Command::SelectAll => doc.select_all(),
            Command::ZoomIn => doc.zoom_step(true),
            Command::ZoomOut => doc.zoom_step(false),
            Command::FitPage => doc.set_fit(Fit::Page),
            Command::FitWidth => doc.set_fit(Fit::Width),
            Command::ActualSize => doc.zoom_to_actual_size(),
            _ => {}
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let pressed = |shortcut| ctx.input_mut(|i| i.consume_shortcut(shortcut));
        let typing = ctx.egui_wants_keyboard_input();
        let status = self.status(false, typing);
        for command in commands::ALL {
            // These belong to the text field while there is one.
            let elsewhere = match command {
                Command::Copy => true,
                Command::SelectAll => typing,
                _ => false,
            };
            if !elsewhere && status.is_enabled(command) && command.shortcuts().iter().any(pressed) {
                self.run(command, ctx, frame);
            }
        }
        // Escape closes an open menu first.
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        // Or the name being typed.
        if self.tabs.current().is_some_and(|d| d.renaming.is_some()) {
            return;
        }
        if self.tabs.current().is_some_and(|d| d.search.open) && pressed(&CLOSE) {
            self.close_search();
        }
        let Some(doc) = self.tabs.current_mut().filter(|_| !typing) else {
            return;
        };
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            doc.copy(ctx);
        }
        if doc.selection.is_some() && pressed(&CLOSE) {
            doc.selection = None;
        }
    }

    /// The menus at the right end of the bar, from the right.
    fn corner(&self, ui: &mut egui::Ui, status: Status, chosen: &mut Option<Command>) {
        if self.fluent {
            let more = icons::button(ui, Icon::More, &strings::MORE, false, true);
            self.menu(&more, commands::MORE, status, chosen);
            more.on_hover_text(strings::MORE);
        }
        let look = icons::button(ui, Icon::Look, &strings::LOOK, false, true);
        self.menu(&look, commands::LOOK, status, chosen);
        look.on_hover_text(strings::LOOK);
    }

    fn menu(
        &self,
        button: &egui::Response,
        items: &[Item],
        status: Status,
        chosen: &mut Option<Command>,
    ) {
        let mut popup = egui::Popup::menu(button).align(egui::RectAlign::BOTTOM_END);
        if self.fluent {
            popup = popup.style(theme::flyout).gap(4.0);
        }
        let recent = &self.store.state.recent;
        popup.show(|ui| menu_items(ui, items, status, recent, self.fluent, chosen));
    }

    /// The row above the pages: panel, tabs, search and look.
    fn bar(&mut self, ui: &mut egui::Ui, status: Status) -> Option<Command> {
        let mut chosen = None;
        let ctx = ui.ctx().clone();
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.horizontal_centered(|ui| {
            let left = ui.max_rect().min.x;
            if self.top.over_panel {
                // Clear of the button for the panel, when that is closed.
                let taken = self.panel_button_at(left) + icons::BUTTON + 6.0;
                ui.add_space((taken - left).max(FLOAT));
            } else {
                ui.add_space(FLOAT);
                let panel = Command::Panel;
                if command_button(ui, Icon::Panel, panel, status).clicked() {
                    chosen = Some(panel);
                }
            }
            // Room for the buttons after the tabs.
            let buttons = if self.fluent { 4.0 } else { 3.0 };
            let grip = self.top.buttons.map_or(0.0, |_| GRIP);
            let mut room = ui.available_width() - buttons * (icons::BUTTON + 6.0) - FLOAT - grip;
            let all_fit = self.tabs.fit(room);
            if !all_fit {
                room -= icons::BUTTON + 6.0;
            }
            let ground = self.row_fill(ui.visuals());
            let size = egui::vec2(self.tabs.width().min(room), tabs::HEIGHT);
            let action = ui
                .allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_size(size);
                    self.tabs.show(ui, ground)
                })
                .inner;
            let listed = (!all_fit).then(|| self.tab_list(ui)).flatten();
            if let Some(action) = listed.or(action) {
                self.tab_action(action, &ctx);
            }
            if command_button(ui, Icon::Plus, Command::Open, status).clicked() {
                chosen = Some(Command::Open);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(FLOAT);
                self.corner(ui, status, &mut chosen);
                let searching = self.panel == Some(Panel::Search);
                let hint = hint(ui, Command::Search);
                let search = icons::button(ui, Icon::Search, &strings::SEARCH, searching, true);
                if search.on_hover_text(hint).clicked() {
                    if searching {
                        self.close_search();
                    } else {
                        chosen = Some(Command::Search);
                    }
                }
            });
        });
        chosen
    }

    /// The button that lists all documents, when their tabs do not fit.
    fn tab_list(&mut self, ui: &mut egui::Ui) -> Option<TabAction> {
        let button = icons::button(ui, Icon::Down, &strings::ALL_TABS, false, true);
        let mut popup = egui::Popup::menu(&button).align(egui::RectAlign::BOTTOM_END);
        if self.fluent {
            popup = popup.style(theme::flyout).gap(4.0);
        }
        let just_opened = !std::mem::replace(&mut self.listing, popup.is_open());
        let list = popup.show(|ui| self.tabs.list(ui, just_opened));
        button.on_hover_text(strings::ALL_TABS);
        list.and_then(|list| list.inner)
    }

    /// The left side of the button for the side panel, where it is above the
    /// panel: at the right end of it, but never on the window buttons.
    fn panel_button_at(&self, panel_right: f32) -> f32 {
        let least = self.top.buttons.unwrap_or(FLOAT);
        (panel_right - FLOAT - icons::BUTTON).max(least)
    }

    /// That button. It follows the edge of the panel when it opens or closes.
    fn panel_button(&self, ui: &mut egui::Ui, status: Status) -> Option<Command> {
        if !self.top.over_panel {
            return None;
        }
        let x = self.panel_button_at(self.panel_right);
        let y = (self.top.height - icons::BUTTON) / 2.0;
        let place = egui::Rect::from_min_size(
            ui.max_rect().min + egui::vec2(x, y),
            egui::Vec2::splat(icons::BUTTON),
        );
        let command = Command::Panel;
        let place = egui::UiBuilder::new().max_rect(place);
        let button = ui.scope_builder(place, |ui| {
            // Not marked while the panel is open: that shows anyway.
            let enabled = status.is_enabled(command);
            let button = icons::button(ui, Icon::Panel, command.text(), false, enabled);
            button.on_hover_text(hint(ui, command))
        });
        button.inner.clicked().then_some(command)
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        self.panel_edge = None;
        self.panel_right = 0.0;
        if let Some(panel) = self.panel {
            self.last_panel = panel;
        }
        // While it goes away it shows what it did.
        let shown = self.last_panel;
        let time = ui.style().animation_time * 2.0;
        let id = egui::Id::unique("side panel open");
        let part = ui
            .ctx()
            .animate_bool_with_time(id, self.panel.is_some(), time);
        if part == 0.0 {
            return;
        }
        // Slow at both ends, and the same way back if it turns around.
        let part = part * part * (3.0 - 2.0 * part);
        let chosen = self.store.state.panel_width.unwrap_or(panel::WIDTH);
        let width = panel::allowed_width(chosen, ui.available_width());
        let at = self.tabs.current().and_then(|doc| {
            let view = doc.view.as_ref()?;
            Some((doc.id, view.current_page()))
        });
        let follow = std::mem::replace(&mut self.followed, at) != at;
        let fill = theme::side(ui.visuals());
        let margin = egui::Margin {
            left: 12,
            right: 12,
            // Below the row, or in line with the tabs.
            top: if self.top.over_panel {
                self.top.height as i8
            } else {
                ((self.top.height - panel::HEADER) / 2.0) as i8
            },
            bottom: 0,
        };
        let whole = ui.available_rect_before_wrap();
        let slot = egui::Rect::from_min_size(whole.min, egui::vec2(width * part, whole.height()));
        ui.allocate_rect(slot, Sense::empty());
        self.panel_right = slot.max.x;
        ui.painter().rect_filled(slot, 0.0, fill);
        // It slides in from the edge, and is as wide all the time.
        let area = egui::Rect::from_min_max(egui::pos2(slot.max.x - width, slot.min.y), slot.max);
        if part == 1.0 {
            self.panel_edge = Some(slot.max.x);
        }
        let inside = egui::UiBuilder::new()
            .id_salt("side")
            .max_rect(area - margin)
            .layout(Layout::top_down(Align::Min));
        // A child of its own: it takes no more room than the slot.
        let mut child = ui.new_child(inside);
        let ui = &mut child;
        ui.shrink_clip_rect(slot);
        let choice = panel::header(ui, shown);
        // The first document gets its place before it is ready.
        if shown == Panel::Search {
            self.search_panel(ui);
        } else if shown == Panel::Bookmarks {
            self.bookmark_panel(ui);
        } else if let Some(doc) = self.tabs.current_mut() {
            match shown {
                Panel::Pages => {
                    if panel::pages(ui, doc, &self.look, follow) {
                        // The list stays where it is.
                        self.followed = doc.view.as_ref().map(|v| (doc.id, v.current_page()));
                    }
                }
                Panel::Outline => panel::outline(ui, doc),
                Panel::Bookmarks | Panel::Search => {}
            }
        }
        if choice.is_some() && self.panel.is_some() {
            self.set_panel(choice);
        }
    }

    /// What the window is moved by, where the top row is its title bar. The
    /// tabs and the buttons lie above it and work as usual.
    fn window_handle(&self, ui: &mut egui::Ui) {
        if self.top.buttons.is_none() {
            return;
        }
        let mut row = ui.ctx().content_rect();
        row.max.y = row.min.y + self.top.height;
        let id = ui.scope_id().with("window handle");
        let handle = ui.interact(row, id, Sense::click_and_drag());
        if handle.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        #[cfg(target_os = "macos")]
        if handle.double_clicked() {
            crate::macos_open::title_double_clicked();
        }
    }

    /// The edge of the side panel, which can be dragged. A double click
    /// gives it its usual width back.
    fn panel_handle(&mut self, ui: &mut egui::Ui) {
        const GRIP: f32 = 4.0;
        let Some(x) = self.panel_edge else { return };
        let window = ui.max_rect();
        let grip = egui::Rect::from_x_y_ranges(x - GRIP..=x + GRIP, window.y_range());
        let id = egui::Id::unique("side panel edge");
        let edge = ui.interact(grip, id, Sense::click_and_drag());
        if edge.hovered() || edge.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            let stroke = Stroke::new(2.0, theme::accent(ui.visuals()));
            ui.painter().vline(x, window.y_range(), stroke);
        }
        if edge.double_clicked() {
            self.store.state.panel_width = None;
        } else if let Some(at) = edge.interact_pointer_pos().filter(|_| edge.dragged()) {
            let width = panel::allowed_width(at.x - window.min.x, window.width());
            self.store.state.panel_width = Some(width.round());
        }
    }

    /// Behind the tabs. Under a title bar of the system it has the colour of
    /// that and of the side panel, so that the three are one.
    fn row_fill(&self, visuals: &egui::Visuals) -> egui::Color32 {
        if self.top.over_panel {
            theme::surface(visuals)
        } else {
            theme::side(visuals)
        }
    }

    /// Gives the title bar the colour of the row below it. Windows 10 keeps
    /// its own.
    #[cfg(windows)]
    fn colour_title_bar(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use winit::platform::windows::{Color, WindowExtWindows};
        let visuals = &ctx.global_style().visuals;
        let fill = self.row_fill(visuals);
        if self.title_fill == Some(fill) {
            return;
        }
        if let Some(window) = frame.winit_window() {
            let rgb = |c: egui::Color32| Color::from_rgb(c.r(), c.g(), c.b());
            window.set_title_background_color(Some(rgb(fill)));
            window.set_title_text_color(rgb(visuals.text_color()));
            self.title_fill = Some(fill);
        }
    }

    /// The sheet with the tabs and the document.
    fn sheet(
        &mut self,
        ui: &mut egui::Ui,
        frame: &eframe::Frame,
        modal_open: bool,
        status: Status,
    ) -> Option<Command> {
        let area = ui.max_rect();
        let visuals = ui.visuals();
        let line = visuals.widgets.noninteractive.bg_stroke;
        let painter = ui.painter();
        let (bar, pages) = area.split_top_bottom_at_y(area.min.y + self.top.height);
        painter.rect_filled(bar, 0.0, self.row_fill(visuals));
        painter.rect_filled(pages, 0.0, theme::canvas(visuals));
        painter.hline(pages.x_range(), pages.min.y, line);
        if area.min.x > 0.0 {
            // Beside the side panel, as far up as the colours differ.
            let beside = if self.top.over_panel { area } else { pages };
            painter.vline(area.min.x + 0.5, beside.y_range(), line);
        }
        let chosen = ui
            .scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
                self.bar(ui, status)
            })
            .inner;
        let floating = ui
            .scope_builder(egui::UiBuilder::new().max_rect(pages), |ui| {
                self.content(ui, frame, modal_open);
                self.floating(ui, pages, status)
            })
            .inner;
        chosen.or(floating)
    }

    /// Page number, fit and zoom, over the lower corners of the pages.
    fn floating(&mut self, ui: &mut egui::Ui, area: egui::Rect, status: Status) -> Option<Command> {
        let doc = self.tabs.current()?;
        let (view, zoom) = (doc.view.as_ref()?, doc.zoom()?);
        let (page, count) = (view.current_page(), view.page_count());
        let mut chosen = None;
        const PAD: f32 = 4.0;
        const PERCENT: f32 = 58.0;
        let height = icons::BUTTON + 2.0 * PAD;

        let of = ui.painter().layout_no_wrap(
            strings::of_pages(count),
            FontId::proportional(13.0),
            ui.visuals().weak_text_color(),
        );
        // Wide enough for the last page number and the margins in the field.
        let digits = ui.painter().layout_no_wrap(
            "8".repeat(count.to_string().len()),
            egui::TextStyle::Body.resolve(ui.style()),
            egui::Color32::PLACEHOLDER,
        );
        let field = (digits.size().x + 24.0).max(40.0);
        let width = 2.0 * icons::BUTTON + field + of.size().x + 12.0 + 2.0 * PAD;
        let corner = area.left_bottom() + egui::vec2(FLOAT, -FLOAT - height);
        let left = egui::Rect::from_min_size(corner, egui::vec2(width, height));
        let mut go = None;
        float(ui, "page", left, |ui| {
            if icons::button(ui, Icon::Left, &strings::PREVIOUS_PAGE, false, page > 0)
                .on_hover_text(strings::PREVIOUS_PAGE)
                .clicked()
            {
                go = Some(false);
            }
            self.page_field(ui, field);
            ui.add_space(4.0);
            ui.label(of);
            ui.add_space(8.0);
            let more = page + 1 < count;
            if icons::button(ui, Icon::Right, &strings::NEXT_PAGE, false, more)
                .on_hover_text(strings::NEXT_PAGE)
                .clicked()
            {
                go = Some(true);
            }
        });
        if let (Some(down), Some(doc)) = (go, self.tabs.current_mut()) {
            doc.turn_page(down);
            ui.ctx().request_repaint();
        }

        // In a narrow window the menus and shortcuts remain for the fits.
        let zoom_width = 2.0 * icons::BUTTON + PERCENT + 2.0 * PAD;
        let fits_width = 2.0 * icons::BUTTON + 9.0;
        let room = area.max.x - left.max.x - 2.0 * FLOAT - 8.0;
        let fits = room >= zoom_width + fits_width;
        if room < zoom_width {
            return chosen;
        }
        let width = zoom_width + if fits { fits_width } else { 0.0 };
        let corner = area.right_bottom() - egui::vec2(FLOAT + width, FLOAT + height);
        let right = egui::Rect::from_min_size(corner, egui::vec2(width, height));
        float(ui, "zoom", right, |ui| {
            let mut button = |ui: &mut egui::Ui, icon, command| {
                if command_button(ui, icon, command, status).clicked() {
                    chosen = Some(command);
                }
            };
            if fits {
                button(ui, Icon::FitPage, Command::FitPage);
                button(ui, Icon::FitWidth, Command::FitWidth);
                let (gap, _) = ui.allocate_exact_size(egui::vec2(9.0, 18.0), Sense::empty());
                let line = ui.visuals().widgets.noninteractive.bg_stroke;
                ui.painter().vline(gap.center().x, gap.y_range(), line);
            }
            button(ui, Icon::Minus, Command::ZoomOut);
            let percent = egui::Button::new(strings::percent(zoom / ACTUAL_SIZE)).frame(false);
            let size = egui::vec2(PERCENT, icons::BUTTON);
            let percent = ui.add_sized(size, percent);
            if percent
                .on_hover_text(hint(ui, Command::ActualSize))
                .clicked()
            {
                chosen = Some(Command::ActualSize);
            }
            let mut button = |ui: &mut egui::Ui, icon, command| {
                if command_button(ui, icon, command, status).clicked() {
                    chosen = Some(command);
                }
            };
            button(ui, Icon::Plus, Command::ZoomIn);
        });
        chosen
    }

    /// The current page number, which can be edited to go to a page.
    fn page_field(&mut self, ui: &mut egui::Ui, width: f32) {
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        let Some(view) = &doc.view else { return };
        let (current, count) = (view.current_page() + 1, view.page_count());
        let id = egui::Id::unique("page-number");
        let mut text = self
            .page_input
            .take()
            .unwrap_or_else(|| current.to_string());
        let shortcut = ui.ctx().format_shortcut(&Command::GoToPage.shortcuts()[0]);
        let field = ui
            .add(
                egui::TextEdit::singleline(&mut text)
                    .id(id)
                    .desired_width(width)
                    .align(egui::Align2::CENTER_CENTER),
            )
            .on_hover_text(strings::with_shortcut(&strings::PAGE_HINT, &shortcut));

        if std::mem::take(&mut self.focus_page_input) {
            field.request_focus();
        }
        if field.gained_focus() {
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(text.chars().count()),
            );
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
        if field.lost_focus() {
            // Escape or a click elsewhere leaves the page as it was.
            if ui.input(|i| i.key_pressed(Key::Enter)) {
                if let Ok(page) = text.trim().parse::<usize>() {
                    doc.go_to_page(page.clamp(1, count) - 1);
                }
            }
        } else if field.has_focus() {
            self.page_input = Some(text);
        }
    }

    fn content(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame, modal_open: bool) {
        let ctx = ui.ctx().clone();
        let area = ui.max_rect();
        if let Some(mut doc) = self.opening.take() {
            let shown = self.opening_shown;
            if shown {
                doc.update(&ctx, area);
            }
            if !shown && doc.view.is_some() {
                // Opened but not rendered until the reader goes there.
                let first = self.tabs.len() == 0;
                self.tabs.add(doc, false);
                if first {
                    self.tab_changed(&ctx);
                }
                self.sync_search();
                ctx.request_repaint();
            } else if shown && doc.is_ready(&ctx) {
                let search = self.opts.smoke_search.take();
                if let Some(text) = &search {
                    doc.search.input.clone_from(text);
                }
                self.tabs.add(doc, true);
                self.tab_changed(&ctx);
                if search.is_some() {
                    self.set_panel(Some(Panel::Search));
                    if self.opts.smoke_search_all {
                        self.search_action(Action::Everywhere(true), &ctx);
                    }
                }
                match self.opts.smoke_panel.take().as_deref() {
                    Some("outline") => self.set_panel(Some(Panel::Outline)),
                    Some("bookmarks") => {
                        self.set_bookmark(0, Some("Pumpstationen".into()));
                        self.set_bookmark(2, Some(String::new()));
                        self.set_panel(Some(Panel::Bookmarks));
                    }
                    Some("help") => {}
                    Some(_) => self.set_panel(Some(Panel::Pages)),
                    None => {}
                }
                self.painted_in_frame = Some(self.frames);
                ctx.request_repaint();
            } else {
                self.opening = Some(doc);
            }
        }

        if let Some(test) = &mut self.tab_test {
            if self.queue.is_empty() && self.opening.is_none() && test.step(&mut self.tabs) {
                self.tab_test = None;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
        if let Some(doc) = self.tabs.current_mut() {
            if let Some(test) = &mut self.scroll_test {
                if self.frames > MEASURE_WARMUP_FRAMES && test.step(doc, frame.info().cpu_usage) {
                    self.scroll_test = None;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                ctx.request_repaint();
            } else {
                if let Some(spot) = doc.right_click(ui, area).filter(|_| !modal_open) {
                    self.context = Some(Context::new(spot, self.frames));
                }
                doc.interact(ui, area, !modal_open && self.context.is_none());
            }
            doc.update(&ctx, area);
            doc.paint(ui, area, &self.look);
            if let Some(uri) = doc.leave.take() {
                self.leaving = Some(match Address::new(&uri) {
                    Some(address) => Leaving::Ask(address),
                    None => Leaving::Blocked(uri),
                });
            }
        } else if let Some(doc) = &self.opening {
            match OPENING_NOTICE_DELAY.checked_sub(doc.requested.elapsed()) {
                Some(wait) => ctx.request_repaint_after(wait),
                None => {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new(strings::OPENING).weak())
                    });
                }
            }
        }

        self.context_menu(ui, frame, modal_open);
        self.mark_drop(ui, area);
    }

    fn context_menu(&mut self, ui: &egui::Ui, frame: &eframe::Frame, modal_open: bool) {
        let status = self.status(modal_open, false);
        let Some(menu) = self.context.as_mut().filter(|_| !modal_open) else {
            self.context = None;
            return;
        };
        let (choice, open) = menu.show(ui, status, self.fluent);
        if !open {
            self.context = None;
        }
        let ctx = ui.ctx();
        let (Some(choice), Some(doc)) = (choice, self.tabs.current_mut()) else {
            return;
        };
        match choice {
            Choice::Follow(target) => doc.follow(target),
            Choice::CopyLink(address) => ctx.copy_text(address),
            Choice::Search(text) => {
                self.set_panel(Some(Panel::Search));
                if let Some(doc) = self.tabs.current_mut() {
                    doc.search.input = text;
                }
                self.search_action(Action::Changed, ctx);
            }
            // Of the document, also while a text field has the keyboard.
            Choice::Do(Command::Copy) => doc.copy(ctx),
            Choice::Do(Command::SelectAll) => doc.select_all(),
            Choice::Bookmark(page) => self.toggle_bookmark(page),
            Choice::Do(command) => self.run(command, ctx, frame),
        }
        ctx.request_repaint();
    }

    /// What is shown when no file is open.
    fn start(&mut self, ui: &mut egui::Ui, status: Status) -> Option<Command> {
        let ctx = ui.ctx().clone();
        let (mut chosen, mut reopen) = (None, false);
        let area = ui.max_rect();
        let visuals = ui.visuals();
        let painter = ui.painter();
        painter.rect_filled(area, 0.0, theme::surface(visuals));
        if !self.top.over_panel {
            let (row, rest) = area.split_top_bottom_at_y(area.min.y + self.top.height);
            painter.rect_filled(row, 0.0, self.row_fill(visuals));
            let line = visuals.widgets.noninteractive.bg_stroke;
            painter.hline(rest.x_range(), rest.min.y, line);
        }
        let width = (area.width() - 48.0).min(720.0);
        let mut inner =
            egui::Rect::from_center_size(area.center(), egui::vec2(width, area.height()));
        // What is scrolled away does not go under the buttons at the top.
        inner.min.y += self.top.height;
        let inside = egui::UiBuilder::new().max_rect(inner);
        ui.scope_builder(inside, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.add_space((area.height() * 0.03).min(16.0));
                    if !self.held_back.is_empty() {
                        ui.label(medium(&strings::RESTORE_TITLE, 16.0));
                        ui.add_space(4.0);
                        ui.label(strings::RESTORE_TEXT);
                        ui.add_space(8.0);
                        reopen = ui.button(strings::RESTORE_BUTTON).clicked();
                        ui.add_space(32.0);
                    }
                    let files = &self.store.state.recent;
                    let title = if files.is_empty() {
                        strings::EMPTY_TITLE
                    } else {
                        strings::CONTINUE
                    };
                    ui.horizontal(|ui| {
                        ui.label(medium(&title, 28.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let text = medium(&strings::OPEN_BUTTON, 14.0).color(theme::ON_PRIMARY);
                            let button = egui::Button::new(text)
                                .fill(theme::PRIMARY)
                                .min_size(egui::vec2(96.0, 38.0));
                            if ui
                                .add(button)
                                .on_hover_text(hint(ui, Command::Open))
                                .clicked()
                            {
                                chosen = Some(Command::Open);
                            }
                        });
                    });
                    ui.add_space(20.0);
                    for (number, file) in files.iter().enumerate().take(RECENT) {
                        let page = self.store.find(file).map(|known| known.place.page + 1);
                        if recent_file(ui, file, page, number == 0) {
                            chosen = Some(Command::Recent(number));
                        }
                        if number == 0 && files.len() > 1 {
                            ui.add_space(22.0);
                            ui.label(medium(&strings::RECENT, 15.0));
                            ui.add_space(6.0);
                        }
                    }
                    ui.add_space(20.0);
                    let hint = if files.is_empty() {
                        let shortcut = ctx.format_shortcut(&Command::Open.shortcuts()[0]);
                        strings::empty_hint(&shortcut)
                    } else {
                        strings::DROP_HINT.into()
                    };
                    ui.label(RichText::new(hint).weak());
                    ui.add_space(20.0);
                });
        });
        if self.fluent {
            // At the same place as over a document.
            let window = ui.max_rect();
            let bar = egui::Rect::from_min_max(
                egui::pos2(window.max.x - 100.0, window.min.y),
                egui::pos2(window.max.x, window.min.y + self.top.height),
            );
            let bar = egui::UiBuilder::new()
                .max_rect(bar)
                .layout(Layout::right_to_left(Align::Center));
            ui.scope_builder(bar, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(FLOAT);
                self.corner(ui, status, &mut chosen);
            });
        }
        if reopen {
            let tabs = std::mem::take(&mut self.held_back);
            self.reopen(&tabs, 0, true);
            self.open_next(&ctx);
        }
        self.mark_drop(ui, area);
        chosen
    }

    /// Shows that a file held over the window can be dropped.
    fn mark_drop(&self, ui: &egui::Ui, area: egui::Rect) {
        if crate::drops::hovering() || ui.input(|i| !i.raw.hovered_files.is_empty()) {
            let stroke = Stroke::new(2.0, theme::accent(ui.visuals()));
            ui.painter()
                .rect_stroke(area.shrink(4.0), 8.0, stroke, StrokeKind::Inside);
        }
    }

    /// Notes what is to be remembered, and saves it when it is time.
    fn remember(&mut self, ctx: &egui::Context) {
        if self.store.poll() {
            self.load_bookmarks();
        }
        if let Some(doc) = self.tabs.current() {
            let path = doc.saved_at().and_then(Path::to_str);
            if let (Some(path), Some(stamp), Some(view)) = (path, doc.stamp, &doc.view) {
                self.store.remember(path, stamp, view.reading_place());
            }
        }
        if self.tabs.len() > 0 {
            self.held_back.clear();
        }
        if !self.held_back.is_empty() {
            // Another chance the next time.
            self.store.state.tabs.clone_from(&self.held_back);
        } else if !self.is_restoring() {
            // Until all tabs are back, the old list is the one to keep.
            let state = &mut self.store.state;
            // Attachments cannot be opened again.
            let saved = |d: &Document| d.saved_at().and_then(Path::to_str).map(str::to_owned);
            let mut open: Vec<String> = self.tabs.iter().filter_map(saved).collect();
            let before = self.tabs.iter().take(self.tabs.active());
            state.active = before.filter_map(saved).count();
            if !state.reopens() {
                open.clear();
                state.active = 0;
            }
            if state.tabs != open {
                state.tabs = open;
            }
            if state.restoring {
                let restored = *self.restored.get_or_insert_with(Instant::now);
                match RESTORE_TRIAL.checked_sub(restored.elapsed()) {
                    Some(wait) if !wait.is_zero() => ctx.request_repaint_after(wait),
                    _ => state.restoring = false,
                }
            }
        }
        let state = &mut self.store.state;
        if self.panel != Some(Panel::Search) {
            state.panel = self.panel;
        }
        ctx.input(|i| {
            let v = i.viewport();
            let on = |flag: Option<bool>| flag == Some(true);
            if on(v.minimized) || on(v.fullscreen) {
                return;
            }
            let maximized = on(v.maximized);
            if let (true, Some(window)) = (maximized, &mut state.window) {
                // The size to go back to stays.
                window.maximized = true;
            } else if let (Some(inner), Some(outer)) = (v.inner_rect, v.outer_rect) {
                state.window = Some(Window {
                    position: Some(outer.min.round()),
                    size: inner.size().round(),
                    maximized,
                });
            }
        });
        if let Some(wait) = self.store.save() {
            ctx.request_repaint_after(wait);
        }
    }

    fn password_modal(&mut self, ctx: &egui::Context) {
        let Some(doc) = &mut self.opening else { return };
        let name = doc.name.clone();
        let Some(prompt) = &mut doc.password else {
            return;
        };
        let (mut submit, mut cancel) = (false, false);
        modal(ctx, "password").show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(medium(&strings::PASSWORD_TITLE, 16.0));
            ui.add(egui::Label::new(RichText::new(name).weak()).truncate());
            ui.add_space(10.0);
            let label = ui.label(strings::PASSWORD_LABEL);
            let field = ui
                .add_enabled(
                    !prompt.submitted,
                    egui::TextEdit::singleline(&mut prompt.input)
                        .password(true)
                        .desired_width(f32::INFINITY),
                )
                .labelled_by(label.id);
            if std::mem::take(&mut prompt.focus) {
                field.request_focus();
            }
            submit = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if prompt.retry && !prompt.submitted {
                ui.label(RichText::new(strings::PASSWORD_WRONG).color(ui.visuals().error_fg_color));
            }
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let button = egui::Button::new(strings::PASSWORD_SUBMIT);
                submit |= ui.add_enabled(!prompt.submitted, button).clicked();
                cancel = ui.button(strings::CANCEL).clicked();
            });
        });
        // Not on a backdrop click: that would throw away a typed password.
        cancel |= ctx.input(|i| i.key_pressed(Key::Escape));
        if cancel {
            self.opening = None;
        } else if submit {
            doc.submit_password();
        }
    }

    /// Asks before a link leaves the document.
    fn link_modal(&mut self, ctx: &egui::Context) {
        let Some(leaving) = &self.leaving else { return };
        let (title, text, address) = match leaving {
            Leaving::Ask(a) => (strings::LINK_TITLE, strings::LINK_TEXT, a.as_str()),
            Leaving::Blocked(uri) => (
                strings::LINK_BLOCKED_TITLE,
                strings::LINK_BLOCKED,
                uri.as_str(),
            ),
            Leaving::Failed(a) => (strings::LINK_FAILED_TITLE, strings::LINK_FAILED, a.as_str()),
        };
        let (mut open, mut close) = (false, false);
        let modal = modal(ctx, "link").show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(medium(&title, 16.0));
            ui.add_space(6.0);
            ui.label(text);
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(medium(address, 13.0)).wrap_mode(
                        // Addresses have no spaces to wrap at.
                        egui::TextWrapMode::Wrap,
                    ));
                });
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if matches!(leaving, Leaving::Ask(_)) {
                    open = ui.button(strings::LINK_OPEN).clicked();
                    close = ui.button(strings::CANCEL).clicked();
                } else {
                    close = ui.button(strings::OK).clicked();
                }
            });
        });
        close |= modal.should_close();
        if open {
            if let Some(Leaving::Ask(address)) = self.leaving.take() {
                if let Err(e) = external::open(&address) {
                    eprintln!("glimt: could not open a link: {e}");
                    self.leaving = Some(Leaving::Failed(address));
                }
            }
        } else if close {
            self.leaving = None;
        }
    }

    /// Every keyboard shortcut.
    fn help_modal(&mut self, ctx: &egui::Context) {
        if !self.help {
            return;
        }
        let mut close = false;
        let modal = modal(ctx, "help").show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(medium(&strings::HELP, 16.0));
            ui.add_space(6.0);
            let height = ctx.content_rect().height() - 140.0;
            egui::ScrollArea::vertical()
                .max_height(height)
                .show(ui, |ui| {
                    egui::Grid::new("shortcuts")
                        .num_columns(2)
                        .spacing([24.0, 5.0])
                        .show(ui, |ui| {
                            for (text, keys) in shortcut_list(ctx) {
                                ui.label(text);
                                ui.label(medium(&keys, 13.0));
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.button(strings::CLOSE).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new(strings::version(env!("CARGO_PKG_VERSION"))).weak());
                });
            });
        });
        close |= modal.should_close()
            || ctx.input_mut(|i| i.consume_shortcut(&Command::Help.shortcuts()[0]));
        self.help = !close;
    }

    fn settings_modal(&mut self, ctx: &egui::Context) {
        // The link has a dialog of its own, above this one.
        let covered = self.leaving.is_some() || self.error.is_some();
        let bookmarks = self.store.bookmark_count();
        let Some(settings) = &mut self.settings else {
            return;
        };
        let state = &mut self.store.state;
        let (before, locks, still) = (state.choices, state.locks, self.system_still);
        let (mut close, mut act) = (false, None);
        let modal = modal(ctx, "settings").show(ctx, |ui| {
            ui.set_width(crate::settings::WIDTH);
            ui.label(medium(&strings::SETTINGS, 16.0));
            ui.add_space(8.0);
            act = settings.show(ui, &mut state.choices, locks, still, bookmarks);
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.button(strings::CLOSE).clicked();
            });
        });
        let choices = state.choices;
        if choices != before {
            state.tidy();
            if choices.language != before.language {
                language::choose(choices.language);
                #[cfg(target_os = "macos")]
                crate::macos_open::translate_menu();
            }
            if choices.theme != before.theme {
                ctx.set_theme(choices.theme);
            }
            if choices.still != before.still {
                set_motion(ctx, still || choices.still);
            }
            ctx.request_repaint();
        }
        match act {
            Some(Act::ClearHistory) => {
                let open = self.tabs.iter().filter_map(|d| d.saved_at()?.to_str());
                self.store.clear_history(open);
                self.load_bookmarks();
                for doc in self.tabs.iter_mut() {
                    doc.old_names.clear();
                }
            }
            Some(Act::ReadAboutPrivacy) => {
                self.leaving = external::Address::new(&strings::PRIVACY_PAGE).map(Leaving::Ask);
            }
            None => {}
        }
        close |= !covered
            && (modal.should_close()
                || ctx.input_mut(|i| i.consume_shortcut(&Command::Settings.shortcuts()[0])));
        if close {
            self.settings = None;
        }
    }

    fn error_modal(&mut self, ctx: &egui::Context) {
        let Some(error) = &self.error else { return };
        let mut close = false;
        let modal = modal(ctx, "open-error").show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(medium(&error.title, 16.0));
            ui.add_space(6.0);
            ui.label(&error.message);
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.button(strings::OK).clicked();
            });
        });
        close |= modal.should_close() || ctx.input(|i| i.key_pressed(Key::Enter));
        if close {
            self.error = None;
        }
    }
}

impl GlimtApp {
    /// The way of Ctrl/Cmd+V and Ctrl/Cmd+C through eframe and the system,
    /// but for the keys themselves.
    fn smoke_clipboard(&mut self, ctx: &egui::Context) {
        if self.opts.smoke_clipboard.is_none() {
            return;
        }
        let pasted = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Paste(text) => Some(text.clone()),
                _ => None,
            })
        });
        if let Some(pasted) = pasted {
            println!("pasted={pasted}");
            if let Some(text) = self.opts.smoke_clipboard.take() {
                ctx.copy_text(text);
            }
        } else if self.frames == 5 {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
        }
        ctx.request_repaint();
    }
}

impl eframe::App for GlimtApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.timing(&ctx);
        self.smoke_input(&ctx, frame);
        self.follow_printing(&ctx);
        if self.frames == 1 {
            rescue_window(frame, &ctx);
        }
        self.look.mode = self.store.state.choices.pages.unwrap_or({
            if ctx.theme() == egui::Theme::Dark {
                PageMode::Inverted
            } else {
                PageMode::Normal
            }
        });
        #[cfg(target_os = "macos")]
        if let Some(top) = crate::macos_open::top_row().filter(|_| !self.fluent) {
            self.top = top;
        }
        #[cfg(windows)]
        self.colour_title_bar(&ctx, frame);
        self.collect_files(&ctx);
        self.poll_documents(&ctx);

        let modal_open = self.error.is_some()
            || self.help
            || self.settings.is_some()
            || self.leaving.is_some()
            || self.closing
            || self.opening.as_ref().is_some_and(|d| d.password.is_some());
        if !modal_open {
            self.shortcuts(&ctx, frame);
        }
        let status = self.status(modal_open, ctx.egui_wants_keyboard_input());
        #[cfg(target_os = "macos")]
        {
            crate::macos_open::update_menu(status, &self.store.state.recent);
            for command in crate::macos_open::take_commands() {
                if self.opts.smoke_menu.is_some() {
                    println!("menu={command:?}");
                }
                if status.is_enabled(command) {
                    self.run(command, &ctx, frame);
                }
            }
        }

        let behind = egui::Frame::new().fill(theme::side(&ctx.global_style().visuals));
        let central = egui::CentralPanel::default().frame(behind);
        let command = if self.tabs.len() == 0 && self.opening.is_none() {
            self.window_handle(ui);
            central.show(ui, |ui| self.start(ui, status)).inner
        } else {
            let window = ui.available_rect_before_wrap();
            self.window_handle(ui);
            let command = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(window)
                        .layout(Layout::left_to_right(Align::Min)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        self.side_panel(ui);
                        // No margin: pages go to the edge and bring their own.
                        central
                            .show(ui, |ui| self.sheet(ui, frame, modal_open, status))
                            .inner
                    },
                )
                .inner;
            let above = egui::UiBuilder::new().max_rect(window);
            let pressed = ui.scope_builder(above, |ui| {
                self.panel_handle(ui);
                self.panel_button(ui, status)
            });
            command.or(pressed.inner)
        };
        if let Some(command) = command {
            self.run(command, &ctx, frame);
        }
        self.password_modal(&ctx);
        self.settings_modal(&ctx);
        self.link_modal(&ctx);
        self.help_modal(&ctx);
        self.error_modal(&ctx);
        self.printing_note(&ctx);
        if modal_open {
            // A dialog covers the window, which can still be moved.
            egui::Area::new(egui::Id::unique("title bar"))
                .order(egui::Order::Tooltip)
                .fixed_pos(egui::Pos2::ZERO)
                .show(&ctx, |ui| self.window_handle(ui));
        }
        self.remember(&ctx);
        self.smoke_clipboard(&ctx);
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        input.events.append(&mut self.inject);
        self.clipboard.paste(&mut input.events);
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let share = self.store.state.shares();
        self.clipboard
            .copy(&mut output.platform_output.commands, share);
    }

    fn on_exit(&mut self) {
        // An orderly end, however soon.
        self.store.state.restoring = false;
        self.store.finish();
    }
}

/// Centres the window if its remembered place is on a screen that is gone.
fn rescue_window(frame: &eframe::Frame, ctx: &egui::Context) {
    let Some(window) = frame.winit_window() else {
        return;
    };
    let Ok(at) = window.outer_position() else {
        return;
    };
    let size = window.outer_size();
    // The middle of the title bar, by which a window is moved.
    let x = i64::from(at.x) + i64::from(size.width) / 2;
    let y = i64::from(at.y) + 10;
    let seen = window.available_monitors().any(|m| {
        let (p, s) = (m.position(), m.size());
        let (left, top) = (i64::from(p.x), i64::from(p.y));
        (left..left + i64::from(s.width)).contains(&x)
            && (top..top + i64::from(s.height)).contains(&y)
    });
    let monitors = window.available_monitors().count();
    if !seen && monitors > 0 && !window.is_maximized() {
        if let Some(center) = ctx.input(|i| i.viewport().monitor_size) {
            let size = window.inner_size().to_logical::<f32>(window.scale_factor());
            let at = (center - egui::vec2(size.width, size.height)) / 2.0;
            let at = at.max(egui::Vec2::ZERO).to_pos2();
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(at));
        }
    }
}

/// A floating group of controls. Nothing under it can be clicked.
fn float(ui: &mut egui::Ui, id: &str, rect: egui::Rect, add: impl FnOnce(&mut egui::Ui)) {
    let id = ui.scope_id().with(id);
    ui.interact(rect, id, Sense::click_and_drag());
    let visuals = ui.visuals();
    let line = visuals.widgets.noninteractive.bg_stroke;
    let shadow = egui::Shadow {
        offset: [0, 3],
        blur: 14,
        spread: 0,
        color: egui::Color32::from_black_alpha(if visuals.dark_mode { 90 } else { 36 }),
    };
    let painter = ui.painter();
    painter.add(shadow.as_shape(rect, 11.0));
    painter.rect(rect, 11.0, theme::raised(visuals), line, StrokeKind::Inside);
    let inside = egui::UiBuilder::new()
        .max_rect(rect.shrink(4.0))
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(inside, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        add(ui);
    });
}

/// The name of a command with its shortcut.
fn hint(ui: &egui::Ui, command: Command) -> String {
    match command.shortcuts().first() {
        Some(s) => strings::with_shortcut(command.text(), &ui.ctx().format_shortcut(s)),
        None => command.text().into(),
    }
}

fn command_button(
    ui: &mut egui::Ui,
    icon: Icon,
    command: Command,
    status: Status,
) -> egui::Response {
    let (chosen, enabled) = (status.is_checked(command), status.is_enabled(command));
    let button = icons::button(ui, icon, command.text(), chosen, enabled);
    button.on_hover_text(hint(ui, command))
}

/// Shows the entries of a menu.
pub fn menu_items(
    ui: &mut egui::Ui,
    items: &[Item],
    status: Status,
    recent: &[String],
    fluent: bool,
    chosen: &mut Option<Command>,
) {
    if fluent {
        return flyout_items(ui, items, status, recent, chosen);
    }
    ui.set_min_width(200.0);
    for item in items {
        match item {
            Item::Line => {
                ui.separator();
            }
            Item::Title(text) => {
                ui.label(RichText::new(*text).weak());
            }
            Item::Menu(name, items) => {
                ui.menu_button(*name, |ui| {
                    menu_items(ui, items, status, recent, fluent, chosen)
                });
            }
            Item::Recent => {
                if recent.is_empty() {
                    ui.add_enabled(false, egui::Button::new(strings::NO_RECENT));
                }
                for (number, file) in recent.iter().enumerate() {
                    let button = egui::Button::new(file_name(file));
                    if ui.add(button).on_hover_text(file).clicked() {
                        *chosen = Some(Command::Recent(number));
                    }
                }
            }
            Item::Do(command) => {
                let (command, text) = (*command, command.text());
                let checked = status.is_checked(command);
                let response = ui.scope(|ui| match command {
                    Command::PagesAuto => {
                        theme::outline_choices(ui);
                        ui.radio(checked, text)
                            .on_hover_text(strings::MODE_AUTO_HINT)
                    }
                    Command::PagesNormal
                    | Command::PagesInverted
                    | Command::PagesSepia
                    | Command::ThemeSystem
                    | Command::ThemeLight
                    | Command::ThemeDark => {
                        theme::outline_choices(ui);
                        ui.radio(checked, text)
                    }
                    Command::ShowRecent => {
                        theme::outline_choices(ui);
                        ui.checkbox(&mut { checked }, text)
                            .on_hover_text(strings::SHOW_RECENT_HINT)
                    }
                    _ => {
                        let mut button = egui::Button::new(entry_name(command, status));
                        if let Some(shortcut) = command.shortcuts().first() {
                            button = button.shortcut_text(ui.ctx().format_shortcut(shortcut));
                        }
                        ui.add_enabled(status.is_enabled(command), button)
                    }
                });
                if response.inner.clicked() {
                    *chosen = Some(command);
                }
            }
        }
    }
}

/// The menu bar has check marks. Other menus say what will happen.
fn entry_name(command: Command, status: Status) -> &'static str {
    if command == Command::Bookmark && status.is_checked(command) {
        strings::REMOVE_BOOKMARK.get()
    } else {
        command.text()
    }
}

/// At least this large.
pub const FLYOUT_ROW: egui::Vec2 = egui::vec2(0.0, 30.0);

/// The same in the style of Windows 11 (`theme::flyout`).
fn flyout_items(
    ui: &mut egui::Ui,
    items: &[Item],
    status: Status,
    recent: &[String],
    chosen: &mut Option<Command>,
) {
    const ROW: egui::Vec2 = FLYOUT_ROW;
    const MARK: f32 = 16.0;
    let choice = |command: Command| {
        commands::LOOK
            .iter()
            .any(|i| matches!(i, Item::Do(c) if *c == command))
    };
    ui.set_min_width(220.0);
    for item in items {
        match item {
            Item::Line => {
                // As wide as the rows, once their width is known.
                let width = if ui.is_sizing_pass() {
                    0.0
                } else {
                    ui.available_width()
                };
                let size = egui::vec2(width, 5.0);
                let (row, _) = ui.allocate_exact_size(size, Sense::empty());
                // From edge to edge, past the margin.
                let line = ui.visuals().widgets.noninteractive.bg_stroke;
                ui.painter()
                    .hline(row.x_range().expand(4.0), row.center().y, line);
            }
            Item::Title(text) => {
                ui.horizontal(|ui| {
                    ui.set_min_height(26.0);
                    ui.add_space(11.0);
                    ui.label(RichText::new(*text).size(12.0).weak());
                });
            }
            Item::Menu(name, items) => {
                let button =
                    egui::Button::new(*name)
                        .min_size(ROW)
                        .right_text(egui::AtomExt::atom_size(
                            egui::AtomKind::Empty,
                            egui::vec2(10.0, 10.0),
                        ));
                let (row, _) = egui::containers::menu::SubMenuButton::from_button(button)
                    .ui(ui, |ui| flyout_items(ui, items, status, recent, chosen));
                let at = row.rect.right_center() - egui::vec2(16.0, 0.0);
                Icon::Right.paint(ui.painter(), at, 13.0, ui.visuals().weak_text_color());
            }
            Item::Recent => {
                if recent.is_empty() {
                    let none = egui::Button::new(strings::NO_RECENT).min_size(ROW);
                    ui.add_enabled(false, none);
                }
                for (number, file) in recent.iter().enumerate() {
                    let button = egui::Button::new(file_name(file)).min_size(ROW);
                    if ui.add(button).on_hover_text(file).clicked() {
                        *chosen = Some(Command::Recent(number));
                    }
                }
            }
            Item::Do(command) if choice(*command) => {
                let (command, text) = (*command, command.text());
                let space = egui::AtomExt::atom_size(egui::AtomKind::Empty, egui::vec2(MARK, MARK));
                let checked = status.is_checked(command);
                let mut row = ui.add(egui::Button::new((space, text)).min_size(ROW));
                let several = command == Command::ShowRecent;
                row.widget_info(|| {
                    let role = if several {
                        egui::Role::CheckBox
                    } else {
                        egui::Role::RadioButton
                    };
                    egui::WidgetInfo::selected(role, true, checked, text)
                });
                if checked {
                    let at = row.rect.left_center() + egui::vec2(11.0 + MARK / 2.0, 0.0);
                    let color = ui.visuals().text_color();
                    if several {
                        Icon::Check.paint(ui.painter(), at, MARK, color);
                    } else {
                        ui.painter().circle_filled(at, 2.5, color);
                    }
                }
                match command {
                    Command::PagesAuto => row = row.on_hover_text(strings::MODE_AUTO_HINT),
                    Command::ShowRecent => row = row.on_hover_text(strings::SHOW_RECENT_HINT),
                    _ => {}
                }
                if row.clicked() {
                    *chosen = Some(command);
                }
            }
            Item::Do(command) => {
                let mut button = egui::Button::new(entry_name(*command, status)).min_size(ROW);
                if let Some(shortcut) = command.shortcuts().first() {
                    let keys = ui.ctx().format_shortcut(shortcut);
                    button = button.shortcut_text(RichText::new(keys).size(12.0));
                }
                if ui
                    .add_enabled(status.is_enabled(*command), button)
                    .clicked()
                {
                    *chosen = Some(*command);
                }
            }
        }
    }
}

/// By what a document can be known the next time. `None` for an attachment.
fn saved_path(doc: &Document) -> Option<&str> {
    doc.saved_at()?.to_str()
}

fn file_name(path: &str) -> String {
    let name = std::path::Path::new(path).file_name();
    name.map_or_else(|| path.into(), |n| n.to_string_lossy().into_owned())
}

/// The last two folders of a path.
fn folders(path: &str) -> String {
    let parent = std::path::Path::new(path).parent();
    let names = parent.into_iter().flat_map(|p| p.components());
    let names: Vec<_> = names
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .collect();
    names[names.len().saturating_sub(2)..].join(" / ")
}

/// A file in the start view. The latest one is larger. Returns whether it
/// was clicked.
fn recent_file(ui: &mut egui::Ui, path: &str, page: Option<usize>, latest: bool) -> bool {
    let height = if latest { 104.0 } else { 54.0 };
    let size = egui::vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let name = file_name(path);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone()));
    let visuals = ui.visuals();
    let (strong, weak) = (visuals.strong_text_color(), visuals.weak_text_color());
    let accent = theme::accent(visuals);
    let fill = if latest {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    let painter = ui.painter();
    if !latest {
        let line = visuals.widgets.noninteractive.bg_stroke;
        painter.hline(rect.x_range(), rect.min.y, line);
    }
    painter.rect_filled(rect, if latest { 14.0 } else { 8.0 }, fill);
    if response.has_focus() || (latest && response.hovered()) {
        icons::focus_ring(painter, rect, visuals);
    }
    let medium = |size| FontId::new(size, FontFamily::Name(fonts::MEDIUM.into()));
    let (icon, left) = if latest { (32.0, 72.0) } else { (20.0, 44.0) };
    let center = rect.left_center() + egui::vec2(left / 2.0, 0.0);
    Icon::File.paint(painter, center, icon, if latest { accent } else { weak });
    let place = page.map(|page| {
        if latest {
            strings::continue_at(page)
        } else {
            strings::page_number(page)
        }
    });
    let end = if latest { 16.0 } else { 96.0 };
    let room = (rect.width() - left - end).max(40.0);
    let text = |text: String, font, color, y: f32| {
        let format = egui::TextFormat::simple(font, color);
        let mut job = egui::text::LayoutJob::single_section(text, format);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = painter.layout_job(job);
        painter.galley(rect.min + egui::vec2(left, y), galley, color);
    };
    if latest {
        let down = if place.is_some() { 0.0 } else { 12.0 };
        text(name, medium(18.0), strong, 18.0 + down);
        text(folders(path), FontId::proportional(13.0), weak, 44.0 + down);
        if let Some(place) = place {
            text(place, medium(13.0), accent, 68.0);
        }
    } else {
        text(name, medium(14.0), strong, 9.0);
        text(folders(path), FontId::proportional(12.0), weak, 30.0);
        if let Some(place) = place {
            let at = rect.right_center() - egui::vec2(12.0, 0.0);
            let font = FontId::proportional(13.0);
            painter.text(at, egui::Align2::RIGHT_CENTER, place, font, weak);
        }
    }
    response.on_hover_text(path).clicked()
}

/// What the shortcuts do, and their keys as written on this system.
fn shortcut_list(ctx: &egui::Context) -> Vec<(&'static str, String)> {
    let nth = |c: Command, n: usize| c.shortcuts().get(n).map(|s| ctx.format_shortcut(s));
    let one = |c: Command| nth(c, 0).unwrap_or_default();
    let two = |a: Command, b: Command| format!("{}   {}", one(a), one(b));
    let mut list = vec![
        (strings::DIALOG_TITLE.get(), one(Command::Open)),
        (
            strings::SWITCH_TAB.get(),
            two(Command::NextTab, Command::PreviousTab),
        ),
    ];
    if let (true, Some(next), Some(previous)) = (
        cfg!(target_os = "macos"),
        nth(Command::NextTab, 1),
        nth(Command::PreviousTab, 1),
    ) {
        list.push(("", format!("{next}   {previous}")));
    }
    list.extend([
        (strings::CLOSE_TAB.get(), one(Command::CloseTab)),
        (strings::PANEL.get(), one(Command::Panel)),
        (strings::SEARCH_HINT.get(), one(Command::Search)),
        (
            strings::SWITCH_HIT.get(),
            two(Command::NextHit, Command::PreviousHit),
        ),
        (
            strings::SWITCH_HIT_TYPING.get(),
            format!("Enter   {}", strings::SHIFT_ENTER),
        ),
        (strings::PAGE_HINT.get(), one(Command::GoToPage)),
        (strings::SCREENFUL.get(), strings::SCREENFUL_KEYS.into()),
        (strings::ENDS.get(), strings::ENDS_KEYS.into()),
        (strings::ZOOM.get(), two(Command::ZoomIn, Command::ZoomOut)),
        (strings::FIT_PAGE.get(), one(Command::FitPage)),
        (strings::ZOOM_ACTUAL.get(), one(Command::ActualSize)),
        (strings::FIT_WIDTH.get(), one(Command::FitWidth)),
        (strings::BOOKMARK_PAGE.get(), one(Command::Bookmark)),
        (strings::SELECT_ALL.get(), one(Command::SelectAll)),
        (strings::COPY.get(), one(Command::Copy)),
        (strings::PRINT_HINT.get(), one(Command::Print)),
        (strings::SETTINGS.get(), one(Command::Settings)),
        (strings::HELP.get(), one(Command::Help)),
    ]);
    list
}

/// Everything that moves goes by this time (D-030).
fn set_motion(ctx: &egui::Context, still: bool) {
    let time = if still {
        0.0
    } else {
        egui::Style::default().animation_time
    };
    ctx.all_styles_mut(|style| style.animation_time = time);
}

fn modal(ctx: &egui::Context, id: &str) -> egui::Modal {
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(16.0);
    egui::Modal::new(egui::Id::unique(id)).frame(frame)
}

fn medium(text: &str, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name(fonts::MEDIUM.into())))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    //! Drives the real app headlessly: synthetic input in, state out.

    use super::*;
    use crate::document::Quality;
    use crate::language::Language;
    use crate::view::View;

    #[derive(Debug)]
    struct Dropped(PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("Glimt reads files itself".into())
        }
    }

    struct Harness {
        ctx: egui::Context,
        frame: eframe::Frame,
        app: GlimtApp,
        /// Physical pixels per point and window size, as the OS reports them.
        size: egui::Vec2,
        /// Where pictures were drawn in the last frame.
        images: Vec<egui::Rect>,
        /// Texts of the last frame, where they are and what shows of them.
        texts: Vec<(String, egui::Rect, egui::Rect)>,
        /// What the last frames asked of the window.
        asked: Vec<ViewportCommand>,
        /// Last: dropped after the app.
        _finish: Finish,
    }

    /// No thread may be inside MuPDF when the test program ends (D-017).
    struct Finish;

    impl Drop for Finish {
        fn drop(&mut self) {
            glimt_core::finish_threads(Duration::from_secs(30));
        }
    }

    impl Harness {
        fn new(files: Vec<PathBuf>) -> Self {
            Self::with_store(files, Store::off())
        }

        fn with_store(files: Vec<PathBuf>, store: Store) -> Self {
            let ctx = egui::Context::default();
            let opts = LaunchOptions {
                started: Instant::now(),
                exit_after_first_frame: false,
                smoke_duration: None,
                smoke_screenshot: None,
                smoke_search: None,
                smoke_search_all: false,
                smoke_clipboard: None,
                measure_open: None,
                measure_scroll: false,
                measure_tabs: false,
                smoke_panel: None,
                smoke_look: None,
                smoke_menu: None,
                smoke_drop: None,
                smoke_print: None,
                files,
            };
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = GlimtApp::new(&cc, opts, store);
            // The same places to click on both systems. The menu bar has a
            // test of its own.
            app.fluent = false;
            // What a test does shows at once.
            ctx.all_styles_mut(|style| style.animation_time = 0.0);
            Self {
                ctx,
                frame: eframe::Frame::_new_kittest(),
                app,
                size: egui::vec2(800.0, 600.0),
                images: Vec::new(),
                texts: Vec::new(),
                asked: Vec::new(),
                _finish: Finish,
            }
        }

        fn step(&mut self, edit: impl FnOnce(&mut egui::RawInput)) {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                max_texture_side: Some(8192),
                ..Default::default()
            };
            edit(&mut input);
            let (app, frame) = (&mut self.app, &mut self.frame);
            let mut output = self.ctx.run_ui(input, |ui| eframe::App::ui(app, ui, frame));
            let images = output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    Some(m.calc_bounds())
                }
                egui::Shape::Rect(r) if r.brush.is_some() => Some(r.rect),
                _ => None,
            });
            self.images = images.collect();
            let texts = output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                    s.clip_rect,
                )),
                _ => None,
            });
            self.texts = texts.collect();
            for viewport in output.viewport_output.values_mut() {
                self.asked.append(&mut viewport.commands);
            }
            // Nothing is drawn; egui insists that texture uploads are handled.
            output.textures_delta.clear();
        }

        fn until(&mut self, what: &str, done: impl Fn(&GlimtApp) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(30);
            while !done(&self.app) {
                assert!(Instant::now() < deadline, "timed out waiting for: {what}");
                self.step(|_| {});
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn key(&mut self, key: Key) {
            self.shortcut(Modifiers::NONE, key);
        }

        fn shortcut(&mut self, modifiers: Modifiers, key: Key) {
            self.step(|i| {
                i.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                });
            });
        }

        fn command(&mut self, command: Command) {
            let shortcut = command.shortcuts()[0];
            self.shortcut(shortcut.modifiers, shortcut.logical_key);
        }

        fn type_text(&mut self, text: &str) {
            self.step(|i| i.events.push(egui::Event::Text(text.into())));
        }

        fn drop_file(&mut self, path: PathBuf) {
            self.step(|i| i.dropped_files.push(Arc::new(Dropped(path))));
        }

        fn doc(&self) -> &Document {
            self.app.tabs.current().expect("no document")
        }

        fn view(&self) -> &View {
            self.doc().view.as_ref().expect("no view")
        }

        fn until_sharp(&mut self) {
            self.until("sharp", |a| {
                a.tabs
                    .current()
                    .is_some_and(|d| d.quality == Quality::Sharp)
            });
        }
    }

    /// A document of `pages` empty A4 pages, removed at the end of the test.
    struct Pages(PathBuf);

    impl Pages {
        fn new(name: &str, pages: usize) -> Self {
            let mut data = String::from("%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\n");
            let kids: String = (0..pages).map(|i| format!("{} 0 R ", i + 3)).collect();
            data += &format!("endobj\n2 0 obj\n<< /Type /Pages /Kids [{kids}] /Count {pages} >>\n");
            for i in 0..pages {
                data += &format!(
                    "endobj\n{} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>\n",
                    i + 3
                );
            }
            data += "endobj\ntrailer\n<< /Root 1 0 R >>\n";
            let file = format!("glimt-{}-{name}.pdf", std::process::id());
            let path = std::env::temp_dir().join(file);
            std::fs::write(&path, data).unwrap();
            Self(path)
        }
    }

    impl Drop for Pages {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn core_file(path: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../glimt-core")
            .join(path)
    }

    fn plain() -> PathBuf {
        core_file("assets/selftest.pdf")
    }

    fn encrypted() -> PathBuf {
        core_file("tests/data/encrypted.pdf")
    }

    fn has_prompt(app: &GlimtApp) -> bool {
        app.opening
            .as_ref()
            .and_then(|d| d.password.as_ref())
            .is_some_and(|p| !p.submitted)
    }

    #[test]
    fn argument_file_is_shown_and_rerendered_after_resize() {
        let mut h = Harness::new(vec![plain()]);
        h.until("page", |a| a.tabs.current().is_some());
        assert_eq!(h.doc().quality, Quality::Sharp);
        let before = h.view().zoom();
        h.size = egui::vec2(1600.0, 1200.0);
        h.step(|_| {});
        assert!(h.view().zoom() > before * 1.9);
        assert_eq!(h.doc().quality, Quality::Blurry, "old tiles, stretched");
        h.until_sharp();
    }

    #[test]
    fn keyboard_scrolls_and_zooms() {
        let file = Pages::new("keys", 50);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until("page", |a| a.tabs.current().is_some());
        assert_eq!(h.view().page_count(), 50);
        assert_eq!(h.view().fit(), Fit::Width);

        h.key(Key::PageDown);
        h.until("scrolled", |a| {
            let view = a.tabs.current().and_then(|d| d.view.as_ref());
            view.is_some_and(|v| v.y() > 400.0)
        });
        h.key(Key::End);
        assert_eq!(h.view().current_page(), 49);
        h.until_sharp();
        h.key(Key::Home);
        assert_eq!(h.view().y(), 0.0);

        h.shortcut(Modifiers::COMMAND, Key::Num0);
        assert_eq!(h.view().fit(), Fit::Page);
        h.shortcut(Modifiers::COMMAND, Key::Num1);
        assert_eq!(h.view().zoom(), ACTUAL_SIZE);
        h.shortcut(Modifiers::COMMAND, Key::Plus);
        assert!((h.view().zoom() / ACTUAL_SIZE - 1.1).abs() < 1e-6);
        assert_eq!(h.ctx.zoom_factor(), 1.0, "the interface must not zoom");
        h.until_sharp();
    }

    #[test]
    fn go_to_page_with_the_keyboard() {
        let file = Pages::new("goto", 50);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until("page", |a| a.tabs.current().is_some());
        h.command(Command::GoToPage);
        h.step(|_| {});
        h.type_text("37");
        // Typing must not scroll or navigate by itself.
        assert_eq!(h.view().current_page(), 0);
        h.key(Key::Enter);
        assert_eq!(h.view().current_page(), 36);
        h.until_sharp();

        // Out of range goes to the last page; nonsense changes nothing.
        for (typed, page) in [("999", 49), ("x", 49), ("0", 0)] {
            h.command(Command::GoToPage);
            h.step(|_| {});
            h.type_text(typed);
            h.key(Key::Enter);
            assert_eq!(h.view().current_page(), page, "typed {typed}");
        }
    }

    fn searched(app: &GlimtApp) -> bool {
        app.tabs
            .current()
            .is_some_and(|d| !d.search.is_running() && d.search.reveal.is_none())
    }

    #[test]
    fn search_with_the_keyboard() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until("page", |a| a.tabs.current().is_some());
        h.shortcut(Modifiers::COMMAND, Key::F);
        h.step(|_| {});
        for part in ["av", "lopps", "vatten"] {
            h.type_text(part);
        }
        h.until("hits", searched);
        assert_eq!(h.doc().search.position(), (1, 6));
        // One match is divided over two lines.
        h.until("marks", |a| {
            a.tabs.current().is_some_and(|d| d.marks(0).len() == 3)
        });
        assert_eq!(h.view().current_page(), 0);

        // Enter goes on, and the field keeps the keyboard.
        for number in [2, 3] {
            h.key(Key::Enter);
            assert_eq!(h.doc().search.position().0, number);
        }
        h.until("second page", |a| {
            let view = a.tabs.current().and_then(|d| d.view.as_ref());
            view.is_some_and(|v| v.current_page() == 1)
        });
        h.shortcut(Modifiers::SHIFT, Key::Enter);
        assert_eq!(h.doc().search.position().0, 2);
        h.command(Command::NextHit);
        assert_eq!(h.doc().search.position().0, 3);
        h.command(Command::PreviousHit);
        assert_eq!(h.doc().search.position().0, 2);

        // Typing more searches anew, at once.
        h.type_text("xyz");
        h.until("no hits", |a| {
            searched(a) && a.tabs.current().is_some_and(|d| d.search.position().1 == 0)
        });
        assert!(h.doc().marks(0).is_empty());
        h.key(Key::Escape);
        assert!(!h.doc().search.open);
        h.step(|_| {});
        h.until_sharp();

        // The last query is selected when the panel is opened again.
        h.shortcut(Modifiers::COMMAND, Key::F);
        h.step(|_| {});
        assert_eq!(h.doc().search.input, "avloppsvattenxyz");
        h.type_text("pump");
        h.until("hits", |a| {
            searched(a) && a.tabs.current().is_some_and(|d| d.search.position().1 == 3)
        });
        assert_eq!(h.doc().search.input, "pump");
    }

    #[test]
    fn wheel_scrolls_and_pinch_zooms_at_the_pointer() {
        let file = Pages::new("wheel", 50);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until("page", |a| a.tabs.current().is_some());
        let pointer = egui::pos2(300.0, 400.0);
        h.step(|i| i.events.push(egui::Event::PointerMoved(pointer)));
        for _ in 0..5 {
            h.step(|i| {
                i.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -100.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Trackpad,
                    modifiers: Modifiers::NONE,
                });
            });
        }
        h.until("scrolled", |a| {
            let view = a.tabs.current().and_then(|d| d.view.as_ref());
            view.is_some_and(|v| v.y() > 300.0)
        });
        let before = h.view().zoom();
        h.step(|i| i.events.push(egui::Event::Zoom(1.5)));
        assert!((h.view().zoom() / before - 1.5).abs() < 1e-3);
        assert_eq!(h.view().fit(), Fit::Free);
    }

    #[test]
    fn wrong_then_right_password() {
        let mut h = Harness::new(vec![encrypted()]);
        h.until("prompt", has_prompt);
        h.step(|_| {}); // the field takes focus
        h.type_text("fel");
        h.key(Key::Enter);
        h.until("second prompt", |a| {
            has_prompt(a)
                && a.opening
                    .as_ref()
                    .and_then(|d| d.password.as_ref())
                    .is_some_and(|p| p.retry)
        });
        h.step(|_| {});
        h.type_text("glimt");
        h.key(Key::Enter);
        h.until("page", |a| a.tabs.current().is_some());
        assert_eq!(h.app.tabs.current().unwrap().name, "encrypted.pdf");
    }

    #[test]
    fn cancelled_password_keeps_the_open_document() {
        let mut h = Harness::new(vec![plain()]);
        h.until("page", |a| a.tabs.current().is_some());
        h.drop_file(encrypted());
        h.until("prompt", has_prompt);
        h.key(Key::Escape);
        assert!(h.app.opening.is_none());
        assert_eq!(h.app.tabs.current().unwrap().name, "selftest.pdf");
    }

    #[test]
    fn failed_open_keeps_the_open_document() {
        let mut h = Harness::new(vec![plain()]);
        h.until("page", |a| a.tabs.current().is_some());
        h.drop_file(core_file("Cargo.toml"));
        h.until("error", |a| a.error.is_some());
        assert_eq!(
            h.app.error.as_ref().unwrap().message,
            strings::open_error(&EngineError::NotPdf)
        );
        assert!(h.app.tabs.current().is_some());
        h.key(Key::Enter);
        assert!(h.app.error.is_none());
    }

    fn names(app: &mut GlimtApp) -> Vec<String> {
        app.tabs.iter_mut().map(|d| d.name.clone()).collect()
    }

    fn until_tabs(h: &mut Harness, count: usize) {
        h.until("tabs", |a| a.tabs.len() == count && a.opening.is_none());
    }

    fn button(at: egui::Pos2, pressed: bool, modifiers: Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        }
    }

    impl Harness {
        fn press(&mut self, at: egui::Pos2) {
            self.step(|i| i.events.push(egui::Event::PointerMoved(at)));
            self.step(|i| i.events.push(button(at, true, Modifiers::NONE)));
        }

        fn move_to(&mut self, at: egui::Pos2) {
            self.step(|i| i.events.push(egui::Event::PointerMoved(at)));
        }

        fn release(&mut self, at: egui::Pos2) {
            self.step(|i| i.events.push(button(at, false, Modifiers::NONE)));
        }

        fn click(&mut self, at: egui::Pos2) {
            self.press(at);
            self.release(at);
        }

        /// Where a place on a page is in the window, with the rows of tabs
        /// and tools above the pages.
        fn on_screen(&self, page: usize, (x, y): (f32, f32)) -> egui::Pos2 {
            let placed = self.view().place(page);
            let zoom = self.view().zoom();
            let top = f64::from(self.size.y - self.view().viewport().y);
            let left = f64::from(self.size.x - self.view().viewport().x);
            egui::pos2(
                (left + placed.x + f64::from(x) * zoom) as f32,
                (top + placed.y + f64::from(y) * zoom) as f32,
            )
        }

        /// Presses Ctrl/Cmd+C and returns what is put on the clipboard.
        fn copied(&mut self) -> Option<String> {
            self.copied_after(egui::Event::Copy)
        }

        fn copied_after(&mut self, event: egui::Event) -> Option<String> {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut events = vec![event];
            while Instant::now() < deadline {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                    max_texture_side: Some(8192),
                    events: std::mem::take(&mut events),
                    ..Default::default()
                };
                let (app, frame) = (&mut self.app, &mut self.frame);
                let mut output = self.ctx.run_ui(input, |ui| eframe::App::ui(app, ui, frame));
                output.textures_delta.clear();
                for command in output.platform_output.commands {
                    if let egui::OutputCommand::CopyText(text) = command {
                        return Some(text);
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            None
        }
    }

    #[test]
    fn tabs_open_switch_move_and_close() {
        let files: Vec<_> = ["a", "b", "c"].map(|n| Pages::new(n, 30)).into();
        let paths: Vec<_> = files.iter().map(|f| f.0.clone()).collect();
        let mut h = Harness::new(paths.clone());
        until_tabs(&mut h, 3);
        let all = names(&mut h.app);
        assert!(all[0].ends_with("-a.pdf") && all[2].ends_with("-c.pdf"));
        assert_eq!(h.app.tabs.active(), 2);

        // Each tab keeps its place, and gives back its textures.
        h.app.tabs.current_mut().unwrap().go_to_page(20);
        h.step(|_| {});
        h.until_sharp();
        let full = h.doc().texture_bytes();
        h.shortcut(Modifiers::CTRL, Key::Tab);
        assert_eq!(h.app.tabs.active(), 0);
        let hidden = h.app.tabs.iter_mut().nth(2).unwrap().texture_bytes();
        assert!(hidden > 0 && hidden < full, "{hidden} of {full}");
        h.until_sharp();
        h.shortcut(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab);
        assert_eq!((h.app.tabs.active(), h.view().current_page()), (2, 20));
        h.until_sharp();

        // Opening an open file shows its tab.
        h.drop_file(paths[1].clone());
        h.until("second", |a| a.tabs.active() == 1);
        assert_eq!(h.app.tabs.len(), 3);

        // Drag the second tab to the first place; it stays active.
        h.step(|_| {});
        let first = h.app.tabs.place(0);
        let tab = |n: f32| first.left_center() + egui::vec2(first.width() * n + 60.0, 0.0);
        h.press(tab(1.0));
        h.move_to(tab(0.5));
        h.move_to(tab(0.0));
        h.release(tab(0.0));
        let moved = names(&mut h.app);
        assert_eq!(moved, [&all[1], &all[0], &all[2]].map(Clone::clone));
        assert_eq!(h.app.tabs.active(), 0);

        // A click on another tab, and on its cross.
        h.click(tab(1.0));
        assert_eq!(h.app.tabs.active(), 1);
        h.step(|_| {});
        h.click(h.app.tabs.place(1).right_center() - egui::vec2(20.0, 0.0));
        assert_eq!(names(&mut h.app), [&all[1], &all[2]].map(Clone::clone));
        assert_eq!(h.app.tabs.active(), 1);
        h.shortcut(Modifiers::COMMAND, Key::W);
        h.shortcut(Modifiers::COMMAND, Key::W);
        assert!(h.app.tabs.current().is_none());
        h.step(|_| {});
    }

    #[test]
    fn tabs_that_do_not_fit_can_be_listed_and_scrolled_to() {
        let files: Vec<_> = (0..12)
            .map(|n| Pages::new(&format!("many{n:02}"), 1))
            .collect();
        let mut h = Harness::new(files.iter().map(|f| f.0.clone()).collect());
        until_tabs(&mut h, 12);
        // The row glides to the tab that is shown.
        for _ in 0..60 {
            h.step(|_| {});
        }
        // The last tab is active and shows whole, the first does not.
        let row = 0.0..h.size.x;
        assert_eq!(h.app.tabs.active(), 11);
        assert!(row.contains(&h.app.tabs.place(11).max.x));
        let hidden = h.app.tabs.place(0).min.x;
        assert!(hidden < 0.0, "{hidden}");

        // An ordinary wheel moves the row.
        let over = h.app.tabs.place(11).center();
        h.move_to(over);
        for _ in 0..40 {
            h.step(|i| {
                i.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 60.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::NONE,
                });
            });
        }
        assert!(h.app.tabs.place(0).min.x > hidden + 100.0);
        assert_eq!(h.app.tabs.active(), 11);

        // The button after the tabs lists them all, also in Windows style.
        for (fluent, wanted) in [(false, 9), (true, 10)] {
            h.app.fluent = fluent;
            h.step(|_| {});
            h.step(|_| {});
            let buttons = if fluent { 4.0 } else { 3.0 };
            let step = icons::BUTTON + 6.0;
            let x = h.size.x - FLOAT - buttons * step - icons::BUTTON / 2.0;
            h.click(egui::pos2(x, h.app.top.height / 2.0));
            h.step(|_| {});
            h.step(|_| {});
            assert!(egui::Popup::is_any_open(&h.ctx), "fluent {fluent}");
            let name = format!("many{wanted:02}");
            let below = h.app.top.height;
            let row = h.texts.iter().find(|(text, at, clip)| {
                text.contains(&name) && at.min.y > below && clip.contains(at.center())
            });
            let at = row.expect("no such row").1.center();
            h.click(at);
            assert_eq!(h.app.tabs.active(), wanted);
            h.step(|_| {});
            assert!(!egui::Popup::is_any_open(&h.ctx));
        }

        // With few left there is no such button.
        while h.app.tabs.len() > 3 {
            h.shortcut(Modifiers::COMMAND, Key::W);
        }
        h.step(|_| {});
        assert!(h.app.tabs.fit(400.0));
    }

    #[test]
    fn a_bad_file_does_not_stop_the_rest() {
        let files = vec![plain(), core_file("Cargo.toml"), encrypted()];
        let mut h = Harness::new(files);
        h.until("error", |a| a.error.is_some());
        assert_eq!(h.app.tabs.len(), 1);
        h.key(Key::Enter);
        h.until("prompt", has_prompt);
        h.key(Key::Escape);
        until_tabs(&mut h, 1);
        assert!(h.app.queue.is_empty());
    }

    fn text_known(app: &GlimtApp) -> bool {
        app.tabs.current().is_some_and(|d| d.knows_text(0))
    }

    #[test]
    fn select_and_copy_with_the_pointer() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        until_tabs(&mut h, 1);
        h.until("text", text_known);
        let (first, whole) = h.doc().first_line(0).unwrap();
        assert!(whole.starts_with("Avloppsvatten leds"), "{whole}");
        let (l, t, r, b) = first;
        let (start, end) = (
            h.on_screen(0, (l + 1.0, (t + b) / 2.0)),
            h.on_screen(0, (r - 1.0, (t + b) / 2.0)),
        );

        // A plain click selects nothing.
        h.click(start);
        assert_eq!(h.doc().selection, None);
        // Dragging over the line, both ways.
        for (from, to) in [(start, end), (end, start)] {
            h.press(from);
            h.move_to(from + (to - from) / 2.0);
            h.move_to(to);
            h.release(to);
            assert_eq!(h.copied().as_deref(), Some(whole.as_str()));
            std::thread::sleep(Duration::from_millis(500));
        }
        // Two clicks select the word, three the line.
        h.click(start);
        assert_eq!(h.doc().selection, None);
        h.click(start);
        assert_eq!(h.copied().as_deref(), Some("Avloppsvatten"));
        h.click(start);
        assert_eq!(h.copied().as_deref(), Some(whole.as_str()));
        h.key(Key::Escape);
        assert_eq!(h.doc().selection, None);

        // Everything, also pages that have not been on screen.
        h.shortcut(Modifiers::COMMAND, Key::A);
        let all = h.copied().unwrap();
        assert_eq!(all.matches("Avloppsvatten leds").count(), 3);
    }

    /// Two pages with a table of contents, and links on the first page to
    /// the second and to `address`.
    fn linked(name: &str, address: &str) -> Pages {
        let data = format!(
            "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R /Outlines 7 0 R >>\nendobj\n\
             2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n\
             3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842]\n\
             /Annots [5 0 R 6 0 R] >>\nendobj\n\
             4 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >>\nendobj\n\
             5 0 obj\n<< /Type /Annot /Subtype /Link /Rect [100 700 200 742]\n\
             /Dest [4 0 R /XYZ 0 800 0] >>\nendobj\n\
             6 0 obj\n<< /Type /Annot /Subtype /Link /Rect [300 700 400 742]\n\
             /A << /S /URI /URI ({address}) >> >>\nendobj\n\
             7 0 obj\n<< /First 8 0 R /Last 8 0 R >>\nendobj\n\
             8 0 obj\n<< /Title (Andra sidan) /Dest [4 0 R /Fit] >>\nendobj\n\
             trailer\n<< /Root 1 0 R >>\n"
        );
        let file = Pages::new(name, 1);
        std::fs::write(&file.0, data).unwrap();
        file
    }

    fn has_links(app: &GlimtApp) -> bool {
        app.tabs.current().is_some_and(|d| d.link_count(0) == 2)
    }

    impl Harness {
        fn right_click(&mut self, at: egui::Pos2) {
            self.step(|i| i.events.push(egui::Event::PointerMoved(at)));
            for pressed in [true, false] {
                self.step(|i| {
                    i.events.push(egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                });
            }
            for _ in 0..3 {
                self.step(|_| {});
            }
        }
    }

    #[test]
    fn a_right_click_on_selected_text() {
        for fluent in [false, true] {
            let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
            h.app.fluent = fluent;
            until_tabs(&mut h, 1);
            h.until("text", text_known);
            let ((l, t, r, b), _) = h.doc().first_line(0).unwrap();
            let word = h.on_screen(0, (l + 5.0, (t + b) / 2.0));
            let beside = h.on_screen(0, (r + 100.0, (t + b) / 2.0));

            // On the page: nothing to copy, and no link.
            h.right_click(beside);
            assert!(h.text(&strings::SELECT_ALL).is_some());
            assert!(h.text(&strings::MENU_COPY).is_none());
            // A click elsewhere only closes it.
            h.click(word);
            h.step(|_| {});
            assert!(h.app.context.is_none() && !egui::Popup::is_any_open(&h.ctx));
            assert_eq!(h.doc().selection, None);
            std::thread::sleep(Duration::from_millis(500));

            h.click(word);
            h.click(word);
            let selection = h.doc().selection;
            assert!(selection.is_some());
            h.right_click(word);
            assert_eq!(h.doc().selection, selection);
            assert!(h.text(&strings::SELECT_ALL).is_none());
            // Escape closes the menu, not the selection.
            h.key(Key::Escape);
            h.step(|_| {});
            assert!(h.app.context.is_none());
            assert_eq!(h.doc().selection, selection);

            // Beside the text it can still be copied. A second click moves
            // the menu.
            h.right_click(beside);
            assert!(h.text(&strings::MENU_COPY).is_some());
            h.right_click(word);
            assert!(h.text(&strings::SELECT_ALL).is_none());
            h.click_text(&strings::SEARCH_SELECTED);
            assert!(h.app.context.is_none());
            assert_eq!(h.app.panel, Some(Panel::Search));
            h.until("hits", searched);
            assert_eq!(h.doc().search.input, "Avloppsvatten");
            assert_eq!(h.doc().search.position().1, 6);
        }
    }

    #[test]
    fn a_right_click_on_the_page() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until_sharp();
        let at = egui::pos2(400.0, 400.0);
        h.right_click(at);
        // The page stays where it is under an open menu.
        let y = h.view().y();
        h.key(Key::PageDown);
        h.step(|_| {});
        assert_eq!(h.view().y(), y);
        h.click_text(&strings::FIT_PAGE);
        assert_eq!(h.view().fit(), Fit::Page);
        // Of the document, also while the search field has the keyboard.
        h.command(Command::Search);
        h.step(|_| {});
        h.right_click(at);
        h.click_text(&strings::SELECT_ALL);
        assert!(h.doc().selection.is_some());
        // Another tab does not inherit the menu.
        h.right_click(at);
        assert!(h.app.context.is_some());
        h.drop_file(plain());
        until_tabs(&mut h, 2);
        assert!(h.app.context.is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ctrl_and_a_click_is_a_right_click() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        until_tabs(&mut h, 1);
        h.shortcut(Modifiers::COMMAND, Key::A);
        let selection = h.doc().selection;
        let at = egui::pos2(400.0, 400.0);
        h.move_to(at);
        for pressed in [true, false] {
            h.step(|i| {
                i.events
                    .push(egui::Event::ModifiersChanged(Modifiers::CTRL));
                i.events.push(button(at, pressed, Modifiers::CTRL));
            });
        }
        assert!(h.app.context.is_some());
        assert_eq!(h.doc().selection, selection);
    }

    #[test]
    fn a_right_click_on_links() {
        let file = linked("menu", "https://example.com/sida");
        let mut h = Harness::new(vec![file.0.clone()]);
        until_tabs(&mut h, 1);
        h.until("links", has_links);
        let outside = h.on_screen(0, (350.0, 120.0));
        h.right_click(outside);
        assert!(h.app.leaving.is_none() && h.text(&strings::COPY_LINK).is_some());
        assert!(h.text(&strings::FIT_PAGE).is_none());
        // Asks first, like a click.
        h.click_text(&strings::FOLLOW_LINK);
        assert!(matches!(&h.app.leaving, Some(Leaving::Ask(_))));
        h.step(|_| {});
        h.key(Key::Escape);
        h.step(|_| {});

        h.right_click(outside);
        let at = h.text(&strings::COPY_LINK).unwrap();
        h.press(at);
        let release = button(at, false, Modifiers::NONE);
        assert_eq!(
            h.copied_after(release).as_deref(),
            Some("https://example.com/sida")
        );

        h.right_click(h.on_screen(0, (150.0, 120.0)));
        assert!(h.text(&strings::COPY_LINK).is_none());
        h.click_text(&strings::go_to_page(2));
        assert_eq!(h.view().current_page(), 1);
    }

    #[test]
    fn links_inside_and_out_of_the_document() {
        let file = linked("links", "https://example.com/sida");
        let mut h = Harness::new(vec![file.0.clone()]);
        until_tabs(&mut h, 1);
        h.until("links", has_links);
        h.click(h.on_screen(0, (350.0, 120.0)));
        let Some(Leaving::Ask(address)) = &h.app.leaving else {
            panic!("not asked");
        };
        assert_eq!(address.as_str(), "https://example.com/sida");
        // Escape declines; nothing is opened without a click on "Öppna".
        h.step(|_| {});
        h.key(Key::Escape);
        h.step(|_| {});
        assert!(h.app.leaving.is_none());

        h.click(h.on_screen(0, (150.0, 120.0)));
        assert_eq!(h.view().current_page(), 1);

        let file = linked("blocked", "file:///bin/sh");
        h.drop_file(file.0.clone());
        until_tabs(&mut h, 2);
        h.until("links", has_links);
        h.click(h.on_screen(0, (350.0, 120.0)));
        assert!(matches!(&h.app.leaving, Some(Leaving::Blocked(_))));
    }

    #[test]
    fn side_panel_shows_pages_contents_and_search() {
        let file = linked("panel", "https://example.com/");
        let mut h = Harness::new(vec![file.0.clone()]);
        until_tabs(&mut h, 1);
        h.until_sharp();
        h.shortcut(Modifiers::COMMAND, Key::B);
        assert_eq!(h.app.panel, Some(Panel::Pages));
        h.step(|_| {});
        // The second thumbnail is below the first.
        h.click(egui::pos2(108.0, 54.0 + 184.0 + 80.0));
        assert_eq!(h.view().current_page(), 1);

        h.until("contents", |a| {
            a.tabs.current().is_some_and(|d| d.outline.is_some())
        });
        h.app.tabs.current_mut().unwrap().go_to_page(0);
        h.app.set_panel(Some(Panel::Outline));
        h.step(|_| {});
        h.step(|_| {});
        h.click(egui::pos2(120.0, 54.0 + 13.0));
        assert_eq!(h.view().current_page(), 1, "clicked the entry");

        // Search takes over the panel and gives it back.
        h.shortcut(Modifiers::COMMAND, Key::F);
        assert_eq!(h.app.panel, Some(Panel::Search));
        assert!(h.doc().search.open);
        h.key(Key::Escape);
        assert_eq!(h.app.panel, Some(Panel::Outline));
        assert!(!h.doc().search.open);
        h.shortcut(Modifiers::COMMAND, Key::B);
        assert_eq!(h.app.panel, None);
    }

    #[test]
    fn bookmarks_are_added_named_and_removed() {
        let file = Pages::new("bookmarks", 9);
        let dir = Dir::new("bookmarks");
        let mut h = Harness::with_store(vec![file.0.clone()], dir.store());
        h.until_sharp();
        let status = |h: &Harness| h.app.status(false, false);
        h.command(Command::Bookmark);
        assert!(status(&h).is_checked(Command::Bookmark));
        h.app.tabs.current_mut().unwrap().go_to_page(4);
        h.step(|_| {});
        assert!(!status(&h).is_checked(Command::Bookmark));

        // From the menu, on the page that is pointed at.
        h.right_click(egui::pos2(400.0, 300.0));
        h.click_text(&strings::ADD_BOOKMARK);
        let marked = |h: &Harness| h.doc().marks.keys().copied().collect::<Vec<_>>();
        assert_eq!(marked(&h), [0, 4]);

        // The third icon shows them. One goes to its page.
        h.app.set_panel(Some(Panel::Pages));
        h.step(|_| {});
        let button = 12.0 + (panel::WIDTH - 24.0) * 5.0 / 8.0;
        h.click(egui::pos2(button, h.app.top.height / 2.0));
        assert_eq!(h.app.panel, Some(Panel::Bookmarks));
        h.click_text(&strings::page_number(1));
        assert_eq!(h.view().current_page(), 0);

        // The pencil: a name, which Escape would have left alone.
        let rename = |h: &mut Harness, row: &str, typed: &str, end: Key| {
            h.step(|_| {});
            let y = h.text(row).unwrap().y;
            h.click(egui::pos2(panel::WIDTH - 12.0 - 46.0, y));
            for _ in 0..2 {
                h.step(|_| {});
            }
            assert!(h.doc().renaming.is_some());
            h.type_text(typed);
            h.key(end);
            h.step(|_| {});
            assert!(h.doc().renaming.is_none());
        };
        rename(&mut h, &strings::page_number(1), " Pumpar ", Key::Enter);
        assert_eq!(h.doc().marks[&0], "Pumpar");
        rename(&mut h, "Pumpar", "fel", Key::Escape);
        assert_eq!(h.doc().marks[&0], "Pumpar");
        assert_eq!(h.app.panel, Some(Panel::Bookmarks));

        // Removed by mistake: the name comes back with it.
        h.command(Command::Bookmark);
        assert_eq!(marked(&h), [4]);
        h.command(Command::Bookmark);
        assert_eq!(h.doc().marks[&0], "Pumpar");
        // The cross.
        h.step(|_| {});
        let y = h.text(&strings::page_number(5)).unwrap().y;
        h.click(egui::pos2(panel::WIDTH - 12.0 - 18.0, y));
        assert_eq!(marked(&h), [0]);
        eframe::App::on_exit(&mut h.app);
        drop(h);

        // There the next time, but not in the file.
        let mut h = Harness::with_store(vec![file.0.clone()], dir.store());
        h.until_sharp();
        assert_eq!(h.doc().marks[&0], "Pumpar");
        let kept = std::fs::read_to_string(dir.0.join("glimt.conf")).unwrap();
        let line = kept.lines().find(|l| l.starts_with("bookmark ")).unwrap();
        assert!(line.ends_with(" Pumpar") && !line.contains("bookmarks.pdf"));

        // Cleared with the history, but only after a question.
        h.command(Command::Settings);
        h.click_text(&strings::SETTINGS_PRIVACY);
        h.click_text(&strings::CLEAR_HISTORY);
        assert_eq!(marked(&h), [0]);
        h.click_text(&strings::CLEAR_ANYWAY);
        assert!(marked(&h).is_empty() && h.app.store.bookmark_count() == 0);
    }

    /// A job that no system prints, so that the test decides how it goes.
    fn job(h: &mut Harness) -> Arc<Job> {
        let printer = h.doc().printer().unwrap();
        let job = Job::new(printer, (0, 3), false, None, h.ctx.clone());
        h.app.printing = Some(job.clone());
        job
    }

    #[test]
    fn the_window_waits_for_what_is_being_printed() {
        language::choose(Some(language::Language::Swedish));
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until_sharp();
        let job = job(&mut h);
        h.step(|_| {});
        assert!(!h.app.status(false, false).is_enabled(Command::Print));
        job.set_phase(Phase::Printing { page: 2, of: 3 });
        h.step(|_| {});
        h.step(|_| {});
        assert!(h.text("Skriver ut sida 2 av 3").is_some());
        // The pages still come, though the tab is gone.
        h.command(Command::CloseTab);
        assert_eq!(h.app.tabs.len(), 0);
        let mut strips = 0;
        let count = |_| {
            strips += 1;
            Ok(())
        };
        let detail = glimt_core::Detail::Preview;
        job.draw(1, glimt_core::PageSize::A4, detail, count)
            .unwrap();
        assert_eq!(strips, 1);

        let close = |i: &mut egui::RawInput| {
            let viewport = i.viewports.entry(egui::ViewportId::ROOT).or_default();
            viewport.events.push(egui::ViewportEvent::Close);
        };
        h.asked.clear();
        h.step(close);
        assert!(h.asked.contains(&ViewportCommand::CancelClose));
        h.step(|_| {});
        h.step(|_| {});
        assert!(h.text("Utskriften är inte klar").is_some());
        h.asked.clear();
        job.set_phase(Phase::Ended(Ok(())));
        h.step(|_| {});
        assert!(h.asked.contains(&ViewportCommand::Close));
        assert!(h.app.printing.is_none() && h.app.error.is_none());
    }

    #[test]
    fn printing_that_goes_wrong_is_told_of() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until_sharp();
        // A page that does not exist cannot be drawn.
        let job = job(&mut h);
        let detail = glimt_core::Detail::Paper(None);
        job.draw(98, glimt_core::PageSize::A4, detail, |_| Ok(()))
            .unwrap();
        job.set_phase(Phase::Ended(Ok(())));
        h.step(|_| {});
        let error = h.app.error.take().unwrap();
        assert!(error.message.contains("99"), "{}", error.message);
        // The reader stopped it: nothing to tell.
        let job = self::job(&mut h);
        job.cancel();
        job.set_phase(Phase::Ended(Err("stopped".into())));
        h.step(|_| {});
        assert!(h.app.printing.is_none() && h.app.error.is_none());
        // There is no window here for the system to put its dialog in.
        h.command(Command::Print);
        assert!(h.app.printing.is_none());
        assert!(h.app.error.take().is_some());
        h.app.store.state.locks.print = true;
        h.command(Command::Print);
        let error = h.app.error.take().unwrap();
        assert_eq!(error.title, strings::PRINT_LOCKED.get());
    }

    #[test]
    fn the_icons_of_the_side_panel_say_their_names() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        h.app.set_panel(Some(Panel::Pages));
        for (n, name) in [
            strings::PANEL_PAGES,
            strings::PANEL_OUTLINE,
            strings::BOOKMARKS,
            strings::SEARCH,
        ]
        .iter()
        .enumerate()
        {
            let x = 12.0 + (panel::WIDTH - 24.0) * (n as f32 + 0.5) / 4.0;
            h.move_to(egui::pos2(x, h.app.top.height / 2.0));
            let shown = (0..200).any(|_| {
                h.step(|_| {});
                h.text(name).is_some()
            });
            assert!(shown, "{}", name.get());
        }
    }

    #[test]
    fn some_bookmarks_last_as_long_as_the_tab() {
        let file = Pages::new("unkept", 3);
        let contents = std::fs::read(&file.0).unwrap();
        let mut h = Harness::new(Vec::new());
        let ctx = h.ctx.clone();
        h.app.receive(attachment("Bilaga.pdf", Ok(contents)), &ctx);
        until_tabs(&mut h, 1);
        h.app.set_panel(Some(Panel::Bookmarks));
        h.command(Command::Bookmark);
        h.step(|_| {});
        assert_eq!(h.doc().marks.len(), 1);
        assert!(h.app.store.state.bookmarks.is_empty());

        // The same where the organisation does not want them kept.
        h.app.store.state.locks.bookmarks = true;
        h.drop_file(file.0.clone());
        until_tabs(&mut h, 2);
        h.command(Command::Bookmark);
        h.step(|_| {});
        assert_eq!(h.doc().marks.len(), 1);
        assert!(h.app.store.state.bookmarks.is_empty());
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let name = format!("glimt-app-{}-{name}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn store(&self) -> Store {
            Store::open_in(&self.0, true)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_session_comes_back() {
        let dir = Dir::new("session");
        let files: Vec<_> = ["s1", "s2", "s3"].map(|n| Pages::new(n, 30)).into();
        let paths: Vec<_> = files.iter().map(|f| f.0.clone()).collect();
        let mut h = Harness::with_store(paths.clone(), dir.store());
        until_tabs(&mut h, 3);
        let all = names(&mut h.app);
        h.shortcut(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab);
        let doc = h.app.tabs.current_mut().unwrap();
        doc.go_to_page(20);
        doc.zoom_to(1.7);
        h.app.set_panel(Some(Panel::Outline));
        h.app.store.state.choices.theme = ThemePreference::Dark;
        h.step(|_| {});
        eframe::App::on_exit(&mut h.app);
        drop(h);

        let mut h = Harness::with_store(Vec::new(), dir.store());
        h.until("active tab", |a| a.tabs.current().is_some());
        assert_eq!(h.doc().name, all[1], "the active one is opened first");
        until_tabs(&mut h, 3);
        assert_eq!((names(&mut h.app), h.app.tabs.active()), (all.clone(), 1));
        assert_eq!(h.view().current_page(), 20);
        assert!((h.view().zoom() - 1.7).abs() < 1e-9);
        assert_eq!(h.app.panel, Some(Panel::Outline));
        assert_eq!(h.ctx.theme(), egui::Theme::Dark);
        assert_eq!(h.app.look.mode, PageMode::Inverted);
        // The others are not rendered until they are shown.
        assert_eq!(h.app.tabs.iter().next().unwrap().texture_bytes(), 0);
        h.shortcut(Modifiers::CTRL, Key::Tab);
        h.until_sharp();
        assert_eq!(h.view().current_page(), 0);
        eframe::App::on_exit(&mut h.app);
        drop(h);

        // A file given at the start is what is shown. One tab's file is
        // gone, another has changed.
        std::fs::remove_file(&paths[0]).unwrap();
        let mut data = std::fs::read(&paths[1]).unwrap();
        data.extend(b"\n% changed\n");
        std::fs::write(&paths[1], data).unwrap();
        let new = Pages::new("s4", 3);
        let mut h = Harness::with_store(vec![new.0.clone()], dir.store());
        h.until("lost", |a| a.error.is_some());
        assert_eq!(h.app.tabs.len(), 3);
        assert!(h.doc().name.ends_with("-s4.pdf"));
        assert!(h.app.error.as_ref().unwrap().message.contains("-s1.pdf"));
        h.key(Key::Enter);
        h.app.tab_action(TabAction::Select(0), &h.ctx.clone());
        h.until_sharp();
        assert_eq!(h.doc().name, all[1]);
        assert_eq!(h.view().current_page(), 0, "another version of the file");
    }

    #[test]
    fn a_crash_while_reopening_is_not_repeated() {
        let dir = Dir::new("crash");
        let file = Pages::new("crash", 3);
        let mut store = dir.store();
        store.state.tabs = vec![file.0.to_str().unwrap().into()];
        // As left behind by a run that never got further.
        store.state.restoring = true;
        store.finish();

        let mut h = Harness::with_store(Vec::new(), dir.store());
        for _ in 0..20 {
            h.step(|_| {});
        }
        assert!(h.app.opening.is_none() && h.app.tabs.len() == 0);
        assert_eq!(h.app.held_back.len(), 1);
        eframe::App::on_exit(&mut h.app);
        drop(h);

        // Reopened when asked for; the mark is there until it went well.
        let mut h = Harness::with_store(Vec::new(), dir.store());
        until_tabs(&mut h, 1);
        h.step(|_| {});
        assert!(h.app.store.state.restoring);
        assert!(h.app.held_back.is_empty());
    }

    #[test]
    fn page_modes_follow_the_theme_unless_chosen() {
        let mut h = Harness::new(vec![plain()]);
        until_tabs(&mut h, 1);
        for (theme, pages, expected) in [
            (ThemePreference::Light, None, PageMode::Normal),
            (ThemePreference::Dark, None, PageMode::Inverted),
            (
                ThemePreference::Dark,
                Some(PageMode::Sepia),
                PageMode::Sepia,
            ),
            (
                ThemePreference::Light,
                Some(PageMode::Inverted),
                PageMode::Inverted,
            ),
        ] {
            h.ctx.set_theme(theme);
            h.app.store.state.choices.pages = pages;
            let before = h.doc().texture_bytes();
            h.step(|_| {});
            h.step(|_| {});
            assert_eq!(h.app.look.mode, expected);
            // Nothing is rendered again.
            assert_eq!(h.doc().quality, Quality::Sharp);
            assert_eq!(h.doc().texture_bytes(), before);
        }
    }

    #[test]
    fn every_choice_in_the_look_menu_works() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        let mut seen = Vec::new();
        // The last button of the bar; then down through the open menu.
        let look = egui::pos2(800.0 - FLOAT - 16.0, BAR / 2.0);
        for y in (52..360).step_by(8) {
            h.click(look);
            h.step(|_| {});
            h.click(egui::pos2(look.x - 60.0, y as f32));
            h.step(|_| {});
            let state = &h.app.store.state;
            assert_eq!(h.ctx.options(|o| o.theme_preference), state.choices.theme);
            let now = (state.choices.pages, state.choices.theme);
            if seen.last() != Some(&now) {
                seen.push(now);
            }
            h.key(Key::Escape);
        }
        for pages in [PageMode::Normal, PageMode::Inverted, PageMode::Sepia] {
            assert!(
                seen.iter().any(|s| s.0 == Some(pages)),
                "{pages:?}: {seen:?}"
            );
        }
        for theme in [ThemePreference::Light, ThemePreference::Dark] {
            assert!(seen.iter().any(|s| s.1 == theme), "{theme:?}: {seen:?}");
        }
    }

    #[test]
    fn help_opens_and_closes_with_the_keyboard() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        for close in [Key::F1, Key::Escape] {
            h.key(Key::F1);
            assert!(h.app.help);
            // It takes the keyboard from the document.
            let before = h.view().zoom();
            h.shortcut(Modifiers::COMMAND, Key::Plus);
            assert_eq!(h.view().zoom(), before);
            h.key(close);
            assert!(!h.app.help, "{close:?}");
        }
    }

    impl Harness {
        /// Where a text is that shows, the topmost if there are more.
        fn text(&self, wanted: &str) -> Option<egui::Pos2> {
            let found = self.texts.iter().rev();
            let mut found = found.filter(|(t, at, clip)| t == wanted && clip.contains(at.center()));
            found.next().map(|(_, at, _)| at.center())
        }

        fn click_text(&mut self, wanted: &str) {
            for _ in 0..3 {
                self.step(|_| {});
            }
            let at = self.text(wanted);
            self.click(at.unwrap_or_else(|| panic!("no {wanted:?}")));
            self.step(|_| {});
        }
    }

    /// Similar words are marked and can be stepped to, but only until whole
    /// words are asked for.
    #[test]
    fn similar_words_are_found_and_marked() {
        use crate::search::Mark;
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until_sharp();
        h.command(Command::Search);
        h.type_text("avloppsvattnet");
        h.until("similar", |a| {
            searched(a) && a.tabs.current().is_some_and(|d| !d.marks(0).is_empty())
        });
        let search = &h.doc().search;
        assert_eq!((search.position().1, search.similar()), (0, 6));
        let marks = h.doc().marks(0);
        assert!(marks.iter().any(|(_, m)| *m == Mark::Chosen));
        assert!(marks.iter().any(|(_, m)| *m == Mark::Similar));
        assert!(h.text("Liknande (6)").is_some());
        h.key(Key::Enter);
        h.until("stepped", searched);
        h.step(|_| {});
        assert!(h.text("Inga exakta · liknande 2 av 6").is_some());
        h.click_text(&strings::WHOLE_WORDS);
        h.until("whole words", |a| {
            searched(a) && a.tabs.current().is_some_and(|d| d.search.similar() == 0)
        });
    }

    #[test]
    fn all_tabs_are_searched_together() {
        let file = core_file("tests/data/search.pdf");
        let copy = std::env::temp_dir().join(format!("glimt-{}-copy.pdf", std::process::id()));
        std::fs::copy(&file, &copy).unwrap();
        let empty = Pages::new("no-text", 3);
        let mut h = Harness::new(vec![file, empty.0.clone(), copy.clone()]);
        h.until("tabs", |a| a.tabs.len() == 3 && a.queue.is_empty());
        let all = |a: &GlimtApp| {
            a.tabs
                .iter()
                .all(|d| d.search.open && !d.search.is_running())
        };
        let active = |h: &Harness| h.app.tabs.active();
        let first = active(&h);
        h.command(Command::Search);
        h.type_text("avloppsvatten");
        h.until("one", searched);
        assert_eq!(h.app.tabs.iter().filter(|d| d.search.open).count(), 1);
        assert!(h.text("1 av 6").is_some());

        h.click_text(&strings::SCOPE_ALL);
        h.until("all", |a| {
            all(a) && a.tabs.iter().any(|d| d.search.indexed == Some(0))
        });
        h.step(|_| {});
        // The last tab is shown, and those before it have six.
        assert!(h.text("7 av 12").is_some());
        assert!(h.text("1 dokument saknar text att söka i").is_some());
        // Reading place and tab stay until the reader asks for a match.
        assert_eq!(active(&h), first);
        for (n, doc) in h.app.tabs.iter().enumerate() {
            assert_eq!(doc.search.chosen().is_some(), n == first);
        }

        // Enter goes on in the next document with matches, and around.
        for _ in 0..6 {
            h.key(Key::Enter);
        }
        let other = active(&h);
        assert_ne!(other, first);
        assert_eq!(h.doc().search.chosen(), Some(0));
        h.step(|_| {});
        assert!(h.text("1 av 12").is_some());
        h.shortcut(Modifiers::SHIFT, Key::Enter);
        assert_eq!((active(&h), h.doc().search.chosen()), (first, Some(5)));

        // The keyboard stays in the field, and the query is everybody's.
        h.shortcut(Modifiers::COMMAND, Key::F);
        h.step(|_| {});
        h.type_text("pump");
        h.until("new query", |a| {
            all(a)
                && a.tabs
                    .iter()
                    .filter(|d| d.search.counts().exact == 3)
                    .count()
                    == 2
        });
        // A tab that comes later is searched too.
        h.app.receive(vec![Incoming::File(plain())], &h.ctx.clone());
        h.until("late tab", |a| a.tabs.len() == 4 && all(a));
        assert!(h.app.tabs.iter().all(|d| d.search.input == "pump"));

        h.click_text(&strings::SCOPE_ONE);
        assert_eq!(h.app.tabs.iter().filter(|d| d.search.open).count(), 1);
        h.click_text(&strings::SCOPE_ALL);
        h.key(Key::Escape);
        assert!(h.app.tabs.iter().all(|d| !d.search.open));
        // Windows does not remove a file that is open.
        drop(h);
        std::fs::remove_file(copy).unwrap();
    }

    #[test]
    fn settings_apply_at_once() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        h.command(Command::Settings);
        assert!(h.app.settings.is_some());
        // The document does not get the keyboard.
        let before = h.view().zoom();
        h.command(Command::ZoomIn);
        assert_eq!(h.view().zoom(), before);

        h.click_text(&strings::START_PANEL_CLOSED);
        h.click_text(&strings::FIT_PAGE);
        h.click_text(&strings::LOOK);
        h.click_text(&strings::THEME_DARK);
        let choices = h.app.store.state.choices;
        assert_eq!(choices.start_panel, Some(false));
        assert_eq!(choices.zoom, crate::state::StartZoom::Page);
        assert_eq!(choices.theme, ThemePreference::Dark);
        let theme = h.ctx.options(|o| o.theme_preference);
        assert_eq!(theme, ThemePreference::Dark);
        if !h.app.system_still {
            h.click_text(&strings::STILL);
            assert_eq!(h.ctx.global_style().animation_time, 0.0);
            h.click_text(&strings::STILL);
            assert!(h.ctx.global_style().animation_time > 0.0);
        }
        h.key(Key::Escape);
        assert!(h.app.settings.is_none());
        h.command(Command::Settings);
        h.command(Command::Settings);
        assert!(h.app.settings.is_none());

        // A new document opens as chosen.
        h.drop_file(core_file("tests/data/search.pdf"));
        h.until("second", |a| a.tabs.len() == 2);
        assert_eq!(h.view().fit(), Fit::Page);
    }

    #[test]
    fn the_language_changes_at_once() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        h.command(Command::Settings);
        h.click_text("English");
        h.step(|_| {});
        assert!(h.text("Settings").is_some());
        assert!(h.text("Inställningar").is_none());
        assert_eq!(h.app.store.state.choices.language, Some(Language::English));
        // Its own name is the same in both.
        h.click_text("Svenska");
        h.step(|_| {});
        assert!(h.text("Inställningar").is_some());
    }

    #[test]
    fn sharing_needs_a_yes_to_the_warning() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        h.command(Command::Settings);
        h.click_text(&strings::SETTINGS_PRIVACY);
        h.click_text(&strings::SHARE);
        assert!(!h.app.store.state.shares());
        assert!(h.text(&strings::SHARE_ANYWAY).is_some());
        h.click_text(&strings::CANCEL);
        assert!(!h.app.store.state.shares());
        h.click_text(&strings::SHARE);
        h.click_text(&strings::SHARE_ANYWAY);
        assert!(h.app.store.state.shares());
        // Off again needs no question.
        h.click_text(&strings::SHARE);
        assert!(!h.app.store.state.shares());
        assert!(h.text(&strings::SHARE_ANYWAY).is_none());

        // Not while the organisation says no, whatever was chosen.
        h.app.store.state.choices.share = true;
        h.app.store.state.locks.share = true;
        assert!(!h.app.store.state.shares());
        h.click_text(&strings::SHARE);
        assert!(!h.app.store.state.shares());
        assert!(h.text(&strings::LOCKED).is_some());
        assert!(h.text(&strings::SHARE_ANYWAY).is_none());
    }

    #[test]
    fn the_history_can_be_cleared() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        h.step(|_| {});
        assert_eq!(h.app.store.state.files.len(), 1);
        h.command(Command::Settings);
        h.click_text(&strings::SETTINGS_PRIVACY);
        h.click_text(&strings::CLEAR_HISTORY);
        h.step(|_| {});
        let state = &h.app.store.state;
        assert!(state.files.is_empty() && state.recent.is_empty());
        assert!(h.text(&strings::CLEARED).is_some());

        // The page about privacy is a link like any other: asked about first.
        h.click_text(&strings::ABOUT_PRIVACY);
        assert!(matches!(h.app.leaving, Some(Leaving::Ask(_))));
        h.key(Key::Escape);
        assert!(h.app.leaving.is_none() && h.app.settings.is_some());

        // Turned off, the tabs are not saved either.
        h.click_text(&strings::SETTINGS_GENERAL);
        assert_eq!(h.app.store.state.tabs.len(), 1);
        h.click_text(&strings::REOPEN);
        h.step(|_| {});
        assert!(h.app.store.state.tabs.is_empty());
    }

    #[test]
    fn space_leaves_some_of_the_last_screen() {
        let file = Pages::new("space", 50);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        h.key(Key::Space);
        h.until("scrolled", |a| {
            let view = a.tabs.current().and_then(|d| d.view.as_ref());
            view.is_some_and(|v| (v.y() - 0.9 * f64::from(v.viewport().y)).abs() < 0.5)
        });
        h.shortcut(Modifiers::SHIFT, Key::Space);
        h.until("back", |a| {
            let view = a.tabs.current().and_then(|d| d.view.as_ref());
            view.is_some_and(|v| v.y().abs() < 0.5)
        });
    }

    /// A document with as many entries in its contents as it has pages.
    fn with_contents(name: &str, pages: usize) -> Pages {
        let file = Pages::new(name, pages);
        let text = std::fs::read_to_string(&file.0).unwrap();
        let root = pages + 3;
        let mut more = format!(
            "{root} 0 obj\n<< /First {} 0 R /Last {} 0 R >>\nendobj\n",
            root + 1,
            root + pages
        );
        for i in 0..pages {
            let next = if i + 1 < pages {
                format!("/Next {} 0 R", root + 2 + i)
            } else {
                String::new()
            };
            more += &format!(
                "{} 0 obj\n<< /Title (Kapitel {i}) /Dest [{} 0 R /Fit] {next} >>\nendobj\n",
                root + 1 + i,
                i + 3
            );
        }
        let text = text
            .replace(
                "/Pages 2 0 R >>",
                &format!("/Pages 2 0 R /Outlines {root} 0 R >>"),
            )
            .replace("trailer", &format!("{more}trailer"));
        std::fs::write(&file.0, text).unwrap();
        file
    }

    impl Harness {
        fn offset(&self, list: &'static str) -> f32 {
            let id = if list == panel::HITS {
                0
            } else {
                self.doc().id
            };
            panel::Shown::load(&self.ctx, (list, id)).unwrap().offset
        }

        /// Scrolls the list in the side panel to its end and clicks at every
        /// height in it. Nothing but the wheel may move it, in any frame.
        fn list_stays_when_clicked(&mut self, list: &'static str) {
            for from_top in [false, true] {
                let at = egui::pos2(120.0, self.size.y - 200.0);
                self.move_to(at);
                for _ in 0..40 {
                    self.step(|input| {
                        input.events.push(egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, if from_top { 5000.0 } else { -5000.0 }),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Trackpad,
                            modifiers: Modifiers::NONE,
                        });
                    });
                }
                for _ in 0..20 {
                    self.step(|_| {});
                }
                let before = self.offset(list);
                assert_eq!(before == 0.0, from_top, "{list} at {before}");
                let mut y = self.size.y - 4.0;
                while y > self.size.y - 330.0 {
                    self.move_to(egui::pos2(120.0, y));
                    self.press(egui::pos2(120.0, y));
                    self.release(egui::pos2(120.0, y));
                    for _ in 0..6 {
                        self.step(|_| {});
                        assert_eq!(self.offset(list), before, "{list} moved, clicked at {y}");
                    }
                    y -= 13.0;
                }
            }
        }
    }

    #[test]
    fn clicked_thumbnails_stay_where_they_are() {
        // An odd number: the last row has one page.
        let file = Pages::new("thumbs", 51);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        h.app.set_panel(Some(Panel::Pages));
        h.step(|_| {});
        h.list_stays_when_clicked(panel::PAGES);
    }

    #[test]
    fn clicked_contents_stay_where_they_are() {
        let file = with_contents("contents", 60);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        h.until("contents", |a| {
            a.tabs.current().is_some_and(|d| d.outline.is_some())
        });
        h.app.set_panel(Some(Panel::Outline));
        h.step(|_| {});
        h.list_stays_when_clicked(panel::OUTLINE);
    }

    #[test]
    fn clicked_hits_stay_where_they_are() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until("page", |a| a.tabs.current().is_some());
        h.shortcut(Modifiers::COMMAND, Key::F);
        h.step(|_| {});
        h.type_text("e");
        h.until("hits", searched);
        assert!(h.doc().search.position().1 > 15);
        h.list_stays_when_clicked(panel::HITS);
        // But the next one, out of view, is brought in.
        let before = h.offset(panel::HITS);
        for _ in 0..12 {
            h.command(Command::NextHit);
        }
        assert!(h.offset(panel::HITS) != before);
    }

    #[test]
    fn one_button_for_the_side_panel() {
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        h.shortcut(Modifiers::COMMAND, Key::F);
        assert_eq!(h.app.panel, Some(Panel::Search));
        // The button that closes it is the first in the bar.
        let bar = |left: f32| egui::pos2(left + FLOAT + 16.0, BAR / 2.0);
        h.click(bar(panel::WIDTH));
        assert_eq!(h.app.panel, None);
        assert!(!h.doc().search.open);
        h.click(bar(0.0));
        assert_eq!(h.app.panel, Some(Panel::Pages));
    }

    #[test]
    fn the_menu_behind_the_dots_works() {
        let more = egui::pos2(800.0 - FLOAT - 16.0, BAR / 2.0);
        let look = more - egui::vec2(38.0, 0.0);
        // Where a row of an open menu is.
        let row = |h: &Harness, text: &str| {
            let found = h.texts.iter().rev().find(|(t, ..)| t == text);
            found.map(|(_, at, _)| at.center())
        };
        let choose = |h: &mut Harness, button: egui::Pos2, path: &[&str]| {
            h.click(button);
            for text in path {
                for _ in 0..3 {
                    h.step(|_| {});
                }
                let at = row(h, text).unwrap_or_else(|| panic!("{text}"));
                h.move_to(at);
                h.click(at);
            }
            for _ in 0..3 {
                h.step(|_| {});
            }
            assert_eq!(row(h, &strings::MENU_COPY), None, "{path:?}: still open");
        };

        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.app.fluent = true;
        h.until_sharp();
        // No wider than its rows need.
        h.click(more);
        for _ in 0..3 {
            h.step(|_| {});
        }
        let open = row(&h, &strings::OPEN_BUTTON).unwrap();
        assert!(more.x - open.x < 300.0, "{open:?}");
        h.key(Key::Escape);
        h.step(|_| {});
        let zoom = h.view().zoom();
        choose(&mut h, more, &[&strings::MENU_ZOOM, &strings::ZOOM_IN]);
        assert!(h.view().zoom() > zoom);
        choose(&mut h, more, &[&strings::MENU_ZOOM, &strings::FIT_PAGE]);
        assert_eq!(h.view().fit(), Fit::Page);
        choose(&mut h, more, &[&strings::SELECT_ALL]);
        assert!(h.doc().selection.is_some());
        choose(&mut h, look, &[&strings::MODE_SEPIA]);
        assert!(h.app.status(false, false).is_checked(Command::PagesSepia));
        choose(&mut h, more, &[&strings::HELP]);
        assert!(h.app.help);

        // It is there without a document too, at the same place.
        let mut h = Harness::new(Vec::new());
        h.app.fluent = true;
        h.step(|_| {});
        choose(&mut h, look, &[&strings::THEME_DARK]);
        assert!(h.app.status(false, false).is_checked(Command::ThemeDark));
        choose(&mut h, more, &[&strings::HELP]);
        assert!(h.app.help);
    }

    #[test]
    fn floating_controls_turn_pages_and_leave_the_end_free() {
        let file = Pages::new("floating", 5);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        // The last button of the group: after the field and "av 5".
        let y = h.size.y - FLOAT - 20.0;
        let mut x = FLOAT + 90.0;
        while h.view().current_page() == 0 && x < 220.0 {
            h.click(egui::pos2(x, y));
            h.step(|_| {});
            x += 10.0;
        }
        assert_eq!(h.view().current_page(), 1);
        // Clicks there never reach the page.
        assert!(h.doc().selection.is_none());
        h.click(egui::pos2(FLOAT + 20.0, y));
        h.step(|_| {});
        assert_eq!(h.view().current_page(), 0);

        // The end of the last page can be scrolled clear of the controls.
        for fit in [Command::FitWidth, Command::FitPage] {
            h.command(fit);
            h.key(Key::End);
            let last = h.view().place(4);
            let end = last.y + last.height;
            let controls = f64::from(h.view().viewport().y - FLOAT - 40.0);
            assert!(end <= controls, "{fit:?}: {end} under {controls}");
        }
    }

    #[test]
    fn menu_commands_need_a_document_and_no_dialog() {
        let mut h = Harness::new(Vec::new());
        h.step(|_| {});
        let status = h.app.status(false, false);
        assert!(status.is_enabled(Command::Open) && status.is_enabled(Command::ThemeDark));
        assert!(!status.is_enabled(Command::ZoomIn) && !status.is_enabled(Command::NextTab));
        h.drop_file(plain());
        until_tabs(&mut h, 1);
        let status = h.app.status(false, false);
        assert!(status.is_enabled(Command::ZoomIn) && status.is_checked(Command::FitWidth));
        assert!(!status.is_enabled(Command::Copy), "nothing is selected");
        // In a dialog only what a text field can use.
        let status = h.app.status(true, true);
        assert!(!status.is_enabled(Command::Open) && status.is_enabled(Command::SelectAll));
    }

    fn attachment(name: &str, contents: Result<Vec<u8>, String>) -> Vec<Incoming> {
        vec![Incoming::Attachment {
            name: name.into(),
            contents,
        }]
    }

    #[test]
    fn attachments_open_from_memory_and_are_not_remembered() {
        let file = Pages::new("attachment", 3);
        let contents = std::fs::read(&file.0).unwrap();
        let mut h = Harness::new(vec![plain()]);
        h.until_sharp();
        let ctx = h.ctx.clone();
        // Two with the same name are two documents.
        for tabs in 2..4 {
            let files = attachment("Årsrapport.pdf", Ok(contents.clone()));
            h.app.receive(files, &ctx);
            until_tabs(&mut h, tabs);
        }
        h.until_sharp();
        assert_eq!(h.doc().name, "Årsrapport.pdf");
        assert_eq!(h.doc().page_count(), 3);
        assert!(h.doc().saved_at().is_none());

        // Their tabs have a paper clip before the name.
        h.step(|_| {});
        let tabs = h
            .texts
            .iter()
            .filter(|(text, at, _)| at.max.y < 48.0 && text.contains(".pdf"));
        let mut starts: Vec<_> = tabs.map(|(_, at, _)| at.min.x).collect();
        starts.sort_by(f32::total_cmp);
        let [saved, first, second] = starts[..] else {
            panic!("{starts:?}");
        };
        let clip = (first - saved) - (second - first);
        assert!((10.0..30.0).contains(&clip), "{starts:?}");

        h.app.remember(&ctx);
        let state = &h.app.store.state;
        // As it is written on this system.
        let saved = std::path::absolute(plain()).unwrap();
        assert_eq!(state.tabs, [saved.to_str().unwrap()]);
        assert!(state.active <= state.tabs.len());
        assert!(h.app.store.find("Årsrapport.pdf").is_none());
    }

    #[test]
    fn files_that_apple_mail_drags_are_attachments() {
        // Mail hands over a file in a folder of its own, not a promise.
        let dir = Dir::new("mail");
        let folder = dir.0.join("Mail Downloads/6A2877C7");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("Årsrapport.pdf");
        std::fs::copy(plain(), &path).unwrap();
        let mut h = Harness::new(vec![plain(), path.clone()]);
        until_tabs(&mut h, 2);
        h.until_sharp();
        assert_eq!(h.doc().file(), Some(&*path));
        assert!(h.doc().saved_at().is_none());
        let ctx = h.ctx.clone();
        h.app.remember(&ctx);
        let state = &h.app.store.state;
        assert_eq!(state.tabs.len(), 1);
        assert!(state.recent.iter().all(|p| !p.contains("Mail Downloads")));
        assert!(h.app.store.find(path.to_str().unwrap()).is_none());
        // The same file again is the same tab.
        h.app.receive(vec![Incoming::File(path)], &ctx);
        for _ in 0..5 {
            h.step(|_| {});
        }
        assert_eq!(h.app.tabs.len(), 2);
    }

    #[test]
    fn attachments_that_cannot_be_opened_say_why() {
        for (contents, message) in [
            (Err("gone".into()), strings::ATTACHMENT_FAILED.get()),
            (Ok(Vec::new()), strings::open_error(&EngineError::Empty)),
            (
                Ok(b"GIF89a, not a document".to_vec()),
                strings::open_error(&EngineError::NotPdf),
            ),
        ] {
            let mut h = Harness::new(Vec::new());
            h.step(|_| {});
            let ctx = h.ctx.clone();
            h.app.receive(attachment("bild.gif", contents), &ctx);
            h.until("an error", |a| a.error.is_some());
            let error = h.app.error.as_ref().unwrap();
            assert_eq!(error.message, message);
            assert_eq!(error.title, strings::open_failed_title("bild.gif"));
        }
    }

    #[test]
    fn space_moves_exactly_one_page_with_whole_pages() {
        let file = Pages::new("pagewise", 9);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        h.command(Command::FitPage);
        let start = h.view().place(0).y;
        for page in 1..9 {
            h.key(Key::Space);
            assert!((h.view().place(page).y - start).abs() < 0.01, "page {page}");
        }
        for page in (0..8).rev() {
            h.shortcut(Modifiers::SHIFT, Key::Space);
            assert!((h.view().place(page).y - start).abs() < 0.01, "page {page}");
        }
        // Also from within a page, and two at a time.
        h.key(Key::ArrowDown);
        let inside = h.view().place(0).y;
        assert!(inside < start);
        for _ in 0..2 {
            h.key(Key::Space);
        }
        assert!((h.view().place(2).y - inside).abs() < 0.01);
    }

    /// Lets everything that moves come to rest.
    fn rest(h: &mut Harness) {
        for _ in 0..60 {
            h.step(|_| {});
        }
    }

    #[test]
    fn zoom_is_shown_on_its_way_and_ends_where_it_should() {
        let file = Pages::new("motion", 20);
        let mut still = Harness::new(vec![file.0.clone()]);
        let mut moving = Harness::new(vec![file.0.clone()]);
        for h in [&mut still, &mut moving] {
            h.until_sharp();
        }
        moving
            .ctx
            .all_styles_mut(|style| style.animation_time = 0.1);
        for command in [
            Command::ZoomIn,
            Command::ZoomIn,
            Command::FitPage,
            Command::ActualSize,
            Command::ZoomOut,
            Command::FitWidth,
        ] {
            still.command(command);
            let before = moving.view().zoom();
            moving.command(command);
            let first = moving.view().zoom();
            let end = still.view().zoom();
            let (low, high) = (before.min(end), before.max(end));
            assert!(low < first && first < high, "{command:?}: {first}");
            rest(&mut moving);
            assert_eq!(
                moving.view().position(),
                still.view().position(),
                "{command:?}"
            );
        }
        // Two at once count as two, and scrolling ends the way there.
        for h in [&mut still, &mut moving] {
            h.command(Command::ZoomIn);
            h.command(Command::ZoomIn);
            h.key(Key::Home);
        }
        assert_eq!(moving.view().position(), still.view().position());
    }

    #[test]
    fn the_side_panel_slides_and_keeps_its_width() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until_sharp();
        let whole = h.view().viewport();
        for panel in [Panel::Pages, Panel::Outline, Panel::Search] {
            h.app.set_panel(Some(panel));
            h.step(|_| {});
            h.step(|_| {});
            assert_eq!(whole.x - h.view().viewport().x, panel::WIDTH, "{panel:?}");
            // Nothing moves up or down.
            assert_eq!(h.view().viewport().y, whole.y);
        }

        // Its edge can be dragged, within limits.
        let mut edge = panel::WIDTH;
        for (to, width) in [(330.0, 330.0), (20.0, 216.0), (790.0, 400.0)] {
            h.move_to(egui::pos2(edge, 300.0));
            h.press(egui::pos2(edge, 300.0));
            h.move_to(egui::pos2(to, 300.0));
            h.release(egui::pos2(to, 300.0));
            h.step(|_| {});
            assert_eq!(whole.x - h.view().viewport().x, width, "dragged to {to}");
            edge = width;
        }

        h.ctx.all_styles_mut(|style| style.animation_time = 0.1);
        h.app.set_panel(None);
        let mut widths = Vec::new();
        for _ in 0..40 {
            h.step(|_| {});
            widths.push(h.view().viewport().x);
        }
        assert!(widths.is_sorted(), "{widths:?}");
        let between = widths.iter().filter(|w| **w > 400.0 && **w < whole.x);
        assert!(between.count() > 5, "{widths:?}");
        assert_eq!(widths.last(), Some(&whole.x));
    }

    #[test]
    fn the_row_with_the_tabs_is_a_title_bar_on_macos() {
        const ROW: TopRow = TopRow {
            height: 52.0,
            buttons: Some(93.0),
            over_panel: true,
        };
        let files: Vec<_> = (0..12).map(|n| Pages::new(&format!("row{n}"), 1)).collect();
        let mut h = Harness::new(vec![files[0].0.clone()]);
        h.app.top = ROW;
        h.until_sharp();
        h.step(|_| {});
        // Whether a drag from there moves the window.
        let moves = |h: &mut Harness, x: f32| {
            h.asked.clear();
            h.press(egui::pos2(x, 26.0));
            for step in 1..4 {
                h.move_to(egui::pos2(x + 10.0 * step as f32, 30.0));
            }
            h.release(egui::pos2(x + 30.0, 30.0));
            h.step(|_| {});
            h.asked.contains(&ViewportCommand::StartDrag)
        };
        // The tabs begin after the buttons of the window.
        let tab = h.app.tabs.place(0);
        let button = |x: f32| egui::pos2(x + icons::BUTTON / 2.0, 26.0);
        assert!(tab.min.x > 93.0 + icons::BUTTON, "{tab:?}");
        assert!(!moves(&mut h, tab.center().x), "by a tab");
        assert!(moves(&mut h, 650.0), "by the empty part");
        assert!(!moves(&mut h, 800.0 - FLOAT - 16.0), "by a button");
        assert!(moves(&mut h, 40.0), "between the buttons");

        // The button for the panel is beside them, or above the panel.
        assert!(!moves(&mut h, 100.0), "by the button for the panel");
        h.click(button(93.0));
        assert_eq!(h.app.panel, Some(Panel::Pages));
        h.step(|_| {});
        h.step(|_| {});
        let edge = h.app.panel_edge.expect("no panel");
        // The choice of panel begins below the row. Search is the last.
        let search = egui::pos2(edge - 12.0 - 20.0, 52.0 + panel::HEADER / 2.0);
        assert_eq!(h.app.tabs.place(0).min.x, edge + FLOAT);
        assert!(moves(&mut h, 150.0), "above the panel");
        h.click(search);
        assert_eq!(h.app.panel, Some(Panel::Search));
        h.click(button(edge - FLOAT - icons::BUTTON));
        assert_eq!(h.app.panel, None);
        h.step(|_| {});
        assert_eq!(h.app.tabs.place(0).min.x, tab.min.x);
        h.app.set_panel(Some(Panel::Pages));

        // However many tabs, there is something to hold.
        for file in &files[1..] {
            h.drop_file(file.0.clone());
        }
        h.until("tabs", |a| a.tabs.len() == 12 && a.opening.is_none());
        h.step(|_| {});
        let free = 800.0 - FLOAT - 2.0 * (icons::BUTTON + 6.0) - 20.0;
        assert!(moves(&mut h, free), "beside many tabs");

        // Also under a dialog.
        h.app.help = true;
        h.step(|_| {});
        h.step(|_| {});
        assert!(moves(&mut h, free), "with a dialog");
        h.app.help = false;

        // Elsewhere the system has a title bar of its own.
        h.app.top = TopRow::PLAIN;
        h.step(|_| {});
        assert!(!moves(&mut h, free), "without a title bar");
    }

    #[test]
    fn a_wide_side_panel_shows_two_pages_in_a_row() {
        let file = Pages::new("columns", 9);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        h.app.store.state.panel_width = Some(330.0);
        h.app.set_panel(Some(Panel::Pages));
        h.step(|_| {});
        h.step(|_| {});
        // The right one in the first row, then the left one below.
        for (x, y, page) in [(240.0, 0.0, 1), (90.0, 184.0, 2)] {
            h.click(egui::pos2(x, 54.0 + y + 80.0));
            assert_eq!(h.view().current_page(), page);
        }
    }

    #[test]
    fn pages_grow_with_their_frame_while_zooming() {
        let file = Pages::new("in-step", 3);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        h.ctx.all_styles_mut(|style| style.animation_time = 0.1);
        let mut moving = 0;
        for command in [Command::ZoomIn, Command::ZoomIn, Command::ZoomOut] {
            h.command(command);
            for _ in 0..24 {
                // As long as a frame takes: sharp tiles arrive on the way.
                std::thread::sleep(Duration::from_millis(16));
                let before = h.view().zoom();
                h.step(|_| {});
                moving += usize::from(h.view().zoom() != before);
                let page = h.view().place(0);
                for image in &h.images {
                    let left = f64::from(image.min.x) - page.x;
                    let right = f64::from(image.max.x) - page.x - page.width;
                    assert!(
                        left > -1.0 && right < 1.0,
                        "{command:?}: {left} and {right} outside the page"
                    );
                }
            }
        }
        assert!(moving > 20, "{moving}");
    }

    #[test]
    fn quick_zoom_steps_are_one_even_movement() {
        let file = Pages::new("even", 3);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until_sharp();
        h.ctx.all_styles_mut(|style| style.animation_time = 0.1);
        // A new step while the last one is on its way: the zoom never stops
        // or jerks in between.
        let mut rates = Vec::new();
        let mut last = h.view().zoom();
        for frame in 0..60 {
            if frame % 8 == 0 && frame < 32 {
                h.command(Command::ZoomIn);
            } else {
                h.step(|_| {});
            }
            let zoom = h.view().zoom();
            rates.push((zoom / last).ln());
            last = zoom;
        }
        let mut still = Harness::new(vec![file.0.clone()]);
        still.until_sharp();
        for _ in 0..4 {
            still.command(Command::ZoomIn);
        }
        assert_eq!(last, still.view().zoom());
        assert!(rates[1..24].iter().all(|r| *r > 0.001), "{rates:?}");
        let jerk = rates.windows(2).map(|r| (r[1] - r[0]).abs());
        assert!(jerk.fold(0.0, f64::max) < 0.035, "{rates:?}");
    }

    #[test]
    fn the_whole_page_number_shows() {
        // The number has as many digits as there is room for.
        for (count, page) in [(9, 8), (88, 88), (577, 506), (888, 888), (1888, 1888)] {
            let file = Pages::new(&format!("digits-{count}"), count);
            let mut h = Harness::new(vec![file.0.clone()]);
            h.until_sharp();
            h.app.tabs.current_mut().unwrap().go_to_page(page - 1);
            h.step(|_| {});
            h.step(|_| {});
            let shown = h.texts.iter().find(|(text, at, _)| {
                *text == page.to_string() && at.min.y > 520.0 && at.min.x < 200.0
            });
            let (_, at, clip) = shown.expect("the page number");
            assert!(
                clip.min.x <= at.min.x && at.max.x <= clip.max.x,
                "{page} of {count}: {at:?} in {clip:?}"
            );
        }
    }
}
