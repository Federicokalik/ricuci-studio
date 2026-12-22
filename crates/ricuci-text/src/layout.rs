// SPDX-License-Identifier: AGPL-3.0-or-later

//! A text as glyph outlines in millimetres (ADR 0019, points 3–6).
//!
//! The frame of a layout:
//! - millimetres, y up;
//! - a line or an arc has the middle of its baseline at the origin; a
//!   monogram has the middle of the baseline of its middle letter there;
//! - the document places the layout with the object's origin and angle.

use ricuci_geom::Path;

use crate::{Font, TextError};

/// How the glyphs are placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextLayout {
    /// One line, straight or on an arc.
    Line {
        /// −1.0 to +1.0. 0 is straight. The text follows an arc of
        /// 360° × |curvature|; positive bends upwards (the text on top of a
        /// circle), negative downwards (the text under a circle, still read
        /// left to right). ±1.0 is a whole circle. Every glyph is rotated on
        /// the tangent at the middle of its advance, not bent.
        curvature: f64,
    },
    /// Three initials: first name, surname, second name. The middle one is
    /// [`crate::MONOGRAM_CENTRE_SCALE`] times taller; the side ones sit on the
    /// same baseline, centred on the middle one.
    Monogram,
}

/// What to lay out.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutSpec {
    /// The text; at most [`crate::MAX_TEXT_CHARS`] characters. A monogram
    /// uses the first three characters that are not white space.
    pub text: String,
    /// Capital height, mm: the top of the outline of «H» above the baseline
    /// (without «H», OS/2 `sCapHeight`; without it, 0.7 em). ADR 0019, point 4.
    pub height_mm: f64,
    /// Space added after every glyph, mm; may be negative.
    pub spacing_mm: f64,
    /// Pair kerning from the font's GPOS (pair adjustment, formats 1 and 2)
    /// or `kern` table. A table that does not read gives no kerning, not an
    /// error.
    pub kerning: bool,
    /// Line, arc or monogram.
    pub layout: TextLayout,
}

/// One glyph of a layout.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// The character.
    pub ch: char,
    /// Position of the character in [`LayoutSpec::text`], counted in `char`s.
    pub index: usize,
    /// Closed outlines, mm, in the layout frame. Fill rule: non-zero (the
    /// winding of the font). Quadratic curves are converted to cubics.
    pub rings: Vec<Path>,
}

/// The result of [`layout`].
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Glyphs with outlines, in writing order. White space gives no glyph
    /// but moves the next one.
    pub glyphs: Vec<PlacedGlyph>,
    /// Characters of the text the font does not have, in order, without
    /// repetitions. They are skipped (ADR 0019, point 6).
    pub missing: Vec<char>,
}

/// Lays out `spec` with `font`.
///
/// # Errors
///
/// [`TextError::InvalidParameter`] for a height that is not finite and
/// positive, a spacing or curvature out of range; [`TextError::TooLarge`]
/// over [`crate::MAX_TEXT_CHARS`], [`crate::MAX_GLYPH_POINTS`] or
/// [`crate::MAX_LAYOUT_POINTS`]; [`TextError::Malformed`] for a glyph that
/// does not read.
pub fn layout(font: &Font, spec: &LayoutSpec) -> Result<Layout, TextError> {
    let _ = (font, spec);
    Err(TextError::NotImplemented)
}

/// The characters of `text` that `font` does not have, in order, without
/// repetitions. White space is never missing.
#[must_use]
pub fn missing(font: &Font, text: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for ch in text.chars() {
        if !ch.is_whitespace() && !font.has_glyph(ch) && !out.contains(&ch) {
            out.push(ch);
        }
    }
    out
}
