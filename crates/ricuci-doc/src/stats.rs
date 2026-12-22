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

use crate::machine::{Command, MachineDesign, Record, Thread};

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
///
/// The first block starts with the design and every colour change opens one;
/// `End` records count for nothing. A stitch without a previous record, or
/// with a coordinate that is not finite, has no length. The longest stitch
/// looks only at stitches that follow a stitch or a jump.
#[must_use]
pub fn stats(design: &MachineDesign, thread: &ThreadUse) -> DesignStats {
    let mut out = DesignStats::default();
    let mut block = BlockStats::default();
    let mut previous: Option<Record> = None;
    for &record in &design.records {
        match record.command {
            Command::End => continue,
            Command::Stitch => {
                block.stitches += 1;
                if let Some(from) = previous {
                    let length = distance_mm(from, record);
                    block.length_mm += length;
                    if matches!(from.command, Command::Stitch | Command::Jump) {
                        out.longest_stitch_mm = out.longest_stitch_mm.max(length);
                    }
                }
            }
            Command::Jump => out.jumps += 1,
            Command::Trim => out.trims += 1,
            Command::Stop => out.stops += 1,
            Command::ColorChange => {
                out.color_changes += 1;
                close_block(&mut out, std::mem::take(&mut block), design, thread);
            }
        }
        previous = Some(record);
    }
    if previous.is_none() {
        return out;
    }
    close_block(&mut out, block, design, thread);
    let extents = design.extents();
    out.size_mm = [
        non_negative(extents.width() / UNITS_PER_MM),
        non_negative(extents.height() / UNITS_PER_MM),
    ];
    out
}

/// Machine units (0.1 mm) in one mm.
const UNITS_PER_MM: f64 = 10.0;
/// Millimetres in one metre.
const MM_PER_M: f64 = 1000.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const SECONDS_PER_HOUR: f64 = 3600.0;

/// Distance between two records, mm; 0 when it is not finite.
fn distance_mm(a: Record, b: Record) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    non_negative((dx * dx + dy * dy).sqrt() / UNITS_PER_MM)
}

/// Adds a finished block to the totals, with its thread.
fn close_block(
    out: &mut DesignStats,
    mut block: BlockStats,
    design: &MachineDesign,
    thread: &ThreadUse,
) {
    block.thread = design.threads.get(out.blocks.len()).cloned();
    block.top_thread_m = (block.length_mm * thread.top_factor
        + block.stitches as f64 * thread.top_per_stitch_mm)
        / MM_PER_M;
    block.bobbin_m = block.length_mm * thread.bobbin_factor / MM_PER_M;
    out.stitches += block.stitches;
    out.top_thread_m += block.top_thread_m;
    out.bobbin_m += block.bobbin_m;
    out.blocks.push(block);
}

/// `value`, or 0 when it is negative or not finite.
fn non_negative(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

/// Sewing time of a design with these counts, s.
///
/// A rate that is negative or not finite counts as 0, and so does the sewing
/// part when the speed is 0: the result is never NaN.
#[must_use]
pub fn sew_time_s(stats: &DesignStats, rates: &Rates) -> f64 {
    let speed = non_negative(rates.stitches_per_minute);
    let sewing = if speed > 0.0 {
        stats.stitches as f64 * SECONDS_PER_MINUTE / speed
    } else {
        0.0
    };
    non_negative(
        sewing
            + stats.color_changes as f64 * non_negative(rates.color_change_s)
            + stats.trims as f64 * non_negative(rates.trim_s)
            + stats.stops as f64 * non_negative(rates.stop_s),
    )
}

/// A quote for `pieces` pieces at `hourly_cost` per hour of machine.
///
/// Without pieces every field is 0; a cost that is negative or not finite
/// counts as 0.
#[must_use]
pub fn quote(stats: &DesignStats, rates: &Rates, pieces: u32, hourly_cost: f64) -> Quote {
    if pieces == 0 {
        return Quote::default();
    }
    let per_piece_s = sew_time_s(stats, rates);
    let total_s = non_negative(per_piece_s * f64::from(pieces));
    let hourly_cost = non_negative(hourly_cost);
    Quote {
        per_piece_s,
        per_piece_cost: non_negative(per_piece_s * hourly_cost / SECONDS_PER_HOUR),
        total_s,
        total_cost: non_negative(total_s * hourly_cost / SECONDS_PER_HOUR),
    }
}
