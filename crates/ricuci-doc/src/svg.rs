// SPDX-License-Identifier: AGPL-3.0-or-later

//! Import of SVG files (ADR 0030).
//!
//! [`import`] reads the bytes of an SVG file with `usvg` (without text, fonts
//! or external files) and gives document objects:
//! - filled shapes become fills, with their holes;
//! - strokes become running stitch below [`SvgOptions::satin_from_mm`] of
//!   width, satin columns from it;
//! - colours become the nearest of [`SvgOptions::palette`] (owned threads
//!   first, then the library), or stay as they are when it is empty;
//! - units become millimetres (96 dpi for `px`), y up (ADR 0006), the design
//!   centred on the origin;
//! - texts and images are skipped with a [`SvgWarning`].
//!
//! Rules: no I/O (no file or network access for `href`s), limits on bytes,
//! elements and vertices, the work budget (ADR 0018); deterministic.

use crate::object::Object;
use std::fmt;

/// Largest SVG file, bytes.
pub const MAX_SVG_BYTES: usize = 16 * 1024 * 1024;
/// Most elements kept from a file.
pub const MAX_ELEMENTS: usize = 20_000;
/// Most vertices of one imported shape after flattening.
pub const MAX_SHAPE_VERTICES: usize = 100_000;

/// How to import.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgOptions {
    /// Threads to choose from, `0xRRGGBB`, in order of preference; empty
    /// keeps the colours of the file.
    pub palette: Vec<u32>,
    /// Stroke width from which a stroke becomes a satin column, mm.
    pub satin_from_mm: f64,
    /// Largest distance of the flattened curves from the real ones, mm.
    pub tolerance_mm: f64,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            palette: Vec::new(),
            satin_from_mm: 1.0,
            tolerance_mm: 0.05,
        }
    }
}

/// Something of the file that was not imported as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgWarning {
    /// Texts skipped (convert them to paths in the program of origin).
    TextSkipped(usize),
    /// Raster images skipped.
    ImageSkipped(usize),
    /// Elements beyond [`MAX_ELEMENTS`] skipped.
    TooManyElements(usize),
    /// Shapes skipped because they have more than [`MAX_SHAPE_VERTICES`]
    /// vertices or no area.
    ShapeSkipped(usize),
    /// Gradients and patterns sewn with one colour.
    PaintSimplified(usize),
}

/// The result of an import.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgImport {
    /// The objects, in drawing order, with ids from 1: the caller renumbers
    /// them from `Document::next_id` before adding them.
    pub objects: Vec<Object>,
    /// Width and height of the design, mm.
    pub size_mm: (f64, f64),
    /// What was not imported as it is.
    pub warnings: Vec<SvgWarning>,
}

/// Why an SVG file cannot be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgError {
    /// Larger than [`MAX_SVG_BYTES`].
    TooLarge,
    /// Not an SVG file, or malformed: the parser's message, in English.
    Parse(String),
    /// Nothing to sew.
    Empty,
    /// The import needs more work than the budget (ADR 0018).
    TooMuchWork,
    /// Placeholder of the P9 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the SVG file is too large"),
            Self::Parse(m) => write!(f, "the SVG file cannot be read: {m}"),
            Self::Empty => f.write_str("the SVG file has nothing to sew"),
            Self::TooMuchWork => f.write_str("the SVG file needs too much work"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for SvgError {}

/// The objects of the SVG file `bytes`.
///
/// # Errors
///
/// [`SvgError`] for a file too large, unreadable, empty or too heavy.
pub fn import(bytes: &[u8], options: &SvgOptions) -> Result<SvgImport, SvgError> {
    // W0 skeleton (slice S).
    let _ = options;
    if bytes.len() > MAX_SVG_BYTES {
        return Err(SvgError::TooLarge);
    }
    Err(SvgError::NotImplemented)
}
