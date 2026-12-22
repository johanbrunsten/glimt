//! Embedded Inter (SIL OFL 1.1, see assets/fonts/Inter-LICENSE.txt).
//! Two static weights only, to keep the binary small.

use eframe::egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

/// Named family for medium-weight UI text (headings, active tab).
pub const MEDIUM: &str = "inter-medium";

pub fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert(
        "inter-regular".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        MEDIUM.into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-Medium.ttf"
        ))),
    );
    fonts
        .families
        .insert(FontFamily::Proportional, vec!["inter-regular".into()]);
    // No monospace UI text in Glimt; map it to Inter so egui never lacks a font.
    fonts
        .families
        .insert(FontFamily::Monospace, vec!["inter-regular".into()]);
    fonts
        .families
        .insert(FontFamily::Name(MEDIUM.into()), vec![MEDIUM.into()]);
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, FontId, RawInput};

    /// The fonts are cut down (scripts/subset-fonts.sh). A missing character
    /// would be drawn as a box, or make egui write "Cmd" instead of "⌘".
    #[test]
    fn fonts_have_every_character_the_interface_uses() {
        let ctx = Context::default();
        ctx.set_fonts(definitions());
        ctx.run_ui(RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let own = concat!(
            include_str!("strings.rs"),
            include_str!("app.rs"),
            include_str!("panel.rs"),
            include_str!("search.rs"),
            include_str!("tabs.rs"),
        );
        // Mac keys; "å" as macOS stores it; other European languages; signs
        // common in titles.
        let more = "⌘⌥⌃⇧⏎⌫ a\u{30a}o\u{308} ÆØßŁőžşİ ΑΩάώ ЖщїЂ Tiếng “”‘’«»–—… •·§©®™°±²³½⅓×÷≤≥≠≈∞√µ€£¥№→←↑↓✓★①";
        for family in [FontFamily::Proportional, FontFamily::Name(MEDIUM.into())] {
            let font = FontId::new(14.0, family);
            let missing: String = own
                .chars()
                .chain(more.chars())
                .filter(|c| !c.is_control())
                .filter(|&c| !ctx.fonts_mut(|f| f.has_glyph(&font, c)))
                .collect();
            assert_eq!(missing, "", "{font:?}");
        }
    }
}
