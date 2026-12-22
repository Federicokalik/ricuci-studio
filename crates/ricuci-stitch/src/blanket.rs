// SPDX-License-Identifier: AGPL-3.0-or-later

//! Blanket stitch along a path (ADR 0020, point 3).

use crate::{
    BlanketParams, Kind, Path, StitchError, StitchPoint, Vec2,
    quant::{ModelPoint, quantize},
    satin::push,
    ties,
};
use ricuci_geom::{divide_segment, flatten, polyline_length, reduce_vertices, rotate_closed};

/// Longest running stitch between two teeth, mm.
const RUN_PITCH: f64 = 2.5;

/// The direction of the tooth on a corner sharper than 60°, from the unit
/// directions before and after it: along the bisector, on the left.
fn corner_tooth(before: Vec2, after: Vec2) -> Option<Vec2> {
    if before.dot(after) >= -0.5 {
        return None;
    }
    let bisector = (after - before).normalized()?;
    let turn = before.cross(after);
    Some(if turn > 0.0 {
        bisector
    } else if turn < 0.0 {
        -bisector
    } else {
        before.perp()
    })
}

/// Teeth and running stitch along `points` (at least two, no repeated
/// neighbours, the first one repeated at the end of a closed path), after the
/// first point; no ties.
pub(crate) fn teeth(
    model: &mut Vec<ModelPoint>,
    points: &[Vec2],
    closed: bool,
    width: f64,
    spacing: f64,
) -> Result<(), StitchError> {
    let mut directions = Vec::with_capacity(points.len());
    let mut starts = Vec::with_capacity(points.len());
    let mut total = 0.0;
    for w in points.windows(2) {
        directions.push(
            (w[1] - w[0])
                .normalized()
                .ok_or(StitchError::EmptyGeometry)?,
        );
        starts.push(total);
        total += w[0].distance(w[1]);
    }
    let count = directions.len();
    // Corner teeth by vertex. The start of a closed path is a corner too; its
    // tooth is sewn at the start only.
    let mut corners: Vec<Option<Vec2>> = vec![None; count + 1];
    for k in 1..count {
        corners[k] = corner_tooth(directions[k - 1], directions[k]);
    }
    if closed && let (Some(&first), Some(&last)) = (directions.first(), directions.last()) {
        corners[0] = corner_tooth(last, first);
    }
    let mut corner_places: Vec<f64> = (0..count)
        .filter(|&k| corners[k].is_some())
        .map(|k| starts[k])
        .collect();
    if closed && corners[0].is_some() {
        corner_places.push(total);
    }
    let mut near = 0;
    let mut index = 0usize;
    for k in 0..count {
        let (a, d) = (points[k], directions[k]);
        let mut current = a;
        if let Some(tooth) = corners[k] {
            push(model, a + tooth * width, false);
            push(model, a, false);
        }
        let end = starts.get(k + 1).copied().unwrap_or(total);
        loop {
            let s = index as f64 * spacing;
            // A tooth at the end of the path may miss it by a rounding error.
            if s > end + if k + 1 == count { 1e-9 } else { 0.0 } {
                break;
            }
            index += 1;
            while corner_places
                .get(near)
                .is_some_and(|c| *c < s - spacing / 2.0)
            {
                near += 1;
            }
            let by_corner = corner_places
                .get(near)
                .is_some_and(|c| (c - s).abs() < spacing / 2.0);
            // On a closed path the last tooth keeps its distance from the
            // first one.
            if by_corner || (closed && index > 1 && total - s < spacing / 2.0) {
                continue;
            }
            let base = a + d * (s - starts[k]);
            for p in divide_segment(current, base, RUN_PITCH) {
                push(model, p, false);
            }
            push(model, base + d.perp() * width, false);
            push(model, base, false);
            current = base;
            if model.len() > crate::MAX_STITCHES as usize {
                return Err(StitchError::TooLarge);
            }
        }
        for p in divide_segment(current, points[k + 1], RUN_PITCH) {
            push(model, p, false);
        }
    }
    Ok(())
}

pub(crate) fn generate(
    path: &Path,
    params: &BlanketParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    let mut vertices =
        flatten(path, params.curve_tolerance * 0.1).ok_or(StitchError::EmptyGeometry)?;
    reduce_vertices(&mut vertices, params.curve_tolerance);
    let mut points: Vec<Vec2> = vertices
        .iter()
        .filter(|v| v.node)
        .map(|v| v.point)
        .collect();
    points.dedup();
    if points.len() < 2 || polyline_length(&points) == 0.0 {
        return Err(StitchError::EmptyGeometry);
    }
    if path.closed {
        let (edge, entry) = ties::entry(&points).ok_or(StitchError::EmptyGeometry)?;
        points = rotate_closed(&points, edge, entry).ok_or(StitchError::EmptyGeometry)?;
        points.dedup();
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    let direction = |a: Vec2, b: Vec2| (b - a).normalized().ok_or(StitchError::EmptyGeometry);
    let mut model = vec![ModelPoint {
        point: first,
        kind: Kind::Jump,
        tie: false,
    }];
    push(&mut model, first, false);
    for p in ties::start(first, direction(first, points[1])?, false) {
        push(&mut model, p, true);
    }
    teeth(
        &mut model,
        &points,
        path.closed,
        params.width,
        params.spacing,
    )?;
    for p in ties::end(last, direction(points[points.len() - 2], last)?, 0.3) {
        push(&mut model, p, true);
    }
    Ok(quantize(&model))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn tips(points: &[Vec2], closed: bool) -> Vec<Vec2> {
        let mut model = Vec::new();
        push(&mut model, points[0], false);
        teeth(&mut model, points, closed, 3.0, 2.5).unwrap();
        // A tip is the middle of a stitch there and back.
        model
            .windows(3)
            .filter(|w| w[0].point == w[2].point && w[0].point != w[1].point)
            .map(|w| w[1].point)
            .collect()
    }

    #[test]
    fn a_tooth_every_spacing_ends_included() {
        let tips = tips(&[v(0.0, 0.0), v(20.0, 0.0)], false);
        let expected: Vec<Vec2> = (0..=8).map(|k| v(2.5 * f64::from(k), 3.0)).collect();
        assert_eq!(tips, expected);
    }

    #[test]
    fn the_last_tooth_of_a_ring_stays_away_from_the_first() {
        // 4 × 5.2 = 20.8 mm: the tooth at 20 mm is dropped.
        let ring = [
            v(0.0, 0.0),
            v(5.2, 0.0),
            v(5.2, 5.2),
            v(0.0, 5.2),
            v(0.0, 0.0),
        ];
        let tips = tips(&ring, true);
        assert_eq!(tips.len(), 8);
        for (i, a) in tips.iter().enumerate() {
            assert!(tips[i + 1..].iter().all(|b| a.distance(*b) > 0.5));
        }
    }

    #[test]
    fn a_sharp_corner_has_a_tooth_on_its_bisector() {
        // A narrow wedge: 2 × atan(1/10) at the tip.
        for (up, expected) in [(true, v(7.0, 0.0)), (false, v(13.0, 0.0))] {
            let y = if up { 1.0 } else { -1.0 };
            let tips = tips(&[v(0.0, -y), v(10.0, 0.0), v(0.0, y)], false);
            assert!(
                tips.iter().any(|t| t.distance(expected) < 1e-9),
                "{expected:?} in {tips:?}"
            );
        }
        // Not on a right angle.
        assert_eq!(corner_tooth(v(1.0, 0.0), v(0.0, 1.0)), None);
    }
}
