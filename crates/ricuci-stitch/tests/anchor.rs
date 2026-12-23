// SPDX-License-Identifier: AGPL-3.0-or-later

//! The row anchor of a fill (ADR 0022, point 4): with its own anchor a fill
//! does not change, and the pieces of a cut region keep the rows of the
//! whole.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::cases::{
    ROTATED_FILL_ANGLE, ellipse_30x20, rect_30x20, rect_60x40, rect_rotated_30, region,
};
use ricuci_geom::{Area, FillRule, Path, Region, Seg, Vec2, ring_from_path, sin_cos_deg};
use ricuci_stitch::{
    FillParams, Kind, REGION_WORK, StitchError, StitchPoint, fill, fill_anchored_within,
    fill_row_anchor, fill_row_anchor_within,
};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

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

fn donut() -> Region {
    Region {
        outer: Path::ellipse(Vec2::ZERO, 30.0, 30.0),
        holes: vec![Path::ellipse(Vec2::ZERO, 15.0, 15.0)],
    }
}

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

fn two_holes() -> Region {
    Region {
        outer: Path::rect(v(0.0, 0.0), v(60.0, 30.0)),
        holes: vec![
            Path::rect(v(5.0, 5.0), v(25.0, 25.0)),
            Path::ellipse(v(42.0, 15.0), 8.0, 8.0),
        ],
    }
}

fn at(angle_deg: f64) -> FillParams {
    FillParams {
        angle_deg,
        ..FillParams::default()
    }
}

fn anchored(region: &Region, params: &FillParams, anchor: Vec2) -> Vec<StitchPoint> {
    fill_anchored_within(region, params, anchor, REGION_WORK)
        .0
        .unwrap()
}

/// Every region and parameter of `tests/fill.rs` and `tests/zones.rs`.
#[test]
fn a_fill_with_its_own_anchor_does_not_change() {
    let simple = [
        rect_30x20(),
        rect_60x40(),
        rect_rotated_30(),
        ellipse_30x20(),
    ]
    .map(region);
    let zones = [c_shape(), donut(), star(), heart(), two_holes()];
    let mut variants: Vec<FillParams> = [0.0, 45.0, 90.0, 135.0, ROTATED_FILL_ANGLE]
        .into_iter()
        .map(at)
        .collect();
    variants.extend([
        FillParams {
            density: 6.0,
            ..FillParams::default()
        },
        FillParams {
            underlay: false,
            ..FillParams::default()
        },
        FillParams {
            pull_comp: 0.4,
            ..FillParams::default()
        },
    ]);
    for (i, region) in simple.iter().chain(&zones).enumerate() {
        for params in &variants {
            let anchor = fill_row_anchor(region, params).unwrap();
            assert_eq!(
                anchored(region, params, anchor),
                fill(region, params).unwrap(),
                "region {i}, {params:?}"
            );
        }
    }
}

/// `region` cut by the vertical line at `x`, each side with half a
/// millimetre more.
fn halves(region: &Region, x: f64) -> Vec<Region> {
    let area = |region: &Region| {
        let rings: Vec<_> = std::iter::once(&region.outer)
            .chain(&region.holes)
            .map(|path| ring_from_path(path, 0.01).unwrap())
            .collect();
        Area::from_rings(&rings, FillRule::EvenOdd).unwrap()
    };
    let whole = area(region);
    [
        Path::rect(v(-500.0, -500.0), v(x + 0.5, 500.0)),
        Path::rect(v(x - 0.5, -500.0), v(500.0, 500.0)),
    ]
    .into_iter()
    .flat_map(|side| {
        whole
            .intersection(&area(&Region::new(side)))
            .unwrap()
            .pieces
    })
    .map(|piece| piece.to_region())
    .collect()
}

/// Heights in the frame of the rows of the long stitches along the rows.
fn row_heights(points: &[StitchPoint], angle_deg: f64, pitch: f64) -> Vec<f64> {
    let (s, c) = sin_cos_deg(angle_deg);
    points
        .windows(2)
        .filter(|w| w[1].kind == Kind::Stitch)
        .filter_map(|w| {
            let (a, b) = (w[0].to_mm().rotated(-s, c), w[1].to_mm().rotated(-s, c));
            ((b.x - a.x).abs() > pitch - 0.2 && (b.y - a.y).abs() < 0.15)
                .then_some((a.y + b.y) / 2.0)
        })
        .collect()
}

/// The heights of the rows are `anchor + k / density` for the whole and for
/// its pieces, and a row has the same penetration offset in both.
#[test]
fn the_pieces_of_a_cut_region_keep_the_rows() {
    let regions = [
        ("rect", region(rect_60x40()), 3.3),
        ("ellipse", region(ellipse_30x20()), 1.7),
        ("C", c_shape(), 31.3),
        ("donut", donut(), 2.9),
        ("heart", heart(), 4.1),
    ];
    for (name, region, x) in &regions {
        for angle in [0.0, 30.0, 45.0, 90.0] {
            let params = FillParams {
                underlay: false,
                ..at(angle)
            };
            let anchor = fill_row_anchor(region, &params).unwrap();
            let (s, c) = sin_cos_deg(angle);
            let base = anchor.rotated(-s, c).y;
            let pieces = halves(region, *x);
            assert!(pieces.len() >= 2, "{name}");
            for piece in &pieces {
                let points = anchored(piece, &params, anchor);
                let heights = row_heights(&points, angle, params.pitch);
                assert!(!heights.is_empty(), "{name} at {angle}°");
                // The mean distance from the grid: the 0.1 mm of the machine
                // moves one stitch by up to 0.07 mm.
                let off = |shift: f64| {
                    heights
                        .iter()
                        .map(|y| {
                            let k = (y - base) * params.density + shift;
                            (k - k.round()).abs() / params.density
                        })
                        .sum::<f64>()
                        / heights.len() as f64
                };
                assert!(off(0.0) < 0.036, "{name} at {angle}°: {} mm", off(0.0));
                assert!(off(0.0) < off(0.5), "{name} at {angle}°");
            }
        }
    }
}

/// The left piece of a rectangle has the left ends of the whole: the same
/// penetrations, row by row, up to the cut.
#[test]
fn a_piece_keeps_the_phase_of_the_penetrations() {
    let whole = Region::new(Path::rect(v(0.0, 0.0), v(60.0, 20.0)));
    // The first rows are cut away: the phase must still count from them.
    let piece = Region::new(Path::rect(v(0.0, 7.0), v(30.5, 20.0)));
    let params = FillParams {
        underlay: false,
        ..at(0.0)
    };
    let anchor = fill_row_anchor(&whole, &params).unwrap();
    let all: std::collections::BTreeSet<(i32, i32)> = fill(&whole, &params)
        .unwrap()
        .iter()
        .map(|p| (p.x, p.y))
        .collect();
    let points = anchored(&piece, &params, anchor);
    let inner: Vec<_> = points
        .iter()
        .filter(|p| p.kind == Kind::Stitch && p.x > 20 && p.x < 280 && p.y > -190 && p.y < -80)
        .collect();
    assert!(inner.len() > 200);
    let same = inner.iter().filter(|p| all.contains(&(p.x, p.y))).count();
    assert!(same * 100 >= inner.len() * 95, "{same} of {}", inner.len());
}

#[test]
fn invalid_input_and_budget() {
    let rect = region(rect_30x20());
    let params = FillParams::default();
    let anchor = fill_row_anchor(&rect, &params).unwrap();
    assert_eq!(
        fill_anchored_within(&rect, &params, v(f64::NAN, 0.0), REGION_WORK).0,
        Err(StitchError::NonFinite)
    );
    let (result, spent) = fill_anchored_within(&rect, &params, anchor, REGION_WORK);
    assert!(result.is_ok() && spent > 0);
    assert_eq!(
        fill_anchored_within(&rect, &params, anchor, spent - 1).0,
        Err(StitchError::TooLarge)
    );
    let (result, spent) = fill_row_anchor_within(&rect, &params, REGION_WORK);
    assert_eq!(result, Ok(anchor));
    assert!(spent > 0);
    assert_eq!(
        fill_row_anchor_within(&rect, &params, spent),
        (Ok(anchor), spent)
    );
    assert_eq!(
        fill_row_anchor_within(&rect, &params, spent - 1),
        (Err(StitchError::TooLarge), spent - 1)
    );
    let open = Region::new(Path::polyline(&[v(0.0, 0.0), v(5.0, 0.0), v(5.0, 5.0)]));
    assert_eq!(
        fill_row_anchor(&open, &params),
        Err(StitchError::OpenRegion)
    );
    assert_eq!(
        fill_row_anchor_within(&open, &params, REGION_WORK),
        (Err(StitchError::OpenRegion), 0)
    );
}
