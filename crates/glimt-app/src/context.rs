//! The menu of a right click on the pages (D-038): what can be done with the
//! link or the selected text under the pointer, or else with the page.

use crate::commands::{self, Item, Status};
use crate::document::Spot;
use crate::external::Address;
use crate::{app, strings, theme};
use eframe::egui::{self, containers::menu::menu_style, Align, Layout, Popup, PopupKind, RichText};
use glimt_core::Action as Target;

/// What the reader chose.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    Follow(Target),
    CopyLink(String),
    /// Search for the selected text.
    Search(String),
    /// Adds or removes the bookmark on this page.
    Bookmark(usize),
    Do(commands::Command),
}

pub struct Context {
    id: egui::Id,
    spot: Spot,
    /// Not shown yet.
    fresh: bool,
}

impl Context {
    pub fn new(spot: Spot, frame: u64) -> Self {
        // Of its own, or it would keep the size of the one before.
        let id = egui::Id::unique("context menu").with(frame);
        let fresh = true;
        Self { id, spot, fresh }
    }

    /// Shows the menu. Also returns whether it is still open.
    pub fn show(&mut self, ui: &egui::Ui, status: Status, fluent: bool) -> (Option<Choice>, bool) {
        let open = std::mem::take(&mut self.fresh).then_some(egui::SetOpenCommand::Bool(true));
        let ctx = ui.ctx();
        let mut popup = Popup::new(self.id, ctx.clone(), self.spot.at, ui.layer_id())
            .kind(PopupKind::Menu)
            .layout(Layout::top_down_justified(Align::Min))
            .style(menu_style)
            .open_memory(open);
        if fluent {
            popup = popup.style(theme::flyout);
        }
        let mut choice = None;
        popup.show(|ui| self.rows(ui, status, fluent, &mut choice));
        (choice, Popup::is_id_open(ctx, self.id))
    }

    fn rows(&self, ui: &mut egui::Ui, status: Status, fluent: bool, choice: &mut Option<Choice>) {
        let commands = |ui: &mut egui::Ui, items: &[Item], choice: &mut Option<Choice>| {
            let mut chosen = None;
            app::menu_items(ui, items, status, &[], fluent, &mut chosen);
            if let Some(command) = chosen {
                *choice = Some(Choice::Do(command));
            }
        };
        ui.set_min_width(if fluent { 220.0 } else { 200.0 });
        let row = |ui: &mut egui::Ui, text: &str, enabled: bool| {
            let mut button = egui::Button::new(RichText::new(text));
            if fluent {
                button = button.min_size(app::FLYOUT_ROW);
            }
            ui.add_enabled(enabled, button).clicked()
        };
        if let Some(target) = &self.spot.link {
            let name = match target {
                Target::Page { page, .. } => strings::go_to_page(page + 1),
                Target::Uri(_) => strings::FOLLOW_LINK.into(),
            };
            if row(ui, &name, true) {
                *choice = Some(Choice::Follow(target.clone()));
            }
            if let Target::Uri(uri) = target {
                if row(ui, &strings::COPY_LINK, true) {
                    *choice = Some(Choice::CopyLink(address(uri)));
                }
            }
        }
        if self.spot.selected {
            if self.spot.link.is_some() {
                commands(ui, &[Item::Line], choice);
            }
            commands(ui, commands::SELECTED, choice);
            let query = self.spot.query.as_ref();
            if row(ui, &strings::SEARCH_SELECTED, query.is_some()) {
                *choice = query.cloned().map(Choice::Search);
            }
        } else if self.spot.link.is_none() {
            // Something is selected elsewhere: do not make the reader aim.
            if status.is_enabled(commands::Command::Copy) {
                commands(ui, commands::SELECTED, choice);
            }
            commands(ui, commands::PAGE, choice);
            // The page pointed at, which need not be the one being read.
            let name = if self.spot.marked {
                strings::REMOVE_BOOKMARK
            } else {
                strings::ADD_BOOKMARK
            };
            if row(ui, &name, true) {
                *choice = Some(Choice::Bookmark(self.spot.page));
            }
            commands(
                ui,
                &[Item::Line, Item::Do(commands::Command::Print)],
                choice,
            );
        }
    }
}

/// A link's address as it is copied: without characters that cannot be seen,
/// which could do something where it is pasted.
fn address(uri: &str) -> String {
    match Address::new(uri) {
        Some(address) => address.as_str().into(),
        None => uri.chars().filter(|c| !c.is_control()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_addresses_have_no_hidden_characters() {
        assert_eq!(address("https://example.com/a"), "https://example.com/a");
        assert_eq!(address("https://e.com/a\nb"), "https://e.com/a%0Ab");
        assert_eq!(address("file:///bin/sh\r\n"), "file:///bin/sh");
    }
}
