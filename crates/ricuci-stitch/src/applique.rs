// SPDX-License-Identifier: AGPL-3.0-or-later

//! Appliqué passes with stops (ADR 0020, point 3).
//!
//! Every pass sews its rings, each from its entry back to it. The rings of
//! all the passes (the contours and the tack-down line inside them) are
//! joined in a tree by their shortest bridges, which stay inside the piece. A
//! travel follows the rings, where the border covers it, and crosses the
//! piece only on a bridge.

use crate::{
    AppliqueBorder, AppliqueMethod, AppliqueParams, Kind, Region, SatinParams, StitchError,
    StitchPoint, Vec2, blanket,
    quant::{ModelPoint, quantize},
    satin::{self, push},
    satin_fill::{simplify, travel_points},
    ties,
    zones::{self, ALLOCATION, Anchor, Budget, Ring, STEP},
};
use ricuci_geom::{
    Area, BooleanError, Piece, Work, divide_segment, flatten, offset_within, reduce_vertices,
    rotate_closed, signed_area,
};

/// Longest stitch of the placement and of the tack-down line, mm.
const LINE_PITCH: f64 = 2.0;

/// Longest stitch of a travel, mm.
const TRAVEL_PITCH: f64 = 2.5;

/// Distance of the tack-down line from the contour, mm.
const TACK_INSET: f64 = 0.5;

/// How far the tack-down line may leave the nodes of the contour before the
/// offset, mm: the first value, or the next ones for a piece with more than
/// [`TACK_VERTICES`] vertices.
const TACK_TOLERANCES: [f64; 3] = [0.05, 0.1, 0.2];

/// Vertices of the contours whose offset takes a few hundredths of a second.
const TACK_VERTICES: usize = 600;

/// Most work of the offset of one piece, in units of `ricuci_geom`: about
/// 0.02 s in a release build. A contour with thousands of teeth thinner than
/// the inset is over it: its tack-down line is on the contour.
const TACK_WORK: u64 = 3_000_000;

/// Units of [`Budget`] for one of `ricuci_geom` in the offset, whose narrow
/// bands are the slowest measured.
const TACK_UNIT: usize = 2;

/// Edges of a ring in one box of the bridge search.
const CHUNK: usize = 32;

/// The satin of the zigzag tack-down of a piece already cut.
fn tack_zigzag() -> SatinParams {
    SatinParams {
        width: 1.5,
        density: 1.0,
        underlay: false,
        ..SatinParams::default()
    }
}

/// The satin of a border; `None` for the blanket stitch.
pub(crate) fn border_satin(params: &AppliqueParams) -> Option<SatinParams> {
    let (density, underlay) = match params.border {
        AppliqueBorder::Satin => (params.density, true),
        AppliqueBorder::Zigzag => (params.density / 4.0, false),
        AppliqueBorder::Blanket => return None,
    };
    Some(SatinParams {
        width: params.border_width,
        density,
        underlay,
        ..SatinParams::default()
    })
}

/// A box around some points.
#[derive(Clone, Copy)]
struct Bounds {
    low: Vec2,
    high: Vec2,
}

impl Bounds {
    fn of(points: &[Vec2]) -> Self {
        let (low, high) = ricuci_geom::bounds(points).unwrap_or_default();
        Self { low, high }
    }

    fn distance_squared(&self, other: &Self) -> f64 {
        let gap = |low: f64, high: f64| low.max(high).max(0.0);
        let x = gap(self.low.x - other.high.x, other.low.x - self.high.x);
        let y = gap(self.low.y - other.high.y, other.low.y - self.high.y);
        x * x + y * y
    }
}

/// A place on a ring.
#[derive(Clone, Copy)]
struct Place {
    at: Anchor,
    point: Vec2,
}

/// The shortest segment between two rings: its end on the ring nearer to the
/// root of the tree, then the one on the other ring.
#[derive(Clone, Copy)]
struct Bridge {
    length_squared: f64,
    parent: Place,
    child: Place,
}

/// The rings of every pass, joined in a tree.
struct Network {
    rings: Vec<Ring>,
    entries: Vec<Place>,
    bridges: Vec<Option<Bridge>>,
}

/// Shortens `best` with the vertices of ring `a` against the edges of ring
/// `b`; `parent_is_a` tells which end is the parent.
fn shorten(
    best: &mut Option<Bridge>,
    rings: &[Ring],
    boxes: &[Vec<Bounds>],
    (a, b): (usize, usize),
    parent_is_a: bool,
    budget: &mut Budget,
) -> Result<(), StitchError> {
    let (from, to) = (&rings[a].points, &rings[b].points);
    for (edge, &p) in from.iter().enumerate().take(from.len().saturating_sub(1)) {
        budget.spend(boxes[b].len())?;
        for (chunk, bounds) in boxes[b].iter().enumerate() {
            let here = Bounds { low: p, high: p };
            if best.is_some_and(|best| bounds.distance_squared(&here) >= best.length_squared) {
                continue;
            }
            let start = chunk * CHUNK;
            let end = (start + CHUNK).min(to.len() - 1);
            budget.spend_each(end - start, STEP)?;
            for k in start..end {
                let d = to[k + 1] - to[k];
                let length = d.length_squared();
                let t = if length > 0.0 {
                    ((p - to[k]).dot(d) / length).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let q = to[k] + d * t;
                let length_squared = (q - p).length_squared();
                if best.is_none_or(|best| length_squared < best.length_squared) {
                    let near = Place {
                        at: Anchor { ring: a, edge },
                        point: p,
                    };
                    let far = Place {
                        at: Anchor { ring: b, edge: k },
                        point: q,
                    };
                    let (parent, child) = if parent_is_a {
                        (near, far)
                    } else {
                        (far, near)
                    };
                    *best = Some(Bridge {
                        length_squared,
                        parent,
                        child,
                    });
                }
            }
        }
    }
    Ok(())
}

impl Network {
    /// Joins closed `rings`, the first one being the outer contour.
    ///
    /// The nearest ring joins first (Prim): its bridge meets no other ring,
    /// or that ring would have been nearer.
    fn new(rings: Vec<Vec<Vec2>>, budget: &mut Budget) -> Result<Self, StitchError> {
        let (edge, point) = rings
            .first()
            .and_then(|ring| ties::entry(ring))
            .ok_or(StitchError::EmptyGeometry)?;
        let root = Place {
            at: Anchor { ring: 0, edge },
            point,
        };
        budget.spend_each(rings.iter().map(Vec::len).sum(), STEP)?;
        let boxes: Vec<Vec<Bounds>> = rings
            .iter()
            .map(|ring| {
                (0..ring.len() - 1)
                    .step_by(CHUNK)
                    .map(|k| Bounds::of(&ring[k..=(k + CHUNK).min(ring.len() - 1)]))
                    .collect()
            })
            .collect();
        let whole: Vec<Bounds> = rings.iter().map(|ring| Bounds::of(ring)).collect();
        let rings: Vec<Ring> = rings.into_iter().map(Ring::new).collect();
        let count = rings.len();
        let mut bridges: Vec<Option<Bridge>> = vec![None; count];
        let mut entries = vec![root; count];
        let mut open: Vec<usize> = (1..count).collect();
        let mut joined = 0;
        while !open.is_empty() {
            budget.spend_each(open.len(), STEP)?;
            for &ring in &open {
                let gap = whole[joined].distance_squared(&whole[ring]);
                let best = &mut bridges[ring];
                if best.is_some_and(|best| gap >= best.length_squared) {
                    continue;
                }
                budget.spend(ALLOCATION)?;
                shorten(best, &rings, &boxes, (joined, ring), true, budget)?;
                shorten(best, &rings, &boxes, (ring, joined), false, budget)?;
            }
            let length = |ring: usize| bridges[ring].map_or(f64::INFINITY, |b| b.length_squared);
            let next = (0..open.len())
                .min_by(|&a, &b| {
                    length(open[a])
                        .total_cmp(&length(open[b]))
                        .then(open[a].cmp(&open[b]))
                })
                .ok_or(StitchError::EmptyGeometry)?;
            joined = open.remove(next);
            if let Some(bridge) = bridges[joined] {
                entries[joined] = bridge.child;
            }
        }
        Ok(Self {
            rings,
            entries,
            bridges,
        })
    }

    /// The bridges from a ring to the root.
    fn ancestry(&self, ring: usize) -> Vec<Bridge> {
        let mut result = Vec::new();
        let mut ring = ring;
        while let Some(bridge) = self.bridges[ring] {
            ring = bridge.parent.at.ring;
            result.push(bridge);
        }
        result
    }

    /// Route from the entry of a ring to the entry of another, both included.
    fn route(&self, from: usize, to: usize, budget: &mut Budget) -> Result<Vec<Vec2>, StitchError> {
        let (mut up, mut down) = (self.ancestry(from), self.ancestry(to));
        budget.spend_each(1 + up.len() + down.len(), STEP)?;
        while let (Some(a), Some(b)) = (up.last(), down.last())
            && a.child.at.ring == b.child.at.ring
        {
            up.pop();
            down.pop();
        }
        let mut current = self.entries[from];
        let mut path = vec![current.point];
        let legs = up
            .iter()
            .map(|b| (b.child, b.parent))
            .chain(down.iter().rev().map(|b| (b.parent, b.child)));
        for (near, far) in legs {
            self.walk(&mut path, current, near, budget)?;
            path.push(far.point);
            current = far;
        }
        self.walk(&mut path, current, self.entries[to], budget)?;
        Ok(path)
    }

    fn walk(
        &self,
        path: &mut Vec<Vec2>,
        from: Place,
        to: Place,
        budget: &mut Budget,
    ) -> Result<(), StitchError> {
        let way = zones::along_ring(&self.rings, from.at, from.point, to.at, to.point);
        budget.spend_each(1 + way.len(), STEP)?;
        path.extend(way);
        Ok(())
    }

    /// The ring from its entry back to it, without repeated neighbours.
    fn contour(&self, ring: usize) -> Result<Vec<Vec2>, StitchError> {
        let entry = self.entries[ring];
        let mut points = rotate_closed(&self.rings[ring].points, entry.at.edge, entry.point)
            .ok_or(StitchError::EmptyGeometry)?;
        points.dedup();
        if points.len() < 3 {
            return Err(StitchError::EmptyGeometry);
        }
        Ok(points)
    }
}

/// What a pass sews on each of its rings.
enum Pass {
    Line { rounds: usize },
    Satin(SatinParams),
    Blanket { width: f64 },
}

fn sew(
    model: &mut Vec<ModelPoint>,
    network: &Network,
    ring: usize,
    pass: &Pass,
) -> Result<(), StitchError> {
    let points = network.contour(ring)?;
    match pass {
        Pass::Line { rounds } => {
            for _ in 0..*rounds {
                for w in points.windows(2) {
                    for p in divide_segment(w[0], w[1], LINE_PITCH) {
                        push(model, p, false);
                    }
                }
            }
        }
        Pass::Satin(satin) => {
            let first = satin::first_point(&points, true, satin);
            for p in divide_segment(points[0], first, TRAVEL_PITCH) {
                push(model, p, false);
            }
            satin::column(model, &points, true, satin, true)?;
        }
        Pass::Blanket { width } => blanket::teeth(model, &points, true, *width, 2.5)?,
    }
    if model.len() > crate::MAX_STITCHES as usize {
        return Err(StitchError::TooLarge);
    }
    Ok(())
}

/// The tack-down line: the contours moved [`TACK_INSET`] into the piece.
/// Empty when the piece is too thin for it, or when the offset takes more
/// than [`TACK_WORK`].
///
/// The nodes of the contours do not matter here: a simpler line within
/// [`TACK_TOLERANCES`] of them keeps the offset fast on a contour with
/// thousands of nodes.
fn tack_rings(contours: &[Vec<Vec2>], budget: &mut Budget) -> Result<Vec<Vec<Vec2>>, StitchError> {
    let mut rings: Vec<Vec<Vec2>> = Vec::new();
    for tolerance in TACK_TOLERANCES {
        rings.clear();
        for contour in contours {
            let mut ring = simplify(contour, tolerance, budget)?;
            ring.pop();
            if ring.len() < 3 {
                // Thinner than the tolerance.
                ring = contour[..contour.len() - 1].to_vec();
            }
            rings.push(ring);
        }
        if rings.iter().map(Vec::len).sum::<usize>() <= TACK_VERTICES {
            break;
        }
    }
    let mut rings = rings.into_iter();
    let area = Area {
        pieces: vec![Piece {
            outer: rings.next().unwrap_or_default(),
            holes: rings.collect(),
        }],
    };
    let units = TACK_WORK.min((budget.left() / TACK_UNIT) as u64);
    let mut work = Work::new(units);
    let inner = offset_within(&area, -TACK_INSET, 2.0, &mut work);
    if matches!(inner, Err(BooleanError::TooComplex)) && units < TACK_WORK {
        // The budget of the caller is over, not the one of the offset.
        budget.spend(usize::MAX)?;
    }
    budget.spend_each(work.spent().min(units) as usize, TACK_UNIT)?;
    let inner = match inner {
        Err(BooleanError::TooComplex) => return Ok(Vec::new()),
        Err(BooleanError::OutOfRange) => return Err(StitchError::NonFinite),
        Err(_) => return Err(StitchError::TooLarge),
        Ok(inner) => inner,
    };
    Ok(inner.rings().map(|ring| zones::closed(ring)).collect())
}

pub(crate) fn generate(
    region: &Region,
    params: &AppliqueParams,
    budget: &mut Budget,
) -> Result<Vec<StitchPoint>, StitchError> {
    let origin = region.outer.start;
    let mut rings = Vec::with_capacity(1 + region.holes.len());
    for (k, path) in std::iter::once(&region.outer)
        .chain(&region.holes)
        .enumerate()
    {
        let mut vertices =
            flatten(&path.map(|v| v - origin), 0.01).ok_or(StitchError::EmptyGeometry)?;
        reduce_vertices(&mut vertices, 0.05);
        let points: Vec<Vec2> = vertices
            .iter()
            .filter(|v| v.node)
            .map(|v| v.point)
            .collect();
        let mut ring = zones::closed(&points);
        ring.dedup();
        let area = signed_area(&ring);
        if ring.len() < 4 || area.abs() < 1e-12 {
            if k == 0 {
                return Err(StitchError::EmptyGeometry);
            }
            continue;
        }
        // The inside of the piece on the left: the outer ring
        // counter-clockwise, the holes clockwise.
        if (area > 0.0) != (k == 0) {
            ring.reverse();
        }
        rings.push(ring);
    }
    let contours = rings.len();
    if params.method == AppliqueMethod::TrimInHoop {
        rings.extend(tack_rings(&rings, budget)?);
    }
    let on_contours = 0..contours;
    let on_tack = if rings.len() > contours {
        contours..rings.len()
    } else {
        0..contours
    };
    let border = border_satin(params).map_or(
        Pass::Blanket {
            width: params.border_width,
        },
        Pass::Satin,
    );
    // Each pass, its rings and whether the machine stops after it.
    let passes = match params.method {
        AppliqueMethod::TrimInHoop => [
            (Pass::Line { rounds: 1 }, on_contours.clone(), true),
            (Pass::Line { rounds: 2 }, on_tack, true),
            (border, on_contours, false),
        ],
        AppliqueMethod::PreCut => [
            (Pass::Line { rounds: 1 }, on_contours.clone(), true),
            (Pass::Satin(tack_zigzag()), on_contours.clone(), false),
            (border, on_contours, false),
        ],
    };
    let network = Network::new(rings, budget)?;
    let start = network.entries[0].point;
    let first = network.contour(0)?;
    let direction = (first[1] - start)
        .normalized()
        .ok_or(StitchError::EmptyGeometry)?;
    let mut model = vec![ModelPoint {
        point: start,
        kind: Kind::Jump,
        tie: false,
    }];
    push(&mut model, start, false);
    for p in ties::start(start, direction, false) {
        push(&mut model, p, true);
    }
    let mut current = 0;
    for (pass, rings, stop) in passes {
        for ring in rings {
            // A satin ends on a side of the ring, not on its entry.
            let last = model.last().map_or(start, |p| p.point);
            let mut path = vec![last];
            path.extend(network.route(current, ring, budget)?);
            for p in travel_points(&path, TRAVEL_PITCH, budget)? {
                push(&mut model, p, false);
            }
            sew(&mut model, &network, ring, &pass)?;
            current = ring;
        }
        if stop {
            let last = model.last().map_or(start, |p| p.point);
            model.push(ModelPoint {
                point: last,
                kind: Kind::Stop,
                tie: false,
            });
        }
    }
    let last = model.last().map_or(start, |p| p.point);
    let direction = model
        .iter()
        .rev()
        .find_map(|p| (last - p.point).normalized())
        .unwrap_or(direction);
    for p in ties::end(last, direction, 0.3) {
        push(&mut model, p, true);
    }
    for p in &mut model {
        p.point += origin;
    }
    Ok(quantize(&model))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Path;
    use ricuci_geom::sin_cos_deg;

    fn generate(region: &Region, params: &AppliqueParams) -> Result<Vec<StitchPoint>, StitchError> {
        super::generate(region, params, &mut Budget::new(zones::WORK_BUDGET))
    }

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn holed() -> Region {
        Region {
            outer: Path::ellipse(Vec2::ZERO, 20.0, 15.0),
            holes: vec![
                Path::ellipse(v(-7.0, 0.0), 5.0, 5.0),
                Path::rect(v(5.0, -4.0), v(12.0, 4.0)),
            ],
        }
    }

    #[test]
    fn a_piece_with_holes_has_no_jump_and_no_stitch_across_a_hole() {
        for method in [AppliqueMethod::TrimInHoop, AppliqueMethod::PreCut] {
            for border in [
                AppliqueBorder::Satin,
                AppliqueBorder::Blanket,
                AppliqueBorder::Zigzag,
            ] {
                let params = AppliqueParams {
                    method,
                    border,
                    ..AppliqueParams::default()
                };
                let points = generate(&holed(), &params).unwrap();
                assert!(points[1..].iter().all(|p| p.kind != Kind::Jump));
                for w in points.windows(2) {
                    let (a, b) = (w[0].to_mm(), w[1].to_mm());
                    for k in 0..=8 {
                        // Half the border covers the edge of a hole: at the
                        // corners of the rectangle its miter is longer.
                        let p = a.lerp(b, f64::from(k) / 8.0);
                        assert!(p.distance(v(-7.0, 0.0)) > 5.0 - 1.8, "{params:?} {p:?}");
                        let deep = (p.x - 8.5).abs() < 3.5 - 1.8 && p.y.abs() < 4.0 - 1.8;
                        assert!(!deep, "{params:?} {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_stop_is_on_the_last_point_of_its_pass() {
        let points = generate(&holed(), &AppliqueParams::default()).unwrap();
        for w in points.windows(2).filter(|w| w[1].kind == Kind::Stop) {
            assert_eq!((w[0].x, w[0].y), (w[1].x, w[1].y));
        }
    }

    #[test]
    fn the_direction_of_the_contours_does_not_turn_the_teeth() {
        let params = AppliqueParams {
            border: AppliqueBorder::Blanket,
            ..AppliqueParams::default()
        };
        let corners = [v(0.0, 0.0), v(30.0, 0.0), v(30.0, 20.0), v(0.0, 20.0)];
        let mut reversed = corners;
        reversed.reverse();
        for ring in [corners, reversed] {
            let points = generate(&Region::new(Path::polygon(&ring)), &params).unwrap();
            for p in points {
                let p = p.to_mm();
                assert!((-0.01..=30.01).contains(&p.x) && (-0.01..=20.01).contains(&p.y));
            }
        }
    }

    #[test]
    fn automatic_stops_do_not_change_the_points() {
        let off = AppliqueParams {
            auto_stops: false,
            ..AppliqueParams::default()
        };
        assert_eq!(
            generate(&holed(), &off),
            generate(&holed(), &AppliqueParams::default())
        );
    }

    #[test]
    fn a_piece_too_thin_for_the_tack_line_is_sewn_on_the_contour() {
        let thin = Region::new(Path::rect(Vec2::ZERO, v(20.0, 0.8)));
        let points = generate(&thin, &AppliqueParams::default()).unwrap();
        assert_eq!(points.iter().filter(|p| p.kind == Kind::Stop).count(), 2);
    }

    #[test]
    fn thousands_of_nodes_and_many_holes_fit_the_budget() {
        let circle = |center: Vec2, radius: f64, count: u32| {
            let points: Vec<Vec2> = (0..count)
                .map(|k| {
                    let (s, c) = sin_cos_deg(360.0 * f64::from(k) / f64::from(count));
                    center + v(radius * c, radius * s)
                })
                .collect();
            Path::polygon(&points)
        };
        let region = Region {
            outer: circle(v(45.0, 45.0), 80.0, 5000),
            holes: (0..100)
                .map(|i| {
                    circle(
                        v(10.0 * f64::from(i % 10), 10.0 * f64::from(i / 10)),
                        2.0,
                        24,
                    )
                })
                .collect(),
        };
        assert!(generate(&region, &AppliqueParams::default()).is_ok());
    }
}
