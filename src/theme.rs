//! JIPipe theming for the launcher.
//!
//! The palette mirrors the built-in "Modern" theme of JIPipe itself
//! (`JIPipeDesktopModernThemeStyle` in the jipipe project):
//!
//! - Light = the built-in defaults of that class (the "JIPipe Light" style).
//! - Dark  = the shipped `JIPipe Dark.json` style resource.
//!
//! Font sizes and button corner radius follow the same JIPipe style values.
//! The launcher follows the OS theme and re-applies it whenever the system
//! theme changes.

use crate::channel;
use egui::{Color32, FontId, TextureHandle, TextStyle, Visuals};
use std::sync::Arc;

/// Brightness of the active JIPipe style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brightness {
    Light,
    Dark,
}

/// Colors of one JIPipe style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub window_background: Color32,
    pub panel_background: Color32,
    pub button_background: Color32,
    pub button_disabled_background: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub border: Color32,
    pub danger: Color32,
    pub hyperlink: Color32,
    pub extreme_bg: Color32,
    pub progress_fill: Color32,
    /// Fill of the JIPipe primary button
    /// (`parameter-action/highlighted` in figcraft-library-jipipe).
    pub primary_fill: Color32,
    /// Text/icon color on the primary button (black/white by fill luminance).
    pub primary_text: Color32,
    /// The JIPipe brand blue (`brand/blue`; identical in both styles).
    pub brand_blue: Color32,
}

/// The built-in "JIPipe Light" palette: defaults of
/// `JIPipeDesktopModernThemeStyle` in the jipipe project.
pub const LIGHT: Palette = Palette {
    window_background: Color32::from_rgb(0xEB, 0xEC, 0xF0),
    panel_background: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    button_background: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    button_disabled_background: Color32::from_rgb(0xF7, 0xF8, 0xFA),
    text: Color32::from_rgb(0x00, 0x00, 0x00),
    muted: Color32::from_rgb(0x6C, 0x70, 0x7E),
    border: Color32::from_rgb(0xDE, 0xDE, 0xE2),
    danger: Color32::from_rgb(0xE5, 0x57, 0x65),
    hyperlink: Color32::from_rgb(0x67, 0xA5, 0xE0),
    extreme_bg: Color32::from_rgb(0xDF, 0xE1, 0xE5),
    progress_fill: Color32::from_rgb(0xA0, 0xBD, 0xF8),
    primary_fill: Color32::from_rgb(0xC4, 0xD6, 0xFB),
    primary_text: Color32::from_rgb(0x00, 0x00, 0x00),
    brand_blue: Color32::from_rgb(0x65, 0xA4, 0xE3),
};

/// The built-in "JIPipe Dark" palette: values of the shipped
/// `JIPipe Dark.json` style resource.
pub const DARK: Palette = Palette {
    window_background: Color32::from_rgb(0x26, 0x28, 0x2B),
    panel_background: Color32::from_rgb(0x19, 0x1A, 0x1C),
    button_background: Color32::from_rgb(0x1A, 0x1B, 0x1D),
    button_disabled_background: Color32::from_rgb(0x1D, 0x1E, 0x20),
    text: Color32::from_rgb(0xCE, 0xD0, 0xD6),
    muted: Color32::from_rgb(0x77, 0x78, 0x7B),
    border: Color32::from_rgb(0x43, 0x45, 0x4A),
    danger: Color32::from_rgb(0xE5, 0x57, 0x65),
    hyperlink: Color32::from_rgb(0x34, 0x59, 0xA3),
    extreme_bg: Color32::from_rgb(0x39, 0x3B, 0x40),
    progress_fill: Color32::from_rgb(0xA0, 0xBD, 0xF8),
    primary_fill: Color32::from_rgb(0x21, 0x28, 0x37),
    primary_text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    brand_blue: Color32::from_rgb(0x65, 0xA4, 0xE3),
};

/// Corner radius of buttons/fields in JIPipe's Modern theme (px).
pub const BUTTON_CORNER_RADIUS: u8 = 5;
/// JIPipe style `font-size-normal`, used for body and button text.
pub const FONT_NORMAL: f32 = 12.0;
/// JIPipe style `font-size-small`.
pub const FONT_SMALL: f32 = 11.0;
/// JIPipe style `font-size-huge`, used for headings.
pub const FONT_HUGE: f32 = 16.0;

/// Java's `Color.darker()` (`JIPipeDesktopRoundedButtonUI` hover/pressed
/// derivation): every channel multiplied by 0.7, truncated toward zero.
pub fn darker(color: Color32) -> Color32 {
    let f = |c: u8| ((c as f32 * 0.7).trunc()) as u8;
    Color32::from_rgb(f(color.r()), f(color.g()), f(color.b()))
}

/// Draw size of a bundled icon. Icons are shipped per size and drawn 1:1 —
/// never scaled (user decision, work item #6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSize {
    /// 16 px — buttons.
    Button,
    /// 24 px — info/list rows.
    List,
}

/// The bundled JIPipe icons for one brightness tone and one size
/// (`packaging/icons/{light,dark}-{16,24}/`; see
/// `packaging/icons/README.md` for provenance).
pub struct IconSet {
    pub info: TextureHandle,
    pub download: TextureHandle,
    pub search: TextureHandle,
    pub close: TextureHandle,
    pub gear: TextureHandle,
    pub reload: TextureHandle,
}

impl IconSet {
    #[allow(dead_code)] // set-level access is part of the asset API; callers use IconTextures::get
    pub fn get(&self, icon: crate::widgets::Icon) -> &TextureHandle {
        match icon {
            crate::widgets::Icon::Info => &self.info,
            crate::widgets::Icon::DownloadCircle => &self.download,
            crate::widgets::Icon::Search => &self.search,
            crate::widgets::Icon::Close => &self.close,
            crate::widgets::Icon::Gear => &self.gear,
            crate::widgets::Icon::Reload => &self.reload,
        }
    }
}

/// Both icon tones at both sizes, loaded once; brightness and draw size pick
/// the texture at draw time (the launcher follows the live system theme).
pub struct IconTextures {
    light_button: IconSet,
    dark_button: IconSet,
    light_list: IconSet,
    dark_list: IconSet,
}

fn load_icon_texture(
    ctx: &egui::Context,
    name: &str,
    bytes: &[u8],
) -> Option<TextureHandle> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

impl IconTextures {
    /// Decode all bundled icons; `None` if any PNG fails (the UI then omits
    /// the icons, like the logo).
    pub fn load(ctx: &egui::Context) -> Option<IconTextures> {
        // `close-tab.png` has no 24 px variant in JIPipe's icon set (it is a
        // button-only glyph), so the list set reuses nothing — it simply
        // carries the five row/button glyphs that exist at 24 px. `get` for
        // `Icon::Close` at `IconSize::List` falls back to the 16 px texture.
        macro_rules! set {
            ($tone:literal, $size:literal, $close:expr) => {
                IconSet {
                    info: load_icon_texture(
                        ctx,
                        concat!("icon-info-", $tone, "-", $size),
                        include_bytes!(concat!(
                            "../packaging/icons/", $tone, "-", $size, "/circle-info.png"
                        )),
                    )?,
                    download: load_icon_texture(
                        ctx,
                        concat!("icon-download-", $tone, "-", $size),
                        include_bytes!(concat!(
                            "../packaging/icons/", $tone, "-", $size, "/download.png"
                        )),
                    )?,
                    search: load_icon_texture(
                        ctx,
                        concat!("icon-search-", $tone, "-", $size),
                        include_bytes!(concat!(
                            "../packaging/icons/", $tone, "-", $size, "/search.png"
                        )),
                    )?,
                    close: load_icon_texture(
                        ctx,
                        concat!("icon-close-", $tone, "-", $size),
                        $close,
                    )?,
                    gear: load_icon_texture(
                        ctx,
                        concat!("icon-gear-", $tone, "-", $size),
                        include_bytes!(concat!(
                            "../packaging/icons/", $tone, "-", $size, "/gear.png"
                        )),
                    )?,
                    reload: load_icon_texture(
                        ctx,
                        concat!("icon-reload-", $tone, "-", $size),
                        include_bytes!(concat!(
                            "../packaging/icons/", $tone, "-", $size, "/reload.png"
                        )),
                    )?,
                }
            };
        }
        Some(IconTextures {
            light_button: set!("light", "16", include_bytes!("../packaging/icons/light-16/close-tab.png")),
            dark_button: set!("dark", "16", include_bytes!("../packaging/icons/dark-16/close-tab.png")),
            light_list: set!("light", "24", include_bytes!("../packaging/icons/light-16/close-tab.png")),
            dark_list: set!("dark", "24", include_bytes!("../packaging/icons/dark-16/close-tab.png")),
        })
    }

    /// The set matching the given brightness and draw size.
    pub fn set(&self, brightness: Brightness, size: IconSize) -> &IconSet {
        match (brightness, size) {
            (Brightness::Light, IconSize::Button) => &self.light_button,
            (Brightness::Dark, IconSize::Button) => &self.dark_button,
            (Brightness::Light, IconSize::List) => &self.light_list,
            (Brightness::Dark, IconSize::List) => &self.dark_list,
        }
    }
}

/// Pick the brightness from an egui theme (e.g. `Context::system_theme()`).
/// Defaults to light when the theme is unknown.
pub fn brightness_of(theme: Option<egui::Theme>) -> Brightness {
    match theme {
        Some(egui::Theme::Dark) => Brightness::Dark,
        _ => Brightness::Light,
    }
}

impl Brightness {
    pub fn palette(self) -> Palette {
        match self {
            Brightness::Light => LIGHT,
            Brightness::Dark => DARK,
        }
    }

    /// egui visuals for this brightness, mapped from the JIPipe palette.
    ///
    /// Fields are mutated in place (the base `Visuals::light()`/`dark()`
    /// already fills in sensible defaults for everything we don't touch).
    pub fn visuals(self) -> Visuals {
        let p = self.palette();
        let mut v = if self == Brightness::Dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };

        v.window_fill = p.window_background;
        v.panel_fill = p.panel_background;
        v.hyperlink_color = p.hyperlink;
        // JIPipe text foreground, applied to all text.
        v.override_text_color = Some(p.text);
        // Progress-bar track + text-edit background.
        v.extreme_bg_color = p.extreme_bg;
        // Semantic error color (used by e.g. error text).
        v.error_fg_color = p.danger;
        // The launcher has no text selection; its only `selection`-colored
        // widget is the progress bar, which JIPipe paints with the primary
        // color. So the periwinkle fill goes here.
        v.selection.bg_fill = p.progress_fill;

        // JIPipe buttons are flat: solid fill with a 1px `border-color` stroke
        // and a 5px corner radius, in every interactive state.
        let button_stroke = egui::Stroke::new(1.0_f32, p.border);
        let button_rounding = egui::CornerRadius::same(BUTTON_CORNER_RADIUS);
        for widget in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            widget.bg_fill = p.button_background;
            widget.bg_stroke = button_stroke;
            widget.corner_radius = button_rounding;
        }
        v.widgets.inactive.weak_bg_fill = p.panel_background;
        v.widgets.noninteractive.bg_fill = p.panel_background;

        v
    }
}

/// egui font sizes matching the JIPipe style (identical in both styles).
pub fn text_styles() -> std::collections::BTreeMap<TextStyle, FontId> {
    use std::collections::BTreeMap;
    BTreeMap::from([
        (TextStyle::Body, FontId::proportional(FONT_NORMAL)),
        (TextStyle::Button, FontId::proportional(FONT_NORMAL)),
        (TextStyle::Small, FontId::proportional(FONT_SMALL)),
        (TextStyle::Heading, FontId::proportional(FONT_HUGE)),
        (TextStyle::Monospace, FontId::monospace(FONT_NORMAL)),
    ])
}

/// The UI font: Ubuntu as a variable font whose **default instance is
/// Regular (400)**. egui bundles only Ubuntu-Light (weight 300), whose
/// hairline stems smear into gray AA at the JIPipe font sizes — the
/// "broken antialiasing / hinting" look the user flagged (work item #6,
/// second correction round). Ubuntu Font Licence — see
/// `packaging/fonts/README.md`.
const UI_FONT_TTF: &[u8] = include_bytes!("../packaging/fonts/Ubuntu-VariableFont.ttf");

/// The font definitions for the JIPipe look: regular-weight Ubuntu first,
/// egui's stock fonts (emoji etc.) kept as fallbacks.
pub fn font_definitions() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "ubuntu-variable".to_owned(),
        Arc::new(egui::FontData::from_static(UI_FONT_TTF)),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "ubuntu-variable".to_owned());
    fonts
}

/// Apply the given brightness to the context: visuals + text styles + fonts.
/// Idempotent, so it can be re-run whenever the system theme changes
/// (`set_fonts` skips identical definitions, so re-running is cheap).
pub fn apply(ctx: &egui::Context, brightness: Brightness) {
    ctx.set_visuals(brightness.visuals());
    ctx.set_fonts(font_definitions());
    ctx.style_mut(|style| {
        style.text_styles = text_styles();
    });
}

/// Decode a bundled PNG to unmultiplied RGBA bytes plus its dimensions.
fn decode_png(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), image::ImageError> {
    let rgba = image::load_from_memory(bytes)?.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Ok((rgba.into_raw(), w, h))
}

/// The header lockup for the light theme (the supplied `jipipe-v3.png`;
/// 1024x291, wordmark baked into the PNG).
pub const HEADER_LOGO_LIGHT_PNG: &[u8] = include_bytes!("../packaging/logos/jipipe-v3.png");

/// The header lockup for the dark theme (the supplied `jipipe-v3-dark.png`;
/// 923x253 — the dark rendition has slightly different proportions, so each
/// tone is drawn at its own native aspect).
pub const HEADER_LOGO_DARK_PNG: &[u8] = include_bytes!("../packaging/logos/jipipe-v3-dark.png");

/// The Volvox header lockup for the light theme, bundled ahead of work item
/// #3 (user decision, work item #6): #3 swaps the header asset to this —
/// an asset change only, no code. `allow(dead_code)` until then.
#[allow(dead_code)]
pub const HEADER_LOGO_VOLVOX_LIGHT_PNG: &[u8] =
    include_bytes!("../packaging/logos/jipipe-v3-volvox-svg.png");

/// The Volvox header lockup for the dark theme (see
/// [`HEADER_LOGO_VOLVOX_LIGHT_PNG`]).
#[allow(dead_code)]
pub const HEADER_LOGO_VOLVOX_DARK_PNG: &[u8] =
    include_bytes!("../packaging/logos/jipipe-v3-volvox-svg-dark.png");

/// The square Volvox mark for the future window icon of the Volvox variant
/// (work item #3). Window icons are square OS convention; the header uses
/// the wide lockups above.
#[allow(dead_code)]
pub const VOLVOX_WINDOW_ICON_PNG: &[u8] = include_bytes!("../packaging/logos/jipipe-512-v3-volvox.png");

/// The square brand mark for the native window icon (OS convention — the
/// header shows the wide lockup with the baked-in wordmark instead).
pub const WINDOW_ICON_PNG: &[u8] = include_bytes!("../packaging/logos/jipipe-512-v3.png");

/// Decode a bundled logo PNG into an egui image for GPU upload.
fn decode_logo_image(bytes: &[u8]) -> Result<egui::ColorImage, image::ImageError> {
    let (rgba, w, h) = decode_png(bytes)?;
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &rgba,
    ))
}

/// The header lockup for the given theme tone as an in-memory image for
/// display in the header (the wordmark is part of the asset - never retyped
/// as UI text). The volvox build shows the volvox lockups.
pub fn load_header_logo(brightness: Brightness) -> Result<egui::ColorImage, image::ImageError> {
    let bytes = match (channel::IS_VOLVOX, brightness) {
        (true, Brightness::Light) => HEADER_LOGO_VOLVOX_LIGHT_PNG,
        (true, Brightness::Dark) => HEADER_LOGO_VOLVOX_DARK_PNG,
        (false, Brightness::Light) => HEADER_LOGO_LIGHT_PNG,
        (false, Brightness::Dark) => HEADER_LOGO_DARK_PNG,
    };
    decode_logo_image(bytes)
}

/// The window icon as `egui::IconData` (unmultiplied RGBA bytes + size) for
/// the native window icon - the square brand mark of this channel's product.
pub fn window_icon() -> Option<egui::IconData> {
    let png = if channel::IS_VOLVOX {
        VOLVOX_WINDOW_ICON_PNG
    } else {
        WINDOW_ICON_PNG
    };
    match decode_png(png) {
        Ok((rgba, width, height)) => Some(egui::IconData { rgba, width, height }),
        Err(e) => {
            eprintln!("Failed to decode window icon: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < f32::EPSILON
    }

    fn size_of(map: &std::collections::BTreeMap<TextStyle, FontId>, style: TextStyle) -> f32 {
        map.get(&style).expect("text style present").size
    }

    #[test]
    fn ui_font_is_regular_weight_ubuntu() {
        // egui bundles Ubuntu-Light (weight 300): at the JIPipe font sizes its
        // hairline stems smear into gray — the "broken antialiasing" the user
        // flagged. The UI must use the bundled Ubuntu variable font whose
        // default instance is Regular (400).
        let defs = font_definitions();
        assert_eq!(
            defs.families
                .get(&egui::FontFamily::Proportional)
                .expect("proportional family")
                .first(),
            Some(&"ubuntu-variable".to_owned()),
            "the regular-weight Ubuntu font must be the primary UI font"
        );
        assert!(
            UI_FONT_TTF.len() > 500_000,
            "the bundled font file must be present"
        );
    }

    #[test]
    fn darker_matches_java_color_darker() {
        // Java `Color.darker()` multiplies every channel by 0.7 and truncates.
        // LIGHT primary #c4d6fb → #8995af ; DARK primary #212837 → #171c26
        assert_eq!(
            darker(Color32::from_rgb(0xC4, 0xD6, 0xFB)),
            Color32::from_rgb(0x89, 0x95, 0xAF)
        );
        assert_eq!(
            darker(Color32::from_rgb(0x21, 0x28, 0x37)),
            Color32::from_rgb(0x17, 0x1C, 0x26)
        );
        assert_eq!(darker(Color32::BLACK), Color32::BLACK);
    }

    #[test]
    fn palettes_carry_primary_and_brand_tokens() {
        // figcraft-library-jipipe: parameter-action/highlighted (primary button
        // fill), foreground picked by the fill's luminance, and brand/blue.
        assert_eq!(LIGHT.primary_fill, Color32::from_rgb(0xC4, 0xD6, 0xFB));
        assert_eq!(LIGHT.primary_text, Color32::BLACK);
        assert_eq!(DARK.primary_fill, Color32::from_rgb(0x21, 0x28, 0x37));
        assert_eq!(DARK.primary_text, Color32::WHITE);
        assert_eq!(LIGHT.brand_blue, Color32::from_rgb(0x65, 0xA4, 0xE3));
        assert_eq!(DARK.brand_blue, LIGHT.brand_blue);
    }

    #[test]
    fn icons_load_in_both_tones_and_sizes() {
        let ctx = egui::Context::default();
        let icons = IconTextures::load(&ctx).expect("bundled JIPipe icons must decode");
        use crate::widgets::Icon;
        // Buttons carry 16 px icons, list rows 24 px — drawn 1:1, never scaled.
        assert_eq!(
            icons
                .set(Brightness::Light, IconSize::Button)
                .get(Icon::Info)
                .size_vec2(),
            egui::vec2(16.0, 16.0)
        );
        assert_eq!(
            icons
                .set(Brightness::Light, IconSize::List)
                .get(Icon::Info)
                .size_vec2(),
            egui::vec2(24.0, 24.0)
        );
        // Distinct per glyph, per size and per tone.
        assert_ne!(
            icons.set(Brightness::Light, IconSize::Button).get(Icon::Info).id(),
            icons.set(Brightness::Light, IconSize::Button).get(Icon::Gear).id()
        );
        assert_ne!(
            icons.set(Brightness::Light, IconSize::Button).get(Icon::Info).id(),
            icons.set(Brightness::Dark, IconSize::Button).get(Icon::Info).id()
        );
        assert_ne!(
            icons.set(Brightness::Light, IconSize::Button).get(Icon::Info).id(),
            icons.set(Brightness::Light, IconSize::List).get(Icon::Info).id()
        );
        // Reload exists at button size for the Error screen's Retry button.
        assert_eq!(
            icons
                .set(Brightness::Dark, IconSize::Button)
                .get(Icon::Reload)
                .size_vec2(),
            egui::vec2(16.0, 16.0)
        );
    }

    #[test]
    fn light_palette_matches_jipipe_light_defaults() {
        assert_eq!(LIGHT.window_background, Color32::from_rgb(0xEB, 0xEC, 0xF0));
        assert_eq!(LIGHT.panel_background, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(LIGHT.button_background, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(
            LIGHT.button_disabled_background,
            Color32::from_rgb(0xF7, 0xF8, 0xFA)
        );
        assert_eq!(LIGHT.text, Color32::BLACK);
        assert_eq!(LIGHT.muted, Color32::from_rgb(0x6C, 0x70, 0x7E));
        assert_eq!(LIGHT.border, Color32::from_rgb(0xDE, 0xDE, 0xE2));
        assert_eq!(LIGHT.danger, Color32::from_rgb(0xE5, 0x57, 0x65));
        assert_eq!(LIGHT.hyperlink, Color32::from_rgb(0x67, 0xA5, 0xE0));
        assert_eq!(LIGHT.extreme_bg, Color32::from_rgb(0xDF, 0xE1, 0xE5));
        assert_eq!(LIGHT.progress_fill, Color32::from_rgb(0xA0, 0xBD, 0xF8));
        assert_eq!(LIGHT.primary_fill, Color32::from_rgb(0xC4, 0xD6, 0xFB));
        assert_eq!(LIGHT.primary_text, Color32::BLACK);
        assert_eq!(LIGHT.brand_blue, Color32::from_rgb(0x65, 0xA4, 0xE3));
    }

    #[test]
    fn dark_palette_matches_shipped_jipipe_dark_json() {
        assert_eq!(DARK.window_background, Color32::from_rgb(0x26, 0x28, 0x2B));
        assert_eq!(DARK.panel_background, Color32::from_rgb(0x19, 0x1A, 0x1C));
        assert_eq!(DARK.button_background, Color32::from_rgb(0x1A, 0x1B, 0x1D));
        assert_eq!(DARK.button_disabled_background, Color32::from_rgb(0x1D, 0x1E, 0x20));
        assert_eq!(DARK.text, Color32::from_rgb(0xCE, 0xD0, 0xD6));
        assert_eq!(DARK.muted, Color32::from_rgb(0x77, 0x78, 0x7B));
        assert_eq!(DARK.border, Color32::from_rgb(0x43, 0x45, 0x4A));
        assert_eq!(DARK.danger, Color32::from_rgb(0xE5, 0x57, 0x65));
        assert_eq!(DARK.hyperlink, Color32::from_rgb(0x34, 0x59, 0xA3));
        assert_eq!(DARK.extreme_bg, Color32::from_rgb(0x39, 0x3B, 0x40));
        assert_eq!(DARK.progress_fill, Color32::from_rgb(0xA0, 0xBD, 0xF8));
        assert_eq!(DARK.primary_fill, Color32::from_rgb(0x21, 0x28, 0x37));
        assert_eq!(DARK.primary_text, Color32::WHITE);
        assert_eq!(DARK.brand_blue, Color32::from_rgb(0x65, 0xA4, 0xE3));
    }

    #[test]
    fn brightness_of_maps_egui_theme() {
        assert_eq!(brightness_of(None), Brightness::Light);
        assert_eq!(brightness_of(Some(egui::Theme::Light)), Brightness::Light);
        assert_eq!(brightness_of(Some(egui::Theme::Dark)), Brightness::Dark);
        assert_eq!(Brightness::Light.palette(), LIGHT);
        assert_eq!(Brightness::Dark.palette(), DARK);
    }

    #[test]
    fn light_visuals_carry_jipipe_light_colors() {
        let v = Brightness::Light.visuals();
        assert_eq!(v.window_fill, LIGHT.window_background);
        assert_eq!(v.panel_fill, LIGHT.panel_background);
        assert_eq!(v.hyperlink_color, LIGHT.hyperlink);
        assert_eq!(v.override_text_color, Some(LIGHT.text));
        assert_eq!(v.widgets.inactive.bg_fill, LIGHT.button_background);
        assert_eq!(v.widgets.inactive.weak_bg_fill, LIGHT.panel_background);
        assert_eq!(v.widgets.inactive.bg_stroke.color, LIGHT.border);
        assert_eq!(
            v.widgets.inactive.corner_radius,
            egui::CornerRadius::same(BUTTON_CORNER_RADIUS)
        );
        assert_eq!(v.widgets.hovered.bg_stroke.color, LIGHT.border);
        assert_eq!(v.selection.bg_fill, LIGHT.progress_fill);
        assert_eq!(v.error_fg_color, LIGHT.danger);
        assert_eq!(v.extreme_bg_color, LIGHT.extreme_bg);
    }

    #[test]
    fn dark_visuals_carry_jipipe_dark_colors() {
        let v = Brightness::Dark.visuals();
        assert_eq!(v.window_fill, DARK.window_background);
        assert_eq!(v.panel_fill, DARK.panel_background);
        assert_eq!(v.hyperlink_color, DARK.hyperlink);
        assert_eq!(v.override_text_color, Some(DARK.text));
        assert_eq!(v.widgets.inactive.bg_fill, DARK.button_background);
        assert_eq!(v.widgets.inactive.weak_bg_fill, DARK.panel_background);
        assert_eq!(v.widgets.inactive.bg_stroke.color, DARK.border);
        assert_eq!(
            v.widgets.inactive.corner_radius,
            egui::CornerRadius::same(BUTTON_CORNER_RADIUS)
        );
        assert_eq!(v.widgets.hovered.bg_stroke.color, DARK.border);
        assert_eq!(v.selection.bg_fill, DARK.progress_fill);
        assert_eq!(v.error_fg_color, DARK.danger);
        assert_eq!(v.extreme_bg_color, DARK.extreme_bg);
    }

    #[test]
    fn text_styles_use_jipipe_font_sizes() {
        let styles = text_styles();
        assert!(approx(size_of(&styles, TextStyle::Body), FONT_NORMAL));
        assert!(approx(size_of(&styles, TextStyle::Button), FONT_NORMAL));
        assert!(approx(size_of(&styles, TextStyle::Small), FONT_SMALL));
        assert!(approx(size_of(&styles, TextStyle::Heading), FONT_HUGE));
        // Monospace is a monospace family, distinct from the proportional body.
        let mono = styles.get(&TextStyle::Monospace).expect("monospace present");
        let body = styles.get(&TextStyle::Body).expect("body present");
        assert_eq!(mono.family, egui::FontFamily::Monospace);
        assert_eq!(body.family, egui::FontFamily::Proportional);
    }

    #[test]
    fn apply_sets_visuals_and_text_styles_on_context() {
        let ctx = egui::Context::default();
        apply(&ctx, Brightness::Dark);
        let style = ctx.style().clone();
        assert_eq!(style.visuals.window_fill, DARK.window_background);
        assert_eq!(style.visuals.hyperlink_color, DARK.hyperlink);
        assert_eq!(style.visuals.override_text_color, Some(DARK.text));
        assert_eq!(style.visuals.error_fg_color, DARK.danger);
        assert!(approx(
            size_of(&style.text_styles, TextStyle::Body),
            FONT_NORMAL
        ));
        assert!(approx(
            size_of(&style.text_styles, TextStyle::Heading),
            FONT_HUGE
        ));
    }

    #[test]
    fn header_lockups_decode_per_tone() {
        // The header assets are the supplied lockups WITH the wordmark baked
        // in. The exact dimensions pin the correct files: a square-mark swap
        // fails here. The volvox build uses the volvox lockups.
        let (light_w, light_h, dark_w, dark_h) = if channel::IS_VOLVOX {
            (1920, 546, 1731, 474)
        } else {
            (1024, 291, 923, 253)
        };
        let light = load_header_logo(Brightness::Light).expect("light lockup must decode");
        assert_eq!((light.width(), light.height()), (light_w, light_h));
        let dark = load_header_logo(Brightness::Dark).expect("dark lockup must decode");
        assert_eq!((dark.width(), dark.height()), (dark_w, dark_h));
    }

    #[test]
    fn volvox_logos_are_bundled_for_work_item_3() {
        // The Volvox rebrand ships with the launcher already (user decision,
        // work item #6); work item #3 swaps the header lockup + window icon
        // to these assets. Decoding must work so the swap is asset-only.
        let light = image::load_from_memory(HEADER_LOGO_VOLVOX_LIGHT_PNG)
            .expect("volvox light lockup must decode");
        assert_eq!((light.width(), light.height()), (1920, 546));
        let dark = image::load_from_memory(HEADER_LOGO_VOLVOX_DARK_PNG)
            .expect("volvox dark lockup must decode");
        assert_eq!((dark.width(), dark.height()), (1731, 474));
        let icon =
            image::load_from_memory(VOLVOX_WINDOW_ICON_PNG).expect("volvox window icon must decode");
        assert_eq!((icon.width(), icon.height()), (512, 512));
    }

    #[test]
    fn window_icon_matches_logo_size() {
        let icon = window_icon().expect("window icon must decode");
        assert_eq!(icon.width, 512);
        assert_eq!(icon.height, 512);
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
    }

    #[cfg(feature = "volvox")]
    #[test]
    fn volvox_channel_uses_the_volvox_assets() {
        // The volvox build brands itself with the volvox lockups (their own
        // dimensions) and exactly the volvox window mark (bytes, not size).
        let light = load_header_logo(Brightness::Light).expect("light lockup must decode");
        assert_eq!((light.width(), light.height()), (1920, 546));
        let dark = load_header_logo(Brightness::Dark).expect("dark lockup must decode");
        assert_eq!((dark.width(), dark.height()), (1731, 474));
        let icon = window_icon().expect("window icon must decode");
        let (rgba, w, h) = decode_png(VOLVOX_WINDOW_ICON_PNG).expect("volvox icon decodes");
        assert_eq!((icon.width, icon.height), (w, h));
        assert_eq!(icon.rgba, rgba);
    }

    #[cfg(not(feature = "volvox"))]
    #[test]
    fn stable_channel_uses_the_jipipe_assets() {
        // The stable build keeps the JIPipe branding.
        let light = load_header_logo(Brightness::Light).expect("light lockup must decode");
        assert_eq!((light.width(), light.height()), (1024, 291));
        let icon = window_icon().expect("window icon must decode");
        let (rgba, w, h) = decode_png(WINDOW_ICON_PNG).expect("jipipe icon decodes");
        assert_eq!((icon.width, icon.height), (w, h));
        assert_eq!(icon.rgba, rgba);
    }
}
