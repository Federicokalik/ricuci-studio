// SPDX-License-Identifier: AGPL-3.0-or-later

//! Metrics compared between Ricuci and the PE-DESIGN samples
//! (`spec/DIRETTIVE-MOTORE.md` §8.2), and the stitch hash.

use std::collections::BTreeMap;

use ricuci_geom::{Vec2, sin_cos_deg};
use ricuci_stitch::{Kind, StitchPoint};

/// Global measures of one object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// Records of kind `Stitch`.
    pub stitches: usize,
    /// Records of kind `Jump`.
    pub jumps: usize,
    /// Records of kind `Trim`.
    pub trims: usize,
    /// Width and height of the `Stitch` records, mm.
    pub extent_mm: (f64, f64),
    /// Longest stitch between two consecutive `Stitch` records, mm.
    pub max_len_mm: f64,
}

/// Counts, extent and longest stitch.
pub fn metrics(points: &[StitchPoint]) -> Metrics {
    let count = |k: Kind| points.iter().filter(|p| p.kind == k).count();
    let stitches: Vec<&StitchPoint> = points.iter().filter(|p| p.kind == Kind::Stitch).collect();
    let extent_mm = match (
        stitches.iter().map(|p| p.x).min(),
        stitches.iter().map(|p| p.x).max(),
        stitches.iter().map(|p| p.y).min(),
        stitches.iter().map(|p| p.y).max(),
    ) {
        (Some(x0), Some(x1), Some(y0), Some(y1)) => {
            (f64::from(x1 - x0) / 10.0, f64::from(y1 - y0) / 10.0)
        }
        _ => (0.0, 0.0),
    };
    Metrics {
        stitches: stitches.len(),
        jumps: count(Kind::Jump),
        trims: count(Kind::Trim),
        extent_mm,
        max_len_mm: stitch_lengths(points).into_iter().fold(0.0, f64::max),
    }
}

/// Lengths of the stitches between consecutive `Stitch` records, mm.
pub fn stitch_lengths(points: &[StitchPoint]) -> Vec<f64> {
    points
        .windows(2)
        .filter(|w| w[0].kind == Kind::Stitch && w[1].kind == Kind::Stitch)
        .map(|w| w[0].to_mm().distance(w[1].to_mm()))
        .collect()
}

/// Histogram of the stitch lengths in tenths of a millimetre (rounded).
pub fn histogram(points: &[StitchPoint]) -> BTreeMap<u32, usize> {
    let mut h = BTreeMap::new();
    for len in stitch_lengths(points) {
        *h.entry((len * 10.0).round() as u32).or_insert(0) += 1;
    }
    h
}

/// Is the stitch from `a` to `b` parallel to the rows (within 10°)?
fn along_rows(a: Vec2, b: Vec2, row_dir: Vec2) -> bool {
    let d = b - a;
    let len = d.length();
    // sin 10° = 0.173_648_177_666_930_3
    len > 0.0 && row_dir.cross(d).abs() <= len * 0.173_648_177_666_930_3
}

/// Distance between fill rows, mm: the region area divided by the thread
/// length laid along the rows.
///
/// Replaces the method of `spec/DIRETTIVE-MOTORE.md` §8.4. With the 0.1 mm
/// grid at 45°, a stitch's sideways error (up to ±0.14 mm) exceeds the row
/// distance at density 6 (0.167 mm): the rows cannot be told apart one by
/// one. On the PE-DESIGN samples this measure gives 0.2235 (10), 0.1666 (11),
/// 0.2185 (12), 0.2226 (17), 0.2224 (18), 0.2216 (21).
pub fn row_spacing(points: &[StitchPoint], angle_deg: f64, area_mm2: f64) -> f64 {
    let (sin, cos) = sin_cos_deg(angle_deg);
    let row_dir = Vec2::new(cos, sin);
    let along: f64 = points
        .windows(2)
        .filter(|w| w[0].kind == Kind::Stitch && w[1].kind == Kind::Stitch)
        .map(|w| (w[0].to_mm(), w[1].to_mm()))
        .filter(|(a, b)| along_rows(*a, *b, row_dir))
        .map(|(a, b)| (b - a).dot(row_dir).abs())
        .sum();
    area_mm2 / along
}

/// Most common length of the stitches parallel to the rows, mm, in tenths:
/// the penetration pitch along a row (case 12: 4.0).
pub fn row_pitch(points: &[StitchPoint], angle_deg: f64) -> f64 {
    let (sin, cos) = sin_cos_deg(angle_deg);
    let row_dir = Vec2::new(cos, sin);
    let mut h: BTreeMap<u32, usize> = BTreeMap::new();
    for w in points.windows(2) {
        if w[0].kind != Kind::Stitch || w[1].kind != Kind::Stitch {
            continue;
        }
        let (a, b) = (w[0].to_mm(), w[1].to_mm());
        if along_rows(a, b, row_dir) && a.distance(b) >= 1.0 {
            *h.entry((a.distance(b) * 10.0).round() as u32).or_insert(0) += 1;
        }
    }
    h.iter()
        .max_by_key(|(len, n)| (**n, std::cmp::Reverse(**len)))
        .map_or(0.0, |(len, _)| f64::from(*len) / 10.0)
}

/// FNV-1a, 64 bit, over `x`, `y` (little-endian `i32`) and the kind (one
/// byte: 0 stitch, 1 jump, 2 trim) of every record.
pub fn fnv1a(points: &[StitchPoint]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = OFFSET;
    for p in points {
        let kind: u8 = match p.kind {
            Kind::Stitch => 0,
            Kind::Jump => 1,
            Kind::Trim => 2,
            Kind::Stop => 3,
        };
        for byte in
            p.x.to_le_bytes()
                .into_iter()
                .chain(p.y.to_le_bytes())
                .chain([kind])
        {
            h ^= u64::from(byte);
            h = h.wrapping_mul(PRIME);
        }
    }
    h
}

/// `|a − b| ≤ tolerance · b`: relative tolerance (0.08 = ±8 %).
pub fn within_ratio(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance * b.abs()
}
