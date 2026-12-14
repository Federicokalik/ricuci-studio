// SPDX-License-Identifier: AGPL-3.0-or-later

//! Values measured on the PE-DESIGN samples, copied from
//! `samples/pe11/misure.json` (the test crate cannot parse JSON: only `std`,
//! ADR 0004).

/// Measures of one sample file.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// File name in `samples/pe11/`.
    pub file: &'static str,
    /// Records of kind stitch (the entry stitch included, the jump excluded).
    pub stitches: usize,
    /// Jump records.
    pub jumps: usize,
    /// Trim records.
    pub trims: usize,
    /// Colour changes.
    pub color_changes: usize,
    /// Width and height of the stitch records, mm.
    pub extent_mm: (f64, f64),
    /// Longest stitch, mm, rounded to 0.01.
    pub max_len_mm: f64,
}

/// The samples of the P2 cases (§8.3) and of the invariance tests.
pub const SAMPLES: [Sample; 18] = [
    Sample {
        file: "10-rect-fill.pes",
        stitches: 1003,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.53,
    },
    Sample {
        file: "11-rect-density.pes",
        stitches: 1272,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.53,
    },
    Sample {
        file: "12-rect-direction.pes",
        stitches: 982,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.11,
    },
    Sample {
        file: "13-rect-underlay-off.pes",
        stitches: 837,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.46,
    },
    Sample {
        file: "14-rect-pullcomp.pes",
        stitches: 1026,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.6, 20.6),
        max_len_mm: 4.46,
    },
    Sample {
        file: "15-rect-color.pes",
        stitches: 1002,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.46,
    },
    Sample {
        file: "16-rect-moved.pes",
        stitches: 1002,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.46,
    },
    Sample {
        file: "17-rect-rotated.pes",
        stitches: 1005,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (36.0, 32.1),
        max_len_mm: 4.52,
    },
    Sample {
        file: "18-rect-scaled.pes",
        stitches: 3510,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (60.0, 40.0),
        max_len_mm: 4.53,
    },
    Sample {
        file: "19-rect-line-run.pes",
        stitches: 56,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 2.0,
    },
    Sample {
        file: "19b-rect-line-run-pitch3.pes",
        stitches: 41,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 3.0,
    },
    Sample {
        file: "20-rect-line-zigzag.pes",
        stitches: 539,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (32.0, 22.0),
        max_len_mm: 3.2,
    },
    Sample {
        file: "20b-rect-zigzag-4mm.pes",
        stitches: 677,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (34.0, 24.0),
        max_len_mm: 5.95,
    },
    Sample {
        file: "20c-rect-zigzag-underlay-off.pes",
        stitches: 434,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (32.0, 22.0),
        max_len_mm: 3.2,
    },
    Sample {
        file: "20d-rect-zigzag-density6.pes",
        stitches: 681,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (32.0, 22.0),
        max_len_mm: 3.12,
    },
    Sample {
        file: "21-ellipse-fill.pes",
        stitches: 793,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.39,
    },
    Sample {
        file: "22-outline-bezier.pes",
        stitches: 44,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (23.8, 12.9),
        max_len_mm: 2.0,
    },
    Sample {
        file: "23-rect-to-stitch.pes",
        stitches: 1002,
        jumps: 1,
        trims: 0,
        color_changes: 0,
        extent_mm: (30.0, 20.0),
        max_len_mm: 4.46,
    },
];

/// The measures of one sample, by file name prefix (`"10"`, `"19b"`, …).
pub fn sample(prefix: &str) -> Sample {
    let wanted = format!("{prefix}-");
    SAMPLES
        .into_iter()
        .find(|s| s.file.starts_with(&wanted))
        .unwrap_or_else(|| panic!("no sample {prefix}"))
}
