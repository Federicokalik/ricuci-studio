// SPDX-License-Identifier: AGPL-3.0-or-later

//! Appliqué passes and the blanket stitch (ADR 0020, point 3). Written by
//! the coordinator in W0; slice S fixed the hashes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::metrics::fnv1a;
use ricuci_geom::{Path, Region, Vec2};
use ricuci_stitch::{
    APPLIQUE_WORK, AppliqueBorder, AppliqueMethod, AppliqueParams, BlanketParams, Kind,
    StitchError, StitchPoint, applique, applique_within, blanket,
};

fn square() -> Region {
    Region::new(Path::polygon(&[
        Vec2::new(-15.0, -15.0),
        Vec2::new(15.0, -15.0),
        Vec2::new(15.0, 15.0),
        Vec2::new(-15.0, 15.0),
    ]))
}

fn params(method: AppliqueMethod, border: AppliqueBorder) -> AppliqueParams {
    AppliqueParams {
        method,
        border,
        ..AppliqueParams::default()
    }
}

/// Positions of the stops, as indices in the records.
fn stops(points: &[StitchPoint]) -> Vec<usize> {
    points
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind == Kind::Stop)
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn trimmed_in_the_hoop_has_two_stops_between_three_passes() {
    for border in [
        AppliqueBorder::Satin,
        AppliqueBorder::Blanket,
        AppliqueBorder::Zigzag,
    ] {
        let points = applique(&square(), &params(AppliqueMethod::TrimInHoop, border)).unwrap();
        let at = stops(&points);
        assert_eq!(at.len(), 2, "{border:?}");
        assert!(at[0] > 10 && at[1] > at[0] + 10 && points.len() > at[1] + 10);
        assert_eq!(points[0].kind, Kind::Jump, "{border:?}");
        assert!(
            points[1..]
                .iter()
                .all(|p| !matches!(p.kind, Kind::Jump | Kind::Trim)),
            "{border:?}"
        );
    }
}

#[test]
fn a_precut_piece_has_one_stop() {
    let points = applique(
        &square(),
        &params(AppliqueMethod::PreCut, AppliqueBorder::Satin),
    )
    .unwrap();
    assert_eq!(stops(&points).len(), 1);
}

#[test]
fn the_passes_stay_on_the_contour() {
    // Every record within the border's half width (+ 0.2 mm) of the square.
    let points = applique(
        &square(),
        &params(AppliqueMethod::TrimInHoop, AppliqueBorder::Satin),
    )
    .unwrap();
    for p in &points {
        let q = p.to_mm();
        let d = (15.0 - q.x.abs()).abs().min((15.0 - q.y.abs()).abs());
        assert!(d <= 1.5 + 0.2, "{q:?}");
    }
}

#[test]
fn blanket_teeth_point_left_of_the_direction() {
    // A straight line along +x: the teeth go to +y.
    let line = Path {
        start: Vec2::ZERO,
        segs: vec![ricuci_geom::Seg::Line(Vec2::new(20.0, 0.0))],
        closed: false,
    };
    let points = blanket(&line, &BlanketParams::default()).unwrap();
    let max_y = points.iter().map(|p| p.to_mm().y).fold(f64::MIN, f64::max);
    let min_y = points.iter().map(|p| p.to_mm().y).fold(f64::MAX, f64::min);
    assert!((max_y - 3.0).abs() < 0.11, "{max_y}");
    assert!(min_y > -0.11, "{min_y}");
}

/// Hashes of the square with each method and border; slice S wrote them.
const SQUARE: [u64; 4] = [
    0xcc4f_0932_cf50_ddd7,
    0xc792_3c55_4d49_58cf,
    0x2a17_8b61_5951_b9c7,
    0x9afc_d12b_26cd_ce24,
];

#[test]
fn appliques_have_fixed_hashes() {
    let cases = [
        params(AppliqueMethod::TrimInHoop, AppliqueBorder::Satin),
        params(AppliqueMethod::TrimInHoop, AppliqueBorder::Blanket),
        params(AppliqueMethod::TrimInHoop, AppliqueBorder::Zigzag),
        params(AppliqueMethod::PreCut, AppliqueBorder::Satin),
    ];
    for (p, expected) in cases.iter().zip(SQUARE) {
        assert_eq!(fnv1a(&applique(&square(), p).unwrap()), expected, "{p:?}");
    }
}

/// A closed ring of `nodes` corners between two radii.
fn star(outer: f64, inner: f64, nodes: u32) -> Region {
    let points: Vec<Vec2> = (0..nodes)
        .map(|i| {
            let (sin, cos) = ricuci_geom::sin_cos_deg(360.0 * f64::from(i) / f64::from(nodes));
            let r = if i % 2 == 0 { outer } else { inner };
            Vec2::new(cos * r, sin * r)
        })
        .collect();
    Region::new(Path::polygon(&points))
}

/// The work of an appliqué does not depend on what is left, and one unit
/// less stops it (ADR 0018).
#[test]
fn an_applique_takes_the_same_work_every_time() {
    let params = AppliqueParams::default();
    for region in [star(20.0, 15.0, 12), star(20.0, 19.0, 400)] {
        let (full, work) = applique_within(&region, &params, APPLIQUE_WORK);
        assert!(full.is_ok() && work > 0);
        assert_eq!(applique(&region, &params), full);
        assert_eq!(
            applique_within(&region, &params, work - 1),
            (Err(StitchError::TooLarge), work - 1)
        );
    }
}

/// Thousands of teeth cost no more than a few hundredths of a second.
#[test]
fn a_detailed_contour_is_bounded() {
    let params = AppliqueParams::default();
    for inner in [80.0, 79.0, 60.0] {
        let start = std::time::Instant::now();
        let (result, work) = applique_within(&star(80.0, inner, 5000), &params, APPLIQUE_WORK);
        let elapsed = start.elapsed();
        eprintln!(
            "{inner}: {elapsed:?}, {work} units, {:?}",
            result.map(|p| p.len())
        );
        assert!(work < APPLIQUE_WORK / 5, "{inner}: {work}");
    }
}

#[test]
fn stitches_stay_in_the_range_of_the_engine() {
    let edge = |x: f64| Region::new(Path::rect(Vec2::new(0.0, 0.0), Vec2::new(x, 20.0)));
    for border in [AppliqueBorder::Satin, AppliqueBorder::Zigzag] {
        let params = AppliqueParams {
            border,
            ..AppliqueParams::default()
        };
        assert!(applique(&edge(1990.0), &params).is_ok());
        assert_eq!(applique(&edge(2000.0), &params), Err(StitchError::TooLarge));
    }
    let line = Path::polyline(&[Vec2::ZERO, Vec2::new(50.0, 0.0)]);
    let width = |width: f64| {
        let params = BlanketParams {
            width,
            ..BlanketParams::default()
        };
        blanket(&line, &params)
    };
    assert!(width(50.0).is_ok());
    for wide in [50.1, 1e9] {
        assert_eq!(
            width(wide),
            Err(StitchError::InvalidParameter { name: "width" })
        );
    }
    let high = Path::polyline(&[Vec2::new(0.0, 1999.0), Vec2::new(50.0, 1999.0)]);
    assert_eq!(
        blanket(&high, &BlanketParams::default()),
        Err(StitchError::TooLarge)
    );
}
