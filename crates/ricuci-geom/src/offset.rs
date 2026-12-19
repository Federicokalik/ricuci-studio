// SPDX-License-Identifier: AGPL-3.0-or-later

//! Offsets of areas and strokes of paths (ADR 0016, point 5).
//!
//! # Contract
//!
//! - Same grid, limits and canonical output as the boolean operations
//!   ([`crate::boolean`]).
//! - Joins are mitres; a mitre longer than `miter_limit × |delta|` is cut
//!   square at that length (bevel). No trigonometry (ADR 0010).
//! - A shrink that makes a piece vanish removes it; a shrink can split a
//!   piece in two. A grow can merge pieces and close holes.
//! - `delta == 0` returns the area made canonical.

use crate::Vec2;
use crate::boolean::{Area, BooleanError};

/// `area` grown by `delta` mm (`delta > 0`) or shrunk by `−delta` mm
/// (`delta < 0`), with mitre joins limited to `miter_limit × |delta|`.
///
/// # Errors
///
/// [`BooleanError::OutOfRange`] for a non-finite `delta`, a `miter_limit`
/// below 1 or a result beyond the coordinate limit;
/// [`BooleanError::TooManyVertices`].
pub fn offset(area: &Area, delta: f64, miter_limit: f64) -> Result<Area, BooleanError> {
    let _ = (area, delta, miter_limit);
    Err(BooleanError::NotImplemented)
}

/// The area covered by a band of `half_width` mm on each side of the
/// polyline `points` (closed when `closed`): the cover of a satin column.
/// Joins as in [`offset`] with a mitre limit of 2; open ends are square,
/// cut at the end points.
///
/// # Errors
///
/// [`BooleanError::OutOfRange`] for a `half_width` that is not finite and
/// greater than zero, or for coordinates beyond the limit;
/// [`BooleanError::TooManyVertices`].
pub fn stroke(points: &[Vec2], closed: bool, half_width: f64) -> Result<Area, BooleanError> {
    let _ = (points, closed, half_width);
    Err(BooleanError::NotImplemented)
}
