// SPDX-License-Identifier: AGPL-3.0-or-later

//! The test harness against the PE-DESIGN samples: the reader of §8.1 and the
//! metrics give the values of `samples/pe11/misure.json`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::cases::ELLIPSE_AREA;
use common::metrics::{metrics, row_pitch, row_spacing};
use common::pec::read_sample;
use common::samples::{SAMPLES, sample};

#[test]
fn reader_matches_the_measures() {
    if !common::pec::private_samples() {
        return;
    }
    for s in SAMPLES {
        let design = read_sample(s.file);
        let m = metrics(&design.points);
        assert_eq!(m.stitches, s.stitches, "{}: stitches", s.file);
        assert_eq!(m.jumps, s.jumps, "{}: jumps", s.file);
        assert_eq!(m.trims, s.trims, "{}: trims", s.file);
        assert_eq!(design.color_changes, s.color_changes, "{}: colours", s.file);
        assert_eq!(m.extent_mm, s.extent_mm, "{}: extent", s.file);
        assert!(
            (m.max_len_mm - s.max_len_mm).abs() < 0.005,
            "{}: max length {} against {}",
            s.file,
            m.max_len_mm,
            s.max_len_mm
        );
    }
}

#[test]
fn every_sample_starts_with_a_jump_to_the_entry() {
    if !common::pec::private_samples() {
        return;
    }
    for s in SAMPLES {
        let points = read_sample(s.file).points;
        assert_eq!(
            points.first().map(|p| p.kind),
            Some(ricuci_stitch::Kind::Jump),
            "{}",
            s.file
        );
    }
}

#[test]
fn row_spacing_on_the_samples() {
    if !common::pec::private_samples() {
        return;
    }
    let rect = 600.0;
    for (prefix, angle, area, expected) in [
        ("10", 45.0, rect, 0.222),
        ("11", 45.0, rect, 0.167),
        ("12", 90.0, rect, 0.222),
        ("13", 45.0, rect, 0.222),
        ("17", 75.0, rect, 0.222),
        ("18", 45.0, 4.0 * rect, 0.222),
        ("21", 45.0, ELLIPSE_AREA, 0.222),
    ] {
        let points = read_sample(sample(prefix).file).points;
        let spacing = row_spacing(&points, angle, area);
        assert!(
            (spacing - expected).abs() <= 0.02,
            "sample {prefix}: row spacing {spacing} against {expected}"
        );
    }
}

#[test]
fn row_pitch_of_sample_12() {
    if !common::pec::private_samples() {
        return;
    }
    let points = read_sample(sample("12").file).points;
    assert_eq!(row_pitch(&points, 90.0), 4.0);
}
