// SPDX-License-Identifier: AGPL-3.0-or-later
//! Satin column along a flattened path.
use crate::{
    Kind, Path, SatinParams, StitchError, StitchPoint, Vec2,
    quant::{ModelPoint, quantize},
    ties,
};
use ricuci_geom::{divide_segment, flatten, polyline_length, signed_area};

// Offset each vertex using the bisector of its adjacent normals. The miter
// is bounded even at a reversal, where the incoming normal is used instead.
fn offsets(points: &[Vec2], closed: bool) -> Vec<Vec2> {
    let n = points.len() - usize::from(closed);
    let mut result = Vec::with_capacity(points.len());
    for i in 0..n {
        let incoming = if i > 0 {
            (points[i] - points[i - 1]).normalized()
        } else if closed {
            (points[0] - points[n - 1]).normalized()
        } else {
            None
        };
        let outgoing = if i + 1 < n {
            (points[i + 1] - points[i]).normalized()
        } else if closed {
            (points[0] - points[i]).normalized()
        } else {
            None
        };
        let normal = match (incoming, outgoing) {
            (Some(a), Some(b)) => {
                let a = a.perp();
                let b = b.perp();
                (a + b).normalized().map_or(a, |bisector| {
                    let d = bisector.dot(a);
                    if d <= 0.0 {
                        a
                    } else {
                        bisector * (1.0 / d).min(3.0)
                    }
                })
            }
            (Some(a), None) | (None, Some(a)) => a.perp(),
            (None, None) => Vec2::ZERO,
        };
        result.push(normal);
    }
    if closed {
        result.push(result[0]);
    }
    result
}

fn push(model: &mut Vec<ModelPoint>, point: Vec2, tie: bool) {
    model.push(ModelPoint {
        point,
        kind: Kind::Stitch,
        tie,
    });
}

pub(crate) fn generate(path: &Path, params: &SatinParams) -> Result<Vec<StitchPoint>, StitchError> {
    generate_with_lookup(path, params, true)
}

fn generate_with_lookup(
    path: &Path,
    params: &SatinParams,
    linear: bool,
) -> Result<Vec<StitchPoint>, StitchError> {
    if !path.is_finite() {
        return Err(StitchError::NonFinite);
    }
    for (name, value) in [("width", params.width), ("density", params.density)] {
        if !value.is_finite() || value <= 0.0 {
            return Err(StitchError::InvalidParameter { name });
        }
    }
    if let Some(limit) = params.split_mm
        && (!limit.is_finite() || limit <= 0.0)
    {
        return Err(StitchError::InvalidParameter { name: "split_mm" });
    }
    let vertices = flatten(path, 0.05).ok_or(StitchError::EmptyGeometry)?;
    let mut points = Vec::new();
    for v in vertices {
        if points.last() != Some(&v.point) {
            points.push(v.point);
        }
    }
    if points.len() < 2 || polyline_length(&points) == 0.0 {
        return Err(StitchError::EmptyGeometry);
    }
    if path.closed {
        let (edge, entry) = ties::entry(&points).ok_or(StitchError::EmptyGeometry)?;
        points =
            ricuci_geom::rotate_closed(&points, edge, entry).ok_or(StitchError::EmptyGeometry)?;
    }
    let normals = offsets(&points, path.closed);
    let direction = (points[1] - points[0])
        .normalized()
        .ok_or(StitchError::EmptyGeometry)?;
    let inside = if path.closed && signed_area(&points) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let limit = params.width / 2.0 - 0.5;
    let first_offset = if params.underlay && limit >= 0.0 {
        inside * limit
    } else {
        0.0
    };
    let first = points[0] + normals[0] * first_offset;
    let mut model = vec![ModelPoint {
        point: first,
        kind: Kind::Jump,
        tie: false,
    }];
    push(&mut model, first, false);
    for p in ties::start(first, direction, false) {
        push(&mut model, p, true);
    }
    if params.underlay && limit >= 0.0 {
        let mut offset = limit;
        while offset >= -limit {
            let distance = inside * offset;
            let mut lane: Vec<_> = points
                .iter()
                .zip(&normals)
                .map(|(p, n)| *p + *n * distance)
                .collect();
            if !path.closed && ((limit - offset) as usize) % 2 == 1 {
                lane.reverse();
            }
            push(&mut model, lane[0], false);
            for w in lane.windows(2) {
                for p in divide_segment(w[0], w[1], 2.0) {
                    push(&mut model, p, false);
                }
            }
            offset -= 1.0;
        }
    }
    let total = polyline_length(&points);
    let mut corners = Vec::new();
    let mut distance = 0.0;
    for i in 1..points.len() - 1 {
        distance += points[i - 1].distance(points[i]);
        if let (Some(a), Some(b)) = (
            (points[i] - points[i - 1]).normalized(),
            (points[i + 1] - points[i]).normalized(),
        ) && a.dot(b) < std::f64::consts::FRAC_1_SQRT_2
        {
            corners.push(distance);
        }
    }
    let mut index = 0usize;
    let mut corner_index = 0usize;
    let mut edge = 0usize;
    let mut edge_start = 0.0;
    let mut previous_inner: Option<Vec2> = None;
    let step = 1.0 / params.density;
    while (index as f64) * step <= total {
        let s = index as f64 * step;
        while edge + 1 < points.len() - 1
            && edge_start + points[edge].distance(points[edge + 1]) < s
        {
            edge_start += points[edge].distance(points[edge + 1]);
            edge += 1;
        }
        let len = points[edge].distance(points[edge + 1]);
        let t = if len > 0.0 {
            ((s - edge_start) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let inner = index % 2 == 1;
        while corner_index < corners.len() && s - corners[corner_index] > 2.0 {
            corner_index += 1;
        }
        let near_corner = if linear {
            corners
                .get(corner_index)
                .is_some_and(|c| (s - c).abs() <= 2.0)
        } else {
            corners.iter().any(|c| (s - c).abs() <= 2.0)
        };
        let half = inner && params.half_stitch && near_corner && index % 4 == 1;
        let side = if inner { inside } else { -inside };
        let offset = side * params.width / 2.0 * if half { 0.5 } else { 1.0 };
        // Both edges of the column are sampled at the same fraction of the
        // segment as the centre line, between the mitred vertex offsets: near
        // a corner the outer edge is longer and the inner one shorter, so the
        // crossings fan out and cover the outer corner (sample 20).
        let a = points[edge] + normals[edge] * offset;
        let b = points[edge + 1] + normals[edge + 1] * offset;
        let p = a.lerp(b, t);
        if !inner || half || previous_inner.is_none_or(|last| last.distance(p) >= 0.3) {
            if let Some(limit) = params.split_mm.filter(|limit| *limit < params.width)
                && let Some(from) = model.last().map(|point| point.point)
            {
                let length = from.distance(p);
                if length > limit {
                    let count = (length / limit).ceil();
                    if !count.is_finite() || count > f64::from(crate::MAX_STITCHES) {
                        return Err(StitchError::TooLarge);
                    }
                    let count = count as usize;
                    if model.len().saturating_add(count) > crate::MAX_STITCHES as usize {
                        return Err(StitchError::TooLarge);
                    }
                    // The traversal direction reverses on successive crossings,
                    // so the same positive shift staggers their penetrations.
                    let slack = (limit / length - 1.0 / count as f64).max(0.0);
                    let shift = slack * 0.5;
                    for part in 1..count {
                        push(
                            &mut model,
                            from.lerp(p, part as f64 / count as f64 + shift),
                            false,
                        );
                    }
                }
            }
            push(&mut model, p, false);
            if inner && !half {
                previous_inner = Some(p);
            }
        }
        index += 1;
    }
    let last = model.last().ok_or(StitchError::EmptyGeometry)?.point;
    let end_direction = model
        .iter()
        .rev()
        .skip(1)
        .find_map(|p| (last - p.point).normalized())
        .unwrap_or(direction);
    for p in ties::end(last, end_direction, 0.3) {
        push(&mut model, p, true);
    }
    Ok(quantize(&model))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Seg;

    fn line() -> Path {
        Path {
            start: Vec2::ZERO,
            segs: vec![Seg::Line(Vec2::new(10.0, 0.0))],
            closed: false,
        }
    }

    #[test]
    fn linear_corner_lookup_matches_reference_paths() {
        let params = SatinParams {
            half_stitch: true,
            ..SatinParams::default()
        };
        for count in [2, 3, 10, 50, 500] {
            let path = Path {
                start: Vec2::ZERO,
                segs: (1..count)
                    .map(|i| {
                        Seg::Line(Vec2::new(
                            i as f64 * 0.3,
                            if i % 2 == 0 { 0.0 } else { 1.0 },
                        ))
                    })
                    .collect(),
                closed: false,
            };
            assert_eq!(
                generate_with_lookup(&path, &params, true),
                generate_with_lookup(&path, &params, false)
            );
        }
    }

    #[test]
    fn straight_column_has_expected_width_and_spacing() {
        let params = SatinParams {
            underlay: false,
            ..SatinParams::default()
        };
        let points = generate(&line(), &params).unwrap();
        let cover = &points[4..points.len() - 2];
        for p in cover {
            assert_eq!(p.y.abs(), 10);
        }
        for pair in cover.windows(3) {
            let distance = (pair[2].x - pair[0].x).abs();
            assert!((3..=5).contains(&distance), "spacing: {distance}");
        }
        assert_eq!(points, generate(&line(), &params).unwrap());
    }

    #[test]
    fn underlay_has_two_and_four_runs() {
        for (width, runs) in [(2.0, 2), (4.0, 4)] {
            let with = generate(
                &line(),
                &SatinParams {
                    width,
                    ..SatinParams::default()
                },
            )
            .unwrap();
            let without = generate(
                &line(),
                &SatinParams {
                    width,
                    underlay: false,
                    ..SatinParams::default()
                },
            )
            .unwrap();
            // Five stitches per 10 mm run, plus a connector between runs.
            assert_eq!(with.len() - without.len(), runs * 5 + runs - 1);
        }
    }
}
