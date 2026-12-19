// SPDX-License-Identifier: AGPL-3.0-or-later
//! Deterministic scanline fill in model coordinates.
use crate::{
    FillParams, Kind, Region, StitchError, StitchPoint, Vec2,
    quant::{ModelPoint, quantize},
    ties, zones,
};
use ricuci_geom::{
    Area, FillRule, bounds, divide_segment, flatten, horizontal_intersections, inset_polygon,
    is_convex, offset, rotate_closed, signed_area, sin_cos_deg,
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
        let xs = horizontal_intersections(poly, y);
        if xs.len() > 2 {
            return Err(StitchError::ConcaveRegion);
        }
        if xs.len() == 2 && xs[1] > xs[0] {
            result.push(Row {
                y,
                left: xs[0] - compensation,
                right: xs[1] + compensation,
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

fn zone_inset(
    zone: &[zones::Row],
    p: &FillParams,
    origin: Vec2,
    sin: f64,
    cos: f64,
) -> Result<Area, StitchError> {
    let points: Vec<_> = zone
        .iter()
        .map(|r| Vec2::new(r.left, r.y))
        .chain(zone.iter().rev().map(|r| Vec2::new(r.right, r.y)))
        .map(|point| point.rotated(sin, cos) + origin)
        .collect();
    let area = Area::from_rings(&[points], FillRule::EvenOdd).map_err(|_| StitchError::TooLarge)?;
    offset(&area, -p.underlay_inset, 2.0).map_err(|_| StitchError::TooLarge)
}

fn sew_zone_underlay(
    out: &mut Vec<ModelPoint>,
    travel_index: &zones::TravelIndex<'_>,
    zone: &[zones::Row],
    p: &FillParams,
    origin: Vec2,
    current: &mut Vec2,
) -> Result<(), StitchError> {
    if zone.len() < 2 {
        return Ok(());
    }
    let (sin, cos) = sin_cos_deg(p.angle_deg);
    let inset = zone_inset(zone, p, origin, sin, cos)?;
    for piece in inset.pieces {
        let mut contour: Vec<_> = piece.outer.iter().map(|point| *point - origin).collect();
        if contour.len() < 3 {
            continue;
        }
        contour.push(contour[0]);
        for point in
            zones::travel(travel_index, *current, contour[0]).ok_or(StitchError::EmptyGeometry)?
        {
            push(out, point, false);
        }
        for edge in contour.windows(2) {
            segment(out, edge[0], edge[1], 2.5);
        }
        *current = contour[0];
        let (s, c) = sin_cos_deg(p.angle_deg + 90.0);
        let outer: Vec<_> = contour.iter().map(|v| v.rotated(-s, c)).collect();
        let holes: Vec<Vec<Vec2>> = piece
            .holes
            .iter()
            .map(|hole| {
                let mut ring: Vec<_> = hole
                    .iter()
                    .map(|point| (*point - origin).rotated(-s, c))
                    .collect();
                if let Some(first) = ring.first().copied() {
                    ring.push(first);
                }
                ring
            })
            .collect();
        let scans = zones::decompose(&outer, &holes, p.underlay_spacing, 0.0)?;
        for scan in scans {
            for (i, row) in scan.iter().enumerate() {
                let forward = i % 2 == 0;
                let start =
                    Vec2::new(if forward { row.left } else { row.right }, row.y).rotated(s, c);
                for point in zones::travel(travel_index, *current, start)
                    .ok_or(StitchError::EmptyGeometry)?
                {
                    push(out, point, false);
                }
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
                *current = out.last().map_or(start, |point| point.point);
                if out.len() > crate::MAX_STITCHES as usize {
                    return Err(StitchError::TooLarge);
                }
            }
        }
    }
    Ok(())
}

fn generate_zones(
    region: &Region,
    p: &FillParams,
    origin: Vec2,
    poly: &[Vec2],
) -> Result<Vec<StitchPoint>, StitchError> {
    let mut rings = vec![poly.to_vec()];
    for hole in &region.holes {
        let local = hole.map(|v| v - origin);
        let vertices = flatten(&local, 0.01).ok_or(StitchError::EmptyGeometry)?;
        rings.push(vertices.into_iter().map(|v| v.point).collect());
    }
    let travel_index = zones::TravelIndex::new(&rings);
    let (sin, cos) = sin_cos_deg(p.angle_deg);
    let rotated: Vec<Vec<Vec2>> = rings
        .iter()
        .map(|ring| ring.iter().map(|v| v.rotated(-sin, cos)).collect())
        .collect();
    let zones = zones::decompose(&rotated[0], &rotated[1..], 1.0 / p.density, 0.0)?;
    if zones.is_empty() {
        return Err(StitchError::EmptyGeometry);
    }
    let graph = zones::adjacency(&zones);
    let mut sewn = vec![false; zones.len()];
    let (edge, entry) = ties::entry(poly).ok_or(StitchError::EmptyGeometry)?;
    let direction = (poly[edge + 1] - entry)
        .normalized()
        .unwrap_or(Vec2::new(1.0, 0.0));
    let mut out = vec![ModelPoint {
        point: entry,
        kind: Kind::Jump,
        tie: false,
    }];
    push(&mut out, entry, false);
    for point in ties::start(entry, direction, false) {
        push(&mut out, point, true);
    }
    let mut current = entry;
    let mut previous = None;
    for _ in 0..zones.len() {
        let (selected, reverse) =
            zones::next_zone(&zones, &graph, &sewn, previous, current.rotated(-sin, cos))
                .ok_or(StitchError::EmptyGeometry)?;
        let mut zone = zones[selected].clone();
        if reverse {
            zone.reverse();
        }
        if p.underlay {
            sew_zone_underlay(&mut out, &travel_index, &zone, p, origin, &mut current)?;
        }
        for (i, row) in zone.iter().enumerate() {
            let forward = i % 2 == 0;
            let start =
                Vec2::new(if forward { row.left } else { row.right }, row.y).rotated(sin, cos);
            let path =
                zones::travel(&travel_index, current, start).ok_or(StitchError::EmptyGeometry)?;
            for point in path {
                push(&mut out, point, false);
            }
            if p.pull_comp > 0.0 {
                let x = if forward {
                    row.left - p.pull_comp
                } else {
                    row.right + p.pull_comp
                };
                push(&mut out, Vec2::new(x, row.y).rotated(sin, cos), false);
            }
            let row = Row {
                y: row.y,
                left: row.left - p.pull_comp,
                right: row.right + p.pull_comp,
                index: row.index,
            };
            for point in row_points(row, p.pitch, p.frequency, forward, true) {
                push(&mut out, point.rotated(sin, cos), false);
            }
            if p.pull_comp > 0.0 {
                let x = if forward {
                    row.right - p.pull_comp
                } else {
                    row.left + p.pull_comp
                };
                push(&mut out, Vec2::new(x, row.y).rotated(sin, cos), false);
            }
            current = out.last().map_or(start, |point| point.point);
            if out.len() > crate::MAX_STITCHES as usize {
                return Err(StitchError::TooLarge);
            }
        }
        sewn[selected] = true;
        previous = zone.last().map(|row| (selected, row.index));
    }
    let path = zones::travel(&travel_index, current, entry).ok_or(StitchError::EmptyGeometry)?;
    for point in path {
        push(&mut out, point, false);
    }
    for point in ties::end(entry, direction, 0.2) {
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
