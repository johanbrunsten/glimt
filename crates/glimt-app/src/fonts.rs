//! Embedded Inter (SIL OFL 1.1, see assets/fonts/Inter-LICENSE.txt).
//! Two static weights only, to keep the binary small. On Windows the system's
//! own Segoe UI comes first, and Inter has what it lacks (D-031).

use eframe::egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

/// Named family for medium-weight UI text (headings, active tab).
pub const MEDIUM: &str = "inter-medium";

/// The fonts of the interface.
pub fn definitions() -> FontDefinitions {
    #[cfg(windows)]
    {
        let mut fonts = embedded();
        put_first(&mut fonts, segoe());
        fonts
    }
    #[cfg(not(windows))]
    embedded()
}

/// Segoe UI in regular and semibold, if both are there.
#[cfg(windows)]
fn segoe() -> Option<[Vec<u8>; 2]> {
    let folder = std::path::PathBuf::from(std::env::var_os("SystemRoot")?).join("Fonts");
    let read = |name: &str| std::fs::read(folder.join(name)).ok();
    Some([read("segoeui.ttf")?, read("seguisb.ttf")?])
}

/// Uses these before the embedded ones. Anything but TrueType is left alone,
/// since egui gives up on a font that it cannot read.
#[cfg(any(windows, test))]
fn put_first(fonts: &mut FontDefinitions, system: Option<[Vec<u8>; 2]>) {
    let Some(system) = system.filter(|s| s.iter().all(|f| f.starts_with(&[0, 1, 0, 0]))) else {
        return;
    };
    let [regular, medium] = system.map(|f| Arc::new(FontData::from_owned(f)));
    fonts.font_data.insert("system-regular".into(), regular);
    fonts.font_data.insert("system-medium".into(), medium);
    for (family, names) in &mut fonts.families {
        let name = if *family == FontFamily::Name(MEDIUM.into()) {
            "system-medium"
        } else {
            "system-regular"
        };
        names.insert(0, name.into());
    }
}

fn embedded() -> FontDefinitions {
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

    #[test]
    fn a_font_of_the_system_comes_before_the_embedded_one() {
        let inter = include_bytes!("../../../assets/fonts/Inter-Medium.ttf").to_vec();
        let mut fonts = embedded();
        put_first(&mut fonts, Some([inter.clone(), inter.clone()]));
        let names = |f: &FontDefinitions, family| f.families[&family].clone();
        let medium = FontFamily::Name(MEDIUM.into());
        assert_eq!(names(&fonts, medium), ["system-medium", MEDIUM]);
        let regular = names(&fonts, FontFamily::Proportional);
        assert_eq!(regular, ["system-regular", "inter-regular"]);
        // Damaged or missing: as without.
        for bad in [None, Some([inter, b"not a font".to_vec()])] {
            let mut fonts = embedded();
            put_first(&mut fonts, bad);
            assert_eq!(fonts.families, embedded().families);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_has_segoe_ui() {
        assert!(segoe().is_some());
        let fonts = definitions();
        assert_eq!(fonts.families[&FontFamily::Proportional].len(), 2);
    }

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
