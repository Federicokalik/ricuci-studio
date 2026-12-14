// SPDX-License-Identifier: AGPL-3.0-or-later

//! P2 cases for running stitch (`spec/DIRETTIVE-MOTORE.md` §8.3).
//! The expected values change only with the coordinator's agreement.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::cases::{curve_22, rect_30x20};
use common::metrics::{metrics, stitch_lengths, within_ratio};
use ricuci_stitch::{Kind, RunningParams, running};

#[test]
#[ignore = "P2 slice A: running stitch not implemented yet"]
fn case_19_running_rect_pitch_2() {
    let points = running(&rect_30x20(), &RunningParams::default()).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        m.stitches.abs_diff(56) <= 2,
        "case 19: {} stitches",
        m.stitches
    );
    assert!(
        (m.extent_mm.0 - 30.0).abs() <= 0.1,
        "case 19: width {} mm",
        m.extent_mm.0
    );
    assert!(
        (m.extent_mm.1 - 20.0).abs() <= 0.1,
        "case 19: height {} mm",
        m.extent_mm.1
    );
    assert!(
        m.max_len_mm <= 2.05,
        "case 19: longest stitch {} mm",
        m.max_len_mm
    );
}

#[test]
#[ignore = "P2 slice A: running stitch not implemented yet"]
fn case_19b_running_rect_pitch_3() {
    let params = RunningParams {
        pitch: 3.0,
        ..RunningParams::default()
    };
    let points = running(&rect_30x20(), &params).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        m.stitches.abs_diff(41) <= 2,
        "case 19b: {} stitches",
        m.stitches
    );
    assert!(
        m.max_len_mm <= 3.05,
        "case 19b: longest stitch {} mm",
        m.max_len_mm
    );
}

#[test]
#[ignore = "P2 slice A: running stitch not implemented yet"]
fn case_22_running_curve() {
    let points = running(&curve_22(), &RunningParams::default()).unwrap();
    let m = metrics(&points);
    assert_eq!(points[0].kind, Kind::Jump);
    assert!(
        within_ratio(m.stitches as f64, 44.0, 0.15),
        "case 22: {} stitches",
        m.stitches
    );
    assert!(
        m.max_len_mm <= 2.05,
        "case 22: longest stitch {} mm",
        m.max_len_mm
    );
    assert!(
        (m.extent_mm.0 - 23.8).abs() <= 0.5,
        "case 22: width {} mm",
        m.extent_mm.0
    );
    assert!(
        (m.extent_mm.1 - 12.9).abs() <= 0.5,
        "case 22: height {} mm",
        m.extent_mm.1
    );
    let regular = stitch_lengths(&points)
        .into_iter()
        .filter(|l| (0.8..=1.2).contains(l))
        .count();
    assert!(
        regular >= 10,
        "case 22: {} stitches between 0.8 and 1.2 mm",
        regular
    );
}
