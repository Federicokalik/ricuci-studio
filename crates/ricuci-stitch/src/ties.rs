// SPDX-License-Identifier: AGPL-3.0-or-later
//! Entry selection and ties.
use crate::Vec2;
use ricuci_geom::bounds;
/// Select the midpoint of the lowest horizontal edge, or the lowest vertex.
pub(crate) fn entry(points: &[Vec2]) -> Option<(usize, Vec2)> {
    let (min, max) = bounds(points)?;
    let center = (min.x + max.x) / 2.0;
    let mut best = None;
    let mut length = 0.0;
    for (i, w) in points.windows(2).enumerate() {
        if w[0].y == min.y && w[1].y == min.y {
            let len = w[0].distance(w[1]);
            if len > length {
                length = len;
                best = Some((i, w[0].lerp(w[1], 0.5)));
            }
        }
    }
    best.or_else(|| {
        points
            .iter()
            .enumerate()
            .take(points.len().saturating_sub(1))
            .filter(|(_, p)| p.y == min.y)
            .min_by(|(_, a), (_, b)| (a.x - center).abs().total_cmp(&(b.x - center).abs()))
            .map(|(i, p)| (i, *p))
    })
}
/// Generate a starting tie in the first direction.
pub(crate) fn start(p: Vec2, d: Vec2, long: bool) -> Vec<Vec2> {
    if long {
        vec![p + d * 0.3, p + d * 0.6, p + d * 0.9, p + d * 0.5, p]
    } else {
        vec![p + d * 0.3, p]
    }
}
/// Generate an ending tie of the requested length.
pub(crate) fn end(p: Vec2, d: Vec2, length: f64) -> Vec<Vec2> {
    vec![p - d * length, p]
}
/// Route between two points on a convex contour along its inset, in the
/// shorter direction, with stitches no longer than 2.5 mm. If the inset
/// collapses, the original contour is used.
#[allow(dead_code)]
pub(crate) fn travel(contour: &[Vec2], from: Vec2, to: Vec2) -> Option<Vec<Vec2>> {
    use ricuci_geom::{divide_segment, inset_polygon, is_convex, polyline_length};
    if !is_convex(contour) || !from.is_finite() || !to.is_finite() {
        return None;
    }
    let closed = if contour.first() == contour.last() {
        contour.to_vec()
    } else {
        let mut c = contour.to_vec();
        c.push(*contour.first()?);
        c
    };
    let boundary = inset_polygon(&closed, 1.0, 3.0).unwrap_or(closed);
    let project = |point: Vec2| -> Option<(usize, Vec2)> {
        boundary
            .windows(2)
            .enumerate()
            .filter_map(|(i, w)| {
                let d = w[1] - w[0];
                let len = d.length_squared();
                if len == 0.0 {
                    return None;
                }
                let q = w[0] + d * ((point - w[0]).dot(d) / len).clamp(0.0, 1.0);
                Some((i, q))
            })
            .min_by(|a, b| a.1.distance(point).total_cmp(&b.1.distance(point)))
    };
    let (a, pa) = project(from)?;
    let (b, pb) = project(to)?;
    let count = boundary.len() - 1;
    let route = |edge_a: usize, p_a: Vec2, edge_b: usize, p_b: Vec2| {
        let mut path = vec![p_a];
        let mut edge = edge_a;
        let same_forward =
            edge_a == edge_b && (p_b - p_a).dot(boundary[edge_a + 1] - boundary[edge_a]) >= 0.0;
        if !same_forward {
            loop {
                path.push(boundary[edge + 1]);
                edge = (edge + 1) % count;
                if edge == edge_b {
                    break;
                }
            }
        }
        path.push(p_b);
        path
    };
    let forward = route(a, pa, b, pb);
    let mut backward = route(b, pb, a, pa);
    backward.reverse();
    let selected = if polyline_length(&forward) <= polyline_length(&backward) {
        forward
    } else {
        backward
    };
    let mut waypoints = vec![from];
    waypoints.extend(selected);
    waypoints.push(to);
    let mut result = Vec::new();
    for w in waypoints.windows(2) {
        result.extend(divide_segment(w[0], w[1], 2.5));
    }
    Some(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn travel_around_rectangle() {
        let p = [
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        let out = travel(&p, p[0], p[2]).unwrap();
        let mut prev = p[0];
        for point in out {
            assert!(prev.distance(point) <= 2.5 + 1e-10);
            prev = point;
        }
        assert_eq!(prev, p[2]);
    }
    #[test]
    fn ties_and_entry() {
        let p = Vec2::ZERO;
        let d = Vec2::new(1.0, 0.0);
        assert_eq!(start(p, d, false), vec![d * 0.3, p]);
        assert_eq!(start(p, d, true).len(), 5);
        assert_eq!(end(p, d, 0.2), vec![-d * 0.2, p]);
        let poly = [
            p,
            Vec2::new(0.0, 1.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(2.0, 0.0),
            p,
        ];
        assert_eq!(entry(&poly), Some((3, Vec2::new(1.0, 0.0))));
    }
}
