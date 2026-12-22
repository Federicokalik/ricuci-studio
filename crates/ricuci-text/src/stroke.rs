// SPDX-License-Identifier: AGPL-3.0-or-later

//! Recommended heights of a font that is not built in (ADR 0019, point 6),
//! from its thinnest stroke.

use ricuci_geom::Vec2;

use crate::outline::{Face, flatten};
use crate::{MIN_STROKE_MM, TextError};

/// Letters measured, those the font has.
const SAMPLE: [char; 4] = ['H', 'O', 'n', 'e'];

/// Scan lines per glyph and direction.
const SCANS: u32 = 9;

/// Range of the computed minimum, mm.
const MIN_RANGE_MM: (f64, f64) = (3.0, 30.0);

/// Minimum of a font with none of the sample letters, mm: the middle of the
/// built-in fonts.
const UNKNOWN_MIN_MM: f64 = 10.0;

/// Largest recommended height: a multiple of the minimum, capped, mm.
const MAX_OVER_MIN: f64 = 12.0;
const MAX_HEIGHT_MM: f64 = 120.0;

/// Minimum and maximum capital height, mm.
pub(crate) fn heights(face: &Face<'_>) -> Result<(f64, f64), TextError> {
    let min = match thinnest(face)? {
        Some(t) => {
            let exact = MIN_STROKE_MM * face.cap_height()? / t;
            ((exact * 2.0).ceil() / 2.0).clamp(MIN_RANGE_MM.0, MIN_RANGE_MM.1)
        }
        None => UNKNOWN_MIN_MM,
    };
    Ok((min, (min * MAX_OVER_MIN).min(MAX_HEIGHT_MM)))
}

/// Part of the runs, in hundredths, that [`thinnest`] leaves out.
const SKIPPED_PERCENT: usize = 15;

/// Thinnest stroke of the sample letters, font units: the shortest run of
/// ink on the scan lines, without the shortest [`SKIPPED_PERCENT`] of them.
/// Those cross a corner, a terminal or the narrowest spot of a hairline, and
/// are far shorter than the strokes of the letter.
fn thinnest(face: &Face<'_>) -> Result<Option<f64>, TextError> {
    let mut all: Vec<f64> = Vec::new();
    for ch in SAMPLE {
        let Some(glyph) = face.glyph(ch) else {
            continue;
        };
        let rings: Vec<Vec<Vec2>> = face.rings(glyph)?.iter().map(flatten).collect();
        let swapped: Vec<Vec<Vec2>> = rings
            .iter()
            .map(|r| r.iter().map(|p| Vec2::new(p.y, p.x)).collect())
            .collect();
        all.extend(runs(&rings));
        all.extend(runs(&swapped));
    }
    all.sort_by(f64::total_cmp);
    Ok(all.get(all.len() * SKIPPED_PERCENT / 100).copied())
}

/// Lengths of the runs of ink (non-zero winding) on [`SCANS`] horizontal
/// lines, evenly spaced inside the height of the glyph.
fn runs(rings: &[Vec<Vec2>]) -> Vec<f64> {
    let ys = || rings.iter().flatten().map(|p| p.y);
    let low = ys().fold(f64::INFINITY, f64::min);
    let high = ys().fold(f64::NEG_INFINITY, f64::max);
    let mut out = Vec::new();
    if low >= high {
        return out;
    }
    for i in 1..=SCANS {
        let y = low + (high - low) * (f64::from(i) / f64::from(SCANS + 1));
        let mut crossings: Vec<(f64, i32)> = Vec::new();
        for ring in rings {
            for (k, a) in ring.iter().enumerate() {
                let b = ring[(k + 1) % ring.len()];
                // Half-open, so a vertex on the line counts once.
                if (a.y <= y) != (b.y <= y) {
                    let x = a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y));
                    crossings.push((x, if a.y <= y { 1 } else { -1 }));
                }
            }
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut winding, mut start) = (0, 0.0);
        for (x, turn) in crossings {
            if winding == 0 {
                start = x;
            }
            winding += turn;
            if winding == 0 && x > start {
                out.push(x - start);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BuiltinFont;

    #[test]
    fn overlapping_and_nested_rings_give_the_runs_of_their_ink() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            vec![
                Vec2::new(x0, y0),
                Vec2::new(x1, y0),
                Vec2::new(x1, y1),
                Vec2::new(x0, y1),
            ]
        };
        // Same direction: one run of 15.
        let union = [rect(0.0, 0.0, 10.0, 10.0), rect(5.0, 0.0, 15.0, 10.0)];
        assert_eq!(runs(&union), vec![15.0; 9]);
        // Opposite direction: a hole, two runs of 2 per line that crosses it.
        let mut hole = rect(2.0, -1.0, 8.0, 11.0);
        hole.reverse();
        let ring = [rect(0.0, -1.0, 10.0, 11.0), hole];
        assert_eq!(runs(&ring), vec![2.0; 18]);
    }

    #[test]
    fn computed_minimum_is_close_to_our_table() {
        for font in BuiltinFont::ALL {
            let face = Face::new(font.bytes()).unwrap();
            let (min, max) = heights(&face).unwrap();
            let table = font.info().min_height_mm;
            println!("{font:?}: computed {min}, table {table}");
            assert!(min >= table / 2.0 && min <= table * 2.0, "{font:?}: {min}");
            assert!(max > min && max <= MAX_HEIGHT_MM);
        }
    }
}
