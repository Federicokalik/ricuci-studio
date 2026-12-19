// SPDX-License-Identifier: AGPL-3.0-or-later
//! Deterministic polyline geometry.
use crate::{Path, Seg, Vec2};

/// A flattened vertex; original path nodes are always mandatory.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    /// Position in model units.
    pub point: Vec2,
    /// Whether this vertex is a path node.
    pub node: bool,
}

fn distance_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let l = d.length_squared();
    if l == 0.0 {
        return p.distance(a);
    }
    p.distance(a + d * ((p - a).dot(d) / l).clamp(0.0, 1.0))
}
fn cubic(a: Vec2, b: Vec2, c: Vec2, d: Vec2, tolerance: f64, depth: u8, out: &mut Vec<Vertex>) {
    if depth >= 32
        || (distance_to_segment(b, a, d) <= tolerance && distance_to_segment(c, a, d) <= tolerance)
    {
        out.push(Vertex {
            point: d,
            node: false,
        });
        return;
    }
    let ab = a.lerp(b, 0.5);
    let bc = b.lerp(c, 0.5);
    let cd = c.lerp(d, 0.5);
    let abc = ab.lerp(bc, 0.5);
    let bcd = bc.lerp(cd, 0.5);
    let mid = abc.lerp(bcd, 0.5);
    cubic(a, ab, abc, mid, tolerance, depth + 1, out);
    cubic(mid, bcd, cd, d, tolerance, depth + 1, out);
}
/// Flatten a finite path, retaining the identity of original nodes. Invalid tolerance or coordinates return `None`.
#[must_use]
pub fn flatten(path: &Path, tolerance: f64) -> Option<Vec<Vertex>> {
    if !path.is_finite() || !tolerance.is_finite() || tolerance <= 0.0 {
        return None;
    }
    let mut out = vec![Vertex {
        point: path.start,
        node: true,
    }];
    let mut a = path.start;
    for seg in &path.segs {
        match *seg {
            Seg::Line(p) => out.push(Vertex {
                point: p,
                node: true,
            }),
            Seg::Cubic(b, c, d) => {
                cubic(a, b, c, d, tolerance, 0, &mut out);
                if let Some(last) = out.last_mut() {
                    last.node = true;
                }
            }
        }
        a = seg.end();
    }
    if path.closed && a != path.start {
        out.push(Vertex {
            point: path.start,
            node: true,
        });
    }
    Some(out)
}
/// Mark curve vertices with a forward greedy chord fit. The input is a fine
/// approximation: the error from the original curve is bounded by the sum of
/// its flattening tolerance and `tolerance`.
pub fn reduce_vertices(vertices: &mut [Vertex], tolerance: f64) {
    if vertices.len() < 3 || !tolerance.is_finite() || tolerance <= 0.0 {
        return;
    }
    let mut start = 0;
    while start + 1 < vertices.len() {
        let mut end = start + 1;
        while end + 1 < vertices.len() && !vertices[end].node {
            let candidate = end + 1;
            if (start + 1..candidate).any(|i| {
                distance_to_segment(
                    vertices[i].point,
                    vertices[start].point,
                    vertices[candidate].point,
                ) > tolerance
            }) {
                break;
            }
            end = candidate;
        }
        vertices[end].node = true;
        start = end;
    }
}
/// Length of a polyline.
#[must_use]
pub fn polyline_length(points: &[Vec2]) -> f64 {
    points.windows(2).map(|w| w[0].distance(w[1])).sum()
}
/// Point at a distance along a polyline, clamped to its ends.
#[must_use]
pub fn point_at_distance(points: &[Vec2], distance: f64) -> Option<Vec2> {
    let mut remaining = distance.max(0.0);
    let first = *points.first()?;
    for w in points.windows(2) {
        let len = w[0].distance(w[1]);
        if len > 0.0 && remaining <= len {
            return Some(w[0].lerp(w[1], remaining / len));
        }
        remaining -= len;
    }
    Some(points.last().copied().unwrap_or(first))
}
/// Divide a segment into equal parts no longer than `pitch`, excluding the start.
#[must_use]
pub fn divide_segment(a: Vec2, b: Vec2, pitch: f64) -> Vec<Vec2> {
    if !pitch.is_finite() || pitch <= 0.0 || !a.is_finite() || !b.is_finite() {
        return Vec::new();
    }
    let n = (a.distance(b) / pitch).ceil() as usize;
    (1..=n).map(|i| a.lerp(b, i as f64 / n as f64)).collect()
}
/// Rotate a closed polyline at a point on edge `edge`, preserving direction.
#[must_use]
pub fn rotate_closed(points: &[Vec2], edge: usize, entry: Vec2) -> Option<Vec<Vec2>> {
    if points.len() < 2 || edge >= points.len() - 1 {
        return None;
    }
    let mut out = vec![entry];
    out.extend_from_slice(&points[edge + 1..points.len() - 1]);
    out.extend_from_slice(&points[..=edge]);
    out.push(entry);
    Some(out)
}
/// Signed polygon area; positive means counter-clockwise.
#[must_use]
pub fn signed_area(points: &[Vec2]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut area = 0.0;
    for i in 0..points.len() {
        area += points[i].cross(points[(i + 1) % points.len()]);
    }
    area / 2.0
}
/// Axis-aligned bounds as minimum and maximum corners.
#[must_use]
pub fn bounds(points: &[Vec2]) -> Option<(Vec2, Vec2)> {
    let first = *points.first()?;
    let (mut min, mut max) = (first, first);
    for p in points {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    }
    Some((min, max))
}
/// Whether a polygon is convex, ignoring collinear edges.
#[must_use]
pub fn is_convex(points: &[Vec2]) -> bool {
    let p = strip_close(points);
    if p.len() < 3 {
        return false;
    }
    let mut sign = 0.0;
    for i in 0..p.len() {
        let c = (p[(i + 1) % p.len()] - p[i]).cross(p[(i + 2) % p.len()] - p[(i + 1) % p.len()]);
        if c != 0.0 {
            if sign * c < 0.0 {
                return false;
            }
            sign = c;
        }
    }
    sign != 0.0
}
fn strip_close(p: &[Vec2]) -> &[Vec2] {
    if p.len() > 1 && p.first() == p.last() {
        &p[..p.len() - 1]
    } else {
        p
    }
}
/// Inset a convex polygon with miter joins, returning `None` if it collapses.
#[must_use]
pub fn inset_polygon(points: &[Vec2], distance: f64, miter_limit: f64) -> Option<Vec<Vec2>> {
    let p = strip_close(points);
    let area = signed_area(p);
    if !distance.is_finite()
        || distance < 0.0
        || !miter_limit.is_finite()
        || miter_limit < 1.0
        || !is_convex(p)
    {
        return None;
    }
    let orientation = area.signum();
    let mut out = Vec::new();
    for i in 0..p.len() {
        let prev = (p[i] - p[(i + p.len() - 1) % p.len()]).normalized()?;
        let next = (p[(i + 1) % p.len()] - p[i]).normalized()?;
        let n1 = prev.perp() * orientation;
        let n2 = next.perp() * orientation;
        let bisector = (n1 + n2).normalized()?;
        let denom = bisector.dot(n1);
        if denom <= 0.0 || 1.0 / denom > miter_limit {
            return None;
        }
        out.push(p[i] + bisector * (distance / denom));
    }
    if signed_area(&out) * area <= 0.0 {
        return None;
    }
    for q in &out {
        for i in 0..p.len() {
            if (p[(i + 1) % p.len()] - p[i]).cross(*q - p[i]) * orientation < -1e-9 {
                return None;
            }
        }
    }
    out.push(out[0]);
    Some(out)
}
/// Intersection of two non-collinear closed segments, if unique.
#[must_use]
pub fn segment_intersection(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Option<Vec2> {
    let r = b - a;
    let s = d - c;
    let den = r.cross(s);
    if den == 0.0 {
        return None;
    }
    let t = (c - a).cross(s) / den;
    let u = (c - a).cross(r) / den;
    if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
        Some(a + r * t)
    } else {
        None
    }
}
/// Sorted crossings of a horizontal line with a polygon; edges include their lower endpoint and exclude their upper endpoint.
#[must_use]
pub fn horizontal_intersections(points: &[Vec2], y: f64) -> Vec<f64> {
    let p = strip_close(points);
    let mut xs = Vec::new();
    if p.len() < 3 || !y.is_finite() {
        return xs;
    }
    for i in 0..p.len() {
        let a = p[i];
        let b = p[(i + 1) % p.len()];
        if (a.y <= y && y < b.y) || (b.y <= y && y < a.y) {
            xs.push(a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y));
        }
    }
    xs.sort_by(f64::total_cmp);
    xs
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inset_five_thousand_vertices() {
        let mut points: Vec<_> = (0..5_000)
            .map(|i| {
                let (s, c) = crate::sin_cos_deg(i as f64 * 360.0 / 5_000.0);
                Vec2::new(100.0 * c, 100.0 * s)
            })
            .collect();
        points.push(points[0]);
        let start = std::time::Instant::now();
        let result = inset_polygon(&points, 1.0, 3.0);
        eprintln!("inset 5000 vertices: {:?}", start.elapsed());
        assert!(result.is_some());
    }

    #[test]
    fn geometry_basics() {
        let p = Path::rect(Vec2::ZERO, Vec2::new(30.0, 20.0));
        let v = flatten(&p, 0.1).unwrap();
        let pts: Vec<_> = v.iter().map(|v| v.point).collect();
        assert_eq!(polyline_length(&pts), 100.0);
        assert_eq!(point_at_distance(&pts, 10.0), Some(Vec2::new(0.0, 10.0)));
        assert_eq!(
            divide_segment(Vec2::ZERO, Vec2::new(5.0, 0.0), 2.0).len(),
            3
        );
        assert_eq!(bounds(&pts), Some((Vec2::ZERO, Vec2::new(30.0, 20.0))));
        assert!(signed_area(&pts) < 0.0);
        assert!(is_convex(&pts));
        assert_eq!(horizontal_intersections(&pts, 0.0), vec![0.0, 30.0]);
        assert!(horizontal_intersections(&pts, 20.0).is_empty());
        assert_eq!(
            segment_intersection(
                Vec2::ZERO,
                Vec2::new(2.0, 2.0),
                Vec2::new(0.0, 2.0),
                Vec2::new(2.0, 0.0)
            ),
            Some(Vec2::new(1.0, 1.0))
        );
        let inset = inset_polygon(&pts, 1.0, 3.0).unwrap();
        assert_eq!(
            bounds(&inset),
            Some((Vec2::new(1.0, 1.0), Vec2::new(29.0, 19.0)))
        );
        assert!(inset_polygon(&pts, 11.0, 3.0).is_none());
        assert_eq!(
            rotate_closed(&pts, 0, Vec2::new(0.0, 10.0))
                .unwrap()
                .first(),
            Some(&Vec2::new(0.0, 10.0))
        );
    }
    #[test]
    fn circle_cubics_stay_within_flattening_tolerance() {
        for radius in [5.0, 10.0, 20.0] {
            let path = Path::ellipse(Vec2::ZERO, radius, radius);
            let vertices = flatten(&path, 0.1).unwrap();
            let mut start = path.start;
            for seg in &path.segs {
                if let Seg::Cubic(c1, c2, end) = *seg {
                    for sample in 0..=1000 {
                        let t = f64::from(sample) / 1000.0;
                        let a = start.lerp(c1, t).lerp(c1.lerp(c2, t), t);
                        let b = c1.lerp(c2, t).lerp(c2.lerp(end, t), t);
                        let point = a.lerp(b, t);
                        let error = vertices
                            .windows(2)
                            .map(|w| distance_to_segment(point, w[0].point, w[1].point))
                            .fold(f64::INFINITY, f64::min);
                        assert!(error <= 0.1, "radius {radius}, error {error}");
                    }
                    start = end;
                }
            }
        }
    }
    #[test]
    fn curves_are_stable() {
        for r in [5.0, 10.0, 20.0] {
            let p = Path::ellipse(Vec2::ZERO, r, r);
            let a = flatten(&p, 0.1).unwrap();
            assert_eq!(a, flatten(&p, 0.1).unwrap());
            let pts: Vec<_> = a.iter().map(|v| v.point).collect();
            assert!(inset_polygon(&pts, 1.0, 3.0).is_some());
            let mut b = a;
            reduce_vertices(&mut b, 0.1);
            assert!(b[0].node);
        }
    }
}
