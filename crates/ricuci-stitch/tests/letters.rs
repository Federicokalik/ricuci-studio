// SPDX-License-Identifier: AGPL-3.0-or-later

//! Satin of a region with a direction per zone (ADR 0019, point 8), on
//! letter-like regions drawn here (the engine does not read fonts). Written
//! by the coordinator in W0; slice S removes the `#[ignore]` marks and fixes
//! the hashes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::metrics::fnv1a;
use ricuci_geom::{Path, Region, Vec2};
use ricuci_stitch::{Kind, SatinFillParams, StitchPoint, satin_fill};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// «L»: a vertical stem 3 × 20 mm and a foot 12 × 3 mm.
fn letter_l() -> Region {
    Region::new(Path::polygon(&[
        v(0.0, 0.0),
        v(12.0, 0.0),
        v(12.0, 3.0),
        v(3.0, 3.0),
        v(3.0, 20.0),
        v(0.0, 20.0),
    ]))
}

/// «O»: a ring 16 × 20 mm with a stroke of 3 mm.
fn letter_o() -> Region {
    Region {
        outer: Path::ellipse(Vec2::ZERO, 8.0, 10.0),
        holes: vec![Path::ellipse(Vec2::ZERO, 5.0, 7.0)],
    }
}

/// «T»: a bar 16 × 3 mm on a stem 3 × 17 mm.
fn letter_t() -> Region {
    Region::new(Path::polygon(&[
        v(6.5, 0.0),
        v(9.5, 0.0),
        v(9.5, 17.0),
        v(16.0, 17.0),
        v(16.0, 20.0),
        v(0.0, 20.0),
        v(0.0, 17.0),
        v(6.5, 17.0),
    ]))
}

fn crossings(points: &[StitchPoint]) -> Vec<f64> {
    points
        .windows(2)
        .filter(|w| w[1].kind == Kind::Stitch && w[0].kind == Kind::Stitch)
        .map(|w| {
            let (a, b) = (w[0].to_mm(), w[1].to_mm());
            (b - a).length()
        })
        .collect()
}

#[test]
#[ignore = "P7 S"]
fn letters_have_no_jump_inside_and_short_crossings() {
    for (name, region) in [("L", letter_l()), ("O", letter_o()), ("T", letter_t())] {
        let points = satin_fill(&region, &SatinFillParams::default()).unwrap();
        assert!(points.len() > 50, "{name}: {}", points.len());
        assert!(
            points.iter().all(|p| p.kind == Kind::Stitch),
            "{name}: one connected letter has no jump and no trim"
        );
        // Strokes are 3 mm wide: across each stroke, not along it.
        let longest = crossings(&points).into_iter().fold(0.0, f64::max);
        assert!(longest < 4.5, "{name}: crossing of {longest} mm");
    }
}

#[test]
#[ignore = "P7 S"]
fn the_bar_of_a_t_is_crossed_vertically() {
    let points = satin_fill(&letter_t(), &SatinFillParams::default()).unwrap();
    // Stitches in the bar (y above 17.2 mm) go up and down, not sideways.
    let in_bar: Vec<_> = points
        .windows(2)
        .filter(|w| w[0].to_mm().y > 17.2 && w[1].to_mm().y > 17.2)
        .map(|w| w[1].to_mm() - w[0].to_mm())
        .filter(|d| d.length() > 1.5)
        .collect();
    assert!(!in_bar.is_empty());
    assert!(in_bar.iter().all(|d| d.y.abs() > d.x.abs()));
}

#[test]
#[ignore = "P7 S"]
fn long_crossings_are_split() {
    let wide = Region::new(Path::polygon(&[
        v(0.0, 0.0),
        v(10.0, 0.0),
        v(10.0, 40.0),
        v(0.0, 40.0),
    ]));
    let points = satin_fill(&wide, &SatinFillParams::default()).unwrap();
    let longest = crossings(&points).into_iter().fold(0.0, f64::max);
    assert!(longest <= 7.0 + 0.15, "{longest}");
}

/// Hashes of L, O and T with the default parameters; slice S writes them.
const LETTERS: [u64; 3] = [0; 3];

#[test]
#[ignore = "P7 S"]
fn letters_have_fixed_hashes() {
    for (region, expected) in [letter_l(), letter_o(), letter_t()].iter().zip(LETTERS) {
        let points = satin_fill(region, &SatinFillParams::default()).unwrap();
        assert_eq!(fnv1a(&points), expected);
    }
}
