//! The interface's colours in light and dark. Graphite and off-white, with
//! one warm accent. The tests hold them to WCAG AA.

use eframe::egui::{style::WidgetVisuals, Color32, Context, CornerRadius, Stroke, Theme, Visuals};

struct Palette {
    /// Toolbar, side panel and the space around pages.
    base: Color32,
    /// The row of tabs, behind the active one.
    sunken: Color32,
    field: Color32,
    /// Dialogs and menus.
    raised: Color32,
    text: Color32,
    strong: Color32,
    weak: Color32,
    line: Color32,
    button: Color32,
    hover: Color32,
    press: Color32,
    /// Lines and marks in the accent colour.
    accent: Color32,
    /// Behind text that is chosen.
    chosen: Color32,
    error: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const LIGHT: Palette = Palette {
    base: rgb(0xF7F7F5),
    sunken: rgb(0xEAEAE6),
    field: rgb(0xFFFFFF),
    raised: rgb(0xFFFFFF),
    text: rgb(0x2E3136),
    strong: rgb(0x16181B),
    weak: rgb(0x5C6067),
    line: rgb(0xD6D6D1),
    button: rgb(0xE6E6E2),
    hover: rgb(0xDCDCD7),
    press: rgb(0xD0D0CA),
    accent: rgb(0xA86200),
    chosen: rgb(0xF2CF95),
    error: rgb(0xB3261E),
};

const DARK: Palette = Palette {
    base: rgb(0x222429),
    sunken: rgb(0x17181B),
    field: rgb(0x17181B),
    raised: rgb(0x2A2D32),
    text: rgb(0xD6D8DC),
    strong: rgb(0xF5F5F4),
    weak: rgb(0xA3A7AF),
    line: rgb(0x3A3E45),
    button: rgb(0x33363D),
    hover: rgb(0x3D4149),
    press: rgb(0x484D56),
    accent: rgb(0xE8A33D),
    chosen: rgb(0x6E4B15),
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
pub fn accent(visuals: &Visuals) -> Color32 {
    palette(visuals.dark_mode).accent
}

/// Behind the row of tabs.
pub fn sunken(visuals: &Visuals) -> Color32 {
    palette(visuals.dark_mode).sunken
}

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
    v.panel_fill = p.base;
    v.window_fill = p.raised;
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
        corner_radius: CornerRadius::same(5),
        fg_stroke: Stroke::new(1.0, text),
        expansion: 0.0,
    };
    v.widgets.noninteractive = widget(p.base, p.line, p.text);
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
            for under in [p.base, p.sunken, p.field, p.raised] {
                for text in [p.text, p.strong, p.weak, p.error] {
                    let c = contrast(text, under);
                    assert!(c >= 4.5, "{text:?} on {under:?}: {c:.2}");
                }
                let c = contrast(p.accent, under);
                assert!(c >= 3.0, "accent on {under:?}: {c:.2}");
            }
            for under in [p.button, p.hover, p.press, p.chosen] {
                let c = contrast(p.strong, under);
                assert!(c >= 4.5, "strong on {under:?}: {c:.2}");
            }
            assert!(contrast(p.text, p.button) >= 4.5);
        }
    }
}
