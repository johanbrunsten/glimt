//! The eframe application. M0: an empty, themed window that reports which
//! adapter it got and lists files received via argv, drag-and-drop or
//! (macOS) Apple Events.

use crate::{fonts, strings};
use eframe::egui::{self, Color32, FontFamily, FontId, RichText};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Warm amber accent (placeholder; final palette and WCAG check in M5).
pub const ACCENT: Color32 = Color32::from_rgb(0xE8, 0xA3, 0x3D);

/// Launch options decided in `main`.
pub struct LaunchOptions {
    pub started: Instant,
    pub exit_after_first_frame: bool,
    /// Close after this long (smoke tests of file-open paths).
    pub smoke_duration: Option<Duration>,
    pub files: Vec<PathBuf>,
}

pub struct GlimtApp {
    opts: LaunchOptions,
    frames: u64,
    adapter: Option<wgpu::AdapterInfo>,
    files: Vec<PathBuf>,
    first_frame: Option<Duration>,
}

impl GlimtApp {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: LaunchOptions) -> Self {
        // eframe calls this once the window and the wgpu device exist.
        crate::phase("window_and_gpu_ready");
        cc.egui_ctx.set_fonts(fonts::definitions());
        cc.egui_ctx.all_styles_mut(|style| {
            style.visuals.selection.bg_fill = ACCENT.linear_multiply(0.6);
            style.visuals.hyperlink_color = ACCENT;
        });
        #[cfg(target_os = "macos")]
        crate::macos_open::set_repaint_context(cc.egui_ctx.clone());

        let adapter = cc
            .wgpu_render_state
            .as_ref()
            .map(|rs| rs.adapter.get_info());
        if let Some(info) = &adapter {
            eprintln!(
                "glimt: adapter selected: {} ({:?}, {:?})",
                info.name, info.backend, info.device_type
            );
        }
        let files = opts.files.clone();
        crate::phase("app_created");
        Self {
            opts,
            frames: 0,
            adapter,
            files,
            first_frame: None,
        }
    }

    fn collect_files(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        self.files.extend(crate::macos_open::take_pending());
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        for p in &dropped {
            eprintln!("glimt: dropped: {}", p.display());
        }
        self.files.extend(dropped);
    }

    fn timing(&mut self, ctx: &egui::Context) {
        self.frames += 1;
        // `ui` for frame N+1 starts after frame N was submitted to the GPU,
        // so the start of frame 2 marks "first frame on screen" (modulo the
        // compositor). Requires a second frame, hence the repaint request.
        if self.frames == 1 {
            ctx.request_repaint();
        } else if self.frames == 2 {
            let t = self.opts.started.elapsed();
            self.first_frame = Some(t);
            println!("first_frame_ms={:.1}", t.as_secs_f64() * 1e3);
            if self.opts.exit_after_first_frame {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if let Some(limit) = self.opts.smoke_duration {
            let elapsed = self.opts.started.elapsed();
            if elapsed >= limit {
                self.opts.smoke_duration = None;
                for f in &self.files {
                    println!("received_file={}", f.display());
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(limit - elapsed);
            }
        }
    }
}

impl eframe::App for GlimtApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.timing(&ctx);
        self.collect_files(&ctx);

        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                ui.label(
                    RichText::new(strings::EMPTY_TITLE)
                        .font(FontId::new(20.0, FontFamily::Name(fonts::MEDIUM.into()))),
                );
                ui.add_space(6.0);
                ui.label(RichText::new(strings::EMPTY_HINT).weak());

                if !self.files.is_empty() {
                    ui.add_space(18.0);
                    ui.label(RichText::new(strings::RECEIVED_FILES).color(ACCENT));
                    for f in &self.files {
                        ui.label(f.display().to_string());
                    }
                }
            });

            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                if let Some(info) = &self.adapter {
                    let mut text =
                        format!("{}: {} ({:?})", strings::RENDERER, info.name, info.backend);
                    if info.device_type == wgpu::DeviceType::Cpu {
                        text = format!("{text} · {}", strings::SOFTWARE_RENDERER_NOTE);
                    }
                    if let Some(t) = self.first_frame {
                        text = format!("{text} · {:.0} ms", t.as_secs_f64() * 1e3);
                    }
                    ui.label(RichText::new(text).small().weak());
                }
            });
        });
    }
}
