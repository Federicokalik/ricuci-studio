// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fill of concave regions and regions with holes, in zones (ADR 0017,
//! point 5). Written by the coordinator before slice Z: they are the
//! contract. Slice Z removes the `#[ignore]` marks and fixes the hashes.
//! The tolerances against PE-DESIGN come from the samples 50 and 51 (S1) in
//! `tests/samples.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::metrics::fnv1a;
use ricuci_geom::{Path, Region, Seg, Vec2, flatten, sin_cos_deg};
use ricuci_stitch::{FillParams, Kind, StitchError, StitchPoint, fill};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// The squared «C» of sample 50: 60 × 60 mm, arms 20 mm thick, opening on
/// the right.
fn c_shape() -> Region {
    Region::new(Path::polygon(&[
        v(0.0, 0.0),
        v(60.0, 0.0),
        v(60.0, 20.0),
        v(20.0, 20.0),
        v(20.0, 40.0),
        v(60.0, 40.0),
        v(60.0, 60.0),
        v(0.0, 60.0),
    ]))
}

/// The donut of sample 51: Ø 60 mm with a concentric hole of Ø 30 mm.
fn donut() -> Region {
    Region {
        outer: Path::ellipse(Vec2::ZERO, 30.0, 30.0),
        holes: vec![Path::ellipse(Vec2::ZERO, 15.0, 15.0)],
    }
}

/// A five-pointed star, 50 mm across.
fn star() -> Region {
    let points: Vec<Vec2> = (0..10)
        .map(|i| {
            let r = if i % 2 == 0 { 25.0 } else { 10.0 };
            let (s, c) = sin_cos_deg(90.0 - 36.0 * f64::from(i));
            v(r * c, r * s)
        })
        .collect();
    Region::new(Path::polygon(&points))
}

/// A heart about 50 × 45 mm, with a notch at the top.
fn heart() -> Region {
    Region::new(Path {
        start: v(0.0, -22.0),
        segs: vec![
            Seg::Cubic(v(-10.0, -12.0), v(-25.0, -2.0), v(-25.0, 10.0)),
            Seg::Cubic(v(-25.0, 20.0), v(-15.0, 24.0), v(-8.0, 22.0)),
            Seg::Cubic(v(-3.0, 21.0), v(0.0, 17.0), v(0.0, 14.0)),
            Seg::Cubic(v(0.0, 17.0), v(3.0, 21.0), v(8.0, 22.0)),
            Seg::Cubic(v(15.0, 24.0), v(25.0, 20.0), v(25.0, 10.0)),
            Seg::Cubic(v(25.0, -2.0), v(10.0, -12.0), v(0.0, -22.0)),
        ],
        closed: true,
    })
}

fn ring(path: &Path) -> Vec<Vec2> {
    flatten(path, 0.01)
        .unwrap()
        .into_iter()
        .map(|v| v.point)
        .collect()
}

fn ring_contains(ring: &[Vec2], p: Vec2) -> bool {
    let n = ring.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) > p.x {
            inside = !inside;
        }
    }
    inside
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

fn boundary_distance(rings: &[Vec<Vec2>], p: Vec2) -> f64 {
    rings
        .iter()
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
        .map(|(a, b)| segment_distance(p, a, b))
        .fold(f64::INFINITY, f64::min)
}

/// Model point (mm, y up) of a record.
fn model(p: StitchPoint) -> Vec2 {
    v(f64::from(p.x) / 10.0, -f64::from(p.y) / 10.0)
}

struct Geometry {
    outer: Vec<Vec2>,
    holes: Vec<Vec<Vec2>>,
}

impl Geometry {
    fn of(region: &Region) -> Self {
        Self {
            outer: ring(&region.outer),
            holes: region.holes.iter().map(ring).collect(),
        }
    }

    fn inside(&self, p: Vec2) -> bool {
        ring_contains(&self.outer, p) && !self.holes.iter().any(|h| ring_contains(h, p))
    }

    fn rings(&self) -> Vec<Vec<Vec2>> {
        std::iter::once(self.outer.clone())
            .chain(self.holes.iter().cloned())
            .collect()
    }

    /// Inside, or within `tolerance` mm of the boundary.
    fn near(&self, p: Vec2, tolerance: f64) -> bool {
        self.inside(p) || boundary_distance(&self.rings(), p) <= tolerance
    }
}

/// Every needle point is inside the region, within the pull compensation
/// plus the 0.1 mm grid.
fn assert_inside(name: &str, region: &Region, points: &[StitchPoint], params: &FillParams) {
    let geometry = Geometry::of(region);
    let tolerance = params.pull_comp + 0.08;
    for (i, p) in points.iter().enumerate() {
        if p.kind == Kind::Stitch {
            assert!(
                geometry.near(model(*p), tolerance),
                "{name}: stitch {i} at {:?} outside the region",
                model(*p)
            );
        }
    }
}

/// Only the entry jump, no trim: a connected piece is sewn in one go.
fn assert_no_jump(name: &str, points: &[StitchPoint]) {
    assert_eq!(points[0].kind, Kind::Jump, "{name}: entry jump");
    let jumps = points.iter().filter(|p| p.kind == Kind::Jump).count();
    let trims = points.iter().filter(|p| p.kind == Kind::Trim).count();
    assert_eq!((jumps, trims), (1, 0), "{name}: jumps and trims");
}

/// Every point of a 2 mm grid at least 1 mm inside the region lies within
/// 0.25 mm of a stitch: no row is missing.
fn assert_covered(name: &str, region: &Region, points: &[StitchPoint]) {
    let geometry = Geometry::of(region);
    let rings = geometry.rings();
    let stitches: Vec<Vec2> = points.iter().map(|p| model(*p)).collect();
    let (mut lo, mut hi) = (geometry.outer[0], geometry.outer[0]);
    for p in &geometry.outer {
        lo = v(lo.x.min(p.x), lo.y.min(p.y));
        hi = v(hi.x.max(p.x), hi.y.max(p.y));
    }
    let mut y = lo.y + 1.0;
    while y < hi.y {
        let mut x = lo.x + 1.0;
        while x < hi.x {
            let p = v(x, y);
            if geometry.inside(p) && boundary_distance(&rings, p) >= 1.0 {
                let nearest = stitches
                    .windows(2)
                    .map(|w| segment_distance(p, w[0], w[1]))
                    .fold(f64::INFINITY, f64::min);
                assert!(nearest <= 0.25, "{name}: {p:?} not covered ({nearest} mm)");
            }
            x += 2.0;
        }
        y += 2.0;
    }
}

fn check(name: &str, region: &Region, params: &FillParams) -> Vec<StitchPoint> {
    let points = fill(region, params).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_inside(name, region, &points, params);
    assert_no_jump(name, &points);
    assert_covered(name, region, &points);
    points
}

#[test]
fn c_shape_is_filled_in_zones() {
    let with_underlay = check("C", &c_shape(), &FillParams::default());
    let off = FillParams {
        underlay: false,
        ..FillParams::default()
    };
    let without_underlay = check("C without underlay", &c_shape(), &off);
    assert!(with_underlay.len() > without_underlay.len());
    for angle in [0.0, 90.0, 135.0] {
        let params = FillParams {
            angle_deg: angle,
            ..FillParams::default()
        };
        check(&format!("C at {angle}°"), &c_shape(), &params);
    }
}

#[test]
fn donut_keeps_its_hole() {
    let points = check("donut", &donut(), &FillParams::default());
    // No needle inside the hole, 0.1 mm from its edge.
    for p in &points {
        let r = model(*p).length();
        assert!(
            r >= 15.0 - 0.1 || p.kind != Kind::Stitch,
            "stitch at r = {r}"
        );
    }
    // The orientation of the hole does not matter.
    let mut reversed = donut();
    let hole = ring(&reversed.holes[0]);
    reversed.holes[0] = Path::polygon(&hole.iter().rev().copied().collect::<Vec<_>>());
    let mut forward = donut();
    forward.holes[0] = Path::polygon(&hole);
    assert_eq!(
        fill(&reversed, &FillParams::default()).unwrap(),
        fill(&forward, &FillParams::default()).unwrap()
    );
}

#[test]
fn star_and_heart_are_filled() {
    check("star", &star(), &FillParams::default());
    check("heart", &heart(), &FillParams::default());
    let compensated = FillParams {
        pull_comp: 0.3,
        ..FillParams::default()
    };
    check("star with compensation", &star(), &compensated);
}

#[test]
fn several_holes_and_a_thin_bridge() {
    let region = Region {
        outer: Path::rect(v(0.0, 0.0), v(60.0, 30.0)),
        holes: vec![
            Path::rect(v(5.0, 5.0), v(25.0, 25.0)),
            Path::ellipse(v(42.0, 15.0), 8.0, 8.0),
        ],
    };
    check("two holes", &region, &FillParams::default());
}

#[test]
fn last_row_at_90_degrees_reaches_the_edge() {
    // P2, «Resta aperto»: the last row stopped 0.2 mm before the edge.
    let params = FillParams {
        angle_deg: 90.0,
        ..FillParams::default()
    };
    let rect = Region::new(Path::rect(v(-15.0, -10.0), v(15.0, 10.0)));
    let points = fill(&rect, &params).unwrap();
    let xs = points
        .iter()
        .filter(|p| p.kind == Kind::Stitch)
        .map(|p| p.x);
    let (min, max) = xs.fold((i32::MAX, i32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
    assert_eq!(max - min, 300, "width in 0.1 mm");
}

/// Since P6 Z2: the travel runs only along the rings or inside unsewn
/// zones, the underlay contour is the inset of the zone by rows, the object
/// ends at its last row. Records, before and after: C 4993 → 4910, donut
/// 4826 → 4159, star 1883 → 1657, heart 3137 → 2632; the same zones, the
/// extent within 0.3 mm.
const EXPECTED: [(&str, u64); 4] = [
    ("C", 0x2435_b25c_d521_97b2),
    ("donut", 0x1ad7_45d8_994b_d233),
    ("star", 0x613b_51da_7a93_6245),
    ("heart", 0x5c5f_5317_6e37_30f5),
];

#[test]
fn zone_fills_are_deterministic() {
    let regions = [c_shape(), donut(), star(), heart()];
    for ((name, expected), region) in EXPECTED.iter().zip(&regions) {
        let a = fill(region, &FillParams::default()).unwrap();
        assert_eq!(a, fill(region, &FillParams::default()).unwrap(), "{name}");
        assert_eq!(fnv1a(&a), *expected, "{name}");
    }
}

/// Ellipse 120 × 80 mm with `count` round holes of radius 6 mm, on a grid of
/// 6 columns and up to 3 rows, 18 mm apart.
fn ellipse_with_holes(count: usize) -> Region {
    let holes = (0..count)
        .map(|i| {
            let column = (i % 6) as f64;
            let row = (i / 6) as f64;
            Path::ellipse(v(-45.0 + 18.0 * column, -16.0 + 16.0 * row), 6.0, 6.0)
        })
        .collect();
    Region {
        outer: Path::ellipse(Vec2::ZERO, 60.0, 40.0),
        holes,
    }
}

/// Square of 100 mm with 8 × 8 holes, each a 16-sided polygon of radius 4 mm.
fn square_with_polygon_holes() -> Region {
    let holes = (0..64)
        .map(|i| {
            let center = v(
                6.25 + 12.5 * f64::from(i % 8),
                6.25 + 12.5 * f64::from(i / 8),
            );
            let points: Vec<Vec2> = (0..16)
                .map(|k| {
                    let (s, c) = sin_cos_deg(22.5 * f64::from(k));
                    center + v(4.0 * c, 4.0 * s)
                })
                .collect();
            Path::polygon(&points)
        })
        .collect();
    Region {
        outer: Path::rect(v(0.0, 0.0), v(100.0, 100.0)),
        holes,
    }
}

/// A comb of 1249 teeth, 4996 nodes: teeth `width` mm wide and 10 mm long,
/// `width` mm apart, on a back 5 mm high. The outer sides of the first and
/// the last tooth close the back.
fn comb(width: f64) -> Region {
    let mut points = Vec::with_capacity(4 * 1249);
    for i in 0..1249 {
        let x = 2.0 * width * f64::from(i);
        points.push(v(x, if i == 0 { 0.0 } else { 5.0 }));
        points.push(v(x, 15.0));
        points.push(v(x + width, 15.0));
        points.push(v(x + width, if i == 1248 { 0.0 } else { 5.0 }));
    }
    Region::new(Path::polygon(&points))
}

/// Run `fill` and check the time limit in release builds.
fn timed(name: &str, region: &Region, limit_ms: u128) -> Vec<StitchPoint> {
    let start = std::time::Instant::now();
    let points = fill(region, &FillParams::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
    let elapsed = start.elapsed().as_millis();
    eprintln!("{name}: {} points in {elapsed} ms", points.len());
    if !cfg!(debug_assertions) {
        assert!(
            elapsed < limit_ms,
            "{name}: {elapsed} ms, limit {limit_ms} ms"
        );
    }
    points
}

#[test]
fn many_holes_are_fast() {
    for count in [1, 3, 8, 18] {
        let region = ellipse_with_holes(count);
        let points = timed(&format!("ellipse with {count} holes"), &region, 500);
        assert_inside(
            "ellipse with holes",
            &region,
            &points,
            &FillParams::default(),
        );
        assert_no_jump("ellipse with holes", &points);
    }
    let square = square_with_polygon_holes();
    let points = timed("square with 8 × 8 holes", &square, 1000);
    assert_inside(
        "square with holes",
        &square,
        &points,
        &FillParams::default(),
    );
    assert_no_jump("square with holes", &points);
}

#[test]
fn comb_is_fast() {
    // Teeth of 0.25 mm: one zone per tooth. Teeth of 0.1 mm are thinner
    // than the row spacing: the zones zigzag across the teeth.
    for width in [0.25, 0.1] {
        let points = timed(
            &format!("comb with teeth of {width} mm"),
            &comb(width),
            1000,
        );
        assert_no_jump("comb", &points);
    }
}

/// A strip 10 mm wide and 2000 mm high with a notch 3 × 2 mm in its right
/// side, half way up.
fn tall_strip_with_notch() -> Region {
    Region::new(Path::polygon(&[
        v(0.0, -1000.0),
        v(10.0, -1000.0),
        v(10.0, -1.0),
        v(7.0, -1.0),
        v(7.0, 1.0),
        v(10.0, 1.0),
        v(10.0, 1000.0),
        v(0.0, 1000.0),
    ]))
}

/// The same strip, without the notch, with a round hole of radius 2 mm.
fn tall_strip_with_hole() -> Region {
    Region {
        outer: Path::rect(v(0.0, -1000.0), v(10.0, 1000.0)),
        holes: vec![Path::ellipse(v(5.0, 0.0), 2.0, 2.0)],
    }
}

/// Parameters for the tall strips. With the defaults the estimate of `fill`
/// refuses a strip 2000 mm high before any work (4.5 M stitches). Rows
/// across the strip at the default density, with long stitches, pass it and
/// give the longest zone sides: 9000 rows, on both sides of the notch or the
/// hole.
fn tall_params(angle_deg: f64) -> FillParams {
    FillParams {
        angle_deg,
        pitch: 25.0,
        underlay_spacing: 10.0,
        ..FillParams::default()
    }
}

/// Review N7 / R2 (third round): the contour of the underlay of a zone is
/// fitted in a time linear in the rows. A strip of 2000 mm with a notch or a
/// hole cost about 1 s with the underlay, 0.03 s without.
#[test]
fn tall_strips_are_fast() {
    for (name, region) in [
        ("strip with a notch", tall_strip_with_notch()),
        ("strip with a hole", tall_strip_with_hole()),
    ] {
        for angle in [0.0, 45.0, 90.0] {
            let params = tall_params(angle);
            let name = format!("{name} at {angle}°");
            let start = std::time::Instant::now();
            let points = fill(&region, &params).unwrap_or_else(|e| panic!("{name}: {e}"));
            let elapsed = start.elapsed().as_millis();
            eprintln!("{name}: {} points in {elapsed} ms", points.len());
            if !cfg!(debug_assertions) {
                assert!(elapsed < 50, "{name}: {elapsed} ms, limit 50 ms");
            }
            assert_inside(&name, &region, &points, &params);
            assert_no_jump(&name, &points);
        }
    }
}

/// Forty such fills, as in a small file that the review built: less than
/// 2 s in all, where they cost 50 s.
#[test]
fn forty_tall_strips_are_fast() {
    let regions = [tall_strip_with_notch(), tall_strip_with_hole()];
    let start = std::time::Instant::now();
    for i in 0..40 {
        fill(&regions[i % 2], &tall_params(0.0)).unwrap();
    }
    let elapsed = start.elapsed().as_millis();
    eprintln!("forty tall strips: {elapsed} ms");
    if !cfg!(debug_assertions) {
        assert!(elapsed < 2000, "forty tall strips: {elapsed} ms");
    }
}

/// A convex polygon of 6000 vertices on a circle of 100 mm.
fn polygon_6000() -> Region {
    let points: Vec<Vec2> = (0..6000)
        .map(|k| {
            let (s, c) = sin_cos_deg(f64::from(k) * 0.06);
            v(100.0 * c, 100.0 * s)
        })
        .collect();
    Region::new(Path::polygon(&points))
}

/// A square of 96 mm with 24 × 24 square holes of 1.6 mm.
fn square_with_576_holes() -> Region {
    let holes = (0..576)
        .map(|i| {
            let c = v(2.0 + 4.0 * f64::from(i % 24), 2.0 + 4.0 * f64::from(i / 24));
            Path::rect(c - v(0.8, 0.8), c + v(0.8, 0.8))
        })
        .collect();
    Region {
        outer: Path::rect(v(0.0, 0.0), v(96.0, 96.0)),
        holes,
    }
}

/// Review R2 (third round): every fill has a limit of work, counted in units
/// that depend only on the shape and the parameters. Past it the fill has no
/// points, within a few hundred milliseconds. The convex polygon of 6000
/// vertices was past it too, because every inset checked every vertex against
/// every edge. Since P9 (ADR 0030, point 3) the inset of a large convex
/// polygon is no longer quadratic: the polygon has its points, in the same
/// time limit.
#[test]
fn heavy_fills_stop_early() {
    for (name, region, sewn) in [
        ("convex polygon of 6000 vertices", polygon_6000(), true),
        ("square with 24 × 24 holes", square_with_576_holes(), false),
    ] {
        let start = std::time::Instant::now();
        let result = fill(&region, &FillParams::default());
        let elapsed = start.elapsed().as_millis();
        eprintln!(
            "{name}: {:?} in {elapsed} ms",
            result.as_ref().map(Vec::len)
        );
        if sewn {
            assert!(result.is_ok_and(|points| !points.is_empty()), "{name}");
        } else {
            assert_eq!(result, Err(StitchError::TooLarge), "{name}");
        }
        if !cfg!(debug_assertions) {
            assert!(elapsed < 300, "{name}: {elapsed} ms, limit 300 ms");
        }
    }
}
