// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shapes of thousands of vertices (ADR 0030, points 3–4): a convex fill of
//! 20 000 vertices stays within the work budget and is fast.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use ricuci_stitch::{FillParams, Kind, Path, Region, StitchPoint, Vec2, fill};

/// A circle of radius `r` mm as a polygon of `n` vertices.
fn circle(r: f64, n: usize) -> Region {
    let points: Vec<_> = (0..n)
        .map(|i| {
            let (sin, cos) = ricuci_geom::sin_cos_deg(360.0 * i as f64 / n as f64);
            Vec2::new(r * cos, r * sin)
        })
        .collect();
    Region::new(Path::polygon(&points))
}

/// Distance of a stitch from the origin, mm.
fn radius(s: &StitchPoint) -> f64 {
    Vec2::new(f64::from(s.x), f64::from(s.y)).length() / 10.0
}

#[test]
fn a_fill_of_twenty_thousand_vertices_has_stitches() {
    let region = circle(60.0, 20_000);
    let start = Instant::now();
    let stitches = fill(&region, &FillParams::default()).expect("within the work budget");
    let elapsed = start.elapsed();
    eprintln!("circle 20000: {elapsed:?}");
    assert!(!stitches.is_empty());
    for s in &stitches {
        assert!(radius(s) <= 60.5, "{s:?} outside the circle");
    }
    assert!(elapsed.as_secs_f64() < 10.0, "{elapsed:?}");
    assert_eq!(
        fill(&region, &FillParams::default()).unwrap(),
        stitches,
        "deterministic"
    );
}

#[test]
fn a_fill_of_eight_thousand_vertices_with_a_hole_has_stitches() {
    let mut region = circle(60.0, 8_000);
    region.holes.push(circle(20.0, 4_000).outer);
    let stitches = fill(&region, &FillParams::default()).expect("within the work budget");
    assert!(!stitches.is_empty());
    for s in stitches.iter().filter(|s| s.kind == Kind::Stitch) {
        let d = radius(s);
        assert!((19.5..=60.5).contains(&d), "{s:?}");
    }
}

#[test]
fn fifty_thousand_vertices_finish_within_the_budget() {
    let region = circle(60.0, 50_000);
    let start = Instant::now();
    let result = fill(&region, &FillParams::default());
    let elapsed = start.elapsed();
    eprintln!(
        "circle 50000: {elapsed:?}, {:?}",
        result.as_ref().map(Vec::len)
    );
    if !cfg!(debug_assertions) {
        assert!(elapsed.as_millis() < 1_000, "{elapsed:?}");
    }
    assert!(result.is_ok() || matches!(result, Err(ricuci_stitch::StitchError::TooLarge)));
}
