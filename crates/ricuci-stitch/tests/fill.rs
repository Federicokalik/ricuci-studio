// SPDX-License-Identifier: AGPL-3.0-or-later

//! P2 cases for row fill (`spec/DIRETTIVE-MOTORE.md` §8.3).
//! The expected values change only with the coordinator's agreement.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::cases::{
    ROTATED_FILL_ANGLE, ellipse_30x20, rect_30x20, rect_60x40, rect_rotated_30, region, translated,
};
use common::metrics::{fnv1a, metrics, row_pitch, row_spacing, within_ratio};
use ricuci_stitch::{FillParams, Kind, StitchPoint, fill};

#[test]
fn case_10_fill_base() {
    let points = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 1003.0, 0.08),
        "case 10: {} stitches",
        m.stitches
    );
    assert!(
        (m.extent_mm.0 - 30.0).abs() <= 0.1,
        "case 10: width {} mm",
        m.extent_mm.0
    );
    assert!(
        (m.extent_mm.1 - 20.0).abs() <= 0.1,
        "case 10: height {} mm",
        m.extent_mm.1
    );
}

#[test]
fn case_11_fill_density_6() {
    let params = FillParams {
        density: 6.0,
        ..FillParams::default()
    };
    let points = fill(&region(rect_30x20()), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 1272.0, 0.08),
        "case 11: {} stitches",
        m.stitches
    );
    assert!(
        (row_spacing(&points, 45.0, 600.0) - 0.167).abs() <= 0.02,
        "case 11: row spacing {} mm",
        row_spacing(&points, 45.0, 600.0)
    );
}

#[test]
fn case_12_fill_direction_90() {
    let params = FillParams {
        angle_deg: 90.0,
        ..FillParams::default()
    };
    let points = fill(&region(rect_30x20()), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 982.0, 0.08),
        "case 12: {} stitches",
        m.stitches
    );
    assert!(
        (row_spacing(&points, 90.0, 600.0) - 0.222).abs() <= 0.02,
        "case 12: row spacing {} mm",
        row_spacing(&points, 90.0, 600.0)
    );
    assert!(
        (row_pitch(&points, 90.0) - 4.0).abs() <= 0.1,
        "case 12: row pitch {} mm",
        row_pitch(&points, 90.0)
    );
}

#[test]
fn invalid_holes_are_rejected_before_stitch_generation() {
    use ricuci_stitch::{Path, Region, StitchError, Vec2};
    let outer = Path::rect(Vec2::ZERO, Vec2::new(20.0, 20.0));
    let open = Region {
        outer: outer.clone(),
        holes: vec![Path::polyline(&[Vec2::new(1.0, 1.0), Vec2::new(2.0, 2.0)])],
    };
    assert_eq!(
        fill(&open, &FillParams::default()),
        Err(StitchError::OpenRegion)
    );
    let non_finite = Region {
        outer: outer.clone(),
        holes: vec![Path::polygon(&[Vec2::ZERO, Vec2::new(f64::NAN, 1.0)])],
    };
    assert_eq!(
        fill(&non_finite, &FillParams::default()),
        Err(StitchError::NonFinite)
    );
    let too_large = Region {
        outer,
        holes: vec![Path::rect(Vec2::ZERO, Vec2::new(2001.0, 1.0))],
    };
    assert_eq!(
        fill(&too_large, &FillParams::default()),
        Err(StitchError::TooLarge)
    );
    let many_holes = Region {
        outer: Path::rect(Vec2::ZERO, Vec2::new(20.0, 20.0)),
        holes: vec![Path::rect(Vec2::new(1.0, 1.0), Vec2::new(1.1, 1.1)); 10_000],
    };
    assert_eq!(
        fill(&many_holes, &FillParams::default()),
        Err(StitchError::TooLarge)
    );
}

#[test]
fn case_13_fill_no_underlay() {
    let params = FillParams {
        underlay: false,
        ..FillParams::default()
    };
    let points = fill(&region(rect_30x20()), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 837.0, 0.08),
        "case 13: {} stitches",
        m.stitches
    );
}

#[test]
fn case_14_fill_pull_comp() {
    let params = FillParams {
        pull_comp: 0.4,
        ..FillParams::default()
    };
    let points = fill(&region(rect_30x20()), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 1026.0, 0.08),
        "case 14: {} stitches",
        m.stitches
    );
    assert!(
        (m.extent_mm.0 - 30.6).abs() <= 0.1,
        "case 14: width {} mm",
        m.extent_mm.0
    );
    assert!(
        (m.extent_mm.1 - 20.6).abs() <= 0.1,
        "case 14: height {} mm",
        m.extent_mm.1
    );
}

#[test]
fn case_17_fill_rotated() {
    let params = FillParams {
        angle_deg: ROTATED_FILL_ANGLE,
        ..FillParams::default()
    };
    let points = fill(&region(rect_rotated_30()), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 1005.0, 0.08),
        "case 17: {} stitches",
        m.stitches
    );
    assert!(
        (m.extent_mm.0 - 36.0).abs() <= 0.2,
        "case 17: width {} mm",
        m.extent_mm.0
    );
    assert!(
        (m.extent_mm.1 - 32.1).abs() <= 0.2,
        "case 17: height {} mm",
        m.extent_mm.1
    );
}

#[test]
fn case_18_fill_scaled() {
    let points = fill(&region(rect_60x40()), &FillParams::default()).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 3510.0, 0.08),
        "case 18: {} stitches",
        m.stitches
    );
}

#[test]
fn case_21_fill_ellipse() {
    let points = fill(&region(ellipse_30x20()), &FillParams::default()).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 793.0, 0.10),
        "case 21: {} stitches",
        m.stitches
    );
}

#[test]
fn relation_fill_underlay() {
    let with_underlay = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    let without_underlay = fill(
        &region(rect_30x20()),
        &FillParams {
            underlay: false,
            ..FillParams::default()
        },
    )
    .unwrap();
    let diff = metrics(&with_underlay).stitches as f64 - metrics(&without_underlay).stitches as f64;
    assert!(
        within_ratio(diff, 166.0, 0.20),
        "relation: underlay adds {} stitches",
        diff
    );
}

#[test]
fn relation_fill_density() {
    let base = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    let dense = fill(
        &region(rect_30x20()),
        &FillParams {
            density: 6.0,
            ..FillParams::default()
        },
    )
    .unwrap();
    let ratio = metrics(&dense).stitches as f64 / metrics(&base).stitches as f64;
    assert!(
        (ratio - 1.27).abs() <= 0.05,
        "relation: density 6 gives a ratio of {}",
        ratio
    );
}

#[test]
fn relation_fill_scale() {
    let base = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    let scaled = fill(&region(rect_60x40()), &FillParams::default()).unwrap();
    let ratio = metrics(&scaled).stitches as f64 / metrics(&base).stitches as f64;
    assert!(
        (ratio - 3.5).abs() <= 0.2,
        "relation: scale 200 % gives a ratio of {}",
        ratio
    );
}

#[test]
fn invariance_15_colour() {
    let a = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    let b = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    assert_eq!(fnv1a(&a), fnv1a(&b));
    assert_eq!(a, b);
}

#[test]
fn invariance_16_moved() {
    let a = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    let moved = region(translated(&rect_30x20(), 10.1, 0.0));
    let b = fill(&moved, &FillParams::default()).unwrap();
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(b.iter()) {
        assert_eq!(p.kind, q.kind);
        assert!(
            (q.x - p.x - 101).abs() <= 1,
            "invariance: x moved by {} (0.1 mm units)",
            q.x - p.x
        );
        assert!(
            (q.y - p.y).abs() <= 1,
            "invariance: y moved by {} (0.1 mm units)",
            q.y - p.y
        );
    }
}

#[test]
fn invariance_23_frozen() {
    let points = fill(&region(rect_30x20()), &FillParams::default()).unwrap();
    for p in &points {
        assert_eq!(StitchPoint::from_mm(p.to_mm(), p.kind), *p);
    }
}
