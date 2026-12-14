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

pub use ricuci_geom::{Path, Region, Seg, Vec2};

mod fill;
mod quant;
mod running;
mod satin;
mod ties;

/// What the machine does at a [`StitchPoint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The needle goes through the fabric.
    Stitch,
    /// The frame moves without stitching.
    Jump,
    /// The thread is cut.
    Trim,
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
}

impl Default for SatinParams {
    fn default() -> Self {
        Self {
            width: 2.0,
            density: 4.5,
            underlay: true,
            half_stitch: true,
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
    /// A fill row crosses the contour more than twice. Concave regions are
    /// split into zones in a later release (P6).
    ConcaveRegion,
}

impl fmt::Display for StitchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidParameter { name } => write!(f, "invalid stitch parameter `{name}`"),
            Self::EmptyGeometry => f.write_str("the shape has no length or no area"),
            Self::NonFinite => f.write_str("the shape has a non-finite coordinate"),
            Self::OpenRegion => f.write_str("the region's contour is not closed"),
            Self::ConcaveRegion => f.write_str("concave regions are not supported yet"),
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
    running::generate(path, params)
}

/// Satin column centred on a path (`spec/stitches/02-satin.md`).
///
/// # Errors
///
/// [`StitchError`] for an empty or non-finite path or an invalid parameter.
pub fn satin_line(path: &Path, params: &SatinParams) -> Result<Vec<StitchPoint>, StitchError> {
    satin::generate(path, params)
}

/// Row fill of a region (`spec/stitches/03-riempimento.md`).
///
/// # Errors
///
/// [`StitchError`] for an open, empty, non-finite or concave region, or an
/// invalid parameter.
pub fn fill(region: &Region, params: &FillParams) -> Result<Vec<StitchPoint>, StitchError> {
    fill::generate(region, params)
}

#[cfg(test)]
mod tests {
    use super::{Kind, StitchPoint, Vec2};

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
