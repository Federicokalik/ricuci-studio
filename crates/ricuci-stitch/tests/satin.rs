// SPDX-License-Identifier: AGPL-3.0-or-later

//! P2 cases for satin column (`spec/DIRETTIVE-MOTORE.md` §8.3).
//! The expected values change only with the coordinator's agreement.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::cases::rect_30x20;
use common::metrics::{metrics, within_ratio};
use ricuci_stitch::{Kind, SatinParams, satin_line};

#[test]
#[ignore = "P2 slice C: satin column not implemented yet"]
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
#[ignore = "P2 slice C: satin column not implemented yet"]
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
#[ignore = "P2 slice C: satin column not implemented yet"]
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
#[ignore = "P2 slice C: satin column not implemented yet"]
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
#[ignore = "P2 slice C: satin column not implemented yet"]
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
