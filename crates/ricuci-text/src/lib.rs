// SPDX-License-Identifier: AGPL-3.0-or-later

//! Embroidery text for Ricuci Studio (ADR 0019).
//!
//! Content:
//! - [`BuiltinFont`]: the six OFL fonts shipped with the app;
//! - [`Font`]: a font read from bytes (built in, downloaded, or from the
//!   user's computer), treated as **untrusted data**: every limit below is
//!   checked, and a bad font gives a [`TextError`], never a panic;
//! - [`layout`]: a text as glyph outlines in millimetres, on a line, on an
//!   arc or as a monogram;
//! - [`catalog`]: the online font libraries (ADR 0021): their rules, their
//!   lists and the check of a downloaded file. No network here: the app
//!   downloads, this crate checks.
//!
//! Rules (ADR 0004, ADR 0010):
//! - no UI dependency and no platform I/O;
//! - glyph coordinates are read in font units and scaled to millimetres with
//!   exact operations only (`+`, `−`, `×`, `/`, `sqrt`); rotations use
//!   `ricuci_geom::sin_cos`; the same font and the same text give the same
//!   outlines, to the bit, on every platform;
//! - model units: millimetres `f64`, y up.

pub mod catalog;

mod builtin;
mod font;
mod kern;
mod layout;
mod outline;
mod stroke;
mod work;

pub use builtin::BuiltinFont;
pub use font::{Font, FontDigest};
pub use layout::{Layout, LayoutSpec, PlacedGlyph, TextLayout, layout, layout_with_work, missing};
pub use ricuci_geom::{Path, Seg, Vec2};

use std::fmt;

/// Largest font file read, bytes (10 MiB).
pub const MAX_FONT_BYTES: usize = 10 * 1024 * 1024;

/// Most characters in one text object.
pub const MAX_TEXT_CHARS: usize = 200;

/// Most outline points in one glyph; a glyph with more is refused.
pub const MAX_GLYPH_POINTS: usize = 20_000;

/// Most outline points in one layout.
pub const MAX_LAYOUT_POINTS: usize = 400_000;

/// Most work of one layout, in units of a few nanoseconds: the glyphs it
/// draws (each once), its points and its kerning. A layout past it is
/// refused. 200 letters of a built-in font take less than a tenth of it.
pub const MAX_LAYOUT_WORK: u64 = 5_000_000;

/// Work of any layout: the tables of the font are read again.
const LAYOUT_BASE_WORK: u64 = 5_000;

/// Height of the middle letter of a monogram, as a multiple of the height
/// of the side letters (ADR 0019, point 4).
pub const MONOGRAM_CENTRE_SCALE: f64 = 1.4;

/// Thinnest stroke that still sews well, mm: the minimum height of a font
/// that is not built in comes from it (ADR 0019, point 5).
pub const MIN_STROKE_MM: f64 = 0.6;

/// Kind of typeface, for the search of the font libraries and for the label
/// of a built-in font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    /// Sans serif («Bastoncino»).
    Sans,
    /// Serif («Graziato»).
    Serif,
    /// Handwriting and script («Scritto a mano», «Corsivo»).
    Handwriting,
    /// Display and decorative («Decorativo»).
    Display,
    /// Monospace («Monospazio»).
    Monospace,
}

impl Category {
    /// Every category, in the order of the interface.
    pub const ALL: [Self; 5] = [
        Self::Sans,
        Self::Serif,
        Self::Handwriting,
        Self::Display,
        Self::Monospace,
    ];
}

/// What the interface and the sewing check need to know about a font.
#[derive(Clone, Debug, PartialEq)]
pub struct FontInfo {
    /// Family name, from the font's `name` table (or the built-in name).
    pub family: String,
    /// Kind of typeface, when known (built-in fonts and library fonts).
    pub category: Option<Category>,
    /// Below this capital height, mm, the letters lose detail: a warning,
    /// not a refusal (ADR 0019, point 5).
    pub min_height_mm: f64,
    /// Above this capital height, mm, satin stitches get too long: the
    /// interface suggests the fill.
    pub max_height_mm: f64,
}

/// Why a font or a layout was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextError {
    /// The bytes are not a font this crate reads (TrueType or CFF outlines).
    Malformed,
    /// Over one of the limits of this crate (file size, points, characters).
    TooLarge,
    /// The font has no outlines (bitmap or colour-only font).
    NoOutlines,
    /// A layout parameter is out of range, zero, negative or not finite.
    InvalidParameter {
        /// Field name, as in [`LayoutSpec`].
        name: &'static str,
    },
    /// A downloaded file does not match the size or the digest of its list
    /// entry (ADR 0021, point 5).
    Integrity,
    /// Placeholder of the P7 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str("not a readable font"),
            Self::TooLarge => f.write_str("the font or the text is too large"),
            Self::NoOutlines => f.write_str("the font has no outlines"),
            Self::InvalidParameter { name } => write!(f, "invalid text parameter `{name}`"),
            Self::Integrity => f.write_str("the downloaded file does not match its list entry"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for TextError {}
