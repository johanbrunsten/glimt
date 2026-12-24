//! The interface's colours in light and dark. Warm grey and graphite, with
//! amber as the accent in both (decision D-028). The tests hold them to WCAG AA.

use eframe::egui::{
    style::WidgetVisuals, vec2, Color32, Context, CornerRadius, Margin, Shadow, Stroke, Style,
    Theme, Visuals,
};

struct Palette {
    /// The side panel, and what is behind the document's sheet.
    side: Color32,
    /// The sheet with the tabs and the document, and the start view.
    surface: Color32,
    /// Around pages.
    canvas: Color32,
    /// Behind a group of choices.
    sunken: Color32,
    /// The one chosen in such a group.
    raised_choice: Color32,
    /// The active tab.
    tab: Color32,
    /// Around the other tabs: faint, but it shows that they are tabs.
    tab_edge: Color32,
    field: Color32,
    /// Dialogs, menus and the controls that float over pages.
    raised: Color32,
    text: Color32,
    strong: Color32,
    weak: Color32,
    line: Color32,
    button: Color32,
    hover: Color32,
    press: Color32,
    /// Lines, marks and icons in the accent colour.
    accent: Color32,
    /// Behind text that is chosen.
    chosen: Color32,
    error: Color32,
}

/// The one button that matters most, with [`ON_PRIMARY`] on it.
pub const PRIMARY: Color32 = rgb(0xF0AE4A);
pub const ON_PRIMARY: Color32 = rgb(0x16181B);

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const LIGHT: Palette = Palette {
    side: rgb(0xF1F0ED),
    surface: rgb(0xFFFFFF),
    canvas: rgb(0xF8F7F5),
    sunken: rgb(0xE2E0DB),
    raised_choice: rgb(0xFFFFFF),
    tab: rgb(0xFBE6C2),
    tab_edge: rgb(0xCFCBC3),
    field: rgb(0xFFFFFF),
    raised: rgb(0xFFFFFF),
    text: rgb(0x2E3136),
    strong: rgb(0x16181B),
    weak: rgb(0x5A5E65),
    line: rgb(0xDEDBD5),
    button: rgb(0xEAE8E3),
    hover: rgb(0xE6E3DD),
    press: rgb(0xD9D6CF),
    accent: rgb(0x945500),
    chosen: rgb(0xFBE6C2),
    error: rgb(0xB3261E),
};

const DARK: Palette = Palette {
    side: rgb(0x26292E),
    surface: rgb(0x1C1E22),
    canvas: rgb(0x34373D),
    sunken: rgb(0x17181B),
    raised_choice: rgb(0x43474F),
    tab: rgb(0x43474F),
    tab_edge: rgb(0x4A4F58),
    field: rgb(0x17181B),
    raised: rgb(0x26292E),
    text: rgb(0xE4E6E9),
    strong: rgb(0xF5F5F4),
    weak: rgb(0xB3B7BE),
    line: rgb(0x3A3E45),
    button: rgb(0x3A3E45),
    hover: rgb(0x43474F),
    press: rgb(0x4F545D),
    accent: rgb(0xF0AE4A),
    chosen: rgb(0x4A3A1E),
    error: rgb(0xF2857C),
};

fn palette(dark: bool) -> &'static Palette {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

/// For lines and marks, not for text backgrounds.
/// The mark of a bookmark, on light or dark paper.
pub fn bookmark(dark_paper: bool) -> Color32 {
    if dark_paper {
        Color32::from_rgb(0xE8, 0xA3, 0x3D)
    } else {
        Color32::from_rgb(0x9A, 0x5B, 0x00)
    }
}

pub fn accent(visuals: &Visuals) -> Color32 {
    palette(visuals.dark_mode).accent
}

/// Gives check boxes and the like an edge that shows on any ground.
pub fn outline_choices(ui: &mut eframe::egui::Ui) {
    let visuals = ui.visuals_mut();
    let edge = visuals.weak_text_color();
    let widget = &mut visuals.widgets.inactive;
    widget.bg_fill = visuals.extreme_bg_color;
    widget.bg_stroke = Stroke::new(1.0, edge);
}

/// Menus as in Windows 11: rows of even height, a quiet mark without an edge.
pub fn flyout(style: &mut Style) {
    eframe::egui::containers::menu::menu_style(style);
    style.spacing.button_padding = vec2(11.0, 0.0);
    style.spacing.item_spacing = vec2(8.0, 2.0);
    style.spacing.menu_margin = Margin::same(4);
    let v = &mut style.visuals;
    v.menu_corner_radius = CornerRadius::same(8);
    v.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(if v.dark_mode { 66 } else { 36 }),
    };
    let widgets = &mut v.widgets;
    for widget in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        widget.corner_radius = CornerRadius::same(4);
    }
    // The text keeps its colour under the pointer.
    widgets.hovered.fg_stroke = widgets.inactive.fg_stroke;
    widgets.open.fg_stroke = widgets.inactive.fg_stroke;
}

macro_rules! colours {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        $(#[$doc])*
        pub fn $name(visuals: &Visuals) -> Color32 {
            palette(visuals.dark_mode).$name
        }
    )*};
}

colours!(
    side,
    surface,
    canvas,
    sunken,
    raised_choice,
    tab,
    tab_edge,
    raised
);

pub fn install(ctx: &Context) {
    for theme in [Theme::Light, Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals(theme == Theme::Dark);
            // Lists stop at their ends, as the document does. Otherwise they
            // go past them and spring back, also when a row is clicked.
            style.spacing.scroll.kinetic.rubber_band = false;
        });
    }
}

fn visuals(dark: bool) -> Visuals {
    let p = palette(dark);
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = p.surface;
    v.window_fill = p.raised;
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(9);
    v.window_stroke = Stroke::new(1.0, p.line);
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.sunken;
    v.error_fg_color = p.error;
    v.hyperlink_color = p.accent;
    v.weak_text_color = Some(p.weak);
    v.selection.bg_fill = p.chosen;
    v.selection.stroke = Stroke::new(1.0, p.strong);
    v.text_cursor.stroke.color = p.accent;

    let widget = |fill: Color32, border: Color32, text: Color32| WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0, border),
        corner_radius: CornerRadius::same(7),
        fg_stroke: Stroke::new(1.0, text),
        expansion: 0.0,
    };
    v.widgets.noninteractive = widget(p.surface, p.line, p.text);
    v.widgets.inactive = widget(p.button, Color32::TRANSPARENT, p.text);
    v.widgets.hovered = widget(p.hover, p.line, p.strong);
    v.widgets.active = widget(p.press, p.accent, p.strong);
    v.widgets.open = widget(p.hover, p.line, p.strong);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Relative luminance as WCAG 2 defines it.
    fn luminance(c: Color32) -> f64 {
        let linear = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_and_marks_meet_wcag_aa() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        for p in [&LIGHT, &DARK] {
            for under in [p.side, p.surface, p.sunken, p.field, p.raised] {
                for text in [p.text, p.strong, p.weak, p.error] {
                    let c = contrast(text, under);
                    assert!(c >= 4.5, "{text:?} on {under:?}: {c:.2}");
                }
                let c = contrast(p.accent, under);
                assert!(c >= 3.0, "accent on {under:?}: {c:.2}");
            }
            for under in [p.button, p.hover, p.press, p.chosen, p.tab, p.raised_choice] {
                let c = contrast(p.strong, under);
                assert!(c >= 4.5, "strong on {under:?}: {c:.2}");
            }
            assert!(contrast(p.text, p.button) >= 4.5);
            assert!(contrast(p.weak, p.chosen) >= 4.5);
            assert!(contrast(p.accent, p.chosen) >= 4.5);
            assert!(contrast(ON_PRIMARY, PRIMARY) >= 4.5);
        }
    }
}
