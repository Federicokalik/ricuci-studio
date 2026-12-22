// SPDX-License-Identifier: AGPL-3.0-or-later

//! Estimates of a machine design (ADR 0023, point 4): counts, sewing time,
//! thread and a quick quote.
//!
//! # Rules
//!
//! - Counts come from the records: a stitch is a `Stitch` record; a colour
//!   change, a trim, a stop and a jump are counted by their command.
//! - The length of a stitch is the distance from the previous record, in mm;
//!   a jump moves the needle without thread.
//! - Time = stitches ÷ speed + fixed times per colour change, trim and stop
//!   ([`Rates`]).
//! - Top thread = stitch length × [`ThreadUse::top_factor`] +
//!   [`ThreadUse::top_per_stitch_mm`] per stitch; bobbin = stitch length ×
//!   [`ThreadUse::bobbin_factor`]. Our values, shown as estimates.
//! - Quote = pieces × time per piece × hourly cost.
//! - Pure functions: no clock, no rounding beyond `f64`.

use crate::machine::{MachineDesign, Thread};

/// Speeds and fixed times of a machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    /// Stitches per minute (700).
    pub stitches_per_minute: f64,
    /// Seconds per colour change (10).
    pub color_change_s: f64,
    /// Seconds per trim (4).
    pub trim_s: f64,
    /// Seconds per stop (15).
    pub stop_s: f64,
}

impl Default for Rates {
    fn default() -> Self {
        Self {
            stitches_per_minute: 700.0,
            color_change_s: 10.0,
            trim_s: 4.0,
            stop_s: 15.0,
        }
    }
}

/// How much thread a stitch takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadUse {
    /// Top thread per mm of stitch (1.25).
    pub top_factor: f64,
    /// Top thread per stitch for the needle hole, mm (2.0).
    pub top_per_stitch_mm: f64,
    /// Bobbin thread per mm of stitch (0.4).
    pub bobbin_factor: f64,
}

impl Default for ThreadUse {
    fn default() -> Self {
        Self {
            top_factor: 1.25,
            top_per_stitch_mm: 2.0,
            bobbin_factor: 0.4,
        }
    }
}

/// One colour block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockStats {
    /// The thread of the block, when the design has threads.
    pub thread: Option<Thread>,
    /// Stitches.
    pub stitches: usize,
    /// Length of the stitches, mm.
    pub length_mm: f64,
    /// Top thread, m.
    pub top_thread_m: f64,
    /// Bobbin thread, m.
    pub bobbin_m: f64,
}

/// Counts and lengths of a design.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesignStats {
    /// Stitches.
    pub stitches: usize,
    /// Jumps.
    pub jumps: usize,
    /// Trims.
    pub trims: usize,
    /// Stops.
    pub stops: usize,
    /// Colour changes.
    pub color_changes: usize,
    /// Width and height of the records, mm.
    pub size_mm: [f64; 2],
    /// Longest stitch, mm.
    pub longest_stitch_mm: f64,
    /// Top thread, m.
    pub top_thread_m: f64,
    /// Bobbin thread, m.
    pub bobbin_m: f64,
    /// One entry per colour block, in sewing order.
    pub blocks: Vec<BlockStats>,
}

/// A quick quote.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quote {
    /// Sewing time of one piece, s.
    pub per_piece_s: f64,
    /// Cost of one piece.
    pub per_piece_cost: f64,
    /// Time of every piece, s.
    pub total_s: f64,
    /// Cost of every piece.
    pub total_cost: f64,
}

/// Counts and lengths of `design` (module rules).
#[must_use]
pub fn stats(design: &MachineDesign, thread: &ThreadUse) -> DesignStats {
    // W0 placeholder of the P8 contracts: slice M writes the body.
    let _ = (design, thread);
    DesignStats::default()
}

/// Sewing time of a design with these counts, s.
#[must_use]
pub fn sew_time_s(stats: &DesignStats, rates: &Rates) -> f64 {
    // W0 placeholder of the P8 contracts: slice M writes the body.
    let _ = (stats, rates);
    0.0
}

/// A quote for `pieces` pieces at `hourly_cost` per hour of machine.
#[must_use]
pub fn quote(stats: &DesignStats, rates: &Rates, pieces: u32, hourly_cost: f64) -> Quote {
    // W0 placeholder of the P8 contracts: slice M writes the body.
    let _ = (stats, rates, pieces, hourly_cost);
    Quote::default()
}
