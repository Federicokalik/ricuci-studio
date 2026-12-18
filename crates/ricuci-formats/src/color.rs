// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/color.ts (MIT, same
// author), in turn a port of pyembroidery EmbThread.py (MIT, see NOTICE).

//! Colour distance and nearest chart colour.
//!
#![allow(dead_code)] // Used by format readers and writers as they are ported.

use crate::charts::Chart;

/// Red-mean squared distance between RGB components.
pub(crate) fn color_distance_red_mean(r1: u8, g1: u8, b1: u8, r2: u8, g2: u8, b2: u8) -> i32 {
    let (r1, g1, b1, r2, g2, b2) = (
        i32::from(r1),
        i32::from(g1),
        i32::from(b1),
        i32::from(r2),
        i32::from(g2),
        i32::from(b2),
    );
    let mean = crate::binary::pyround(f64::from(r1 + r2) / 2.0) as i32;
    let (r, g, b) = (r1 - r2, g1 - g2, b1 - b2);
    (((512 + mean) * r * r) >> 8) + 4 * g * g + (((767 - mean) * b * b) >> 8)
}

/// Index of the closest occupied slot; later slots win ties.
pub(crate) fn find_nearest_color_index(rgb: u32, chart: &Chart) -> Option<usize> {
    let mut best = None;
    let mut distance = i32::MAX;
    for (i, t) in chart.iter().enumerate() {
        if let Some(t) = t {
            let d = color_distance_red_mean(
                (rgb >> 16) as u8,
                (rgb >> 8) as u8,
                rgb as u8,
                (t.rgb >> 16) as u8,
                (t.rgb >> 8) as u8,
                t.rgb as u8,
            );
            if d <= distance {
                best = Some(i);
                distance = d;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::charts::ChartThread;
    #[test]
    fn ties_and_empty_slots() {
        let t = ChartThread {
            rgb: 0,
            description: "",
            catalog: "",
        };
        assert_eq!(
            find_nearest_color_index(0, &[Some(t), None, Some(t)]),
            Some(2)
        );
        assert_eq!(find_nearest_color_index(0, &[None]), None);
        assert_eq!(color_distance_red_mean(1, 2, 3, 1, 2, 3), 0);
    }
}
