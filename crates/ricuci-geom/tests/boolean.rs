// SPDX-License-Identifier: AGPL-3.0-or-later

//! Edge cases of the boolean operations, offsets and strokes (ADR 0016; DoD
//! of the P6). Written by the coordinator before slice G: they are the
//! contract. Slice G removes the `#[ignore]` marks and fixes the hash.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use ricuci_geom::{
    Area, BooleanError, FillRule, GRID_MM, MAX_BOOLEAN_VERTICES, Piece, Ring, Vec2, offset, stroke,
};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring {
    vec![v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)]
}

fn square(x: f64, y: f64, side: f64) -> Ring {
    rect(x, y, x + side, y + side)
}

fn area_of(rings: &[Ring]) -> Area {
    Area::from_rings(rings, FillRule::NonZero).unwrap()
}

fn ring_area(ring: &[Vec2]) -> f64 {
    let n = ring.len();
    (0..n)
        .map(|i| ring[i].cross(ring[(i + 1) % n]))
        .sum::<f64>()
        / 2.0
}

/// Every ring of a canonical area: outer counter-clockwise, holes clockwise,
/// starting at the lowest, then leftmost, vertex.
fn assert_canonical(area: &Area) {
    for piece in &area.pieces {
        assert!(ring_area(&piece.outer) > 0.0, "outer ring not CCW");
        for hole in &piece.holes {
            assert!(ring_area(hole) < 0.0, "hole not CW");
        }
        for ring in std::iter::once(&piece.outer).chain(&piece.holes) {
            let first = ring[0];
            assert!(
                ring.iter()
                    .all(|p| (p.y, p.x) >= (first.y, first.x) || *p == first),
                "ring does not start at its lowest-leftmost vertex"
            );
            for p in ring {
                assert_eq!((p.x / GRID_MM).fract(), 0.0, "vertex off the grid");
                assert_eq!((p.y / GRID_MM).fract(), 0.0, "vertex off the grid");
            }
        }
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
}

fn perimeter(area: &Area) -> f64 {
    area.rings()
        .map(|ring| {
            (0..ring.len())
                .map(|i| {
                    let d = ring[(i + 1) % ring.len()] - ring[i];
                    (d.x * d.x + d.y * d.y).sqrt()
                })
                .sum::<f64>()
        })
        .sum()
}

#[test]
fn shapes_touching_at_one_point_stay_two_pieces() {
    let a = area_of(&[square(0.0, 0.0, 1.0)]);
    let b = area_of(&[square(1.0, 1.0, 1.0)]);
    let union = a.union(&b).unwrap();
    assert_eq!(union.pieces.len(), 2);
    assert_eq!(union.area(), 2.0);
    assert_canonical(&union);
    assert!(a.intersection(&b).unwrap().is_empty());
    assert_eq!(a.difference(&b).unwrap(), a);
    assert!(a.touches_or_overlaps(&b).unwrap());
}

#[test]
fn shapes_sharing_an_edge_merge_without_a_seam() {
    let a = area_of(&[square(0.0, 0.0, 1.0)]);
    let b = area_of(&[square(1.0, 0.0, 1.0)]);
    let union = a.union(&b).unwrap();
    assert_eq!(
        union,
        Area {
            pieces: vec![Piece {
                outer: rect(0.0, 0.0, 2.0, 1.0),
                holes: vec![],
            }],
        }
    );
    assert!(a.intersection(&b).unwrap().is_empty());
    assert!(a.touches_or_overlaps(&b).unwrap());
}

#[test]
fn identical_shapes() {
    let a = area_of(&[square(0.0, 0.0, 3.0)]);
    assert_eq!(a.union(&a).unwrap(), a);
    assert_eq!(a.intersection(&a).unwrap(), a);
    assert!(a.difference(&a).unwrap().is_empty());
    // The same square given clockwise and from another corner.
    let mut other = square(0.0, 0.0, 3.0);
    other.reverse();
    other.rotate_left(2);
    assert_eq!(area_of(&[other]), a);
}

#[test]
fn nested_shapes_and_islands() {
    let big = area_of(&[square(0.0, 0.0, 10.0)]);
    let small = area_of(&[square(2.0, 2.0, 2.0)]);
    assert_eq!(big.union(&small).unwrap(), big);
    assert_eq!(big.intersection(&small).unwrap(), small);
    let ring = big.difference(&small).unwrap();
    assert_eq!(ring.pieces.len(), 1);
    assert_eq!(ring.pieces[0].holes.len(), 1);
    assert_eq!(ring.area(), 96.0);
    assert_canonical(&ring);
    assert!(small.difference(&big).unwrap().is_empty());

    // A hole inside a hole is an island: two pieces.
    let nested = Area::from_rings(
        &[
            square(0.0, 0.0, 10.0),
            square(2.0, 2.0, 6.0),
            square(4.0, 4.0, 2.0),
        ],
        FillRule::EvenOdd,
    )
    .unwrap();
    assert_eq!(nested.pieces.len(), 2);
    assert_eq!(nested.area(), 100.0 - 36.0 + 4.0);
    assert_canonical(&nested);
}

#[test]
fn disjoint_shapes() {
    let a = area_of(&[square(0.0, 0.0, 1.0)]);
    let b = area_of(&[square(3.0, 0.0, 1.0)]);
    let union = a.union(&b).unwrap();
    assert_eq!(union.pieces.len(), 2);
    assert_eq!(union.pieces[0].outer[0], v(0.0, 0.0), "pieces in order");
    assert!(a.intersection(&b).unwrap().is_empty());
    assert!(!a.touches_or_overlaps(&b).unwrap());
    // One grid cell apart: no contact.
    let c = area_of(&[square(1.0 + GRID_MM, 0.0, 1.0)]);
    assert!(!a.touches_or_overlaps(&c).unwrap());
}

#[test]
fn overlapping_collinear_edges() {
    let a = area_of(&[rect(0.0, 0.0, 4.0, 1.0)]);
    let b = area_of(&[rect(2.0, 0.0, 6.0, 1.0)]);
    assert_eq!(a.union(&b).unwrap(), area_of(&[rect(0.0, 0.0, 6.0, 1.0)]));
    assert_eq!(
        a.intersection(&b).unwrap(),
        area_of(&[rect(2.0, 0.0, 4.0, 1.0)])
    );
    assert_eq!(a.union(&b).unwrap().pieces[0].outer.len(), 4);
}

#[test]
fn self_intersecting_rings() {
    // A bow tie: two triangles meeting at (1, 1).
    let bow = vec![v(0.0, 0.0), v(2.0, 2.0), v(2.0, 0.0), v(0.0, 2.0)];
    for rule in [FillRule::NonZero, FillRule::EvenOdd] {
        let area = Area::from_rings(std::slice::from_ref(&bow), rule).unwrap();
        assert_eq!(area.pieces.len(), 2, "{rule:?}");
        assert_eq!(area.area(), 2.0, "{rule:?}");
        assert_canonical(&area);
    }
    // Two overlapping squares with the same orientation: non-zero keeps the
    // overlap, even-odd makes it a hole.
    let rings = [square(0.0, 0.0, 2.0), square(1.0, 1.0, 2.0)];
    assert_eq!(
        Area::from_rings(&rings, FillRule::NonZero).unwrap().area(),
        7.0
    );
    assert_eq!(
        Area::from_rings(&rings, FillRule::EvenOdd).unwrap().area(),
        6.0
    );
}

#[test]
fn zero_area_rings_give_nothing() {
    let flat = vec![v(0.0, 0.0), v(1.0, 0.0), v(2.0, 0.0)];
    assert!(area_of(&[flat]).is_empty());
    let point = vec![v(1.0, 1.0); 4];
    assert!(area_of(&[point]).is_empty());
    let tiny = vec![v(0.0, 0.0), v(GRID_MM / 4.0, 0.0), v(0.0, GRID_MM / 4.0)];
    assert!(area_of(&[tiny]).is_empty(), "collapses on the grid");
    assert!(Area::empty().union(&Area::empty()).unwrap().is_empty());
}

#[test]
fn input_off_the_grid_is_rounded() {
    let a = area_of(&[rect(0.0, 0.0, 1.0 + GRID_MM / 3.0, 1.0)]);
    assert_eq!(a, area_of(&[rect(0.0, 0.0, 1.0, 1.0)]));
    assert_canonical(&a);
}

/// Deterministic pseudo-random numbers in [0, 1) (test only).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }
}

fn random_polygon(rng: &mut Lcg, n: usize) -> Ring {
    (0..n)
        .map(|_| v((rng.next() * 40.0).round(), (rng.next() * 40.0).round()))
        .collect()
}

#[test]
fn areas_add_up_on_random_polygons() {
    let mut rng = Lcg(0x5EED);
    for case in 0..200 {
        let a = area_of(&[random_polygon(&mut rng, 3 + case % 9)]);
        let b = area_of(&[random_polygon(&mut rng, 3 + case % 7)]);
        let union = a.union(&b).unwrap();
        let inter = a.intersection(&b).unwrap();
        let diff = a.difference(&b).unwrap();
        // Each intersection moves by at most half a grid cell on each axis.
        // The resulting area error is bounded here by the input perimeters.
        let tolerance = (perimeter(&a) + perimeter(&b)) * GRID_MM;
        assert!(
            (union.area() - (a.area() + b.area() - inter.area())).abs() <= tolerance,
            "case {case}: union"
        );
        assert!(
            (diff.area() - (a.area() - inter.area())).abs() <= tolerance,
            "case {case}"
        );
        assert_eq!(union, b.union(&a).unwrap(), "case {case}: order");
        assert_eq!(inter, b.intersection(&a).unwrap(), "case {case}: order");
        assert_canonical(&union);
        assert_canonical(&inter);
        assert_canonical(&diff);
    }
}

fn circle(center: Vec2, r: f64, n: usize) -> Ring {
    // A regular polygon, angles from the deterministic sine (ADR 0010).
    (0..n)
        .map(|i| {
            let (s, c) = ricuci_geom::sin_cos_deg(360.0 * i as f64 / n as f64);
            v(center.x + r * c, center.y + r * s)
        })
        .collect()
}

/// FNV-1a of every vertex, by its bits.
fn hash(area: &Area) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for ring in area.rings() {
        for p in ring {
            for b in
                p.x.to_bits()
                    .to_le_bytes()
                    .into_iter()
                    .chain(p.y.to_bits().to_le_bytes())
            {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        h = (h ^ 0xFF).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Slice G replaces 0 with the value of its first green run, after checking
/// the result by hand.
const EXPECTED_HASH: u64 = 0xa76b_b7b9_1ca7_381c;

#[test]
fn output_hash_is_fixed() {
    let a = area_of(&[circle(v(0.0, 0.0), 20.0, 360)]);
    let b = area_of(&[rect(-5.0, -30.0, 5.0, 30.0), square(10.0, 10.0, 15.0)]);
    let result = a
        .difference(&b)
        .unwrap()
        .union(&area_of(&[square(-3.0, -3.0, 6.0)]))
        .unwrap();
    assert_canonical(&result);
    assert_eq!(hash(&result), EXPECTED_HASH);
}

#[test]
fn five_thousand_vertices_in_bounded_time() {
    let a = area_of(&[circle(v(0.0, 0.0), 50.0, 5000)]);
    let b = area_of(&[circle(v(10.0, 0.0), 50.0, 5000)]);
    let start = Instant::now();
    let union = a.union(&b).unwrap();
    let inter = a.intersection(&b).unwrap();
    assert!(start.elapsed().as_secs_f64() < 2.0, "{:?}", start.elapsed());
    assert_eq!(union.pieces.len(), 1);
    assert_eq!(inter.pieces.len(), 1);
}

#[test]
fn limits_are_errors() {
    let nan = vec![v(0.0, 0.0), v(f64::NAN, 0.0), v(0.0, 1.0)];
    assert_eq!(
        Area::from_rings(&[nan], FillRule::NonZero),
        Err(BooleanError::OutOfRange)
    );
    let far = vec![v(0.0, 0.0), v(5000.0, 0.0), v(0.0, 1.0)];
    assert_eq!(
        Area::from_rings(&[far], FillRule::NonZero),
        Err(BooleanError::OutOfRange)
    );
    let many = vec![v(0.0, 0.0); MAX_BOOLEAN_VERTICES + 1];
    assert_eq!(
        Area::from_rings(&[many], FillRule::NonZero),
        Err(BooleanError::TooManyVertices)
    );
    let a = area_of(&[square(0.0, 0.0, 1.0)]);
    assert_eq!(offset(&a, f64::NAN, 2.0), Err(BooleanError::OutOfRange));
    assert_eq!(offset(&a, 1.0, 0.5), Err(BooleanError::OutOfRange));
    assert_eq!(
        stroke(&[v(0.0, 0.0), v(1.0, 0.0)], false, 0.0),
        Err(BooleanError::OutOfRange)
    );
}

#[test]
fn offset_shrinks_and_grows() {
    let a = area_of(&[square(0.0, 0.0, 10.0)]);
    assert_eq!(
        offset(&a, -1.0, 2.0).unwrap(),
        area_of(&[square(1.0, 1.0, 8.0)])
    );
    assert!(offset(&a, -6.0, 2.0).unwrap().is_empty());
    // A right angle needs a mitre of √2 × delta, within the limit of 2.
    assert_eq!(
        offset(&a, 1.0, 2.0).unwrap(),
        area_of(&[square(-1.0, -1.0, 12.0)])
    );
    assert_eq!(offset(&a, 0.0, 2.0).unwrap(), a);

    // Shrinking a dumbbell splits it; growing two close squares merges them.
    let dumbbell = area_of(&[
        square(0.0, 0.0, 4.0),
        rect(4.0, 1.5, 8.0, 2.5),
        square(8.0, 0.0, 4.0),
    ]);
    assert_eq!(offset(&dumbbell, -0.6, 2.0).unwrap().pieces.len(), 2);
    let pair = area_of(&[square(0.0, 0.0, 2.0), square(2.5, 0.0, 2.0)]);
    assert_eq!(offset(&pair, 0.5, 2.0).unwrap().pieces.len(), 1);

    // A ring grows into its hole and closes it.
    let ring = area_of(&[square(0.0, 0.0, 10.0)])
        .difference(&area_of(&[square(4.0, 4.0, 2.0)]))
        .unwrap();
    assert_eq!(offset(&ring, 1.5, 2.0).unwrap().pieces[0].holes.len(), 0);
    assert_eq!(offset(&ring, -0.5, 2.0).unwrap().pieces[0].holes.len(), 1);
}

#[test]
fn stroke_of_a_satin_path() {
    let line = stroke(&[v(0.0, 0.0), v(10.0, 0.0)], false, 1.0).unwrap();
    assert_eq!(line, area_of(&[rect(0.0, -1.0, 10.0, 1.0)]));
    let corner = stroke(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0)], false, 1.0).unwrap();
    assert_eq!(corner.pieces.len(), 1);
    // Two bands of 20 mm² overlapping on 1 mm², plus the mitre square at the
    // outer corner.
    assert!(close(corner.area(), 40.0), "{}", corner.area());
    let closed = stroke(&square(0.0, 0.0, 10.0), true, 1.0).unwrap();
    assert_eq!(closed.pieces[0].holes.len(), 1);
    assert!(close(closed.area(), 144.0 - 64.0));
}

#[test]
fn fifty_holes_remain_distinct() {
    let mut rings = vec![rect(0.0, 0.0, 40.0, 25.0)];
    for row in 0..5 {
        for col in 0..10 {
            let mut hole = square(2.0 + f64::from(col) * 3.0, 2.0 + f64::from(row) * 4.0, 1.0);
            hole.reverse();
            rings.push(hole);
        }
    }
    let result = area_of(&rings);
    assert_eq!(result.pieces.len(), 1);
    assert_eq!(result.pieces[0].holes.len(), 50);
    assert_eq!(result.area(), 950.0);
}

#[test]
fn opposite_identical_rings_cancel() {
    let ring = square(0.0, 0.0, 4.0);
    let mut reversed = ring.clone();
    reversed.reverse();
    assert!(area_of(&[ring, reversed]).is_empty());
}

#[test]
fn shrinking_a_narrow_c_splits_it() {
    let ring = vec![
        v(0.0, 0.0),
        v(5.0, 0.0),
        v(5.0, 2.0),
        v(1.0, 2.0),
        v(1.0, 8.0),
        v(5.0, 8.0),
        v(5.0, 10.0),
        v(0.0, 10.0),
    ];
    let result = offset(&area_of(&[ring]), -0.6, 2.0).unwrap();
    assert_eq!(result.pieces.len(), 2);
}

#[test]
fn stroke_can_retrace_a_path() {
    let result = stroke(&[v(0.0, 0.0), v(5.0, 0.0), v(0.0, 0.0)], false, 1.0).unwrap();
    assert_eq!(result, area_of(&[rect(0.0, -1.0, 5.0, 1.0)]));
}

/// Review of the coordinator: a hole that touches the outer ring at one
/// vertex stays a hole of that piece, and a hole touching a hole too.
#[test]
fn holes_touching_the_boundary_at_one_point() {
    let base = area_of(&[square(0.0, 0.0, 10.0)]);
    let notch = area_of(&[vec![v(5.0, 0.0), v(7.0, 3.0), v(3.0, 3.0)]]);
    let cut = base.difference(&notch).unwrap();
    assert_eq!(cut.area(), 94.0);
    assert_canonical(&cut);
    let inner = area_of(&[vec![v(5.0, 5.0), v(6.0, 8.0), v(4.0, 8.0)]]);
    let both = cut.difference(&inner).unwrap();
    assert_eq!(both.area(), 94.0 - 3.0);
    // Two holes touching each other at (5, 3) in a third square.
    let touching = area_of(&[vec![v(5.0, 3.0), v(6.0, 5.0), v(4.0, 5.0)]]);
    let three = cut.difference(&touching).unwrap();
    assert!(
        (three.area() - (94.0 - 2.0)).abs() < 1e-9,
        "{}",
        three.area()
    );
    assert_canonical(&three);
}
