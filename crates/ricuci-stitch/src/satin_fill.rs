// SPDX-License-Identifier: AGPL-3.0-or-later

//! Satin of a region with a direction per zone (ADR 0019, point 9).
//!
//! The zones are those of the row fill at 0° (`zones::decompose`), with two
//! additions that only this generator makes:
//!
//! - a zone is cut where one of its sides makes a step (the corner of an
//!   «L»): the fill sews such a zone in one go, a satin needs a direction for
//!   each part;
//! - a zone wider than tall is sewn at 90°, and takes the first rows of the
//!   zones next to it while they are longer than its columns are tall (the
//!   sides of an «O» start with rows much longer than the stroke).
//!
//! With `angle_deg` the whole region is turned back by that angle around its
//! first point, sewn as at 0°, and the stitches are turned again before the
//! quantisation. At 0° nothing is turned.
//!
//! The order of the zones and the hidden travel are those of the fill
//! (`zones::plan_with`). A zone at 90° is a region of its own, with its own
//! zones and plan, never turned again.

use crate::{
    Kind, Region, SatinFillParams, StitchError, StitchPoint, Vec2,
    fill::{distance_to_segment, fit_chain},
    quant::{ModelPoint, quantize},
    satin, ties,
    zones::{self, ALLOCATION, Anchor, Budget, Ring, Row, STEP, Step},
};
use ricuci_geom::{divide_segment, flatten, signed_area, sin_cos_deg};

/// Rows shorter than this are not crossed, mm.
const SHORTEST_ROW: f64 = 0.3;

/// Longest stitch of the underlay along the middle of a zone, mm.
const UNDERLAY_PITCH: f64 = 2.0;

/// Longest stitch of a travel, mm.
const TRAVEL_PITCH: f64 = 2.5;

/// Smallest step of a side that cuts a zone, mm.
const SIDE_STEP: f64 = 1.0;

/// A row gets shorter than the one before by at least this much, mm, where a
/// zone narrows down from the wide zone next to it.
const NARROWING: f64 = 0.02;

/// The points of `path` kept by a greedy chord fit within `tolerance`, both
/// ends included. A chord spans at most 64 points, so the work is linear.
pub(crate) fn simplify(
    path: &[Vec2],
    tolerance: f64,
    budget: &mut Budget,
) -> Result<Vec<Vec2>, StitchError> {
    const SPAN: usize = 64;
    let mut result: Vec<Vec2> = path.first().copied().into_iter().collect();
    let mut start = 0;
    while start + 1 < path.len() {
        let mut end = start + 1;
        while end + 1 < path.len() && end - start < SPAN {
            budget.spend_each(end - start, STEP)?;
            let (a, b) = (path[start], path[end + 1]);
            if path[start + 1..=end]
                .iter()
                .any(|&p| distance_to_segment(p, a, b) > tolerance)
            {
                break;
            }
            end += 1;
        }
        result.push(path[end]);
        start = end;
    }
    Ok(result)
}

/// A travel along `path`, its first point excluded: straight stitches within
/// 0.1 mm of the path, up to `pitch` long.
pub(crate) fn travel_points(
    path: &[Vec2],
    pitch: f64,
    budget: &mut Budget,
) -> Result<Vec<Vec2>, StitchError> {
    Ok(simplify(path, 0.1, budget)?
        .windows(2)
        .flat_map(|w| divide_segment(w[0], w[1], pitch))
        .collect())
}

/// The stitches so far, in the frame of the region.
struct Sewing {
    model: Vec<ModelPoint>,
    /// Records up to the last cover stitch: a travel after it leads nowhere.
    cover: usize,
}

/// A turn of the frame, as the sine and cosine of its angle.
#[derive(Clone, Copy)]
struct Frame {
    sin: f64,
    cos: f64,
}

const UPRIGHT: Frame = Frame { sin: 0.0, cos: 1.0 };
const TURNED: Frame = Frame { sin: 1.0, cos: 0.0 };

impl Frame {
    fn inward(self, p: Vec2) -> Vec2 {
        p.rotated(-self.sin, self.cos)
    }

    fn outward(self, p: Vec2) -> Vec2 {
        p.rotated(self.sin, self.cos)
    }
}

impl Sewing {
    fn push(&mut self, frame: Frame, point: Vec2) {
        satin::push(&mut self.model, frame.outward(point), false);
    }

    fn follow(
        &mut self,
        frame: Frame,
        path: &[Vec2],
        pitch: f64,
        budget: &mut Budget,
    ) -> Result<(), StitchError> {
        for point in travel_points(path, pitch, budget)? {
            self.push(frame, point);
        }
        self.check()
    }

    /// A stitch across the zone, split when it is too long.
    fn cross(&mut self, frame: Frame, to: Vec2, split: Option<f64>) -> Result<(), StitchError> {
        let to = frame.outward(to);
        if let (Some(limit), Some(from)) = (split, self.model.last().map(|p| p.point)) {
            satin::split(&mut self.model, from, to, limit)?;
        }
        satin::push(&mut self.model, to, false);
        self.cover = self.model.len();
        self.check()
    }

    fn check(&self) -> Result<(), StitchError> {
        if self.model.len() > crate::MAX_STITCHES as usize {
            Err(StitchError::TooLarge)
        } else {
            Ok(())
        }
    }
}

/// Rows of a zone that are sewn: `from..to`. The others belong to a wide
/// zone next to it.
#[derive(Clone, Copy)]
struct Span {
    from: usize,
    to: usize,
}

/// Zones in one frame, ready for a plan.
struct Sheet {
    frame: Frame,
    rings: Vec<Ring>,
    zones: Vec<Vec<Row>>,
    spans: Vec<Span>,
    /// The zones sewn at 90°.
    wide: Vec<Option<Wide>>,
}

/// A zone sewn at 90°.
struct Wide {
    sheet: Sheet,
    /// The corners of the zone, as vertices of the ring of `sheet`.
    corners: [usize; 4],
    /// The plan from each corner.
    runs: Vec<Run>,
}

struct Run {
    steps: Vec<Step>,
    /// Route along the ring from the end of the last zone to `exit`.
    back: Vec<Vec2>,
    /// The corner of the outer zone where the run ends.
    exit: usize,
}

fn is_left(corner: usize) -> bool {
    corner.is_multiple_of(2)
}

fn end_of(row: &Row, left: bool) -> (Anchor, Vec2) {
    if left {
        (row.left_at, Vec2::new(row.left, row.y))
    } else {
        (row.right_at, Vec2::new(row.right, row.y))
    }
}

fn length(row: &Row) -> f64 {
    row.right - row.left
}

/// Ring vertices between two row ends on the way that stays between the
/// heights `low` and `high`; `None` when neither way does.
fn between(
    rings: &[Ring],
    from: Anchor,
    to: Anchor,
    low: f64,
    high: f64,
    budget: &mut Budget,
) -> Result<Option<Vec<Vec2>>, StitchError> {
    budget.spend(STEP)?;
    if from.ring != to.ring {
        return Ok(None);
    }
    let Some(ring) = rings.get(from.ring) else {
        return Ok(None);
    };
    let edges = ring.points.len().saturating_sub(1);
    if from.edge >= edges || to.edge >= edges {
        return Ok(None);
    }
    if from.edge == to.edge {
        return Ok(Some(Vec::new()));
    }
    for forward in [true, false] {
        let stop = if forward {
            to.edge
        } else {
            (to.edge + 1) % edges
        };
        let mut k = if forward {
            (from.edge + 1) % edges
        } else {
            from.edge
        };
        let mut chain = Vec::new();
        while low <= ring.points[k].y && ring.points[k].y <= high && chain.len() < edges {
            budget.spend(STEP)?;
            chain.push(ring.points[k]);
            if k == stop {
                return Ok(Some(chain));
            }
            k = if forward { k + 1 } else { k + edges - 1 } % edges;
        }
    }
    Ok(None)
}

/// A side of a zone from row `from` to row `to`, both ends included, along
/// the ring.
fn side_path(
    rings: &[Ring],
    zone: &[Row],
    left: bool,
    from: usize,
    to: usize,
    budget: &mut Budget,
) -> Result<Vec<Vec2>, StitchError> {
    let (mut at, start) = end_of(&zone[from], left);
    let mut path = vec![start];
    let mut k = from;
    while k != to {
        let next = if to > k { k + 1 } else { k - 1 };
        let (low, high) = (zone[k.min(next)].y, zone[k.max(next)].y);
        let (next_at, point) = end_of(&zone[next], left);
        path.extend(between(rings, at, next_at, low, high, budget)?.unwrap_or_default());
        path.push(point);
        at = next_at;
        k = next;
    }
    Ok(path)
}

/// Cuts the zones where a side makes a step: a change between two rows of
/// more than [`SIDE_STEP`] and three times the changes before and after it.
/// The round end of a stroke, where the rows grow fast but steadily, is not a
/// step.
fn cut_steps(zones: Vec<Vec<Row>>) -> Vec<Vec<Row>> {
    let mut result = Vec::with_capacity(zones.len());
    for zone in zones {
        let change = |k: usize, left: bool| match (zone.get(k), zone.get(k + 1)) {
            (Some(a), Some(b)) => (end_of(b, left).1.x - end_of(a, left).1.x).abs(),
            _ => 0.0,
        };
        let is_step = |k: usize, left: bool| {
            let before = k.checked_sub(1).map_or(0.0, |k| change(k, left));
            let here = change(k, left);
            here > SIDE_STEP && here > 3.0 * before.max(change(k + 1, left))
        };
        let mut start = 0;
        for k in 0..zone.len().saturating_sub(1) {
            if zone.len() > 2 && (is_step(k, true) || is_step(k, false)) {
                result.push(zone[start..=k].to_vec());
                start = k + 1;
            }
        }
        if start == 0 {
            result.push(zone);
        } else {
            result.push(zone[start..].to_vec());
        }
    }
    result
}

/// Wider than tall: the mean length of the rows against the height.
fn is_wide(zone: &[Row], spacing: f64) -> bool {
    let total: f64 = zone.iter().map(length).sum();
    total / zone.len() as f64 > zone.len() as f64 * spacing
}

/// The zones that face the last row of `zone` (or the first one), from left
/// to right; none when one of them faces another zone too.
fn facing(zones: &[Vec<Row>], adjacent: &[Vec<usize>], zone: usize, top: bool) -> Vec<usize> {
    let faces = |a: usize, b: usize, top: bool| {
        let (Some(low), Some(high)) = (if top {
            (zones[a].last(), zones[b].first())
        } else {
            (zones[b].last(), zones[a].first())
        }) else {
            return false;
        };
        low.index + 1 == high.index
    };
    let mut result: Vec<usize> = adjacent[zone]
        .iter()
        .copied()
        .filter(|&other| faces(zone, other, top))
        .collect();
    let shared = result.iter().any(|&other| {
        adjacent[other]
            .iter()
            .any(|&third| third != zone && faces(other, third, !top))
    });
    if shared {
        result.clear();
    }
    let left = |other: usize| {
        let row = if top {
            zones[other].first()
        } else {
            zones[other].last()
        };
        row.map_or(0.0, |row| row.left)
    };
    result.sort_by(|&a, &b| left(a).total_cmp(&left(b)).then(a.cmp(&b)));
    result
}

impl Sheet {
    /// Zones of closed `rings` in the frame of the rows (the first is the
    /// outer one).
    fn new(
        frame: Frame,
        points: Vec<Vec<Vec2>>,
        spacing: f64,
        turn_wide: bool,
        budget: &mut Budget,
    ) -> Result<Self, StitchError> {
        let (outer, holes) = points.split_first().ok_or(StitchError::EmptyGeometry)?;
        let mut zones = zones::decompose(outer, holes, spacing, 0.0, None, budget)?;
        if turn_wide {
            budget.spend_each(zones.iter().map(Vec::len).sum(), STEP)?;
            zones = cut_steps(zones);
        }
        let spans = zones
            .iter()
            .map(|zone| Span {
                from: 0,
                to: zone.len(),
            })
            .collect();
        let wide = zones.iter().map(|_| None).collect();
        let mut sheet = Self {
            frame,
            rings: points.into_iter().map(Ring::new).collect(),
            zones,
            spans,
            wide,
        };
        if turn_wide {
            sheet.turn(spacing, budget)?;
        }
        Ok(sheet)
    }

    /// Finds the wide zones and prepares them at 90°.
    fn turn(&mut self, spacing: f64, budget: &mut Budget) -> Result<(), StitchError> {
        let adjacent = zones::adjacency(&self.zones);
        let wide: Vec<bool> = self.zones.iter().map(|z| is_wide(z, spacing)).collect();
        let mut next = Vec::new();
        for zone in (0..self.zones.len()).filter(|&zone| wide[zone]) {
            // A wide zone takes the rows of its neighbours that are longer
            // than its columns, as long as they get shorter.
            let mut height = (self.zones[zone].len() + 1) as f64 * spacing;
            let mut ends = [Vec::new(), Vec::new()];
            for top in [false, true] {
                let facing = facing(&self.zones, &adjacent, zone, top);
                let mut taken = 0;
                for &other in facing.iter().filter(|&&other| !wide[other]) {
                    let (rows, span) = (&self.zones[other], &mut self.spans[other]);
                    let mut count = 0;
                    while span.to - span.from > 1 {
                        budget.spend(STEP)?;
                        let (row, after) = if top {
                            (&rows[span.from], &rows[span.from + 1])
                        } else {
                            (&rows[span.to - 1], &rows[span.to - 2])
                        };
                        if length(row) <= height + count as f64 * spacing
                            || length(row) <= length(after) + NARROWING
                        {
                            break;
                        }
                        if top {
                            span.from += 1;
                        } else {
                            span.to -= 1;
                        }
                        count += 1;
                    }
                    taken = taken.max(count);
                }
                height += taken as f64 * spacing;
                ends[usize::from(top)] = facing;
            }
            next.push((zone, ends));
        }
        for (zone, [below, above]) in next {
            self.wide[zone] = self.turned(zone, &below, &above, spacing, budget)?;
        }
        Ok(())
    }

    /// Boundary of a wide zone beyond its last row (`top`) or its first one, from
    /// left to right without the two row ends: up to the first row that each zone
    /// next to it keeps, or to the ring where there is none.
    fn closing(
        &self,
        zone: usize,
        next: &[usize],
        top: bool,
        spacing: f64,
        budget: &mut Budget,
    ) -> Result<Vec<Vec2>, StitchError> {
        let (rings, zones, spans) = (&self.rings, &self.zones, &self.spans);
        let zone = &zones[zone];
        let Some(row) = (if top { zone.last() } else { zone.first() }) else {
            return Ok(Vec::new());
        };
        let (low, high) = if top {
            (row.y, row.y + spacing)
        } else {
            (row.y - spacing, row.y)
        };
        let mut path = Vec::new();
        let mut at = row.left_at;
        for &other in next {
            budget.spend(ALLOCATION)?;
            let rows = &zones[other];
            let (first, kept) = if top {
                (0, spans[other].from)
            } else {
                (rows.len() - 1, spans[other].to - 1)
            };
            // The facing row can lie a rounding error outside the strip.
            let (low, high) = (low.min(rows[first].y), high.max(rows[first].y));
            path.extend(
                between(rings, at, rows[first].left_at, low, high, budget)?.unwrap_or_default(),
            );
            path.extend(side_path(rings, rows, true, first, kept, budget)?);
            path.extend(side_path(rings, rows, false, kept, first, budget)?);
            at = rows[first].right_at;
        }
        path.extend(between(rings, at, row.right_at, low, high, budget)?.unwrap_or_default());
        Ok(path)
    }

    /// A wide zone at 90°; `None` when it has no columns.
    fn turned(
        &self,
        zone: usize,
        below: &[usize],
        above: &[usize],
        spacing: f64,
        budget: &mut Budget,
    ) -> Result<Option<Wide>, StitchError> {
        let rows = &self.zones[zone];
        let last = rows.len() - 1;
        budget.spend(ALLOCATION)?;
        let bottom = self.closing(zone, below, false, spacing, budget)?;
        let mut top = self.closing(zone, above, true, spacing, budget)?;
        top.reverse();
        let right = side_path(&self.rings, rows, false, 0, last, budget)?;
        let left = side_path(&self.rings, rows, true, last, 0, budget)?;
        // Counter-clockwise from the left end of the first row.
        let mut points: Vec<Vec2> = Vec::new();
        let mut add = |point: Vec2| {
            if points.last() != Some(&point) {
                points.push(point);
            }
            points.len() - 1
        };
        let mut corners = [0; 4];
        corners[0] = add(end_of(&rows[0], true).1);
        for point in bottom {
            add(point);
        }
        for (k, &point) in right.iter().enumerate() {
            let vertex = add(point);
            if k == 0 {
                corners[1] = vertex;
            }
            corners[3] = vertex;
        }
        for point in top {
            add(point);
        }
        for (k, &point) in left.iter().enumerate() {
            let vertex = add(point);
            if k == 0 {
                corners[2] = vertex;
            }
        }
        // The side ends on the first point again.
        if points.len() > 1 && points.last() == points.first() {
            points.pop();
        }
        for corner in &mut corners {
            *corner %= points.len();
        }
        let ring: Vec<Vec2> = points.iter().map(|&p| TURNED.inward(p)).collect();
        if ring.len() < 3 || signed_area(&ring).abs() < 1e-9 {
            return Ok(None);
        }
        let sheet = Self::new(TURNED, vec![zones::closed(&ring)], spacing, false, budget)?;
        if sheet.zones.is_empty() {
            return Ok(None);
        }
        let mut runs = Vec::with_capacity(4);
        for (k, &vertex) in corners.iter().enumerate() {
            let start = sheet.rings[0].points[vertex];
            let steps = sheet.plan(start, vertex, budget)?;
            // The run goes on along the ring to the nearest corner.
            let end = steps.last().map(|step| {
                let out = sheet.exit(step.zone, step.corner);
                let zone = &sheet.zones[step.zone];
                end_of(
                    &zone[if out >= 2 { zone.len() - 1 } else { 0 }],
                    is_left(out),
                )
            });
            let mut run = Run {
                steps,
                back: Vec::new(),
                exit: k,
            };
            if let Some((at, point)) = end {
                let place = |corner: usize| sheet.rings[0].points[corners[corner]];
                run.exit = (0..4)
                    .min_by(|&a, &b| {
                        place(a)
                            .distance(point)
                            .total_cmp(&place(b).distance(point))
                            .then(a.cmp(&b))
                    })
                    .unwrap_or(k);
                let to = Anchor {
                    ring: 0,
                    edge: corners[run.exit],
                };
                budget.spend_each(sheet.rings[0].points.len(), STEP)?;
                run.back = vec![point];
                run.back.extend(zones::along_ring(
                    &sheet.rings,
                    at,
                    point,
                    to,
                    place(run.exit),
                ));
            }
            runs.push(run);
        }
        Ok(Some(Wide {
            sheet,
            corners,
            runs,
        }))
    }

    fn plan(
        &self,
        entry: Vec2,
        edge: usize,
        budget: &mut Budget,
    ) -> Result<Vec<Step>, StitchError> {
        // The plan asks for the exits many times.
        let exits: Vec<[usize; 4]> = (0..self.zones.len())
            .map(|zone| [0, 1, 2, 3].map(|corner| self.exit(zone, corner)))
            .collect();
        zones::plan_with(
            &self.rings,
            &self.zones,
            entry,
            edge,
            &|zone, corner| exits[zone][corner],
            budget,
        )
    }

    /// The rows of a zone long enough to be crossed, in sewing order.
    fn crossed(&self, zone: usize, corner: usize) -> Vec<usize> {
        let span = self.spans[zone];
        let mut kept: Vec<usize> = (span.from..span.to)
            .filter(|&k| length(&self.zones[zone][k]) >= SHORTEST_ROW)
            .collect();
        if corner >= 2 {
            kept.reverse();
        }
        kept
    }

    /// The corner where a zone ends when it starts at `corner`.
    fn exit(&self, zone: usize, corner: usize) -> usize {
        if let Some(wide) = &self.wide[zone] {
            return wide.runs[corner].exit;
        }
        let left = is_left(corner);
        let end_left = match self.crossed(zone, corner).len() {
            // Too thin for a satin: a run along the middle.
            0 => left,
            1 => !left,
            count => (count % 2 == 1) == left,
        };
        (if corner >= 2 { 0 } else { 2 }) + usize::from(!end_left)
    }

    fn sew(
        &self,
        sewing: &mut Sewing,
        steps: &[Step],
        start: Vec2,
        params: &SatinFillParams,
        budget: &mut Budget,
    ) -> Result<(), StitchError> {
        let mut current = start;
        for step in steps {
            let mut path = vec![current];
            path.extend_from_slice(&step.travel);
            sewing.follow(self.frame, &path, TRAVEL_PITCH, budget)?;
            if let Some(wide) = &self.wide[step.zone] {
                let run = &wide.runs[step.corner];
                let start = wide.sheet.rings[0].points[wide.corners[step.corner]];
                wide.sheet.sew(sewing, &run.steps, start, params, budget)?;
                sewing.follow(wide.sheet.frame, &run.back, TRAVEL_PITCH, budget)?;
            } else {
                self.sew_rows(sewing, step.zone, step.corner, params, budget)?;
            }
            let out = self.exit(step.zone, step.corner);
            let rows = &self.zones[step.zone];
            current = end_of(
                &rows[if out >= 2 { rows.len() - 1 } else { 0 }],
                is_left(out),
            )
            .1;
        }
        Ok(())
    }

    /// The middle of the rows from `from` to `to`, both included, within
    /// 0.1 mm.
    fn middle(
        &self,
        zone: usize,
        from: usize,
        to: usize,
        budget: &mut Budget,
    ) -> Result<Vec<Vec2>, StitchError> {
        let mut path: Vec<Vec2> = self.zones[zone][from.min(to)..=from.max(to)]
            .iter()
            .map(|row| Vec2::new((row.left + row.right) / 2.0, row.y))
            .collect();
        if from > to {
            path.reverse();
        }
        Ok(fit_chain(&path, 0.1, budget)?
            .into_iter()
            .map(|k| path[k])
            .collect())
    }

    /// One zone from its corner `corner` to its exit: the underlay along the
    /// middle, there and back, then one penetration per row on alternate
    /// sides.
    fn sew_rows(
        &self,
        sewing: &mut Sewing,
        zone: usize,
        corner: usize,
        params: &SatinFillParams,
        budget: &mut Budget,
    ) -> Result<(), StitchError> {
        let rows = &self.zones[zone];
        budget.spend(ALLOCATION.saturating_add(rows.len()))?;
        let left = is_left(corner);
        let last = rows.len() - 1;
        let (begin, end) = if corner >= 2 { (last, 0) } else { (0, last) };
        let kept = self.crossed(zone, corner);
        let (Some(&first), Some(&final_row)) = (kept.first(), kept.last()) else {
            let mut path = vec![end_of(&rows[begin], left).1];
            path.extend(self.middle(zone, begin, end, budget)?);
            sewing.follow(self.frame, &path, UNDERLAY_PITCH, budget)?;
            sewing.cover = sewing.model.len();
            return sewing.follow(
                self.frame,
                &[path[path.len() - 1], end_of(&rows[end], left).1],
                TRAVEL_PITCH,
                budget,
            );
        };
        let path = side_path(&self.rings, rows, left, begin, first, budget)?;
        sewing.follow(self.frame, &path, TRAVEL_PITCH, budget)?;
        if params.underlay && kept.len() > 3 {
            let mut path = self.middle(zone, first, final_row, budget)?;
            self.push_run(sewing, end_of(&rows[first], left).1, &path, budget)?;
            path.reverse();
            self.push_run(sewing, path[0], &path[1..], budget)?;
        }
        let place = |k: usize, left: bool| {
            let grow = if left {
                -params.pull_comp
            } else {
                params.pull_comp
            };
            end_of(&rows[k], left).1 + Vec2::new(grow, 0.0)
        };
        let mut side = left;
        for (i, &k) in kept.iter().enumerate() {
            if i > 0 {
                side = !side;
                let previous = kept[i - 1];
                if k.abs_diff(previous) > 1 {
                    // Over the rows too short to be crossed, along their
                    // middle.
                    let path = self.middle(zone, previous, k, budget)?;
                    self.push_run(sewing, place(previous, !side), &path, budget)?;
                }
            }
            sewing.cross(self.frame, place(k, side), params.split_mm)?;
        }
        if kept.len() == 1 {
            side = !side;
            sewing.cross(self.frame, place(first, side), params.split_mm)?;
        }
        let mut path = vec![place(final_row, side)];
        path.extend(side_path(&self.rings, rows, side, final_row, end, budget)?);
        sewing.follow(self.frame, &path, TRAVEL_PITCH, budget)
    }

    /// Running stitch from `from` through `path`.
    fn push_run(
        &self,
        sewing: &mut Sewing,
        from: Vec2,
        path: &[Vec2],
        budget: &mut Budget,
    ) -> Result<(), StitchError> {
        let mut previous = from;
        for &point in path {
            budget.spend(STEP)?;
            for p in divide_segment(previous, point, UNDERLAY_PITCH) {
                sewing.push(self.frame, p);
            }
            previous = point;
        }
        sewing.check()
    }
}

pub(crate) fn generate(
    region: &Region,
    params: &SatinFillParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    generate_within(region, params, &mut Budget::new(zones::WORK_BUDGET))
}

/// The satin of `region`, with its work counted against `budget`
/// (ADR 0018): past it, [`StitchError::TooLarge`].
pub(crate) fn generate_within(
    region: &Region,
    params: &SatinFillParams,
    budget: &mut Budget,
) -> Result<Vec<StitchPoint>, StitchError> {
    let origin = region.outer.start;
    let turn = (params.angle_deg != 0.0).then(|| {
        let (sin, cos) = sin_cos_deg(params.angle_deg);
        Frame { sin, cos }
    });
    let mut rings = Vec::with_capacity(1 + region.holes.len());
    for path in std::iter::once(&region.outer).chain(&region.holes) {
        let vertices =
            flatten(&path.map(|v| v - origin), 0.01).ok_or(StitchError::EmptyGeometry)?;
        budget.spend_each(1 + vertices.len(), STEP)?;
        let points: Vec<Vec2> = vertices
            .into_iter()
            .map(|v| turn.map_or(v.point, |t| t.inward(v.point)))
            .collect();
        rings.push(zones::closed(&points));
    }
    if rings[0].len() < 4 || signed_area(&rings[0]).abs() < 1e-12 {
        return Err(StitchError::EmptyGeometry);
    }
    let (edge, entry) = ties::entry(&rings[0]).ok_or(StitchError::EmptyGeometry)?;
    let direction = rings[0]
        .get(edge + 1)
        .and_then(|&next| (next - entry).normalized())
        .unwrap_or(Vec2::new(1.0, 0.0));
    let sheet = Sheet::new(UPRIGHT, rings, 1.0 / params.density, true, budget)?;
    if sheet.zones.is_empty() {
        return Err(StitchError::EmptyGeometry);
    }
    let steps = sheet.plan(entry, edge, budget)?;
    let mut sewing = Sewing {
        model: vec![ModelPoint {
            point: entry,
            kind: Kind::Jump,
            tie: false,
        }],
        cover: 0,
    };
    sewing.push(UPRIGHT, entry);
    for point in ties::start(entry, direction, false) {
        satin::push(&mut sewing.model, point, true);
    }
    sheet.sew(&mut sewing, &steps, entry, params, budget)?;
    let mut model = sewing.model;
    model.truncate(sewing.cover);
    let last = model.last().ok_or(StitchError::EmptyGeometry)?.point;
    let direction = model
        .iter()
        .rev()
        .find_map(|p| (last - p.point).normalized())
        .unwrap_or(direction);
    for point in ties::end(last, direction, 0.2) {
        satin::push(&mut model, point, true);
    }
    for point in &mut model {
        if let Some(turn) = turn {
            point.point = turn.outward(point.point);
        }
        point.point += origin;
    }
    Ok(quantize(&model))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Path;
    use ricuci_geom::{Seg, horizontal_intersections};

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn polygon(points: &[(f64, f64)]) -> Path {
        Path::polygon(&points.iter().map(|&(x, y)| v(x, y)).collect::<Vec<_>>())
    }

    fn letter_l() -> Region {
        Region::new(polygon(&[
            (0.0, 0.0),
            (12.0, 0.0),
            (12.0, 3.0),
            (3.0, 3.0),
            (3.0, 20.0),
            (0.0, 20.0),
        ]))
    }

    fn letter_o() -> Region {
        Region {
            outer: Path::ellipse(Vec2::ZERO, 8.0, 10.0),
            holes: vec![Path::ellipse(Vec2::ZERO, 5.0, 7.0)],
        }
    }

    fn letter_a() -> Region {
        Region {
            outer: polygon(&[
                (0.0, 0.0),
                (3.0, 0.0),
                (4.5, 5.0),
                (11.5, 5.0),
                (13.0, 0.0),
                (16.0, 0.0),
                (9.7, 20.0),
                (6.3, 20.0),
            ]),
            holes: vec![polygon(&[(5.3, 8.0), (10.7, 8.0), (8.0, 16.5)])],
        }
    }

    fn letter_s() -> Region {
        Region::new(Path {
            start: v(0.0, 3.0),
            segs: vec![
                Seg::Cubic(v(4.0, -1.0), v(13.0, -1.0), v(13.0, 5.5)),
                Seg::Cubic(v(13.0, 12.0), v(3.5, 10.0), v(3.5, 14.5)),
                Seg::Cubic(v(3.5, 18.0), v(9.0, 18.0), v(11.5, 15.5)),
                Seg::Line(v(12.5, 18.0)),
                Seg::Cubic(v(8.0, 22.0), v(0.5, 20.0), v(0.5, 14.5)),
                Seg::Cubic(v(0.5, 7.5), v(10.0, 9.0), v(10.0, 5.5)),
                Seg::Cubic(v(10.0, 2.0), v(4.0, 2.5), v(1.5, 5.5)),
            ],
            closed: true,
        })
    }

    /// A comb: teeth of `width` mm, 10 mm long, on a back 3 mm high.
    fn comb(teeth: u32, width: f64) -> Region {
        let mut points = vec![(0.0, 0.0)];
        for i in 0..teeth {
            let x = 2.0 * width * f64::from(i);
            points.extend([(x, 3.0), (x, 13.0), (x + width, 13.0), (x + width, 3.0)]);
        }
        points.push((points[points.len() - 1].0, 0.0));
        Region::new(polygon(&points))
    }

    /// Stars with pseudo-random radii, some with a hole.
    fn star(seed: u64) -> Region {
        let mut state = seed;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let count = 5 + (seed % 14);
        let mut ring = |low: f64, high: f64| -> Path {
            let points: Vec<(f64, f64)> = (0..count)
                .map(|k| {
                    let (s, c) = sin_cos_deg(360.0 * k as f64 / count as f64 + 3.0);
                    let r = low + (high - low) * next();
                    (r * c, r * s)
                })
                .collect();
            polygon(&points)
        };
        let outer = ring(4.0, 14.0);
        let holes = if seed.is_multiple_of(2) {
            vec![ring(0.8, 2.6)]
        } else {
            Vec::new()
        };
        Region { outer, holes }
    }

    fn rings_of(region: &Region) -> Vec<Vec<Vec2>> {
        std::iter::once(&region.outer)
            .chain(&region.holes)
            .map(|path| {
                let points: Vec<Vec2> = flatten(path, 0.01)
                    .unwrap()
                    .iter()
                    .map(|v| v.point)
                    .collect();
                zones::closed(&points)
            })
            .collect()
    }

    fn inside(rings: &[Vec<Vec2>], p: Vec2) -> bool {
        let left: usize = rings
            .iter()
            .map(|ring| {
                horizontal_intersections(ring, p.y)
                    .iter()
                    .filter(|&&x| x < p.x)
                    .count()
            })
            .sum();
        left % 2 == 1
    }

    fn off_rings(rings: &[Vec<Vec2>], p: Vec2) -> f64 {
        rings
            .iter()
            .flat_map(|ring| ring.windows(2))
            .map(|w| distance_to_segment(p, w[0], w[1]))
            .fold(f64::INFINITY, f64::min)
    }

    fn sewn(region: &Region) -> Vec<Vec2> {
        let points = generate(region, &SatinFillParams::default()).unwrap();
        assert_eq!(points[0].kind, Kind::Jump);
        assert!(points[1..].iter().all(|p| p.kind == Kind::Stitch));
        points[1..].iter().map(|p| p.to_mm()).collect()
    }

    /// No stitch leaves the region by more than `margin`.
    fn assert_inside(name: &str, region: &Region, margin: f64) {
        let rings = rings_of(region);
        for w in sewn(region).windows(2) {
            for k in 0..=10 {
                let p = w[0].lerp(w[1], f64::from(k) / 10.0);
                assert!(
                    inside(&rings, p) || off_rings(&rings, p) <= margin,
                    "{name}: {p:?} on the stitch {w:?} is outside"
                );
            }
        }
    }

    /// Every point of the region is within `gap` of a stitch.
    fn assert_covered(name: &str, region: &Region, gap: f64) {
        let rings = rings_of(region);
        let points = sewn(region);
        let bounds = ricuci_geom::bounds(&rings[0]).unwrap();
        let mut y = bounds.0.y;
        while y < bounds.1.y {
            let mut x = bounds.0.x;
            while x < bounds.1.x {
                let p = v(x, y);
                if inside(&rings, p) && off_rings(&rings, p) > 0.2 {
                    let near = points
                        .windows(2)
                        .any(|w| distance_to_segment(p, w[0], w[1]) <= gap);
                    assert!(near, "{name}: {p:?} is bare");
                }
                x += 0.37;
            }
            y += 0.37;
        }
    }

    #[test]
    fn letters_are_covered_and_stay_inside() {
        for (name, region) in [
            ("L", letter_l()),
            ("O", letter_o()),
            ("A", letter_a()),
            ("S", letter_s()),
            ("comb", comb(8, 1.5)),
        ] {
            assert_inside(name, &region, 0.3);
            assert_covered(name, &region, 0.35);
        }
    }

    #[test]
    fn irregular_shapes_have_no_jump_and_stay_inside() {
        for seed in 1..=60 {
            let region = star(seed);
            assert_inside(&format!("star {seed}"), &region, 0.4);
        }
    }

    #[test]
    fn a_step_cuts_a_zone_and_a_round_end_does_not() {
        let zones_of = |region: &Region| {
            let rings = rings_of(region);
            let mut budget = Budget::new(zones::WORK_BUDGET);
            let zones = zones::decompose(&rings[0], &rings[1..], 1.0 / 4.5, 0.0, None, &mut budget)
                .unwrap();
            (zones.len(), cut_steps(zones).len())
        };
        assert_eq!(zones_of(&letter_l()), (1, 2));
        let disc = Region::new(Path::ellipse(Vec2::ZERO, 20.0, 20.0));
        assert_eq!(zones_of(&disc), (1, 1));
        assert_eq!(zones_of(&letter_o()), (4, 4));
    }

    #[test]
    fn a_shape_too_thin_for_a_satin_gets_a_run() {
        let hair = Region::new(polygon(&[(0.0, 0.0), (0.2, 0.0), (0.2, 12.0), (0.0, 12.0)]));
        let points = sewn(&hair);
        assert!(points.iter().any(|p| p.y > 11.5));
        // The starting tie is longer than the shape is wide.
        assert!(points.iter().all(|p| (-0.01..=0.41).contains(&p.x)));
    }

    #[test]
    fn pull_compensation_grows_both_sides() {
        let stem = Region::new(polygon(&[(0.0, 0.0), (3.0, 0.0), (3.0, 20.0), (0.0, 20.0)]));
        let params = SatinFillParams {
            pull_comp: 0.3,
            ..SatinFillParams::default()
        };
        let points = generate(&stem, &params).unwrap();
        let (low, high) = points
            .iter()
            .fold((i32::MAX, i32::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
        assert_eq!((low, high), (-3, 33));
    }

    #[test]
    fn the_work_budget_stops_the_satin() {
        let region = letter_o();
        let params = SatinFillParams::default();
        let mut budget = Budget::new(zones::WORK_BUDGET);
        let points = generate_within(&region, &params, &mut budget).unwrap();
        let units = zones::WORK_BUDGET - budget.left();
        assert!(units < zones::WORK_BUDGET / 100, "{units} units");
        assert_eq!(
            generate_within(&region, &params, &mut Budget::new(units - 1)),
            Err(StitchError::TooLarge)
        );
        assert_eq!(
            generate_within(&region, &params, &mut Budget::new(units)),
            Ok(points)
        );
    }

    /// Thousands of teeth thinner than the rows, as in the fill: an answer
    /// within the budget, whatever it is.
    #[test]
    fn a_fine_comb_ends() {
        let result = generate(&comb(1200, 0.2), &SatinFillParams::default());
        assert!(matches!(result, Ok(_) | Err(StitchError::TooLarge)));
    }
}
