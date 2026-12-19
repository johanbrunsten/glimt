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
