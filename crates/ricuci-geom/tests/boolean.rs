// SPDX-License-Identifier: AGPL-3.0-or-later

//! Edge cases of the boolean operations, offsets and strokes (ADR 0016; DoD
//! of the P6). Written by the coordinator before slice G: they are the
//! contract. Slice G removes the `#[ignore]` marks and fixes the hash.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use ricuci_geom::{
    Area, BooleanError, FillRule, GRID_MM, MAX_BOOLEAN_VERTICES, Piece, Ring, Vec2, Work, offset,
    offset_within, stroke, stroke_within,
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
    let _timed = timed();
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

#[test]
fn contact_containment_respects_holes_and_multiple_pieces() {
    let ring = area_of(&[square(0.0, 0.0, 10.0)])
        .difference(&area_of(&[square(2.0, 2.0, 6.0)]))
        .unwrap();
    let inside_hole = area_of(&[square(3.0, 3.0, 1.0)]);
    let inside_shell = area_of(&[square(0.5, 0.5, 1.0)]);
    assert!(!ring.touches_or_overlaps(&inside_hole).unwrap());
    assert!(ring.touches_or_overlaps(&inside_shell).unwrap());
    assert!(inside_shell.touches_or_overlaps(&ring).unwrap());
}

// Measurable targets of the P6 security review (G2). Limits are for release
// builds; debug builds get ten times as much. The times printed with
// `--nocapture` go in the report. Timed tests take `TIMED` so that they do
// not share the processor with each other.

static TIMED: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn timed() -> std::sync::MutexGuard<'static, ()> {
    TIMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn assert_fast(label: &str, start: Instant, release_ms: f64) {
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    eprintln!("{label}: {elapsed:.1} ms");
    let limit = if cfg!(debug_assertions) {
        release_ms * 10.0
    } else {
        release_ms
    };
    assert!(
        elapsed < limit,
        "{label}: {elapsed:.1} ms, limit {limit} ms"
    );
}

fn flat_points(path: &ricuci_geom::Path) -> Vec<Vec2> {
    ricuci_geom::flatten(path, 0.01)
        .unwrap()
        .into_iter()
        .map(|vertex| vertex.point)
        .collect()
}

/// The heart of the editor (`ricuci-doc`, `Shape::heart`), half-sides 25 ×
/// 22.5 mm: six curve nodes, closed.
fn heart_path() -> ricuci_geom::Path {
    use ricuci_geom::{Path, Seg};
    // (node, handle in, handle out), handles relative to the node.
    let nodes = [
        (v(0.0, -22.0), v(10.0, 10.0), v(-10.0, 10.0)),
        (v(-25.0, 10.0), v(0.0, -12.0), v(0.0, 10.0)),
        (v(-8.0, 22.0), v(-7.0, 2.0), v(5.0, -1.0)),
        (v(0.0, 14.0), v(0.0, 3.0), v(0.0, 3.0)),
        (v(8.0, 22.0), v(-5.0, -1.0), v(7.0, 2.0)),
        (v(25.0, 10.0), v(0.0, 10.0), v(0.0, -12.0)),
    ];
    let segs = (0..nodes.len())
        .map(|i| {
            let (a, _, out) = nodes[i];
            let (b, inn, _) = nodes[(i + 1) % nodes.len()];
            Seg::Cubic(a + out, b + inn, b)
        })
        .collect();
    Path {
        start: nodes[0].0,
        segs,
        closed: true,
    }
}

#[test]
fn satin_cover_of_an_ellipse_is_fast() {
    let _timed = timed();
    let points = flat_points(&ricuci_geom::Path::ellipse(v(0.0, 0.0), 30.0, 18.0));
    for half_width in [1.0, 3.0] {
        let start = Instant::now();
        let cover = stroke(&points, true, half_width).unwrap();
        assert_fast(&format!("ellipse stroke {half_width} mm"), start, 20.0);
        assert_eq!(cover.pieces.len(), 1);
        assert_eq!(cover.pieces[0].holes.len(), 1);
        assert_canonical(&cover);
        // The band of an ellipse of perimeter ~154.2 mm.
        let expected = 154.2 * 2.0 * half_width;
        assert!(
            (cover.area() - expected).abs() < expected * 0.01,
            "{}",
            cover.area()
        );
    }
}

#[test]
fn satin_cover_of_a_heart_and_its_shrink_are_fast() {
    let _timed = timed();
    let points = flat_points(&heart_path());
    let start = Instant::now();
    let cover = stroke(&points, true, 3.0).unwrap();
    let shrunk = offset(&cover, -0.4, 2.0).unwrap();
    assert_fast("heart stroke 3 mm and offset -0.4 mm", start, 50.0);
    assert_eq!(cover.pieces.len(), 1);
    assert_canonical(&cover);
    assert_canonical(&shrunk);
    assert!(shrunk.area() < cover.area());
    assert!(shrunk.area() > cover.area() * 0.8);
}

fn star(center: Vec2, radius: f64, inner: f64, points: usize) -> Ring {
    (0..2 * points)
        .map(|i| {
            let (s, c) = ricuci_geom::sin_cos_deg(180.0 * i as f64 / points as f64);
            let r = if i % 2 == 0 { radius } else { radius * inner };
            v(center.x + r * c, center.y + r * s)
        })
        .collect()
}

#[test]
fn star_with_501_points_is_fast() {
    let _timed = timed();
    let ring = star(v(0.0, 0.0), 50.0, 0.4, 501);
    let start = Instant::now();
    let area = Area::from_rings(std::slice::from_ref(&ring), FillRule::NonZero).unwrap();
    assert_fast("star with 501 points", start, 200.0);
    assert_eq!(area.pieces.len(), 1);
    assert_eq!(area.vertex_count(), 1002);
    // Rounding to the grid moves each vertex by at most half a cell.
    assert!((area.area() - ring_area(&ring)).abs() < perimeter(&area) * GRID_MM);
    assert_canonical(&area);
}

/// A ring of `3 × wedges` nodes that returns to `center` between thin
/// wedges.
fn fan(center: Vec2, radius: f64, wedges: usize, turn: f64) -> Ring {
    let mut ring = Vec::with_capacity(3 * wedges);
    let step = 180.0 / wedges as f64;
    for i in 0..wedges {
        for k in [0.0, 0.5] {
            let (s, c) = ricuci_geom::sin_cos_deg(turn + step * (2.0 * i as f64 + k));
            if k == 0.0 {
                ring.push(center);
            }
            ring.push(v(center.x + radius * c, center.y + radius * s));
        }
    }
    ring
}

#[test]
fn fan_of_thin_wedges_is_bounded() {
    let _timed = timed();
    let ring = fan(v(0.0, 0.0), 50.0, 1666, 0.0);
    assert_eq!(ring.len(), 4998);
    let start = Instant::now();
    let result = Area::from_rings(&[ring], FillRule::NonZero);
    assert_fast("fan of 4998 nodes", start, 500.0);
    match result {
        Ok(area) => {
            assert_eq!(area.pieces.len(), 1666);
            assert_canonical(&area);
        }
        Err(error) => assert_eq!(error, BooleanError::TooComplex),
    }
    // Six fans around the same center.
    let rings: Vec<Ring> = (0..6)
        .map(|i| fan(v(0.0, 0.0), 50.0, 1666, f64::from(i) * 0.01))
        .collect();
    let start = Instant::now();
    let result = Area::from_rings(&rings, FillRule::NonZero);
    assert_fast("six fans", start, 2000.0);
    if let Err(error) = result {
        assert_eq!(error, BooleanError::TooComplex);
    }
}

#[test]
fn five_thousand_random_nodes_in_a_small_square_are_bounded() {
    let _timed = timed();
    let mut rng = Lcg(0x498c);
    let ring: Ring = (0..5_000)
        .map(|_| v(rng.next() * 5.0, rng.next() * 5.0))
        .collect();
    let start = Instant::now();
    let result = Area::from_rings(&[ring], FillRule::NonZero);
    assert_fast("5000 random nodes", start, 2000.0);
    match result {
        Ok(area) => assert_canonical(&area),
        Err(error) => assert_eq!(error, BooleanError::TooComplex),
    }
}

#[test]
fn zigzag_of_fifty_thousand_vertices_is_bounded() {
    let _timed = timed();
    let mut ring: Ring = (0..49_998)
        .map(|i| v(f64::from(i) * 0.02, if i % 2 == 0 { 0.0 } else { 20.0 }))
        .collect();
    ring.extend([v(49_997.0 * 0.02, -5.0), v(0.0, -5.0)]);
    let start = Instant::now();
    let result = Area::from_rings(&[ring], FillRule::NonZero);
    assert_fast("zigzag of 50000 vertices", start, 2000.0);
    match result {
        Ok(area) => {
            assert_eq!(area.pieces.len(), 1);
            assert_canonical(&area);
        }
        Err(error) => assert_eq!(error, BooleanError::TooComplex),
    }
}

#[test]
fn satin_spiral_converges() {
    let _timed = timed();
    // An Archimedean spiral whose band overlaps the next turn.
    for scale in [1.0, 8.0] {
        let points: Vec<Vec2> = (0..=400)
            .map(|i| {
                let t = f64::from(i);
                let (s, c) = ricuci_geom::sin_cos_deg(t * 9.0);
                let r = scale * (1.0 + t * 0.01);
                v(r * c, r * s)
            })
            .collect();
        let start = Instant::now();
        let cover = stroke(&points, false, scale * 0.6).unwrap();
        assert_fast(&format!("satin spiral ×{scale}"), start, 100.0);
        assert_canonical(&cover);
        assert!(!cover.is_empty());
    }
}

#[test]
fn large_nearby_boundaries_have_bounded_contact_time() {
    let _timed = timed();
    let make_area = |center| Area {
        pieces: vec![Piece {
            outer: circle(center, 50.0, 75_000),
            holes: vec![],
        }],
    };
    let a = make_area(v(0.0, 0.0));
    // 0.1 mm apart at the closest point.
    let b = make_area(v(100.1, 0.0));
    let start = Instant::now();
    assert!(!a.touches_or_overlaps(&b).unwrap());
    assert_fast("contact of two rings of 75,000 vertices", start, 1000.0);
    let c = make_area(v(99.9, 0.0));
    assert!(a.touches_or_overlaps(&c).unwrap());
}

/// Layouts with many components, long rays, deep nesting or many long
/// segments on one line: a result or `TooComplex`, within the time.
#[test]
fn pathological_layouts_are_bounded() {
    let _timed = timed();
    let mut cases: Vec<(&str, Vec<Ring>, Option<usize>)> = Vec::new();
    // A row of 25,000 small squares: one component each.
    let row = (0..25_000)
        .map(|i| square(f64::from(i) * 0.1, 0.0, 0.05))
        .collect();
    cases.push(("row of squares", row, Some(25_000)));
    // 25,000 stacked stripes, 100 mm long.
    let stripes = (0..25_000)
        .map(|i| {
            let y = f64::from(i) * 0.02;
            rect(0.0, y, 100.0 + f64::from(i % 7) * 0.01, y + 0.01)
        })
        .collect();
    cases.push(("stripes", stripes, Some(25_000)));
    // 12,500 concentric squares of alternating orientation.
    let concentric = (0..12_500)
        .map(|i| {
            let d = f64::from(i) * 0.01;
            let mut ring = rect(-200.0 + d, -200.0 + d, 200.0 - d, 200.0 - d);
            if i % 2 == 1 {
                ring.reverse();
            }
            ring
        })
        .collect();
    cases.push(("concentric squares", concentric, Some(6_250)));
    // A comb: 20,000 thin teeth crossing one bar.
    let mut comb: Vec<Ring> = (0..20_000)
        .map(|i| {
            let x = f64::from(i) * 0.01;
            rect(x, 0.0, x + 0.005, 100.0)
        })
        .collect();
    comb.push(rect(-1.0, 50.0, 250.0, 50.5));
    cases.push(("comb", comb, Some(1)));
    for (label, rings, pieces) in cases {
        let start = Instant::now();
        let result = Area::from_rings(&rings, FillRule::NonZero);
        assert_fast(label, start, 1000.0);
        match result {
            Ok(area) => assert_eq!(Some(area.pieces.len()), pieces, "{label}"),
            Err(error) => assert_eq!(error, BooleanError::TooComplex, "{label}"),
        }
    }
    // The union of two rings of 99,000 vertices each.
    let big = |x| Area {
        pieces: vec![Piece {
            outer: circle(v(x, 0.0), 100.0, 99_000),
            holes: vec![],
        }],
    };
    let start = Instant::now();
    let union = big(0.0).union(&big(30.0)).unwrap();
    assert_fast("union of two rings of 99,000 vertices", start, 1000.0);
    assert_eq!(union.pieces.len(), 1);
}

// Shared work budget (second round of the P6 security review, N4). Peaks
// are measured by a counting allocator: the bytes allocated and not yet
// freed by the whole test binary, from the start of the measured call. The
// measuring tests take `TIMED`; the other tests of the binary allocate a few
// megabytes at most.

/// The system allocator, counting the bytes in use and their peak.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(bytes: usize) {
    let now = IN_USE.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

#[allow(unsafe_code)]
// SAFETY: every method forwards to `System` with the arguments it received,
// so the contract of `GlobalAlloc` holds as it does for `System`; the
// counters are atomics and never touch the memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds the contract of `alloc` for `layout`.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            grew(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: `pointer` was allocated by `System` with `layout`.
        unsafe { System.dealloc(pointer, layout) };
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: `pointer` was allocated by `System` with `layout`, and the
        // caller upholds the contract of `realloc` for `new_size`.
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            if new_size >= layout.size() {
                grew(new_size - layout.size());
            } else {
                IN_USE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The result of `f` and the peak of the memory it added, bytes.
fn peak_of<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let base = IN_USE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let result = f();
    (result, PEAK.load(Ordering::Relaxed).saturating_sub(base))
}

const MB: f64 = 1_000_000.0;

/// A star of 1001 nodes, alternately 50 and 20 mm from the origin, turned
/// by `turn` degrees.
fn turned_star(turn: f64) -> Ring {
    (0..1001)
        .map(|i| {
            let (s, c) = ricuci_geom::sin_cos_deg(turn + 360.0 * f64::from(i) / 1001.0);
            let r = if i % 2 == 0 { 50.0 } else { 20.0 };
            v(r * c, r * s)
        })
        .collect()
}

/// `count` stars, each turned by 0.05° more than the previous one: the
/// added contours of a fill in the review (N4).
fn turned_stars(count: u32) -> Vec<Area> {
    (0..count)
        .map(|k| area_of(&[turned_star(0.05 * f64::from(k))]))
        .collect()
}

#[test]
fn union_all_of_49_turned_stars_runs_out_quickly() {
    let _timed = timed();
    let stars = turned_stars(49);
    let start = Instant::now();
    let (result, peak) = peak_of(|| Area::union_all(&stars));
    assert_fast("union_all of 49 stars of 1001 nodes", start, 1000.0);
    eprintln!("union_all of 49 stars: peak {:.1} MB", peak as f64 / MB);
    assert_eq!(result, Err(BooleanError::TooComplex));
    assert!((peak as f64) < 300.0 * MB, "{:.1} MB", peak as f64 / MB);
    // The same with a shared budget: all of it is spent.
    let mut work = Work::new(Work::DEFAULT_UNITS);
    assert_eq!(
        Area::union_all_within(&stars, &mut work),
        Err(BooleanError::TooComplex)
    );
    assert_eq!((work.spent(), work.left()), (Work::DEFAULT_UNITS, 0));
}

#[test]
fn union_all_of_10_turned_stars_is_fast() {
    let _timed = timed();
    let stars = turned_stars(10);
    let start = Instant::now();
    let (result, peak) = peak_of(|| Area::union_all(&stars));
    assert_fast("union_all of 10 stars of 1001 nodes", start, 1000.0);
    eprintln!("union_all of 10 stars: peak {:.1} MB", peak as f64 / MB);
    assert!((peak as f64) < 300.0 * MB, "{:.1} MB", peak as f64 / MB);
    match result {
        Ok(union) => {
            assert_eq!(union.pieces.len(), 1);
            assert_canonical(&union);
            for star in &stars {
                assert!(union.area() >= star.area());
            }
        }
        Err(error) => assert_eq!(error, BooleanError::TooComplex),
    }
}

#[test]
fn union_all_of_one_or_no_area() {
    assert!(Area::union_all(&[]).unwrap().is_empty());
    // One area is made canonical, as before the balanced tree.
    let mut reversed = square(0.0, 0.0, 2.0);
    reversed.reverse();
    let one = Area {
        pieces: vec![Piece {
            outer: reversed,
            holes: vec![],
        }],
    };
    assert_eq!(
        Area::union_all(&[one]).unwrap(),
        area_of(&[square(0.0, 0.0, 2.0)])
    );
    // Three disjoint squares, in pieces order.
    let squares: Vec<Area> = (0..3)
        .map(|i| area_of(&[square(f64::from(i) * 3.0, 0.0, 1.0)]))
        .collect();
    let union = Area::union_all(&squares).unwrap();
    assert_eq!(union.pieces.len(), 3);
    assert_eq!(union.area(), 3.0);
}

#[test]
fn two_operations_share_one_small_budget() {
    let a = area_of(&[circle(v(0.0, 0.0), 50.0, 2000)]);
    let b = area_of(&[circle(v(10.0, 0.0), 50.0, 2000)]);
    // What each operation costs alone, with the result of today.
    let mut alone = Work::new(Work::DEFAULT_UNITS);
    let union = a.union_within(&b, &mut alone).unwrap();
    let union_units = alone.spent();
    assert_eq!(union, a.union(&b).unwrap());
    let mut alone = Work::new(Work::DEFAULT_UNITS);
    let inter = a.intersection_within(&b, &mut alone).unwrap();
    let inter_units = alone.spent();
    assert_eq!(inter, a.intersection(&b).unwrap());
    assert!(union_units > 0 && inter_units > 0);

    // Enough for both, exactly: the second spends what the first left.
    let mut work = Work::new(union_units + inter_units);
    assert_eq!(a.union_within(&b, &mut work).unwrap(), union);
    assert_eq!(work.left(), inter_units);
    assert_eq!(a.intersection_within(&b, &mut work).unwrap(), inter);
    assert_eq!((work.spent(), work.left()), (union_units + inter_units, 0));

    // Enough for either alone, not for both: the second runs out, and the
    // budget stays spent.
    let small = union_units.max(inter_units);
    let mut work = Work::new(small);
    assert_eq!(a.union_within(&b, &mut work).unwrap(), union);
    assert_eq!(
        a.intersection_within(&b, &mut work),
        Err(BooleanError::TooComplex)
    );
    assert_eq!((work.spent(), work.left()), (small, 0));
    assert_eq!(
        a.difference_within(&b, &mut work),
        Err(BooleanError::TooComplex)
    );
    assert_eq!(
        a.intersection_within(&b, &mut Work::new(small)).unwrap(),
        inter
    );
}

#[test]
fn invalid_input_spends_nothing() {
    let mut work = Work::new(1000);
    let nan = vec![v(0.0, 0.0), v(f64::NAN, 0.0), v(0.0, 1.0)];
    assert_eq!(
        Area::from_rings_within(&[nan], FillRule::NonZero, &mut work),
        Err(BooleanError::OutOfRange)
    );
    let many = vec![v(0.0, 0.0); MAX_BOOLEAN_VERTICES + 1];
    assert_eq!(
        Area::from_rings_within(&[many], FillRule::NonZero, &mut work),
        Err(BooleanError::TooManyVertices)
    );
    let a = area_of(&[square(0.0, 0.0, 1.0)]);
    assert_eq!(
        offset_within(&a, f64::NAN, 2.0, &mut work),
        Err(BooleanError::OutOfRange)
    );
    assert_eq!(work.spent(), 0);
    // An empty budget refuses any work.
    assert_eq!(
        a.union_within(&a, &mut Work::new(0)),
        Err(BooleanError::TooComplex)
    );
}

/// Inputs whose memory grows faster than their work: a grid of crossing
/// bars (two fragments per crossing) and random long edges. Work alone let
/// the grid reach 245 MB; the memory charges stop both near 150 MB at most.
#[test]
fn memory_stays_bounded_when_the_budget_runs_out() {
    let _timed = timed();
    let mut bars: Vec<Ring> = (0..300)
        .map(|i| {
            let x = f64::from(i) * 0.5;
            rect(x, 0.0, x + 0.2, 150.0)
        })
        .collect();
    bars.extend((0..300).map(|i| {
        let y = f64::from(i) * 0.5;
        rect(0.0, y, 150.0, y + 0.2)
    }));
    let mut rng = Lcg(0x77 + 1500);
    let random: Ring = (0..1500)
        .map(|_| v(rng.next() * 100.0, rng.next() * 100.0))
        .collect();
    for (label, rings) in [
        ("300 × 300 bars", bars),
        ("1500 random edges", vec![random]),
    ] {
        let start = Instant::now();
        let mut work = Work::new(Work::DEFAULT_UNITS);
        let (result, peak) =
            peak_of(|| Area::from_rings_within(&rings, FillRule::NonZero, &mut work));
        assert_fast(label, start, 1000.0);
        eprintln!("{label}: peak {:.1} MB", peak as f64 / MB);
        assert_eq!(result, Err(BooleanError::TooComplex), "{label}");
        assert_eq!(work.left(), 0);
        assert!(
            (peak as f64) < 300.0 * MB,
            "{label}: {:.1} MB",
            peak as f64 / MB
        );
    }
}

/// Every `_within` variant on one budget: the editor's heart, its satin
/// cover, the shrink of the cover, a contact test and a union.
fn heart_steps(work: &mut Work) -> (Area, Area, bool) {
    let ring = flat_points(&heart_path());
    let heart =
        Area::from_rings_within(std::slice::from_ref(&ring), FillRule::NonZero, work).unwrap();
    let cover = stroke_within(&ring, true, 3.0, work).unwrap();
    let shrunk = offset_within(&cover, -0.4, 2.0, work).unwrap();
    let touches = heart.touches_or_overlaps_within(&shrunk, work).unwrap();
    let union = Area::union_all_within(&[heart, cover, shrunk.clone()], work).unwrap();
    (shrunk, union, touches)
}

/// Units of `heart_steps`, fixed like the hash above: a change of the
/// charges changes where a document runs out of budget, so it changes on
/// purpose only. It was 5 580 993 before P9 (ADR 0030): a shrink snaps the
/// shared sides of its bands once and leaves out the outer halves that cannot
/// change it, so it costs less. The geometry is the same, bit for bit.
const HEART_UNITS: u64 = 3_498_710;

#[test]
fn spent_units_depend_only_on_the_input() {
    let mut first = Work::new(Work::DEFAULT_UNITS);
    let one = heart_steps(&mut first);
    let mut second = Work::new(Work::DEFAULT_UNITS);
    let two = heart_steps(&mut second);
    assert_eq!(one, two);
    assert_eq!(first.spent(), second.spent());
    assert_eq!(first.spent() + first.left(), Work::DEFAULT_UNITS);
    eprintln!("heart steps: {} units", first.spent());
    assert_eq!(first.spent(), HEART_UNITS);
    // The shapes of the editor use about 1 % of the budget of one operation:
    // here seven operations.
    assert!(first.spent() < Work::DEFAULT_UNITS / 10);
    assert!(one.2);
    // The same results as the functions with a budget each.
    let ring = flat_points(&heart_path());
    let cover = stroke(&ring, true, 3.0).unwrap();
    assert_eq!(one.0, offset(&cover, -0.4, 2.0).unwrap());
    // The same input again gives the same units.
    let stars = turned_stars(10);
    let units = |areas: &[Area]| {
        let mut work = Work::new(Work::DEFAULT_UNITS);
        let result = Area::union_all_within(areas, &mut work);
        (result, work.spent())
    };
    assert_eq!(units(&stars), units(&stars));
}

/// A contour of 20 000 vertices shrinks within the budget of one operation.
#[test]
fn shrink_of_twenty_thousand_vertices_fits_one_budget() {
    let _timed = timed();
    let vertices = if cfg!(debug_assertions) {
        5_000
    } else {
        20_000
    };
    let area = area_of(&[circle(v(3.0, -2.0), 60.0, vertices)]);
    let start = Instant::now();
    let mut work = Work::new(Work::DEFAULT_UNITS);
    let shrunk = offset_within(&area, -0.4, 2.0, &mut work).unwrap();
    assert_fast("shrink of 20 000 vertices", start, 2_000.0);
    eprintln!("shrink of {vertices} vertices: {} units", work.spent());
    assert_canonical(&shrunk);
    let expected = std::f64::consts::PI * 59.6 * 59.6;
    assert!((shrunk.area() - expected).abs() < 1.0, "{}", shrunk.area());
}
