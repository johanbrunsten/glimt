//! All user-facing text. Swedish only in v1; add languages by turning these
//! into a lookup keyed on locale, without touching call sites.

use glimt_core::EngineError;

pub const APP_NAME: &str = "Glimt";
pub const EMPTY_TITLE: &str = "Ingen fil öppen";
pub const OPEN_BUTTON: &str = "Öppna…";
pub const OPENING: &str = "Öppnar…";
pub const DIALOG_TITLE: &str = "Öppna PDF";
pub const DIALOG_FILTER: &str = "PDF-dokument";
pub const OK: &str = "OK";
pub const CANCEL: &str = "Avbryt";
pub const PASSWORD_TITLE: &str = "Filen är lösenordsskyddad";
pub const PASSWORD_LABEL: &str = "Lösenord";
pub const PASSWORD_WRONG: &str = "Fel lösenord. Försök igen.";
pub const PASSWORD_SUBMIT: &str = "Lås upp";
pub const PAGE_FAILED: &str = "Sidan kunde inte visas. Den kan vara skadad.";

pub fn empty_hint(shortcut: &str) -> String {
    format!("Släpp en PDF här eller öppna en med {shortcut}.")
}

pub const PAGE: &str = "Sida";
pub const PAGE_HINT: &str = "Gå till sida";
pub const ZOOM_IN: &str = "Zooma in";
pub const ZOOM_OUT: &str = "Zooma ut";
pub const ZOOM_ACTUAL: &str = "Verklig storlek";
pub const FIT_WIDTH: &str = "Anpassa bredd";
pub const FIT_PAGE: &str = "Anpassa sida";

pub fn of_pages(count: usize) -> String {
    format!("av {count}")
}

pub fn percent(zoom: f64) -> String {
    format!("{:.0} %", zoom * 100.0)
}

/// A tooltip with its keyboard shortcut.
pub fn with_shortcut(text: &str, shortcut: &str) -> String {
    format!("{text} ({shortcut})")
}

pub fn window_title(file: &str) -> String {
    format!("{file} – {APP_NAME}")
}

pub fn open_failed_title(file: &str) -> String {
    format!("Kunde inte öppna ”{file}”")
}

/// What went wrong, in words that help the reader act.
pub fn open_error(error: &EngineError) -> &'static str {
    match error {
        EngineError::NotFound => "Filen finns inte. Den kan ha flyttats eller tagits bort.",
        EngineError::AccessDenied => "Du har inte behörighet att läsa filen.",
        EngineError::Empty => "Filen är tom.",
        EngineError::NotPdf => "Filen är inte en PDF.",
        EngineError::NeedsPassword | EngineError::WrongPassword => "Filen är lösenordsskyddad.",
        EngineError::Open(_)
        | EngineError::PageOutOfRange { .. }
        | EngineError::Render(_)
        | EngineError::Cancelled => "Filen är skadad och går inte att läsa.",
        EngineError::Panicked(_) => "Ett internt fel uppstod när filen skulle läsas.",
    }
}
