// SPDX-License-Identifier: AGPL-3.0-or-later

//! Snap rounding with hot pixels and a bounding volume hierarchy (ADR 0016,
//! point 2; P6 security review).
//!
//! # Method
//!
//! - **Pixels** are the half-open squares `[c − ½, c + ½)²` (grid cells)
//!   around the grid points `c`: every point of the plane is in exactly one
//!   pixel, and rounding a point with `floor(v + ½)` gives the center of its
//!   pixel.
//! - **Hot pixels** are the pixels of the segment ends and of the proper
//!   crossings of two segments. Each crossing is computed once, exactly, from
//!   the input segments, and rounded once. Shared ends and collinear
//!   overlaps add nothing: their points are segment ends already.
//! - **Snap**: each segment becomes the polyline through the centers of the
//!   hot pixels it meets, in order along the segment (Greene and Yao; Hobby;
//!   Guibas and Marimont). The polylines of two segments never cross: they
//!   can only share centers or whole fragments (the theorem of snap
//!   rounding; `snapped_fragments_never_cross_on_random_input` checks it on
//!   dense random input). Every fragment stays within half a cell of its
//!   segment on each axis.
//! - **Exact split**: a center can still lie inside a fragment of a polyline
//!   that does not meet its pixel. Every point of a fragment is within half a
//!   cell of its segment, on each axis, so such a center has its closed pixel
//!   on the segment: the same query finds it, and the fragment is split
//!   there without moving anything.
//! - After these two passes (one rounding, one exact split) two fragments are
//!   equal, disjoint or meet only at an end: no loop until a fixpoint. Snap
//!   rounding the result again moves nothing; it can only split a fragment
//!   that meets a pixel at a corner.
//! - **Queries** go through a bounding volume hierarchy with median splits:
//!   a segment visits the nodes whose box it meets.
//! - **Budget**: every phase charges its work (nodes and items visited,
//!   crossings) and its memory (hot pixels, fragments) to the [`Work`] of
//!   the operation, before allocating (module `work`). When it runs out the
//!   operation stops with [`BooleanError::TooComplex`].

use std::{cell::Cell, cmp::Ordering};

use super::work::{FRAGMENT_MEMORY, HOT_PIXEL_MEMORY};
use super::{BooleanError, GridPoint, GridSegment, Work, orientation};

/// Units charged for one proper crossing: it costs later work; its memory
/// is charged with the hot pixels and the fragments.
const CROSSING_COST: usize = 16;

/// Items in a leaf of the hierarchy.
const LEAF_SIZE: usize = 8;

/// A closed axis-aligned box in doubled grid coordinates (half cells are
/// integers). Coordinates stay below 2²⁴ in magnitude: every product below
/// fits in `i64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bounds {
    min_x: i64,
    min_y: i64,
    max_x: i64,
    max_y: i64,
}

impl Bounds {
    pub(super) fn of_segment(segment: GridSegment) -> Self {
        Self {
            min_x: 2 * segment.start.x.min(segment.end.x),
            min_y: 2 * segment.start.y.min(segment.end.y),
            max_x: 2 * segment.start.x.max(segment.end.x),
            max_y: 2 * segment.start.y.max(segment.end.y),
        }
    }

    /// The box from `min` to `max`, in doubled grid coordinates.
    pub(super) const fn of_corners(min: (i64, i64), max: (i64, i64)) -> Self {
        Self {
            min_x: min.0,
            min_y: min.1,
            max_x: max.0,
            max_y: max.1,
        }
    }

    /// The closed pixel of `center`.
    fn of_pixel(center: GridPoint) -> Self {
        Self {
            min_x: 2 * center.x - 1,
            min_y: 2 * center.y - 1,
            max_x: 2 * center.x + 1,
            max_y: 2 * center.y + 1,
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    pub(super) const fn overlaps(self, other: Self) -> bool {
        self.min_x <= other.max_x
            && other.min_x <= self.max_x
            && self.min_y <= other.max_y
            && other.min_y <= self.max_y
    }

    /// The closed box and the closed segment share a point.
    pub(super) fn meets_segment(self, segment: GridSegment) -> bool {
        if !self.overlaps(Self::of_segment(segment)) {
            return false;
        }
        let (ax, ay) = (2 * segment.start.x, 2 * segment.start.y);
        let (dx, dy) = (
            2 * (segment.end.x - segment.start.x),
            2 * (segment.end.y - segment.start.y),
        );
        // Twice the cross product at the center of the box, against the most
        // it changes from there to a corner: all the corners are strictly on
        // one side when it is larger. Below 2^51: exact in `i64`.
        let center =
            dx * (self.min_y + self.max_y - 2 * ay) - dy * (self.min_x + self.max_x - 2 * ax);
        let reach = dx.abs() * (self.max_y - self.min_y) + dy.abs() * (self.max_x - self.min_x);
        center.abs() <= reach
    }
}

/// One end of an interval of the segment parameter: `num / den`, `den > 0`.
#[derive(Clone, Copy)]
struct Bound {
    num: i64,
    den: i64,
    open: bool,
}

impl Bound {
    fn cmp_value(self, other: Self) -> Ordering {
        (self.num * other.den).cmp(&(other.num * self.den))
    }

    fn max(self, other: Self) -> Self {
        match self.cmp_value(other) {
            Ordering::Greater => self,
            Ordering::Less => other,
            Ordering::Equal => Self {
                open: self.open || other.open,
                ..self
            },
        }
    }

    fn min(self, other: Self) -> Self {
        match self.cmp_value(other) {
            Ordering::Less => self,
            Ordering::Greater => other,
            Ordering::Equal => Self {
                open: self.open || other.open,
                ..self
            },
        }
    }
}

/// The segment meets the half-open pixel of `center`.
fn meets_pixel(segment: GridSegment, center: GridPoint) -> bool {
    let mut low = Bound {
        num: 0,
        den: 1,
        open: false,
    };
    let mut high = Bound {
        num: 1,
        den: 1,
        open: false,
    };
    for (start, end, c) in [
        (segment.start.x, segment.end.x, center.x),
        (segment.start.y, segment.end.y, center.y),
    ] {
        let (p, d) = (2 * start, 2 * (end - start));
        let (lo, hi) = (2 * c - 1, 2 * c + 1);
        match d.cmp(&0) {
            Ordering::Greater => {
                low = low.max(Bound {
                    num: lo - p,
                    den: d,
                    open: false,
                });
                high = high.min(Bound {
                    num: hi - p,
                    den: d,
                    open: true,
                });
            }
            Ordering::Less => {
                low = low.max(Bound {
                    num: p - hi,
                    den: -d,
                    open: true,
                });
                high = high.min(Bound {
                    num: p - lo,
                    den: -d,
                    open: false,
                });
            }
            Ordering::Equal => {
                if p < lo || p >= hi {
                    return false;
                }
            }
        }
    }
    match low.cmp_value(high) {
        Ordering::Less => true,
        Ordering::Equal => !low.open && !high.open,
        Ordering::Greater => false,
    }
}

#[derive(Clone, Copy)]
struct Node {
    bounds: Bounds,
    lo: usize,
    hi: usize,
    /// Index of the left child; the right one follows. `None` for a leaf.
    children: Option<usize>,
    /// Largest item index under the node.
    max_item: usize,
}

/// A bounding volume hierarchy over boxes, built by median splits of the box
/// centers along the axis where they spread most. The tree shape never changes a result:
/// queries collect items and callers sort them.
pub(super) struct Bvh {
    items: Vec<usize>,
    nodes: Vec<Node>,
}

impl Bvh {
    pub(super) fn new(boxes: &[Bounds]) -> Self {
        let mut items: Vec<usize> = (0..boxes.len()).collect();
        let mut nodes = Vec::new();
        if items.is_empty() {
            return Self { items, nodes };
        }
        let leaf = |lo, hi| Node {
            bounds: boxes[0],
            lo,
            hi,
            children: None,
            max_item: 0,
        };
        nodes.push(leaf(0, items.len()));
        let mut stack = vec![0_usize];
        while let Some(index) = stack.pop() {
            let (lo, hi) = (nodes[index].lo, nodes[index].hi);
            let range = &mut items[lo..hi];
            let center = |b: Bounds| (b.min_x + b.max_x, b.min_y + b.max_y);
            let mut bounds = boxes[range[0]];
            let mut max_item = range[0];
            let first = center(bounds);
            let mut spread = (first.0, first.1, first.0, first.1);
            for &item in range.iter() {
                bounds = bounds.union(boxes[item]);
                max_item = max_item.max(item);
                let (x, y) = center(boxes[item]);
                spread = (
                    spread.0.min(x),
                    spread.1.min(y),
                    spread.2.max(x),
                    spread.3.max(y),
                );
            }
            nodes[index].bounds = bounds;
            nodes[index].max_item = max_item;
            if range.len() <= LEAF_SIZE {
                continue;
            }
            // Split along the wider spread of the box centers.
            let wide_x = spread.2 - spread.0 >= spread.3 - spread.1;
            let mid = range.len() / 2;
            range.select_nth_unstable_by_key(mid, |&item| {
                let b = boxes[item];
                let center = if wide_x {
                    b.min_x + b.max_x
                } else {
                    b.min_y + b.max_y
                };
                (center, item)
            });
            let left = nodes.len();
            nodes.push(leaf(lo, lo + mid));
            nodes.push(leaf(lo + mid, hi));
            nodes[index].children = Some(left);
            stack.push(left + 1);
            stack.push(left);
        }
        Self { items, nodes }
    }

    /// Call `visit` on every item above `after` under the nodes whose box
    /// `meets`; stop when `visit` returns `true`, and return whether it did.
    /// Adds the nodes and items looked at to `work`.
    pub(super) fn search(
        &self,
        meets: impl Fn(Bounds) -> bool,
        after: Option<usize>,
        work: &mut usize,
        visit: impl FnMut(usize) -> bool,
    ) -> bool {
        self.search_ordered(meets, |_| 0, after, work, visit)
    }

    /// As [`Self::search`], visiting first the child with the larger `key`.
    fn search_ordered(
        &self,
        meets: impl Fn(Bounds) -> bool,
        key: impl Fn(Bounds) -> i64,
        after: Option<usize>,
        work: &mut usize,
        mut visit: impl FnMut(usize) -> bool,
    ) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let mut stack = vec![0_usize];
        while let Some(index) = stack.pop() {
            let node = self.nodes[index];
            *work += 1;
            if after.is_some_and(|after| node.max_item <= after) || !meets(node.bounds) {
                continue;
            }
            if let Some(left) = node.children {
                if key(self.nodes[left].bounds) >= key(self.nodes[left + 1].bounds) {
                    stack.push(left + 1);
                    stack.push(left);
                } else {
                    stack.push(left);
                    stack.push(left + 1);
                }
                continue;
            }
            *work += node.hi - node.lo;
            for &item in &self.items[node.lo..node.hi] {
                if after.is_none_or(|after| item > after) && visit(item) {
                    return true;
                }
            }
        }
        false
    }
}

/// The segment first hit by a ray toward −x from just left of `point`, at
/// its height plus an infinitesimal (the half-open rule of the windings:
/// a segment counts when its lower end is at or below the ray and its upper
/// end above). `None` when the ray hits nothing. The segments must not
/// cross, and none may pass through `point`. `boxes` and `tree` are those of
/// `segments`.
pub(super) fn ray_left(
    segments: &[GridSegment],
    boxes: &[Bounds],
    tree: &Bvh,
    point: GridPoint,
    work: &mut usize,
) -> Option<usize> {
    // Best crossing so far: x = num / den, then the slope dx / dy that
    // decides between segments leaving the same vertex upward.
    let best: Cell<Option<(i128, i128, i128, i128)>> = Cell::new(None);
    let mut hit = None;
    let (px, py) = (i128::from(point.x), i128::from(point.y));
    tree.search_ordered(
        |b| {
            b.min_y <= 2 * point.y
                && 2 * point.y <= b.max_y
                && b.min_x < 2 * point.x
                && best
                    .get()
                    .is_none_or(|(num, den, _, _)| i128::from(b.max_x) * den >= 2 * num)
        },
        |b| b.max_x,
        None,
        work,
        |item| {
            let segment = segments[item];
            let (a, b) = (segment.start, segment.end);
            let (low, high) = (a.y.min(b.y), a.y.max(b.y));
            if !(low <= point.y && point.y < high) || !boxes[item].overlaps(boxes[item]) {
                return false;
            }
            let (dx, dy) = (i128::from(b.x - a.x), i128::from(b.y - a.y));
            let sign = dy.signum();
            let den = dy.abs();
            let num = (i128::from(a.x) * dy + (py - i128::from(a.y)) * dx) * sign;
            let slope = (dx * sign, den);
            if num >= px * den {
                return false;
            }
            let better =
                best.get()
                    .is_none_or(|(bn, bd, sn, sd)| match (num * bd).cmp(&(bn * den)) {
                        Ordering::Greater => true,
                        Ordering::Less => false,
                        Ordering::Equal => slope.0 * sd > sn * slope.1,
                    });
            if better {
                best.set(Some((num, den, slope.0, slope.1)));
                hit = Some(item);
            }
            false
        },
    );
    hit
}

/// `floor(num / den + ½)`, the center of the pixel of `num / den`.
fn round_half_up(num: i128, den: i128) -> i64 {
    let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
    // A crossing of two segments is a convex combination of grid points
    // within the input limit: the result fits.
    (2 * num + den).div_euclid(2 * den) as i64
}

/// The pixel of the crossing of `a` and `b` when they cross at a point that
/// is not an end of either; `None` otherwise (disjoint, parallel, collinear,
/// or meeting at an end, which is a hot pixel already).
fn proper_crossing(a: GridSegment, b: GridSegment) -> Option<GridPoint> {
    if a.start == b.start || a.start == b.end || a.end == b.start || a.end == b.end {
        return None;
    }
    // Differences stay within 2²³: these products fit in `i64`.
    let (rx, ry) = (a.end.x - a.start.x, a.end.y - a.start.y);
    let (sx, sy) = (b.end.x - b.start.x, b.end.y - b.start.y);
    let den = rx * sy - ry * sx;
    if den == 0 {
        return None;
    }
    let (qx, qy) = (b.start.x - a.start.x, b.start.y - a.start.y);
    let t = qx * sy - qy * sx;
    let u = qx * ry - qy * rx;
    let inside = |n: i64| {
        if den > 0 {
            0 < n && n < den
        } else {
            den < n && n < 0
        }
    };
    if !inside(t) || !inside(u) {
        return None;
    }
    let (rx, ry) = (i128::from(rx), i128::from(ry));
    let (t, den) = (i128::from(t), i128::from(den));
    Some(GridPoint {
        x: round_half_up(i128::from(a.start.x) * den + rx * t, den),
        y: round_half_up(i128::from(a.start.y) * den + ry * t, den),
    })
}

/// Snap round `segments`: the fragments of every segment, with its group and
/// direction, sorted.
#[cfg(test)]
pub(super) fn snap_round(
    segments: &[GridSegment],
    budget: &mut Work,
) -> Result<Vec<GridSegment>, BooleanError> {
    let mut result = Vec::new();
    fragments(segments, budget, |index, start, end, along| {
        result.push(GridSegment {
            start,
            end,
            forward: segments[index].forward == along,
            group: segments[index].group,
        });
    })?;
    result.sort_unstable_by_key(|s| (s.start, s.end, s.group, s.forward));
    Ok(result)
}

/// Snap round `segments`: calls `emit(index, start, end, along)` for every
/// fragment of the segment `index`, with `start < end`; `along` when the
/// fragment goes from the start to the end of its segment. Two fragments are
/// equal, disjoint or meet only at an end. The sort of the fragments, which
/// the caller does, is charged here.
pub(super) fn fragments(
    segments: &[GridSegment],
    budget: &mut Work,
    mut emit: impl FnMut(usize, GridPoint, GridPoint, bool),
) -> Result<(), BooleanError> {
    budget.spend_sort(segments.len())?;
    let boxes: Vec<Bounds> = segments.iter().map(|&s| Bounds::of_segment(s)).collect();
    let tree = Bvh::new(&boxes);

    // Hot pixels: every end, then every proper crossing, once.
    budget.spend_each(2 * segments.len(), HOT_PIXEL_MEMORY)?;
    let mut hot: Vec<GridPoint> = Vec::with_capacity(2 * segments.len());
    for segment in segments {
        hot.push(segment.start);
        hot.push(segment.end);
    }
    for (index, &segment) in segments.iter().enumerate() {
        let mut work = 0;
        let mut crossings = 0;
        tree.search(
            |bounds| bounds.meets_segment(segment),
            Some(index),
            &mut work,
            |other| {
                if boxes[other].overlaps(boxes[index])
                    && let Some(point) = proper_crossing(segment, segments[other])
                {
                    hot.push(point);
                    crossings += 1;
                }
                false
            },
        );
        budget.spend(work + crossings * CROSSING_COST)?;
        budget.spend_each(crossings, HOT_PIXEL_MEMORY)?;
    }
    // The sort, then the hierarchy of the hot pixels.
    budget.spend_sort(hot.len())?;
    hot.sort_unstable();
    hot.dedup();
    budget.spend_sort(hot.len())?;

    let pixels: Vec<Bounds> = hot.iter().map(|&p| Bounds::of_pixel(p)).collect();
    let hot_tree = Bvh::new(&pixels);
    let mut count = 0_usize;
    let mut centers: Vec<GridPoint> = Vec::new();
    let mut near: Vec<GridPoint> = Vec::new();
    for (index, &segment) in segments.iter().enumerate() {
        centers.clear();
        near.clear();
        centers.extend([segment.start, segment.end]);
        let mut work = 0;
        hot_tree.search(
            |bounds| bounds.meets_segment(segment),
            None,
            &mut work,
            |item| {
                let center = hot[item];
                if pixels[item].meets_segment(segment) {
                    if meets_pixel(segment, center) {
                        centers.push(center);
                    } else {
                        near.push(center);
                    }
                }
                false
            },
        );
        // Order along the segment: the projection on its direction grows
        // strictly from one hot pixel to the next.
        let dx = segment.end.x - segment.start.x;
        let dy = segment.end.y - segment.start.y;
        let key = |p: GridPoint| (p.x - segment.start.x) * dx + (p.y - segment.start.y) * dy;
        centers.sort_unstable_by_key(|&p| (key(p), p));
        centers.dedup();
        // Exact split at the centers lying inside a fragment.
        let snapped = centers.len();
        for &point in &near {
            let k = key(point);
            let i = centers[..snapped].partition_point(|&p| key(p) < k);
            if i > 0
                && i < snapped
                && key(centers[i]) != k
                && orientation(centers[i - 1], centers[i], point) == 0
            {
                centers.push(point);
            }
        }
        if centers.len() > snapped {
            centers.sort_unstable_by_key(|&p| (key(p), p));
            centers.dedup();
        }
        work += centers.len() * (near.len() + 1);
        budget.spend(work)?;
        budget.spend_each(centers.len().saturating_sub(1), FRAGMENT_MEMORY)?;
        count += centers.len().saturating_sub(1);
        for pair in centers.windows(2) {
            if pair[0] < pair[1] {
                emit(index, pair[0], pair[1], true);
            } else {
                emit(index, pair[1], pair[0], false);
            }
        }
    }
    budget.spend_sort(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: i64, y: i64) -> GridPoint {
        GridPoint { x, y }
    }

    fn segment(a: GridPoint, b: GridPoint) -> GridSegment {
        let forward = a < b;
        let (start, end) = if forward { (a, b) } else { (b, a) };
        GridSegment {
            start,
            end,
            forward,
            group: 0,
        }
    }

    fn snap(segments: &[GridSegment]) -> Vec<GridSegment> {
        let mut sorted = segments.to_vec();
        sorted.sort_unstable_by_key(|s| (s.start, s.end, s.group, s.forward));
        snap_round(&sorted, &mut Work::new(Work::DEFAULT_UNITS)).unwrap()
    }

    /// `p` lies on the closed segment.
    fn on(p: GridPoint, s: GridSegment) -> bool {
        orientation(s.start, s.end, p) == 0
            && p.x >= s.start.x.min(s.end.x)
            && p.x <= s.start.x.max(s.end.x)
            && p.y >= s.start.y.min(s.end.y)
            && p.y <= s.start.y.max(s.end.y)
    }

    /// Two fragments are equal, disjoint or meet only at a common end.
    fn compatible(a: GridSegment, b: GridSegment) -> bool {
        if (a.start, a.end) == (b.start, b.end) {
            return true;
        }
        let o1 = orientation(a.start, a.end, b.start).signum();
        let o2 = orientation(a.start, a.end, b.end).signum();
        let o3 = orientation(b.start, b.end, a.start).signum();
        let o4 = orientation(b.start, b.end, a.end).signum();
        if o1 * o2 < 0 && o3 * o4 < 0 {
            return false;
        }
        let shared = |p: GridPoint| p == b.start || p == b.end;
        for p in [a.start, a.end] {
            if on(p, b) && !shared(p) {
                return false;
            }
        }
        for p in [b.start, b.end] {
            if on(p, a) && p != a.start && p != a.end {
                return false;
            }
        }
        true
    }

    #[test]
    fn pixel_test_is_half_open() {
        let s = segment(point(0, 0), point(1, 1));
        assert!(meets_pixel(s, point(0, 0)));
        assert!(meets_pixel(s, point(1, 1)));
        // The segment passes through the corner (½, ½), which belongs to the
        // pixel of (1, 1) only.
        assert!(!meets_pixel(s, point(1, 0)));
        assert!(!meets_pixel(s, point(0, 1)));
        let s = segment(point(0, 2), point(2, 0));
        assert!(meets_pixel(s, point(1, 1)));
        assert!(!meets_pixel(s, point(0, 0)));
        let horizontal = segment(point(-3, 0), point(3, 0));
        assert!(meets_pixel(horizontal, point(0, 0)));
        assert!(!meets_pixel(horizontal, point(0, 1)));
        assert!(!meets_pixel(horizontal, point(4, 0)));
        let vertical = segment(point(0, -3), point(0, 3));
        assert!(meets_pixel(vertical, point(0, -3)));
        assert!(!meets_pixel(vertical, point(1, 0)));
    }

    #[test]
    fn crossing_rounds_half_up() {
        let a = segment(point(0, 0), point(1, 1));
        let b = segment(point(0, 1), point(1, 0));
        assert_eq!(proper_crossing(a, b), Some(point(1, 1)));
        let a = segment(point(-1, -1), point(0, 0));
        let b = segment(point(-1, 0), point(0, -1));
        assert_eq!(proper_crossing(a, b), Some(point(0, 0)));
        // Shared ends and touching ends are not proper crossings.
        let c = segment(point(0, 0), point(4, 0));
        assert_eq!(proper_crossing(c, segment(point(2, 0), point(2, 3))), None);
        assert_eq!(proper_crossing(c, segment(point(4, 0), point(0, 3))), None);
    }

    #[test]
    fn nearly_parallel_segments_snap_in_one_pass() {
        // Two long, nearly parallel segments crossing near a vertex: the
        // case that moved one cell per pass before.
        let segments = [
            segment(point(0, 0), point(10_000, 1)),
            segment(point(0, 1), point(10_000, 0)),
            segment(point(10_000, 1), point(10_000, 0)),
            segment(point(5_000, 0), point(5_001, 7)),
        ];
        let once = snap(&segments);
        for &a in &once {
            for &b in &once {
                assert!(compatible(a, b), "{a:?} {b:?}");
            }
        }
    }

    /// Deterministic pseudo-random integers (test only).
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: u64) -> i64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) % n) as i64
        }
    }

    #[test]
    fn snapped_fragments_never_cross_on_random_input() {
        let mut rng = Lcg(0x5a7);
        for case in 0..400 {
            let range = [6, 12, 40, 1000][case % 4];
            let count = 3 + (case % 17);
            let segments: Vec<GridSegment> = (0..count)
                .map(|_| {
                    let a = point(rng.below(range), rng.below(range));
                    let mut b = point(rng.below(range), rng.below(range));
                    if a == b {
                        b.x += 1;
                    }
                    segment(a, b)
                })
                .collect();
            let once = snap(&segments);
            for (i, &a) in once.iter().enumerate() {
                for &b in &once[i + 1..] {
                    assert!(compatible(a, b), "case {case}: {a:?} {b:?}");
                }
            }
            // Snapping the result again only adds splits at centers: a
            // fragment can meet the pixel of a center at a corner. The
            // fragments stay compatible, and nothing moves.
            let twice = snap(&once);
            for (i, &a) in twice.iter().enumerate() {
                for &b in &twice[i + 1..] {
                    assert!(compatible(a, b), "case {case}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn hierarchy_finds_every_meeting_box() {
        let mut rng = Lcg(0xb0c5);
        let boxes: Vec<Bounds> = (0..500)
            .map(|_| Bounds::of_pixel(point(rng.below(200), rng.below(200))))
            .collect();
        let tree = Bvh::new(&boxes);
        for _ in 0..50 {
            let s = segment(
                point(rng.below(200), rng.below(200)),
                point(rng.below(200), rng.below(200) + 1),
            );
            let mut found = Vec::new();
            tree.search(
                |b| b.meets_segment(s),
                None,
                &mut 0,
                |item| {
                    if boxes[item].meets_segment(s) {
                        found.push(item);
                    }
                    false
                },
            );
            found.sort_unstable();
            let expected: Vec<usize> = (0..boxes.len())
                .filter(|&i| boxes[i].meets_segment(s))
                .collect();
            assert_eq!(found, expected);
        }
    }
}
