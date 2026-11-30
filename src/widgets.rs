//! JIPipe-styled widgets for the launcher: painted icons, buttons with the
//! JIPipe primary/secondary styles, and a brand-blue checkbox.
//!
//! egui's stock widgets cannot express this design language: `CheckBox`
//! ignores `selection.bg_fill` when checked (egui 0.31 paints with plain
//! `style.interact` visuals), and buttons have no primary variant with the
//! `darker()` hover derivation. These widgets paint the figcraft-library-jipipe
//! tokens directly.

use crate::theme;
use egui::{Color32, CornerRadius, FontId, pos2, vec2, Pos2, Rect, Response, Stroke, Ui};

/// Line-art icons painted with egui primitives (no icon font, no new
/// dependency). All icons stroke-draw themselves inside `rect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Circled "i".
    Info,
    /// Circled down arrow (download).
    DownloadCircle,
    /// Magnifier.
    Search,
    /// Two crossed lines (close/cancel).
    Close,
    /// Gear (settings / skip-with-configuration in the update prompt).
    Gear,
}

impl Icon {
    pub fn paint(self, painter: &egui::Painter, rect: Rect, color: Color32) {
        let stroke = Stroke::new(1.5, color);
        let c = rect.center();
        let s = rect.width().min(rect.height()); // side length
        let r = s / 2.0 - 1.0;

        match self {
            Icon::Info => {
                painter.circle_stroke(c, r, stroke);
                painter.circle_filled(c + vec2(0.0, -0.5 * r), 1.1, color);
                painter.line_segment(
                    [c + vec2(0.0, -0.05 * r), c + vec2(0.0, 0.55 * r)],
                    stroke,
                );
            }
            Icon::DownloadCircle => {
                painter.circle_stroke(c, r, stroke);
                painter.line_segment(
                    [c + vec2(0.0, -0.45 * r), c + vec2(0.0, 0.35 * r)],
                    stroke,
                );
                painter.line_segment(
                    [c + vec2(-0.3 * r, 0.05 * r), c + vec2(0.0, 0.35 * r)],
                    stroke,
                );
                painter.line_segment(
                    [c + vec2(0.3 * r, 0.05 * r), c + vec2(0.0, 0.35 * r)],
                    stroke,
                );
            }
            Icon::Search => {
                let lens_center = c + vec2(-0.12 * s, -0.12 * s);
                painter.circle_stroke(lens_center, 0.3 * s, stroke);
                painter.line_segment(
                    [c + vec2(0.08 * s, 0.08 * s), c + vec2(0.4 * s, 0.4 * s)],
                    stroke,
                );
            }
            Icon::Close => {
                let h = 0.32 * s;
                painter.line_segment([c - vec2(h, h), c + vec2(h, h)], stroke);
                painter.line_segment([c - vec2(h, -h), c + vec2(h, -h)], stroke);
            }
            Icon::Gear => {
                painter.circle_stroke(c, 0.34 * s, stroke);
                painter.circle_filled(c, 0.09 * s, color);
                for i in 0..8 {
                    let angle = std::f32::consts::TAU * (i as f32) / 8.0;
                    let dir = vec2(angle.cos(), angle.sin());
                    painter.line_segment([c + 0.34 * s * dir, c + 0.48 * s * dir], stroke);
                }
            }
        }
    }
}

/// Visual variant of a [`button`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    /// White fill, `border` stroke, normal text (JIPipe secondary button).
    Secondary,
    /// `parameter-action/highlighted` fill with a same-color stroke and
    /// luminance-picked text (JIPipe primary button).
    Primary,
}

fn palette_of(ui: &Ui) -> theme::Palette {
    if ui.visuals().dark_mode {
        theme::DARK
    } else {
        theme::LIGHT
    }
}

/// A JIPipe-styled button with an optional painted icon.
///
/// Height 26, 12 px horizontal padding, corner radius
/// [`theme::BUTTON_CORNER_RADIUS`]; hover/pressed fill is the base fill
/// passed through [`theme::darker`] (Java `Color.darker()`), matching
/// `JIPipeDesktopRoundedButtonUI`.
pub fn button(ui: &mut Ui, icon: Option<Icon>, label: &str, style: ButtonStyle) -> Response {
    let p = palette_of(ui);
    let (fill, stroke_color, text_color, icon_color) = match style {
        ButtonStyle::Secondary => (p.button_background, p.border, p.text, p.muted),
        ButtonStyle::Primary => (p.primary_fill, p.primary_fill, p.primary_text, p.primary_text),
    };

    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(theme::FONT_NORMAL),
        text_color,
    );
    let height = 26.0;
    let h_pad = 12.0;
    let icon_size = 13.0;
    let icon_gap = 6.0;
    let mut width = 2.0 * h_pad + galley.size().x;
    if icon.is_some() {
        width += icon_size + icon_gap;
    }
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);

    let interact_fill = if response.is_pointer_button_down_on() || response.hovered() {
        theme::darker(fill)
    } else {
        fill
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(theme::BUTTON_CORNER_RADIUS), interact_fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(theme::BUTTON_CORNER_RADIUS),
        Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );

    let mut x = rect.left() + h_pad;
    if let Some(icon) = icon {
        icon.paint(
            &ui.painter().clone(),
            Rect::from_min_size(pos2(x, rect.center().y - icon_size / 2.0), vec2(icon_size, icon_size)),
            icon_color,
        );
        x += icon_size + icon_gap;
    }
    ui.painter().galley(
        pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        text_color,
    );

    response
}

/// A JIPipe-styled checkbox: 16 px rounded box, brand-blue fill with a white
/// check when checked, panel fill with a border stroke when not. The whole
/// row (box + label) is one click target.
///
/// Hand-painted instead of `egui::CheckBox`: in egui 0.31 the stock checkbox
/// derives its fill from `style.interact` and never uses
/// `visuals.selection.bg_fill`, so it cannot show the brand-blue checked
/// state.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    let p = palette_of(ui);
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(theme::FONT_NORMAL),
        p.text,
    );

    let box_size = 16.0;
    let gap = 8.0;
    let size = vec2(box_size + gap + galley.size().x, box_size.max(galley.size().y));
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
    response = response.on_hover_cursor(egui::CursorIcon::PointingHand);

    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }

    let box_rect = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - box_size / 2.0),
        vec2(box_size, box_size),
    );
    let (fill, stroke) = if *checked {
        (p.brand_blue, Stroke::NONE)
    } else {
        (p.panel_background, Stroke::new(1.0, p.border))
    };
    ui.painter()
        .rect_filled(box_rect, CornerRadius::same(4), fill);
    ui.painter()
        .rect_stroke(box_rect, CornerRadius::same(4), stroke, egui::StrokeKind::Inside);

    if *checked {
        // The check mark spans the box's inner area, like egui's own.
        let small = box_rect.shrink(3.5);
        ui.painter().line_segment(
            [
                pos2(small.left(), small.center().y),
                pos2(small.center().x, small.bottom()),
            ],
            Stroke::new(2.0, Color32::WHITE),
        );
        ui.painter().line_segment(
            [
                pos2(small.center().x, small.bottom()),
                pos2(small.right(), small.top()),
            ],
            Stroke::new(2.0, Color32::WHITE),
        );
    }

    ui.painter().galley(
        pos2(
            box_rect.right() + gap,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        p.text,
    );

    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;

    fn widget_shapes(
        brightness: theme::Brightness,
        draw: impl FnOnce(&mut egui::Ui),
    ) -> Vec<egui::epaint::ClippedShape> {
        let ctx = egui::Context::default();
        theme::apply(&ctx, brightness);
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(400.0, 300.0),
        ));
        // `Context::run`'s closure is FnMut (egui may run several passes);
        // `draw` is FnOnce, so hand it over through an Option.
        let mut draw = Some(draw);
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| (draw.take().unwrap())(ui));
        })
        .shapes
    }

    fn rect_fills(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::Color32> {
        shapes
            .iter()
            .filter_map(|cs| {
                if let egui::Shape::Rect(r) = &cs.shape {
                    Some(r.fill)
                } else {
                    None
                }
            })
            .collect()
    }

    fn all_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        shapes
            .iter()
            .filter_map(|cs| {
                if let egui::Shape::Text(t) = &cs.shape {
                    Some(t.galley.text().to_string())
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn primary_button_paints_highlighted_fill() {
        let shapes = widget_shapes(theme::Brightness::Light, |ui| {
            button(
                ui,
                Some(Icon::DownloadCircle),
                "Update (5s)",
                ButtonStyle::Primary,
            );
        });
        assert!(
            rect_fills(&shapes).contains(&theme::LIGHT.primary_fill),
            "primary fill missing in {:?}",
            rect_fills(&shapes)
        );
        assert!(
            all_text(&shapes).iter().any(|t| t.contains("Update (5s)")),
            "texts: {:?}",
            all_text(&shapes)
        );
    }

    #[test]
    fn secondary_button_paints_white_fill_and_border() {
        let shapes = widget_shapes(theme::Brightness::Light, |ui| {
            button(ui, Some(Icon::Close), "Cancel", ButtonStyle::Secondary);
        });
        assert!(rect_fills(&shapes).contains(&theme::LIGHT.button_background));
        assert!(
            all_text(&shapes).iter().any(|t| t.contains("Cancel")),
            "texts: {:?}",
            all_text(&shapes)
        );
    }

    #[test]
    fn checked_checkbox_paints_brand_blue_with_white_check() {
        let mut checked = true;
        let shapes = widget_shapes(theme::Brightness::Light, |ui| {
            checkbox(ui, &mut checked, "Automatically update JIPipe");
        });
        assert!(
            rect_fills(&shapes).contains(&theme::LIGHT.brand_blue),
            "checked box must be brand blue (fills: {:?})",
            rect_fills(&shapes)
        );
        assert!(
            all_text(&shapes)
                .iter()
                .any(|t| t.contains("Automatically update JIPipe")),
            "texts: {:?}",
            all_text(&shapes)
        );
    }

    #[test]
    fn checkbox_click_toggles() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let ctx = egui::Context::default();
        theme::apply(&ctx, theme::Brightness::Light);
        let mut checked = false;
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let rect_cell = Rc::new(RefCell::new(egui::Rect::NOTHING));
        let rc = rect_cell.clone();

        // Pass 1: place the widget at the panel's top-left and record its
        // rect (`Context::run`'s closure returns (), so capture via RefCell).
        // No `move`: the closures must BORROW `checked` — a move closure
        // would copy it (bool is Copy) and toggle a throwaway copy.
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(screen);
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                *rc.borrow_mut() = checkbox(ui, &mut checked, "Automatically update JIPipe").rect;
            });
        });
        let rect = rect_cell.borrow().to_owned();
        assert!(!checked);
        assert_ne!(rect, egui::Rect::NOTHING, "widget must have been placed");

        // Passes 2+3: press and release inside the widget → click → toggle.
        let press = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };
        ctx.run(press.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                checkbox(ui, &mut checked, "Automatically update JIPipe");
            });
        });
        let release = egui::RawInput {
            screen_rect: Some(screen),
            events: vec![egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };
        ctx.run(release, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                checkbox(ui, &mut checked, "Automatically update JIPipe");
            });
        });
        assert!(checked, "clicking the checkbox must toggle it");
    }
}
