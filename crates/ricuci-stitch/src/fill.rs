// SPDX-License-Identifier: AGPL-3.0-or-later
//! Deterministic scanline fill in model coordinates.
use crate::{
    FillParams, Kind, Region, StitchError, StitchPoint, Vec2,
    quant::{ModelPoint, quantize},
    ties, zones,
};
use ricuci_geom::{
    Vertex, bounds, divide_segment, flatten, horizontal_intersections, inset_polygon, is_convex,
    rotate_closed, signed_area, sin_cos_deg,
};

#[derive(Clone, Copy)]
struct Row {
    y: f64,
    left: f64,
    right: f64,
    index: usize,
}

fn rows(poly: &[Vec2], spacing: f64, compensation: f64) -> Result<Vec<Row>, StitchError> {
    let (min, max) = bounds(poly).ok_or(StitchError::EmptyGeometry)?;
    let count = ((max.y - min.y) / spacing).floor();
    if !count.is_finite() || count > 1_000_000.0 {
        return Err(StitchError::InvalidParameter { name: "density" });
    }
    let mut result = Vec::new();
    for k in 0..=count as usize {
        let y = min.y + k as f64 * spacing;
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
                index: k,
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
fn travel(out: &mut Vec<ModelPoint>, contour: &[Vec2], from: Vec2, to: Vec2) {
    if let Some(path) = ties::travel(contour, from, to) {
        for p in path {
            push(out, p, false);
        }
    } else {
        segment(out, from, to, 2.5);
    }
}
fn row_points(row: Row, pitch: f64, freq: f64, forward: bool, border: bool) -> Vec<Vec2> {
    let mut points = Vec::new();
    let phase = (row.index as f64 * freq * pitch).rem_euclid(pitch);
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
/// pieces. The work is linear in the rows: the boolean offset of the whole
/// zone grows faster than linearly with its vertices.
fn zone_inset(zone: &[zones::Row], inset: f64, sin: f64, cos: f64) -> Vec<Vec<Vec2>> {
    let (Some(first), Some(last)) = (zone.first(), zone.last()) else {
        return Vec::new();
    };
    let mut pieces = Vec::new();
    let mut run: Vec<(f64, f64, f64)> = Vec::new();
    let mut low = 0;
    for k in 0..=zone.len() {
        let part = zone.get(k).and_then(|row| {
            let y = row.y;
            if y - inset < first.y || y + inset > last.y {
                return None;
            }
            while zone[low].y < y - inset {
                low += 1;
            }
            let (mut left, mut right) = (f64::NEG_INFINITY, f64::INFINITY);
            for other in zone[low..].iter().take_while(|other| other.y <= y + inset) {
                let dy = other.y - y;
                let half = (inset * inset - dy * dy).max(0.0).sqrt();
                left = left.max(other.left + half);
                right = right.min(other.right - half);
            }
            (left < right).then_some((y, left, right))
        });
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
                    pieces.push(inset_contour(&run, sin, cos));
                }
                run.clear();
                run.extend(part);
            }
        }
    }
    pieces
}

/// Contour of a run of row parts: up the left ends, down the right ends,
/// with a chord fit within 0.02 mm. Not closed.
fn inset_contour(run: &[(f64, f64, f64)], sin: f64, cos: f64) -> Vec<Vec2> {
    let mut vertices: Vec<Vertex> = run
        .iter()
        .map(|&(y, left, _)| Vec2::new(left, y))
        .chain(run.iter().rev().map(|&(y, _, right)| Vec2::new(right, y)))
        .map(|point| Vertex { point, node: false })
        .collect();
    let count = run.len();
    for corner in [0, count - 1, count, 2 * count - 1] {
        if let Some(vertex) = vertices.get_mut(corner) {
            vertex.node = true;
        }
    }
    ricuci_geom::reduce_vertices(&mut vertices, 0.02);
    vertices
        .iter()
        .filter(|vertex| vertex.node)
        .map(|vertex| vertex.point.rotated(sin, cos))
        .collect()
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
    budget: &mut zones::Budget,
) -> Result<(), StitchError> {
    let (sin, cos) = (inside.sin, inside.cos);
    let zone = inside.zone;
    let mut current = corner;
    for mut contour in zone_inset(zone, p.underlay_inset, sin, cos) {
        if contour.len() < 3 {
            continue;
        }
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
        let scans = zones::decompose(&outer, &[], p.underlay_spacing, 0.0)?;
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
                    index: row.index,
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
            index: row.index,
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
) -> Result<Vec<StitchPoint>, StitchError> {
    let mut holes = Vec::with_capacity(region.holes.len());
    for hole in &region.holes {
        let local = hole.map(|v| v - origin);
        let vertices = flatten(&local, 0.01).ok_or(StitchError::EmptyGeometry)?;
        holes.push(vertices.into_iter().map(|v| v.point).collect::<Vec<_>>());
    }
    let mut layout = zones::layout(
        poly,
        &holes,
        p.angle_deg,
        1.0 / p.density,
        zones::TRAVEL_BUDGET,
    )?;
    let mut budget = std::mem::replace(&mut layout.budget, zones::Budget::new(0));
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
            sew_zone_underlay(&mut out, &inside, p, current.rotated(sin, cos), &mut budget)?;
        }
        current = sew_zone_rows(&mut out, &layout, zone, step.corner, p)?;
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
    let origin = region.outer.start;
    let local = region.outer.map(|v| v - origin);
    let mut vertices = flatten(&local, 0.01).ok_or(StitchError::EmptyGeometry)?;
    ricuci_geom::reduce_vertices(&mut vertices, 0.08);
    let poly: Vec<Vec2> = vertices
        .iter()
        .filter(|v| v.node)
        .map(|v| v.point)
        .collect();
    if poly.len() < 4 || signed_area(&poly).abs() < 1e-12 {
        return Err(StitchError::EmptyGeometry);
    }
    if !is_convex(&poly) || !region.holes.is_empty() {
        let accurate: Vec<_> = flatten(&local, 0.01)
            .ok_or(StitchError::EmptyGeometry)?
            .into_iter()
            .map(|v| v.point)
            .collect();
        return generate_zones(region, p, origin, &accurate);
    }
    let (_, end) = ties::entry(&poly).ok_or(StitchError::EmptyGeometry)?;
    let inset = if p.underlay {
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
        let under = rows(&rotated, p.underlay_spacing, 0.0)?;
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
                travel(&mut out, &poly, last, entry);
            }
        }
    }
    let (s, c) = sin_cos_deg(p.angle_deg);
    let rotated: Vec<_> = poly.iter().map(|v| v.rotated(-s, c)).collect();
    let mut scan = rows(&rotated, 1.0 / p.density, p.pull_comp)?;
    if s.abs() == 1.0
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
                index: last.index + 1,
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
    travel(&mut out, &poly, current, extreme);
    segment(&mut out, extreme, first, 2.5);
    sew_rows(&mut out, &scan[..=split], p.pitch, p.frequency, s, c);
    if split + 1 < scan.len() {
        let last = scan[scan.len() - 1];
        let target = Vec2::new(last.left, last.y).rotated(s, c);
        let current = out.last().map_or(first, |v| v.point);
        travel(&mut out, &poly, current, target);
        let reverse: Vec<_> = scan[split + 1..].iter().rev().copied().collect();
        sew_rows(&mut out, &reverse, p.pitch, p.frequency, s, c);
    }
    let current = out.last().map_or(first, |v| v.point);
    travel(&mut out, &poly, current, end);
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
    use crate::Path;

    #[test]
    fn spacing_and_phase_are_stable() {
        let poly = [
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 4.0),
            Vec2::new(20.0, 4.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        let scan = rows(&poly, 1.0 / 4.5, 0.0).unwrap();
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
}
