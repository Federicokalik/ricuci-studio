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
//!   [`BooleanError`].
//! - **Time** (P6 security review):
//!   - snap rounding with hot pixels in two passes, never a loop until a
//!     fixpoint (module `snap`); crossings and hot pixels are found through a
//!     bounding volume hierarchy;
//!   - windings by faces: the distinct fragments form a plane graph, the
//!     order of the edges around each vertex gives the faces, and the
//!     winding changes by the count of an edge across it; one ray in the
//!     hierarchy per connected component (`edge_windings`);
//!   - O((n + k) log n) on the usual shapes, with k crossings; every phase
//!     charges its work and its memory to a [`Work`] budget, so that dense
//!     input (crossings by the million, thousands of segments through one
//!     vertex) returns [`BooleanError::TooComplex`] within about half a
//!     second and under about 160 MB instead of running for minutes
//!     (module `work`).
//!     Shapes from the editor use about 1 % of [`Work::DEFAULT_UNITS`].
//!   - **Shared budget** (second round of the review): the `_within`
//!     variants take a `&mut Work` that passes from one operation to the
//!     next, so that a caller gives many operations one budget and reads
//!     what they spent. The functions without `_within` use a new
//!     [`Work::DEFAULT_UNITS`] budget each, with the same result. Invalid
//!     input ([`BooleanError::TooManyVertices`],
//!     [`BooleanError::OutOfRange`]) is refused before any unit is spent.
//! - Only IEEE-exact arithmetic (ADR 0010): no `sin`, `cos`, `atan2`, …

use std::{borrow::Cow, cmp::Ordering, collections::BTreeMap, fmt};

use crate::{Path, Region, Vec2, flatten};

mod clearance;
mod snap;
mod work;

pub(crate) use clearance::Clearance;
#[cfg(test)]
use snap::snap_round;
use snap::{Bounds, Bvh, fragments, ray_left};
pub use work::Work;
use work::{RING_VERTEX_MEMORY, SEGMENT_MEMORY};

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
    /// The input is within the limits but needs more work or memory than
    /// its budget, a [`Work`] (P6 security review): the caller treats the
    /// shape as too complex.
    TooComplex,
}

impl fmt::Display for BooleanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyVertices => f.write_str("too many vertices for a boolean operation"),
            Self::OutOfRange => f.write_str("a coordinate or a parameter is out of range"),
            Self::TooComplex => f.write_str("the shape is too complex for a boolean operation"),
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

/// Cross product of two grid vectors. Grid coordinates stay within 2²² and
/// their differences within 2²³ ([`MAX_BOOLEAN_COORDINATE_MM`]): the products
/// fit in `i64`.
fn cross(ax: i64, ay: i64, bx: i64, by: i64) -> i128 {
    i128::from(ax * by - ay * bx)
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

/// The closed segments share at least one point.
fn segments_meet(a: GridSegment, b: GridSegment) -> bool {
    let o1 = orientation(a.start, a.end, b.start).signum();
    let o2 = orientation(a.start, a.end, b.end).signum();
    let o3 = orientation(b.start, b.end, a.start).signum();
    let o4 = orientation(b.start, b.end, a.end).signum();
    (o1 * o2 < 0 && o3 * o4 < 0)
        || on_segment(b.start, a)
        || on_segment(b.end, a)
        || on_segment(a.start, b)
        || on_segment(a.end, b)
}

struct WindingNode {
    center: i64,
    by_low: Vec<usize>,
    by_high: Vec<usize>,
    left: Option<Box<WindingNode>>,
    right: Option<Box<WindingNode>>,
}

struct WindingIndex<'a> {
    segments: &'a [GridSegment],
    root: Option<Box<WindingNode>>,
}

impl<'a> WindingIndex<'a> {
    fn new(segments: &'a [GridSegment]) -> Self {
        let indices = (0..segments.len())
            .filter(|&i| segments[i].start.y != segments[i].end.y)
            .collect();
        Self {
            segments,
            root: Self::build(segments, indices),
        }
    }

    fn build(segments: &[GridSegment], mut indices: Vec<usize>) -> Option<Box<WindingNode>> {
        if indices.is_empty() {
            return None;
        }
        let middle = indices.len() / 2;
        indices
            .select_nth_unstable_by_key(middle, |&i| (segments[i].start.y + segments[i].end.y) / 2);
        let center = (segments[indices[middle]].start.y + segments[indices[middle]].end.y) / 2;
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut overlap = Vec::new();
        for index in indices {
            let segment = segments[index];
            if segment.start.y.max(segment.end.y) < center {
                left.push(index);
            } else if segment.start.y.min(segment.end.y) > center {
                right.push(index);
            } else {
                overlap.push(index);
            }
        }
        let mut by_high = overlap.clone();
        overlap.sort_unstable_by_key(|&i| segments[i].start.y.min(segments[i].end.y));
        by_high.sort_unstable_by_key(|&i| {
            std::cmp::Reverse(segments[i].start.y.max(segments[i].end.y))
        });
        Some(Box::new(WindingNode {
            center,
            by_low: overlap,
            by_high,
            left: Self::build(segments, left),
            right: Self::build(segments, right),
        }))
    }

    /// Winding of each group at `(x, y) / scale`, a point on no segment:
    /// signed crossings of a ray to the right. Adds the segments looked at to
    /// `work`.
    fn windings(&self, x: i128, y: i128, scale: i128, work: &mut usize) -> [i32; 2] {
        let mut result = [0; 2];
        let mut node = self.root.as_deref();
        while let Some(current) = node {
            let below = y < i128::from(current.center) * scale;
            let candidates = if below {
                &current.by_low
            } else {
                &current.by_high
            };
            for &index in candidates {
                *work += 1;
                let edge = self.segments[index];
                let low = i128::from(edge.start.y.min(edge.end.y)) * scale;
                let high = i128::from(edge.start.y.max(edge.end.y)) * scale;
                if (below && low > y) || (!below && high <= y) {
                    break;
                }
                if low > y || high <= y {
                    continue;
                }
                let (a, b) = if edge.forward {
                    (edge.start, edge.end)
                } else {
                    (edge.end, edge.start)
                };
                let side = i128::from(b.x - a.x) * (y - i128::from(a.y) * scale)
                    - i128::from(b.y - a.y) * (x - i128::from(a.x) * scale);
                let group = usize::from(edge.group);
                if a.y < b.y && side > 0 {
                    result[group] += 1;
                } else if a.y > b.y && side < 0 {
                    result[group] -= 1;
                }
            }
            node = if below {
                current.left.as_deref()
            } else {
                current.right.as_deref()
            };
        }
        result
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Fill(FillRule),
    Union,
    Difference,
    Intersection,
}

/// One distinct fragment with the net number of times each group traverses
/// it from `start` to `end`.
struct Edge {
    start: GridPoint,
    end: GridPoint,
    count: [i32; 2],
}

impl Edge {
    fn of(segment: GridSegment) -> Self {
        let mut count = [0; 2];
        count[usize::from(segment.group)] = if segment.forward { 1 } else { -1 };
        Self {
            start: segment.start,
            end: segment.end,
            count,
        }
    }
}

/// Directions around a vertex, counter-clockwise from the positive x axis.
fn direction_order(a: (i64, i64), b: (i64, i64)) -> Ordering {
    let half = |(x, y): (i64, i64)| u8::from(y < 0 || (y == 0 && x < 0));
    half(a)
        .cmp(&half(b))
        .then_with(|| 0_i128.cmp(&cross(a.0, a.1, b.0, b.1)))
}

/// The distinct edges of the split `segments` (sorted, fully split), each
/// with its net counts.
#[cfg(test)]
fn edges_of(segments: &[GridSegment]) -> Vec<Edge> {
    merged(segments.iter().map(|&segment| Edge::of(segment)).collect())
}

/// `edges` with the equal ones merged, sorted by their ends.
fn merged(mut edges: Vec<Edge>) -> Vec<Edge> {
    edges.sort_unstable_by_key(|edge| (edge.start, edge.end));
    edges.dedup_by(|edge, kept| {
        let same = edge.start == kept.start && edge.end == kept.end;
        if same {
            kept.count[0] += edge.count[0];
            kept.count[1] += edge.count[1];
        }
        same
    });
    edges
}

/// The windings of each group on the left and right of `edges`, distinct,
/// sorted and fully split: `(edges, left, right)`.
///
/// The edges form a plane graph. Its faces come from the order of the edges
/// around each vertex; crossing an edge from right to left adds its count.
/// Components go in the order of their lowest-leftmost vertex `v`. Just left
/// of `v` the component itself adds nothing (it reaches no further left),
/// and the other components add there what they add along all of it. A ray
/// from there toward −x hits nothing (winding 0) or an edge of a component
/// done before, whose face on that side has its winding already. O(n log n)
/// plus one ray in the hierarchy per component.
#[allow(clippy::type_complexity)]
fn edge_windings(
    edges: Vec<Edge>,
    budget: &mut Work,
) -> Result<(Vec<Edge>, Vec<[i32; 2]>, Vec<[i32; 2]>), BooleanError> {
    // Half-edge 2e goes from start to end of edge e, 2e + 1 back.
    let half_count = 2 * edges.len();
    // Charged before the half-edges and the hierarchy are allocated: the
    // sort of the half-edges, the walk of the faces, the hierarchy.
    budget.spend_sort(half_count)?;
    budget.spend(half_count)?;
    budget.spend_sort(edges.len())?;
    let origin = |h: usize| {
        let edge = &edges[h / 2];
        if h.is_multiple_of(2) {
            edge.start
        } else {
            edge.end
        }
    };
    let direction = |h: usize| {
        let edge = &edges[h / 2];
        let (dx, dy) = (edge.end.x - edge.start.x, edge.end.y - edge.start.y);
        if h.is_multiple_of(2) {
            (dx, dy)
        } else {
            (-dx, -dy)
        }
    };
    let mut order: Vec<usize> = (0..half_count).collect();
    order.sort_unstable_by(|&a, &b| {
        origin(a)
            .cmp(&origin(b))
            .then_with(|| direction_order(direction(a), direction(b)))
    });
    // Blocks of equal origin in `order`: the vertices.
    let mut position = vec![0; half_count];
    let mut block = vec![0; half_count];
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    for (p, &h) in order.iter().enumerate() {
        position[h] = p;
        if p == 0 || origin(order[p - 1]) != origin(h) {
            blocks.push((p, p));
        }
        let last = blocks.len() - 1;
        blocks[last].1 = p + 1;
        block[h] = last;
    }
    // The next half-edge of the face on the left: the one just clockwise of
    // the twin, around the end vertex.
    let next = |h: usize| {
        let twin = h ^ 1;
        let p = position[twin];
        let (lo, hi) = blocks[block[twin]];
        order[if p == lo { hi - 1 } else { p - 1 }]
    };
    let mut face = vec![usize::MAX; half_count];
    let mut face_start: Vec<usize> = Vec::new();
    for h in 0..half_count {
        if face[h] != usize::MAX {
            continue;
        }
        let id = face_start.len();
        face_start.push(h);
        let mut current = h;
        while face[current] == usize::MAX {
            face[current] = id;
            current = next(current);
        }
    }

    let as_segments: Vec<GridSegment> = edges
        .iter()
        .map(|edge| GridSegment {
            start: edge.start,
            end: edge.end,
            forward: true,
            group: 0,
        })
        .collect();
    let boxes: Vec<Bounds> = as_segments.iter().map(|&s| Bounds::of_segment(s)).collect();
    let tree = Bvh::new(&boxes);
    let mut winding: Vec<Option<[i32; 2]>> = vec![None; face_start.len()];
    let mut seen = vec![false; blocks.len()];
    let mut queue = Vec::new();
    for (b, &(lo, hi)) in blocks.iter().enumerate() {
        if seen[b] {
            continue;
        }
        // The lowest-leftmost vertex of a new component: every edge leaves
        // it to the right or straight up. The face just left of it is on the
        // left of the last edge below the half-turn.
        let vertex = origin(order[lo]);
        let outer = (lo..hi)
            .rev()
            .map(|p| order[p])
            .find(|&h| {
                let (x, y) = direction(h);
                y > 0 || (y == 0 && x > 0)
            })
            .unwrap_or(order[hi - 1]);
        let mut work = 1;
        let hit = ray_left(&as_segments, &boxes, &tree, vertex, &mut work);
        budget.spend(work)?;
        // The face on the +x side of the hit edge: right of its upward half.
        let ray = hit.map_or([0, 0], |e| {
            let up = if edges[e].start.y < edges[e].end.y {
                2 * e
            } else {
                2 * e + 1
            };
            // Done before: its component starts further left.
            winding[face[up ^ 1]].unwrap_or([0, 0])
        });
        winding[face[outer]] = Some(ray);
        queue.push(face[outer]);
        while let Some(f) = queue.pop() {
            let Some(here) = winding[f] else {
                continue;
            };
            let first = face_start[f];
            let mut h = first;
            let mut steps = 0;
            loop {
                steps += 1;
                seen[block[h]] = true;
                let other = face[h ^ 1];
                if winding[other].is_none() {
                    let count = edges[h / 2].count;
                    let sign = if h.is_multiple_of(2) { 1 } else { -1 };
                    winding[other] = Some([here[0] - sign * count[0], here[1] - sign * count[1]]);
                    queue.push(other);
                }
                h = next(h);
                if h == first {
                    break;
                }
            }
            budget.spend(steps)?;
        }
    }
    let side = |h: usize| winding[face[h]].unwrap_or([0, 0]);
    let left = (0..edges.len()).map(|e| side(2 * e)).collect();
    let right = (0..edges.len()).map(|e| side(2 * e + 1)).collect();
    Ok((edges, left, right))
}

fn boundary_edges(
    edges: Vec<Edge>,
    operation: Operation,
    budget: &mut Work,
) -> Result<Vec<(GridPoint, GridPoint)>, BooleanError> {
    let (edges, left, right) = edge_windings(edges, budget)?;
    let inside = |w: [i32; 2]| {
        let (a, b) = (w[0], w[1]);
        match operation {
            Operation::Fill(FillRule::NonZero) => a != 0,
            Operation::Fill(FillRule::EvenOdd) => a % 2 != 0,
            Operation::Union => a != 0 || b != 0,
            Operation::Difference => a != 0 && b == 0,
            Operation::Intersection => a != 0 && b != 0,
        }
    };
    // The vertices of the result rings, before they are traced.
    let count = (0..edges.len())
        .filter(|&e| inside(left[e]) != inside(right[e]))
        .count();
    budget.spend_each(count, RING_VERTEX_MEMORY)?;
    let mut result = Vec::with_capacity(count);
    for (e, edge) in edges.iter().enumerate() {
        match (inside(left[e]), inside(right[e])) {
            (true, false) => result.push((edge.start, edge.end)),
            (false, true) => result.push((edge.end, edge.start)),
            _ => {}
        }
    }
    Ok(result)
}

/// Compare outgoing directions clockwise from the reverse of the incoming edge.
fn turn_order(previous: GridPoint, vertex: GridPoint, a: GridPoint, b: GridPoint) -> Ordering {
    let rx = i128::from(previous.x - vertex.x);
    let ry = i128::from(previous.y - vertex.y);
    let angle = |point: GridPoint| {
        let x = i128::from(point.x - vertex.x);
        let y = i128::from(point.y - vertex.y);
        (rx * x + ry * y, -(rx * y - ry * x))
    };
    let (ax, ay) = angle(a);
    let (bx, by) = angle(b);
    let half = |x: i128, y: i128| u8::from(y < 0 || (y == 0 && x < 0));
    half(ax, ay).cmp(&half(bx, by)).then_with(|| {
        let cross = ax * by - ay * bx;
        0_i128.cmp(&cross)
    })
}

fn trace_rings(
    edges: &[(GridPoint, GridPoint)],
    budget: &mut Work,
) -> Result<Vec<Vec<GridPoint>>, BooleanError> {
    budget.spend_sort(edges.len())?;
    let mut outgoing: BTreeMap<GridPoint, Vec<usize>> = BTreeMap::new();
    for (index, &(start, _)) in edges.iter().enumerate() {
        outgoing.entry(start).or_default().push(index);
    }
    let mut used = vec![false; edges.len()];
    let mut rings = Vec::new();
    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        let mut ring = Vec::new();
        let mut current = first;
        loop {
            if used[current] {
                break;
            }
            used[current] = true;
            let (start, end) = edges[current];
            ring.push(start);
            if end == edges[first].0 {
                if ring.len() >= 3 {
                    rings.push(ring);
                }
                break;
            }
            let candidates = outgoing.get(&end);
            budget.spend(1 + candidates.map_or(0, Vec::len))?;
            let Some(next) = candidates.and_then(|candidates| {
                candidates
                    .iter()
                    .copied()
                    .filter(|&i| !used[i])
                    .min_by(|&a, &b| turn_order(start, end, edges[a].1, edges[b].1))
            }) else {
                break;
            };
            current = next;
        }
    }
    Ok(rings)
}

fn grid_area(ring: &[GridPoint]) -> i128 {
    (0..ring.len())
        .map(|i| {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            cross(a.x, a.y, b.x, b.y)
        })
        .sum()
}

fn clean_ring(mut ring: Vec<GridPoint>) -> Option<(i128, Ring)> {
    loop {
        let n = ring.len();
        if n < 3 {
            return None;
        }
        let filtered: Vec<_> = (0..n)
            .filter(|&i| orientation(ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]) != 0)
            .map(|i| ring[i])
            .collect();
        if filtered.len() == n {
            break;
        }
        ring = filtered;
    }
    let area = grid_area(&ring);
    if area == 0 {
        return None;
    }
    let first = (0..ring.len()).min_by_key(|&i| (ring[i].y, ring[i].x))?;
    ring.rotate_left(first);
    Some((
        area,
        ring.into_iter()
            .map(|p| Vec2::new(p.x as f64 * GRID_MM, p.y as f64 * GRID_MM))
            .collect(),
    ))
}

fn canonical_area(rings: Vec<Vec<GridPoint>>, budget: &mut Work) -> Result<Area, BooleanError> {
    budget.spend_sort(rings.iter().map(Vec::len).sum())?;
    let mut pieces = Vec::new();
    let mut holes = Vec::new();
    for (area, ring) in rings.into_iter().filter_map(clean_ring) {
        if area > 0 {
            pieces.push((area, ring));
        } else {
            holes.push(ring);
        }
    }
    let key = |ring: &Ring| ((ring[0].y / GRID_MM) as i64, (ring[0].x / GRID_MM) as i64);
    pieces.sort_by_key(|(_, outer)| key(outer));
    holes.sort_by_key(&key);
    // A hole goes to the smallest outer ring around its first vertex, the
    // first in piece order among equals: try the outer rings by growing
    // area and stop at the first one around it.
    let mut by_area: Vec<usize> = (0..pieces.len()).collect();
    by_area.sort_by_key(|&index| (pieces[index].0, index));
    let boxes: Vec<_> = by_area
        .iter()
        .map(|&index| ring_bounds(&pieces[index].1))
        .collect();
    let mut pieces: Vec<Piece> = pieces
        .into_iter()
        .map(|(_, outer)| Piece {
            outer,
            holes: Vec::new(),
        })
        .collect();
    for hole in holes {
        let p = hole[0];
        let mut work = 0;
        let parent = by_area.iter().zip(&boxes).find_map(|(&index, &(lo, hi))| {
            work += 1;
            let outer = &pieces[index].outer;
            (lo.x <= p.x && p.x <= hi.x && lo.y <= p.y && p.y <= hi.y && {
                work += outer.len();
                ring_contains(outer, p)
            })
            .then_some(index)
        });
        budget.spend(work)?;
        if let Some(index) = parent {
            pieces[index].holes.push(hole);
        }
    }
    Ok(Area { pieces })
}

/// Bounding box of a non-empty ring.
fn ring_bounds(ring: &[Vec2]) -> (Vec2, Vec2) {
    ring.iter().fold((ring[0], ring[0]), |(lo, hi), p| {
        (
            Vec2::new(lo.x.min(p.x), lo.y.min(p.y)),
            Vec2::new(hi.x.max(p.x), hi.y.max(p.y)),
        )
    })
}

/// The distinct edges of the plane graph of `segments`, sorted, fully split.
///
/// Equal segments (the bands of an offset share the sides at every vertex)
/// are snapped once, with their net count. One with a net count of zero still
/// takes part in the snap rounding, so that the hot pixels, and the result,
/// are those of all the segments; its fragments have the same winding on both
/// sides and are dropped.
fn split_edges(segments: &[GridSegment], work: &mut Work) -> Result<Vec<Edge>, BooleanError> {
    let distinct = merged(segments.iter().map(|&segment| Edge::of(segment)).collect());
    // The snap rounding charges the sort of the distinct segments; this is
    // the share of the equal ones.
    work.spend_sort(segments.len() - distinct.len())?;
    let segments: Vec<GridSegment> = distinct
        .iter()
        .map(|edge| GridSegment {
            start: edge.start,
            end: edge.end,
            forward: true,
            group: 0,
        })
        .collect();
    let mut edges = Vec::with_capacity(segments.len());
    let mut count = 0_usize;
    fragments(&segments, work, |index, start, end, along| {
        count += 1;
        let [a, b] = distinct[index].count;
        if (a, b) != (0, 0) {
            let count = if along { [a, b] } else { [-a, -b] };
            edges.push(Edge { start, end, count });
        }
    })?;
    work.spend(count)?;
    let mut edges = merged(edges);
    edges.retain(|edge| edge.count != [0, 0]);
    Ok(edges)
}

fn overlay(
    a: &[Ring],
    b: &[Ring],
    operation: Operation,
    work: &mut Work,
) -> Result<Area, BooleanError> {
    let total = a
        .iter()
        .chain(b)
        .try_fold(0_usize, |n, ring| n.checked_add(ring.len()))
        .ok_or(BooleanError::TooManyVertices)?;
    if total > MAX_BOOLEAN_VERTICES {
        return Err(BooleanError::TooManyVertices);
    }
    validate_rings(a.iter().chain(b))?;
    work.spend_each(total, SEGMENT_MEMORY)?;
    let mut segments = grid_segments(a)?;
    let mut other = grid_segments(b)?;
    for segment in &mut other {
        segment.group = 1;
    }
    segments.extend(other);
    let edges = split_edges(&segments, work)?;
    let edges = boundary_edges(edges, operation, work)?;
    let rings = trace_rings(&edges, work)?;
    canonical_area(rings, work)
}

/// Every coordinate of `rings` is within the limits: checked before any
/// unit is charged, so that invalid input spends nothing.
fn validate_rings<'a>(rings: impl Iterator<Item = &'a Ring>) -> Result<(), BooleanError> {
    for point in rings.flatten() {
        grid_point(*point)?;
    }
    Ok(())
}

fn validate_areas(a: &Area, b: &Area) -> Result<(), BooleanError> {
    let mut count = 0_usize;
    for ring in a.rings().chain(b.rings()) {
        count = count
            .checked_add(ring.len())
            .ok_or(BooleanError::TooManyVertices)?;
        if count > MAX_BOOLEAN_VERTICES {
            return Err(BooleanError::TooManyVertices);
        }
    }
    validate_rings(a.rings().chain(b.rings()))
}

fn overlay_areas(
    a: &Area,
    b: &Area,
    operation: Operation,
    work: &mut Work,
) -> Result<Area, BooleanError> {
    validate_areas(a, b)?;
    overlay(
        &a.rings().cloned().collect::<Vec<_>>(),
        &b.rings().cloned().collect::<Vec<_>>(),
        operation,
        work,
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
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`], or
    /// [`BooleanError::TooComplex`] when the work budget is exceeded.
    pub fn from_rings(rings: &[Ring], rule: FillRule) -> Result<Self, BooleanError> {
        Self::from_rings_within(rings, rule, &mut Work::new(Work::DEFAULT_UNITS))
    }

    /// As [`Self::from_rings`], charging `work`.
    ///
    /// # Errors
    ///
    /// As [`Self::from_rings`]; [`BooleanError::TooComplex`] when `work`
    /// runs out, and then it stays spent.
    pub fn from_rings_within(
        rings: &[Ring],
        rule: FillRule,
        work: &mut Work,
    ) -> Result<Self, BooleanError> {
        overlay(rings, &[], Operation::Fill(rule), work)
    }

    /// Points in `self` or in `other`.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`], or
    /// [`BooleanError::TooComplex`] when the work budget is exceeded.
    pub fn union(&self, other: &Self) -> Result<Self, BooleanError> {
        self.union_within(other, &mut Work::new(Work::DEFAULT_UNITS))
    }

    /// As [`Self::union`], charging `work`.
    ///
    /// # Errors
    ///
    /// As [`Self::union`]; [`BooleanError::TooComplex`] when `work` runs
    /// out, and then it stays spent.
    pub fn union_within(&self, other: &Self, work: &mut Work) -> Result<Self, BooleanError> {
        overlay_areas(self, other, Operation::Union, work)
    }

    /// Points in `self` and not in `other`.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`], or
    /// [`BooleanError::TooComplex`] when the work budget is exceeded.
    pub fn difference(&self, other: &Self) -> Result<Self, BooleanError> {
        self.difference_within(other, &mut Work::new(Work::DEFAULT_UNITS))
    }

    /// As [`Self::difference`], charging `work`.
    ///
    /// # Errors
    ///
    /// As [`Self::difference`]; [`BooleanError::TooComplex`] when `work`
    /// runs out, and then it stays spent.
    pub fn difference_within(&self, other: &Self, work: &mut Work) -> Result<Self, BooleanError> {
        overlay_areas(self, other, Operation::Difference, work)
    }

    /// Points in both `self` and `other`.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`], or
    /// [`BooleanError::TooComplex`] when the work budget is exceeded.
    pub fn intersection(&self, other: &Self) -> Result<Self, BooleanError> {
        self.intersection_within(other, &mut Work::new(Work::DEFAULT_UNITS))
    }

    /// As [`Self::intersection`], charging `work`.
    ///
    /// # Errors
    ///
    /// As [`Self::intersection`]; [`BooleanError::TooComplex`] when `work`
    /// runs out, and then it stays spent.
    pub fn intersection_within(&self, other: &Self, work: &mut Work) -> Result<Self, BooleanError> {
        overlay_areas(self, other, Operation::Intersection, work)
    }

    /// The union of every area in `areas`; empty for no area.
    ///
    /// # Errors
    ///
    /// As [`Self::union`]; the unions share one budget of
    /// [`Work::DEFAULT_UNITS`].
    pub fn union_all(areas: &[Self]) -> Result<Self, BooleanError> {
        Self::union_all_within(areas, &mut Work::new(Work::DEFAULT_UNITS))
    }

    /// As [`Self::union_all`], charging `work`. The areas are united in
    /// pairs, level by level (a balanced tree): every vertex takes part in
    /// about log₂ n unions, not n. One area is made canonical, as its union
    /// with the empty area.
    ///
    /// # Errors
    ///
    /// As [`Self::union`]; [`BooleanError::TooComplex`] when `work` runs
    /// out, and then it stays spent.
    pub fn union_all_within(areas: &[Self], work: &mut Work) -> Result<Self, BooleanError> {
        let mut count = 0_usize;
        for ring in areas.iter().flat_map(Self::rings) {
            count = count
                .checked_add(ring.len())
                .ok_or(BooleanError::TooManyVertices)?;
            if count > MAX_BOOLEAN_VERTICES {
                return Err(BooleanError::TooManyVertices);
            }
        }
        validate_rings(areas.iter().flat_map(Self::rings))?;
        if let [only] = areas {
            return Self::empty().union_within(only, work);
        }
        let mut level: Vec<Cow<'_, Self>> = areas.iter().map(Cow::Borrowed).collect();
        while level.len() > 1 {
            let mut next = Vec::with_capacity(level.len().div_ceil(2));
            let mut items = level.into_iter();
            while let Some(first) = items.next() {
                next.push(match items.next() {
                    Some(second) => Cow::Owned(first.union_within(&second, work)?),
                    None => first,
                });
            }
            level = next;
        }
        // With two areas or more the last one is the result of a union.
        Ok(level.pop().map(Cow::into_owned).unwrap_or_default())
    }

    /// The two areas share at least one point on the grid: they overlap, share
    /// an edge or touch at a single point.
    ///
    /// # Errors
    ///
    /// [`BooleanError::TooManyVertices`], [`BooleanError::OutOfRange`], or
    /// [`BooleanError::TooComplex`] when the contact work budget is exceeded.
    pub fn touches_or_overlaps(&self, other: &Self) -> Result<bool, BooleanError> {
        self.touches_or_overlaps_within(other, &mut Work::new(Work::DEFAULT_UNITS))
    }

    /// As [`Self::touches_or_overlaps`], charging `work`.
    ///
    /// # Errors
    ///
    /// As [`Self::touches_or_overlaps`]; [`BooleanError::TooComplex`] when
    /// `work` runs out, and then it stays spent.
    pub fn touches_or_overlaps_within(
        &self,
        other: &Self,
        work: &mut Work,
    ) -> Result<bool, BooleanError> {
        validate_areas(self, other)?;
        work.spend_each(self.vertex_count() + other.vertex_count(), SEGMENT_MEMORY)?;
        let left = grid_segments(&self.rings().cloned().collect::<Vec<_>>())?;
        let right = grid_segments(&other.rings().cloned().collect::<Vec<_>>())?;
        work.spend_sort(left.len() + right.len())?;
        // Boundary contact: each segment of `left` searches the hierarchy of
        // `right` for a segment it meets.
        let boxes: Vec<Bounds> = right.iter().map(|&s| Bounds::of_segment(s)).collect();
        let tree = Bvh::new(&boxes);
        for &segment in &left {
            let own = Bounds::of_segment(segment);
            let mut visited = 0;
            let found = tree.search(
                |bounds| bounds.meets_segment(segment),
                None,
                &mut visited,
                |item| boxes[item].overlaps(own) && segments_meet(segment, right[item]),
            );
            work.spend(visited)?;
            if found {
                return Ok(true);
            }
        }
        // No boundary contact: each ring is wholly inside or outside the other
        // area, so one vertex per ring decides (non-zero rule).
        for (area, segments) in [(self, &right), (other, &left)] {
            work.spend_sort(segments.len())?;
            let index = WindingIndex::new(segments);
            for ring in area.rings() {
                let Some(&first) = ring.first() else {
                    continue;
                };
                let point = grid_point(first)?;
                let mut visited = 1;
                let inside =
                    index.windings(i128::from(point.x), i128::from(point.y), 1, &mut visited)[0]
                        != 0;
                work.spend(visited)?;
                if inside {
                    return Ok(true);
                }
            }
        }
        Ok(false)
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

    fn split_segments(segments: &[GridSegment]) -> Vec<GridSegment> {
        let mut sorted = segments.to_vec();
        sorted.sort_unstable_by_key(|s| (s.start, s.end, s.group, s.forward));
        snap_round(&sorted, &mut Work::new(Work::DEFAULT_UNITS)).unwrap()
    }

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
        let half = Area {
            pieces: vec![Piece {
                outer: vec![Vec2::ZERO; MAX_BOOLEAN_VERTICES / 2 + 1],
                holes: Vec::new(),
            }],
        };
        assert_eq!(
            Area::union_all(&[half.clone(), half]),
            Err(BooleanError::TooManyVertices)
        );
    }

    #[test]
    fn split_at_vertical_and_collinear_segments() {
        let segment = |a, b| GridSegment {
            start: a,
            end: b,
            forward: true,
            group: 0,
        };
        let point = |x, y| GridPoint { x, y };
        let horizontal = segment(point(0, 0), point(4, 0));
        let vertical = segment(point(2, -2), point(2, 2));
        assert!(segments_meet(horizontal, vertical));
        let overlap = segment(point(2, 0), point(6, 0));
        assert!(segments_meet(horizontal, overlap));
        assert!(!segments_meet(
            horizontal,
            segment(point(0, 1), point(4, 1))
        ));
        let pieces = split_segments(&[horizontal, vertical, overlap]);
        let has = |a, b| pieces.iter().any(|s| s.start == a && s.end == b);
        assert!(has(point(0, 0), point(2, 0)));
        assert!(has(point(2, -2), point(2, 0)));
        // The overlap [2, 4] appears once per segment.
        let overlap_count = pieces
            .iter()
            .filter(|s| s.start == point(2, 0) && s.end == point(4, 0))
            .count();
        assert_eq!(overlap_count, 2);
    }

    #[test]
    fn split_at_a_vertex_on_a_segment() {
        let segment = |a, b| GridSegment {
            start: a,
            end: b,
            forward: true,
            group: 0,
        };
        let point = |x, y| GridPoint { x, y };
        let horizontal = segment(point(0, 0), point(4, 0));
        let at_vertex = segment(point(4, 0), point(4, 3));
        assert!(segments_meet(horizontal, at_vertex));
        let touching = segment(point(2, 0), point(3, 3));
        let split = split_segments(&[horizontal, touching]);
        assert!(split.iter().all(|edge| edge.start != edge.end));
        assert!(
            split
                .iter()
                .any(|s| s.start == point(0, 0) && s.end == point(2, 0))
        );
    }

    #[test]
    fn canonical_ring_removes_many_collinear_vertices() {
        let mut ring: Ring = (0..100).map(|x| Vec2::new(f64::from(x), 0.0)).collect();
        ring.extend([Vec2::new(99.0, 2.0), Vec2::new(0.0, 2.0)]);
        let area = Area::from_rings(&[ring], FillRule::NonZero).unwrap();
        assert_eq!(area.pieces[0].outer.len(), 4);
        assert_eq!(area.area(), 198.0);
    }

    #[test]
    fn snapped_crossings_need_one_pass() {
        let segment = |a, b| GridSegment {
            start: a,
            end: b,
            forward: true,
            group: 0,
        };
        let point = |x, y| GridPoint { x, y };
        // Before the snap rounding these segments needed a second pass.
        let segments = vec![
            segment(point(0, 0), point(7, 1)),
            segment(point(2, 9), point(6, 1)),
            segment(point(3, 2), point(5, 8)),
            segment(point(5, 0), point(9, 9)),
        ];
        let once = split_segments(&segments);
        assert_eq!(split_segments(&once), once);
        assert!(once.iter().all(|edge| edge.start < edge.end));
    }

    #[test]
    fn winding_on_each_side_respects_direction() {
        let windings = |ring: Ring| {
            let segments = split_segments(&grid_segments(&[ring]).unwrap());
            let (edges, left, right) =
                edge_windings(edges_of(&segments), &mut Work::new(Work::DEFAULT_UNITS)).unwrap();
            let e = edges
                .iter()
                .position(|e| e.start.y == 0 && e.end.y == 0)
                .unwrap();
            (left[e][0], right[e][0])
        };
        assert_eq!(windings(square(0.0, 0.0, 1.0)), (1, 0));
        let mut reversed = square(0.0, 0.0, 1.0);
        reversed.reverse();
        assert_eq!(windings(reversed), (-1, 0));
        // A square inside another, both counter-clockwise: the inner edges
        // see 2 on their left, 1 on their right.
        let segments = split_segments(
            &grid_segments(&[square(0.0, 0.0, 4.0), square(1.0, 1.0, 1.0)]).unwrap(),
        );
        let (edges, left, right) =
            edge_windings(edges_of(&segments), &mut Work::new(Work::DEFAULT_UNITS)).unwrap();
        let e = edges
            .iter()
            .position(|e| e.start.y == 1024 && e.end.y == 1024)
            .unwrap();
        assert_eq!((left[e][0], right[e][0]), (2, 1));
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
