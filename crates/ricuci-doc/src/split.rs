// SPDX-License-Identifier: AGPL-3.0-or-later

//! Division of a design larger than the hoop into parts (ADR 0022).
//!
//! # Rules
//!
//! - **Grid** (point 1): from the box of the design's stitches; step = hoop
//!   field − overlap; fewest columns and rows; equal cells, centred on the
//!   box. [`Orientation::Auto`] takes the orientation with fewer parts, the
//!   horizontal one on a tie.
//! - **Part** (point 2): the hoop centre sits at the centre of the part's
//!   cell, on a multiple of 0.1 mm, so a stitch that is not cut comes back to
//!   its exact place. [`Part::document`] is centred on the hoop (the document
//!   convention) and holds stitch blocks only: the whole objects with their
//!   own stitches, the pieces of the cut ones, the marks and the basting.
//!   A whole object keeps its id, name and thread; pieces, marks and basting
//!   get new ids; [`Part::sources`] says where each object comes from.
//!   [`Part::document`]`.to_machine` gives the file of the part.
//! - **Smart cut** (point 3): an object goes whole to the part holding the
//!   centre of its box, if it fits the hoop field there, otherwise to a
//!   neighbour where it fits; a text that fits nowhere is divided by letters;
//!   only what fits no hoop is cut. Off: everything is cut on the grid lines.
//! - **Cut** (point 4): a fill is intersected with the cell grown by half of
//!   [`SEAM_MM`], with its rows on the grid of the whole object
//!   ([`ricuci_stitch::fill_anchored_within`]); a line or a column is cut on
//!   the line and its stitches made again; a stitch block gives each stitch
//!   to the part holding its start, with ties at the ends of each piece; an
//!   appliqué is never cut: it is a [`SplitProblem::TooLarge`].
//! - **Marks** (point 5): running crosses in the overlap band, two per cut
//!   line, at the same absolute place in both parts; sewn first in each part,
//!   in their own colour block ([`MARK_THREAD`]), followed by a stop; the
//!   first stitch of a cross is its centre.
//! - **Basting** (point 6): a long running rectangle around the content of
//!   the part, sewn before the marks.
//! - **Hooping order** (point 7): by rows, from the centre to the sides.
//! - [`layout`] is the light preview (point 8): boxes only, no stitches.
//! - Same document and options, same parts, bit for bit (point 9); the
//!   boolean work charges the budget of ADR 0018.

use crate::document::Document;
use crate::machine::Thread;
use crate::object::ObjectId;
use crate::stitching::StitchCache;
use ricuci_geom::Vec2;

/// Overlap between two hoopings, default, mm.
pub const DEFAULT_OVERLAP_MM: f64 = 10.0;
/// Largest overlap, mm.
pub const MAX_OVERLAP_MM: f64 = 30.0;
/// Seam of a cut object: the two pieces overlap by this much, half on each
/// side of the cut line, mm (our value, to check in the live run).
pub const SEAM_MM: f64 = 1.0;
/// Most parts of one division.
pub const MAX_PARTS: usize = 64;
/// Thread of the marks and of the basting: a contrasting colour the user
/// pulls out after sewing.
pub const MARK_THREAD: u32 = 0x00E5_482D;

/// How the hoop is turned over the design.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
    /// The one with fewer parts; horizontal on a tie.
    #[default]
    Auto,
    /// The hoop's longer side along x.
    Horizontal,
    /// The hoop's longer side along y.
    Vertical,
}

/// Options of a division.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitOptions {
    /// Sewing field of the hoop, width and height as the catalogue gives
    /// them, mm.
    pub hoop_mm: [f64; 2],
    /// Overlap between two hoopings, 0 to [`MAX_OVERLAP_MM`].
    pub overlap_mm: f64,
    /// How the hoop is turned.
    pub orientation: Orientation,
    /// Keep objects whole where they fit (point 3).
    pub smart: bool,
    /// Sew alignment marks (point 5).
    pub marks: bool,
    /// Sew a basting rectangle (point 6).
    pub basting: bool,
}

impl Default for SplitOptions {
    /// A 130 × 180 mm hoop, the defaults of the mockup.
    fn default() -> Self {
        Self {
            hoop_mm: [130.0, 180.0],
            overlap_mm: DEFAULT_OVERLAP_MM,
            orientation: Orientation::Auto,
            smart: true,
            marks: true,
            basting: false,
        }
    }
}

/// An axis-aligned rectangle of the design, mm, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectMm {
    /// Lower-left corner.
    pub min: Vec2,
    /// Upper-right corner.
    pub max: Vec2,
}

impl RectMm {
    /// Width, mm.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.max.x - self.min.x
    }

    /// Height, mm.
    #[must_use]
    pub fn height(&self) -> f64 {
        self.max.y - self.min.y
    }

    /// Centre.
    #[must_use]
    pub fn center(&self) -> Vec2 {
        Vec2::new(
            (self.min.x + self.max.x) / 2.0,
            (self.min.y + self.max.y) / 2.0,
        )
    }
}

/// One cell of the grid, in hooping order.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Position in the hooping order, from 0.
    pub index: usize,
    /// Column, from the left, from 0.
    pub column: usize,
    /// Row, from the top, from 0.
    pub row: usize,
    /// The cell, without overlap.
    pub rect: RectMm,
    /// Centre of the hoop for this part, design mm, on a multiple of 0.1 mm.
    pub hoop_center: Vec2,
}

/// A cut line, design mm: a polyline from one side of the box to the other.
#[derive(Clone, Debug, PartialEq)]
pub struct CutLine {
    /// Between these two cells (hooping indices).
    pub between: [usize; 2],
    /// The line.
    pub points: Vec<Vec2>,
}

/// Where an object goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Assignment {
    /// Whole, in this part.
    Whole(usize),
    /// A text divided by letters: the parts it touches, ascending.
    Letters(Vec<usize>),
    /// Cut: the parts its pieces go to, ascending.
    Cut(Vec<usize>),
    /// Left out: see the problems.
    Left,
}

/// An alignment mark: a running cross in the overlap band.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Letter of the cut line, `A` for the first.
    pub label: char,
    /// Centre of the cross, design mm, on a multiple of 0.1 mm.
    pub center: Vec2,
    /// The two parts that sew it (hooping indices).
    pub parts: [usize; 2],
}

/// Something the division cannot do well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitProblem {
    /// An object that must not be cut and fits no hoop (an appliqué).
    TooLarge(ObjectId),
    /// An object without stitches: left out, as in the export.
    NotStitched(ObjectId),
}

/// The light preview of a division (point 8).
#[derive(Clone, Debug, PartialEq)]
pub struct SplitLayout {
    /// Sewing field as used: turned for the orientation, mm.
    pub field_mm: [f64; 2],
    /// The hoop is turned by 90° against the catalogue size.
    pub turned: bool,
    /// Columns of the grid.
    pub columns: usize,
    /// Rows of the grid.
    pub rows: usize,
    /// Box of the design's stitches.
    pub bounds: RectMm,
    /// The cells, in hooping order.
    pub cells: Vec<Cell>,
    /// The cut lines (straight, or around whole objects with the smart cut).
    pub cuts: Vec<CutLine>,
    /// Every object of the document, in sewing order, with where it goes.
    pub assignment: Vec<(ObjectId, Assignment)>,
    /// The marks, when on.
    pub marks: Vec<Mark>,
    /// What the division cannot do well.
    pub problems: Vec<SplitProblem>,
}

/// Where an object of a part comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// An object of the design, whole (same id) or a piece of it (new id).
    Object(ObjectId),
    /// The alignment marks.
    Marks,
    /// The basting rectangle.
    Basting,
}

/// One part: a file to sew in one hooping.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The cell of the part.
    pub cell: Cell,
    /// From design coordinates to the part's: subtract this, in 0.1 mm
    /// (`hoop_center × 10`, exact).
    pub offset_01mm: [i64; 2],
    /// How far the hoop moves from the previous part, mm (x right, y up);
    /// zero for the first.
    pub move_from_previous_mm: Vec2,
    /// The part, centred on its hoop, with the hoop of the options.
    pub document: Document,
    /// The marks this part sews, in sewing order.
    pub marks: Vec<Mark>,
    /// For each object of [`Self::document`], in order: its id there and
    /// where it comes from.
    pub sources: Vec<(ObjectId, Source)>,
}

/// A division with its parts.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitPlan {
    /// The preview the parts follow.
    pub layout: SplitLayout,
    /// The parts, in hooping order.
    pub parts: Vec<Part>,
}

/// Why a division failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SplitError {
    /// The document has no stitches.
    Empty,
    /// An option is out of range or not finite.
    InvalidOptions(&'static str),
    /// More than [`MAX_PARTS`] parts.
    TooManyParts,
    /// The geometry needs more work than the budget (ADR 0018).
    TooLarge,
    /// Placeholder of the P8 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl std::fmt::Display for SplitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("the design has no stitches"),
            Self::InvalidOptions(name) => write!(f, "invalid division option `{name}`"),
            Self::TooManyParts => write!(f, "the division needs more than {MAX_PARTS} parts"),
            Self::TooLarge => f.write_str("the division needs too much work"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for SplitError {}

/// The thread of the marks and of the basting.
#[must_use]
pub fn mark_thread() -> Thread {
    Thread::rgb(MARK_THREAD)
}

/// The light preview of the division of `doc` (point 8): grid, cut lines,
/// assignment and marks from the boxes of the objects, without stitches.
///
/// # Errors
///
/// [`SplitError`] for invalid options, an empty design or too many parts.
pub fn layout(
    doc: &Document,
    cache: &mut StitchCache,
    options: &SplitOptions,
) -> Result<SplitLayout, SplitError> {
    let _ = (doc, cache, options);
    Err(SplitError::NotImplemented)
}

/// The division of `doc` with the stitches of every part (module rules).
///
/// # Errors
///
/// As [`layout`], and [`SplitError::TooLarge`] when the cuts need more work
/// than the budget.
pub fn split(
    doc: &Document,
    cache: &mut StitchCache,
    options: &SplitOptions,
) -> Result<SplitPlan, SplitError> {
    let _ = (doc, cache, options);
    Err(SplitError::NotImplemented)
}
