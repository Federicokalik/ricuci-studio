// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sewing order with the fewest colour changes (ADR 0017, point 7), and
//! the overlap tests it shares with the check.
//!
//! # Contract
//!
//! - [`optimal_order`] returns every id of the document once.
//! - Two objects whose covers (or, for running stitches and stitch blocks,
//!   bounding boxes) overlap keep their relative order: what is on top stays
//!   on top. An object whose cover fails (limits of the geometry) keeps its
//!   order with every object whose bounding box touches its own.
//! - A text whose font is missing has no box: what it overlaps is unknown, so
//!   the order of today stays until the font is there.
//! - Among the orders that respect that, one with the fewest colour changes,
//!   found greedily: start from the colour of the first object; at each step
//!   take every object of the current colour whose predecessors are placed,
//!   in their original order; then switch to the colour of the earliest
//!   object that can be placed. Deterministic; with no constraint it is the
//!   stable grouping by first use of the colour of the P5 Sequence. An order
//!   where every colour is already in one run is returned as it is.
//! - Two objects «have the same colour» when both have a thread and the
//!   threads are equal, as in the export (ADR 0013, point 9).
//! - Bounded work (P6 security review): the candidate pairs come from a grid
//!   of the bounding boxes. With more than [`MAX_OVERLAP_PAIRS`] pairs of
//!   touching boxes, or when the work budget runs out, the order of today
//!   stays.
//!
//! # Work budget
//!
//! [`optimal_order_with`] has a budget of
//! [`CHECK_WORK_UNITS`](crate::check::CHECK_WORK_UNITS); in the check the
//! order shares the budget of the check. Only the objects of a pair of
//! touching boxes get a cover. The covers and the intersections are tasks
//! of [`crate::stitching`]: the same document charges the same units,
//! whatever the cache holds. A quick test (a point well inside every cover
//! proves the overlap) costs a few units per vertex. Deterministic.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use ricuci_geom::{Area, BooleanError, GRID_MM, Vec2};

use crate::check::CHECK_WORK_UNITS;
use crate::document::Document;
use crate::machine::Thread;
use crate::object::{Bounds, ObjectBody, ObjectId};
pub(crate) use crate::stitching::Spent;
use crate::stitching::{Budget, Cover, Covered, StitchCache};

/// Most pairs of objects whose bounding boxes touch: past it the overlap
/// graph is not built and the order of today stays.
pub const MAX_OVERLAP_PAIRS: usize = 200_000;

/// Units of a quick test per vertex.
const QUICK_WORK: u64 = 4;

/// Units of any test.
const TEST_WORK: u64 = 16;

/// Box comparisons of the grid allowed per pair.
const GRID_WORK_PER_PAIR: usize = 8;

/// Most grid cells of a small box: a larger box meets every other box.
const SMALL_BOX_CELLS: usize = 16;

/// Most grid cells per side.
const MAX_GRID_SIDE: usize = 256;

/// Distance from a sample point to the edges of every cover that proves the
/// overlap: two cells of the boolean grid.
const CLEARANCE_MM: f64 = 2.0 * GRID_MM;

/// The order of `doc` with the fewest colour changes (see the module
/// contract).
#[must_use]
pub fn optimal_order(doc: &Document) -> Vec<ObjectId> {
    optimal_order_with(doc, &mut StitchCache::new())
}

/// As [`optimal_order`], with the covers kept in `cache`.
#[must_use]
pub fn optimal_order_with(doc: &Document, cache: &mut StitchCache) -> Vec<ObjectId> {
    let now = || doc.objects.iter().map(|o| o.id).collect();
    if grouped(&colour_classes(doc)) {
        return now();
    }
    let pairs = BoxPairs::of_document(doc, cache).1;
    let mut budget = Budget::new(CHECK_WORK_UNITS);
    order_of(&mut Geometry::new(doc, cache, &mut budget), &pairs).unwrap_or_else(|Spent| now())
}

/// The order of the module contract, from the covers and the box pairs of
/// the objects of the document of `geo`; [`Spent`] when the budget runs out.
pub(crate) fn order_of(geo: &mut Geometry<'_>, pairs: &BoxPairs) -> Result<Vec<ObjectId>, Spent> {
    let doc = geo.doc;
    let now = || doc.objects.iter().map(|o| o.id).collect();
    let classes = colour_classes(doc);
    if grouped(&classes) || !pairs.complete {
        return Ok(now());
    }
    let n = doc.objects.len();
    let mut successors: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut waiting = vec![0usize; n];
    for &(lower, upper) in &pairs.pairs {
        // No cover (running stitch, stitch block) or an error of the
        // geometry: the boxes decide.
        let constrained = match geo.cover(lower)? {
            Ok(Some(a)) => match geo.cover(upper)? {
                Ok(Some(b)) => geo.overlap(&a, &b)?.unwrap_or(true),
                _ => true,
            },
            _ => true,
        };
        if constrained {
            successors[lower].push(upper);
            waiting[upper] += 1;
        }
    }
    let class_count = classes.iter().flatten().max().map_or(0, |c| c + 1);
    let mut ready = BTreeSet::new();
    let mut ready_of: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); class_count];
    for (i, class) in classes.iter().enumerate() {
        if waiting[i] == 0 {
            ready.insert(i);
            if let Some(c) = class {
                ready_of[*c].insert(i);
            }
        }
    }
    let mut order = Vec::with_capacity(n);
    let mut current = classes.first().copied().flatten();
    while let Some(i) = current
        .and_then(|c| ready_of[c].first().copied())
        .or_else(|| ready.first().copied())
    {
        ready.remove(&i);
        if let Some(c) = classes[i] {
            ready_of[c].remove(&i);
        }
        order.push(doc.objects[i].id);
        current = classes[i];
        for &next in &successors[i] {
            waiting[next] = waiting[next].saturating_sub(1);
            if waiting[next] == 0 {
                ready.insert(next);
                if let Some(c) = classes[next] {
                    ready_of[c].insert(next);
                }
            }
        }
    }
    Ok(order)
}

/// Colour changes of the order `ids` in `doc`, as the export counts them.
#[must_use]
pub fn color_changes(doc: &Document, ids: &[ObjectId]) -> usize {
    let objects: std::collections::HashMap<_, _> = doc.objects.iter().map(|o| (o.id, o)).collect();
    let threads: Vec<_> = ids
        .iter()
        .filter_map(|id| objects.get(id))
        .map(|o| o.thread.as_ref())
        .collect();
    threads
        .windows(2)
        .filter(|w| !matches!((w[0], w[1]), (Some(a), Some(b)) if a == b))
        .count()
}

/// The colour of every object as a class index, by first use; `None` for an
/// object without a thread, which has the colour of no other object.
fn colour_classes(doc: &Document) -> Vec<Option<usize>> {
    type Key<'a> = (
        u32,
        Option<&'a str>,
        Option<&'a str>,
        Option<&'a str>,
        Option<&'a str>,
    );
    let mut classes: BTreeMap<Key<'_>, usize> = BTreeMap::new();
    doc.objects
        .iter()
        .map(|o| {
            // Every field: two threads are equal when all of them are.
            let Thread {
                rgb,
                catalog,
                description,
                brand,
                chart,
            } = o.thread.as_ref()?;
            let key = (
                *rgb,
                catalog.as_deref(),
                description.as_deref(),
                brand.as_deref(),
                chart.as_deref(),
            );
            let next = classes.len();
            Some(*classes.entry(key).or_insert(next))
        })
        .collect()
}

/// Every colour is in one run: no order has fewer colour changes.
fn grouped(classes: &[Option<usize>]) -> bool {
    let mut seen = vec![false; classes.iter().flatten().max().map_or(0, |c| c + 1)];
    let mut previous = None;
    for class in classes {
        if let Some(c) = *class
            && previous != Some(c)
        {
            if seen[c] {
                return false;
            }
            seen[c] = true;
        }
        previous = *class;
    }
    true
}

/// The two boxes touch or overlap.
fn touch(a: &Bounds, b: &Bounds) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// Pairs of objects whose bounding boxes touch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BoxPairs {
    /// `(lower, upper)` indices in the sewing order, `lower < upper`, sorted
    /// by `upper`, then by `lower`.
    pub(crate) pairs: Vec<(usize, usize)>,
    /// Every pair is in `pairs`: false past [`MAX_OVERLAP_PAIRS`] pairs or
    /// past the work of the grid, or with a text whose font is missing.
    pub(crate) complete: bool,
}

impl BoxPairs {
    /// The boxes of the objects of `doc` and their pairs.
    pub(crate) fn of_document(
        doc: &Document,
        cache: &mut StitchCache,
    ) -> (Vec<Option<Bounds>>, Self) {
        let bounds: Vec<Option<Bounds>> = doc.objects.iter().map(|o| cache.bounds(o)).collect();
        let mut pairs = Self::of(&bounds);
        pairs.complete &= !doc.objects.iter().any(|o| match &o.body {
            ObjectBody::Text(text) => cache.fonts().get(&text.spec.font).is_none(),
            _ => false,
        });
        (bounds, pairs)
    }

    /// The pairs of the boxes `bounds`, from a grid whose rows and columns
    /// split the centres of the boxes in equal parts. A box over more than
    /// [`SMALL_BOX_CELLS`] cells meets every other box.
    pub(crate) fn of(bounds: &[Option<Bounds>]) -> Self {
        let items: Vec<(usize, Bounds)> = bounds
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                b.filter(|b| b.min.is_finite() && b.max.is_finite())
                    .map(|b| (i, b))
            })
            .collect();
        let mut result = Self {
            pairs: Vec::new(),
            complete: true,
        };
        if items.len() < 2 {
            return result;
        }
        let side = items.len().isqrt().clamp(1, MAX_GRID_SIDE);
        let cuts = |axis: fn(&Bounds) -> f64| {
            let mut centres: Vec<f64> = items.iter().map(|(_, b)| axis(b)).collect();
            centres.sort_by(f64::total_cmp);
            (1..side)
                .map(|k| centres[k * centres.len() / side])
                .collect::<Vec<f64>>()
        };
        let columns = cuts(|b| (b.min.x + b.max.x) / 2.0);
        let rows = cuts(|b| (b.min.y + b.max.y) / 2.0);
        let cell = |p: Vec2| {
            (
                columns.partition_point(|&c| c <= p.x),
                rows.partition_point(|&r| r <= p.y),
            )
        };
        let mut grid: Vec<Vec<usize>> = vec![Vec::new(); side * side];
        let mut large = vec![false; items.len()];
        let work_limit = MAX_OVERLAP_PAIRS.saturating_mul(GRID_WORK_PER_PAIR);
        let mut work = 0usize;
        'items: for (k, (i, b)) in items.iter().enumerate() {
            let (c0, r0) = cell(b.min);
            let (c1, r1) = cell(b.max);
            if (c1 - c0 + 1).saturating_mul(r1 - r0 + 1) > SMALL_BOX_CELLS {
                large[k] = true;
                continue;
            }
            for r in r0..=r1 {
                for c in c0..=c1 {
                    for &m in &grid[r * side + c] {
                        work += 1;
                        if work > work_limit {
                            result.complete = false;
                            break 'items;
                        }
                        let (j, o) = &items[m];
                        // Each pair once: in the cell of the lower corner of
                        // the common box.
                        if touch(o, b)
                            && cell(Vec2::new(o.min.x.max(b.min.x), o.min.y.max(b.min.y))) == (c, r)
                        {
                            result.pairs.push((*j, *i));
                            if result.pairs.len() > MAX_OVERLAP_PAIRS {
                                result.complete = false;
                                break 'items;
                            }
                        }
                    }
                    grid[r * side + c].push(k);
                }
            }
        }
        if result.complete {
            'large: for (k, (i, b)) in items.iter().enumerate() {
                if !large[k] {
                    continue;
                }
                for (m, (j, o)) in items.iter().enumerate() {
                    if m == k || (large[m] && m < k) {
                        continue;
                    }
                    work += 1;
                    if work > work_limit {
                        result.complete = false;
                        break 'large;
                    }
                    if touch(o, b) {
                        result.pairs.push(((*i).min(*j), (*i).max(*j)));
                        if result.pairs.len() > MAX_OVERLAP_PAIRS {
                            result.complete = false;
                            break 'large;
                        }
                    }
                }
            }
        }
        result
            .pairs
            .sort_unstable_by_key(|&(lower, upper)| (upper, lower));
        result
    }

    /// For every object, the objects whose boxes touch its own, in sewing
    /// order.
    pub(crate) fn neighbours(&self, count: usize) -> Vec<Vec<usize>> {
        let mut neighbours = vec![Vec::new(); count];
        for &(lower, upper) in &self.pairs {
            neighbours[lower].push(upper);
            neighbours[upper].push(lower);
        }
        for list in &mut neighbours {
            list.sort_unstable();
        }
        neighbours
    }
}

/// Result of an intersection of two covers.
type Common = Result<Arc<Cover>, BooleanError>;

/// A pair of covers by identity: within one [`Geometry`] every cover is
/// one `Arc`, kept alive by the test that read it.
type Pair = (*const Cover, *const Cover);

/// A test of two covers: the covers it read and its result.
type Tested<T> = (Arc<Cover>, Arc<Cover>, T);

/// The covers and the overlap tests of one caller (the check, the order) on
/// one budget: a cover or a test of two covers is charged the first time
/// it is read.
pub(crate) struct Geometry<'a> {
    pub(crate) doc: &'a Document,
    cache: &'a mut StitchCache,
    budget: &'a mut Budget,
    covers: Vec<Option<Covered>>,
    commons: HashMap<Pair, Tested<Common>>,
    touches: HashMap<Pair, Tested<Result<bool, BooleanError>>>,
}

fn pair(a: &Arc<Cover>, b: &Arc<Cover>) -> Pair {
    (Arc::as_ptr(a), Arc::as_ptr(b))
}

impl<'a> Geometry<'a> {
    pub(crate) fn new(
        doc: &'a Document,
        cache: &'a mut StitchCache,
        budget: &'a mut Budget,
    ) -> Self {
        Self {
            doc,
            cache,
            budget,
            covers: vec![None; doc.objects.len()],
            commons: HashMap::new(),
            touches: HashMap::new(),
        }
    }

    /// The cover of the object at `index` of the sewing order.
    pub(crate) fn cover(&mut self, index: usize) -> Result<Covered, Spent> {
        if let Some(cover) = &self.covers[index] {
            return Ok(cover.clone());
        }
        let cover = self.cache.cover(&self.doc.objects[index], self.budget)?;
        self.covers[index] = Some(cover.clone());
        Ok(cover)
    }

    /// Radius of a disc inside every cover, around the centre of their
    /// common box: `Some` proves that the interiors of the covers overlap;
    /// `None` does not tell.
    pub(crate) fn common_disc(&mut self, covers: &[&Cover]) -> Result<Option<f64>, Spent> {
        let Some((lo, hi)) = common_box(covers) else {
            return Ok(None);
        };
        self.budget
            .spend(TEST_WORK.saturating_add(QUICK_WORK.saturating_mul(vertices(covers))))?;
        let centre = (lo + hi) * 0.5;
        let mut radius = f64::INFINITY;
        for cover in covers {
            let Some(d) = depth(&cover.area, centre) else {
                return Ok(None);
            };
            radius = radius.min(d);
        }
        Ok((radius > CLEARANCE_MM).then_some(radius))
    }

    /// The interiors of `a` and `b` overlap: their intersection has a
    /// positive area. An error of the geometry comes back as it is.
    pub(crate) fn overlap(
        &mut self,
        a: &Arc<Cover>,
        b: &Arc<Cover>,
    ) -> Result<Result<bool, BooleanError>, Spent> {
        if common_box(&[a, b]).is_none() {
            return Ok(Ok(false));
        }
        if self.common_disc(&[a, b])?.is_some() {
            return Ok(Ok(true));
        }
        let area = self.intersection(a, b)?;
        Ok(area.map(|common| common.area.area() > 0.0))
    }

    /// The intersection of `a` and `b`.
    pub(crate) fn intersection(&mut self, a: &Arc<Cover>, b: &Arc<Cover>) -> Result<Common, Spent> {
        if let Some((_, _, common)) = self.commons.get(&pair(a, b)) {
            return Ok(common.clone());
        }
        self.budget.spend(TEST_WORK)?;
        let common = self.cache.common(a, b, self.budget)?;
        let tested = (Arc::clone(a), Arc::clone(b), common.clone());
        self.commons.insert(pair(a, b), tested);
        Ok(common)
    }

    /// `a` and `b` share a point (`Area::touches_or_overlaps`).
    pub(crate) fn touches(
        &mut self,
        a: &Arc<Cover>,
        b: &Arc<Cover>,
    ) -> Result<Result<bool, BooleanError>, Spent> {
        let (Some((a_lo, a_hi)), Some((b_lo, b_hi))) = (a.bounds, b.bounds) else {
            return Ok(Ok(false));
        };
        if !(a_lo.x <= b_hi.x && b_lo.x <= a_hi.x && a_lo.y <= b_hi.y && b_lo.y <= a_hi.y) {
            return Ok(Ok(false));
        }
        if self.common_disc(&[a, b])?.is_some() {
            return Ok(Ok(true));
        }
        if let Some((_, _, touch)) = self.touches.get(&pair(a, b)) {
            return Ok(touch.clone());
        }
        self.budget.spend(TEST_WORK)?;
        let touch = self.cache.touch(a, b, self.budget)?;
        let tested = (Arc::clone(a), Arc::clone(b), touch.clone());
        self.touches.insert(pair(a, b), tested);
        Ok(touch)
    }
}

fn vertices(covers: &[&Cover]) -> u64 {
    covers
        .iter()
        .fold(0u64, |sum, c| sum.saturating_add(c.vertices as u64))
}

/// The box common to every cover, with a positive area.
pub(crate) fn common_box(covers: &[&Cover]) -> Option<(Vec2, Vec2)> {
    let mut boxes = covers.iter().map(|c| c.bounds);
    let (mut lo, mut hi) = boxes.next()??;
    for bounds in boxes {
        let (a, b) = bounds?;
        lo = Vec2::new(lo.x.max(a.x), lo.y.max(a.y));
        hi = Vec2::new(hi.x.min(b.x), hi.y.min(b.y));
    }
    (lo.x < hi.x && lo.y < hi.y).then_some((lo, hi))
}

/// Distance from `p` to the nearest edge of `area` when `p` is inside it.
fn depth(area: &Area, p: Vec2) -> Option<f64> {
    if !area.contains(p) {
        return None;
    }
    let mut nearest = f64::INFINITY;
    for ring in area.rings() {
        let Some(&last) = ring.last() else {
            continue;
        };
        let mut a = last;
        for &b in ring {
            let v = b - a;
            let length = v.length_squared();
            let t = if length > 0.0 {
                ((p - a).dot(v) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            nearest = nearest.min((p - (a + v * t)).length_squared());
            a = b;
        }
    }
    Some(nearest.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{Object, Shape, StitchSpec};
    use ricuci_stitch::FillParams;

    fn rect(id: u64, x: f64, color: u32) -> Object {
        Object {
            id: ObjectId(id),
            name: String::new(),
            thread: Some(Thread::rgb(color)),
            body: ObjectBody::shape(
                Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
                StitchSpec::Fill(FillParams::default()),
            ),
        }
    }

    #[test]
    fn groups_colors_but_preserves_overlapping_order() {
        let mut doc = Document::new();
        doc.objects = vec![rect(0, 0.0, 1), rect(1, 20.0, 2), rect(2, 40.0, 1)];
        assert_eq!(
            optimal_order(&doc),
            vec![ObjectId(0), ObjectId(2), ObjectId(1)]
        );
        doc.objects[2] = rect(2, 25.0, 1);
        assert_eq!(
            optimal_order(&doc),
            vec![ObjectId(0), ObjectId(1), ObjectId(2)]
        );
    }

    fn boxes(list: &[(f64, f64, f64, f64)]) -> Vec<Option<Bounds>> {
        list.iter()
            .map(|&(x0, y0, x1, y1)| {
                Some(Bounds {
                    min: Vec2::new(x0, y0),
                    max: Vec2::new(x1, y1),
                })
            })
            .collect()
    }

    /// The grid finds exactly the pairs of touching boxes, once each, also
    /// with large boxes and boxes that only touch at an edge.
    #[test]
    fn box_pairs_match_every_pair() {
        let mut list = Vec::new();
        for i in 0..40 {
            let x = f64::from(i % 8) * 7.0;
            let y = f64::from(i / 8) * 7.0;
            list.push((x, y, x + 7.0 + f64::from(i % 3), y + 5.0));
        }
        list.push((-100.0, -100.0, 100.0, 100.0));
        list.push((1000.0, 1000.0, 1001.0, 1001.0));
        list.push((10.0, 0.0, 300.0, 0.5));
        list.push((7.0, 5.0, 7.0, 12.0));
        let bounds = boxes(&list);
        let found = BoxPairs::of(&bounds);
        assert!(found.complete);
        let mut expected = Vec::new();
        for upper in 0..bounds.len() {
            for lower in 0..upper {
                if let (Some(a), Some(b)) = (bounds[lower], bounds[upper])
                    && touch(&a, &b)
                {
                    expected.push((lower, upper));
                }
            }
        }
        assert_eq!(found.pairs, expected);
    }

    #[test]
    fn too_many_pairs_are_not_complete() {
        let bounds = boxes(&vec![(0.0, 0.0, 1.0, 1.0); 1000]);
        let found = BoxPairs::of(&bounds);
        assert!(!found.complete);
        assert!(found.pairs.len() <= MAX_OVERLAP_PAIRS + 1);
    }
}
