// SPDX-License-Identifier: AGPL-3.0-or-later
//! Deterministic scanline fill in model coordinates.
use crate::{
    FillParams, Kind, Path, Region, StitchError, StitchPoint, Vec2,
    quant::{ModelPoint, quantize},
    ties, zones,
};
use ricuci_geom::{
    bounds, divide_segment, flatten, horizontal_intersections, inset_polygon, is_convex,
    rotate_closed, signed_area, sin_cos_deg,
};

#[derive(Clone, Copy)]
struct Row {
    y: f64,
    left: f64,
    right: f64,
    /// Place in the row grid, which gives the phase of the penetrations:
    /// counted from the anchor when there is one, so it can be negative.
    index: f64,
}

/// The row grid of another region (ADR 0022, point 4), as the heights of one
/// of its lines in the frame of the rows and in the frame of the underlay.
#[derive(Clone, Copy, Default)]
struct Grid {
    rows: Option<f64>,
    underlay: Option<f64>,
}

impl Grid {
    /// The grid through `anchor`, a point in the frame of the region.
    fn through(anchor: Vec2, angle_deg: f64) -> Self {
        let height = |angle: f64| {
            let (s, c) = sin_cos_deg(angle);
            anchor.rotated(-s, c).y
        };
        Self {
            rows: Some(height(angle_deg)),
            underlay: Some(height(angle_deg + 90.0)),
        }
    }
}

/// Place of scanline `index`, at height `y`, in the grid through `base`.
fn place(index: usize, y: f64, spacing: f64, base: Option<f64>) -> f64 {
    base.map_or(index as f64, |base| ((y - base) / spacing).round())
}

/// Rows of a convex polygon. Every scanline visits every edge.
fn rows(
    poly: &[Vec2],
    spacing: f64,
    compensation: f64,
    base: Option<f64>,
    budget: &mut zones::Budget,
) -> Result<Vec<Row>, StitchError> {
    let (min, max) = bounds(poly).ok_or(StitchError::EmptyGeometry)?;
    let start = zones::first_row(min.y, spacing, base);
    let count = ((max.y - start) / spacing).floor();
    if !count.is_finite() || count > 1_000_000.0 {
        return Err(StitchError::InvalidParameter { name: "density" });
    }
    budget.spend_each(
        count as usize + 1,
        zones::ALLOCATION.saturating_add(poly.len()),
    )?;
    let mut result = Vec::new();
    for k in 0..=count as usize {
        let y = start + k as f64 * spacing;
        // The polygon is convex (concave ones go through the zones): a row
        // through a vertex can list it twice, the row is still first to last.
        let xs = horizontal_intersections(poly, y);
        if let (Some(&left), Some(&right)) = (xs.first(), xs.last())
            && xs.len() >= 2
            && right > left
        {
            result.push(Row {
                y,
                left: left - compensation,
                right: right + compensation,
                index: place(k, y, spacing, base),
            });
        }
    }
    Ok(result)
}

fn push(out: &mut Vec<ModelPoint>, point: Vec2, tie: bool) {
    out.push(ModelPoint {
        point,
        kind: Kind::Stitch,
        tie,
    });
}
fn segment(out: &mut Vec<ModelPoint>, a: Vec2, b: Vec2, pitch: f64) {
    for p in divide_segment(a, b, pitch) {
        push(out, p, false);
    }
}
/// Travel along the inset of a convex contour. `ties::travel` insets the
/// contour again at every call, and the inset checks every vertex against
/// every edge.
fn travel(
    out: &mut Vec<ModelPoint>,
    contour: &[Vec2],
    from: Vec2,
    to: Vec2,
    budget: &mut zones::Budget,
) -> Result<(), StitchError> {
    budget.spend(polygon_work(contour.len()))?;
    if let Some(path) = ties::travel(contour, from, to) {
        for p in path {
            push(out, p, false);
        }
    } else {
        segment(out, from, to, 2.5);
    }
    Ok(())
}

/// Work of an inset of a convex polygon of `vertices` vertices (the first
/// one repeated at the end), with the passes over its vertices around it.
/// The inset checks every vertex against every edge below 1024 vertices
/// (`FAST_INSET_VERTICES` in `ricuci-geom`), and with a binary search from
/// there on.
fn polygon_work(vertices: usize) -> usize {
    if vertices.saturating_sub(1) < 1024 {
        vertices
            .saturating_mul(vertices)
            .saturating_add(vertices.saturating_mul(8))
    } else {
        let levels = usize::BITS as usize - vertices.leading_zeros() as usize;
        vertices.saturating_mul(levels.saturating_add(12))
    }
}
fn row_points(row: Row, pitch: f64, freq: f64, forward: bool, border: bool) -> Vec<Vec2> {
    let mut points = Vec::new();
    let phase = (row.index * freq * pitch).rem_euclid(pitch);
    let mut x = row.left + phase;
    if x - row.left < 0.3 {
        x += pitch;
    }
    while x < row.right - 0.3 {
        points.push(Vec2::new(x, row.y));
        x += pitch;
    }
    if border {
        points.push(Vec2::new(row.right, row.y));
    }
    if !forward {
        points.reverse();
        if border {
            points.remove(0);
            points.push(Vec2::new(row.left, row.y));
        }
    }
    points
}
fn sew_rows(out: &mut Vec<ModelPoint>, scan: &[Row], pitch: f64, freq: f64, sin: f64, cos: f64) {
    for (i, row) in scan.iter().enumerate() {
        for p in row_points(*row, pitch, freq, i % 2 == 0, true) {
            push(out, p.rotated(sin, cos), false);
        }
    }
}

/// Inset of a zone by `inset` (ADR 0017, point 5: the underlay of a zone
/// on its shrunk contour), as closed contours in the region frame.
///
/// A row keeps the part where a disc of radius `inset` centred on it stays
/// within the rows less than `inset` above and below, and within the first
/// and the last row. Runs of at least two rows with overlapping parts are the
/// pieces. The work is linear in the rows times the rows within `inset`: the
/// boolean offset of the whole zone grows faster than linearly with its
/// vertices.
fn zone_inset(
    zone: &[zones::Row],
    inset: f64,
    sin: f64,
    cos: f64,
    budget: &mut zones::Budget,
) -> Result<Vec<Vec<Vec2>>, StitchError> {
    let (Some(first), Some(last)) = (zone.first(), zone.last()) else {
        return Ok(Vec::new());
    };
    let mut pieces = Vec::new();
    let mut run: Vec<(f64, f64, f64)> = Vec::new();
    let mut low = 0;
    for k in 0..=zone.len() {
        let mut part = None;
        budget.spend(1)?;
        if let Some(row) = zone.get(k)
            && first.y <= row.y - inset
            && row.y + inset <= last.y
        {
            let y = row.y;
            while zone[low].y < y - inset {
                low += 1;
            }
            let window = &zone[low..];
            let window = &window[..window.partition_point(|other| other.y <= y + inset)];
            budget.spend(window.len())?;
            let (mut left, mut right) = (f64::NEG_INFINITY, f64::INFINITY);
            for other in window {
                let dy = other.y - y;
                let half = (inset * inset - dy * dy).max(0.0).sqrt();
                left = left.max(other.left + half);
                right = right.min(other.right - half);
            }
            part = (left < right).then_some((y, left, right));
        }
        match part {
            Some(part)
                if run
                    .last()
                    .is_none_or(|&(_, l, r)| part.1 <= r && l <= part.2) =>
            {
                run.push(part);
            }
            _ => {
                if run.len() >= 2 {
                    pieces.push(inset_contour(&run, sin, cos, budget)?);
                }
                run.clear();
                run.extend(part);
            }
        }
    }
    Ok(pieces)
}

/// Contour of a run of row parts: up the left ends, down the right ends,
/// with a chord fit within 0.02 mm. Not closed.
///
/// The ends of the first and the last row are kept; each side is fitted
/// alone, as `ricuci_geom::reduce_vertices` does with those four ends as
/// nodes.
fn inset_contour(
    run: &[(f64, f64, f64)],
    sin: f64,
    cos: f64,
    budget: &mut zones::Budget,
) -> Result<Vec<Vec2>, StitchError> {
    let left: Vec<Vec2> = run.iter().map(|&(y, left, _)| Vec2::new(left, y)).collect();
    let right: Vec<Vec2> = run
        .iter()
        .rev()
        .map(|&(y, _, right)| Vec2::new(right, y))
        .collect();
    let mut contour = Vec::new();
    for side in [left, right] {
        for k in fit_chain(&side, 0.02, budget)? {
            contour.push(side[k].rotated(sin, cos));
        }
    }
    Ok(contour)
}

/// Most vertices of the hull that one chord of [`fit_chain`] checks. Past it
/// the chord ends early: the fit stays within its tolerance, with one more
/// vertex. The sides of real shapes stay far below it: along an edge of the
/// region the row ends are aligned, so the hull of a chord has about one
/// vertex per edge of the region it spans.
const FIT_HULL_LIMIT: usize = 64;

/// Distance from `p` to the segment from `a` to `b`, computed as in
/// `ricuci_geom::reduce_vertices`.
pub(crate) fn distance_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let l = d.length_squared();
    if l == 0.0 {
        return p.distance(a);
    }
    p.distance(a + d * ((p - a).dot(d) / l).clamp(0.0, 1.0))
}

/// Convex hull of points that come in strictly monotone order of y, kept as
/// its two sides by Andrew's monotone chain: each point enters once and
/// leaves at most once.
struct Hull {
    /// The side where the chain turns clockwise, first to last point.
    one: Vec<Vec2>,
    /// The other side, first to last point.
    other: Vec<Vec2>,
    /// False when the points are not monotone in y: every point stays.
    convex: bool,
}

impl Hull {
    fn clear(&mut self) {
        self.one.clear();
        self.other.clear();
    }

    fn push(&mut self, p: Vec2) {
        let turn = |a: Vec2, b: Vec2| (b - a).cross(p - a);
        if self.convex {
            while let [.., a, b] = self.one[..]
                && turn(a, b) >= 0.0
            {
                self.one.pop();
            }
            while let [.., a, b] = self.other[..]
                && turn(a, b) <= 0.0
            {
                self.other.pop();
            }
            self.other.push(p);
        }
        self.one.push(p);
    }

    /// Every vertex once: the first and the last point are on both sides.
    fn vertices(&self) -> impl Iterator<Item = Vec2> + '_ {
        let inner = self
            .other
            .get(1..self.other.len().saturating_sub(1))
            .unwrap_or(&[]);
        self.one.iter().chain(inner).copied()
    }

    fn len(&self) -> usize {
        self.one.len() + self.other.len().saturating_sub(2)
    }
}

/// Indices of the points of a chain kept by a greedy chord fit within
/// `tolerance`, both ends included: from each kept point, the farthest point
/// such that every point in between lies within `tolerance` of the chord.
/// It is the fit of `ricuci_geom::reduce_vertices` with the ends as the only
/// nodes.
///
/// The points in between are checked through their convex hull: the
/// distance to a segment is a convex function, so its largest value over
/// the points is at a vertex of their hull. The rows of a zone are monotone
/// in y, so the hull grows in constant amortised time, and the work is
/// linear in the points (at most [`FIT_HULL_LIMIT`] checks per point).
pub(crate) fn fit_chain(
    points: &[Vec2],
    tolerance: f64,
    budget: &mut zones::Budget,
) -> Result<Vec<usize>, StitchError> {
    let count = points.len();
    let mut kept = Vec::new();
    if count == 0 {
        return Ok(kept);
    }
    kept.push(0);
    let convex =
        points.windows(2).all(|w| w[0].y < w[1].y) || points.windows(2).all(|w| w[0].y > w[1].y);
    let mut hull = Hull {
        one: Vec::new(),
        other: Vec::new(),
        convex,
    };
    let mut start = 0;
    while start + 1 < count {
        let mut end = start + 1;
        hull.clear();
        hull.push(points[end]);
        while end + 1 < count && hull.len() <= FIT_HULL_LIMIT {
            let candidate = end + 1;
            let (a, b) = (points[start], points[candidate]);
            budget.spend(1 + hull.len())?;
            if hull
                .vertices()
                .any(|p| distance_to_segment(p, a, b) > tolerance)
            {
                break;
            }
            end = candidate;
            hull.push(points[end]);
        }
        kept.push(end);
        start = end;
    }
    Ok(kept)
}

/// A zone that is not sewn yet: the travel of its underlay runs inside it.
struct Inside<'a> {
    rings: &'a [zones::Ring],
    zone: &'a [zones::Row],
    sin: f64,
    cos: f64,
}

impl Inside<'_> {
    /// Travel between two points of the region frame: the shortest path
    /// through the zone, in stitches up to 2.5 mm.
    fn travel(
        &self,
        out: &mut Vec<ModelPoint>,
        budget: &mut zones::Budget,
        from: Vec2,
        to: Vec2,
    ) -> Result<(), StitchError> {
        let (sin, cos) = (self.sin, self.cos);
        let path = zones::funnel(
            self.rings,
            self.zone,
            from.rotated(-sin, cos),
            to.rotated(-sin, cos),
            budget,
        )?;
        for w in path.windows(2) {
            for point in divide_segment(w[0], w[1], 2.5) {
                push(out, point.rotated(sin, cos), false);
            }
        }
        Ok(())
    }
}

/// Underlay of one zone, from its starting corner back to it. Every travel
/// stays inside the zone, whose rows come next.
fn sew_zone_underlay(
    out: &mut Vec<ModelPoint>,
    inside: &Inside<'_>,
    p: &FillParams,
    corner: Vec2,
    base: Option<f64>,
    budget: &mut zones::Budget,
) -> Result<(), StitchError> {
    let (sin, cos) = (inside.sin, inside.cos);
    let zone = inside.zone;
    budget.spend(zones::ALLOCATION)?;
    let mut current = corner;
    for mut contour in zone_inset(zone, p.underlay_inset, sin, cos, budget)? {
        if contour.len() < 3 {
            continue;
        }
        budget.spend(contour.len())?;
        // The contour starts at its vertex nearest to the current point.
        let nearest = (0..contour.len())
            .min_by(|&a, &b| {
                (contour[a] - current)
                    .length_squared()
                    .total_cmp(&(contour[b] - current).length_squared())
                    .then(a.cmp(&b))
            })
            .unwrap_or(0);
        contour.rotate_left(nearest);
        contour.push(contour[0]);
        inside.travel(out, budget, current, contour[0])?;
        for edge in contour.windows(2) {
            segment(out, edge[0], edge[1], 2.5);
        }
        current = contour[0];
        let (s, c) = sin_cos_deg(p.angle_deg + 90.0);
        let outer: Vec<_> = contour.iter().map(|v| v.rotated(-s, c)).collect();
        let scans = zones::decompose(&outer, &[], p.underlay_spacing, 0.0, base, budget)?;
        for scan in scans {
            for (i, row) in scan.iter().enumerate() {
                let forward = i % 2 == 0;
                let start =
                    Vec2::new(if forward { row.left } else { row.right }, row.y).rotated(s, c);
                inside.travel(out, budget, current, start)?;
                let row = Row {
                    y: row.y,
                    left: row.left,
                    right: row.right,
                    index: place(row.index, row.y, p.underlay_spacing, base),
                };
                for point in row_points(row, 4.0, p.frequency, forward, true) {
                    push(out, point.rotated(s, c), false);
                }
                if i == 0 {
                    for point in row_points(row, 4.0, p.frequency, false, true) {
                        push(out, point.rotated(s, c), false);
                    }
                }
                current = out.last().map_or(start, |point| point.point);
                if out.len() > crate::MAX_STITCHES as usize {
                    return Err(StitchError::TooLarge);
                }
            }
        }
    }
    inside.travel(out, budget, current, corner)?;
    Ok(())
}

/// Rows of one zone from its starting corner, turning along the ring
/// between two rows. Returns the end of the last row, in the frame of the
/// rows.
fn sew_zone_rows(
    out: &mut Vec<ModelPoint>,
    layout: &zones::Layout,
    zone: &[zones::Row],
    corner: usize,
    p: &FillParams,
    base: Option<f64>,
) -> Result<Vec2, StitchError> {
    let (sin, cos) = (layout.sin, layout.cos);
    let count = zone.len();
    let reverse = corner >= 2;
    let start_left = corner.is_multiple_of(2);
    let mut end: Option<(zones::Anchor, Vec2)> = None;
    for i in 0..count {
        let row = zone[if reverse { count - 1 - i } else { i }];
        let forward = (i % 2 == 0) == start_left;
        let (start_at, start) = if forward {
            (row.left_at, Vec2::new(row.left, row.y))
        } else {
            (row.right_at, Vec2::new(row.right, row.y))
        };
        if let Some((at, point)) = end {
            let mut previous = point;
            for next in zones::along_ring(&layout.rings, at, point, start_at, start) {
                for q in divide_segment(previous, next, 2.5) {
                    push(out, q.rotated(sin, cos), false);
                }
                previous = next;
            }
        }
        if p.pull_comp > 0.0 {
            let x = if forward {
                row.left - p.pull_comp
            } else {
                row.right + p.pull_comp
            };
            push(out, Vec2::new(x, row.y).rotated(sin, cos), false);
        }
        let wide = Row {
            y: row.y,
            left: row.left - p.pull_comp,
            right: row.right + p.pull_comp,
            index: place(row.index, row.y, 1.0 / p.density, base),
        };
        for point in row_points(wide, p.pitch, p.frequency, forward, true) {
            push(out, point.rotated(sin, cos), false);
        }
        if p.pull_comp > 0.0 {
            let x = if forward {
                wide.right - p.pull_comp
            } else {
                wide.left + p.pull_comp
            };
            push(out, Vec2::new(x, row.y).rotated(sin, cos), false);
        }
        end = Some(if forward {
            (row.right_at, Vec2::new(row.right, row.y))
        } else {
            (row.left_at, Vec2::new(row.left, row.y))
        });
        if out.len() > crate::MAX_STITCHES as usize {
            return Err(StitchError::TooLarge);
        }
    }
    end.map(|(_, point)| point)
        .ok_or(StitchError::EmptyGeometry)
}

/// Fill in zones (ADR 0017, point 5): each zone in the order of the plan,
/// with its underlay, then its rows. The object ends where the last row
/// ends: a travel back to the entry would cross sewn zones.
fn generate_zones(
    region: &Region,
    p: &FillParams,
    origin: Vec2,
    poly: &[Vec2],
    grid: Grid,
    budget: &mut zones::Budget,
) -> Result<Vec<StitchPoint>, StitchError> {
    let mut holes = Vec::with_capacity(region.holes.len());
    for hole in &region.holes {
        let local = hole.map(|v| v - origin);
        let vertices = flatten(&local, 0.01).ok_or(StitchError::EmptyGeometry)?;
        holes.push(vertices.into_iter().map(|v| v.point).collect::<Vec<_>>());
    }
    let layout = zones::layout(
        poly,
        &holes,
        p.angle_deg,
        1.0 / p.density,
        grid.rows,
        budget,
    )?;
    let (sin, cos) = (layout.sin, layout.cos);
    let entry = layout.entry;
    let mut out = vec![ModelPoint {
        point: entry,
        kind: Kind::Jump,
        tie: false,
    }];
    push(&mut out, entry, false);
    for point in ties::start(entry, layout.entry_direction, false) {
        push(&mut out, point, true);
    }
    let mut current = entry.rotated(-sin, cos);
    for step in &layout.steps {
        for &next in &step.travel {
            for point in divide_segment(current, next, 2.5) {
                push(&mut out, point.rotated(sin, cos), false);
            }
            current = next;
        }
        if out.len() > crate::MAX_STITCHES as usize {
            return Err(StitchError::TooLarge);
        }
        let zone = &layout.zones[step.zone];
        if p.underlay {
            let inside = Inside {
                rings: &layout.rings,
                zone,
                sin,
                cos,
            };
            sew_zone_underlay(
                &mut out,
                &inside,
                p,
                current.rotated(sin, cos),
                grid.underlay,
                budget,
            )?;
        }
        current = sew_zone_rows(&mut out, &layout, zone, step.corner, p, grid.rows)?;
    }
    let last = out.last().map_or(entry, |point| point.point);
    let before = out
        .iter()
        .rev()
        .map(|point| point.point)
        .find(|&point| point != last);
    let direction = before
        .and_then(|before| (last - before).normalized())
        .unwrap_or(layout.entry_direction);
    for point in ties::end(last, direction, 0.2) {
        push(&mut out, point, true);
    }
    for point in &mut out {
        point.point += origin;
    }
    Ok(quantize(&out))
}

pub(crate) fn generate(region: &Region, p: &FillParams) -> Result<Vec<StitchPoint>, StitchError> {
    generate_within(region, p, None, &mut zones::Budget::new(zones::WORK_BUDGET))
}

/// The checks of the generator on `region` and its parameters.
fn check(region: &Region, p: &FillParams) -> Result<(), StitchError> {
    if !region.outer.closed {
        return Err(StitchError::OpenRegion);
    }
    if !region.outer.is_finite() {
        return Err(StitchError::NonFinite);
    }
    for (name, value) in [
        ("density", p.density),
        ("pitch", p.pitch),
        ("underlay_spacing", p.underlay_spacing),
        ("underlay_inset", p.underlay_inset),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(StitchError::InvalidParameter { name });
        }
    }
    if !p.angle_deg.is_finite() {
        return Err(StitchError::InvalidParameter { name: "angle_deg" });
    }
    if !p.frequency.is_finite() || !(0.0..1.0).contains(&p.frequency) {
        return Err(StitchError::InvalidParameter { name: "frequency" });
    }
    if !p.pull_comp.is_finite() || p.pull_comp < 0.0 {
        return Err(StitchError::InvalidParameter { name: "pull_comp" });
    }
    Ok(())
}

/// The polygon of the outer contour `local`, closed, with few vertices.
fn outline(local: &Path, budget: &mut zones::Budget) -> Result<Vec<Vec2>, StitchError> {
    let mut vertices = flatten(local, 0.01).ok_or(StitchError::EmptyGeometry)?;
    budget.spend(vertices.len())?;
    ricuci_geom::reduce_vertices(&mut vertices, 0.08);
    let poly: Vec<Vec2> = vertices
        .iter()
        .filter(|v| v.node)
        .map(|v| v.point)
        .collect();
    if poly.len() < 4 || signed_area(&poly).abs() < 1e-12 {
        return Err(StitchError::EmptyGeometry);
    }
    Ok(poly)
}

/// The anchor of the grid of `region` ([`crate::fill_row_anchor`]).
///
/// It is on the first row, where that row crosses the first line of the
/// underlay: one point fixes both grids. The underlay of a region sewn in
/// zones has a grid for each zone; the anchor takes the line that the inset
/// alone would give.
pub(crate) fn anchor(
    region: &Region,
    p: &FillParams,
    budget: &mut zones::Budget,
) -> Result<Vec2, StitchError> {
    check(region, p)?;
    let origin = region.outer.start;
    let local = region.outer.map(|v| v - origin);
    let mut poly = outline(&local, budget)?;
    let simple = is_convex(&poly) && region.holes.is_empty();
    if !simple {
        poly = flatten(&local, 0.01)
            .ok_or(StitchError::EmptyGeometry)?
            .into_iter()
            .map(|v| v.point)
            .collect();
    }
    let lowest = |points: &[Vec2], angle: f64| {
        let (s, c) = sin_cos_deg(angle);
        points
            .iter()
            .map(|v| v.rotated(-s, c).y)
            .fold(f64::INFINITY, f64::min)
    };
    let inset = if simple && p.underlay {
        budget.spend(polygon_work(poly.len()))?;
        inset_polygon(&poly, p.underlay_inset, 3.0)
    } else {
        None
    };
    let under = match &inset {
        Some(inset) => lowest(inset, p.angle_deg + 90.0),
        None => lowest(&poly, p.angle_deg + 90.0) + p.underlay_inset,
    };
    let (s, c) = sin_cos_deg(p.angle_deg);
    // A quarter turn between the two frames: a height in the frame of the
    // underlay is minus an x in the frame of the rows.
    Ok(Vec2::new(-under, lowest(&poly, p.angle_deg)).rotated(s, c) + origin)
}

/// The fill of `region`, with its work counted against `budget`
/// (ADR 0018): past it, [`StitchError::TooLarge`]. With `through`, its rows
/// are on the grid of that anchor.
pub(crate) fn generate_within(
    region: &Region,
    p: &FillParams,
    through: Option<Vec2>,
    budget: &mut zones::Budget,
) -> Result<Vec<StitchPoint>, StitchError> {
    check(region, p)?;
    let origin = region.outer.start;
    let grid = match through {
        // Its own anchor: the fill without an anchor, bit for bit.
        Some(point) if anchor(region, p, budget)? != point => {
            Grid::through(point - origin, p.angle_deg)
        }
        _ => Grid::default(),
    };
    let local = region.outer.map(|v| v - origin);
    let poly = outline(&local, budget)?;
    if !is_convex(&poly) || !region.holes.is_empty() {
        let accurate: Vec<_> = flatten(&local, 0.01)
            .ok_or(StitchError::EmptyGeometry)?
            .into_iter()
            .map(|v| v.point)
            .collect();
        return generate_zones(region, p, origin, &accurate, grid, budget);
    }
    let (_, end) = ties::entry(&poly).ok_or(StitchError::EmptyGeometry)?;
    let inset = if p.underlay {
        budget.spend(polygon_work(poly.len()))?;
        inset_polygon(&poly, p.underlay_inset, 3.0)
    } else {
        None
    };
    let (entry_edge, entry) =
        ties::entry(inset.as_deref().unwrap_or(&poly)).ok_or(StitchError::EmptyGeometry)?;
    let contour = inset.as_deref().unwrap_or(&poly);
    let loop_path = rotate_closed(contour, entry_edge, entry).ok_or(StitchError::EmptyGeometry)?;
    let direction = (loop_path[1] - entry)
        .normalized()
        .ok_or(StitchError::EmptyGeometry)?;
    let mut out = vec![ModelPoint {
        point: entry,
        kind: Kind::Jump,
        tie: false,
    }];
    push(&mut out, entry, false);
    for point in ties::start(entry, direction, false) {
        push(&mut out, point, true);
    }
    if let Some(inset) = &inset {
        for w in loop_path.windows(2) {
            segment(&mut out, w[0], w[1], 2.5);
        }
        let (s, c) = sin_cos_deg(p.angle_deg + 90.0);
        let rotated: Vec<_> = inset.iter().map(|v| v.rotated(-s, c)).collect();
        let under = rows(&rotated, p.underlay_spacing, 0.0, grid.underlay, budget)?;
        if let Some(first) = under.first() {
            let start = Vec2::new(first.left, first.y).rotated(s, c);
            segment(&mut out, entry, start, 2.5);
            for point in row_points(*first, 4.0, p.frequency, true, true) {
                push(&mut out, point.rotated(s, c), false);
            }
            for point in row_points(*first, 4.0, p.frequency, false, true) {
                push(&mut out, point.rotated(s, c), false);
            }
            for (i, row) in under[1..].iter().enumerate() {
                let forward = i % 2 == 0;
                let x = if forward { row.left } else { row.right };
                push(&mut out, Vec2::new(x, row.y).rotated(s, c), false);
                for point in row_points(*row, 4.0, p.frequency, forward, true) {
                    push(&mut out, point.rotated(s, c), false);
                }
            }
            if let Some(last) = out.last().map(|v| v.point) {
                travel(&mut out, &poly, last, entry, budget)?;
            }
        }
    }
    let (s, c) = sin_cos_deg(p.angle_deg);
    let rotated: Vec<_> = poly.iter().map(|v| v.rotated(-s, c)).collect();
    let mut scan = rows(&rotated, 1.0 / p.density, p.pull_comp, grid.rows, budget)?;
    // Not on the grid of another region: this row closes the edge off the
    // grid.
    if grid.rows.is_none()
        && s.abs() == 1.0
        && c == 0.0
        && let Some((_, max)) = bounds(&rotated)
        && let Some(last) = scan.last().copied()
        && max.y - last.y > 1e-9
    {
        let xs = horizontal_intersections(&rotated, max.y - 1e-9);
        if xs.len() == 2 {
            scan.push(Row {
                y: max.y,
                left: xs[0] - p.pull_comp,
                right: xs[1] + p.pull_comp,
                index: last.index + 1.0,
            });
        }
    }
    if scan.is_empty() {
        return Err(StitchError::EmptyGeometry);
    }
    let entry_y = end.rotated(-s, c).y;
    let split = scan
        .iter()
        .position(|row| row.y >= entry_y)
        .unwrap_or(scan.len() - 1);
    let first = Vec2::new(scan[0].left, scan[0].y).rotated(s, c);
    let current = out.last().map_or(entry, |v| v.point);
    let extreme = rotated
        .iter()
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .copied()
        .ok_or(StitchError::EmptyGeometry)?
        .rotated(s, c);
    travel(&mut out, &poly, current, extreme, budget)?;
    segment(&mut out, extreme, first, 2.5);
    sew_rows(&mut out, &scan[..=split], p.pitch, p.frequency, s, c);
    if split + 1 < scan.len() {
        let last = scan[scan.len() - 1];
        let target = Vec2::new(last.left, last.y).rotated(s, c);
        let current = out.last().map_or(first, |v| v.point);
        travel(&mut out, &poly, current, target, budget)?;
        let reverse: Vec<_> = scan[split + 1..].iter().rev().copied().collect();
        sew_rows(&mut out, &reverse, p.pitch, p.frequency, s, c);
    }
    let current = out.last().map_or(first, |v| v.point);
    travel(&mut out, &poly, current, end, budget)?;
    let direction = (end - current).normalized().unwrap_or(Vec2::new(1.0, 0.0));
    for point in ties::end(end, direction, 0.2) {
        push(&mut out, point, true);
    }
    for point in &mut out {
        point.point += origin;
    }
    Ok(quantize(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spacing_and_phase_are_stable() {
        let poly = [
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 4.0),
            Vec2::new(20.0, 4.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        let scan = rows(
            &poly,
            1.0 / 4.5,
            0.0,
            None,
            &mut zones::Budget::new(zones::WORK_BUDGET),
        )
        .unwrap();
        for (k, row) in scan.iter().enumerate() {
            assert_eq!(row.y, k as f64 * (1.0 / 4.5));
        }
        let a = row_points(scan[1], 4.0, 0.3, true, true);
        let b = row_points(scan[11], 4.0, 0.3, true, true);
        assert!((a[0].x - b[0].x).abs() < 1e-12);
    }
    #[test]
    fn rejects_open_and_accepts_concave() {
        let open = Region::new(Path::polyline(&[Vec2::ZERO, Vec2::new(1.0, 1.0)]));
        assert_eq!(
            generate(&open, &FillParams::default()),
            Err(StitchError::OpenRegion)
        );
        let c = Region::new(Path::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 3.0),
            Vec2::new(4.0, 3.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(0.0, 4.0),
        ]));
        assert!(generate(&c, &FillParams::default()).is_ok());
    }
    #[test]
    fn deterministic() {
        let region = Region::new(Path::rect(Vec2::ZERO, Vec2::new(30.0, 20.0)));
        assert_eq!(
            generate(&region, &FillParams::default()),
            generate(&region, &FillParams::default())
        );
    }

    /// Indices kept by `ricuci_geom::reduce_vertices` with the ends of the
    /// chain as its only nodes: the fit that [`fit_chain`] replaces.
    fn reference_fit(chain: &[Vec2], tolerance: f64) -> Vec<usize> {
        let last = chain.len() - 1;
        let mut vertices: Vec<_> = chain
            .iter()
            .enumerate()
            .map(|(k, &point)| ricuci_geom::Vertex {
                point,
                node: k == 0 || k == last,
            })
            .collect();
        ricuci_geom::reduce_vertices(&mut vertices, tolerance);
        (0..chain.len()).filter(|&k| vertices[k].node).collect()
    }

    /// Pseudo-random values in [0, 1): a fixed linear congruential
    /// sequence, the same on every platform.
    fn sequence(seed: u64) -> impl FnMut() -> f64 {
        let mut state = seed;
        move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Chains of row ends, monotone in y: straight, slanted, arcs, waves,
    /// noise at the scale of the tolerance.
    fn chains() -> Vec<Vec<Vec2>> {
        let rows = |count: usize, spacing: f64, x: &dyn Fn(f64) -> f64| -> Vec<Vec2> {
            (0..count)
                .map(|k| {
                    let y = k as f64 * spacing;
                    Vec2::new(x(y), y)
                })
                .collect()
        };
        let mut chains = vec![
            rows(3000, 1.0 / 4.5, &|_| 3.0),
            rows(3000, 1.0 / 4.5, &|y| 1.0 + 0.713 * y),
            rows(4000, 0.1, &|y| -250.0 + 0.0137 * y),
            rows(600, 0.2, &|y| 0.3 * (y * 0.5).rem_euclid(2.0)),
            rows(800, 0.15, &|y| 0.05 * (y - (y * 0.25).floor() * 4.0)),
        ];
        for radius in [3.0, 20.0, 150.0] {
            let count = (1.8 * radius / 0.2) as usize;
            chains.push(rows(count, 0.2, &|y: f64| {
                let dy = y - 0.9 * radius;
                (radius * radius - dy * dy).sqrt()
            }));
        }
        for (seed, amplitude) in [(1, 0.005), (2, 0.02), (3, 0.08), (4, 1.0)] {
            let mut next = sequence(seed);
            let mut y = 0.0;
            let mut chain = Vec::new();
            for _ in 0..3000 {
                y += 0.1 + 0.2 * next();
                chain.push(Vec2::new(5.0 + amplitude * next(), y));
            }
            chains.push(chain);
        }
        let reversed: Vec<Vec<Vec2>> = chains
            .iter()
            .map(|chain| chain.iter().rev().copied().collect())
            .collect();
        chains.extend(reversed);
        chains
    }

    #[test]
    fn fit_chain_keeps_the_vertices_of_reduce_vertices() {
        for (i, chain) in chains().iter().enumerate() {
            let mut budget = zones::Budget::new(zones::WORK_BUDGET);
            let fit = fit_chain(chain, 0.02, &mut budget).unwrap();
            assert_eq!(fit, reference_fit(chain, 0.02), "chain {i}");
            // Linear: a few hull vertices per point. The greedy fit checked
            // every point of every chord, n² / 2 on a straight side.
            let units = zones::WORK_BUDGET - budget.left();
            assert!(units <= 32 * chain.len(), "chain {i}: {units} units");
        }
    }

    #[test]
    fn fit_chain_stays_within_the_tolerance_past_the_hull_limit() {
        // An arc so flat that every point is a hull vertex and a chord spans
        // hundreds of points: the fit ends its chords early.
        let radius = 1.0e6;
        let chain: Vec<Vec2> = (0..5000)
            .map(|k| {
                let y = k as f64 * 0.1;
                let dy = y - 250.0;
                Vec2::new((radius * radius - dy * dy).sqrt() - radius, y)
            })
            .collect();
        let mut budget = zones::Budget::new(zones::WORK_BUDGET);
        let fit = fit_chain(&chain, 0.02, &mut budget).unwrap();
        assert!(fit.len() > reference_fit(&chain, 0.02).len());
        for w in fit.windows(2) {
            for point in &chain[w[0]..=w[1]] {
                let d = distance_to_segment(*point, chain[w[0]], chain[w[1]]);
                assert!(d <= 0.02, "{point:?} {d} mm from its chord");
            }
            assert!(w[1] - w[0] <= FIT_HULL_LIMIT + 1);
        }
        let units = zones::WORK_BUDGET - budget.left();
        assert!(units <= 2 * (FIT_HULL_LIMIT + 2) * chain.len());
    }

    /// A convex polygon of `vertices` vertices on a circle of 100 mm.
    fn polygon(vertices: usize) -> Region {
        let points: Vec<Vec2> = (0..vertices)
            .map(|k| {
                let (s, c) = sin_cos_deg(360.0 * k as f64 / vertices as f64);
                Vec2::new(100.0 * c, 100.0 * s)
            })
            .collect();
        Region::new(Path::polygon(&points))
    }

    /// Review R2 (third round): the work of a simple fill is counted too. The
    /// inset of its underlay and every travel along it check every vertex
    /// against every edge.
    #[test]
    fn the_work_budget_stops_a_fill() {
        let region = polygon(400);
        let params = FillParams::default();
        let mut budget = zones::Budget::new(zones::WORK_BUDGET);
        assert!(generate_within(&region, &params, None, &mut budget).is_ok());
        let units = zones::WORK_BUDGET - budget.left();
        // Most of it is the inset and the travels: five times 400².
        assert!(units > 5 * 400 * 400, "{units} units");
        assert_eq!(
            generate_within(&region, &params, None, &mut zones::Budget::new(units - 1)),
            Err(StitchError::TooLarge)
        );
        assert_eq!(
            generate_within(&region, &params, None, &mut zones::Budget::new(units)),
            generate(&region, &params)
        );
        // The same holds for the zones: a hole sends the fill there.
        let holed = Region {
            outer: Path::rect(Vec2::ZERO, Vec2::new(60.0, 40.0)),
            holes: vec![Path::ellipse(Vec2::new(30.0, 20.0), 8.0, 8.0)],
        };
        let mut budget = zones::Budget::new(zones::WORK_BUDGET);
        assert!(generate_within(&holed, &params, None, &mut budget).is_ok());
        let units = zones::WORK_BUDGET - budget.left();
        assert!(units < zones::WORK_BUDGET / 100, "{units} units");
        assert_eq!(
            generate_within(&holed, &params, None, &mut zones::Budget::new(units - 1)),
            Err(StitchError::TooLarge)
        );
    }
}
