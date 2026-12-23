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

pub const MENU_FILE: &str = "Arkiv";
pub const MENU_EDIT: &str = "Redigera";
pub const MENU_VIEW: &str = "Visa";
pub const MENU_GO: &str = "Gå";
pub const MENU_HELP: &str = "Hjälp";
pub const OPEN_RECENT: &str = "Öppna senaste";
pub const NO_RECENT: &str = "Inga filer";
pub const MENU_ZOOM: &str = "Zooma";
/// The button "…".
pub const MORE: &str = "Mer";
pub const MENU_COPY: &str = "Kopiera";
pub const MENU_SEARCH: &str = "Sök…";
pub const MENU_GO_TO_PAGE: &str = "Gå till sida…";
pub const NEXT_TAB: &str = "Nästa flik";
pub const PREVIOUS_TAB: &str = "Föregående flik";
pub const NEXT_PAGE: &str = "Nästa sida";
pub const PREVIOUS_PAGE: &str = "Föregående sida";
pub const CONTINUE: &str = "Fortsätt läsa";
/// The name of an attachment that has none.
pub const ATTACHMENT: &str = "Bilaga.pdf";
pub const ATTACHMENT_FAILED: &str =
    "Bilagan kunde inte hämtas. Spara den från mejlprogrammet och öppna den därifrån.";

/// Shown over the tab of an attachment.
pub fn attachment_hint(name: &str) -> String {
    format!("{name} (temporär bilaga)")
}

pub const DROP_HINT: &str = "Du kan också släppa en PDF var som helst i fönstret.";

/// What macOS expects in every program's menus.
#[cfg(target_os = "macos")]
pub mod mac {
    pub const ABOUT: &str = "Om Glimt";
    pub const SERVICES: &str = "Tjänster";
    pub const HIDE: &str = "Göm Glimt";
    pub const HIDE_OTHERS: &str = "Göm övriga";
    pub const SHOW_ALL: &str = "Visa alla";
    pub const QUIT: &str = "Avsluta Glimt";
    pub const WINDOW: &str = "Fönster";
    pub const MINIMIZE: &str = "Minimera";
    pub const ZOOM: &str = "Zooma";
}

/// Where the reader was in a file.
pub fn continue_at(page: usize) -> String {
    format!("Fortsätt på sida {page}")
}

pub const PAGE: &str = "Sida";
pub const PAGE_HINT: &str = "Gå till sida";
pub const ZOOM_IN: &str = "Zooma in";
pub const ZOOM_OUT: &str = "Zooma ut";
pub const ZOOM_ACTUAL: &str = "Verklig storlek";
pub const FIT_WIDTH: &str = "Anpassa bredd";
pub const FIT_PAGE: &str = "Anpassa sida";

pub const LOOK: &str = "Utseende";
pub const THEME: &str = "Gränssnitt";
pub const THEME_SYSTEM: &str = "Som systemet";
pub const THEME_LIGHT: &str = "Ljust";
pub const THEME_DARK: &str = "Mörkt";
pub const PAGE_MODE: &str = "Sidor";
pub const MODE_AUTO: &str = "Automatiskt";
pub const MODE_AUTO_HINT: &str = "Inverterade när gränssnittet är mörkt";
pub const MODE_NORMAL: &str = "Normala";
pub const MODE_INVERTED: &str = "Inverterade";
pub const MODE_SEPIA: &str = "Sepia";

pub const RECENT: &str = "Senaste";
pub const SHOW_RECENT: &str = "Visa senaste filer";
pub const SHOW_RECENT_HINT: &str =
    "Av: Glimt sparar inga filnamn utom de öppna flikarna. Läsplatsen sparas ändå, utan filnamn.";
pub const RESTORE_TITLE: &str = "Glimt avslutades oväntat";
pub const RESTORE_TEXT: &str =
    "Det hände strax efter att flikarna från förra gången öppnades, så de öppnas inte av sig själva.";
pub const RESTORE_BUTTON: &str = "Öppna flikarna ändå";
pub const LOST_TITLE: &str = "Alla flikar kunde inte öppnas";

/// Files from the last session that could not be opened.
pub fn lost_files(names: &[String]) -> String {
    const SHOWN: usize = 8;
    let mut text = names
        .iter()
        .take(SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    if names.len() > SHOWN {
        text += &format!("\noch {} till", names.len() - SHOWN);
    }
    text
}

pub const SETTINGS: &str = "Inställningar";
pub const MENU_SETTINGS: &str = "Inställningar…";
pub const SETTINGS_GENERAL: &str = "Allmänt";
pub const SETTINGS_PRIVACY: &str = "Integritet";
pub const LOCKED: &str = "Avstängt av din organisation.";
pub const REOPEN: &str = "Öppna flikarna från förra gången";
pub const REOPEN_HINT: &str = "Av: Glimt sparar inte vilka flikar som är öppna.";
pub const START_ZOOM: &str = "Zoom i ett nytt dokument";
pub const START_ZOOM_HINT: &str = "Dokument med sparad läsplats öppnas som du lämnade dem.";
pub const START_PANEL: &str = "Sidopanelen när Glimt startar";
pub const START_PANEL_LAST: &str = "Som förra gången";
pub const START_PANEL_OPEN: &str = "Öppen";
pub const START_PANEL_CLOSED: &str = "Stängd";
pub const PAGES_HINT: &str = "Automatiskt: inverterade när gränssnittet är mörkt.";
pub const STILL: &str = "Mindre rörelse";
pub const STILL_HINT: &str = "Zoom, sidopanel och markeringar byter läge direkt.";
pub const STILL_SYSTEM: &str = "Påslaget i systemets inställningar.";
pub const SHARE: &str = "Dela kopierad text mellan mina egna enheter";
pub const SHARE_HINT: &str = if cfg!(target_os = "macos") {
    "Gäller enheter med samma Apple-konto. Av: texten stannar på datorn."
} else {
    "Gäller enheter med samma Microsoft- eller arbetskonto. Av: texten stannar på datorn."
};
pub const SHARE_WARNING: &str = if cfg!(target_os = "macos") {
    "Text som du kopierar i Glimt kan då lämna datorn. Den skickas till dina egna enheter med \
     Apples Universella urklipp. Glimt kan inte styra eller se hur den överförs. Slå inte på \
     det om du arbetar med känsliga dokument."
} else {
    "Text som du kopierar i Glimt kan då lämna datorn. Är synkning av Urklipp på i Windows \
     skickas den till dina egna enheter genom Microsofts molntjänst. Glimt kan inte styra \
     eller se hur den överförs. Slå inte på det om du arbetar med känsliga dokument."
};
pub const SHARE_ANYWAY: &str = "Slå på delning";
pub const RECENT_HINT: &str = "Av: listan töms, och inga nya filnamn läggs till.";
pub const PLACES: &str = "Kom ihåg var jag var i varje dokument";
pub const PLACES_HINT: &str = "Sparas utan filnamn. Av: alla sparade läsplatser tas bort.";
pub const CLEAR_HISTORY: &str = "Rensa historik";
pub const CLEAR_HINT: &str = "Tar bort senaste filer och läsplatser. Öppna flikar finns kvar.";
pub const CLEARED: &str = "Historiken är rensad. Öppna flikar finns kvar tills du stänger dem.";
pub const ABOUT_PRIVACY: &str = "Läs om integritet";
/// Shown in the browser, after the reader has agreed.
pub const PRIVACY_PAGE: &str =
    "https://github.com/johanbrunsten/glimt/blob/main/docs/integritet.md";

pub const HELP: &str = "Kortkommandon";
pub const CLOSE: &str = "Stäng";
pub const SWITCH_TAB: &str = "Nästa och föregående flik";
pub const SWITCH_HIT: &str = "Nästa och föregående träff";
pub const SWITCH_HIT_TYPING: &str = "I sökfältet";
pub const SCREENFUL: &str = "En skärm ner och upp";
pub const SCREENFUL_KEYS: &str = "Blanksteg   Skift+Blanksteg";
pub const ENDS: &str = "Början och slutet";
pub const ENDS_KEYS: &str = "Home   End";
pub const ZOOM: &str = "Zooma in och ut";
pub const SELECT_ALL: &str = "Markera all text";
pub const COPY: &str = "Kopiera markerad text";

pub fn version(number: &str) -> String {
    format!("{APP_NAME} {number}")
}

pub const CLOSE_TAB: &str = "Stäng fliken";
pub const ALL_TABS: &str = "Alla öppna dokument";
pub const PANEL: &str = "Sidopanel";
pub const PANEL_PAGES: &str = "Sidor";
pub const PANEL_OUTLINE: &str = "Innehåll";
pub const OUTLINE_LOADING: &str = "Läser in…";
pub const OUTLINE_EMPTY: &str = "Dokumentet har ingen innehållsförteckning.";
pub const UNTITLED: &str = "Utan rubrik";
pub const FOLD: &str = "Fäll ihop";
pub const UNFOLD: &str = "Fäll ut";

pub const LINK_TITLE: &str = "Öppna länken utanför Glimt?";
pub const LINK_TEXT: &str = "Dokumentet vill öppna den här adressen:";
pub const LINK_OPEN: &str = "Öppna";
pub const LINK_BLOCKED_TITLE: &str = "Länken är blockerad";
pub const LINK_BLOCKED: &str =
    "Glimt öppnar bara webbadresser och e-postadresser. Länken leder till:";
pub const LINK_FAILED_TITLE: &str = "Länken kunde inte öppnas";
pub const LINK_FAILED: &str = "Systemet hittade inget program för adressen:";

/// Tells tabs with the same file name apart.
pub fn name_in_folder(name: &str, folder: &str) -> String {
    format!("{name} – {folder}")
}

pub const SEARCH: &str = "Sök";
pub const SEARCH_HINT: &str = "Sök i dokumentet";
pub const WHOLE_WORDS: &str = "Hela ord";
pub const NEXT_HIT: &str = "Nästa träff";
pub const PREVIOUS_HIT: &str = "Föregående träff";
pub const SHIFT_ENTER: &str = "Skift+Enter";
pub const NO_HITS: &str = "Inga träffar";
pub const NO_TEXT: &str = "Dokumentet har ingen text att söka i.";

pub fn page_number(page: usize) -> String {
    format!("{PAGE} {page}")
}

/// "3 av 128", or "128 träffar" when none is chosen yet.
pub fn hits(chosen: Option<usize>, total: usize, capped: bool) -> String {
    let total = thousands(total) + if capped { "+" } else { "" };
    match chosen {
        Some(n) => format!("{} av {total}", thousands(n)),
        None if total == "1" => "1 träff".into(),
        None => format!("{total} träffar"),
    }
}

pub fn searching(done: usize, pages: usize) -> String {
    format!("söker, {} %", done * 100 / pages.max(1))
}

/// Groups digits by three with a no-break space.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(d);
    }
    out
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        assert_eq!(hits(Some(3), 128, false), "3 av 128");
        assert_eq!(hits(None, 1, false), "1 träff");
        assert_eq!(hits(Some(1), 100_000, true), "1 av 100\u{a0}000+");
    }
}
