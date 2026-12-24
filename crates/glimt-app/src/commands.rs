//! Everything the menus can do, with names and shortcuts. The menu bar of
//! macOS (`macos_open.rs`) is made from [`MENUS`]. Windows has no menu bar,
//! but a button with [`MORE`] (D-031).

use crate::strings::{self, Text};
use eframe::egui::{Key, KeyboardShortcut, Modifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    CloseTab,
    Print,
    Copy,
    SelectAll,
    Search,
    NextHit,
    PreviousHit,
    Panel,
    ZoomIn,
    ZoomOut,
    ActualSize,
    FitWidth,
    FitPage,
    PagesAuto,
    PagesNormal,
    PagesInverted,
    PagesSepia,
    ThemeSystem,
    ThemeLight,
    ThemeDark,
    ShowRecent,
    GoToPage,
    /// Adds or removes a bookmark on the page being read.
    Bookmark,
    NextTab,
    PreviousTab,
    Settings,
    Help,
    /// One of the files last read.
    Recent(usize),
}

pub enum Item {
    Do(Command),
    /// The files last read.
    Recent,
    Menu(Text, &'static [Item]),
    /// Says what the choices after it are.
    Title(Text),
    Line,
}

use Command as C;
use Item::{Do, Line, Title};

pub const LOOK: &[Item] = &[
    Title(strings::PAGE_MODE),
    Do(C::PagesAuto),
    Do(C::PagesNormal),
    Do(C::PagesInverted),
    Do(C::PagesSepia),
    Line,
    Title(strings::THEME),
    Do(C::ThemeSystem),
    Do(C::ThemeLight),
    Do(C::ThemeDark),
    Line,
    Do(C::ShowRecent),
];

/// In the menu that macOS names after the program.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub const PROGRAM: &[Item] = &[Do(C::Settings)];

/// Behind the button "…" on Windows: what has no button of its own, and what
/// is looked for in a menu.
pub const MORE: &[Item] = &[
    Do(C::Open),
    Item::Menu(strings::OPEN_RECENT, &[Item::Recent]),
    Do(C::Print),
    Line,
    Do(C::Copy),
    Do(C::SelectAll),
    Line,
    Do(C::GoToPage),
    Do(C::Bookmark),
    Item::Menu(
        strings::MENU_ZOOM,
        &[
            Do(C::ZoomIn),
            Do(C::ZoomOut),
            Line,
            Do(C::ActualSize),
            Do(C::FitWidth),
            Do(C::FitPage),
        ],
    ),
    Line,
    Do(C::Settings),
    Do(C::Help),
];

/// The menu of a right click (`context.rs`): on selected text, and on the page.
pub const SELECTED: &[Item] = &[Do(C::Copy)];
pub const PAGE: &[Item] = &[
    Do(C::SelectAll),
    Line,
    Do(C::FitWidth),
    Do(C::FitPage),
    Line,
    Do(C::GoToPage),
];

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub const MENUS: &[(Text, &[Item])] = &[
    (
        strings::MENU_FILE,
        &[
            Do(C::Open),
            Item::Menu(strings::OPEN_RECENT, &[Item::Recent]),
            Line,
            Do(C::CloseTab),
            Line,
            Do(C::Print),
        ],
    ),
    (
        strings::MENU_EDIT,
        &[
            Do(C::Copy),
            Do(C::SelectAll),
            Line,
            Do(C::Search),
            Do(C::NextHit),
            Do(C::PreviousHit),
        ],
    ),
    (
        strings::MENU_VIEW,
        &[
            Do(C::Panel),
            Line,
            Do(C::ZoomIn),
            Do(C::ZoomOut),
            Do(C::ActualSize),
            Do(C::FitWidth),
            Do(C::FitPage),
            Line,
            Item::Menu(strings::LOOK, LOOK),
        ],
    ),
    (
        strings::MENU_GO,
        &[
            Do(C::GoToPage),
            Do(C::Bookmark),
            Line,
            Do(C::NextTab),
            Do(C::PreviousTab),
        ],
    ),
    (strings::MENU_HELP, &[Do(C::Help)]),
];

/// In the order their shortcuts are tried: those with Shift before the same
/// without, which accept it too.
pub const ALL: [Command; 28] = [
    C::PreviousTab,
    C::NextTab,
    C::CloseTab,
    C::Print,
    C::Panel,
    C::Search,
    C::SelectAll,
    C::GoToPage,
    C::Bookmark,
    C::PreviousHit,
    C::NextHit,
    C::ZoomIn,
    C::ZoomOut,
    C::FitPage,
    C::FitWidth,
    C::ActualSize,
    C::Open,
    C::Help,
    C::Settings,
    C::Copy,
    C::PagesAuto,
    C::PagesNormal,
    C::PagesInverted,
    C::PagesSepia,
    C::ThemeSystem,
    C::ThemeLight,
    C::ThemeDark,
    C::ShowRecent,
];

const fn keys(modifiers: Modifiers, key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(modifiers, key)
}

const MAC: bool = cfg!(target_os = "macos");
const MAC_CMD_SHIFT: Modifiers = Modifiers::MAC_CMD.plus(Modifiers::SHIFT);

impl Command {
    /// Its shortcuts. The first is the one shown.
    pub const fn shortcuts(self) -> &'static [KeyboardShortcut] {
        const CMD: Modifiers = Modifiers::COMMAND;
        match self {
            C::Open => const { &[keys(CMD, Key::O)] },
            C::CloseTab => const { &[keys(CMD, Key::W)] },
            C::Print => const { &[keys(CMD, Key::P)] },
            C::Copy => const { &[keys(CMD, Key::C)] },
            C::SelectAll => const { &[keys(CMD, Key::A)] },
            C::Search => const { &[keys(CMD, Key::F)] },
            // Besides Enter and Shift+Enter in the search field.
            C::NextHit if MAC => const { &[keys(CMD, Key::G)] },
            C::NextHit => const { &[keys(Modifiers::NONE, Key::F3)] },
            C::PreviousHit if MAC => const { &[keys(CMD.plus(Modifiers::SHIFT), Key::G)] },
            C::PreviousHit => const { &[keys(Modifiers::SHIFT, Key::F3)] },
            C::Panel => const { &[keys(CMD, Key::B)] },
            // On many keyboards "+" is a shifted "=".
            C::ZoomIn => const { &[keys(CMD, Key::Plus), keys(CMD, Key::Equals)] },
            C::ZoomOut => const { &[keys(CMD, Key::Minus)] },
            // As in Adobe Reader and others.
            C::FitPage => const { &[keys(CMD, Key::Num0)] },
            C::ActualSize => const { &[keys(CMD, Key::Num1)] },
            C::FitWidth => const { &[keys(CMD, Key::Num2)] },
            // Cmd+G is "next hit" on macOS.
            C::GoToPage if MAC => const { &[keys(CMD.plus(Modifiers::ALT), Key::G)] },
            C::GoToPage => const { &[keys(CMD, Key::G)] },
            C::Bookmark => const { &[keys(CMD, Key::D)] },
            // Ctrl also on macOS, where Cmd+Tab belongs to the system. The
            // second is macOS's own.
            C::NextTab => {
                const {
                    &[
                        keys(Modifiers::CTRL, Key::Tab),
                        keys(MAC_CMD_SHIFT, Key::CloseBracket),
                    ]
                }
            }
            C::PreviousTab => {
                const {
                    &[
                        keys(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::Tab),
                        keys(MAC_CMD_SHIFT, Key::OpenBracket),
                    ]
                }
            }
            C::Help => const { &[keys(Modifiers::NONE, Key::F1)] },
            C::Settings => const { &[keys(CMD, Key::Comma)] },
            _ => &[],
        }
    }

    pub fn text(self) -> &'static str {
        let text = match self {
            C::Open => strings::OPEN_BUTTON,
            C::CloseTab => strings::CLOSE_TAB,
            C::Print => strings::PRINT,
            C::Copy => strings::MENU_COPY,
            C::SelectAll => strings::SELECT_ALL,
            C::Search => strings::MENU_SEARCH,
            C::NextHit => strings::NEXT_HIT,
            C::PreviousHit => strings::PREVIOUS_HIT,
            C::Panel => strings::PANEL,
            C::ZoomIn => strings::ZOOM_IN,
            C::ZoomOut => strings::ZOOM_OUT,
            C::ActualSize => strings::ZOOM_ACTUAL,
            C::FitWidth => strings::FIT_WIDTH,
            C::FitPage => strings::FIT_PAGE,
            C::PagesAuto => strings::MODE_AUTO,
            C::PagesNormal => strings::MODE_NORMAL,
            C::PagesInverted => strings::MODE_INVERTED,
            C::PagesSepia => strings::MODE_SEPIA,
            C::ThemeSystem => strings::THEME_SYSTEM,
            C::ThemeLight => strings::THEME_LIGHT,
            C::ThemeDark => strings::THEME_DARK,
            C::ShowRecent => strings::SHOW_RECENT,
            C::GoToPage => strings::MENU_GO_TO_PAGE,
            C::Bookmark => strings::BOOKMARK_PAGE,
            C::NextTab => strings::NEXT_TAB,
            C::PreviousTab => strings::PREVIOUS_TAB,
            C::Help => strings::HELP,
            C::Settings => strings::MENU_SETTINGS,
            C::Recent(_) => strings::OPEN_RECENT,
        };
        text.get()
    }

    /// A number for the system's menu to remember it by.
    pub fn tag(self) -> usize {
        match self {
            C::Recent(n) => ALL.len() + n,
            _ => ALL.iter().position(|c| *c == self).unwrap_or(0),
        }
    }

    #[cfg(any(target_os = "macos", test))]
    pub fn from_tag(tag: usize) -> Self {
        let recent = || C::Recent(tag - ALL.len());
        ALL.get(tag).copied().unwrap_or_else(recent)
    }
}

/// Which commands are possible now, and which choices are made: one bit for
/// each tag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub enabled: u64,
    pub checked: u64,
}

impl Status {
    pub fn is_enabled(self, command: Command) -> bool {
        self.enabled >> command.tag() & 1 == 1
    }

    pub fn is_checked(self, command: Command) -> bool {
        self.checked >> command.tag() & 1 == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(items: &[Item]) -> Vec<Command> {
        let inside = |item: &Item| match item {
            Do(c) => vec![*c],
            Item::Menu(_, items) => commands(items),
            _ => Vec::new(),
        };
        items.iter().flat_map(inside).collect()
    }

    #[test]
    fn every_command_is_in_the_menus_once() {
        let listed: Vec<_> = MENUS
            .iter()
            .flat_map(|(_, items)| commands(items))
            .chain(commands(PROGRAM))
            .collect();
        for command in ALL {
            assert_eq!(listed.iter().filter(|c| **c == command).count(), 1);
            assert_eq!(Command::from_tag(command.tag()), command);
        }
        assert_eq!(listed.len(), ALL.len());
        // Windows: the others have a button, a tab or a shortcut.
        let more = commands(MORE);
        for command in ALL.iter().filter(|c| !more.contains(c)) {
            let other = [C::CloseTab, C::NextTab, C::PreviousTab, C::Panel, C::Search];
            let hits = [C::NextHit, C::PreviousHit];
            let look = commands(LOOK);
            assert!(
                other.contains(command) || hits.contains(command) || look.contains(command),
                "{command:?}"
            );
        }
        assert_eq!(Command::from_tag(C::Recent(3).tag()), C::Recent(3));
        assert!(C::Recent(crate::state::MAX_RECENT).tag() < 64);
    }

    #[test]
    fn no_shortcut_does_two_things() {
        let all: Vec<_> = ALL.iter().flat_map(|c| c.shortcuts()).collect();
        for (n, one) in all.iter().enumerate() {
            assert!(!all[n + 1..].contains(one), "{one:?}");
        }
    }
}
