//! The settings (D-034): what the reader chooses once. Each choice applies at
//! once and is saved with the others (`state.rs`).

use crate::language::Language;
use crate::look::PageMode;
use crate::policy::Locks;
use crate::state::{Choices, StartZoom};
use crate::strings::{self, Text};
use crate::{panel, theme};
use eframe::egui::{self, RichText, ThemePreference};

pub const WIDTH: f32 = 470.0;
/// The same for all parts, so that the window does not jump.
const HEIGHT: f32 = 330.0;

/// The window, while it is open.
#[derive(Debug, Clone, Copy, Default)]
pub struct Settings {
    part: usize,
    /// Sharing has been asked for, and what it means is being shown.
    asking: bool,
    /// The history has been cleared since the window was opened.
    cleared: bool,
    /// Asked before the bookmarks go too.
    clearing: bool,
}

/// What a choice does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    ClearHistory,
    ReadAboutPrivacy,
}

impl Settings {
    /// `name` is general, look or privacy.
    pub fn at(name: &str) -> Self {
        let part = ["general", "look", "privacy"]
            .iter()
            .position(|n| *n == name);
        Self {
            part: part.unwrap_or(0),
            ..Self::default()
        }
    }

    /// Shows the choices and changes them. `still` is whether the system
    /// already asks for less motion, and `bookmarks` how many there are.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        choices: &mut Choices,
        locks: Locks,
        still: bool,
        bookmarks: usize,
    ) -> Option<Act> {
        let parts = [
            strings::SETTINGS_GENERAL,
            strings::LOOK,
            strings::SETTINGS_PRIVACY,
        ];
        if let Some(part) = panel::segments(ui, &parts, self.part) {
            *self = Self {
                part,
                ..Self::default()
            };
        }
        let room = ui.ctx().content_rect().height() - 190.0;
        let height = HEIGHT.min(room.max(80.0));
        let mut act = None;
        egui::ScrollArea::vertical()
            .id_salt(("settings", self.part))
            .auto_shrink(false)
            .max_height(height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                match self.part {
                    0 => general(ui, choices, locks),
                    1 => look(ui, choices, still),
                    _ => act = self.privacy(ui, choices, locks, bookmarks),
                }
            });
        act
    }

    fn privacy(
        &mut self,
        ui: &mut egui::Ui,
        choices: &mut Choices,
        locks: Locks,
        bookmarks: usize,
    ) -> Option<Act> {
        let mut act = None;
        let mut share = choices.share;
        if check(
            ui,
            &mut share,
            strings::SHARE,
            strings::SHARE_HINT,
            locks.share,
        ) {
            // Off at once, but on only after the reader has seen what it
            // means. Until then the box stays empty.
            self.asking = share && !self.asking;
            choices.share = false;
        }
        if self.asking && !locks.share {
            egui::Frame::new()
                .fill(theme::sunken(ui.visuals()))
                .corner_radius(8.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(strings::SHARE_WARNING);
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        if ui.button(strings::CANCEL).clicked() {
                            self.asking = false;
                        }
                        if ui.button(strings::SHARE_ANYWAY).clicked() {
                            self.asking = false;
                            choices.share = true;
                        }
                    });
                });
        }
        check(
            ui,
            &mut choices.show_recent,
            strings::SHOW_RECENT,
            strings::RECENT_HINT,
            locks.recent,
        );
        check(
            ui,
            &mut choices.places,
            strings::PLACES,
            strings::PLACES_HINT,
            locks.places,
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(strings::CLEAR_HISTORY).clicked() {
                self.clearing = bookmarks > 0;
                self.cleared = !self.clearing;
                act = self.cleared.then_some(Act::ClearHistory);
            }
            if ui.button(strings::ABOUT_PRIVACY).clicked() {
                act = Some(Act::ReadAboutPrivacy);
            }
        });
        if self.clearing {
            egui::Frame::new()
                .fill(theme::sunken(ui.visuals()))
                .corner_radius(8.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(strings::clear_bookmarks(bookmarks));
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        if ui.button(strings::CANCEL).clicked() {
                            self.clearing = false;
                        }
                        if ui.button(strings::CLEAR_ANYWAY).clicked() {
                            self.clearing = false;
                            self.cleared = true;
                            act = Some(Act::ClearHistory);
                        }
                    });
                });
        }
        let text = if self.cleared {
            strings::CLEARED
        } else {
            strings::CLEAR_HINT
        };
        ui.label(RichText::new(text).weak().size(12.0));
        act
    }
}

fn general(ui: &mut egui::Ui, choices: &mut Choices, locks: Locks) {
    let [swedish, english] = Language::ALL.map(|l| (Some(l), l.name()));
    pick(
        ui,
        strings::LANGUAGE,
        &mut choices.language,
        &[(None, strings::THEME_SYSTEM.get()), swedish, english],
    );
    check(
        ui,
        &mut choices.reopen,
        strings::REOPEN,
        strings::REOPEN_HINT,
        locks.reopen,
    );
    pick(
        ui,
        strings::START_ZOOM,
        &mut choices.zoom,
        &[
            (StartZoom::Width, strings::FIT_WIDTH),
            (StartZoom::Page, strings::FIT_PAGE),
            (StartZoom::Actual, strings::ZOOM_ACTUAL),
        ],
    );
    hint(ui, strings::START_ZOOM_HINT, 0.0);
    pick(
        ui,
        strings::START_PANEL,
        &mut choices.start_panel,
        &[
            (None, strings::START_PANEL_LAST),
            (Some(true), strings::START_PANEL_OPEN),
            (Some(false), strings::START_PANEL_CLOSED),
        ],
    );
}

fn look(ui: &mut egui::Ui, choices: &mut Choices, still: bool) {
    pick(
        ui,
        strings::THEME,
        &mut choices.theme,
        &[
            (ThemePreference::System, strings::THEME_SYSTEM),
            (ThemePreference::Light, strings::THEME_LIGHT),
            (ThemePreference::Dark, strings::THEME_DARK),
        ],
    );
    pick(
        ui,
        strings::PAGE_MODE,
        &mut choices.pages,
        &[
            (None, strings::MODE_AUTO),
            (Some(PageMode::Normal), strings::MODE_NORMAL),
            (Some(PageMode::Inverted), strings::MODE_INVERTED),
            (Some(PageMode::Sepia), strings::MODE_SEPIA),
        ],
    );
    hint(ui, strings::PAGES_HINT, 0.0);
    ui.add_space(6.0);
    if still {
        let mut on = true;
        tick(ui, false, &mut on, strings::STILL);
        hint(ui, strings::STILL_SYSTEM, INDENT);
    } else {
        tick(ui, true, &mut choices.still, strings::STILL);
        hint(ui, strings::STILL_HINT, INDENT);
    }
}

/// Where the text of a check box begins.
const INDENT: f32 = 18.0;

fn hint(ui: &mut egui::Ui, text: Text, indent: f32) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(indent);
        let text = RichText::new(text).weak().size(12.0);
        ui.add(egui::Label::new(text).wrap());
    });
}

/// Returns whether it was pressed.
fn tick(ui: &mut egui::Ui, enabled: bool, on: &mut bool, text: Text) -> bool {
    let shown = ui.scope(|ui| {
        theme::outline_choices(ui);
        ui.add_enabled(enabled, egui::Checkbox::new(on, text))
    });
    shown.inner.clicked()
}

/// A choice with an explanation. Off, and says why, if the organisation has
/// turned it off. Returns whether it was pressed.
fn check(ui: &mut egui::Ui, on: &mut bool, text: Text, about: Text, locked: bool) -> bool {
    ui.add_space(6.0);
    let pressed = if locked {
        let mut off = false;
        tick(ui, false, &mut off, text)
    } else {
        tick(ui, true, on, text)
    };
    hint(ui, if locked { strings::LOCKED } else { about }, INDENT);
    pressed
}

fn pick<T: Copy + PartialEq, N: Copy + Into<egui::WidgetText>>(
    ui: &mut egui::Ui,
    title: Text,
    chosen: &mut T,
    options: &[(T, N)],
) {
    ui.add_space(8.0);
    let font = egui::FontFamily::Name(crate::fonts::MEDIUM.into());
    ui.label(RichText::new(title).font(egui::FontId::new(13.0, font)));
    ui.horizontal_wrapped(|ui| {
        theme::outline_choices(ui);
        ui.spacing_mut().item_spacing.x = 16.0;
        for &(value, name) in options {
            ui.radio_value(chosen, value, name);
        }
    });
}
