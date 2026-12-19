//! Glimt, a fast PDF reader. Entry point: argument parsing, the
//! `--selftest`/`--version` commands and the GUI launch.

// No console window on Windows release builds. CLI output still works when
// stdout/stderr are redirected (as in CI).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod fonts;
mod gpu;
#[cfg(target_os = "macos")]
mod macos_open;
mod strings;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();

/// Milliseconds since `main` started (startup phase timing).
pub fn ms_since_start() -> f64 {
    START.get().map_or(0.0, |t| t.elapsed().as_secs_f64() * 1e3)
}

/// Logs a startup phase to stderr as `phase <name>=<ms>`.
pub fn phase(name: &str) {
    eprintln!("phase {name}={:.1}", ms_since_start());
}

const USAGE: &str = "\
glimt [FIL.pdf ...]

  --version                 Visa version
  --selftest                Rendera en inbäddad test-PDF och avsluta
  --exit-after-first-frame  Avsluta direkt efter första bildrutan (mätning)
  --software                Tvinga programvarurendering (WARP på Windows)
  --probe-gpu               Mät wgpu-initiering utan fönster och avsluta
  --help                    Visa denna hjälp

Miljövariabel GLIMT_SMOKE_SECONDS=N: stäng efter N sekunder och skriv ut
mottagna filer (för test av Öppna med).";

#[derive(Debug, Default, PartialEq)]
struct Args {
    version: bool,
    selftest: bool,
    help: bool,
    exit_after_first_frame: bool,
    software: bool,
    probe_gpu: bool,
    files: Vec<PathBuf>,
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut out = Args::default();
    for arg in args {
        match arg.to_str() {
            Some("--version" | "-V") => out.version = true,
            Some("--selftest") => out.selftest = true,
            Some("--help" | "-h") => out.help = true,
            Some("--exit-after-first-frame") => out.exit_after_first_frame = true,
            Some("--software") => out.software = true,
            Some("--probe-gpu") => out.probe_gpu = true,
            // macOS passes -psn_* when launched from Finder on old systems.
            Some(s) if s.starts_with("-psn_") => {}
            Some(s) if s.starts_with('-') => return Err(format!("okänd flagga: {s}")),
            _ => out.files.push(PathBuf::from(arg)),
        }
    }
    Ok(out)
}

fn main() -> ExitCode {
    let started = *START.get_or_init(Instant::now);
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("glimt: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.help {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.version {
        println!("glimt {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.selftest {
        return match glimt_core::selftest::run() {
            Ok(report) => {
                println!("{report}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("selftest FAILED: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.probe_gpu {
        return match gpu::probe(args.software) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("gpu probe FAILED: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match run_gui(started, args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("glimt: kunde inte starta fönstret: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run_gui(started: Instant, args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let event_loop =
        winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    phase("event_loop");

    #[cfg(target_os = "macos")]
    if let Err(e) = macos_open::install() {
        // Not fatal: argv and drag-and-drop onto the window still work.
        eprintln!("glimt: could not hook Apple Events: {e}");
    }

    let smoke_duration = std::env::var("GLIMT_SMOKE_SECONDS")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(Duration::from_secs_f64);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(strings::APP_NAME)
            .with_inner_size([1100.0, 800.0])
            .with_min_inner_size([480.0, 320.0])
            .with_drag_and_drop(true),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: gpu::configuration(args.software),
        centered: true,
        ..Default::default()
    };

    let launch = app::LaunchOptions {
        started,
        exit_after_first_frame: args.exit_after_first_frame,
        smoke_duration,
        files: args.files,
    };
    let mut winit_app = eframe::create_native(
        strings::APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(app::GlimtApp::new(cc, launch)))),
        &event_loop,
    );
    event_loop.run_app(&mut winit_app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: &[&str]) -> Result<Args, String> {
        parse_args(v.iter().map(OsString::from))
    }

    #[test]
    fn files_and_flags() {
        let a = parse(&["--software", "a.pdf", "b c.pdf"]).unwrap_or_default();
        assert!(a.software);
        assert_eq!(
            a.files,
            vec![PathBuf::from("a.pdf"), PathBuf::from("b c.pdf")]
        );
    }

    #[test]
    fn unknown_flag_is_error() {
        assert!(parse(&["--nope"]).is_err());
    }

    #[test]
    fn psn_argument_ignored() {
        assert_eq!(parse(&["-psn_0_12345"]), Ok(Args::default()));
    }
}
