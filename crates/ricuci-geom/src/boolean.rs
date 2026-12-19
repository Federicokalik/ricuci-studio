// SPDX-License-Identifier: AGPL-3.0-or-later

//! Boolean operations on areas (ADR 0016).
//!
//! # Contract
//!
//! - **Integer grid.** Every input coordinate is rounded to a multiple of
//!   [`GRID_MM`] (`(x / GRID_MM).round()`, exact for a power of two) before
//!   any computation. Orientation tests and intersections use `i64` and
//!   `i128`: no rounding error decides a comparison. Intersection points are
//!   rounded back to the grid (snap rounding).
//! - **Input**: rings of any orientation, possibly self-intersecting, with
//!   repeated or collinear vertices. A ring with fewer than three distinct
//!   grid points, or with zero area, contributes nothing.
//! - **Output is canonical**: outer rings counter-clockwise, holes clockwise
//!   (y up); each ring starts at its lowest vertex, the leftmost among the
//!   lowest; no repeated first point, no two consecutive equal vertices, no
//!   three consecutive collinear vertices; holes ordered by their first
//!   vertex (y, then x), pieces by the first vertex of their outer ring. The
//!   same input gives the same output, bit for bit, on every platform.
//! - **Edge cases** (tests in `tests/boolean.rs`):
//!   - two shapes touching at one point stay two pieces;
//!   - shapes sharing an edge merge into one piece, without a seam;
//!   - identical shapes: union and intersection equal the shape, difference
//!     is empty;
//!   - nested shapes, a hole inside a hole (an island), disjoint shapes,
//!     overlapping collinear edges, self-intersecting rings (non-zero rule),
//!     zero-area rings.
//! - **Limits** (untrusted input from `.ric` files): at most
//!   [`MAX_BOOLEAN_VERTICES`] vertices in one operation and every coordinate
//!   finite within [`MAX_BOOLEAN_COORDINATE_MM`]; otherwise a
//!   [`BooleanError`]. Time O((n + k) log n) with k intersections.
//! - Only IEEE-exact arithmetic (ADR 0010): no `sin`, `cos`, `atan2`, …

use std::fmt;

use crate::{Path, Region, Vec2, flatten};

/// Size of the grid cell of boolean operations, mm: 1/1024 mm.
pub const GRID_MM: f64 = 1.0 / 1024.0;

/// Most vertices of one boolean operation, every input ring together.
pub const MAX_BOOLEAN_VERTICES: usize = 200_000;

/// Largest absolute coordinate accepted by boolean operations, mm. Twice
/// the model limit (2000 mm), so that offsets and strokes near the edge of
/// the model still fit; 4096 mm is 2²² grid cells.
pub const MAX_BOOLEAN_COORDINATE_MM: f64 = 4096.0;

/// A closed ring of vertices, without repeating the first one at the end.
pub type Ring = Vec<Vec2>;

/// One connected piece of an [`Area`]: an outer ring and the holes inside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    /// Outer ring, counter-clockwise in a canonical area.
    pub outer: Ring,
    /// Holes, clockwise in a canonical area, disjoint, inside `outer`.
    pub holes: Vec<Ring>,
}

/// A planar area: zero or more disjoint pieces. Areas built by the
/// operations of this module are canonical (see the module contract).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Area {
    /// The pieces, in canonical order.
    pub pieces: Vec<Piece>,
}

/// How self-intersecting or overlapping input rings define an area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FillRule {
    /// Inside where the winding number is not zero: overlapping rings with the
    /// same orientation add up.
    NonZero,
    /// Inside where the winding number is odd: a ring inside another is a
    /// hole.
    EvenOdd,
}

/// Why a boolean operation refused its input.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BooleanError {
    /// More than [`MAX_BOOLEAN_VERTICES`] vertices.
    TooManyVertices,
    /// A coordinate or a parameter is NaN, infinite or beyond
    /// [`MAX_BOOLEAN_COORDINATE_MM`].
    OutOfRange,
    /// Not written yet (P6 contract skeleton, removed with slice G).
    NotImplemented,
}

impl fmt::Display for BooleanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyVertices => f.write_str("too many vertices for a boolean operation"),
            Self::OutOfRange => f.write_str("a coordinate or a parameter is out of range"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for BooleanError {}

/// A point on the fixed integer grid. Ordering is by x, then y, for the sweep.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct GridPoint {
    x: i64,
    y: i64,
}

/// A segment ordered for the sweep, with the original traversal direction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GridSegment {
    start: GridPoint,
    end: GridPoint,
    forward: bool,
    group: u8,
}

fn grid_point(point: Vec2) -> Result<GridPoint, BooleanError> {
    if !point.x.is_finite()
        || !point.y.is_finite()
        || point.x.abs() > MAX_BOOLEAN_COORDINATE_MM
        || point.y.abs() > MAX_BOOLEAN_COORDINATE_MM
    {
        return Err(BooleanError::OutOfRange);
    }
    Ok(GridPoint {
        x: (point.x / GRID_MM).round() as i64,
        y: (point.y / GRID_MM).round() as i64,
    })
}

/// Validate before allocating in proportion to the input, then snap edges.
fn grid_segments(rings: &[Ring]) -> Result<Vec<GridSegment>, BooleanError> {
    let mut count = 0_usize;
    for ring in rings {
        count = count
            .checked_add(ring.len())
            .ok_or(BooleanError::TooManyVertices)?;
        if count > MAX_BOOLEAN_VERTICES {
            return Err(BooleanError::TooManyVertices);
        }
    }
    for ring in rings {
        for &point in ring {
            grid_point(point)?;
        }
    }

    let mut segments = Vec::with_capacity(count);
    for ring in rings {
        if ring.len() < 3 {
            continue;
        }
        for index in 0..ring.len() {
            let a = grid_point(ring[index])?;
            let b = grid_point(ring[(index + 1) % ring.len()])?;
            if a == b {
                continue;
            }
            let forward = a < b;
            let (start, end) = if forward { (a, b) } else { (b, a) };
            segments.push(GridSegment {
                start,
                end,
                forward,
                group: 0,
            });
        }
    }
    segments.sort_unstable_by_key(|s| (s.start, s.end, s.group, s.forward));
    Ok(segments)
}

fn cross(ax: i64, ay: i64, bx: i64, by: i64) -> i128 {
    i128::from(ax) * i128::from(by) - i128::from(ay) * i128::from(bx)
}

fn orientation(a: GridPoint, b: GridPoint, c: GridPoint) -> i128 {
    cross(b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y)
}

fn on_segment(p: GridPoint, segment: GridSegment) -> bool {
    orientation(segment.start, segment.end, p) == 0
        && p.x >= segment.start.x.min(segment.end.x)
        && p.x <= segment.start.x.max(segment.end.x)
        && p.y >= segment.start.y.min(segment.end.y)
        && p.y <= segment.start.y.max(segment.end.y)
}

fn rounded_ratio(mut numerator: i128, mut denominator: i128) -> i64 {
    if denominator < 0 {
        numerator = -numerator;
        denominator = -denominator;
    }
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let rounded = if remainder.abs() * 2 >= denominator {
        quotient + numerator.signum()
    } else {
        quotient
    };
    // Coordinates and their convex combinations are within the input limit.
    rounded as i64
}

/// Intersections of two segments, including the ends of collinear overlaps.
fn intersections(a: GridSegment, b: GridSegment) -> Vec<GridPoint> {
    let (p, q) = (a.start, b.start);
    let (rx, ry) = (a.end.x - p.x, a.end.y - p.y);
    let (sx, sy) = (b.end.x - q.x, b.end.y - q.y);
    let denominator = cross(rx, ry, sx, sy);
    let (qx, qy) = (q.x - p.x, q.y - p.y);
    if denominator == 0 {
        if cross(qx, qy, rx, ry) != 0 {
            return Vec::new();
        }
        let mut points = Vec::new();
        for point in [a.start, a.end, b.start, b.end] {
            if on_segment(point, a) && on_segment(point, b) {
                points.push(point);
            }
        }
        points.sort_unstable();
        points.dedup();
        return points;
    }
    let t = cross(qx, qy, sx, sy);
    let u = cross(qx, qy, rx, ry);
    let in_range = |n: i128| {
        if denominator > 0 {
            n >= 0 && n <= denominator
        } else {
            n <= 0 && n >= denominator
        }
    };
    if !in_range(t) || !in_range(u) {
        return Vec::new();
    }
    vec![GridPoint {
        x: rounded_ratio(
            i128::from(p.x) * denominator + i128::from(rx) * t,
            denominator,
        ),
        y: rounded_ratio(
            i128::from(p.y) * denominator + i128::from(ry) * t,
            denominator,
        ),
    }]
}

/// Split at all intersections, using x-ordered bounding boxes as a sweep filter.
fn split_segments(segments: &[GridSegment]) -> Vec<GridSegment> {
    let mut points: Vec<Vec<GridPoint>> = segments.iter().map(|s| vec![s.start, s.end]).collect();
    let mut active: Vec<usize> = Vec::new();
    for (index, &segment) in segments.iter().enumerate() {
        active.retain(|&other| segments[other].end.x >= segment.start.x);
        let low = segment.start.y.min(segment.end.y);
        let high = segment.start.y.max(segment.end.y);
        for &other in &active {
            let candidate = segments[other];
            if candidate.start.y.min(candidate.end.y) > high
                || candidate.start.y.max(candidate.end.y) < low
            {
                continue;
            }
            for point in intersections(segment, candidate) {
                points[index].push(point);
                points[other].push(point);
            }
        }
        active.push(index);
    }
    let mut result = Vec::new();
    for (segment, mut cuts) in segments.iter().zip(points) {
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            result.push(GridSegment {
                start: pair[0],
                end: pair[1],
                forward: segment.forward,
                group: segment.group,
            });
        }
    }
    result.sort_unstable_by_key(|s| (s.start, s.end, s.group, s.forward));
    result
}

/// Winding at a point represented as an exact rational with shared scale.
fn winding(segments: &[GridSegment], x: i128, y: i128, scale: i128, group: u8) -> i32 {
    let mut result = 0;
    for segment in segments.iter().filter(|segment| segment.group == group) {
        let (a, b) = if segment.forward {
            (segment.start, segment.end)
        } else {
            (segment.end, segment.start)
        };
        let ay = i128::from(a.y) * scale;
        let by = i128::from(b.y) * scale;
        let side = i128::from(b.x - a.x) * (y - ay)
            - i128::from(b.y - a.y) * (x - i128::from(a.x) * scale);
        if ay <= y && y < by && side > 0 {
            result += 1;
        } else if by <= y && y < ay && side < 0 {
            result -= 1;
        }
    }
    result
}

/// Winding on both sides of a directed segment, using an infinitesimal offset.
fn side_windings(segments: &[GridSegment], edge: GridSegment, group: u8) -> (i32, i32) {
    const HALF_SCALE: i128 = 1_i128 << 55;
    let x = i128::from(edge.start.x + edge.end.x) * HALF_SCALE;
    let y = i128::from(edge.start.y + edge.end.y) * HALF_SCALE;
    let nx = i128::from(edge.start.y - edge.end.y);
    let ny = i128::from(edge.end.x - edge.start.x);
    let scale = 2 * HALF_SCALE;
    (
        winding(segments, x + nx, y + ny, scale, group),
        winding(segments, x - nx, y - ny, scale, group),
    )
}

/// Twice the signed area of a ring (shoelace), positive when
/// counter-clockwise.
fn twice_signed_area(ring: &[Vec2]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        sum += a.cross(b);
    }
    sum
}

/// Crossing test of `p` against one ring: `true` when a ray to the right
/// crosses the ring an odd number of times.
fn ring_contains(ring: &[Vec2], p: Vec2) -> bool {
    let n = ring.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if x > p.x {
                inside = !inside;
            }
        }
    }
    inside
}

impl Piece {
    /// Area of the piece, mm²: the outer ring minus the holes.
    #[must_use]
    pub fn area(&self) -> f64 {
        let holes: f64 = self.holes.iter().map(|h| twice_signed_area(h).abs()).sum();
        (twice_signed_area(&self.outer).abs() - holes) / 2.0
    }

    /// `p` is inside the outer ring and outside every hole. Points on the
    /// boundary may go either way.
    #[must_use]
    pub fn contains(&self, p: Vec2) -> bool {
        ring_contains(&self.outer, p) && !self.holes.iter().any(|h| ring_contains(h, p))
    }

    /// The piece as a fill region: polygon paths, every vertex a node.
    #[must_use]
    pub fn to_region(&self) -> Region {
        Region {
            outer: Path::polygon(&self.outer),
            holes: self.holes.iter().map(|h| Path::polygon(h)).collect(),
        }
    }
}

impl Area {
    /// The empty area.
    #[must_use]
    pub const fn empty() -> Self {
        Self { pieces: Vec::new() }
    }

    /// The area has no pieces.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// Total area, mm².
    #[must_use]
    pub fn area(&self) -> f64 {
        self.pieces.iter().map(Piece::area).sum()
    }

    /// `p` is inside one of the pieces. Points on the boundary may go either
    /// way.
    #[must_use]
    pub fn contains(&self, p: Vec2) -> bool {
        self.pieces.iter().any(|piece| piece.contains(p))
    }

    /// Bounding box of the outer rings, `(min, max)`; `None` when empty.
    #[must_use]
    pub fn bounds(&self) -> Option<(Vec2, Vec2)> {
        let mut points = self.pieces.iter().flat_map(|p| p.outer.iter().copied());
        let first = points.next()?;
        Some(points.fold((first, first), |(lo, hi), p| {
            (
                Vec2::new(lo.x.min(p.x), lo.y.min(p.y)),
                Vec2::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        }))
    }

    /// Every ring, outer rings and holes, piece by piece.
    pub fn rings(&self) -> impl Iterator<Item = &Ring> {
        self.pieces
            .iter()
            .flat_map(|p| std::iter::once(&p.outer).chain(p.holes.iter()))
    }

    /// Number of vertices of every ring.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.rings().map(Vec::len).sum()
    }

    /// The area enclosed by `rings` under `rule`, canonical.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`].
    pub fn from_rings(rings: &[Ring], rule: FillRule) -> Result<Self, BooleanError> {
        let segments = split_segments(&grid_segments(rings)?);
        if let Some(&segment) = segments.first() {
            let _ = side_windings(&segments, segment, 0);
        }
        let _ = rule;
        Err(BooleanError::NotImplemented)
    }

    /// Points in `self` or in `other`.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`].
    pub fn union(&self, other: &Self) -> Result<Self, BooleanError> {
        let _ = other;
        Err(BooleanError::NotImplemented)
    }

    /// Points in `self` and not in `other`.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`].
    pub fn difference(&self, other: &Self) -> Result<Self, BooleanError> {
        let _ = other;
        Err(BooleanError::NotImplemented)
    }

    /// Points in both `self` and `other`.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`].
    pub fn intersection(&self, other: &Self) -> Result<Self, BooleanError> {
        let _ = other;
        Err(BooleanError::NotImplemented)
    }

    /// The union of every area in `areas`; empty for no area.
    ///
    /// # Errors
    ///
    /// As [`Self::union`].
    pub fn union_all(areas: &[Self]) -> Result<Self, BooleanError> {
        let mut result = Self::empty();
        for area in areas {
            result = result.union(area)?;
        }
        Ok(result)
    }

    /// The two areas share at least one point on the grid: they overlap, share
    /// an edge or touch at a single point.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`].
    pub fn touches_or_overlaps(&self, other: &Self) -> Result<bool, BooleanError> {
        let _ = other;
        Err(BooleanError::NotImplemented)
    }
}

/// The closed `path` flattened within `tolerance` mm as a ring, without the
/// repeated first point. `None` for an open path, invalid input or fewer
/// than three vertices.
#[must_use]
pub fn ring_from_path(path: &Path, tolerance: f64) -> Option<Ring> {
    if !path.closed {
        return None;
    }
    let mut ring: Ring = flatten(path, tolerance)?
        .into_iter()
        .map(|v| v.point)
        .collect();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    (ring.len() >= 3).then_some(ring)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, side: f64) -> Ring {
        vec![
            Vec2::new(x, y),
            Vec2::new(x + side, y),
            Vec2::new(x + side, y + side),
            Vec2::new(x, y + side),
        ]
    }

    #[test]
    fn grid_segments_snap_and_preserve_direction() {
        let ring = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(GRID_MM / 4.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 1.0),
        ];
        let edges = grid_segments(&[ring]).unwrap();
        assert_eq!(edges.len(), 3);
        assert!(edges.iter().all(|edge| edge.start < edge.end));
        assert_eq!(edges.iter().filter(|edge| !edge.forward).count(), 1);
    }

    #[test]
    fn grid_validation_checks_counts_and_coordinates() {
        let invalid = vec![Vec2::new(f64::NAN, 0.0)];
        assert_eq!(grid_segments(&[invalid]), Err(BooleanError::OutOfRange));
        let too_many = vec![Vec2::ZERO; MAX_BOOLEAN_VERTICES + 1];
        assert_eq!(
            grid_segments(&[too_many]),
            Err(BooleanError::TooManyVertices)
        );
    }

    #[test]
    fn intersections_split_vertical_and_collinear_segments() {
        let segment = |a, b| GridSegment {
            start: a,
            end: b,
            forward: true,
            group: 0,
        };
        let point = |x, y| GridPoint { x, y };
        let horizontal = segment(point(0, 0), point(4, 0));
        let vertical = segment(point(2, -2), point(2, 2));
        assert_eq!(intersections(horizontal, vertical), vec![point(2, 0)]);
        let overlap = segment(point(2, 0), point(6, 0));
        assert_eq!(
            intersections(horizontal, overlap),
            vec![point(2, 0), point(4, 0)]
        );
        let pieces = split_segments(&[horizontal, vertical, overlap]);
        assert!(
            pieces
                .iter()
                .any(|s| s.start == point(0, 0) && s.end == point(2, 0))
        );
    }

    #[test]
    fn winding_on_each_side_respects_direction() {
        let segments = split_segments(&grid_segments(&[square(0.0, 0.0, 1.0)]).unwrap());
        let edge = segments
            .iter()
            .find(|s| s.start.y == 0 && s.end.y == 0)
            .unwrap();
        assert_eq!(side_windings(&segments, *edge, 0), (1, 0));
        let mut reversed = square(0.0, 0.0, 1.0);
        reversed.reverse();
        let segments = split_segments(&grid_segments(&[reversed]).unwrap());
        let edge = segments
            .iter()
            .find(|s| s.start.y == 0 && s.end.y == 0)
            .unwrap();
        assert_eq!(side_windings(&segments, *edge, 0), (-1, 0));
    }

    #[test]
    fn piece_area_subtracts_the_holes() {
        let mut hole = square(1.0, 1.0, 2.0);
        hole.reverse();
        let piece = Piece {
            outer: square(0.0, 0.0, 4.0),
            holes: vec![hole],
        };
        assert_eq!(piece.area(), 12.0);
        assert!(piece.contains(Vec2::new(0.5, 0.5)));
        assert!(!piece.contains(Vec2::new(2.0, 2.0)));
        let area = Area {
            pieces: vec![piece],
        };
        assert_eq!(area.bounds(), Some((Vec2::ZERO, Vec2::new(4.0, 4.0))));
        assert_eq!(area.vertex_count(), 8);
    }

    #[test]
    fn ring_from_a_closed_path_drops_the_repeated_point() {
        let path = Path::rect(Vec2::ZERO, Vec2::new(2.0, 1.0));
        let ring = ring_from_path(&path, 0.01).unwrap();
        assert_eq!(ring.len(), 4);
        assert_eq!(ring_from_path(&Path::polyline(&ring), 0.01), None);
    }
}
