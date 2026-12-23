// SPDX-License-Identifier: AGPL-3.0-or-later

//! Stitch engine for Ricuci Studio.
//!
//! Turns vector geometry into machine stitches: running stitch on open and
//! closed paths, satin column along a path, row fill of a region. The
//! behaviour is specified in `spec/DIRETTIVE-MOTORE.md` and `spec/stitches/`,
//! with the corrections listed below.
//!
//! Rules (ADR 0004, ADR 0006, ADR 0010):
//! - only `std` and `ricuci-geom`;
//! - deterministic output: same input, same stitches, bit for bit, on every
//!   platform; only IEEE-exact arithmetic (the crate's `clippy.toml` rejects
//!   the platform maths functions);
//! - the model is in millimetres with y up; the output is in integer tenths of
//!   a millimetre with y down. The conversion happens once, in
//!   [`StitchPoint::from_mm`].
//!
//! # Sequence of every object
//!
//! Each generator returns the complete sequence of one object:
//!
//! 1. a [`Kind::Jump`] to the entry point;
//! 2. the entry point, as a stitch;
//! 3. the starting tie;
//! 4. the stitches;
//! 5. the final tie.
//!
//! Consecutive identical stitches are removed, except in the ties.
//!
//! # Corrections to the specification
//!
//! The samples in `samples/pe11/` win where `spec/DIRETTIVE-MOTORE.md`
//! disagrees with them:
//!
//! - **Starting tie**: from the entry point P with the unit direction d of the
//!   first stitch, the tie is `P + 0.3·d`, then `P` (forward and back), not
//!   `P − 0.3·d`. Samples 19 and 22; `spec/stitches/00-comune.md` agrees.
//! - **Final tie of a fill**: 0.2 mm back and forth on the end point (samples
//!   10 and 13), not 0.1 mm.
//! - **Fill direction of a rotated object**: the row angle rotates with the
//!   object (sample 17: 45° + 30° = 75°).
//!
//! The types and signatures in this file are a contract (AGENTS.md): only the
//! coordinator changes them.

use std::fmt;

/// Shortest step the engine accepts, mm: stitch pitch, row distance
/// (`1/density`) and underlay spacing. It is the machine resolution.
pub const MIN_STEP_MM: f64 = 0.1;

/// Smallest curve tolerance the engine accepts, mm.
pub const MIN_TOLERANCE_MM: f64 = 0.01;

/// Largest coordinate the engine accepts, mm, control points included: far
/// beyond any hoop.
pub const MAX_COORDINATE_MM: f64 = 2_000.0;

/// Widest blanket stitch and widest border of an appliqué, mm: as the widest
/// satin column of a document.
pub const MAX_BORDER_WIDTH_MM: f64 = 50.0;

/// Most work of one appliqué, one fill or one satin of a region, in units of
/// a few nanoseconds: about half a second ([`applique_within`],
/// [`fill_within`], [`satin_fill_within`]).
pub const REGION_WORK: u64 = zones::WORK_BUDGET as u64;

/// Most stitches one object may give. The generators estimate the count from
/// the shape and the parameters before they allocate anything.
pub const MAX_STITCHES: u32 = 1_000_000;

pub use ricuci_geom::{Path, Region, Seg, Vec2};

mod applique;
mod blanket;
mod fill;
mod quant;
mod running;
mod satin;
mod satin_fill;
mod ties;
mod zones;

/// What the machine does at a [`StitchPoint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The needle goes through the fabric.
    Stitch,
    /// The frame moves without stitching.
    Jump,
    /// The thread is cut.
    Trim,
    /// The machine stops; the same thread goes on after the user's action
    /// (appliqué, ADR 0020). The document writes it as a machine stop or as a
    /// colour change to the same thread.
    Stop,
}

/// One machine record: integer tenths of a millimetre, y pointing **down** (as
/// in machine files).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StitchPoint {
    /// Horizontal coordinate, 0.1 mm.
    pub x: i32,
    /// Vertical coordinate, 0.1 mm, growing downwards.
    pub y: i32,
    /// What happens at this point.
    pub kind: Kind,
}

impl StitchPoint {
    /// Quantises a model point (mm, y up) to the machine grid (0.1 mm, y
    /// down), rounding half away from zero. This is the only conversion from
    /// the model to machine units (ADR 0006).
    ///
    /// The generators check that their input is finite; a non-finite or huge
    /// coordinate saturates to the `i32` range.
    #[must_use]
    pub fn from_mm(p: Vec2, kind: Kind) -> Self {
        Self {
            x: (p.x * 10.0).round() as i32,
            y: (-p.y * 10.0).round() as i32,
            kind,
        }
    }

    /// The point back in model units (mm, y up).
    #[must_use]
    pub fn to_mm(self) -> Vec2 {
        Vec2::new(f64::from(self.x) / 10.0, -f64::from(self.y) / 10.0)
    }
}

/// Running stitch parameters. `Default` is fabric profile 0
/// (`spec/stitches/00-comune.md`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunningParams {
    /// Maximum stitch length, mm (2.0).
    pub pitch: f64,
    /// 1 = single run, 3 = triple stitch (forward, back, forward).
    pub passes: u8,
    /// Maximum distance between a curve and its chords, mm (0.1).
    pub curve_tolerance: f64,
    /// Long starting tie seen with pitch 3.0 (sample 19b): three 0.3 mm steps
    /// forward, then back to the entry point, without the entry stitch. Off by
    /// default.
    pub long_tie: bool,
}

impl Default for RunningParams {
    fn default() -> Self {
        Self {
            pitch: 2.0,
            passes: 1,
            curve_tolerance: 0.1,
            long_tie: false,
        }
    }
}

/// Satin column parameters. `Default` is fabric profile 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SatinParams {
    /// Column width, mm, centred on the path (2.0).
    pub width: f64,
    /// Crossings per millimetre along the path (4.5).
    pub density: f64,
    /// Running-stitch underlay before the cover (on).
    pub underlay: bool,
    /// Half stitches near sharp corners (on).
    pub half_stitch: bool,
    /// A cover stitch longer than this, mm, gets a penetration in the middle,
    /// staggered on alternate stitches (ADR 0017, point 6). `None` (default):
    /// no split, the stitches of the P2.
    pub split_mm: Option<f64>,
}

impl Default for SatinParams {
    fn default() -> Self {
        Self {
            width: 2.0,
            density: 4.5,
            underlay: true,
            half_stitch: true,
            split_mm: None,
        }
    }
}

/// Row fill parameters. `Default` is fabric profile 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillParams {
    /// Rows per millimetre (4.5).
    pub density: f64,
    /// Row direction in degrees, user view: 0° horizontal, 90° vertical, 45°
    /// from bottom-left to top-right (45.0).
    pub angle_deg: f64,
    /// Distance between penetrations along a row, mm (4.0).
    pub pitch: f64,
    /// Offset of each row's penetrations, as a fraction of `pitch` (0.30).
    pub frequency: f64,
    /// Pull compensation: each row grows by this much at both ends, mm (0.0).
    pub pull_comp: f64,
    /// Underlay: inset contour plus perpendicular rows (on).
    pub underlay: bool,
    /// Distance between underlay rows, mm (2.0).
    pub underlay_spacing: f64,
    /// Inset of the underlay from the contour, mm (1.0).
    pub underlay_inset: f64,
}

impl Default for FillParams {
    fn default() -> Self {
        Self {
            density: 4.5,
            angle_deg: 45.0,
            pitch: 4.0,
            frequency: 0.30,
            pull_comp: 0.0,
            underlay: true,
            underlay_spacing: 2.0,
            underlay_inset: 1.0,
        }
    }
}

/// Satin of a region with automatic directions, for letters (ADR 0019,
/// point 8). `Default` is fabric profile 0 with long stitches split.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SatinFillParams {
    /// Crossings per millimetre along each zone (4.5).
    pub density: f64,
    /// Running stitch along the middle of each zone before the cover (on).
    pub underlay: bool,
    /// Pull compensation: each crossing grows by this much at both ends, mm
    /// (0.0).
    pub pull_comp: f64,
    /// A crossing longer than this, mm, gets a penetration in the middle,
    /// staggered on alternate crossings, as [`SatinParams::split_mm`]
    /// (`Some(7.0)`).
    pub split_mm: Option<f64>,
    /// Direction of the crossings, degrees counter-clockwise: the zones are
    /// made at this angle, and those wider than tall at 90° more (0.0). The
    /// angle of a letter turned on an arc.
    pub angle_deg: f64,
}

impl Default for SatinFillParams {
    fn default() -> Self {
        Self {
            density: 4.5,
            underlay: true,
            pull_comp: 0.0,
            split_mm: Some(7.0),
            angle_deg: 0.0,
        }
    }
}

/// Blanket stitch («festone») along a path (ADR 0020, point 3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlanketParams {
    /// Length of each tooth, mm, square to the path (3.0).
    pub width: f64,
    /// Distance between teeth along the path, mm (2.5).
    pub spacing: f64,
    /// Maximum distance between a curve and its chords, mm (0.1).
    pub curve_tolerance: f64,
}

impl Default for BlanketParams {
    fn default() -> Self {
        Self {
            width: 3.0,
            spacing: 2.5,
            curve_tolerance: 0.1,
        }
    }
}

/// How the appliqué fabric is cut (ADR 0020, point 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppliqueMethod {
    /// A larger piece is laid on the line and trimmed in the hoop: placement,
    /// stop, tack-down (running stitch, two rounds), stop, border.
    TrimInHoop,
    /// A piece already cut to shape is laid in the line: placement, stop,
    /// tack-down (light zigzag), border.
    PreCut,
}

/// The border that covers the raw edge of the fabric.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AppliqueBorder {
    /// Dense satin centred on the contour, with underlay.
    Satin,
    /// Blanket stitch («festone»): teeth towards the inside of the piece.
    Blanket,
    /// Open zigzag: satin with few crossings, no underlay.
    Zigzag,
}

/// Appliqué parameters (ADR 0020). `Default` matches the mockup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppliqueParams {
    /// How the fabric is cut.
    pub method: AppliqueMethod,
    /// The border.
    pub border: AppliqueBorder,
    /// Width of the border, mm (3.0).
    pub border_width: f64,
    /// Crossings per millimetre of a satin border (4.5); the zigzag border
    /// uses a quarter of it.
    pub density: f64,
    /// Read by the document export, not by the generator: on, each
    /// [`Kind::Stop`] becomes a machine stop; off, a colour change to the same
    /// thread (ADR 0020, point 4). On by default.
    pub auto_stops: bool,
}

impl Default for AppliqueParams {
    fn default() -> Self {
        Self {
            method: AppliqueMethod::TrimInHoop,
            border: AppliqueBorder::Satin,
            border_width: 3.0,
            density: 4.5,
            auto_stops: true,
        }
    }
}

/// Why a generator refused its input.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StitchError {
    /// A parameter is out of range, zero, negative or not finite.
    InvalidParameter {
        /// Field name, as in the parameter struct.
        name: &'static str,
    },
    /// The path has no length, or the region has no area.
    EmptyGeometry,
    /// A coordinate is NaN or infinite.
    NonFinite,
    /// A region's contour is not closed.
    OpenRegion,
    /// The shape is larger than [`MAX_COORDINATE_MM`], or the shape with its
    /// parameters would give more than [`MAX_STITCHES`] stitches, or a stitch
    /// beyond that coordinate.
    TooLarge,
    /// Placeholder of the P8 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl fmt::Display for StitchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidParameter { name } => write!(f, "invalid stitch parameter `{name}`"),
            Self::EmptyGeometry => f.write_str("the shape has no length or no area"),
            Self::NonFinite => f.write_str("the shape has a non-finite coordinate"),
            Self::OpenRegion => f.write_str("the region's contour is not closed"),
            Self::TooLarge => f.write_str("the shape would give too many stitches"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for StitchError {}

/// Running stitch along a path (`spec/stitches/01-filza.md`).
///
/// # Errors
///
/// [`StitchError`] for an empty or non-finite path or an invalid parameter.
pub fn running(path: &Path, params: &RunningParams) -> Result<Vec<StitchPoint>, StitchError> {
    let length = check_path(path)?;
    at_least("pitch", params.pitch, MIN_STEP_MM)?;
    at_least("curve_tolerance", params.curve_tolerance, MIN_TOLERANCE_MM)?;
    let passes = f64::from(params.passes.max(1));
    let vertices = flatten_count(path, params.curve_tolerance * 0.1)? as f64;
    within_budget((length / params.pitch + vertices) * passes)?;
    check_result(running::generate(path, params)?)
}

/// Satin column centred on a path (`spec/stitches/02-satin.md`).
///
/// # Errors
///
/// [`StitchError`] for an empty or non-finite path or an invalid parameter.
pub fn satin_line(path: &Path, params: &SatinParams) -> Result<Vec<StitchPoint>, StitchError> {
    let length = check_path(path)?;
    at_least("width", params.width, MIN_STEP_MM)?;
    at_most("density", params.density, 1.0 / MIN_STEP_MM)?;
    // Cover crossings, plus one underlay run of 2 mm stitches per millimetre
    // of width.
    let vertices = flatten_count(path, 0.05)? as f64;
    let lanes = if params.underlay {
        params.width.ceil().max(1.0)
    } else {
        0.0
    };
    within_budget(
        length * params.density + (params.width + 1.0) * length / 2.0 + vertices * (lanes + 1.0),
    )?;
    check_result(satin::generate(path, params)?)
}

/// Row fill of a region (`spec/stitches/03-riempimento.md`).
///
/// # Errors
///
/// [`StitchError`] for an open, empty, non-finite or concave region, or an
/// invalid parameter.
pub fn fill(region: &Region, params: &FillParams) -> Result<Vec<StitchPoint>, StitchError> {
    check_fill(region, params)?;
    check_result(fill::generate(region, params)?)
}

/// As [`fill`], within `units` of work, with the units it took: see
/// [`applique_within`].
pub fn fill_within(
    region: &Region,
    params: &FillParams,
    units: u64,
) -> (Result<Vec<StitchPoint>, StitchError>, u64) {
    match check_fill(region, params) {
        Ok(()) => counted(units, |budget| {
            fill::generate_within(region, params, None, budget)
        }),
        Err(error) => (Err(error), 0),
    }
}

/// A point of the row grid of [`fill`] on `region`: the row through it is a
/// row of the fill, and its penetrations are on the fill's pattern (ADR 0022,
/// point 4). With it, [`fill_anchored_within`] on `region` gives the stitches
/// of [`fill`]; on a piece of `region`, the rows of the whole.
///
/// # Errors
///
/// As [`fill`].
pub fn fill_row_anchor(region: &Region, params: &FillParams) -> Result<Vec2, StitchError> {
    fill_row_anchor_within(region, params, REGION_WORK).0
}

/// As [`fill_row_anchor`], within `units` of work, with the units it took:
/// see [`applique_within`].
pub fn fill_row_anchor_within(
    region: &Region,
    params: &FillParams,
    units: u64,
) -> (Result<Vec2, StitchError>, u64) {
    match check_fill(region, params) {
        Ok(()) => metered(units, |budget| fill::anchor(region, params, budget)),
        Err(error) => (Err(error), 0),
    }
}

/// As [`fill_within`], with the rows and their penetrations on the grid
/// through `anchor` instead of the grid of `region` itself: the pieces of a
/// cut fill keep the rows of the whole (ADR 0022, point 4).
pub fn fill_anchored_within(
    region: &Region,
    params: &FillParams,
    anchor: Vec2,
    units: u64,
) -> (Result<Vec<StitchPoint>, StitchError>, u64) {
    if let Err(error) = check_fill(region, params) {
        return (Err(error), 0);
    }
    if !anchor.is_finite() {
        return (Err(StitchError::NonFinite), 0);
    }
    counted(units, |budget| {
        fill::generate_within(region, params, Some(anchor), budget)
    })
}

/// Runs `generate` on a budget of `units`, up to [`REGION_WORK`].
fn counted(
    units: u64,
    generate: impl FnOnce(&mut zones::Budget) -> Result<Vec<StitchPoint>, StitchError>,
) -> (Result<Vec<StitchPoint>, StitchError>, u64) {
    metered(units, |budget| generate(budget).and_then(check_result))
}

/// Runs `task` on a budget of `units`, up to [`REGION_WORK`], and returns the
/// units it took.
fn metered<T>(
    units: u64,
    task: impl FnOnce(&mut zones::Budget) -> Result<T, StitchError>,
) -> (Result<T, StitchError>, u64) {
    let units = units.min(REGION_WORK) as usize;
    let mut budget = zones::Budget::new(units);
    let result = task(&mut budget);
    (result, (units - budget.left()) as u64)
}

/// The parameters and the size of a fill.
fn check_fill(region: &Region, params: &FillParams) -> Result<(), StitchError> {
    check_path(&region.outer)?;
    let mut hole_vertices = 0usize;
    for hole in &region.holes {
        check_path(hole)?;
        if !hole.closed {
            return Err(StitchError::OpenRegion);
        }
        hole_vertices = hole_vertices.saturating_add(flatten_count(hole, 0.01)?);
        within_budget(hole_vertices as f64)?;
    }
    at_least("pitch", params.pitch, MIN_STEP_MM)?;
    at_most("density", params.density, 1.0 / MIN_STEP_MM)?;
    at_least("underlay_spacing", params.underlay_spacing, MIN_STEP_MM)?;
    // Any row is at most as long as the diagonal of the bounding box.
    let diagonal = control_points(&region.outer)
        .fold(None, |b: Option<(Vec2, Vec2)>, p| {
            Some(b.map_or((p, p), |(lo, hi)| {
                (
                    Vec2::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Vec2::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            }))
        })
        .map_or(0.0, |(lo, hi)| lo.distance(hi));
    let cover = (diagonal * params.density + 1.0) * (diagonal / params.pitch + 2.0);
    let underlay = (diagonal / params.underlay_spacing + 1.0) * (diagonal / 4.0 + 2.0);
    let vertices = flatten_count(&region.outer, 0.01)? as f64;
    let zone_overhead = (region.holes.len() as f64) * (diagonal * params.density + 1.0) * 2.0;
    within_budget(
        cover + underlay + 4.0 * diagonal + vertices + hole_vertices as f64 + zone_overhead,
    )
}

/// Satin of a region with a direction chosen per zone (ADR 0019, point 8):
/// the letters of a text.
///
/// The zones of the region at [`SatinFillParams::angle_deg`] (at 0°, rows
/// across x); a zone wider than tall is made again at 90° more. In each zone the crossings go from one side to the
/// other, alternately; [`SatinFillParams::split_mm`] splits the long ones.
/// The zones are sewn in a fixed order with the hidden travel of [`fill`]:
/// no jump inside one connected region.
///
/// # Errors
///
/// As [`fill`].
pub fn satin_fill(
    region: &Region,
    params: &SatinFillParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    check_satin_fill(region, params)?;
    check_result(satin_fill::generate(region, params)?)
}

/// As [`satin_fill`], within `units` of work, with the units it took: see
/// [`applique_within`].
pub fn satin_fill_within(
    region: &Region,
    params: &SatinFillParams,
    units: u64,
) -> (Result<Vec<StitchPoint>, StitchError>, u64) {
    match check_satin_fill(region, params) {
        Ok(()) => counted(units, |budget| {
            satin_fill::generate_within(region, params, budget)
        }),
        Err(error) => (Err(error), 0),
    }
}

/// The parameters and the size of a satin of a region.
fn check_satin_fill(region: &Region, params: &SatinFillParams) -> Result<(), StitchError> {
    let (length, vertices) = check_region(region, 0.01)?;
    at_most("density", params.density, 1.0 / MIN_STEP_MM)?;
    if !params.pull_comp.is_finite() || params.pull_comp < 0.0 {
        return Err(StitchError::InvalidParameter { name: "pull_comp" });
    }
    if !params.angle_deg.is_finite() {
        return Err(StitchError::InvalidParameter { name: "angle_deg" });
    }
    if let Some(split) = params.split_mm {
        at_least("split_mm", split, MIN_STEP_MM)?;
    }
    // A row is at most as long as half the outer contour. Each one gives a
    // crossing; the holes add rows along their own height.
    let rows = length * params.density + 1.0;
    let across = length / 2.0 + 2.0 * params.pull_comp;
    let parts = params.split_mm.map_or(1.0, |split| across / split + 1.0);
    let outer_rows = check_path(&region.outer)? / 2.0 * params.density + 1.0;
    within_budget(outer_rows * parts + rows + 2.0 * length + vertices)
}

/// Blanket stitch along a path: running stitch on the path, with a tooth of
/// [`BlanketParams::width`] on the **left** of the direction of travel every
/// [`BlanketParams::spacing`] (y up: the inside of a counter-clockwise ring).
///
/// # Errors
///
/// As [`running`].
pub fn blanket(path: &Path, params: &BlanketParams) -> Result<Vec<StitchPoint>, StitchError> {
    let length = check_path(path)?;
    at_least("width", params.width, MIN_STEP_MM)?;
    at_most("width", params.width, MAX_BORDER_WIDTH_MM)?;
    at_least("spacing", params.spacing, MIN_STEP_MM)?;
    at_least("curve_tolerance", params.curve_tolerance, MIN_TOLERANCE_MM)?;
    let vertices = flatten_count(path, params.curve_tolerance * 0.1)? as f64;
    // Three stitches per tooth, three per vertex with a corner tooth.
    within_budget(3.0 * (length / params.spacing + vertices) + length / 2.5)?;
    check_sideways(blanket::generate(path, params)?)
}

/// The passes of an appliqué on a closed region (ADR 0020, point 3), with a
/// [`Kind::Stop`] where the user acts. Every ring is sewn in each pass
/// (outer first, then holes, in order), each pass starts where the previous
/// one ended, without jumps.
///
/// # Errors
///
/// As [`fill`]; [`StitchError::OpenRegion`] for an open ring.
pub fn applique(region: &Region, params: &AppliqueParams) -> Result<Vec<StitchPoint>, StitchError> {
    applique_within(region, params, REGION_WORK).0
}

/// As [`applique`], with at most `units` of work (up to [`REGION_WORK`],
/// about half a second), and the units it took: they depend on the input
/// only (ADR 0018). An appliqué that stops for lack of units is
/// [`StitchError::TooLarge`] and took them all.
pub fn applique_within(
    region: &Region,
    params: &AppliqueParams,
    units: u64,
) -> (Result<Vec<StitchPoint>, StitchError>, u64) {
    match check_applique(region, params) {
        Ok(()) => counted(units, |budget| {
            applique::generate(region, params, budget).and_then(check_sideways)
        }),
        Err(error) => (Err(error), 0),
    }
}

/// The parameters and the size of an appliqué.
fn check_applique(region: &Region, params: &AppliqueParams) -> Result<(), StitchError> {
    let (length, vertices) = check_region(region, 0.01)?;
    at_least("border_width", params.border_width, MIN_STEP_MM)?;
    at_most("border_width", params.border_width, MAX_BORDER_WIDTH_MM)?;
    at_most("density", params.density, 1.0 / MIN_STEP_MM)?;
    // Placement and two rounds of tack-down, then the border: crossings and
    // underlay runs of a satin, or three stitches per tooth.
    let lines = 3.0 * (length / 2.0 + vertices);
    let border = match applique::border_satin(params) {
        Some(satin) => {
            let lanes = if satin.underlay {
                satin.width.ceil()
            } else {
                0.0
            };
            length * satin.density + lanes * (length / 2.0 + vertices)
        }
        None => 3.0 * (length / 2.5 + vertices),
    };
    within_budget(lines + border)
}

/// Checks every contour of a region and returns an upper bound of their
/// length and of their vertices once flattened within `tolerance`.
fn check_region(region: &Region, tolerance: f64) -> Result<(f64, f64), StitchError> {
    let (mut length, mut vertices) = (0.0, 0.0);
    for path in std::iter::once(&region.outer).chain(&region.holes) {
        length += check_path(path)?;
        if !path.closed {
            return Err(StitchError::OpenRegion);
        }
        vertices += flatten_count(path, tolerance)? as f64;
        within_budget(vertices)?;
    }
    Ok((length, vertices))
}

fn check_result(points: Vec<StitchPoint>) -> Result<Vec<StitchPoint>, StitchError> {
    if points.len() > MAX_STITCHES as usize {
        Err(StitchError::TooLarge)
    } else {
        Ok(points)
    }
}

/// As [`check_result`], for stitches that leave the path sideways: none is
/// beyond [`MAX_COORDINATE_MM`].
fn check_sideways(points: Vec<StitchPoint>) -> Result<Vec<StitchPoint>, StitchError> {
    let limit = StitchPoint::from_mm(Vec2::new(MAX_COORDINATE_MM, 0.0), Kind::Stitch).x;
    if points
        .iter()
        .any(|p| !(-limit..=limit).contains(&p.x) || !(-limit..=limit).contains(&p.y))
    {
        return Err(StitchError::TooLarge);
    }
    check_result(points)
}

// Count the same subdivisions as the geometry flattener without allocating vertices.
fn flatten_count(path: &Path, tolerance: f64) -> Result<usize, StitchError> {
    fn distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
        let d = b - a;
        let l = d.length_squared();
        if l == 0.0 {
            p.distance(a)
        } else {
            p.distance(a + d * ((p - a).dot(d) / l).clamp(0.0, 1.0))
        }
    }
    fn count(
        a: Vec2,
        b: Vec2,
        c: Vec2,
        d: Vec2,
        tolerance: f64,
        depth: u8,
        total: &mut usize,
    ) -> Result<(), StitchError> {
        if depth >= 32 || (distance(b, a, d) <= tolerance && distance(c, a, d) <= tolerance) {
            *total += 1;
            return if *total > MAX_STITCHES as usize {
                Err(StitchError::TooLarge)
            } else {
                Ok(())
            };
        }
        let ab = a.lerp(b, 0.5);
        let bc = b.lerp(c, 0.5);
        let cd = c.lerp(d, 0.5);
        let abc = ab.lerp(bc, 0.5);
        let bcd = bc.lerp(cd, 0.5);
        let mid = abc.lerp(bcd, 0.5);
        count(a, ab, abc, mid, tolerance, depth + 1, total)?;
        count(mid, bcd, cd, d, tolerance, depth + 1, total)
    }
    let mut total = 1usize;
    let mut a = path.start;
    for seg in &path.segs {
        match *seg {
            Seg::Line(_) => {
                total += 1;
                if total > MAX_STITCHES as usize {
                    return Err(StitchError::TooLarge);
                }
            }
            Seg::Cubic(b, c, d) => count(a, b, c, d, tolerance, 0, &mut total)?,
        }
        a = seg.end();
    }
    if path.closed && a != path.start {
        total += 1;
    }
    Ok(total)
}

/// Every point of a path, control points included.
fn control_points(path: &Path) -> impl Iterator<Item = Vec2> + '_ {
    std::iter::once(path.start).chain(path.segs.iter().flat_map(|s| match *s {
        Seg::Line(end) => [end, end, end],
        Seg::Cubic(c1, c2, end) => [c1, c2, end],
    }))
}

/// Checks the coordinates and returns the length of the control polygon,
/// closing segment included: an upper bound of the path length.
fn check_path(path: &Path) -> Result<f64, StitchError> {
    if !path.is_finite() {
        return Err(StitchError::NonFinite);
    }
    if control_points(path).any(|p| p.x.abs() > MAX_COORDINATE_MM || p.y.abs() > MAX_COORDINATE_MM)
    {
        return Err(StitchError::TooLarge);
    }
    let mut length = 0.0;
    let mut previous = path.start;
    for p in control_points(path).skip(1) {
        length += previous.distance(p);
        previous = p;
    }
    if path.closed {
        length += previous.distance(path.start);
    }
    Ok(length)
}

/// `value ≥ min`, and finite.
fn at_least(name: &'static str, value: f64, min: f64) -> Result<(), StitchError> {
    if value.is_finite() && value >= min {
        Ok(())
    } else {
        Err(StitchError::InvalidParameter { name })
    }
}

/// `0 < value ≤ max`, and finite.
fn at_most(name: &'static str, value: f64, max: f64) -> Result<(), StitchError> {
    if value.is_finite() && value > 0.0 && value <= max {
        Ok(())
    } else {
        Err(StitchError::InvalidParameter { name })
    }
}

/// The estimated stitch count stays within [`MAX_STITCHES`].
fn within_budget(estimate: f64) -> Result<(), StitchError> {
    if estimate <= f64::from(MAX_STITCHES) {
        Ok(())
    } else {
        Err(StitchError::TooLarge)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FillParams, Kind, MAX_COORDINATE_MM, Path, Region, RunningParams, SatinParams, StitchError,
        StitchPoint, Vec2, fill, running, satin_line,
    };

    fn rect(w: f64, h: f64) -> Path {
        Path::rect(Vec2::ZERO, Vec2::new(w, h))
    }

    #[test]
    fn steps_below_the_machine_resolution_are_refused() {
        let tiny = RunningParams {
            pitch: 1e-9,
            ..RunningParams::default()
        };
        assert_eq!(
            running(&rect(30.0, 20.0), &tiny),
            Err(StitchError::InvalidParameter { name: "pitch" })
        );
        let dense = SatinParams {
            density: 1e9,
            ..SatinParams::default()
        };
        assert_eq!(
            satin_line(&rect(30.0, 20.0), &dense),
            Err(StitchError::InvalidParameter { name: "density" })
        );
        let region = Region::new(rect(30.0, 20.0));
        let fine = FillParams {
            pitch: 0.01,
            ..FillParams::default()
        };
        assert_eq!(
            fill(&region, &fine),
            Err(StitchError::InvalidParameter { name: "pitch" })
        );
        let tolerance = RunningParams {
            curve_tolerance: 1e-300,
            ..RunningParams::default()
        };
        assert_eq!(
            running(&rect(30.0, 20.0), &tolerance),
            Err(StitchError::InvalidParameter {
                name: "curve_tolerance"
            })
        );
    }

    #[test]
    fn many_fine_cubics_are_rejected_before_stitch_generation() {
        let path = Path {
            start: Vec2::ZERO,
            segs: vec![
                super::Seg::Cubic(Vec2::new(0.0, 0.1), Vec2::new(0.1, 0.1), Vec2::ZERO);
                100_000
            ],
            closed: false,
        };
        let params = RunningParams {
            curve_tolerance: 0.01,
            ..RunningParams::default()
        };
        assert_eq!(super::running(&path, &params), Err(StitchError::TooLarge));
    }

    #[test]
    fn huge_shapes_are_refused_before_generating() {
        let far = rect(MAX_COORDINATE_MM + 1.0, 10.0);
        assert_eq!(
            running(&far, &RunningParams::default()),
            Err(StitchError::TooLarge)
        );
        // 1.5 m × 1.5 m at the finest settings: about 500 million stitches.
        let region = Region::new(rect(1_500.0, 1_500.0));
        let finest = FillParams {
            density: 10.0,
            pitch: 0.1,
            ..FillParams::default()
        };
        assert_eq!(fill(&region, &finest), Err(StitchError::TooLarge));
        let nan = rect(f64::NAN, 1.0);
        assert_eq!(
            satin_line(&nan, &SatinParams::default()),
            Err(StitchError::NonFinite)
        );
    }

    #[test]
    fn quantisation_flips_y_and_rounds_half_away_from_zero() {
        let p = StitchPoint::from_mm(Vec2::new(1.25, 2.0), Kind::Stitch);
        assert_eq!((p.x, p.y), (13, -20));
        let p = StitchPoint::from_mm(Vec2::new(-1.25, -0.04), Kind::Jump);
        assert_eq!((p.x, p.y, p.kind), (-13, 0, Kind::Jump));
    }

    #[test]
    fn quantisation_is_idempotent() {
        for x in -500..500 {
            let p = StitchPoint {
                x,
                y: 3 * x - 7,
                kind: Kind::Stitch,
            };
            assert_eq!(StitchPoint::from_mm(p.to_mm(), Kind::Stitch), p);
        }
    }
}
