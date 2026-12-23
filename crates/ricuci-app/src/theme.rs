// SPDX-License-Identifier: AGPL-3.0-or-later

//! Colours, shapes and text sizes of the interface (`docs/02-UI.md`, «Token»).
//!
//! - [`LIGHT`] and [`DARK`] hold every colour token of the table «Colori».
//!   `rgba(r, g, b, a)` becomes alpha `round(a × 255)`, kept unmultiplied:
//!   [`Color32`] stores it premultiplied, so the test reads the values back
//!   with `to_srgba_unmultiplied`.
//! - [`visuals`], [`style`] and [`install`] turn the palette into egui styles
//!   for both themes.
//! - egui derives the height of buttons and of text fields from one value
//!   (`Spacing::interact_size.y`), so the style sets the height of a field
//!   ([`FIELD_HEIGHT`]) and [`button`] raises a button to [`BUTTON_HEIGHT`].

use eframe::egui::style::{WidgetVisuals, Widgets};
use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Stroke, TextStyle, Vec2,
    Visuals,
};

use crate::fonts;

/// Height of a button, in points.
pub const BUTTON_HEIGHT: f32 = 34.0;
/// Corner radius of a button, in points.
pub const BUTTON_RADIUS: u8 = 9;
/// Height of a small button, in points.
pub const SMALL_BUTTON_HEIGHT: f32 = 28.0;
/// Height of a text field, in points.
pub const FIELD_HEIGHT: f32 = 30.0;
/// Corner radius of a text field, in points.
pub const FIELD_RADIUS: u8 = 7;
/// Width of the focus ring, in points.
pub const FOCUS_WIDTH: f32 = 2.0;
/// Corner radius of a card and of a window, in points.
pub const CARD_RADIUS: u8 = 14;

/// The colours of one theme. The field names are the token names of
/// `docs/02-UI.md`, with `_` for `-`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Accent: primary action, selection, focus.
    pub acc: Color32,
    /// Background of the app.
    pub bg: Color32,
    /// Background of segmented controls.
    pub bg2: Color32,
    /// Background around the hoop.
    pub stage: Color32,
    /// Panels.
    pub panel: Color32,
    /// Fields and buttons.
    pub panel_solid: Color32,
    /// Primary text.
    pub ink: Color32,
    /// Secondary text.
    pub ink2: Color32,
    /// Tertiary text, borders on hover.
    pub ink3: Color32,
    /// Separators.
    pub line: Color32,
    /// Borders of the controls.
    pub line2: Color32,
    /// Correct state.
    pub ok: Color32,
    /// Warning.
    pub warn: Color32,
    /// Error.
    pub err: Color32,
    /// Background of the selection.
    pub sel: Color32,
    /// Floating panels.
    pub glass: Color32,
}

/// The light palette (`docs/02-UI.md`, «Colori»).
pub const LIGHT: Palette = Palette {
    acc: Color32::from_rgb(0xE5, 0x48, 0x2D),
    bg: Color32::from_rgb(0xF3, 0xF1, 0xEC),
    bg2: Color32::from_rgb(0xE9, 0xE6, 0xDF),
    stage: Color32::from_rgb(0xE4, 0xE0, 0xD7),
    panel: Color32::from_rgb(0xFB, 0xFA, 0xF7),
    panel_solid: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    ink: Color32::from_rgb(0x17, 0x15, 0x0F),
    ink2: Color32::from_rgb(0x5A, 0x57, 0x4F),
    ink3: Color32::from_rgb(0x8E, 0x8A, 0x80),
    line: Color32::from_rgba_unmultiplied_const(23, 21, 15, 26),
    line2: Color32::from_rgba_unmultiplied_const(23, 21, 15, 51),
    ok: Color32::from_rgb(0x1A, 0x7A, 0x50),
    warn: Color32::from_rgb(0xC8, 0x86, 0x1F),
    err: Color32::from_rgb(0xC0, 0x39, 0x2B),
    sel: Color32::from_rgba_unmultiplied_const(229, 72, 45, 26),
    glass: Color32::from_rgba_unmultiplied_const(251, 250, 247, 189),
};

/// The dark palette (`docs/02-UI.md`, «Colori»).
pub const DARK: Palette = Palette {
    acc: Color32::from_rgb(0xE5, 0x48, 0x2D),
    bg: Color32::from_rgb(0x12, 0x12, 0x10),
    bg2: Color32::from_rgb(0x1A, 0x19, 0x16),
    stage: Color32::from_rgb(0x0C, 0x0C, 0x0B),
    panel: Color32::from_rgb(0x1C, 0x1B, 0x18),
    panel_solid: Color32::from_rgb(0x24, 0x23, 0x1F),
    ink: Color32::from_rgb(0xF1, 0xEE, 0xE6),
    ink2: Color32::from_rgb(0xAD, 0xA9, 0x9F),
    ink3: Color32::from_rgb(0x6E, 0x6A, 0x61),
    line: Color32::from_rgba_unmultiplied_const(241, 238, 230, 23),
    line2: Color32::from_rgba_unmultiplied_const(241, 238, 230, 46),
    ok: Color32::from_rgb(0x46, 0xB9, 0x85),
    warn: Color32::from_rgb(0xE0, 0xA3, 0x3A),
    err: Color32::from_rgb(0xE8, 0x6F, 0x60),
    sel: Color32::from_rgba_unmultiplied_const(229, 72, 45, 41),
    glass: Color32::from_rgba_unmultiplied_const(28, 27, 24, 184),
};

/// The accent colour chosen in the settings, `0xRRGGBB`; 0 is the one of
/// Ricuci (ADR 0025, point 4).
static ACCENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The palette of `theme`, with the accent colour of the settings.
#[must_use]
pub fn palette(theme: egui::Theme) -> Palette {
    let (mut p, sel_alpha) = match theme {
        egui::Theme::Light => (LIGHT, 26),
        egui::Theme::Dark => (DARK, 41),
    };
    let accent = ACCENT.load(std::sync::atomic::Ordering::Relaxed);
    if accent != 0 {
        let [_, r, g, b] = accent.to_be_bytes();
        p.acc = Color32::from_rgb(r, g, b);
        p.sel = Color32::from_rgba_unmultiplied(r, g, b, sel_alpha);
    }
    p
}

/// Uses `rgb` (`0xRRGGBB`) as the accent colour and installs the style
/// again; the accent of Ricuci when `rgb` is it.
pub fn set_accent(ctx: &egui::Context, rgb: u32) {
    let value = if rgb == crate::settings::ACCENTS[0] {
        0
    } else {
        rgb & 0x00FF_FFFF
    };
    if ACCENT.swap(value, std::sync::atomic::Ordering::Relaxed) != value {
        install(ctx);
    }
}

/// The palette of the theme `ui` draws with.
#[must_use]
pub fn palette_of(ui: &egui::Ui) -> Palette {
    let theme = if ui.visuals().dark_mode {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    palette(theme)
}

/// The visuals of `theme`, built from its palette.
#[must_use]
pub fn visuals(theme: egui::Theme) -> Visuals {
    let p = palette(theme);
    let dark = theme == egui::Theme::Dark;
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    v.dark_mode = dark;
    v.override_text_color = Some(p.ink);
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.panel_solid;
    v.text_edit_bg_color = Some(p.panel_solid);
    v.faint_bg_color = p.bg2;
    v.hyperlink_color = p.acc;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.err;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(CARD_RADIUS);
    v.menu_corner_radius = CornerRadius::same(CARD_RADIUS);
    v.selection.bg_fill = p.sel;
    v.selection.stroke = Stroke::new(FOCUS_WIDTH, p.acc);
    v.widgets = widgets(&p);
    v
}

/// The widget visuals of `p`: fields and buttons on `panel-solid`, borders in
/// `line2`, `ink3` on hover and the focus ring in `acc`.
fn widgets(p: &Palette) -> Widgets {
    let inactive = WidgetVisuals {
        bg_fill: p.panel_solid,
        weak_bg_fill: p.panel_solid,
        bg_stroke: Stroke::new(1.0, p.line2),
        fg_stroke: Stroke::new(1.0, p.ink),
        corner_radius: CornerRadius::same(FIELD_RADIUS),
        expansion: 0.0,
    };
    let hovered = WidgetVisuals {
        bg_fill: p.panel_solid,
        weak_bg_fill: p.panel_solid,
        bg_stroke: Stroke::new(1.0, p.ink3),
        fg_stroke: Stroke::new(1.5, p.ink),
        ..inactive
    };
    let active = WidgetVisuals {
        bg_stroke: Stroke::new(FOCUS_WIDTH, p.acc),
        ..hovered
    };
    let noninteractive = WidgetVisuals {
        bg_fill: p.panel,
        weak_bg_fill: p.panel,
        bg_stroke: Stroke::new(1.0, p.line),
        fg_stroke: Stroke::new(1.0, p.ink),
        ..inactive
    };

    Widgets {
        noninteractive,
        inactive,
        hovered,
        active,
        open: inactive,
    }
}

/// The style of `theme`: [`visuals`] plus the type and the measurements of
/// `docs/02-UI.md`, «Tipografia» and «Forme e misure».
#[must_use]
pub fn style(theme: egui::Theme) -> egui::Style {
    let mut style = egui::Style {
        visuals: visuals(theme),
        ..egui::Style::default()
    };
    style.text_styles = [
        (
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Button, fonts::sans_medium(13.0)),
        (TextStyle::Heading, fonts::serif(20.0)),
        (
            TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        ),
    ]
    .into();
    style.spacing.button_padding = Vec2::new(13.0, 6.0);
    // The floor on the height of a text field. Buttons raise it themselves.
    style.spacing.interact_size = Vec2::new(40.0, FIELD_HEIGHT);
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.icon_spacing = 8.0;
    style
}

/// Installs [`style`] and [`visuals`] for both themes on `ctx`.
pub fn install(ctx: &egui::Context) {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.set_style_of(theme, style(theme));
        ctx.set_visuals_of(theme, visuals(theme));
    }
}

/// A button of [`BUTTON_HEIGHT`] with radius [`BUTTON_RADIUS`].
pub fn button(text: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(text.into())
        .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
        .corner_radius(CornerRadius::same(BUTTON_RADIUS))
}

/// A small button of [`SMALL_BUTTON_HEIGHT`] and radius [`FIELD_RADIUS`].
pub fn small_button(text: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(text.into())
        .min_size(Vec2::new(0.0, SMALL_BUTTON_HEIGHT))
        .corner_radius(CornerRadius::same(FIELD_RADIUS))
}

/// The frame of the top bar and of the status bar.
pub fn bar_frame(p: &Palette) -> Frame {
    Frame::NONE
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .inner_margin(Margin::symmetric(14, 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colours table of `docs/02-UI.md`, straight from the file.
    const UI_DOC: &str = include_str!("../../../docs/02-UI.md");

    /// One cell of the table as `(red, green, blue, alpha)`.
    fn parse_color(cell: &str) -> Option<[u8; 4]> {
        let cell = cell.trim().trim_matches('`');
        if let Some(hex) = cell.strip_prefix('#') {
            if hex.len() != 6 {
                return None;
            }
            let mut bytes = [255; 4];
            for (i, pair) in hex.as_bytes().chunks(2).enumerate() {
                let pair = std::str::from_utf8(pair).ok()?;
                bytes[i] = u8::from_str_radix(pair, 16).ok()?;
            }
            return Some(bytes);
        }
        let body = cell.strip_prefix("rgba(")?.strip_suffix(')')?;
        let parts: Vec<&str> = body.split(',').map(str::trim).collect();
        if parts.len() != 4 {
            return None;
        }
        let channel = |i: usize| parts[i].parse::<u8>().ok();
        let alpha = parts[3].parse::<f32>().ok()?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let alpha = (alpha * 255.0).round() as u8;
        Some([channel(0)?, channel(1)?, channel(2)?, alpha])
    }

    /// The rows of the «Colori» table: `(token, light, dark)`.
    fn documented_tokens() -> Vec<(String, [u8; 4], [u8; 4])> {
        let mut out = Vec::new();
        for line in UI_DOC.lines() {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 5 {
                continue;
            }
            let Some(token) = cells[1].strip_prefix('`').and_then(|c| c.strip_suffix('`')) else {
                continue;
            };
            let (Some(light), Some(dark)) = (parse_color(cells[2]), parse_color(cells[3])) else {
                continue;
            };
            out.push((token.to_owned(), light, dark));
        }
        out
    }

    /// The palette as `(token, colour)`, in the order of the document table.
    fn tokens(p: &Palette) -> Vec<(&'static str, Color32)> {
        vec![
            ("acc", p.acc),
            ("bg", p.bg),
            ("bg2", p.bg2),
            ("stage", p.stage),
            ("panel", p.panel),
            ("panel-solid", p.panel_solid),
            ("ink", p.ink),
            ("ink2", p.ink2),
            ("ink3", p.ink3),
            ("line", p.line),
            ("line2", p.line2),
            ("ok", p.ok),
            ("warn", p.warn),
            ("err", p.err),
            ("sel", p.sel),
            ("glass", p.glass),
        ]
    }

    #[test]
    fn palettes_match_the_documented_table() {
        let documented = documented_tokens();
        assert_eq!(documented.len(), 16, "rows of the colours table");

        for (token, light, dark) in &documented {
            for (palette, documented, theme) in [(LIGHT, light, "light"), (DARK, dark, "dark")] {
                let ours = tokens(&palette);
                let Some((_, actual)) = ours.iter().find(|(name, _)| name == token) else {
                    panic!("token `{token}` is documented but missing from the palette");
                };
                let expected = Color32::from_rgba_unmultiplied(
                    documented[0],
                    documented[1],
                    documented[2],
                    documented[3],
                );
                assert_eq!(*actual, expected, "{theme} `{token}`");
                assert_eq!(actual.a(), documented[3], "{theme} `{token}` alpha");
            }
        }
    }

    #[test]
    fn rgba_alpha_is_rounded_not_premultiplied() {
        // `rgba(23, 21, 15, .10)` gets alpha 26 and keeps its own channels,
        // up to the rounding of the premultiplied storage.
        assert_eq!(LIGHT.line.a(), 26);
        assert_eq!(LIGHT.line2.a(), 51);
        assert_eq!(DARK.line.a(), 23);
        let [r, g, b, _] = LIGHT.line.to_srgba_unmultiplied();
        assert!(r.abs_diff(23) <= 6, "red {r}");
        assert!(g.abs_diff(21) <= 6, "green {g}");
        assert!(b.abs_diff(15) <= 6, "blue {b}");
    }

    #[test]
    fn style_measures_match_the_document() {
        let style = style(egui::Theme::Light);
        assert_eq!(style.spacing.interact_size.y, FIELD_HEIGHT);
        assert_eq!(
            style.text_styles.get(&TextStyle::Body).map(|f| f.size),
            Some(13.0)
        );
        assert_eq!(
            style.text_styles.get(&TextStyle::Monospace).map(|f| f.size),
            Some(12.0)
        );
        assert_eq!(
            style.visuals.selection.stroke,
            Stroke::new(FOCUS_WIDTH, LIGHT.acc)
        );
        assert_eq!(style.visuals.text_edit_bg_color(), LIGHT.panel_solid);
    }
}
