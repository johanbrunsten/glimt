//! Glimt, a fast PDF reader. Entry point: argument parsing, the
//! `--selftest`/`--version` commands and the GUI launch.

// No console window on Windows release builds. CLI output still works when
// stdout/stderr are redirected (as in CI).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod clipboard;
mod commands;
mod dialog;
mod document;
mod drops;
mod external;
mod fonts;
mod gpu;
mod icons;
mod look;
#[cfg(target_os = "macos")]
mod macos_open;
mod measure;
mod panel;
mod policy;
mod privacy;
mod search;
mod selection;
mod settings;
mod state;
mod strings;
mod tabs;
mod texts;
mod theme;
mod tiles;
mod view;
#[cfg(windows)]
mod windows_drop;

use std::ffi::OsString;
use std::path::PathBuf;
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
  --measure-open N          Öppna filen N gånger i samma fönster, skriv ut
                            tiden till första sidan och avsluta
  --measure-tabs            Byt flik 30 gånger bland filerna, skriv ut tider
  --measure-scroll          Scrolla, zooma och hoppa i filen automatiskt,
                            skriv ut bildfrekvens och väntetider och avsluta
  --measure-search TEXT     Sök i filen utan fönster, skriv ut tiderna för
                            textutdrag, första träff och sökning och avsluta
  --software                Tvinga programvarurendering (WARP på Windows)
  --probe-gpu               Mät wgpu-initiering utan fönster och avsluta
  --help                    Visa denna hjälp

Miljövariabel GLIMT_SMOKE_SECONDS=N: stäng efter N sekunder och skriv ut
mottagna filer (för test av Öppna med). GLIMT_SMOKE_SCREENSHOT=FIL.bmp sparar
dessutom en bild av fönstrets innehåll, och GLIMT_SMOKE_SEARCH=TEXT söker.
GLIMT_SMOKE_PANEL=pages|outline|help visar sidopanelen eller hjälpen, och
GLIMT_SMOKE_LOOK=light|dark|sepia|inverted väljer utseende.
GLIMT_SMOKE_MENU=more|look öppnar en meny som på Windows, även på macOS
(då visas även översta raden som på Windows), och
GLIMT_SMOKE_MENU=key:b trycker Cmd+B genom systemets menyrad (macOS), och
GLIMT_SMOKE_MENU=click:X,Y klickar i fönstret, som det ser ut på Windows, och
GLIMT_SMOKE_MENU=mouse:X,Y klickar genom AppKit (macOS). Med fullscreen
fyller fönstret skärmen.
GLIMT_SMOKE_DROP=FIL släpper filen på fönstret så som ett mejlprogram gör
(macOS).
GLIMT_CONFIG_DIR=MAPP använder inställningarna i en annan mapp.";

#[derive(Debug, Default, PartialEq)]
struct Args {
    version: bool,
    selftest: bool,
    help: bool,
    exit_after_first_frame: bool,
    software: bool,
    probe_gpu: bool,
    measure_open: Option<u32>,
    measure_scroll: bool,
    measure_tabs: bool,
    measure_search: Option<String>,
    files: Vec<PathBuf>,
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut out = Args::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--version" | "-V") => out.version = true,
            Some("--selftest") => out.selftest = true,
            Some("--help" | "-h") => out.help = true,
            Some("--exit-after-first-frame") => out.exit_after_first_frame = true,
            Some("--software") => out.software = true,
            Some("--probe-gpu") => out.probe_gpu = true,
            Some("--measure-open") => {
                let n = args.next().and_then(|n| n.to_str()?.parse().ok());
                match n {
                    Some(n) if n > 0 => out.measure_open = Some(n),
                    _ => return Err("--measure-open kräver ett antal".into()),
                }
            }
            Some("--measure-search") => {
                let text = args.next().and_then(|t| t.into_string().ok());
                out.measure_search = Some(text.ok_or("--measure-search kräver en text")?);
            }
            Some("--measure-scroll") => out.measure_scroll = true,
            Some("--measure-tabs") => out.measure_tabs = true,
            // macOS passes -psn_* when launched from Finder on old systems.
            Some(s) if s.starts_with("-psn_") => {}
            Some(s) if s.starts_with('-') => return Err(format!("okänd flagga: {s}")),
            _ => out.files.push(PathBuf::from(arg)),
        }
    }
    if out.measure_open.is_some() && out.files.is_empty() {
        return Err("--measure-open kräver en fil".into());
    }
    if out.measure_search.is_some() && out.files.is_empty() {
        return Err("--measure-search kräver en fil".into());
    }
    if out.measure_scroll && out.files.is_empty() {
        return Err("--measure-scroll kräver en fil".into());
    }
    Ok(out)
}

/// The longest an open document may delay the end of the process.
const EXIT_WAIT: Duration = Duration::from_secs(1);

fn main() {
    privacy::protect();
    let code = run();
    // Not by returning: that tears down the C runtime under threads that are
    // still closing a document, which crashes on Windows (D-017).
    glimt_core::finish_threads(EXIT_WAIT);
    std::process::exit(code);
}

/// Returns the exit code.
fn run() -> i32 {
    let started = *START.get_or_init(Instant::now);
    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("glimt: {e}\n\n{USAGE}");
            return 2;
        }
    };
    if args.help {
        println!("{USAGE}");
        return 0;
    }
    if args.version {
        println!("glimt {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if args.selftest {
        return match glimt_core::selftest::run() {
            Ok(report) => {
                println!("{report}");
                0
            }
            Err(e) => {
                eprintln!("selftest FAILED: {e}");
                1
            }
        };
    }
    if args.probe_gpu {
        return match gpu::probe(args.software) {
            Ok(line) => {
                println!("{line}");
                0
            }
            Err(e) => {
                eprintln!("gpu probe FAILED: {e}");
                1
            }
        };
    }
    if let (Some(text), Some(file)) = (&args.measure_search, args.files.first()) {
        return match measure::search(file, text) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("glimt: {e}");
                1
            }
        };
    }
    match run_gui(started, args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("glimt: kunde inte starta fönstret: {e}");
            1
        }
    }
}

fn run_gui(started: Instant, args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        builder.with_default_menu(false);
    }
    let event_loop = builder.build()?;
    phase("event_loop");

    #[cfg(target_os = "macos")]
    {
        if let Err(e) = macos_open::install() {
            // Not fatal: argv and drag-and-drop onto the window still work.
            eprintln!("glimt: could not hook Apple Events: {e}");
        }
        if let Err(e) = macos_open::install_menu() {
            eprintln!("glimt: no menu bar: {e}");
        }
    }

    let smoke_duration = std::env::var("GLIMT_SMOKE_SECONDS")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(Duration::from_secs_f64);

    // Measurements and smoke tests neither use nor change the user's settings.
    let testing = args.exit_after_first_frame
        || args.measure_open.is_some()
        || args.measure_scroll
        || args.measure_tabs
        || smoke_duration.is_some();
    let mut store = if testing && std::env::var_os("GLIMT_CONFIG_DIR").is_none() {
        state::Store::off()
    } else {
        state::Store::open()
    };
    if smoke_duration.is_some() {
        // Also where nothing is read or saved, so that it can be looked at.
        store.state.locks = policy::locks();
    }
    phase("settings_read");
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(strings::APP_NAME)
        .with_icon(window_icon())
        .with_inner_size([1100.0, 800.0])
        .with_min_inner_size([640.0, 360.0])
        // macOS: the tabs are in the title bar (macos_open::install_top_row).
        .with_fullsize_content_view(true)
        .with_title_shown(false)
        .with_titlebar_shown(false)
        // Windows: our own takes attachments too (windows_drop.rs).
        .with_drag_and_drop(cfg!(not(windows)));
    let mut centered = true;
    if let Some(window) = store.state.window {
        viewport = viewport
            .with_inner_size(window.size)
            .with_maximized(window.maximized);
        if let Some(position) = window.position {
            viewport = viewport.with_position(position);
            centered = false;
        }
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: gpu::configuration(args.software),
        centered,
        ..Default::default()
    };

    let launch = app::LaunchOptions {
        started,
        exit_after_first_frame: args.exit_after_first_frame,
        smoke_duration,
        smoke_screenshot: std::env::var_os("GLIMT_SMOKE_SCREENSHOT").map(PathBuf::from),
        smoke_search: std::env::var("GLIMT_SMOKE_SEARCH").ok(),
        smoke_clipboard: std::env::var("GLIMT_SMOKE_CLIPBOARD").ok(),
        measure_open: args.measure_open,
        measure_scroll: args.measure_scroll,
        measure_tabs: args.measure_tabs,
        smoke_panel: std::env::var("GLIMT_SMOKE_PANEL").ok(),
        smoke_menu: std::env::var("GLIMT_SMOKE_MENU").ok(),
        smoke_drop: std::env::var_os("GLIMT_SMOKE_DROP").map(PathBuf::from),
        smoke_look: std::env::var("GLIMT_SMOKE_LOOK").ok(),
        files: args.files,
    };
    let mut winit_app = eframe::create_native(
        strings::APP_NAME,
        options,
        Box::new(move |cc| {
            match take_drops(cc) {
                Ok(()) => phase("drops_ready"),
                // Not fatal: files can be opened in other ways.
                Err(e) => eprintln!("glimt: no drag and drop: {e}"),
            }
            Ok(Box::new(app::GlimtApp::new(cc, launch, store)))
        }),
        &event_loop,
    );
    let result = event_loop.run_app(&mut winit_app);
    #[cfg(target_os = "macos")]
    macos_open::clean_drops(true);
    Ok(result?)
}

/// Lets attachments be dropped on the window, not only files with a path.
fn take_drops(cc: &eframe::CreationContext<'_>) -> Result<(), String> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = cc.window_handle().map_err(|e| e.to_string())?;
    match handle.as_raw() {
        #[cfg(windows)]
        RawWindowHandle::Win32(window) => windows_drop::install(window.hwnd.get()),
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(window) => {
            macos_open::install_top_row(window.ns_view);
            macos_open::install_drops(window.ns_view)
        }
        _ => Err("unknown kind of window".into()),
    }
}

/// The icon in the title bar and the taskbar on Windows. macOS takes the one
/// of the bundle when it gets an empty one; without any, eframe shows its own.
fn window_icon() -> eframe::egui::IconData {
    if cfg!(windows) {
        let png = include_bytes!("../../../assets/icon/glimt-256.png");
        eframe::icon_data::from_png_bytes(png).unwrap_or_default()
    } else {
        eframe::egui::IconData::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_of_the_window_can_be_read() {
        // On Windows a missing icon would only show in the taskbar.
        let png = include_bytes!("../../../assets/icon/glimt-256.png");
        let icon = eframe::icon_data::from_png_bytes(png).unwrap_or_default();
        assert_eq!((icon.width, icon.height), (256, 256));
    }

    #[test]
    fn the_windows_resources_have_the_version() {
        let numbers = env!("CARGO_PKG_VERSION").replace('.', ",");
        let resources = include_str!("../glimt.rc");
        for name in ["FILEVERSION", "PRODUCTVERSION"] {
            let line = resources.lines().find(|l| l.starts_with(name));
            let line = line.unwrap_or_default();
            assert!(line.ends_with(&format!(" {numbers},0")), "{line}");
        }
    }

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
    fn measure_open_needs_count_and_file() {
        let a = parse(&["--measure-open", "5", "a.pdf"]).unwrap_or_default();
        assert_eq!(a.measure_open, Some(5));
        assert!(parse(&["--measure-open", "5"]).is_err());
        assert!(parse(&["--measure-open", "a.pdf"]).is_err());
        assert!(parse(&["a.pdf", "--measure-open", "0"]).is_err());
    }

    #[test]
    fn measure_search_needs_text_and_file() {
        let a = parse(&["--measure-search", "ord", "a.pdf"]).unwrap_or_default();
        assert_eq!(a.measure_search.as_deref(), Some("ord"));
        assert!(parse(&["--measure-search", "ord"]).is_err());
        assert!(parse(&["--measure-search"]).is_err());
    }

    #[test]
    fn psn_argument_ignored() {
        assert_eq!(parse(&["-psn_0_12345"]), Ok(Args::default()));
    }
}
