//! The eframe application: receives files from every source, opens them in
//! the background and shows the document with its toolbar.

use crate::dialog::FileDialog;
use crate::document::Document;
use crate::external::{self, Address};
use crate::measure::{self, OpenSeries, ScrollTest, TabTest};
use crate::panel::{self, Panel};
use crate::search::Action;
use crate::tabs::{self, TabAction, Tabs};
use crate::view::{Fit, ACTUAL_SIZE};
use crate::{fonts, strings};
use eframe::egui::{
    self, Align, Color32, FontFamily, FontId, Key, KeyboardShortcut, Layout, Modifiers, RichText,
    Stroke, StrokeKind, ViewportCommand,
};
use glimt_core::EngineError;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Warm amber accent (placeholder; final palette and WCAG check in M5).
pub const ACCENT: Color32 = Color32::from_rgb(0xE8, 0xA3, 0x3D);

const OPEN_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
/// The first is shown in the tooltip. On many keyboards "+" is a shifted "=".
const ZOOM_IN: [KeyboardShortcut; 2] = [
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus),
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals),
];
// As in Adobe Reader and others.
const FIT_PAGE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);
const ACTUAL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1);
const FIT_WIDTH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num2);
/// Cmd+G is "next hit" on macOS.
const GO_TO_PAGE: KeyboardShortcut = KeyboardShortcut::new(
    if cfg!(target_os = "macos") {
        Modifiers::COMMAND.plus(Modifiers::ALT)
    } else {
        Modifiers::COMMAND
    },
    Key::G,
);
const SEARCH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Escape);
/// Besides Enter and Shift+Enter in the search field.
const NEXT_HIT: KeyboardShortcut = if cfg!(target_os = "macos") {
    KeyboardShortcut::new(Modifiers::COMMAND, Key::G)
} else {
    KeyboardShortcut::new(Modifiers::NONE, Key::F3)
};
const PREVIOUS_HIT: KeyboardShortcut = KeyboardShortcut::new(
    NEXT_HIT.modifiers.plus(Modifiers::SHIFT),
    NEXT_HIT.logical_key,
);
const CLOSE_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const PANEL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::B);
const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
/// Ctrl also on macOS, where Cmd+Tab belongs to the system. The second pair
/// is macOS's own.
const NEXT_TAB: [KeyboardShortcut; 2] = [
    KeyboardShortcut::new(Modifiers::CTRL, Key::Tab),
    KeyboardShortcut::new(MAC_CMD_SHIFT, Key::CloseBracket),
];
const PREVIOUS_TAB: [KeyboardShortcut; 2] = [
    KeyboardShortcut::new(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::Tab),
    KeyboardShortcut::new(MAC_CMD_SHIFT, Key::OpenBracket),
];
const MAC_CMD_SHIFT: Modifiers = Modifiers::MAC_CMD.plus(Modifiers::SHIFT);
/// Opening usually finishes sooner than this; saying "Öppnar…" would flicker.
const OPENING_NOTICE_DELAY: Duration = Duration::from_millis(250);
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
    /// Open the file this many times, report timings and close.
    pub measure_open: Option<u32>,
    /// Scroll, zoom and jump in the file, report and close.
    pub measure_scroll: bool,
    /// Go round the tabs, report and close.
    pub measure_tabs: bool,
    /// Show this panel from the start (smoke tests).
    pub smoke_panel: Option<String>,
    pub files: Vec<PathBuf>,
}

/// An open that failed, shown until dismissed.
struct OpenError {
    file: String,
    message: &'static str,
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
    tabs: Tabs,
    /// The document being opened. The current one stays visible until it is
    /// ready.
    opening: Option<Document>,
    /// Files to open after that, one at a time.
    queue: VecDeque<PathBuf>,
    /// The side panel, if it is shown.
    panel: Option<Panel>,
    /// What the panel showed before the search.
    before_search: Option<Panel>,
    /// The page last followed in the thumbnails, and of which document.
    followed: Option<(u64, usize)>,
    leaving: Option<Leaving>,
    error: Option<OpenError>,
    /// The frame that first painted a new document, until its time is logged.
    painted_in_frame: Option<u64>,
    series: Option<OpenSeries>,
    scroll_test: Option<ScrollTest>,
    tab_test: Option<TabTest>,
    /// The page number being typed.
    page_input: Option<String>,
    focus_page_input: bool,
    /// Every path received, for smoke tests.
    received: Vec<PathBuf>,
}

impl GlimtApp {
    pub fn new(cc: &eframe::CreationContext<'_>, mut opts: LaunchOptions) -> Self {
        // eframe calls this once the window and the wgpu device exist.
        crate::phase("window_and_gpu_ready");
        cc.egui_ctx.set_fonts(fonts::definitions());
        cc.egui_ctx.all_styles_mut(|style| {
            style.visuals.selection.bg_fill = ACCENT.linear_multiply(0.6);
            style.visuals.selection.stroke.color = style.visuals.strong_text_color();
            style.visuals.hyperlink_color = ACCENT;
        });
        // Cmd/Ctrl and +/- zoom the document, not the interface.
        cc.egui_ctx
            .options_mut(|options| options.zoom_with_keyboard = false);
        #[cfg(target_os = "macos")]
        crate::macos_open::set_repaint_context(cc.egui_ctx.clone());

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
            tabs: Tabs::default(),
            opening: None,
            queue: VecDeque::new(),
            panel: None,
            before_search: None,
            followed: None,
            leaving: None,
            error: None,
            painted_in_frame: None,
            series: None,
            scroll_test: opts.measure_scroll.then(ScrollTest::default),
            tab_test: opts.measure_tabs.then(TabTest::default),
            page_input: None,
            focus_page_input: false,
            received: Vec::new(),
            opts,
        };
        match (app.opts.measure_open, files.first()) {
            (Some(runs), Some(file)) => app.series = Some(OpenSeries::new(file.clone(), runs)),
            _ => app.receive(files, &cc.egui_ctx),
        }
        crate::phase("app_created");
        app
    }

    /// Opens `files` in tabs, in order.
    fn receive(&mut self, files: Vec<PathBuf>, ctx: &egui::Context) {
        for file in &files {
            // Only makes it absolute, without touching the file.
            let path = std::path::absolute(file).unwrap_or_else(|_| file.clone());
            self.queue.push_back(path);
        }
        self.received.extend(files);
        self.open_next(ctx);
    }

    /// Starts opening the next file, unless something is in the way.
    fn open_next(&mut self, ctx: &egui::Context) {
        while self.opening.is_none() && self.error.is_none() {
            let Some(path) = self.queue.pop_front() else {
                return;
            };
            match self.tabs.position(&path) {
                Some(number) => self.tab_action(TabAction::Select(number), ctx),
                None => self.open(path, ctx),
            }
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
        self.painted_in_frame = None;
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
        if let (Some(Panel::Search), Some(doc)) = (panel, self.tabs.current_mut()) {
            doc.open_search();
        }
    }

    /// Ends the search. Its panel gives way to the one before.
    fn close_search(&mut self) {
        if self.panel == Some(Panel::Search) {
            self.set_panel(None);
            self.panel = self.before_search.take();
        } else if let Some(doc) = self.tabs.current_mut() {
            doc.search_action(Action::Close);
        }
    }

    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.error = None;
        match Document::open(path.clone(), ctx) {
            Ok(doc) => self.opening = Some(doc),
            Err(e) => {
                eprintln!("glimt: could not start document thread: {e}");
                self.error = Some(OpenError {
                    file: path.to_string_lossy().into_owned(),
                    message: strings::open_error(&EngineError::Panicked(String::new())),
                });
            }
        }
    }

    fn collect_files(&mut self, ctx: &egui::Context) {
        let mut files = Vec::new();
        #[cfg(target_os = "macos")]
        files.extend(crate::macos_open::take_pending());
        files.extend(self.dialog.take_result());
        ctx.input(|i| {
            files.extend(
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .filter(|p| !p.as_os_str().is_empty()),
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
                self.error = Some(OpenError {
                    file: doc.name,
                    message: strings::open_error(&error),
                });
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
                        self.open(path, ctx);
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
                self.open(path, ctx);
            }
        }

        if let Some(limit) = self.opts.smoke_duration {
            let elapsed = self.opts.started.elapsed();
            if elapsed >= limit {
                self.opts.smoke_duration = None;
                for f in &self.received {
                    println!("received_file={}", f.display());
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

    /// Shortcuts that work on the open document.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        let pressed = |shortcut| ctx.input_mut(|i| i.consume_shortcut(shortcut));
        // With Shift first: the others accept it too.
        if PREVIOUS_TAB.iter().any(pressed) {
            self.tabs.step(false);
            self.tab_changed(ctx);
        } else if NEXT_TAB.iter().any(pressed) {
            self.tabs.step(true);
            self.tab_changed(ctx);
        }
        if pressed(&CLOSE_TAB) {
            if self.tabs.len() == 0 {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                self.tab_action(TabAction::Close(self.tabs.active()), ctx);
            }
        }
        if self.tabs.len() > 0 {
            if pressed(&PANEL) {
                let panel = match self.panel {
                    Some(_) => None,
                    None => Some(Panel::Pages),
                };
                self.set_panel(panel);
            }
            if pressed(&SEARCH) {
                self.set_panel(Some(Panel::Search));
            }
        }
        let searching = self.tabs.current().is_some_and(|d| d.search.open);
        if searching && pressed(&CLOSE) {
            self.close_search();
        }
        let typing = ctx.egui_wants_keyboard_input();
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        if !typing {
            if pressed(&SELECT_ALL) {
                doc.select_all();
            }
            if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
                doc.copy(ctx);
            }
            if doc.selection.is_some() && pressed(&CLOSE) {
                doc.selection = None;
            }
        }
        if pressed(&GO_TO_PAGE) {
            self.focus_page_input = true;
        }
        if doc.search.open {
            // The one with Shift first: the other accepts it too.
            if pressed(&PREVIOUS_HIT) {
                doc.search_action(Action::Previous);
            } else if pressed(&NEXT_HIT) {
                doc.search_action(Action::Next);
            }
        }
        if ZOOM_IN.iter().any(pressed) {
            doc.zoom_step(true);
        }
        if pressed(&ZOOM_OUT) {
            doc.zoom_step(false);
        }
        if pressed(&FIT_PAGE) {
            doc.set_fit(Fit::Page);
        }
        if pressed(&FIT_WIDTH) {
            doc.set_fit(Fit::Width);
        }
        if pressed(&ACTUAL) {
            doc.zoom_to_actual_size();
        }
    }

    fn tab_row(&mut self, ui: &mut egui::Ui) {
        if self.tabs.len() == 0 {
            return;
        }
        let ctx = ui.ctx().clone();
        let fill = ui.visuals().extreme_bg_color;
        let action = egui::Panel::top("tabs")
            .exact_size(tabs::HEIGHT)
            .frame(egui::Frame::new().fill(fill))
            .show(ui, |ui| self.tabs.show(ui))
            .inner;
        if let Some(action) = action {
            self.tab_action(action, &ctx);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("toolbar").exact_size(40.0).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let button = ui
                    .button(strings::OPEN_BUTTON)
                    .on_hover_text(ctx.format_shortcut(&OPEN_SHORTCUT));
                if button.clicked() {
                    self.dialog.open(frame, &ctx);
                }
                if self.tabs.len() > 0 {
                    let side = self.panel.filter(|p| *p != Panel::Search);
                    let button = ui
                        .selectable_label(side.is_some(), strings::PANEL)
                        .on_hover_text(ctx.format_shortcut(&PANEL));
                    if button.clicked() {
                        let panel = side.is_none().then_some(Panel::Pages);
                        self.set_panel(panel);
                    }
                    let searching = self.panel == Some(Panel::Search);
                    let button = ui
                        .selectable_label(searching, strings::SEARCH)
                        .on_hover_text(ctx.format_shortcut(&SEARCH));
                    if button.clicked() {
                        if searching {
                            self.close_search();
                        } else {
                            self.set_panel(Some(Panel::Search));
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.document_controls(ui);
                    });
                }
            });
        });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        let (Some(shown), Some(doc)) = (self.panel, self.tabs.current_mut()) else {
            return;
        };
        let at = doc.view.as_ref().map(|v| (doc.id, v.current_page()));
        let follow = std::mem::replace(&mut self.followed, at) != at;
        let choice = egui::Panel::left("side")
            .exact_size(panel::WIDTH)
            .show(ui, |ui| {
                let choice = panel::header(ui, shown);
                match shown {
                    Panel::Pages => panel::pages(ui, doc, follow),
                    Panel::Outline => panel::outline(ui, doc),
                    Panel::Search => {
                        let pages = doc.page_count();
                        if let Some(action) = doc.search.panel(ui, pages) {
                            doc.search_action(action);
                        }
                    }
                }
                choice
            })
            .inner;
        if let Some(panel) = choice {
            self.set_panel(panel);
        }
    }

    /// Page number, fit and zoom, from the right; then the name in the space
    /// that is left.
    fn document_controls(&mut self, ui: &mut egui::Ui) {
        self.page_field(ui);
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        let Some(view) = &doc.view else { return };
        let (fit, zoom) = (view.fit(), view.zoom() / ACTUAL_SIZE);
        let hint = |ui: &egui::Ui, text: &str, shortcut: &KeyboardShortcut| {
            strings::with_shortcut(text, &ui.ctx().format_shortcut(shortcut))
        };
        ui.add_space(12.0);
        for (mode, text, shortcut) in [
            (Fit::Page, strings::FIT_PAGE, &FIT_PAGE),
            (Fit::Width, strings::FIT_WIDTH, &FIT_WIDTH),
        ] {
            let button = ui
                .selectable_label(fit == mode, text)
                .on_hover_text(hint(ui, text, shortcut));
            if button.clicked() {
                doc.set_fit(mode);
            }
        }
        ui.add_space(12.0);
        let square = egui::vec2(24.0, 24.0);
        let larger = ui
            .add(egui::Button::new("+").min_size(square))
            .on_hover_text(hint(ui, strings::ZOOM_IN, &ZOOM_IN[0]));
        let actual = ui
            .add_sized(
                [56.0, 24.0],
                egui::Button::new(strings::percent(zoom)).frame(false),
            )
            .on_hover_text(hint(ui, strings::ZOOM_ACTUAL, &ACTUAL));
        let smaller = ui
            .add(egui::Button::new("−").min_size(square))
            .on_hover_text(hint(ui, strings::ZOOM_OUT, &ZOOM_OUT));
        if larger.clicked() {
            doc.zoom_step(true);
        }
        if smaller.clicked() {
            doc.zoom_step(false);
        }
        if actual.clicked() {
            doc.zoom_to_actual_size();
        }
    }

    /// The current page number, which can be edited to go to a page.
    fn page_field(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = self.tabs.current_mut() else {
            return;
        };
        let Some(view) = &doc.view else { return };
        let (current, count) = (view.current_page() + 1, view.page_count());
        ui.label(RichText::new(strings::of_pages(count)).weak());
        let id = egui::Id::unique("page-number");
        let mut text = self
            .page_input
            .take()
            .unwrap_or_else(|| current.to_string());
        let shortcut = ui.ctx().format_shortcut(&GO_TO_PAGE);
        let field = ui
            .add(
                egui::TextEdit::singleline(&mut text)
                    .id(id)
                    .desired_width(40.0)
                    .align(egui::Align2::CENTER_CENTER),
            )
            .on_hover_text(strings::with_shortcut(strings::PAGE_HINT, &shortcut));
        ui.label(RichText::new(strings::PAGE).weak());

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
            doc.update(&ctx, area);
            if doc.is_ready(&ctx) {
                let search = self.opts.smoke_search.take();
                if let Some(text) = &search {
                    doc.search.input.clone_from(text);
                }
                self.tabs.add(doc);
                self.tab_changed(&ctx);
                if search.is_some() {
                    self.set_panel(Some(Panel::Search));
                }
                match self.opts.smoke_panel.take().as_deref() {
                    Some("outline") => self.set_panel(Some(Panel::Outline)),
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
                doc.interact(ui, area, !modal_open);
            }
            doc.update(&ctx, area);
            doc.paint(ui, area);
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
        } else if self.error.is_none() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.4);
                ui.label(medium(strings::EMPTY_TITLE, 20.0));
                ui.add_space(6.0);
                let shortcut = ctx.format_shortcut(&OPEN_SHORTCUT);
                ui.label(RichText::new(strings::empty_hint(&shortcut)).weak());
            });
        }

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            ui.painter().rect_stroke(
                ui.max_rect().shrink(4.0),
                6.0,
                Stroke::new(2.0, ACCENT),
                StrokeKind::Inside,
            );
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
            ui.label(medium(strings::PASSWORD_TITLE, 16.0));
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
            ui.label(medium(title, 16.0));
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

    fn error_modal(&mut self, ctx: &egui::Context) {
        let Some(error) = &self.error else { return };
        let mut close = false;
        let modal = modal(ctx, "open-error").show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(medium(&strings::open_failed_title(&error.file), 16.0));
            ui.add_space(6.0);
            ui.label(error.message);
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

impl eframe::App for GlimtApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.timing(&ctx);
        self.collect_files(&ctx);
        self.poll_documents(&ctx);

        let modal_open = self.error.is_some()
            || self.leaving.is_some()
            || self.opening.as_ref().is_some_and(|d| d.password.is_some());
        if !modal_open {
            if ctx.input_mut(|i| i.consume_shortcut(&OPEN_SHORTCUT)) {
                self.dialog.open(frame, &ctx);
            }
            self.shortcuts(&ctx);
        }

        self.tab_row(ui);
        self.toolbar(ui, frame);
        self.side_panel(ui);
        // No margin: pages go to the edge and bring their own.
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(ctx.global_style().visuals.panel_fill))
            .show(ui, |ui| self.content(ui, frame, modal_open));
        self.password_modal(&ctx);
        self.link_modal(&ctx);
        self.error_modal(&ctx);
    }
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
    use crate::view::View;
    use std::path::Path;
    use std::sync::Arc;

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
            let ctx = egui::Context::default();
            let opts = LaunchOptions {
                started: Instant::now(),
                exit_after_first_frame: false,
                smoke_duration: None,
                smoke_screenshot: None,
                smoke_search: None,
                measure_open: None,
                measure_scroll: false,
                measure_tabs: false,
                smoke_panel: None,
                files,
            };
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let app = GlimtApp::new(&cc, opts);
            Self {
                ctx,
                frame: eframe::Frame::_new_kittest(),
                app,
                size: egui::vec2(800.0, 600.0),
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
        h.shortcut(GO_TO_PAGE.modifiers, GO_TO_PAGE.logical_key);
        h.step(|_| {});
        h.type_text("37");
        // Typing must not scroll or navigate by itself.
        assert_eq!(h.view().current_page(), 0);
        h.key(Key::Enter);
        assert_eq!(h.view().current_page(), 36);
        h.until_sharp();

        // Out of range goes to the last page; nonsense changes nothing.
        for (typed, page) in [("999", 49), ("x", 49), ("0", 0)] {
            h.shortcut(GO_TO_PAGE.modifiers, GO_TO_PAGE.logical_key);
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
        h.shortcut(NEXT_HIT.modifiers, NEXT_HIT.logical_key);
        assert_eq!(h.doc().search.position().0, 3);
        h.shortcut(PREVIOUS_HIT.modifiers, PREVIOUS_HIT.logical_key);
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
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut events = vec![egui::Event::Copy];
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
        let tab = |n: f32| egui::pos2(220.0 * n + 60.0, 15.0);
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
        h.click(egui::pos2(440.0 - 15.0, 17.0));
        assert_eq!(names(&mut h.app), [&all[1], &all[2]].map(Clone::clone));
        assert_eq!(h.app.tabs.active(), 1);
        h.shortcut(Modifiers::COMMAND, Key::W);
        h.shortcut(Modifiers::COMMAND, Key::W);
        assert!(h.app.tabs.current().is_none());
        h.step(|_| {});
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
        // The second thumbnail is beside the first.
        h.click(egui::pos2(205.0, 220.0));
        assert_eq!(h.view().current_page(), 1);

        h.until("contents", |a| {
            a.tabs.current().is_some_and(|d| d.outline.is_some())
        });
        h.app.tabs.current_mut().unwrap().go_to_page(0);
        h.app.set_panel(Some(Panel::Outline));
        h.step(|_| {});
        h.step(|_| {});
        h.click(egui::pos2(120.0, 134.0));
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
}
