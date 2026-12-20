//! The eframe application: receives files from every source, opens them in
//! the background and shows the document with its toolbar.

use crate::dialog::FileDialog;
use crate::document::Document;
use crate::measure::{self, OpenSeries, ScrollTest};
use crate::search::{Action, PANEL_WIDTH};
use crate::view::{Fit, ACTUAL_SIZE};
use crate::{fonts, strings};
use eframe::egui::{
    self, Align, Color32, FontFamily, FontId, Key, KeyboardShortcut, Layout, Modifiers, RichText,
    Stroke, StrokeKind, ViewportCommand,
};
use glimt_core::EngineError;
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
    pub files: Vec<PathBuf>,
}

/// An open that failed, shown until dismissed.
struct OpenError {
    file: String,
    message: &'static str,
}

pub struct GlimtApp {
    opts: LaunchOptions,
    frames: u64,
    dialog: FileDialog,
    /// The document on screen.
    current: Option<Document>,
    /// The document being opened. `current` stays visible until it is ready.
    opening: Option<Document>,
    error: Option<OpenError>,
    /// The frame that first painted `current`, until its time is logged.
    painted_in_frame: Option<u64>,
    series: Option<OpenSeries>,
    scroll_test: Option<ScrollTest>,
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
            current: None,
            opening: None,
            error: None,
            painted_in_frame: None,
            series: None,
            scroll_test: opts.measure_scroll.then(ScrollTest::default),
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

    /// Opens the first of `files`. The rest wait for tabs (M4).
    fn receive(&mut self, files: Vec<PathBuf>, ctx: &egui::Context) {
        if let Some(first) = files.first() {
            self.open(first.clone(), ctx);
        }
        for skipped in files.iter().skip(1) {
            eprintln!("glimt: not opened (no tabs yet): {}", skipped.display());
        }
        self.received.extend(files);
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
        if let Some(doc) = &mut self.current {
            // A terminal failure only happens while opening.
            let _ = doc.poll(ctx);
        }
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
            if let Some(doc) = &self.current {
                let shown = doc.requested.elapsed();
                measure::log_first_page(shown, &doc.timing, doc.page_count());
                if let Some(series) = &mut self.series {
                    if series.record(shown) {
                        let path = series.path.clone();
                        self.current = None;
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
        let Some(doc) = &mut self.current else { return };
        let pressed = |shortcut| ctx.input_mut(|i| i.consume_shortcut(shortcut));
        if pressed(&GO_TO_PAGE) {
            self.focus_page_input = true;
        }
        if pressed(&SEARCH) {
            doc.open_search();
        }
        if doc.search.open {
            // The one with Shift first: the other accepts it too.
            if pressed(&PREVIOUS_HIT) {
                doc.search_action(Action::Previous);
            } else if pressed(&NEXT_HIT) {
                doc.search_action(Action::Next);
            } else if pressed(&CLOSE) {
                doc.search_action(Action::Close);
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
                if let Some(doc) = &mut self.current {
                    let button = ui
                        .selectable_label(doc.search.open, strings::SEARCH)
                        .on_hover_text(ctx.format_shortcut(&SEARCH));
                    if button.clicked() {
                        if doc.search.open {
                            doc.search_action(Action::Close);
                        } else {
                            doc.open_search();
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.document_controls(ui);
                    });
                }
            });
        });
    }

    fn search_panel(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = self.current.as_mut().filter(|d| d.search.open) else {
            return;
        };
        let pages = doc.page_count();
        let action = egui::Panel::left("search")
            .exact_size(PANEL_WIDTH)
            .show(ui, |ui| doc.search.panel(ui, pages))
            .inner;
        if let Some(action) = action {
            doc.search_action(action);
        }
    }

    /// Page number, fit and zoom, from the right; then the name in the space
    /// that is left.
    fn document_controls(&mut self, ui: &mut egui::Ui) {
        self.page_field(ui);
        let Some(doc) = &mut self.current else { return };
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
        ui.add_space(8.0);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(8.0);
            ui.add(egui::Label::new(medium(&doc.name, 14.0)).truncate());
        });
    }

    /// The current page number, which can be edited to go to a page.
    fn page_field(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = &mut self.current else { return };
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
                ctx.send_viewport_cmd(ViewportCommand::Title(strings::window_title(&doc.name)));
                if let Some(text) = self.opts.smoke_search.take() {
                    doc.search.input = text;
                    doc.open_search();
                }
                self.current = Some(doc);
                self.page_input = None;
                self.painted_in_frame = Some(self.frames);
                ctx.request_repaint();
            } else {
                self.opening = Some(doc);
            }
        }

        if let Some(doc) = &mut self.current {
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

        let modal_open =
            self.error.is_some() || self.opening.as_ref().is_some_and(|d| d.password.is_some());
        if !modal_open {
            if ctx.input_mut(|i| i.consume_shortcut(&OPEN_SHORTCUT)) {
                self.dialog.open(frame, &ctx);
            }
            self.shortcuts(&ctx);
        }

        self.toolbar(ui, frame);
        self.search_panel(ui);
        // No margin: pages go to the edge and bring their own.
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(ctx.global_style().visuals.panel_fill))
            .show(ui, |ui| self.content(ui, frame, modal_open));
        self.password_modal(&ctx);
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
            self.app.current.as_ref().expect("no document")
        }

        fn view(&self) -> &View {
            self.doc().view.as_ref().expect("no view")
        }

        fn until_sharp(&mut self) {
            self.until("sharp", |a| {
                a.current
                    .as_ref()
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
        h.until("page", |a| a.current.is_some());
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
        h.until("page", |a| a.current.is_some());
        assert_eq!(h.view().page_count(), 50);
        assert_eq!(h.view().fit(), Fit::Width);

        h.key(Key::PageDown);
        h.until("scrolled", |a| {
            let view = a.current.as_ref().and_then(|d| d.view.as_ref());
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
        h.until("page", |a| a.current.is_some());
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
        app.current
            .as_ref()
            .is_some_and(|d| !d.search.is_running() && d.search.reveal.is_none())
    }

    #[test]
    fn search_with_the_keyboard() {
        let mut h = Harness::new(vec![core_file("tests/data/search.pdf")]);
        h.until("page", |a| a.current.is_some());
        h.shortcut(Modifiers::COMMAND, Key::F);
        h.step(|_| {});
        for part in ["av", "lopps", "vatten"] {
            h.type_text(part);
        }
        h.until("hits", searched);
        assert_eq!(h.doc().search.position(), (1, 6));
        // One match is divided over two lines.
        h.until("marks", |a| {
            a.current
                .as_ref()
                .is_some_and(|d| d.search.marks(0).len() == 3)
        });
        assert_eq!(h.view().current_page(), 0);

        // Enter goes on, and the field keeps the keyboard.
        for number in [2, 3] {
            h.key(Key::Enter);
            assert_eq!(h.doc().search.position().0, number);
        }
        h.until("second page", |a| {
            let view = a.current.as_ref().and_then(|d| d.view.as_ref());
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
            searched(a)
                && a.current
                    .as_ref()
                    .is_some_and(|d| d.search.position().1 == 0)
        });
        assert!(h.doc().search.marks(0).is_empty());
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
            searched(a)
                && a.current
                    .as_ref()
                    .is_some_and(|d| d.search.position().1 == 3)
        });
        assert_eq!(h.doc().search.input, "pump");
    }

    #[test]
    fn wheel_scrolls_and_pinch_zooms_at_the_pointer() {
        let file = Pages::new("wheel", 50);
        let mut h = Harness::new(vec![file.0.clone()]);
        h.until("page", |a| a.current.is_some());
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
            let view = a.current.as_ref().and_then(|d| d.view.as_ref());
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
        h.until("page", |a| a.current.is_some());
        assert_eq!(h.app.current.as_ref().unwrap().name, "encrypted.pdf");
    }

    #[test]
    fn cancelled_password_keeps_the_open_document() {
        let mut h = Harness::new(vec![plain()]);
        h.until("page", |a| a.current.is_some());
        h.drop_file(encrypted());
        h.until("prompt", has_prompt);
        h.key(Key::Escape);
        assert!(h.app.opening.is_none());
        assert_eq!(h.app.current.as_ref().unwrap().name, "selftest.pdf");
    }

    #[test]
    fn failed_open_keeps_the_open_document() {
        let mut h = Harness::new(vec![plain()]);
        h.until("page", |a| a.current.is_some());
        h.drop_file(core_file("Cargo.toml"));
        h.until("error", |a| a.error.is_some());
        assert_eq!(
            h.app.error.as_ref().unwrap().message,
            strings::open_error(&EngineError::NotPdf)
        );
        assert!(h.app.current.is_some());
        h.key(Key::Enter);
        assert!(h.app.error.is_none());
    }
}
