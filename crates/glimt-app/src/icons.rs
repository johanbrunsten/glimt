//! The interface's icons, drawn as lines since the font has none.

use crate::theme;
use eframe::egui::{
    self, epaint::CircleShape, pos2, vec2, Color32, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind,
};

/// Side of a button with an icon.
pub const BUTTON: f32 = 32.0;
const SIZE: f32 = 17.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Panel,
    Search,
    Look,
    Plus,
    Minus,
    Left,
    Right,
    Up,
    Down,
    FitPage,
    FitWidth,
    File,
    Clip,
    More,
    Check,
    Pages,
    Outline,
    Bookmark,
    Pencil,
}

type Line = &'static [(f32, f32)];

impl Icon {
    /// Lines in a square of 24 by 24.
    fn lines(self) -> &'static [Line] {
        match self {
            Self::Panel => &[
                &[
                    (3.0, 5.0),
                    (21.0, 5.0),
                    (21.0, 19.0),
                    (3.0, 19.0),
                    (3.0, 5.0),
                ],
                &[(9.0, 5.0), (9.0, 19.0)],
            ],
            Self::Search => &[&[(15.2, 15.2), (21.0, 21.0)]],
            Self::Look => &[],
            Self::Plus => &[&[(5.0, 12.0), (19.0, 12.0)], &[(12.0, 5.0), (12.0, 19.0)]],
            Self::Minus => &[&[(5.0, 12.0), (19.0, 12.0)]],
            Self::Left => &[&[(15.0, 6.0), (9.0, 12.0), (15.0, 18.0)]],
            Self::Right => &[&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]],
            Self::Up => &[&[(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)]],
            Self::Down => &[&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]],
            Self::FitPage => &[
                &[
                    (5.0, 3.0),
                    (19.0, 3.0),
                    (19.0, 21.0),
                    (5.0, 21.0),
                    (5.0, 3.0),
                ],
                &[(12.0, 7.0), (12.0, 17.0)],
                &[(9.5, 9.5), (12.0, 7.0), (14.5, 9.5)],
                &[(9.5, 14.5), (12.0, 17.0), (14.5, 14.5)],
            ],
            Self::FitWidth => &[
                &[(3.0, 5.0), (3.0, 19.0)],
                &[(21.0, 5.0), (21.0, 19.0)],
                &[(6.5, 12.0), (17.5, 12.0)],
                &[(9.5, 9.0), (6.5, 12.0), (9.5, 15.0)],
                &[(14.5, 9.0), (17.5, 12.0), (14.5, 15.0)],
            ],
            Self::File => &[
                &[
                    (6.0, 3.0),
                    (14.0, 3.0),
                    (18.0, 7.0),
                    (18.0, 21.0),
                    (6.0, 21.0),
                    (6.0, 3.0),
                ],
                &[(14.0, 3.0), (14.0, 7.0), (18.0, 7.0)],
            ],
            Self::Pages => &[
                &[
                    (4.5, 3.0),
                    (10.0, 3.0),
                    (10.0, 10.0),
                    (4.5, 10.0),
                    (4.5, 3.0),
                ],
                &[
                    (14.0, 3.0),
                    (19.5, 3.0),
                    (19.5, 10.0),
                    (14.0, 10.0),
                    (14.0, 3.0),
                ],
                &[
                    (4.5, 14.0),
                    (10.0, 14.0),
                    (10.0, 21.0),
                    (4.5, 21.0),
                    (4.5, 14.0),
                ],
                &[
                    (14.0, 14.0),
                    (19.5, 14.0),
                    (19.5, 21.0),
                    (14.0, 21.0),
                    (14.0, 14.0),
                ],
            ],
            Self::Outline => &[
                &[(9.0, 6.0), (21.0, 6.0)],
                &[(9.0, 12.0), (21.0, 12.0)],
                &[(9.0, 18.0), (21.0, 18.0)],
                &[(3.5, 6.0), (5.0, 6.0)],
                &[(3.5, 12.0), (5.0, 12.0)],
                &[(3.5, 18.0), (5.0, 18.0)],
            ],
            Self::Bookmark => &[&[
                (6.0, 3.0),
                (18.0, 3.0),
                (18.0, 21.0),
                (12.0, 16.0),
                (6.0, 21.0),
                (6.0, 3.0),
            ]],
            Self::Pencil => &[
                &[
                    (4.0, 20.0),
                    (5.0, 15.5),
                    (16.5, 4.0),
                    (20.0, 7.5),
                    (8.5, 19.0),
                    (4.0, 20.0),
                ],
                &[(13.5, 7.0), (17.0, 10.5)],
            ],
            Self::More => &[],
            Self::Check => &[&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.5)]],
            Self::Clip => &[&[
                (21.44, 11.05),
                (12.25, 20.24),
                (10.30, 21.54),
                (8.01, 21.99),
                (5.71, 21.54),
                (3.76, 20.24),
                (2.46, 18.29),
                (2.01, 15.99),
                (2.46, 13.70),
                (3.76, 11.75),
                (12.95, 2.56),
                (14.25, 1.69),
                (15.78, 1.39),
                (17.31, 1.69),
                (18.61, 2.56),
                (19.48, 3.86),
                (19.78, 5.39),
                (19.48, 6.92),
                (18.61, 8.22),
                (9.41, 17.41),
                (8.76, 17.84),
                (8.00, 17.99),
                (7.23, 17.84),
                (6.58, 17.41),
                (6.15, 16.76),
                (6.00, 15.99),
                (6.15, 15.23),
                (6.58, 14.58),
                (15.07, 6.10),
            ]],
        }
    }

    pub fn paint(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        let k = size / 24.0;
        let at = |(x, y): (f32, f32)| center + vec2(x - 12.0, y - 12.0) * k;
        let stroke = Stroke::new((size / 16.0).max(1.5), color);
        for line in self.lines() {
            painter.add(Shape::line(line.iter().copied().map(at).collect(), stroke));
        }
        match self {
            Self::More => {
                for x in [5.0, 12.0, 19.0] {
                    painter.add(Shape::circle_filled(at((x, 12.0)), 1.9 * k, color));
                }
            }
            Self::Search => {
                let ring = CircleShape::stroke(at((10.5, 10.5)), 6.5 * k, stroke);
                painter.add(ring);
            }
            Self::Look => {
                painter.add(CircleShape::stroke(center, 9.0 * k, stroke));
                let half = (0..=12).map(|i| {
                    let angle = std::f32::consts::PI * (0.5 + i as f32 / 12.0);
                    center + vec2(angle.cos(), angle.sin()) * 9.0 * k
                });
                painter.add(Shape::convex_polygon(half.collect(), color, Stroke::NONE));
            }
            _ => {}
        }
    }
}

/// A square button with only an icon. `name` is for screen readers.
pub fn button(ui: &mut egui::Ui, icon: Icon, name: &str, chosen: bool, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), sense);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, chosen, name));
    let visuals = ui.visuals();
    let (fill, color) = if !enabled {
        (
            Color32::TRANSPARENT,
            visuals.weak_text_color().gamma_multiply(0.5),
        )
    } else if response.is_pointer_button_down_on() {
        (visuals.widgets.active.bg_fill, visuals.strong_text_color())
    } else if chosen {
        (visuals.selection.bg_fill, theme::accent(visuals))
    } else if response.hovered() {
        (visuals.widgets.hovered.bg_fill, visuals.strong_text_color())
    } else {
        (Color32::TRANSPARENT, visuals.text_color())
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, fill);
    if response.has_focus() {
        focus_ring(painter, rect, visuals);
    }
    icon.paint(painter, rect.center(), SIZE, color);
    response
}

pub fn focus_ring(painter: &Painter, rect: Rect, visuals: &egui::Visuals) {
    let stroke = Stroke::new(1.5, theme::accent(visuals));
    painter.rect_stroke(rect.shrink(1.0), 6.0, stroke, StrokeKind::Inside);
}

/// A cross, for closing a tab.
pub fn cross(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let r = 3.8;
    let line = |a: Pos2, b: Pos2| painter.line_segment([a, b], stroke);
    line(center - vec2(r, r), center + vec2(r, r));
    line(
        pos2(center.x - r, center.y + r),
        pos2(center.x + r, center.y - r),
    );
}
