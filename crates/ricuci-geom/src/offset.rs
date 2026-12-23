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
//! - **Shrink in parts**: only the inner halves of the bands can change the
//!   result, unless the outer half of an edge reaches the area again across
//!   a gap. A shrink leaves the outer halves out, checks that each of them
//!   stays clear of the result, and takes the ones that do not in again
//!   ([`shrink`]). The result is that of all the bands, bit for bit.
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
    Area, BooleanError, Clearance, FillRule, GRID_MM, MAX_BOOLEAN_COORDINATE_MM,
    MAX_BOOLEAN_VERTICES, Ring, Work,
};

/// Units for one vertex of a band ring, for its memory (16 bytes, kept until
/// the bands are united): the boolean operation charges its own work.
const BAND_VERTEX_MEMORY: u64 = 4;

/// Units for one ring of the parts of a shrink, for its memory (up to about
/// 120 bytes, kept until the shrink ends).
const PART_VERTEX_MEMORY: u64 = 32;

fn valid_point(point: Vec2) -> bool {
    point.x.is_finite()
        && point.y.is_finite()
        && point.x.abs() <= MAX_BOOLEAN_COORDINATE_MM
        && point.y.abs() <= MAX_BOOLEAN_COORDINATE_MM
}

/// `ring` counter-clockwise; `None` when it has no area.
fn oriented(mut ring: Ring) -> Result<Option<Ring>, BooleanError> {
    if ring.iter().any(|&p| !valid_point(p)) {
        return Err(BooleanError::OutOfRange);
    }
    let area: f64 = (0..ring.len())
        .map(|i| ring[i].cross(ring[(i + 1) % ring.len()]))
        .sum();
    if area < 0.0 {
        ring.reverse();
    }
    Ok((area != 0.0).then_some(ring))
}

/// The join at `p` between two edges with the given directions, on the left
/// (`side` 1) or on the right (`side` −1); `None` without a turn.
fn join(
    p: Vec2,
    previous: Vec2,
    next: Vec2,
    side: f64,
    width: f64,
    limit: f64,
) -> Result<Option<Ring>, BooleanError> {
    let denominator = previous.cross(next);
    if denominator == 0.0 {
        return Ok(None);
    }
    let n1 = Vec2::new(-previous.y, previous.x) * (width * side);
    let n2 = Vec2::new(-next.y, next.x) * (width * side);
    // On the inner side of the turn the two bands overlap: a mitre
    // point there would lie on both inner edges, and its rounding to
    // the grid would leave a sliver between them. The triangle
    // covers what short bands leave open.
    let inner = side * denominator > 0.0;
    let offset = n1 + previous * ((n2 - n1).cross(next) / denominator);
    if !inner && offset.length_squared() <= (limit * width) * (limit * width) {
        oriented(vec![p, p + n1, p + offset, p + n2])
    } else {
        oriented(vec![p, p + n1, p + n2])
    }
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
        rings.extend(oriented(vec![
            a + normal,
            a,
            a - normal,
            b - normal,
            b,
            b + normal,
        ])?);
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
        for side in [-1.0, 1.0] {
            rings.extend(join(points[i], previous, next, side, width, limit)?);
        }
    }
    Ok(rings)
}

/// Narrowest band shrunk in parts, mm: 64 grid cells, well above the
/// clearance of the check.
const PARTS_MIN_WIDTH: f64 = 64.0 * GRID_MM;

/// Rounds of [`shrink`] before it takes every part.
const PARTS_ROUNDS: usize = 3;

/// The band of an edge or the join of a vertex on the outer side.
struct Part {
    /// What the shrink uses without the outer half: the inner half of an
    /// edge, nothing for a join.
    inner: Option<Ring>,
    /// What it leaves out then: convex, with the edge itself.
    outer: Ring,
    /// The whole part.
    whole: Ring,
    /// A segment of the outer half, from near its edge or vertex outwards.
    probe: [Vec2; 2],
    /// The whole part is in.
    taken: bool,
}

/// The parts of the bands along the canonical `ring`, whose area is on its
/// left, and its inner joins, which are always in; `None` when an edge has no
/// direction.
fn shrink_parts(
    ring: &Ring,
    width: f64,
    limit: f64,
    parts: &mut Vec<Part>,
    joins: &mut Vec<Ring>,
) -> Result<Option<()>, BooleanError> {
    let count = ring.len();
    let mut directions = Vec::with_capacity(count);
    for i in 0..count {
        let (a, b) = (ring[i], ring[(i + 1) % count]);
        let Some(direction) = (b - a).normalized() else {
            return Ok(None);
        };
        directions.push(direction);
        let normal = Vec2::new(-direction.y, direction.x) * width;
        let whole = oriented(vec![a + normal, a, a - normal, b - normal, b, b + normal])?;
        let inner = oriented(vec![a + normal, a, b, b + normal])?;
        let outer = oriented(vec![a, a - normal, b - normal, b])?;
        let (Some(whole), Some(inner), Some(outer)) = (whole, inner, outer) else {
            return Ok(None);
        };
        parts.push(Part {
            inner: Some(inner),
            outer,
            whole,
            probe: [0.25, 1.0].map(|t| (a + b) * 0.5 - normal * t),
            taken: false,
        });
    }
    for i in 0..count {
        let (previous, next) = (directions[(i + count - 1) % count], directions[i]);
        let outward =
            (Vec2::new(previous.y, -previous.x) + Vec2::new(next.y, -next.x)) * (width * 0.5);
        joins.extend(join(ring[i], previous, next, 1.0, width, limit)?);
        if let Some(outer) = join(ring[i], previous, next, -1.0, width, limit)? {
            parts.push(Part {
                inner: None,
                whole: outer.clone(),
                probe: [0.25, 1.0].map(|t| ring[i] + outward * t),
                outer,
                taken: false,
            });
        }
    }
    Ok(Some(()))
}

/// The canonical `area` minus its bands, without the outer halves that
/// cannot change the result; `None` when the bands are needed whole.
///
/// The shape of the result depends on the edges near it only: those on its
/// boundary, and those whose ends and crossings are hot pixels of the snap
/// rounding there. What is left out (with the edge that closes the inner
/// half instead) stays clear of the result by more than the snap rounding
/// moves, so putting it in would change nothing. A part that is not clear
/// goes in, and the result, now smaller, is checked again.
fn shrink(
    area: &Area,
    width: f64,
    limit: f64,
    work: &mut Work,
) -> Result<Option<Area>, BooleanError> {
    if width < PARTS_MIN_WIDTH {
        return Ok(None);
    }
    let (mut parts, mut joins) = (Vec::new(), Vec::new());
    for ring in area.rings() {
        work.spend_each(ring.len(), 4 * PART_VERTEX_MEMORY)?;
        if shrink_parts(ring, width, limit, &mut parts, &mut joins)?.is_none() {
            return Ok(None);
        }
    }
    // A guess that saves a round, whatever it says: a part whose outer half
    // meets the boundary again, away from its own edge, reaches the area
    // across a gap and will not be clear of the result.
    let boundary = Clearance::new(area, work)?;
    let mut guessed = 0_usize;
    for part in &mut parts {
        part.taken = boundary.is_near(&part.probe, work)?;
        guessed += usize::from(part.taken);
    }
    drop(boundary);
    if 4 * guessed > parts.len() {
        return Ok(None);
    }
    for _ in 0..PARTS_ROUNDS {
        let before = work.left();
        let mut bands = joins.clone();
        bands.extend(parts.iter().filter_map(|part| {
            if part.taken {
                Some(part.whole.clone())
            } else {
                part.inner.clone()
            }
        }));
        work.spend_each(bands.iter().map(Vec::len).sum(), BAND_VERTEX_MEMORY)?;
        if bands.iter().map(Vec::len).sum::<usize>() > MAX_BOOLEAN_VERTICES {
            return Ok(None);
        }
        let band = Area::from_rings_within(&bands, FillRule::NonZero, work)?;
        drop(bands);
        let result = area.difference_within(&band, work)?;
        let clearance = Clearance::new(&result, work)?;
        let (mut near, mut out) = (0_usize, 0_usize);
        for part in parts.iter_mut().filter(|part| !part.taken) {
            out += 1;
            if clearance.is_near(&part.outer, work)? {
                part.taken = true;
                near += 1;
            }
        }
        if near == 0 {
            return Ok(Some(result));
        }
        if 2 * near > out {
            break;
        }
        // Another round costs about as much, and all the bands cost more:
        // stop here when half of it does not fit.
        if work.left() < (before - work.left()) / 2 {
            work.spend_each(usize::MAX, u64::MAX)?;
        }
    }
    Ok(None)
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
    if delta < 0.0
        && let Some(shrunk) = shrink(&original, -delta, miter_limit, work)?
    {
        return Ok(shrunk);
    }
    offset_whole(&original, delta, miter_limit, work)
}

/// The canonical area `original` grown or shrunk with all its bands.
fn offset_whole(
    original: &Area,
    delta: f64,
    miter_limit: f64,
    work: &mut Work,
) -> Result<Area, BooleanError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sin_cos_deg;

    /// Deterministic pseudo-random numbers in 0..1 (test only).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f64 / (1_u64 << 24) as f64
        }
    }

    /// A ring around `center` with radii between `low` and `high`.
    fn blob(rng: &mut Lcg, center: Vec2, nodes: usize, low: f64, high: f64) -> Ring {
        (0..nodes)
            .map(|i| {
                let (sin, cos) = sin_cos_deg(360.0 * i as f64 / nodes as f64);
                center + Vec2::new(cos, sin) * (low + (high - low) * rng.next())
            })
            .collect()
    }

    fn unlimited() -> Work {
        Work::new(u64::MAX)
    }

    /// The shrink in parts gives the bits of the shrink with every band, on
    /// smooth, rough and spiky shapes, with holes, gaps and thin necks.
    #[test]
    fn a_shrink_in_parts_is_the_whole_shrink() {
        let mut rng = Lcg(0x9e);
        let (mut in_parts, mut whole_units, mut parts_units) = (0, 0, 0);
        let cases = if cfg!(debug_assertions) { 240 } else { 6_000 };
        for case in 0..cases {
            let nodes = 3 + (rng.next() * 90.0) as usize;
            let low = [9.9, 9.0, 5.0, 1.0, 10.0, 7.0][case % 6];
            let mut rings = vec![blob(&mut rng, Vec2::ZERO, nodes, low, 10.0)];
            if case % 3 == 1 {
                let at = Vec2::new(rng.next() * 6.0 - 3.0, rng.next() * 6.0 - 3.0);
                rings.push(blob(&mut rng, at, 12, 1.0, 3.0));
            }
            if case % 4 == 2 {
                let at = Vec2::new(rng.next() * 30.0 - 15.0, rng.next() * 8.0);
                rings.push(blob(&mut rng, at, 30, 6.0, 7.0));
            }
            let area = Area::from_rings(&rings, FillRule::EvenOdd).unwrap();
            let width = [0.4, 0.4, 0.1, 1.5][case % 4] * (0.5 + rng.next());
            let (mut a, mut b) = (unlimited(), unlimited());
            let whole = offset_whole(&area, -width, 2.0, &mut a).unwrap();
            if let Some(parts) = shrink(&area, width, 2.0, &mut b).unwrap() {
                assert_eq!(parts, whole, "case {case}, width {width}");
                in_parts += 1;
                whole_units += a.spent();
                parts_units += b.spent();
            }
        }
        eprintln!("{in_parts} of {cases} in parts: {parts_units} of {whole_units} units");
        assert!(2 * in_parts > cases);
        assert!(parts_units < whole_units);
    }
}
