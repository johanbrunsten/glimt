//! The eframe application: receives files from every source, opens them in
//! the background and shows the first page.

use crate::dialog::FileDialog;
use crate::document::{fit_box, Document, Page};
use crate::measure::{self, OpenSeries};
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
const PAGE_MARGIN: f32 = 16.0;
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
    /// Open the file this many times, report timings and close.
    pub measure_open: Option<u32>,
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
            style.visuals.hyperlink_color = ACCENT;
        });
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
            Ok(()) if doc.is_ready() => {
                ctx.send_viewport_cmd(ViewportCommand::Title(strings::window_title(&doc.name)));
                self.current = Some(doc);
                self.painted_in_frame = Some(self.frames);
                ctx.request_repaint();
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
                if matches!(doc.page, Page::Image { .. }) {
                    measure::log_first_page(shown, &doc.timing, doc.page_count);
                }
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
                if let Some(doc) = &self.current {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(strings::page_of(1, doc.page_count)).weak());
                        ui.add_space(8.0);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add_space(8.0);
                            ui.add(egui::Label::new(medium(&doc.name, 14.0)).truncate());
                        });
                    });
                }
            });
        });
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let area = ui.max_rect().shrink(PAGE_MARGIN);
        let max_side = ctx.input(|i| i.max_texture_side);
        let fit = fit_box(area, ctx.pixels_per_point(), max_side);
        for doc in [&mut self.current, &mut self.opening].into_iter().flatten() {
            doc.request_fit(fit, &ctx);
        }

        if let Some(doc) = &self.current {
            match doc.page {
                Page::Failed => {
                    ui.centered_and_justified(|ui| ui.label(strings::PAGE_FAILED));
                }
                _ => doc.paint(ui, area),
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
        if !modal_open && ctx.input_mut(|i| i.consume_shortcut(&OPEN_SHORTCUT)) {
            self.dialog.open(frame, &ctx);
        }

        self.toolbar(ui, frame);
        egui::CentralPanel::default().show(ui, |ui| self.content(ui));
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
    }

    impl Harness {
        fn new(files: Vec<PathBuf>) -> Self {
            let ctx = egui::Context::default();
            let opts = LaunchOptions {
                started: Instant::now(),
                exit_after_first_frame: false,
                smoke_duration: None,
                smoke_screenshot: None,
                measure_open: None,
                files,
            };
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let app = GlimtApp::new(&cc, opts);
            Self {
                ctx,
                frame: eframe::Frame::_new_kittest(),
                app,
                size: egui::vec2(800.0, 600.0),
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
            self.step(|i| {
                i.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            });
        }

        fn type_text(&mut self, text: &str) {
            self.step(|i| i.events.push(egui::Event::Text(text.into())));
        }

        fn drop_file(&mut self, path: PathBuf) {
            self.step(|i| i.dropped_files.push(Arc::new(Dropped(path))));
        }

        fn texture_width(&self) -> Option<usize> {
            match &self.app.current.as_ref()?.page {
                Page::Image { texture, .. } => Some(texture.resolution()[0]),
                _ => None,
            }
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
        let before = h.texture_width().unwrap();
        h.size = egui::vec2(1600.0, 1200.0);
        let deadline = Instant::now() + Duration::from_secs(30);
        while h.texture_width().unwrap() <= before {
            assert!(Instant::now() < deadline, "never re-rendered");
            h.step(|_| {});
            std::thread::sleep(Duration::from_millis(2));
        }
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
