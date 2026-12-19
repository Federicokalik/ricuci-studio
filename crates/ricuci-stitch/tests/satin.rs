// SPDX-License-Identifier: AGPL-3.0-or-later

//! P2 cases for satin column (`spec/DIRETTIVE-MOTORE.md` §8.3).
//! The expected values change only with the coordinator's agreement.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::cases::rect_30x20;
use common::metrics::{metrics, within_ratio};
use ricuci_stitch::{Kind, Path, SatinParams, StitchError, Vec2, satin_line};

#[test]
fn case_20_satin_base() {
    let points = satin_line(&rect_30x20(), &SatinParams::default()).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 539.0, 0.08),
        "case 20: {} stitches",
        m.stitches
    );
    assert!(
        (m.extent_mm.0 - 32.0).abs() <= 0.2,
        "case 20: width {} mm",
        m.extent_mm.0
    );
    assert!(
        (m.extent_mm.1 - 22.0).abs() <= 0.2,
        "case 20: height {} mm",
        m.extent_mm.1
    );
}

#[test]
fn case_20c_satin_no_underlay() {
    let params = SatinParams {
        underlay: false,
        ..SatinParams::default()
    };
    let points = satin_line(&rect_30x20(), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 434.0, 0.08),
        "case 20c: {} stitches",
        m.stitches
    );
}

#[test]
fn case_20b_satin_width_4() {
    let params = SatinParams {
        width: 4.0,
        ..SatinParams::default()
    };
    let points = satin_line(&rect_30x20(), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 677.0, 0.08),
        "case 20b: {} stitches",
        m.stitches
    );
    assert!(
        (m.extent_mm.0 - 34.0).abs() <= 0.2,
        "case 20b: width {} mm",
        m.extent_mm.0
    );
    assert!(
        (m.extent_mm.1 - 24.0).abs() <= 0.2,
        "case 20b: height {} mm",
        m.extent_mm.1
    );
}

#[test]
fn case_20d_satin_density_6() {
    let params = SatinParams {
        density: 6.0,
        ..SatinParams::default()
    };
    let points = satin_line(&rect_30x20(), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 681.0, 0.08),
        "case 20d: {} stitches",
        m.stitches
    );
}

#[test]
fn relation_satin_underlay() {
    let with_underlay = satin_line(&rect_30x20(), &SatinParams::default()).unwrap();
    let without_underlay = satin_line(
        &rect_30x20(),
        &SatinParams {
            underlay: false,
            ..SatinParams::default()
        },
    )
    .unwrap();
    let diff = metrics(&with_underlay).stitches as f64 - metrics(&without_underlay).stitches as f64;
    assert!(
        within_ratio(diff, 105.0, 0.20),
        "relation: underlay adds {} stitches",
        diff
    );
}

/// Satin wider than the split length (ADR 0017, point 6): no stitch longer
/// than the limit, and the split points alternate between two positions.
#[test]
fn wide_satin_is_split() {
    let wide = SatinParams {
        width: 10.0,
        underlay: false,
        ..SatinParams::default()
    };
    let split = SatinParams {
        split_mm: Some(7.0),
        ..wide
    };
    let whole = satin_line(&rect_30x20(), &wide).unwrap();
    let parted = satin_line(&rect_30x20(), &split).unwrap();
    let longest = |points: &[ricuci_stitch::StitchPoint]| {
        points
            .windows(2)
            .filter(|w| w[1].kind == Kind::Stitch && w[0].kind == Kind::Stitch)
            .map(|w| {
                let (dx, dy) = (f64::from(w[1].x - w[0].x), f64::from(w[1].y - w[0].y));
                (dx * dx + dy * dy).sqrt() / 10.0
            })
            .fold(0.0, f64::max)
    };
    assert!(longest(&whole) > 9.0);
    assert!(longest(&parted) <= 7.0 + 0.15, "{}", longest(&parted));
    assert!(parted.len() > whole.len());
    assert_eq!(parted, satin_line(&rect_30x20(), &split).unwrap());
    // A limit above the width changes nothing.
    let loose = SatinParams {
        split_mm: Some(12.0),
        ..wide
    };
    assert_eq!(satin_line(&rect_30x20(), &loose).unwrap(), whole);
}

#[test]
fn split_penetrations_are_staggered_on_a_straight_column() {
    let path = Path::polyline(&[Vec2::ZERO, Vec2::new(8.0, 0.0)]);
    let params = SatinParams {
        width: 10.0,
        density: 1.0,
        underlay: false,
        split_mm: Some(7.0),
        ..SatinParams::default()
    };
    let points = satin_line(&path, &params).unwrap();
    let middle: Vec<_> = points
        .iter()
        .filter(|p| p.x > 0 && (1..20).contains(&p.y.abs()))
        .collect();
    assert!(middle.len() >= 2);
    assert!(middle[0].y * middle[1].y < 0, "{middle:?}");
}

#[test]
fn split_limit_must_be_finite_and_positive() {
    for limit in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let params = SatinParams {
            split_mm: Some(limit),
            ..SatinParams::default()
        };
        assert_eq!(
            satin_line(&rect_30x20(), &params),
            Err(StitchError::InvalidParameter { name: "split_mm" })
        );
    }
}
