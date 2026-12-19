// SPDX-License-Identifier: AGPL-3.0-or-later

//! Offsets of areas and strokes of paths (ADR 0016, point 5).
//!
//! # Contract
//!
//! - Same grid, limits and canonical output as the boolean operations
//!   ([`crate::boolean`]).
//! - Every edge gets a band of `|delta|` on both sides, every vertex a mitre
//!   join on the outer side of the turn; a mitre longer than
//!   `miter_limit × |delta|` is cut (bevel). The inner side of the turn gets
//!   the bevel triangle: the bands overlap there. No trigonometry
//!   (ADR 0010). Growing is the union with the bands, shrinking the
//!   difference.
//! - A shrink that makes a piece vanish removes it; a shrink can split a
//!   piece in two. A grow can merge pieces and close holes.
//! - `delta == 0` returns the area made canonical.
//! - `stroke` is the band alone along a polyline, square at open ends: the
//!   cover of a satin column.
//! - **Budget**: `offset_within` and `stroke_within` charge every step (the
//!   canonical area, the bands, the final union or difference) and the
//!   vertices of the bands to one [`Work`]; `offset` and `stroke` give them a
//!   new budget of [`Work::DEFAULT_UNITS`], one for all the steps. Invalid
//!   parameters and input are refused before any unit is spent; the bands
//!   can still exceed [`MAX_BOOLEAN_VERTICES`] after the first step.

use crate::Vec2;
use crate::boolean::{
    Area, BooleanError, FillRule, MAX_BOOLEAN_COORDINATE_MM, MAX_BOOLEAN_VERTICES, Ring, Work,
};

/// Units for one vertex of a band ring, for its memory (16 bytes, kept until
/// the bands are united): the boolean operation charges its own work.
const BAND_VERTEX_MEMORY: u64 = 4;

fn valid_point(point: Vec2) -> bool {
    point.x.is_finite()
        && point.y.is_finite()
        && point.x.abs() <= MAX_BOOLEAN_COORDINATE_MM
        && point.y.abs() <= MAX_BOOLEAN_COORDINATE_MM
}

fn push_ring(rings: &mut Vec<Ring>, mut ring: Ring) -> Result<(), BooleanError> {
    if ring.iter().any(|&p| !valid_point(p)) {
        return Err(BooleanError::OutOfRange);
    }
    let area: f64 = (0..ring.len())
        .map(|i| ring[i].cross(ring[(i + 1) % ring.len()]))
        .sum();
    if area < 0.0 {
        ring.reverse();
    }
    if area != 0.0 {
        rings.push(ring);
    }
    Ok(())
}

fn band_rings(
    points: &[Vec2],
    closed: bool,
    width: f64,
    limit: f64,
) -> Result<Vec<Ring>, BooleanError> {
    if points.len() > MAX_BOOLEAN_VERTICES {
        return Err(BooleanError::TooManyVertices);
    }
    if points.iter().any(|&p| !valid_point(p)) {
        return Err(BooleanError::OutOfRange);
    }
    let mut points = points.to_vec();
    points.dedup();
    if closed && points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    if points.len() < 2 {
        return Ok(Vec::new());
    }
    let count = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    let mut directions = Vec::with_capacity(count);
    let mut rings = Vec::new();
    for i in 0..count {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let Some(direction) = (b - a).normalized() else {
            continue;
        };
        let normal = Vec2::new(-direction.y, direction.x) * width;
        // The ends of the band are vertices too: the joins start there, and
        // their sides then match the ends of the band on the grid exactly.
        push_ring(
            &mut rings,
            vec![a + normal, a, a - normal, b - normal, b, b + normal],
        )?;
        directions.push(direction);
    }
    if directions.len() != count {
        return Ok(rings);
    }
    let first = usize::from(!closed);
    let end = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    for i in first..end {
        let previous = directions[(i + count - 1) % count];
        let next = directions[i % count];
        let denominator = previous.cross(next);
        if denominator == 0.0 {
            continue;
        }
        for side in [-1.0, 1.0] {
            let n1 = Vec2::new(-previous.y, previous.x) * (width * side);
            let n2 = Vec2::new(-next.y, next.x) * (width * side);
            let p = points[i];
            // On the inner side of the turn the two bands overlap: a mitre
            // point there would lie on both inner edges, and its rounding to
            // the grid would leave a sliver between them. The triangle
            // covers what short bands leave open.
            let inner = side * denominator > 0.0;
            let offset = n1 + previous * ((n2 - n1).cross(next) / denominator);
            if !inner && offset.length_squared() <= (limit * width) * (limit * width) {
                push_ring(&mut rings, vec![p, p + n1, p + offset, p + n2])?;
            } else {
                push_ring(&mut rings, vec![p, p + n1, p + n2])?;
            }
        }
    }
    Ok(rings)
}

/// Grow or shrink an area using mitred boundary bands.
///
/// # Errors
/// Returns a boolean input or parameter limit error.
pub fn offset(area: &Area, delta: f64, miter_limit: f64) -> Result<Area, BooleanError> {
    offset_within(
        area,
        delta,
        miter_limit,
        &mut Work::new(Work::DEFAULT_UNITS),
    )
}

/// As [`offset`], charging `work` for every step.
///
/// # Errors
/// As [`offset`]; [`BooleanError::TooComplex`] when `work` runs out, and then
/// it stays spent.
pub fn offset_within(
    area: &Area,
    delta: f64,
    miter_limit: f64,
    work: &mut Work,
) -> Result<Area, BooleanError> {
    if !delta.is_finite()
        || !miter_limit.is_finite()
        || miter_limit < 1.0
        || delta.abs() > MAX_BOOLEAN_COORDINATE_MM
    {
        return Err(BooleanError::OutOfRange);
    }
    let count = area
        .rings()
        .try_fold(0_usize, |n, ring| n.checked_add(ring.len()))
        .ok_or(BooleanError::TooManyVertices)?;
    if count > MAX_BOOLEAN_VERTICES {
        return Err(BooleanError::TooManyVertices);
    }
    if area.rings().flatten().any(|&point| !valid_point(point)) {
        return Err(BooleanError::OutOfRange);
    }
    let original = Area::from_rings_within(
        &area.rings().cloned().collect::<Vec<_>>(),
        FillRule::NonZero,
        work,
    )?;
    if delta == 0.0 || original.is_empty() {
        return Ok(original);
    }
    let mut bands = Vec::new();
    for ring in original.rings() {
        let rings = band_rings(ring, true, delta.abs(), miter_limit)?;
        work.spend_each(rings.iter().map(Vec::len).sum(), BAND_VERTEX_MEMORY)?;
        bands.extend(rings);
    }
    let band = Area::from_rings_within(&bands, FillRule::NonZero, work)?;
    drop(bands);
    if delta > 0.0 {
        original.union_within(&band, work)
    } else {
        original.difference_within(&band, work)
    }
}

/// Area of a mitred band, cut at the ends of an open path.
///
/// # Errors
/// Returns a boolean input or parameter limit error.
pub fn stroke(points: &[Vec2], closed: bool, half_width: f64) -> Result<Area, BooleanError> {
    stroke_within(
        points,
        closed,
        half_width,
        &mut Work::new(Work::DEFAULT_UNITS),
    )
}

/// As [`stroke`], charging `work`.
///
/// # Errors
/// As [`stroke`]; [`BooleanError::TooComplex`] when `work` runs out, and then
/// it stays spent.
pub fn stroke_within(
    points: &[Vec2],
    closed: bool,
    half_width: f64,
    work: &mut Work,
) -> Result<Area, BooleanError> {
    if !half_width.is_finite() || half_width <= 0.0 || half_width > MAX_BOOLEAN_COORDINATE_MM {
        return Err(BooleanError::OutOfRange);
    }
    let bands = band_rings(points, closed, half_width, 2.0)?;
    work.spend_each(bands.iter().map(Vec::len).sum(), BAND_VERTEX_MEMORY)?;
    Area::from_rings_within(&bands, FillRule::NonZero, work)
}
