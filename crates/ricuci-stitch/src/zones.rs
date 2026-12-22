// SPDX-License-Identifier: AGPL-3.0-or-later
//! Zones of a row fill and the travel between them (ADR 0017, point 5).
//!
//! The scanlines of the rows cut the region into intervals. Intervals linked
//! one to one between neighbouring scanlines form a zone. Every computation
//! here runs in the frame of the rows: rows are horizontal.
//!
//! A travel between zones runs only along the rings of the region (outer or
//! holes), where the edge of the fill hides it, or inside zones that are not
//! sewn yet, whose rows cover it later. The search runs on a small graph:
//! the ring vertices, the corners of the zones, the rows at the ends of the
//! zones and the shortest paths inside each zone.

use crate::{StitchError, Vec2, ties};
use ricuci_geom::{bounds, sin_cos_deg};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

/// Work allowed to one fill, in units of about one elementary step of a
/// few nanoseconds: a vertex of a polygon checked against an edge, a row end
/// in a window, a vertex of a hull. Steps that cost more count more units:
/// [`STEP`], [`POP`], [`ALLOCATION`]. Beyond the budget the fill fails with
/// [`StitchError::TooLarge`]: inside a connected piece there is never a jump
/// (ADR 0017, point 5). The units depend only on the shape and the
/// parameters, never on the time (ADR 0006, ADR 0018), and the budget runs
/// out in half a second at most (release builds, 2026). The heaviest shape
/// of the tests, a comb of 1249 teeth thinner than the rows, uses 55 % of it
/// in 0.24 s; the other shapes less than 2 %.
pub(crate) const WORK_BUDGET: usize = 100_000_000;

/// Units of a step with a division or a few comparisons: a portal, a step
/// of a funnel, a link of a search, a vertex of a ring.
pub(crate) const STEP: usize = 4;

/// Units of a crossing of a scanline: its division, its place in the sorted
/// crossings, its row.
const CROSSING: usize = 2 * STEP;

/// Units of a node taken from the heap of a search.
const POP: usize = 16;

/// Units of a step that allocates: a scanline, a portal with ring vertices
/// between its rows, a zone in the plan or in the underlay, a row of a
/// simple fill.
pub(crate) const ALLOCATION: usize = 64;

/// Units of a zone in the travel graph: its corners, its links to the zones
/// next to it and their paths.
const GRAPH_ZONE: usize = 8 * ALLOCATION;

/// Work left to one fill. Past it, [`StitchError::TooLarge`].
pub(crate) struct Budget {
    left: usize,
}

impl Budget {
    pub(crate) fn new(work: usize) -> Self {
        Self { left: work }
    }

    /// Spend `work` units.
    pub(crate) fn spend(&mut self, work: usize) -> Result<(), StitchError> {
        if work > self.left {
            self.left = 0;
            Err(StitchError::TooLarge)
        } else {
            self.left -= work;
            Ok(())
        }
    }

    /// Spend `count` steps of `units` units each.
    pub(crate) fn spend_each(&mut self, count: usize, units: usize) -> Result<(), StitchError> {
        self.spend(count.saturating_mul(units))
    }

    pub(crate) fn left(&self) -> usize {
        self.left
    }
}

/// Cost factor of a row of a sewn zone. Such a row is used only when the
/// rings and the zones not sewn yet give no route.
const SEWN_ROW_PENALTY: f64 = 16.0;

/// Where a row meets a ring: edge `edge` goes from point `edge` to point
/// `edge + 1` of the closed ring `ring` (0 = outer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    pub(crate) ring: usize,
    pub(crate) edge: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Row {
    pub(crate) y: f64,
    pub(crate) left: f64,
    pub(crate) right: f64,
    pub(crate) index: usize,
    pub(crate) left_at: Anchor,
    pub(crate) right_at: Anchor,
}

/// The ring with its first point repeated at the end.
pub(crate) fn closed(ring: &[Vec2]) -> Vec<Vec2> {
    let mut result = ring.to_vec();
    if let (Some(first), Some(last)) = (ring.first(), ring.last())
        && first != last
    {
        result.push(*first);
    }
    result
}

/// A ring edge that crosses some scanlines.
struct Edge {
    low: f64,
    high: f64,
    a: Vec2,
    b: Vec2,
    at: Anchor,
}

/// Adjacency at split and merge boundaries, ordered by zone index.
pub(crate) fn adjacency(zones: &[Vec<Row>]) -> Vec<Vec<usize>> {
    let mut starts: BTreeMap<usize, Vec<(Row, usize)>> = BTreeMap::new();
    let mut ends: BTreeMap<usize, Vec<(Row, usize)>> = BTreeMap::new();
    for (id, zone) in zones.iter().enumerate() {
        if let (Some(first), Some(last)) = (zone.first(), zone.last()) {
            starts.entry(first.index).or_default().push((*first, id));
            ends.entry(last.index).or_default().push((*last, id));
        }
    }
    let mut graph = vec![Vec::new(); zones.len()];
    for (index, earlier) in &mut ends {
        let Some(next_index) = index.checked_add(1) else {
            continue;
        };
        let Some(later) = starts.get_mut(&next_index) else {
            continue;
        };
        earlier.sort_by(|a, b| a.0.left.total_cmp(&b.0.left));
        later.sort_by(|a, b| a.0.left.total_cmp(&b.0.left));
        let mut first = 0;
        for &(row, a) in earlier.iter() {
            while first < later.len() && later[first].0.right < row.left {
                first += 1;
            }
            let mut j = first;
            while j < later.len() && later[j].0.left <= row.right {
                let b = later[j].1;
                if a != b {
                    graph[a].push(b);
                    graph[b].push(a);
                }
                j += 1;
            }
        }
    }
    for neighbors in &mut graph {
        neighbors.sort_unstable();
        neighbors.dedup();
    }
    graph
}

/// Farthest the lowest point of a region can be from a row of the grid of
/// another region and still count as on it, mm: two cells of the boolean
/// grid, where the vertices of a cut piece are rounded.
const GRID_SNAP_MM: f64 = 2.0 * ricuci_geom::GRID_MM;

/// Height of the first scanline of a region whose lowest point is at `min`:
/// `min` itself or, with `base`, the first line at or above `min` of the
/// grid of `spacing` through `base` (ADR 0022, point 4).
pub(crate) fn first_row(min: f64, spacing: f64, base: Option<f64>) -> f64 {
    let Some(base) = base else {
        return min;
    };
    let steps = (min - base) / spacing;
    if (steps - steps.round()).abs() * spacing <= GRID_SNAP_MM {
        min
    } else {
        base + steps.ceil() * spacing
    }
}

/// A split or merge terminates every involved zone; one-to-one links extend it.
///
/// The first scanline is at [`first_row`].
///
/// The crossings of every scanline come from the edges that span it, kept in
/// a sweep: each edge enters and leaves the sweep once. The value of a
/// crossing is the one of `ricuci_geom::horizontal_intersections`. The work
/// is the edges plus, on every scanline, the edges that span it.
pub(crate) fn decompose(
    outer: &[Vec2],
    holes: &[Vec<Vec2>],
    spacing: f64,
    compensation: f64,
    base: Option<f64>,
    budget: &mut Budget,
) -> Result<Vec<Vec<Row>>, StitchError> {
    let (min, max) = bounds(outer).ok_or(StitchError::EmptyGeometry)?;
    let start = first_row(min.y, spacing, base);
    let count = ((max.y - start) / spacing).floor();
    if !count.is_finite() || count > 1_000_000.0 {
        return Err(StitchError::TooLarge);
    }
    let rings: Vec<Vec<Vec2>> = std::iter::once(outer)
        .chain(holes.iter().map(Vec::as_slice))
        .map(closed)
        .collect();
    let mut edges = Vec::new();
    for (ring, points) in rings.iter().enumerate() {
        if points.len() < 4 {
            continue;
        }
        for (edge, w) in points.windows(2).enumerate() {
            let (low, high) = if w[0].y <= w[1].y {
                (w[0].y, w[1].y)
            } else {
                (w[1].y, w[0].y)
            };
            if low < high {
                edges.push(Edge {
                    low,
                    high,
                    a: w[0],
                    b: w[1],
                    at: Anchor { ring, edge },
                });
            }
        }
    }
    budget.spend_each(1 + edges.len(), STEP)?;
    edges.sort_by(|p, q| {
        p.low
            .total_cmp(&q.low)
            .then(p.at.ring.cmp(&q.at.ring))
            .then(p.at.edge.cmp(&q.at.edge))
    });
    // The active edges stay in the order of their crossings on the previous
    // scanline: edges of a region do not cross, so the sort below finds them
    // almost sorted. The order of the crossings is total, so the result does
    // not depend on it.
    let mut active: Vec<usize> = Vec::new();
    let mut entering = 0;
    let mut crossings: Vec<(f64, Anchor, usize)> = Vec::new();
    let mut zones: Vec<Vec<Row>> = Vec::new();
    let mut previous: Vec<(Row, usize)> = Vec::new();
    let mut total_rows = 0usize;
    for index in 0..=count as usize {
        let y = start + index as f64 * spacing;
        while entering < edges.len() && edges[entering].low <= y {
            active.push(entering);
            entering += 1;
        }
        budget.spend(
            ALLOCATION.saturating_add(CROSSING.saturating_mul(active.len() + previous.len())),
        )?;
        active.retain(|&i| y < edges[i].high);
        crossings.clear();
        crossings.extend(active.iter().map(|&i| {
            let e = &edges[i];
            (
                e.a.x + (y - e.a.y) * (e.b.x - e.a.x) / (e.b.y - e.a.y),
                e.at,
                i,
            )
        }));
        crossings.sort_by(|p, q| {
            p.0.total_cmp(&q.0)
                .then(p.1.ring.cmp(&q.1.ring))
                .then(p.1.edge.cmp(&q.1.edge))
        });
        active.clear();
        active.extend(crossings.iter().map(|crossing| crossing.2));
        let current: Vec<Row> = crossings
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|pair| {
                (pair[1].0 > pair[0].0).then_some(Row {
                    y,
                    left: pair[0].0 - compensation,
                    right: pair[1].0 + compensation,
                    index,
                    left_at: pair[0].1,
                    right_at: pair[1].1,
                })
            })
            .collect();
        total_rows = total_rows.saturating_add(current.len());
        if total_rows > crate::MAX_STITCHES as usize {
            return Err(StitchError::TooLarge);
        }
        // Both scanlines are ordered by x. Sweep their overlapping intervals
        // once instead of comparing every row with every other row.
        let mut previous_links = vec![0usize; previous.len()];
        let mut current_links = vec![0usize; current.len()];
        let mut only_previous = vec![0usize; current.len()];
        let mut first = 0;
        for (i, row) in current.iter().enumerate() {
            while first < previous.len() && previous[first].0.right < row.left {
                first += 1;
            }
            let mut j = first;
            while j < previous.len() && previous[j].0.left <= row.right {
                previous_links[j] += 1;
                current_links[i] += 1;
                only_previous[i] = j;
                j += 1;
            }
        }
        let mut next = Vec::with_capacity(current.len());
        for (i, row) in current.iter().enumerate() {
            let candidate = only_previous[i];
            let zone = if current_links[i] == 1
                && previous_links[candidate] == 1
                && sides_joined(&rings, &previous[candidate].0, row)
            {
                previous[candidate].1
            } else {
                zones.push(Vec::new());
                zones.len() - 1
            };
            zones[zone].push(*row);
            next.push((*row, zone));
        }
        previous = next;
    }
    Ok(zones)
}

/// Whether the sides of two rows on neighbouring scanlines are joined by
/// their rings without leaving the strip between the scanlines. Rows that
/// overlap in x are not always joined: between two thin teeth, thinner than
/// the row spacing, the strip is empty.
fn sides_joined(rings: &[Vec<Vec2>], below: &Row, above: &Row) -> bool {
    [
        (below.left_at, above.left_at),
        (below.right_at, above.right_at),
    ]
    .into_iter()
    .all(|(from, to)| {
        from.ring == to.ring
            && rings
                .get(from.ring)
                .is_some_and(|ring| joined(ring, from.edge, to.edge, below.y, above.y))
    })
}

/// Whether the closed `ring` goes from edge `from` to edge `to`, one way or
/// the other, with every vertex in between at a height from `low` to
/// `high`. Each way stops at the first vertex outside.
fn joined(ring: &[Vec2], from: usize, to: usize, low: f64, high: f64) -> bool {
    let edges = ring.len().saturating_sub(1);
    if from == to {
        return true;
    }
    if from >= edges || to >= edges {
        return false;
    }
    let inside = |k: usize| low <= ring[k].y && ring[k].y <= high;
    let mut k = from;
    for _ in 0..edges {
        k = (k + 1) % edges;
        if !inside(k) {
            break;
        }
        if k == to {
            return true;
        }
    }
    let stop = (to + 1) % edges;
    let mut k = from;
    for _ in 0..edges {
        if !inside(k) {
            return false;
        }
        if k == stop {
            return true;
        }
        k = (k + edges - 1) % edges;
    }
    false
}

/// Twice the signed area of the triangle: positive when `c` lies left of
/// the line from `a` to `b`.
fn turn(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b - a).cross(c - a)
}

/// Horizontal portals of a zone strictly between the heights `low` and
/// `high`, bottom to top, as `(left, right, y)`: the rows, and between two
/// rows one portal at each ring vertex of the two sides. The corridor then
/// follows the rings, not only the chords between the row ends: a side can
/// turn between two rows, as at the inner corners of a «C».
fn portals(
    rings: &[Ring],
    zone: &[Row],
    low: f64,
    high: f64,
    budget: &mut Budget,
) -> Result<Vec<(f64, f64, f64)>, StitchError> {
    let mut result = Vec::new();
    let start = zone.partition_point(|row| row.y <= low).saturating_sub(1);
    for (k, a) in zone.iter().enumerate().skip(start) {
        if a.y >= high {
            break;
        }
        if a.y > low {
            result.push((a.left, a.right, a.y));
        }
        let Some(b) = zone.get(k + 1) else {
            break;
        };
        if b.y <= low {
            continue;
        }
        // Both sides on the edges of the row ends: no ring vertex between.
        if a.left_at == b.left_at && a.right_at == b.right_at {
            budget.spend(STEP)?;
            continue;
        }
        let left = side(
            rings,
            a.left_at,
            Vec2::new(a.left, a.y),
            b.left_at,
            Vec2::new(b.left, b.y),
        );
        let right = side(
            rings,
            a.right_at,
            Vec2::new(a.right, a.y),
            b.right_at,
            Vec2::new(b.right, b.y),
        );
        let inner = |chain: &[Vec2]| chain.len().saturating_sub(1).max(1);
        let (lv, rv) = (&left[1..inner(&left)], &right[1..inner(&right)]);
        // Each inner vertex looks up the other side: usually none or one.
        let lookups = lv
            .len()
            .saturating_mul(right.len())
            .saturating_add(rv.len().saturating_mul(left.len()));
        budget.spend(ALLOCATION.saturating_add(STEP.saturating_mul(lookups)))?;
        let (mut i, mut j) = (0, 0);
        while i < lv.len() || j < rv.len() {
            let take_left = j >= rv.len() || (i < lv.len() && lv[i].y <= rv[j].y);
            let (l, r, y) = if take_left {
                i += 1;
                (lv[i - 1].x, x_at(&right, lv[i - 1].y), lv[i - 1].y)
            } else {
                j += 1;
                (x_at(&left, rv[j - 1].y), rv[j - 1].x, rv[j - 1].y)
            };
            if low < y && y < high {
                result.push((l, r, y));
            }
        }
    }
    Ok(result)
}

/// A side of a zone between two rows: from one row end to the next along
/// their ring, both included.
fn side(rings: &[Ring], from_at: Anchor, from: Vec2, to_at: Anchor, to: Vec2) -> Vec<Vec2> {
    let mut chain = vec![from];
    chain.extend(along_ring(rings, from_at, from, to_at, to));
    chain
}

/// The x of a chain at height `y`, on its first piece that spans `y`;
/// outside the chain, the x of its end nearest in height.
fn x_at(chain: &[Vec2], y: f64) -> f64 {
    for w in chain.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a.y.min(b.y) <= y && y <= a.y.max(b.y) {
            return if a.y == b.y {
                a.x
            } else {
                a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y)
            };
        }
    }
    match (chain.first(), chain.last()) {
        (Some(first), Some(last)) if (y - first.y).abs() > (y - last.y).abs() => last.x,
        (Some(first), _) => first.x,
        _ => 0.0,
    }
}

/// Shortest path from `from` to `to` inside a zone, both points included,
/// through its portals ("simple stupid funnel"): the path bends only at row
/// ends and ring vertices.
pub(crate) fn funnel(
    rings: &[Ring],
    zone: &[Row],
    from: Vec2,
    to: Vec2,
    budget: &mut Budget,
) -> Result<Vec<Vec2>, StitchError> {
    if from.y > to.y {
        let mut path = funnel(rings, zone, to, from, budget)?;
        path.reverse();
        return Ok(path);
    }
    let rows = portals(rings, zone, from.y, to.y, budget)?;
    funnel_through(&rows, from, to, budget)
}

/// The funnel of [`funnel`] through `rows`, the portals strictly between
/// the heights of `from` and `to`, with `from` not above `to`.
fn funnel_through(
    rows: &[(f64, f64, f64)],
    from: Vec2,
    to: Vec2,
    budget: &mut Budget,
) -> Result<Vec<Vec2>, StitchError> {
    // Walking up, the left side of a portal is its smaller x.
    let portal = |i: usize| match i.checked_sub(1).and_then(|k| rows.get(k)) {
        Some(&(left, right, y)) => (Vec2::new(left, y), Vec2::new(right, y)),
        None if i == 0 => (from, from),
        None => (to, to),
    };
    let count = rows.len() + 2;
    let mut path = vec![from];
    let (mut apex, mut left, mut right) = (from, from, from);
    // Portal index of the current left and right side. A new apex is always
    // a later portal than the previous one, so the loop ends.
    let (mut left_at, mut right_at) = (0, 0);
    let mut i = 1;
    while i < count {
        budget.spend(STEP)?;
        let (l, r) = portal(i);
        if turn(apex, right, r) >= 0.0 {
            if apex == right || turn(apex, left, r) < 0.0 {
                right = r;
                right_at = i;
            } else {
                // The right side crosses the left one: its end is a bend.
                path.push(left);
                apex = left;
                right = left;
                right_at = left_at;
                i = left_at + 1;
                continue;
            }
        }
        if turn(apex, left, l) <= 0.0 {
            if apex == left || turn(apex, right, l) > 0.0 {
                left = l;
                left_at = i;
            } else {
                path.push(right);
                apex = right;
                left = right;
                left_at = right_at;
                i = right_at + 1;
                continue;
            }
        }
        i += 1;
    }
    if path.last() != Some(&to) {
        path.push(to);
    }
    Ok(path)
}

/// A closed ring in the frame of the rows, with the length along the ring
/// at each of its points.
pub(crate) struct Ring {
    pub(crate) points: Vec<Vec2>,
    lengths: Vec<f64>,
}

impl Ring {
    pub(crate) fn new(points: Vec<Vec2>) -> Self {
        let mut lengths = Vec::with_capacity(points.len());
        let mut total = 0.0;
        lengths.push(total);
        for w in points.windows(2) {
            total += w[0].distance(w[1]);
            lengths.push(total);
        }
        Self { points, lengths }
    }

    fn length(&self) -> f64 {
        self.lengths.last().copied().unwrap_or(0.0)
    }

    /// Length along the ring of a point on edge `edge`.
    fn position(&self, edge: usize, point: Vec2) -> Option<f64> {
        Some(self.lengths.get(edge)? + self.points.get(edge)?.distance(point))
    }
}

/// Route along one ring, the shorter way, from `from` on the edge of
/// `from_at` to `to` on the edge of `to_at`: the ring vertices in between,
/// then `to`. On different rings or on the same edge, `to` alone.
pub(crate) fn along_ring(
    rings: &[Ring],
    from_at: Anchor,
    from: Vec2,
    to_at: Anchor,
    to: Vec2,
) -> Vec<Vec2> {
    let Some(ring) = rings.get(from_at.ring) else {
        return vec![to];
    };
    let edges = ring.points.len().saturating_sub(1);
    if from_at.ring != to_at.ring
        || from_at.edge == to_at.edge
        || from_at.edge >= edges
        || to_at.edge >= edges
    {
        return vec![to];
    }
    let (Some(start), Some(end)) = (
        ring.position(from_at.edge, from),
        ring.position(to_at.edge, to),
    ) else {
        return vec![to];
    };
    let total = ring.length();
    let forward = if end >= start {
        end - start
    } else {
        total - start + end
    };
    let mut path = Vec::new();
    let mut k = from_at.edge;
    if forward <= total - forward {
        for _ in 0..edges {
            k = (k + 1) % edges;
            path.push(ring.points[k]);
            if k == to_at.edge {
                break;
            }
        }
    } else {
        let stop = (to_at.edge + 1) % edges;
        for _ in 0..edges {
            path.push(ring.points[k]);
            if k == stop {
                break;
            }
            k = (k + edges - 1) % edges;
        }
    }
    path.push(to);
    path
}

/// How a link of the travel graph may be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Via {
    /// Along a ring: always.
    Ring,
    /// Inside the zone, while it is not sewn.
    Inside(usize),
    /// Along a row of the zone, while it is not sewn; at a high cost after.
    Row(usize),
}

struct Link {
    to: usize,
    length: f64,
    via: Via,
    /// Points between the two nodes.
    path: Vec<Vec2>,
}

/// Corners `0` and `1` are the left and right end of the first row of a
/// zone, `2` and `3` those of its last row.
type Corners = [usize; 4];

#[derive(Default)]
struct Graph {
    points: Vec<Vec2>,
    links: Vec<Vec<Link>>,
    corner_of: Vec<Option<(usize, usize)>>,
    corners: Vec<Corners>,
    entry: usize,
}

impl Graph {
    fn node(&mut self, point: Vec2) -> usize {
        self.points.push(point);
        self.links.push(Vec::new());
        self.corner_of.push(None);
        self.points.len() - 1
    }

    fn link(&mut self, a: usize, b: usize, via: Via, path: Vec<Vec2>) {
        if a == b {
            return;
        }
        let mut length = 0.0;
        let mut previous = self.points[a];
        for &point in path.iter().chain(std::iter::once(&self.points[b])) {
            length += previous.distance(point);
            previous = point;
        }
        let back: Vec<Vec2> = path.iter().rev().copied().collect();
        self.links[a].push(Link {
            to: b,
            length,
            via,
            path,
        });
        self.links[b].push(Link {
            to: a,
            length,
            via,
            path: back,
        });
    }

    /// A node on a ring edge, recorded with its parameter along the edge.
    fn on_ring(
        &mut self,
        rings: &[Ring],
        on_edges: &mut Vec<(Anchor, f64, usize)>,
        point: Vec2,
        at: Anchor,
    ) -> usize {
        let node = self.node(point);
        let edge = rings.get(at.ring).and_then(|ring| {
            Some((
                *ring.points.get(at.edge)?,
                *ring.points.get(at.edge.checked_add(1)?)?,
            ))
        });
        if let Some((a, b)) = edge {
            let d = b - a;
            let length = d.length_squared();
            let t = if length > 0.0 {
                (point - a).dot(d) / length
            } else {
                0.0
            };
            on_edges.push((at, t, node));
        }
        node
    }

    fn build(
        rings: &[Ring],
        zones: &[Vec<Row>],
        entry: Vec2,
        entry_edge: usize,
        budget: &mut Budget,
    ) -> Result<Self, StitchError> {
        let ring_vertices = rings.iter().map(|ring| ring.points.len()).sum::<usize>();
        budget.spend_each(ring_vertices, STEP)?;
        budget.spend_each(zones.len(), GRAPH_ZONE)?;
        let mut graph = Self::default();
        let mut vertices = Vec::with_capacity(rings.len());
        for ring in rings {
            vertices.push(graph.points.len());
            for &point in &ring.points[..ring.points.len().saturating_sub(1)] {
                graph.node(point);
            }
        }
        let mut on_edges: Vec<(Anchor, f64, usize)> = Vec::new();
        for (zone_id, zone) in zones.iter().enumerate() {
            let (Some(first), Some(last)) = (zone.first(), zone.last()) else {
                return Err(StitchError::EmptyGeometry);
            };
            let mut corner = |graph: &mut Self, x: f64, row: &Row, at: Anchor| {
                graph.on_ring(rings, &mut on_edges, Vec2::new(x, row.y), at)
            };
            let fl = corner(&mut graph, first.left, first, first.left_at);
            let fr = corner(&mut graph, first.right, first, first.right_at);
            let (ll, lr) = if zone.len() > 1 {
                (
                    corner(&mut graph, last.left, last, last.left_at),
                    corner(&mut graph, last.right, last, last.right_at),
                )
            } else {
                (fl, fr)
            };
            for (index, node) in [fl, fr, ll, lr].into_iter().enumerate() {
                if graph.corner_of[node].is_none() {
                    graph.corner_of[node] = Some((zone_id, index));
                }
            }
            graph.corners.push([fl, fr, ll, lr]);
        }
        let entry_at = Anchor {
            ring: 0,
            edge: entry_edge,
        };
        graph.entry = graph.on_ring(rings, &mut on_edges, entry, entry_at);
        on_edges.sort_by(|p, q| {
            p.0.ring
                .cmp(&q.0.ring)
                .then(p.0.edge.cmp(&q.0.edge))
                .then(p.1.total_cmp(&q.1))
                .then(p.2.cmp(&q.2))
        });
        let mut inserted = on_edges.iter().peekable();
        for (ring_id, ring) in rings.iter().enumerate() {
            let mut sequence = Vec::new();
            for edge in 0..ring.points.len().saturating_sub(1) {
                sequence.push(vertices[ring_id] + edge);
                while let Some(&&(at, _, node)) = inserted.peek() {
                    if at.ring != ring_id || at.edge != edge {
                        break;
                    }
                    sequence.push(node);
                    inserted.next();
                }
            }
            // Anchors past the last edge of the ring, if any, stay apart.
            while inserted
                .peek()
                .is_some_and(|&&(at, _, _)| at.ring == ring_id)
            {
                inserted.next();
            }
            for w in sequence.windows(2) {
                graph.link(w[0], w[1], Via::Ring, Vec::new());
            }
            if sequence.len() > 2
                && let (Some(&first), Some(&last)) = (sequence.first(), sequence.last())
            {
                graph.link(last, first, Via::Ring, Vec::new());
            }
        }
        for (zone_id, zone) in zones.iter().enumerate() {
            let [fl, fr, ll, lr] = graph.corners[zone_id];
            graph.link(fl, fr, Via::Row(zone_id), Vec::new());
            if let (Some(first), Some(last)) = (zone.first(), zone.last())
                && zone.len() > 1
            {
                graph.link(ll, lr, Via::Row(zone_id), Vec::new());
                // The four paths cross the same portals, from the first row
                // to the last one.
                let corridor = portals(rings, zone, first.y, last.y, budget)?;
                for (a, b) in [(fl, ll), (fl, lr), (fr, ll), (fr, lr)] {
                    let path = funnel_through(&corridor, graph.points[a], graph.points[b], budget)?;
                    let inner = path
                        .get(1..path.len().saturating_sub(1))
                        .unwrap_or(&[])
                        .to_vec();
                    graph.link(a, b, Via::Inside(zone_id), inner);
                }
            }
        }
        // Across the boundary between a zone and the next one above: a step
        // of one row spacing from a corner to the facing row, then along it.
        for (below, neighbors) in adjacency(zones).iter().enumerate() {
            for &above in neighbors {
                let (Some(&top), Some(&bottom)) = (zones[below].last(), zones[above].first())
                else {
                    continue;
                };
                if top.index.checked_add(1) != Some(bottom.index) {
                    continue;
                }
                let [_, _, ll, lr] = graph.corners[below];
                let [fl, fr, _, _] = graph.corners[above];
                for (corner, row, ends, zone) in [
                    (ll, bottom, [fl, fr], above),
                    (lr, bottom, [fl, fr], above),
                    (fl, top, [ll, lr], below),
                    (fr, top, [ll, lr], below),
                ] {
                    let x = graph.points[corner].x;
                    if row.left <= x && x <= row.right {
                        for end in ends {
                            graph.link(corner, end, Via::Row(zone), vec![Vec2::new(x, row.y)]);
                        }
                    }
                }
            }
        }
        Ok(graph)
    }

    fn unsewn_corner(&self, node: usize, sewn: &[bool]) -> bool {
        self.corner_of[node].is_some_and(|(zone, _)| !sewn[zone])
    }
}

#[derive(Clone, Copy, Debug)]
struct Queued {
    cost: f64,
    node: usize,
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Queued {}

impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Queued {
    /// Reversed: the heap gives the lowest cost first, then the lowest node.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.node.cmp(&self.node))
    }
}

/// Dijkstra on the travel graph, with the work counted against the budget.
struct Search {
    cost: Vec<f64>,
    back: Vec<(usize, usize)>,
    touched: Vec<usize>,
    heap: BinaryHeap<Queued>,
}

impl Search {
    fn new(nodes: usize) -> Self {
        Self {
            cost: vec![f64::INFINITY; nodes],
            back: vec![(usize::MAX, 0); nodes],
            touched: Vec::new(),
            heap: BinaryHeap::new(),
        }
    }

    /// The nearest node accepted by `target`, if any can be reached.
    fn run(
        &mut self,
        graph: &Graph,
        from: usize,
        sewn: &[bool],
        fallback: bool,
        budget: &mut Budget,
        mut target: impl FnMut(usize) -> bool,
    ) -> Result<Option<usize>, StitchError> {
        budget.spend_each(1 + self.touched.len(), STEP)?;
        for &node in &self.touched {
            self.cost[node] = f64::INFINITY;
            self.back[node] = (usize::MAX, 0);
        }
        self.touched.clear();
        self.heap.clear();
        self.cost[from] = 0.0;
        self.touched.push(from);
        self.heap.push(Queued {
            cost: 0.0,
            node: from,
        });
        while let Some(Queued { cost, node }) = self.heap.pop() {
            if cost > self.cost[node] {
                continue;
            }
            budget.spend(POP)?;
            if target(node) {
                return Ok(Some(node));
            }
            for (i, link) in graph.links[node].iter().enumerate() {
                let length = match link.via {
                    Via::Ring => link.length,
                    Via::Inside(zone) | Via::Row(zone) if !sewn[zone] => link.length,
                    Via::Row(_) if fallback => link.length * SEWN_ROW_PENALTY,
                    _ => continue,
                };
                budget.spend(STEP)?;
                let next = cost + length;
                if next < self.cost[link.to] {
                    if self.cost[link.to] == f64::INFINITY {
                        self.touched.push(link.to);
                    }
                    self.cost[link.to] = next;
                    self.back[link.to] = (node, i);
                    self.heap.push(Queued {
                        cost: next,
                        node: link.to,
                    });
                }
            }
        }
        Ok(None)
    }

    /// Points of the route found by the last run, without `from`.
    fn path(&self, graph: &Graph, from: usize, to: usize) -> Vec<Vec2> {
        let mut chain = Vec::new();
        let mut node = to;
        while node != from && chain.len() < graph.points.len() {
            let (previous, link) = self.back[node];
            if previous == usize::MAX {
                break;
            }
            chain.push((previous, link));
            node = previous;
        }
        let mut points = Vec::new();
        for &(previous, link) in chain.iter().rev() {
            let link = &graph.links[previous][link];
            points.extend_from_slice(&link.path);
            points.push(graph.points[link.to]);
        }
        points
    }
}

/// The corner where a zone of `rows` rows ends when it starts at `corner`.
pub(crate) fn exit_corner(rows: usize, corner: usize) -> usize {
    let reverse = corner >= 2;
    let left = corner.is_multiple_of(2);
    let exit_left = if rows % 2 == 1 { !left } else { left };
    (if reverse { 0 } else { 2 }) + usize::from(!exit_left)
}

/// One zone of the plan: the travel from the end of the previous zone (or
/// from the entry) to the corner where the zone starts.
#[derive(Clone, Debug)]
pub(crate) struct Step {
    pub(crate) zone: usize,
    /// Starting corner: rows from the last one when `corner >= 2`; the first
    /// row from its left end when `corner` is even.
    pub(crate) corner: usize,
    /// Route points after the previous position, ending at the corner.
    pub(crate) travel: Vec<Vec2>,
}

/// Order of the zones and travel between them.
///
/// The next zone is an unsewn zone across the row where the last zone ended,
/// if one can be reached; otherwise the nearest unsewn zone that can be
/// reached. A route uses rings and unsewn zones; only when none exists, the
/// rows of sewn zones too, at a high cost.
pub(crate) fn plan(
    rings: &[Ring],
    zones: &[Vec<Row>],
    entry: Vec2,
    entry_edge: usize,
    budget: &mut Budget,
) -> Result<Vec<Step>, StitchError> {
    let exits = |zone: usize, corner: usize| exit_corner(zones[zone].len(), corner);
    plan_with(rings, zones, entry, entry_edge, &exits, budget)
}

/// As [`plan`], for zones that do not end where the rows of a fill do:
/// `exits` gives the corner where a zone ends when it starts at a corner.
pub(crate) fn plan_with(
    rings: &[Ring],
    zones: &[Vec<Row>],
    entry: Vec2,
    entry_edge: usize,
    exits: &dyn Fn(usize, usize) -> usize,
    budget: &mut Budget,
) -> Result<Vec<Step>, StitchError> {
    let graph = Graph::build(rings, zones, entry, entry_edge, budget)?;
    let adjacent = adjacency(zones);
    let mut reach = Reach::new(rings.len(), zones, &adjacent);
    let mut search = Search::new(graph.points.len());
    let mut sewn = vec![false; zones.len()];
    let mut current = graph.entry;
    let mut exit: Option<(usize, usize)> = None;
    let mut steps = Vec::with_capacity(zones.len());
    for _ in 0..zones.len() {
        budget.spend(ALLOCATION)?;
        let mut targets = Vec::new();
        if let Some((zone, corner)) = exit {
            let at_last = corner >= 2;
            for &other in &adjacent[zone] {
                let faces = if at_last {
                    zones[zone].last().map(|row| row.index + 1)
                        == zones[other].first().map(|row| row.index)
                } else {
                    zones[other].last().map(|row| row.index + 1)
                        == zones[zone].first().map(|row| row.index)
                };
                if !sewn[other] && faces {
                    let c = graph.corners[other];
                    targets.extend(if at_last { [c[0], c[1]] } else { [c[2], c[3]] });
                }
            }
        }
        // A start is safe when, from the ring where the zone ends, every
        // other unsewn zone can still be reached.
        let mut safe = |node: usize| {
            graph.corner_of[node].is_some_and(|(zone, corner)| {
                !sewn[zone] && reach.keeps_all(zones, zone, exits(zone, corner))
            })
        };
        let mut found = None;
        if !targets.is_empty() {
            found = search.run(&graph, current, &sewn, false, budget, |node| {
                targets.contains(&node) && safe(node)
            })?;
        }
        if found.is_none() {
            found = search.run(&graph, current, &sewn, false, budget, &mut safe)?;
        }
        if !targets.is_empty() && found.is_none() {
            found = search.run(&graph, current, &sewn, false, budget, |node| {
                targets.contains(&node)
            })?;
        }
        for fallback in [false, true] {
            if found.is_none() {
                found = search.run(&graph, current, &sewn, fallback, budget, |node| {
                    graph.unsewn_corner(node, &sewn)
                })?;
            }
        }
        budget.spend(std::mem::take(&mut reach.work))?;
        let (node, travel) = match found {
            Some(node) => (node, search.path(&graph, current, node)),
            None => {
                // Pieces that do not touch: a straight travel, never a jump.
                let zone = sewn
                    .iter()
                    .position(|done| !done)
                    .ok_or(StitchError::EmptyGeometry)?;
                let node = graph.corners[zone][0];
                (node, vec![graph.points[node]])
            }
        };
        let (zone, corner) = graph.corner_of[node].ok_or(StitchError::EmptyGeometry)?;
        sewn[zone] = true;
        reach.count(zone, false);
        let out = exits(zone, corner);
        current = graph.corners[zone][out];
        exit = Some((zone, out));
        steps.push(Step {
            zone,
            corner,
            travel,
        });
    }
    Ok(steps)
}

/// Which rings the unsewn zones join. A zone joins the rings it touches, by
/// its sides or by a step across a row from the corner of a neighbour; two
/// rings joined this way are joined in the travel graph too, and from a ring
/// every zone that touches it can be reached.
struct Reach {
    touch: Vec<Vec<usize>>,
    /// For each ring, the other rings and how many unsewn zones join them.
    links: Vec<Vec<(usize, usize)>>,
    /// For each ring, how many unsewn zones touch it.
    open: Vec<usize>,
    seen: Vec<usize>,
    stamp: usize,
    queue: Vec<usize>,
    work: usize,
}

impl Reach {
    fn new(rings: usize, zones: &[Vec<Row>], adjacent: &[Vec<usize>]) -> Self {
        let mut touch: Vec<Vec<usize>> = zones
            .iter()
            .map(|zone| {
                zone.first()
                    .into_iter()
                    .chain(zone.last())
                    .flat_map(|row| [row.left_at.ring, row.right_at.ring])
                    .collect()
            })
            .collect();
        for (below, neighbors) in adjacent.iter().enumerate() {
            for &above in neighbors {
                let (Some(&top), Some(&bottom)) = (zones[below].last(), zones[above].first())
                else {
                    continue;
                };
                if top.index.checked_add(1) != Some(bottom.index) {
                    continue;
                }
                for (x, ring, row, zone) in [
                    (top.left, top.left_at.ring, bottom, above),
                    (top.right, top.right_at.ring, bottom, above),
                    (bottom.left, bottom.left_at.ring, top, below),
                    (bottom.right, bottom.right_at.ring, top, below),
                ] {
                    if row.left <= x && x <= row.right {
                        touch[zone].push(ring);
                    }
                }
            }
        }
        for list in &mut touch {
            list.retain(|&ring| ring < rings);
            list.sort_unstable();
            list.dedup();
        }
        let mut reach = Self {
            touch,
            links: vec![Vec::new(); rings],
            open: vec![0; rings],
            seen: vec![0; rings],
            stamp: 0,
            queue: Vec::new(),
            work: 0,
        };
        for zone in 0..zones.len() {
            reach.count(zone, true);
        }
        reach
    }

    /// Add or remove one unsewn zone from the counts.
    fn count(&mut self, zone: usize, add: bool) {
        let rings = &self.touch[zone];
        for (i, &a) in rings.iter().enumerate() {
            self.work += 1;
            self.open[a] = if add {
                self.open[a] + 1
            } else {
                self.open[a].saturating_sub(1)
            };
            for &b in &rings[i + 1..] {
                for (from, to) in [(a, b), (b, a)] {
                    let list = &mut self.links[from];
                    self.work += list.len();
                    match list.iter_mut().find(|(other, _)| *other == to) {
                        Some((_, n)) if add => *n += 1,
                        Some((_, n)) => *n = n.saturating_sub(1),
                        None if add => list.push((to, 1)),
                        None => {}
                    }
                }
            }
        }
    }

    /// Whether, once `zone` is sewn up to its corner `out`, every other
    /// unsewn zone can be reached from the ring where it ends.
    fn keeps_all(&mut self, zones: &[Vec<Row>], zone: usize, out: usize) -> bool {
        let rows = &zones[zone];
        let row = if out >= 2 { rows.last() } else { rows.first() };
        let Some(row) = row else {
            return false;
        };
        let start = if out.is_multiple_of(2) {
            row.left_at.ring
        } else {
            row.right_at.ring
        };
        if start >= self.open.len() {
            return false;
        }
        self.count(zone, false);
        self.stamp += 1;
        self.queue.clear();
        self.queue.push(start);
        self.seen[start] = self.stamp;
        while let Some(ring) = self.queue.pop() {
            for &(next, joined) in &self.links[ring] {
                self.work += 1;
                if joined > 0 && self.seen[next] != self.stamp {
                    self.seen[next] = self.stamp;
                    self.queue.push(next);
                }
            }
        }
        self.work += self.open.len();
        let all =
            (0..self.open.len()).all(|ring| self.open[ring] == 0 || self.seen[ring] == self.stamp);
        self.count(zone, true);
        all
    }
}

/// Zones, rings and plan of a fill, in the frame of the rows.
pub(crate) struct Layout {
    pub(crate) sin: f64,
    pub(crate) cos: f64,
    pub(crate) rings: Vec<Ring>,
    pub(crate) zones: Vec<Vec<Row>>,
    /// Entry on the outer ring, in the frame of the region.
    pub(crate) entry: Vec2,
    /// Direction of the outer edge at the entry, in the frame of the region.
    pub(crate) entry_direction: Vec2,
    pub(crate) steps: Vec<Step>,
}

/// Zones of the region `outer` minus `holes` for rows at `angle_deg`,
/// `spacing` apart, and the plan to sew them; `base` as in [`first_row`].
pub(crate) fn layout(
    outer: &[Vec2],
    holes: &[Vec<Vec2>],
    angle_deg: f64,
    spacing: f64,
    base: Option<f64>,
    budget: &mut Budget,
) -> Result<Layout, StitchError> {
    let (sin, cos) = sin_cos_deg(angle_deg);
    let vertices = holes
        .iter()
        .map(Vec::len)
        .fold(outer.len(), usize::saturating_add);
    budget.spend_each(1usize.saturating_add(vertices), STEP)?;
    let outer = closed(outer);
    let (edge, entry) = ties::entry(&outer).ok_or(StitchError::EmptyGeometry)?;
    let entry_direction = outer
        .get(edge + 1)
        .and_then(|&next| (next - entry).normalized())
        .unwrap_or(Vec2::new(1.0, 0.0));
    let rotate = |ring: &[Vec2]| -> Vec<Vec2> {
        closed(ring)
            .iter()
            .map(|point| point.rotated(-sin, cos))
            .collect()
    };
    let points: Vec<Vec<Vec2>> = std::iter::once(outer.as_slice())
        .chain(holes.iter().map(Vec::as_slice))
        .map(rotate)
        .collect();
    let zones = decompose(&points[0], &points[1..], spacing, 0.0, base, budget)?;
    if zones.is_empty() {
        return Err(StitchError::EmptyGeometry);
    }
    let rings: Vec<Ring> = points.into_iter().map(Ring::new).collect();
    let steps = plan(&rings, &zones, entry.rotated(-sin, cos), edge, budget)?;
    Ok(Layout {
        sin,
        cos,
        rings,
        zones,
        entry,
        entry_direction,
        steps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Path, Region};
    use ricuci_geom::{divide_segment, flatten};

    fn ring(points: &[(f64, f64)]) -> Vec<Vec2> {
        let mut result: Vec<_> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        result.push(result[0]);
        result
    }

    #[test]
    fn splits_at_branches_and_merges() {
        let u = ring(&[
            (0., 0.),
            (6., 0.),
            (6., 6.),
            (4., 6.),
            (4., 2.),
            (2., 2.),
            (2., 6.),
            (0., 6.),
        ]);
        assert_eq!(
            decompose(&u, &[], 0.5, 0.0, None, &mut Budget::new(WORK_BUDGET))
                .unwrap()
                .len(),
            3
        );
        let outer = ring(&[(0., 0.), (6., 0.), (6., 6.), (0., 6.)]);
        let hole = ring(&[(2., 2.), (4., 2.), (4., 4.), (2., 4.)]);
        let zones = decompose(
            &outer,
            &[hole],
            0.5,
            0.0,
            None,
            &mut Budget::new(WORK_BUDGET),
        )
        .unwrap();
        assert_eq!(zones.len(), 4);
        assert_eq!(
            adjacency(&zones),
            vec![vec![1, 2], vec![0, 3], vec![0, 3], vec![1, 2]]
        );
        let e = ring(&[
            (0., 0.),
            (6., 0.),
            (6., 1.),
            (2., 1.),
            (2., 2.),
            (6., 2.),
            (6., 3.),
            (2., 3.),
            (2., 4.),
            (6., 4.),
            (6., 5.),
            (0., 5.),
        ]);
        assert_eq!(
            decompose(&e, &[], 0.5, 0.0, None, &mut Budget::new(WORK_BUDGET))
                .unwrap()
                .len(),
            1
        );
        let rotated: Vec<_> = e.iter().map(|p| p.rotated(-1.0, 0.0)).collect();
        assert_eq!(
            decompose(&rotated, &[], 0.5, 0.0, None, &mut Budget::new(WORK_BUDGET))
                .unwrap()
                .len(),
            4
        );
    }

    #[test]
    fn rows_end_on_their_anchored_edges() {
        let outer = ring(&[(0., 0.), (10., 1.), (9., 9.), (1., 10.)]);
        let hole = ring(&[(3., 3.), (6., 4.), (5., 6.)]);
        let rings = [outer.clone(), hole.clone()];
        for zone in decompose(
            &outer,
            &[hole],
            0.3,
            0.0,
            None,
            &mut Budget::new(WORK_BUDGET),
        )
        .unwrap()
        {
            for row in zone {
                for (x, at) in [(row.left, row.left_at), (row.right, row.right_at)] {
                    let (a, b) = (rings[at.ring][at.edge], rings[at.ring][at.edge + 1]);
                    let p = Vec2::new(x, row.y);
                    assert!((b - a).cross(p - a).abs() < 1e-9, "{p:?} off its edge");
                    assert!(row.y >= a.y.min(b.y) && row.y < a.y.max(b.y));
                }
            }
        }
    }

    fn row_at(y: f64, left: f64, right: f64, index: usize) -> Row {
        let at = Anchor { ring: 0, edge: 0 };
        Row {
            y,
            left,
            right,
            index,
            left_at: at,
            right_at: at,
        }
    }

    /// Inside the polygon of the row ends, with a margin.
    fn in_zone(zone: &[Row], p: Vec2) -> bool {
        const EPS: f64 = 1e-6;
        zone.windows(2).any(|w| {
            let (a, b) = (w[0], w[1]);
            if p.y < a.y - EPS || p.y > b.y + EPS {
                return false;
            }
            let t = ((p.y - a.y) / (b.y - a.y)).clamp(0.0, 1.0);
            let left = a.left + (b.left - a.left) * t;
            let right = a.right + (b.right - a.right) * t;
            left - EPS <= p.x && p.x <= right + EPS
        }) || zone
            .iter()
            .any(|r| (p.y - r.y).abs() <= EPS && r.left - EPS <= p.x && p.x <= r.right + EPS)
    }

    #[test]
    fn funnel_bends_at_row_ends_and_stays_inside() {
        // An S: right, then back left.
        let zone: Vec<Row> = (0..=20)
            .map(|k| {
                let y = f64::from(k);
                let shift = if k <= 10 { y } else { 20.0 - y };
                row_at(y, shift, shift + 2.0, k as usize)
            })
            .collect();
        let from = Vec2::new(0.5, 0.0);
        let to = Vec2::new(0.5, 20.0);
        let path = funnel(&[], &zone, from, to, &mut Budget::new(WORK_BUDGET)).unwrap();
        assert_eq!(path.first(), Some(&from));
        assert_eq!(path.last(), Some(&to));
        assert!(path.len() > 2, "the path bends: {path:?}");
        for w in path.windows(2) {
            for k in 0..=100 {
                let p = w[0].lerp(w[1], f64::from(k) / 100.0);
                assert!(in_zone(&zone, p), "{p:?} outside the zone");
            }
        }
        assert_eq!(
            funnel(&[], &zone, to, from, &mut Budget::new(WORK_BUDGET)).unwrap(),
            path.iter().rev().copied().collect::<Vec<_>>()
        );
        // A straight line when it fits.
        let path = funnel(
            &[],
            &zone,
            Vec2::new(1.0, 0.0),
            Vec2::new(10.5, 10.0),
            &mut Budget::new(WORK_BUDGET),
        )
        .unwrap();
        assert_eq!(path.len(), 2);
    }

    #[test]
    fn exit_corner_follows_the_rows() {
        // One row from the left ends on the right of the same row.
        assert_eq!(exit_corner(1, 0), 3);
        // Two rows from the first left: right, then back to the left.
        assert_eq!(exit_corner(2, 0), 2);
        assert_eq!(exit_corner(3, 1), 2);
        // From the last row: the exit is on the first one.
        assert_eq!(exit_corner(4, 3), 1);
        assert_eq!(exit_corner(5, 2), 1);
    }

    /// Point of a corner of a zone.
    fn corner_point(zone: &[Row], corner: usize) -> Vec2 {
        let row = if corner >= 2 {
            zone[zone.len() - 1]
        } else {
            zone[0]
        };
        Vec2::new(
            if corner.is_multiple_of(2) {
                row.left
            } else {
                row.right
            },
            row.y,
        )
    }

    fn rings_of(region: &Region) -> (Vec<Vec2>, Vec<Vec<Vec2>>) {
        let flat = |path: &Path| -> Vec<Vec2> {
            flatten(path, 0.01)
                .unwrap()
                .into_iter()
                .map(|v| v.point)
                .collect()
        };
        (flat(&region.outer), region.holes.iter().map(flat).collect())
    }

    fn ring_distance(rings: &[Ring], p: Vec2) -> f64 {
        rings
            .iter()
            .flat_map(|ring| ring.points.windows(2))
            .map(|w| {
                let d = w[1] - w[0];
                let length = d.length_squared();
                let t = if length > 0.0 {
                    ((p - w[0]).dot(d) / length).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                p.distance(w[0] + d * t)
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Every travel point is within 0.3 mm of the boundary or inside a zone
    /// sewn after it.
    fn assert_hidden(name: &str, region: &Region, angle: f64) {
        let (outer, holes) = rings_of(region);
        let layout = layout(
            &outer,
            &holes,
            angle,
            1.0 / 4.5,
            None,
            &mut Budget::new(WORK_BUDGET),
        )
        .unwrap();
        assert_eq!(layout.steps.len(), layout.zones.len(), "{name}: every zone");
        let mut current = layout.entry.rotated(-layout.sin, layout.cos);
        for (i, step) in layout.steps.iter().enumerate() {
            for &target in &step.travel {
                for p in divide_segment(current, target, 2.5) {
                    let near = ring_distance(&layout.rings, p) < 0.3;
                    let later = layout.steps[i..]
                        .iter()
                        .any(|s| in_zone(&layout.zones[s.zone], p));
                    assert!(
                        near || later,
                        "{name} at {angle}°: travel point {p:?} before zone {} lies on a sewn zone",
                        step.zone
                    );
                }
                current = target;
            }
            let zone = &layout.zones[step.zone];
            let start = corner_point(zone, step.corner);
            assert_eq!(current, start, "{name}: the travel ends at the corner");
            current = corner_point(zone, exit_corner(zone.len(), step.corner));
        }
    }

    fn donut() -> Region {
        Region {
            outer: Path::ellipse(Vec2::ZERO, 30.0, 30.0),
            holes: vec![Path::ellipse(Vec2::ZERO, 15.0, 15.0)],
        }
    }

    fn c_shape() -> Region {
        Region::new(Path::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(60.0, 0.0),
            Vec2::new(60.0, 20.0),
            Vec2::new(20.0, 20.0),
            Vec2::new(20.0, 40.0),
            Vec2::new(60.0, 40.0),
            Vec2::new(60.0, 60.0),
            Vec2::new(0.0, 60.0),
        ]))
    }

    /// The case of the live run: an ellipse with a rectangular hole off the
    /// centre.
    fn ellipse_with_rectangle() -> Region {
        Region {
            outer: Path::ellipse(Vec2::ZERO, 40.0, 25.0),
            holes: vec![Path::rect(Vec2::new(4.0, -6.0), Vec2::new(22.0, 9.0))],
        }
    }

    #[test]
    fn travel_never_crosses_a_sewn_zone() {
        for angle in [0.0, 30.0, 45.0, 90.0, 135.0] {
            assert_hidden("donut", &donut(), angle);
            assert_hidden("C", &c_shape(), angle);
            assert_hidden("ellipse with a rectangle", &ellipse_with_rectangle(), angle);
        }
    }

    /// Ellipse 120 × 80 mm with 18 round holes of radius 6 mm.
    fn ellipse_with_holes() -> Region {
        let holes = (0..18)
            .map(|i| {
                let column = f64::from(i % 6);
                let row = f64::from(i / 6);
                Path::ellipse(
                    Vec2::new(-45.0 + 18.0 * column, -16.0 + 16.0 * row),
                    6.0,
                    6.0,
                )
            })
            .collect();
        Region {
            outer: Path::ellipse(Vec2::ZERO, 60.0, 40.0),
            holes,
        }
    }

    /// Square of 100 mm with 8 × 8 holes, each a 16-sided polygon.
    fn square_with_holes() -> Region {
        let holes = (0..64)
            .map(|i| {
                let center = Vec2::new(
                    6.25 + 12.5 * f64::from(i % 8),
                    6.25 + 12.5 * f64::from(i / 8),
                );
                let points: Vec<Vec2> = (0..16)
                    .map(|k| {
                        let (s, c) = sin_cos_deg(22.5 * f64::from(k));
                        center + Vec2::new(4.0 * c, 4.0 * s)
                    })
                    .collect();
                Path::polygon(&points)
            })
            .collect();
        Region {
            outer: Path::rect(Vec2::ZERO, Vec2::new(100.0, 100.0)),
            holes,
        }
    }

    fn star() -> Region {
        let points: Vec<Vec2> = (0..10)
            .map(|i| {
                let r = if i % 2 == 0 { 25.0 } else { 10.0 };
                let (s, c) = sin_cos_deg(90.0 - 36.0 * f64::from(i));
                Vec2::new(r * c, r * s)
            })
            .collect();
        Region::new(Path::polygon(&points))
    }

    fn two_holes() -> Region {
        Region {
            outer: Path::rect(Vec2::ZERO, Vec2::new(60.0, 30.0)),
            holes: vec![
                Path::rect(Vec2::new(5.0, 5.0), Vec2::new(25.0, 25.0)),
                Path::ellipse(Vec2::new(42.0, 15.0), 8.0, 8.0),
            ],
        }
    }

    /// A comb of 200 teeth 0.25 mm wide and 10 mm long, on a back 5 mm high.
    fn comb() -> Region {
        let mut points = Vec::new();
        for i in 0..200 {
            let x = 0.5 * f64::from(i);
            points.push(Vec2::new(x, if i == 0 { 0.0 } else { 5.0 }));
            points.push(Vec2::new(x, 15.0));
            points.push(Vec2::new(x + 0.25, 15.0));
            points.push(Vec2::new(x + 0.25, if i == 199 { 0.0 } else { 5.0 }));
        }
        Region::new(Path::polygon(&points))
    }

    #[test]
    fn travel_stays_hidden_with_many_holes_and_branches() {
        let shapes = [
            ("ellipse with 18 holes", ellipse_with_holes()),
            ("square with 64 holes", square_with_holes()),
            ("star", star()),
            ("two holes", two_holes()),
            ("comb", comb()),
        ];
        for angle in [0.0, 22.0, 45.0, 67.0, 90.0, 120.0, 135.0, 157.0] {
            for (name, region) in &shapes {
                assert_hidden(name, region, angle);
            }
        }
    }

    #[test]
    fn the_next_zone_is_across_the_last_row() {
        // A square with a square hole: bottom, one side, top, other side.
        let outer = ring(&[(0., 0.), (6., 0.), (6., 6.), (0., 6.)]);
        let hole = ring(&[(2., 2.), (4., 2.), (4., 4.), (2., 4.)]);
        let layout = layout(
            &outer,
            &[hole],
            0.0,
            0.5,
            None,
            &mut Budget::new(WORK_BUDGET),
        )
        .unwrap();
        let order: Vec<usize> = layout.steps.iter().map(|s| s.zone).collect();
        let adjacent = adjacency(&layout.zones);
        for w in order.windows(2).take(2) {
            assert!(adjacent[w[0]].contains(&w[1]), "order {order:?}");
        }
    }

    #[test]
    fn the_budget_gives_an_error() {
        let (outer, holes) = rings_of(&donut());
        assert_eq!(
            layout(&outer, &holes, 45.0, 1.0 / 4.5, None, &mut Budget::new(50)).err(),
            Some(StitchError::TooLarge)
        );
        assert!(
            layout(
                &outer,
                &holes,
                45.0,
                1.0 / 4.5,
                None,
                &mut Budget::new(WORK_BUDGET)
            )
            .is_ok()
        );
    }
}
