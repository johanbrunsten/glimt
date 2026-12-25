//! All user-facing text, in Swedish and English. Every text is a pair, so none
//! can lack a translation, and which half is shown is decided when it is
//! shown (`language.rs`).

use crate::language::{self, Language};
use eframe::egui::{RichText, WidgetText};
use glimt_core::EngineError;

pub const APP_NAME: &str = "Glimt";

/// A text in every language. Can be used as a `str`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Text {
    sv: &'static str,
    en: &'static str,
}

const fn text(sv: &'static str, en: &'static str) -> Text {
    Text { sv, en }
}

fn english() -> bool {
    language::current() == Language::English
}

impl Text {
    /// In the language that is shown now.
    pub fn get(self) -> &'static str {
        if english() {
            self.en
        } else {
            self.sv
        }
    }
}

impl std::ops::Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        self.get()
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.get())
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.get().into()
    }
}

impl From<Text> for RichText {
    fn from(text: Text) -> Self {
        text.get().into()
    }
}

impl From<Text> for WidgetText {
    fn from(text: Text) -> Self {
        text.get().into()
    }
}

/// As written in the menu bar of macOS, where English has capitals: "Go to
/// Page…".
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn in_menu_bar(text: &str) -> String {
    if !english() {
        return text.into();
    }
    let words: Vec<&str> = text.split(' ').collect();
    let last = words.len() - 1;
    let word = |(i, word): (usize, &&str)| {
        let small = ["a", "and", "from", "in", "of", "the", "to"].contains(word);
        let mut rest = word.chars();
        match rest.next() {
            Some(first) if !small || i == 0 || i == last => {
                first.to_uppercase().chain(rest).collect()
            }
            _ => word.to_string(),
        }
    };
    let words: Vec<String> = words.iter().enumerate().map(word).collect();
    words.join(" ")
}

pub const LANGUAGE: Text = text("Språk", "Language");
pub const EMPTY_TITLE: Text = text("Ingen fil öppen", "No file open");
pub const OPEN_BUTTON: Text = text("Öppna…", "Open…");
pub const OPENING: Text = text("Öppnar…", "Opening…");
pub const DIALOG_TITLE: Text = text("Öppna PDF", "Open PDF");
pub const DIALOG_FILTER: Text = text("PDF-dokument", "PDF documents");
pub const OK: Text = text("OK", "OK");
pub const CANCEL: Text = text("Avbryt", "Cancel");
pub const PASSWORD_TITLE: Text = text(
    "Filen är lösenordsskyddad",
    "The file is password-protected",
);
pub const PASSWORD_LABEL: Text = text("Lösenord", "Password");
pub const PASSWORD_WRONG: Text = text("Fel lösenord. Försök igen.", "Wrong password. Try again.");
pub const PASSWORD_SUBMIT: Text = text("Lås upp", "Unlock");
pub const PAGE_FAILED: Text = text(
    "Sidan kunde inte visas. Den kan vara skadad.",
    "The page can’t be shown. It may be damaged.",
);

pub fn empty_hint(shortcut: &str) -> String {
    if english() {
        format!("Drop a PDF here or open one with {shortcut}.")
    } else {
        format!("Släpp en PDF här eller öppna en med {shortcut}.")
    }
}

pub const PRINT: Text = text("Skriv ut…", "Print…");
pub const PRINT_HINT: Text = text("Skriv ut", "Print");
/// What queues and print servers see, instead of the name of the file.
pub const PRINT_JOB: Text = text("Dokument från Glimt", "Document from Glimt");
pub const PRINT_LOCKED: Text = text("Utskrift är avstängd", "Printing is turned off");
pub const PRINT_FAILED: Text = text("Det gick inte att skriva ut", "Couldn’t print");
pub const PRINT_FAILED_TEXT: Text = text(
    "Kontrollera att skrivaren är påslagen och ansluten, och försök igen.",
    "Check that the printer is on and connected, and try again.",
);
pub const PRINT_INCOMPLETE: Text = text("Alla sidor skrevs inte ut", "Some pages weren’t printed");
pub const PRINT_STOP: Text = text("Avbryt utskriften", "Cancel printing");
pub const PRINT_UNFINISHED: Text = text("Utskriften är inte klar", "Printing isn’t finished");
pub const PRINT_CLOSES: Text = text(
    "Glimt stängs när alla sidor har skickats till skrivaren.",
    "Glimt closes when all pages have been sent to the printer.",
);
pub const KEEP_OPEN: Text = text("Stäng inte", "Don’t close");

pub fn printing_page(page: usize, of: usize) -> String {
    let (page, of) = (thousands(page), thousands(of));
    if english() {
        format!("Printing page {page} of {of}")
    } else {
        format!("Skriver ut sida {page} av {of}")
    }
}

/// `pages` from 0, in order. At least one.
pub fn pages_not_printed(pages: &[usize]) -> String {
    const LISTED: usize = 10;
    let listed = pages.iter().take(LISTED).map(|p| (p + 1).to_string());
    let mut list = listed.collect::<Vec<_>>().join(", ");
    if pages.len() > LISTED {
        list.push('…');
    }
    match (pages.len(), english()) {
        (1, true) => format!("Page {list} couldn’t be drawn and is blank or incomplete."),
        (_, true) => format!("Pages {list} couldn’t be drawn and are blank or incomplete."),
        (1, false) => format!("Sida {list} gick inte att rita och är tom eller ofullständig."),
        (_, false) => {
            format!("Sidorna {list} gick inte att rita och är tomma eller ofullständiga.")
        }
    }
}

pub const MENU_FILE: Text = text("Arkiv", "File");
pub const MENU_EDIT: Text = text("Redigera", "Edit");
pub const MENU_VIEW: Text = text("Visa", "View");
pub const MENU_GO: Text = text("Gå", "Go");
pub const MENU_HELP: Text = text("Hjälp", "Help");
pub const OPEN_RECENT: Text = text("Öppna senaste", "Open recent");
pub const NO_RECENT: Text = text("Inga filer", "No files");
pub const MENU_ZOOM: Text = text("Zooma", "Zoom");
/// The button "…".
pub const MORE: Text = text("Mer", "More");
pub const MENU_COPY: Text = text("Kopiera", "Copy");
pub const MENU_SEARCH: Text = text("Sök…", "Find…");
pub const MENU_GO_TO_PAGE: Text = text("Gå till sida…", "Go to page…");
pub const NEXT_TAB: Text = text("Nästa flik", "Next tab");
pub const PREVIOUS_TAB: Text = text("Föregående flik", "Previous tab");
pub const NEXT_PAGE: Text = text("Nästa sida", "Next page");
pub const PREVIOUS_PAGE: Text = text("Föregående sida", "Previous page");
pub const CONTINUE: Text = text("Fortsätt läsa", "Continue reading");
/// The name of an attachment that has none.
pub const ATTACHMENT: Text = text("Bilaga.pdf", "Attachment.pdf");
pub const ATTACHMENT_FAILED: Text = text(
    "Bilagan kunde inte hämtas. Spara den från mejlprogrammet och öppna den därifrån.",
    "The attachment couldn’t be retrieved. Save it from the mail program and open it from there.",
);

/// Shown over the tab of an attachment.
pub fn attachment_hint(name: &str) -> String {
    if english() {
        format!("{name} (temporary attachment)")
    } else {
        format!("{name} (temporär bilaga)")
    }
}

pub const DROP_HINT: Text = text(
    "Du kan också släppa en PDF var som helst i fönstret.",
    "You can also drop a PDF anywhere in the window.",
);

/// What macOS expects in every program's menus.
#[cfg(target_os = "macos")]
pub mod mac {
    use super::{text, Text};

    pub const ABOUT: Text = text("Om Glimt", "About Glimt");
    pub const SERVICES: Text = text("Tjänster", "Services");
    pub const HIDE: Text = text("Göm Glimt", "Hide Glimt");
    pub const HIDE_OTHERS: Text = text("Göm övriga", "Hide others");
    pub const SHOW_ALL: Text = text("Visa alla", "Show all");
    pub const QUIT: Text = text("Avsluta Glimt", "Quit Glimt");
    pub const WINDOW: Text = text("Fönster", "Window");
    pub const MINIMIZE: Text = text("Minimera", "Minimize");
    pub const ZOOM: Text = text("Zooma", "Zoom");
}

/// Where the reader was in a file.
pub fn continue_at(page: usize) -> String {
    if english() {
        format!("Continue on page {page}")
    } else {
        format!("Fortsätt på sida {page}")
    }
}

pub const PAGE: Text = text("Sida", "Page");
pub const PAGE_HINT: Text = text("Gå till sida", "Go to page");
pub const ZOOM_IN: Text = text("Zooma in", "Zoom in");
pub const ZOOM_OUT: Text = text("Zooma ut", "Zoom out");
pub const ZOOM_ACTUAL: Text = text("Verklig storlek", "Actual size");
pub const FIT_WIDTH: Text = text("Anpassa bredd", "Fit width");
pub const FIT_PAGE: Text = text("Anpassa sida", "Fit page");

pub const LOOK: Text = text("Utseende", "Appearance");
pub const THEME: Text = text("Gränssnitt", "Interface");
pub const THEME_SYSTEM: Text = text("Som systemet", "Same as system");
pub const THEME_LIGHT: Text = text("Ljust", "Light");
pub const THEME_DARK: Text = text("Mörkt", "Dark");
pub const PAGE_MODE: Text = text("Sidor", "Pages");
pub const MODE_AUTO: Text = text("Automatiskt", "Automatic");
pub const MODE_AUTO_HINT: Text = text(
    "Inverterade när gränssnittet är mörkt",
    "Inverted when the interface is dark",
);
pub const MODE_NORMAL: Text = text("Normala", "Normal");
pub const MODE_INVERTED: Text = text("Inverterade", "Inverted");
pub const MODE_SEPIA: Text = text("Sepia", "Sepia");

pub const RECENT: Text = text("Senaste", "Recent");
pub const SHOW_RECENT: Text = text("Visa senaste filer", "Show recent files");
pub const SHOW_RECENT_HINT: Text = text("Av: Glimt sparar inga filnamn utom de öppna flikarna. Läsplatsen sparas ändå, utan filnamn.", "Off: Glimt saves no file names except those of open tabs. Your place in each document is still saved, without its name.");
pub const RESTORE_TITLE: Text = text("Glimt avslutades oväntat", "Glimt quit unexpectedly");
pub const RESTORE_TEXT: Text = text("Det hände strax efter att flikarna från förra gången öppnades, så de öppnas inte av sig själva.", "It happened just after the tabs from last time were opened, so they are not opened automatically.");
pub const RESTORE_BUTTON: Text = text("Öppna flikarna ändå", "Open the tabs anyway");
pub const LOST_TITLE: Text = text(
    "Alla flikar kunde inte öppnas",
    "Some tabs couldn’t be opened",
);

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
        let more = names.len() - SHOWN;
        text += &if english() {
            format!("\nand {more} more")
        } else {
            format!("\noch {more} till")
        };
    }
    text
}

pub const SETTINGS: Text = text("Inställningar", "Settings");
pub const MENU_SETTINGS: Text = text("Inställningar…", "Settings…");
pub const SETTINGS_GENERAL: Text = text("Allmänt", "General");
pub const SETTINGS_PRIVACY: Text = text("Integritet", "Privacy");
pub const LOCKED: Text = text(
    "Avstängt av din organisation.",
    "Turned off by your organization.",
);
pub const REOPEN: Text = text(
    "Öppna flikarna från förra gången",
    "Open the tabs from last time",
);
pub const REOPEN_HINT: Text = text(
    "Av: Glimt sparar inte vilka flikar som är öppna.",
    "Off: Glimt doesn’t save which tabs are open.",
);
pub const START_ZOOM: Text = text("Zoom i ett nytt dokument", "Zoom in a new document");
pub const START_ZOOM_HINT: Text = text(
    "Dokument med sparad läsplats öppnas som du lämnade dem.",
    "Documents with a saved place open as you left them.",
);
pub const START_PANEL: Text = text("Sidopanelen när Glimt startar", "Sidebar when Glimt starts");
pub const START_PANEL_LAST: Text = text("Som förra gången", "Same as last time");
pub const START_PANEL_OPEN: Text = text("Öppen", "Open");
pub const START_PANEL_CLOSED: Text = text("Stängd", "Closed");
pub const PAGES_HINT: Text = text(
    "Automatiskt: inverterade när gränssnittet är mörkt.",
    "Automatic: inverted when the interface is dark.",
);
pub const STILL: Text = text("Mindre rörelse", "Reduce motion");
pub const STILL_HINT: Text = text(
    "Zoom, sidopanel och markeringar byter läge direkt.",
    "Zoom, sidebar and highlights change instantly.",
);
pub const STILL_SYSTEM: Text = text(
    "Påslaget i systemets inställningar.",
    "Turned on in the system settings.",
);
pub const SHARE: Text = text(
    "Dela kopierad text mellan mina egna enheter",
    "Share copied text between my own devices",
);
pub const SHARE_HINT: Text = if cfg!(target_os = "macos") {
    text(
        "Gäller enheter med samma Apple-konto.",
        "Applies to devices with the same Apple Account.",
    )
} else {
    text(
        "Gäller enheter med samma Microsoft- eller arbetskonto.",
        "Applies to devices with the same Microsoft or work account.",
    )
};
pub const SHARE_WARNING: Text = if cfg!(target_os = "macos") {
    text(
        "Text som du kopierar i Glimt kan då lämna datorn. Den skickas till dina egna enheter med \
     Apples Universella urklipp. Glimt kan inte styra eller se hur den överförs. Slå inte på \
     det om du arbetar med känsliga dokument.",
        "Text that you copy in Glimt can then leave the computer. It is sent to your own \
     devices with Apple’s Universal Clipboard. Glimt can’t control or see how it is \
     transferred. Don’t turn this on if you work with sensitive documents.",
    )
} else {
    text(
        "Text som du kopierar i Glimt kan då lämna datorn. Är synkning av Urklipp på i Windows \
     skickas den till dina egna enheter genom Microsofts molntjänst. Glimt kan inte styra \
     eller se hur den överförs. Slå inte på det om du arbetar med känsliga dokument.",
        "Text that you copy in Glimt can then leave the computer. If clipboard sync is on in \
     Windows, it is sent to your own devices through Microsoft’s cloud service. Glimt can’t \
     control or see how it is transferred. Don’t turn this on if you work with sensitive \
     documents.",
    )
};
pub const SHARE_ANYWAY: Text = text("Slå på delning", "Turn on sharing");
pub const RECENT_HINT: Text = text(
    "Av: listan töms, och inga nya filnamn läggs till.",
    "Off: the list is cleared, and no new file names are added.",
);
pub const PLACES: Text = text(
    "Kom ihåg var jag var i varje dokument",
    "Remember my place in each document",
);
pub const PLACES_HINT: Text = text(
    "Sparas utan filnamn. Av: alla sparade läsplatser tas bort.",
    "Saved without file names. Off: all saved places are removed.",
);
pub const CLEAR_HISTORY: Text = text("Rensa historik", "Clear history");
pub const CLEAR_HINT: Text = text(
    "Tar bort senaste filer, läsplatser och alla bokmärken. Öppna flikar finns kvar.",
    "Removes recent files, saved places and all bookmarks. Open tabs are kept.",
);
pub const CLEAR_ANYWAY: Text = text("Rensa allt", "Clear everything");

/// Asked first if there are any, since nobody else has them.
pub fn clear_bookmarks(count: usize) -> String {
    match (count, english()) {
        (1, true) => "Your bookmark is removed too. This can’t be undone.".into(),
        (n, true) => {
            let n = thousands(n);
            format!("Your {n} bookmarks are removed too. This can’t be undone.")
        }
        (1, false) => "Även ditt bokmärke tas bort. Det går inte att ångra.".into(),
        (n, false) => {
            let n = thousands(n);
            format!("Även dina {n} bokmärken tas bort. Det går inte att ångra.")
        }
    }
}

pub const CLEARED: Text = text(
    "Historiken är rensad. Öppna flikar finns kvar tills du stänger dem.",
    "The history is cleared. Open tabs are kept until you close them.",
);
pub const ABOUT_PRIVACY: Text = text("Läs om integritet", "Read about privacy");
/// Shown in the browser, after the reader has agreed.
pub const PRIVACY_PAGE: Text = text(
    "https://github.com/johanbrunsten/glimt/blob/main/docs/integritet.md",
    "https://github.com/johanbrunsten/glimt/blob/main/docs/privacy.md",
);

pub const HELP: Text = text("Kortkommandon", "Keyboard shortcuts");
pub const CLOSE: Text = text("Stäng", "Close");
pub const SWITCH_TAB: Text = text("Nästa och föregående flik", "Next and previous tab");
pub const SWITCH_HIT: Text = text("Nästa och föregående träff", "Next and previous match");
pub const SWITCH_HIT_TYPING: Text = text("I sökfältet", "In the search field");
pub const SCREENFUL: Text = text("En skärm ner och upp", "One screen down and up");
pub const SCREENFUL_KEYS: Text = text("Blanksteg   Skift+Blanksteg", "Space   Shift+Space");
pub const ENDS: Text = text("Början och slutet", "Beginning and end");
pub const ENDS_KEYS: Text = text("Home   End", "Home   End");
pub const ZOOM: Text = text("Zooma in och ut", "Zoom in and out");
pub const SELECT_ALL: Text = text("Markera all text", "Select all text");
pub const COPY: Text = text("Kopiera markerad text", "Copy selected text");

pub fn version(number: &str) -> String {
    format!("{APP_NAME} {number}")
}

pub const CLOSE_TAB: Text = text("Stäng fliken", "Close tab");
pub const ALL_TABS: Text = text("Alla öppna dokument", "All open documents");
pub const PANEL: Text = text("Sidopanel", "Sidebar");
pub const PANEL_PAGES: Text = text("Sidor", "Pages");
pub const PANEL_OUTLINE: Text = text("Innehåll", "Contents");
pub const BOOKMARKS: Text = text("Bokmärken", "Bookmarks");
/// In menus, with a check mark if the page has one.
pub const BOOKMARK_PAGE: Text = text("Bokmärk sidan", "Bookmark page");
pub const ADD_BOOKMARK: Text = text("Lägg till bokmärke", "Add bookmark");
pub const REMOVE_BOOKMARK: Text = text("Ta bort bokmärket", "Remove bookmark");
pub const RENAME_BOOKMARK: Text = text("Byt namn", "Rename");
pub const BOOKMARK_NAME: Text = text("Bokmärkets namn", "Name of the bookmark");
/// Over the list, when they are not kept.
pub const BOOKMARKS_LOCKED: Text = text(
    "Din organisation har stängt av sparade bokmärken. De försvinner när du stänger fliken.",
    "Your organization has turned off saved bookmarks. They are gone when you close the tab.",
);
pub const BOOKMARKS_ATTACHMENT: Text = text(
    "Det här är en bilaga. Bokmärkena försvinner när du stänger fliken.",
    "This is an attachment. The bookmarks are gone when you close the tab.",
);

pub fn bookmark_page(page: usize, marked: bool) -> String {
    match (english(), marked) {
        (true, false) => format!("Bookmark page {page}"),
        (true, true) => format!("Remove bookmark on page {page}"),
        (false, false) => format!("Bokmärk sidan {page}"),
        (false, true) => format!("Ta bort bokmärket på sidan {page}"),
    }
}

pub fn no_bookmarks(shortcut: &str) -> String {
    if english() {
        format!("No bookmarks yet. {shortcut} adds one to the page you are reading.")
    } else {
        format!("Inga bokmärken än. {shortcut} lägger till ett på sidan du läser.")
    }
}

/// A thumbnail of a page with a bookmark, for screen readers.
pub fn bookmarked(page: &str) -> String {
    if english() {
        format!("{page}, bookmarked")
    } else {
        format!("{page}, bokmärkt")
    }
}

pub const OUTLINE_LOADING: Text = text("Läser in…", "Loading…");
pub const OUTLINE_EMPTY: Text = text(
    "Dokumentet har ingen innehållsförteckning.",
    "The document has no table of contents.",
);
pub const UNTITLED: Text = text("Utan rubrik", "Untitled");
pub const FOLD: Text = text("Fäll ihop", "Collapse");
pub const UNFOLD: Text = text("Fäll ut", "Expand");

pub const LINK_TITLE: Text = text(
    "Öppna länken utanför Glimt?",
    "Open the link outside Glimt?",
);
pub const LINK_TEXT: Text = text(
    "Dokumentet vill öppna den här adressen:",
    "The document wants to open this address:",
);
pub const LINK_OPEN: Text = text("Öppna", "Open");
pub const LINK_BLOCKED_TITLE: Text = text("Länken är blockerad", "The link is blocked");
pub const LINK_BLOCKED: Text = text(
    "Glimt öppnar bara webbadresser och e-postadresser. Länken leder till:",
    "Glimt only opens web and email addresses. The link goes to:",
);
pub const LINK_FAILED_TITLE: Text = text("Länken kunde inte öppnas", "The link couldn’t be opened");
pub const LINK_FAILED: Text = text(
    "Systemet hittade inget program för adressen:",
    "The system found no program for the address:",
);

/// Tells tabs with the same file name apart.
pub fn name_in_folder(name: &str, folder: &str) -> String {
    format!("{name} – {folder}")
}

pub const SEARCH: Text = text("Sök", "Search");
pub const SEARCH_HINT: Text = text("Sök i dokumentet", "Search the document");
pub const SEARCH_HINT_ALL: Text = text("Sök i alla flikar", "Search all tabs");
/// Where to search: in the document that is shown, or in all.
pub const SCOPE_ONE: Text = text("Dokumentet", "This document");
pub const SCOPE_ALL: Text = text("Alla flikar", "All tabs");
pub const SHOW_FEWER: Text = text("Visa färre", "Show fewer");
pub const NO_TEXT_ANYWHERE: Text = text(
    "Inget av dokumenten har text att söka i.",
    "None of the documents has text to search.",
);

pub fn show_all(count: usize) -> String {
    if english() {
        format!("Show all {}", thousands(count))
    } else {
        format!("Visa alla {}", thousands(count))
    }
}

/// Documents in which nothing can be found.
pub fn without_text(documents: usize) -> String {
    match (documents, english()) {
        (1, true) => "1 document has no text to search".into(),
        (n, true) => format!("{n} documents have no text to search"),
        (n, false) => format!("{n} dokument saknar text att söka i"),
    }
}

pub const WHOLE_WORDS: Text = text("Hela ord", "Whole words");
pub const WHOLE_WORDS_HINT: Text = text(
    "Bara hela ord, stavade som du skriver dem. Annars visas även liknande ord, efter de exakta träffarna.",
    "Only whole words, spelt as you type them. Otherwise similar words are shown too, after the exact matches.",
);
pub const NEXT_HIT: Text = text("Nästa träff", "Next match");
pub const PREVIOUS_HIT: Text = text("Föregående träff", "Previous match");
pub const SHIFT_ENTER: Text = text("Skift+Enter", "Shift+Enter");
pub const NO_HITS: Text = text("Inga träffar", "No matches");
pub const NO_EXACT: Text = text("Inga exakta", "None exact");
pub const NO_TEXT: Text = text(
    "Dokumentet har ingen text att söka i.",
    "The document has no text to search.",
);

/// In the menu of a right click on a link.
pub const FOLLOW_LINK: Text = text("Öppna länken", "Open link");
pub const COPY_LINK: Text = text("Kopiera länkadressen", "Copy link address");
/// In the menu of a right click on selected text.
pub const SEARCH_SELECTED: Text = text("Sök efter markeringen", "Search for selection");

pub fn go_to_page(page: usize) -> String {
    if english() {
        format!("Go to page {page}")
    } else {
        format!("Gå till sidan {page}")
    }
}

pub fn page_number(page: usize) -> String {
    format!("{PAGE} {page}")
}

/// Above the matches that are not exact.
pub fn similar_title(total: usize, capped: bool) -> String {
    let total = thousands(total) + if capped { "+" } else { "" };
    if english() {
        format!("Similar ({total})")
    } else {
        format!("Liknande ({total})")
    }
}

/// "liknande 2 av 5", or "5 liknande" when none is chosen.
pub fn similar(chosen: Option<usize>, total: usize, capped: bool) -> String {
    let total = thousands(total) + if capped { "+" } else { "" };
    match (chosen, english()) {
        (Some(n), true) => format!("similar {} of {total}", thousands(n)),
        (Some(n), false) => format!("liknande {} av {total}", thousands(n)),
        (None, true) => format!("{total} similar"),
        (None, false) => format!("{total} liknande"),
    }
}

/// "3 av 128", or "128 träffar" when none is chosen yet.
pub fn hits(chosen: Option<usize>, total: usize, capped: bool) -> String {
    let total = thousands(total) + if capped { "+" } else { "" };
    let (of, one, many) = if english() {
        ("of", "match", "matches")
    } else {
        ("av", "träff", "träffar")
    };
    match chosen {
        Some(n) => format!("{} {of} {total}", thousands(n)),
        None if total == "1" => format!("1 {one}"),
        None => format!("{total} {many}"),
    }
}

pub fn searching(done: usize, pages: usize) -> String {
    if english() {
        format!("searching, {}%", done * 100 / pages.max(1))
    } else {
        format!("söker, {} %", done * 100 / pages.max(1))
    }
}

/// Groups digits by three, with a no-break space or a comma.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if english() { ',' } else { '\u{a0}' });
        }
        out.push(d);
    }
    out
}

pub fn of_pages(count: usize) -> String {
    if english() {
        format!("of {count}")
    } else {
        format!("av {count}")
    }
}

pub fn percent(zoom: f64) -> String {
    if english() {
        format!("{:.0}%", zoom * 100.0)
    } else {
        format!("{:.0} %", zoom * 100.0)
    }
}

/// A tooltip with its keyboard shortcut.
pub fn with_shortcut(text: &str, shortcut: &str) -> String {
    format!("{text} ({shortcut})")
}

pub fn window_title(file: &str) -> String {
    format!("{file} – {APP_NAME}")
}

pub fn open_failed_title(file: &str) -> String {
    if english() {
        format!("Couldn’t open “{file}”")
    } else {
        format!("Kunde inte öppna ”{file}”")
    }
}

/// What went wrong, in words that help the reader act.
pub fn open_error(error: &EngineError) -> &'static str {
    let text = match error {
        EngineError::NotFound => text(
            "Filen finns inte. Den kan ha flyttats eller tagits bort.",
            "The file doesn’t exist. It may have been moved or deleted.",
        ),
        EngineError::AccessDenied => text(
            "Du har inte behörighet att läsa filen.",
            "You don’t have permission to read the file.",
        ),
        EngineError::Empty => text("Filen är tom.", "The file is empty."),
        EngineError::NotPdf => text("Filen är inte en PDF.", "The file is not a PDF."),
        EngineError::NeedsPassword | EngineError::WrongPassword => text(
            "Filen är lösenordsskyddad.",
            "The file is password-protected.",
        ),
        EngineError::Open(_)
        | EngineError::PageOutOfRange { .. }
        | EngineError::Render(_)
        | EngineError::Cancelled => text(
            "Filen är skadad och går inte att läsa.",
            "The file is damaged and can’t be read.",
        ),
        EngineError::Panicked(_) => text(
            "Ett internt fel uppstod när filen skulle läsas.",
            "An internal error occurred while reading the file.",
        ),
    };
    text.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        assert_eq!(hits(Some(3), 128, false), "3 av 128");
        assert_eq!(hits(None, 1, false), "1 träff");
        assert_eq!(similar(Some(2), 5, false), "liknande 2 av 5");
        assert_eq!(similar(None, 10_000, true), "10\u{a0}000+ liknande");
        assert_eq!(hits(Some(1), 100_000, true), "1 av 100\u{a0}000+");
    }

    #[test]
    fn english() {
        language::choose(Some(Language::English));
        assert_eq!(hits(Some(3), 1280, false), "3 of 1,280");
        assert_eq!(hits(None, 1, false), "1 match");
        assert_eq!(percent(1.25), "125%");
        assert_eq!(OPENING.get(), "Opening…");
        assert_eq!(in_menu_bar(&MENU_GO_TO_PAGE), "Go to Page…");
        assert_eq!(in_menu_bar(&ZOOM_IN), "Zoom In");
        assert_eq!(in_menu_bar(""), "");
        language::choose(Some(Language::Swedish));
        assert_eq!(in_menu_bar(&MENU_GO_TO_PAGE), "Gå till sida…");
    }
}
