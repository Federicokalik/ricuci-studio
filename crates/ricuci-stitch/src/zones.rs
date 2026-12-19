// SPDX-License-Identifier: AGPL-3.0-or-later
//! Monotone scanline decomposition of a polygon with holes.

use crate::{StitchError, Vec2};
use ricuci_geom::{bounds, horizontal_intersections};

fn inside(ring: &[Vec2], p: Vec2) -> bool {
    let mut result = false;
    for edge in ring.windows(2) {
        let (a, b) = (edge[0], edge[1]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            result = !result;
        }
    }
    result
}

fn on_boundary(ring: &[Vec2], p: Vec2) -> bool {
    ring.windows(2).any(|w| {
        let d = w[1] - w[0];
        let len = d.length_squared();
        len > 0.0 && p.distance(w[0] + d * ((p - w[0]).dot(d) / len).clamp(0.0, 1.0)) < 1e-8
    })
}

fn visible(a: Vec2, b: Vec2, rings: &[Vec<Vec2>]) -> bool {
    let d = b - a;
    let mut cuts = vec![0.0, 1.0];
    for ring in rings {
        for w in ring.windows(2) {
            let e = w[1] - w[0];
            let denom = d.cross(e);
            if denom.abs() > 1e-12 {
                let t = (w[0] - a).cross(e) / denom;
                let u = (w[0] - a).cross(d) / denom;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                    cuts.push(t);
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.windows(2).all(|w| {
        let p = a + d * ((w[0] + w[1]) * 0.5);
        (inside(&rings[0], p) || on_boundary(&rings[0], p))
            && rings[1..]
                .iter()
                .all(|ring| !inside(ring, p) || on_boundary(ring, p))
    })
}

fn travel_edge(a: Vec2, b: Vec2, rings: &[Vec<Vec2>]) -> bool {
    let a_ring = rings.iter().position(|ring| on_boundary(ring, a));
    let b_ring = rings.iter().position(|ring| on_boundary(ring, b));
    if let (Some(a_ring), Some(b_ring)) = (a_ring, b_ring)
        && a_ring == b_ring
        && !on_boundary(&rings[a_ring], a.lerp(b, 0.5))
    {
        return false;
    }
    visible(a, b, rings)
}

fn contour_route(ring: &[Vec2], from: Vec2, to: Vec2) -> Option<Vec<Vec2>> {
    let edge_of = |p: Vec2| {
        ring.windows(2).position(|w| {
            let d = w[1] - w[0];
            let len = d.length_squared();
            len > 0.0 && p.distance(w[0] + d * ((p - w[0]).dot(d) / len).clamp(0.0, 1.0)) < 1e-8
        })
    };
    let (a, b) = (edge_of(from)?, edge_of(to)?);
    let route = |start: usize, first: Vec2, end: usize, last: Vec2| {
        let mut path = vec![first];
        let mut edge = start;
        if start != end || (last - first).dot(ring[start + 1] - ring[start]) < 0.0 {
            loop {
                path.push(ring[edge + 1]);
                edge = (edge + 1) % (ring.len() - 1);
                if edge == end {
                    break;
                }
            }
        }
        path.push(last);
        path
    };
    let forward = route(a, from, b, to);
    let mut backward = route(b, to, a, from);
    backward.reverse();
    let path = if ricuci_geom::polyline_length(&forward) <= ricuci_geom::polyline_length(&backward)
    {
        forward
    } else {
        backward
    };
    Some(
        path.windows(2)
            .flat_map(|w| ricuci_geom::divide_segment(w[0], w[1], 2.5))
            .collect(),
    )
}

/// Shortest route through visible contour vertices, sampled every 2.5 mm.
pub(crate) fn travel(rings: &[Vec<Vec2>], from: Vec2, to: Vec2) -> Option<Vec<Vec2>> {
    if rings.is_empty() {
        return None;
    }
    for ring in rings {
        if let Some(path) = contour_route(ring, from, to) {
            return Some(path);
        }
    }
    if travel_edge(from, to, rings) {
        return Some(ricuci_geom::divide_segment(from, to, 2.5));
    }
    let mut nodes = vec![from, to];
    nodes.extend(
        rings
            .iter()
            .flat_map(|r| r.iter().copied().take(r.len().saturating_sub(1))),
    );
    let mut distance = vec![f64::INFINITY; nodes.len()];
    let mut parent = vec![usize::MAX; nodes.len()];
    let mut visited = vec![false; nodes.len()];
    distance[0] = 0.0;
    loop {
        let current = (0..nodes.len())
            .filter(|&i| !visited[i] && distance[i].is_finite())
            .min_by(|&a, &b| distance[a].total_cmp(&distance[b]))?;
        if current == 1 {
            break;
        }
        visited[current] = true;
        for next in 0..nodes.len() {
            let candidate = distance[current] + nodes[current].distance(nodes[next]);
            if !visited[next]
                && candidate < distance[next]
                && travel_edge(nodes[current], nodes[next], rings)
            {
                distance[next] = candidate;
                parent[next] = current;
            }
        }
    }
    let mut path = vec![nodes[1]];
    let mut current = 1;
    while current != 0 {
        current = parent[current];
        path.push(nodes[current]);
    }
    path.reverse();
    Some(
        path.windows(2)
            .flat_map(|w| ricuci_geom::divide_segment(w[0], w[1], 2.5))
            .collect(),
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Row {
    pub(crate) y: f64,
    pub(crate) left: f64,
    pub(crate) right: f64,
    pub(crate) index: usize,
}

/// A split or merge terminates every involved zone; one-to-one links extend it.
pub(crate) fn decompose(
    outer: &[Vec2],
    holes: &[Vec<Vec2>],
    spacing: f64,
    compensation: f64,
) -> Result<Vec<Vec<Row>>, StitchError> {
    let (min, max) = bounds(outer).ok_or(StitchError::EmptyGeometry)?;
    let count = ((max.y - min.y) / spacing).floor();
    if !count.is_finite() || count > 1_000_000.0 {
        return Err(StitchError::TooLarge);
    }
    let mut zones: Vec<Vec<Row>> = Vec::new();
    let mut previous: Vec<(Row, usize)> = Vec::new();
    let mut total_rows = 0usize;
    for index in 0..=count as usize {
        let y = min.y + index as f64 * spacing;
        let mut crossings = horizontal_intersections(outer, y);
        for hole in holes {
            crossings.extend(horizontal_intersections(hole, y));
        }
        crossings.sort_by(f64::total_cmp);
        let current: Vec<Row> = crossings
            .as_chunks::<2>()
            .0
            .iter()
            .filter_map(|pair| {
                (pair[1] > pair[0]).then_some(Row {
                    y,
                    left: pair[0] - compensation,
                    right: pair[1] + compensation,
                    index,
                })
            })
            .collect();
        total_rows = total_rows.saturating_add(current.len());
        if total_rows > crate::MAX_STITCHES as usize {
            return Err(StitchError::TooLarge);
        }
        // Both scanlines are ordered by x. Sweep their overlapping intervals
        // once instead of comparing every row with every other row.
        let mut previous_links = vec![0usize; previous.len()];
        let mut current_links = vec![0usize; current.len()];
        let mut only_previous = vec![0usize; current.len()];
        let mut first = 0;
        for (i, row) in current.iter().enumerate() {
            while first < previous.len() && previous[first].0.right < row.left {
                first += 1;
            }
            let mut j = first;
            while j < previous.len() && previous[j].0.left <= row.right {
                previous_links[j] += 1;
                current_links[i] += 1;
                only_previous[i] = j;
                j += 1;
            }
        }
        let mut next = Vec::with_capacity(current.len());
        for (i, row) in current.iter().enumerate() {
            let candidate = only_previous[i];
            let zone = if current_links[i] == 1 && previous_links[candidate] == 1 {
                previous[candidate].1
            } else {
                zones.push(Vec::new());
                zones.len() - 1
            };
            zones[zone].push(*row);
            next.push((*row, zone));
        }
        previous = next;
    }
    Ok(zones)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(points: &[(f64, f64)]) -> Vec<Vec2> {
        let mut result: Vec<_> = points.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
        result.push(result[0]);
        result
    }

    #[test]
    fn splits_at_branches_and_merges() {
        let u = ring(&[
            (0., 0.),
            (6., 0.),
            (6., 6.),
            (4., 6.),
            (4., 2.),
            (2., 2.),
            (2., 6.),
            (0., 6.),
        ]);
        assert_eq!(decompose(&u, &[], 0.5, 0.0).unwrap().len(), 3);
        let outer = ring(&[(0., 0.), (6., 0.), (6., 6.), (0., 6.)]);
        let hole = ring(&[(2., 2.), (4., 2.), (4., 4.), (2., 4.)]);
        assert_eq!(decompose(&outer, &[hole], 0.5, 0.0).unwrap().len(), 4);
        let e = ring(&[
            (0., 0.),
            (6., 0.),
            (6., 1.),
            (2., 1.),
            (2., 2.),
            (6., 2.),
            (6., 3.),
            (2., 3.),
            (2., 4.),
            (6., 4.),
            (6., 5.),
            (0., 5.),
        ]);
        assert_eq!(decompose(&e, &[], 0.5, 0.0).unwrap().len(), 1);
        let rotated: Vec<_> = e.iter().map(|p| p.rotated(-1.0, 0.0)).collect();
        assert_eq!(decompose(&rotated, &[], 0.5, 0.0).unwrap().len(), 4);
    }

    #[test]
    fn travel_avoids_the_hole_and_stays_inside() {
        let outer = ring(&[(0., 0.), (10., 0.), (10., 10.), (0., 10.)]);
        let hole = ring(&[(4., 3.), (6., 3.), (6., 7.), (4., 7.)]);
        let rings = vec![outer, hole];
        let from = Vec2::new(2., 5.);
        let to = Vec2::new(8., 5.);
        let path = travel(&rings, from, to).unwrap();
        let mut previous = from;
        for point in path {
            assert!(previous.distance(point) <= 2.5 + 1e-9);
            assert!(visible(previous, point, &rings));
            previous = point;
        }
        assert_eq!(previous, to);
    }

    #[test]
    fn travel_around_a_concave_notch_stays_inside() {
        let rings = vec![ring(&[
            (0., 0.),
            (8., 0.),
            (8., 2.),
            (2., 2.),
            (2., 6.),
            (8., 6.),
            (8., 8.),
            (0., 8.),
        ])];
        let from = Vec2::new(7., 1.);
        let to = Vec2::new(7., 7.);
        let path = travel(&rings, from, to).unwrap();
        let mut previous = from;
        for point in path {
            assert!(previous.distance(point) <= 2.5 + 1e-9);
            assert!(visible(previous, point, &rings));
            previous = point;
        }
        assert_eq!(previous, to);
    }
}
