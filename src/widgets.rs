//! JIPipe-styled widgets for the launcher: painted icons, buttons with the
//! JIPipe primary/secondary styles, and a brand-blue checkbox.
//!
//! egui's stock widgets cannot express this design language: `CheckBox`
//! ignores `selection.bg_fill` when checked (egui 0.31 paints with plain
//! `style.interact` visuals), and buttons have no primary variant with the
//! `darker()` hover derivation. These widgets paint the figcraft-library-jipipe
//! tokens directly.

use crate::theme;
use egui::{Color32, CornerRadius, FontId, pos2, vec2, Rect, Response, Stroke, Ui};

/// Names of the bundled JIPipe icons (16 px PNGs in
/// `packaging/icons/{light,dark}-16/`, loaded as textures by
/// [`theme::IconTextures`] — see `packaging/icons/README.md` for the mapping
/// to the JIPipe icon resources).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Circled "i" (`circle-info.png`).
    Info,
    /// Circled down arrow (`download.png`).
    DownloadCircle,
    /// Magnifier (`search.png`).
    Search,
    /// Gray × (`close-tab.png`).
    Close,
    /// Gear (`gear.png`).
    Gear,
    /// Circular reload arrow (`reload.png`) — Error screen Retry.
    Reload,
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

/// Snap a rect to whole pixels. Hand-drawn images (`Painter::image`) are
/// texture-sampled without pixel snapping — at fractional positions LINEAR
/// filtering smears them (the user-flagged "weird antialiasing"). egui
/// offers no `Rect::round` in emath 0.31, hence this helper. Snapping min
/// and max independently preserves integer sizes.
pub fn pixel_snapped(rect: Rect) -> Rect {
    Rect::from_min_max(
        pos2(rect.min.x.round(), rect.min.y.round()),
        pos2(rect.max.x.round(), rect.max.y.round()),
    )
}

/// A JIPipe-styled button with an optional bundled icon.
///
/// Height 26, 12 px horizontal padding, corner radius
/// [`theme::BUTTON_CORNER_RADIUS`]; hover/pressed fill is the base fill
/// passed through [`theme::darker`] (Java `Color.darker()`), matching
/// `JIPipeDesktopRoundedButtonUI`.
///
/// `enabled = false` paints the label muted and swallows clicks (issue #19:
/// the update prompt's Update button while JIPipe is running).
pub fn button(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    style: ButtonStyle,
    icons: Option<&theme::IconSet>,
    enabled: bool,
) -> Response {
    let p = palette_of(ui);
    let (fill, stroke_color, text_color) = match style {
        ButtonStyle::Secondary => (p.button_background, p.border, p.text),
        ButtonStyle::Primary => (p.primary_fill, p.primary_fill, p.primary_text),
    };
    // A disabled button keeps its shape but recedes: muted label, no hover
    // feedback, and the response never becomes clickable.
    let text_color = if enabled { text_color } else { p.muted };

    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(theme::FONT_NORMAL),
        text_color,
    );
    let height = 28.0;
    let h_pad = 12.0;
    // Buttons bundle the 16 px icon set and draw it 1:1 (never scaled).
    let icon_size = 16.0;
    let icon_gap = 8.0;
    let mut width = 2.0 * h_pad + galley.size().x;
    if icon.is_some() {
        width += icon_size + icon_gap;
    }
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    // Fractional galley widths would put the icon/text on subpixels; the
    // painted button (and everything inside it) sits on the pixel grid.
    let rect = pixel_snapped(rect);
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };

    let interact_fill = if enabled
        && (response.is_pointer_button_down_on() || response.hovered())
    {
        theme::darker(fill)
    } else {
        fill
    };
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(theme::BUTTON_CORNER_RADIUS),
        interact_fill,
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(theme::BUTTON_CORNER_RADIUS),
        Stroke::new(1.0_f32, stroke_color),
        egui::StrokeKind::Inside,
    );

    let mut x = rect.left() + h_pad;
    if let (Some(icon), Some(icons)) = (icon, icons) {
        // The bundled PNGs are pre-tinted for the active tone; draw them
        // unmultiplied-white (no extra tint).
        ui.painter().image(
            icons.get(icon).id(),
            Rect::from_min_size(
                pos2(x, rect.center().y - icon_size / 2.0),
                vec2(icon_size, icon_size),
            ),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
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
        (p.panel_background, Stroke::new(1.0_f32, p.border))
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
            Stroke::new(2.0_f32, Color32::WHITE),
        );
        ui.painter().line_segment(
            [
                pos2(small.center().x, small.bottom()),
                pos2(small.right(), small.top()),
            ],
            Stroke::new(2.0_f32, Color32::WHITE),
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
            let icons = theme::IconTextures::load(&ui.ctx().clone()).unwrap();
            button(
                ui,
                Some(Icon::DownloadCircle),
                "Update (5s)",
                ButtonStyle::Primary,
                Some(icons.set(theme::Brightness::Light, theme::IconSize::Button)),
                true,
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
            let icons = theme::IconTextures::load(&ui.ctx().clone()).unwrap();
            button(
                ui,
                Some(Icon::Close),
                "Cancel",
                ButtonStyle::Secondary,
                Some(icons.set(theme::Brightness::Light, theme::IconSize::Button)),
                true,
            );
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

    #[test]
    fn disabled_button_ignores_clicks() {
        // Issue #19: the update prompt's Update button is disabled while
        // JIPipe runs. A disabled button must paint muted AND swallow the
        // click (the caller's `clicked()` stays false even when the user
        // presses exactly on it).
        use std::cell::RefCell;
        use std::rc::Rc;

        let ctx = egui::Context::default();
        theme::apply(&ctx, theme::Brightness::Light);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        let rect_cell = Rc::new(RefCell::new(egui::Rect::NOTHING));
        let rc = rect_cell.clone();

        let mut input = egui::RawInput::default();
        input.screen_rect = Some(screen);
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                *rc.borrow_mut() =
                    button(ui, None, "Update", ButtonStyle::Primary, None, false).rect;
            });
        });
        let rect = rect_cell.borrow().to_owned();
        assert_ne!(rect, egui::Rect::NOTHING, "widget must have been placed");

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
        let clicked = Rc::new(RefCell::new(false));
        let rc2 = clicked.clone();
        ctx.run(press, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = button(ui, None, "Update", ButtonStyle::Primary, None, false);
            });
        });
        ctx.run(release, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let response = button(ui, None, "Update", ButtonStyle::Primary, None, false);
                if response.clicked() {
                    *rc2.borrow_mut() = true;
                }
            });
        });
        assert!(
            !*clicked.borrow(),
            "a disabled button must never report clicked()"
        );
    }

    #[test]
    fn disabled_button_renders_muted_label() {
        // The disabled Update button must LOOK disabled: its label paints in
        // the palette's muted color instead of the primary text color.
        let shapes = widget_shapes(theme::Brightness::Light, |ui| {
            button(ui, None, "Update", ButtonStyle::Primary, None, false);
        });
        let muted = theme::LIGHT.muted;
        let label_color = shapes.iter().find_map(|cs| {
            if let egui::Shape::Text(t) = &cs.shape {
                if t.galley.text() == "Update" {
                    return t.galley.job.sections.first().map(|s| s.format.color);
                }
            }
            None
        });
        assert_eq!(
            label_color,
            Some(muted),
            "a disabled button's label must paint muted"
        );
    }
}
