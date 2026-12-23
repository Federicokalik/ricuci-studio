// SPDX-License-Identifier: AGPL-3.0-or-later

//! Estimates of a machine design (ADR 0023, point 4), with values worked out
//! by hand.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use ricuci_doc::machine::{Command, MachineDesign, Record, Thread};
use ricuci_doc::stats::{DesignStats, Quote, Rates, ThreadUse, quote, sew_time_s, stats};

use Command::{ColorChange, End, Jump, Stitch, Stop, Trim};

fn design(records: &[(f64, f64, Command)]) -> MachineDesign {
    MachineDesign {
        records: records
            .iter()
            .map(|&(x, y, c)| Record::new(x, y, c))
            .collect(),
        ..MachineDesign::default()
    }
}

fn stats_of(records: &[(f64, f64, Command)]) -> DesignStats {
    stats(&design(records), &ThreadUse::default())
}

#[track_caller]
fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} instead of {expected}"
    );
}

/// A 10 mm square: a jump to the corner, then four stitches.
const SQUARE: [(f64, f64, Command); 5] = [
    (0.0, 0.0, Jump),
    (100.0, 0.0, Stitch),
    (100.0, 100.0, Stitch),
    (0.0, 100.0, Stitch),
    (0.0, 0.0, Stitch),
];

#[test]
fn a_square_of_four_stitches() {
    let s = stats_of(&SQUARE);
    assert_eq!((s.stitches, s.jumps), (4, 1));
    assert_eq!((s.trims, s.stops, s.color_changes), (0, 0, 0));
    assert_eq!(s.size_mm, [10.0, 10.0]);
    close(s.longest_stitch_mm, 10.0);
    assert_eq!(s.blocks.len(), 1);
    close(s.blocks[0].length_mm, 40.0);
    // 40 × 1.25 + 4 × 2 = 58 mm; 40 × 0.4 = 16 mm.
    close(s.top_thread_m, 0.058);
    close(s.bobbin_m, 0.016);
    close(s.blocks[0].top_thread_m, 0.058);
    close(s.blocks[0].bobbin_m, 0.016);
    assert_eq!(s.blocks[0].thread, None);
}

#[test]
fn thread_factors_come_from_the_caller() {
    let thread = ThreadUse {
        top_factor: 2.0,
        top_per_stitch_mm: 5.0,
        bobbin_factor: 1.0,
    };
    let s = stats(&design(&SQUARE), &thread);
    close(s.top_thread_m, 0.1);
    close(s.bobbin_m, 0.04);
}

#[test]
fn a_jump_takes_no_thread_but_widens_the_box() {
    let s = stats_of(&[
        (0.0, 0.0, Jump),
        (30.0, 40.0, Stitch),
        (1030.0, 40.0, Jump),
        (1030.0, 60.0, Stitch),
    ]);
    assert_eq!((s.stitches, s.jumps), (2, 2));
    // 5 mm, then 2 mm from the end of the jump: the 100 mm jump is left out.
    close(s.blocks[0].length_mm, 7.0);
    close(s.longest_stitch_mm, 5.0);
    close(s.size_mm[0], 103.0);
    close(s.size_mm[1], 6.0);
}

#[test]
fn a_first_stitch_without_a_previous_record_has_no_length() {
    let s = stats_of(&[(500.0, 0.0, Stitch), (520.0, 0.0, Stitch)]);
    assert_eq!(s.stitches, 2);
    close(s.blocks[0].length_mm, 2.0);
}

#[test]
fn longest_stitch_looks_only_after_a_stitch_or_a_jump() {
    let s = stats_of(&[
        (0.0, 0.0, Jump),
        (10.0, 0.0, Stitch),
        (10.0, 0.0, Trim),
        (90.0, 0.0, Stitch),
    ]);
    close(s.longest_stitch_mm, 1.0);
    // The length still counts it: distance from the previous record.
    close(s.blocks[0].length_mm, 9.0);
}

#[test]
fn a_colour_change_opens_a_block_with_its_thread() {
    let mut d = design(&[
        (0.0, 0.0, Jump),
        (100.0, 0.0, Stitch),
        (100.0, 0.0, ColorChange),
        (100.0, 50.0, Stitch),
        (100.0, 80.0, Stitch),
        (100.0, 80.0, ColorChange),
    ]);
    d.threads = vec![Thread::rgb(0xFF_0000), Thread::rgb(0x00_00FF)];
    let s = stats(&d, &ThreadUse::default());
    assert_eq!((s.stitches, s.color_changes, s.blocks.len()), (3, 2, 3));
    assert_eq!(s.blocks[0].thread, Some(Thread::rgb(0xFF_0000)));
    assert_eq!(s.blocks[1].thread, Some(Thread::rgb(0x00_00FF)));
    assert_eq!(s.blocks[2].thread, None);
    assert_eq!((s.blocks[0].stitches, s.blocks[1].stitches), (1, 2));
    assert_eq!(s.blocks[2].stitches, 0);
    close(s.blocks[0].length_mm, 10.0);
    close(s.blocks[1].length_mm, 8.0);
    // 10 × 1.25 + 2 = 14.5 mm and 8 × 1.25 + 4 = 14 mm.
    close(s.blocks[0].top_thread_m, 0.0145);
    close(s.blocks[1].top_thread_m, 0.014);
    close(s.top_thread_m, 0.0285);
    close(s.bobbin_m, 0.0072);
}

#[test]
fn trims_and_stops_are_counted_and_end_is_ignored() {
    let s = stats_of(&[
        (0.0, 0.0, Stitch),
        (0.0, 0.0, Trim),
        (0.0, 0.0, Stop),
        (0.0, 0.0, Trim),
        (9000.0, 9000.0, End),
    ]);
    assert_eq!((s.stitches, s.trims, s.stops, s.jumps), (1, 2, 1, 0));
    assert_eq!(s.size_mm, [0.0, 0.0]);
    assert_eq!(s.blocks.len(), 1);
}

#[test]
fn an_empty_design_is_all_zero() {
    assert_eq!(stats_of(&[]), DesignStats::default());
    assert_eq!(stats_of(&[(10.0, 10.0, End)]), DesignStats::default());
    let empty = DesignStats::default();
    assert_eq!(sew_time_s(&empty, &Rates::default()), 0.0);
    assert_eq!(quote(&empty, &Rates::default(), 25, 30.0), Quote::default());
}

#[test]
fn coordinates_that_are_not_finite_never_reach_the_totals() {
    let s = stats_of(&[
        (f64::NAN, 0.0, Jump),
        (10.0, 0.0, Stitch),
        (f64::INFINITY, 0.0, Stitch),
        (20.0, 0.0, Stitch),
        (30.0, 0.0, Stitch),
    ]);
    assert_eq!(s.stitches, 4);
    close(s.blocks[0].length_mm, 1.0);
    close(s.longest_stitch_mm, 1.0);
    assert!(s.size_mm.iter().all(|v| v.is_finite()));
}

/// 7000 stitches, 2 colour changes, 3 trims, 1 stop.
fn counts() -> DesignStats {
    DesignStats {
        stitches: 7000,
        color_changes: 2,
        trims: 3,
        stops: 1,
        ..DesignStats::default()
    }
}

#[test]
fn sewing_time_by_hand() {
    // 7000 ÷ 700 = 10 min = 600 s; 2 × 10 + 3 × 4 + 1 × 15 = 47 s.
    close(sew_time_s(&counts(), &Rates::default()), 647.0);
}

#[test]
fn a_bad_rate_counts_as_zero() {
    for bad in [0.0, -700.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let rates = Rates {
            stitches_per_minute: bad,
            ..Rates::default()
        };
        close(sew_time_s(&counts(), &rates), 47.0);
        let rates = Rates {
            color_change_s: bad,
            trim_s: bad,
            stop_s: bad,
            ..Rates::default()
        };
        close(sew_time_s(&counts(), &rates), 600.0);
    }
    // A speed so small that the time overflows.
    let rates = Rates {
        stitches_per_minute: f64::MIN_POSITIVE,
        ..Rates::default()
    };
    assert!(sew_time_s(&counts(), &rates).is_finite());
}

#[test]
fn a_quote_for_25_pieces() {
    let q = quote(&counts(), &Rates::default(), 25, 36.0);
    // 36 per hour is 0.01 per second.
    close(q.per_piece_s, 647.0);
    close(q.per_piece_cost, 6.47);
    close(q.total_s, 16_175.0);
    close(q.total_cost, 161.75);
}

#[test]
fn a_quote_without_pieces_or_with_a_bad_cost() {
    let rates = Rates::default();
    assert_eq!(quote(&counts(), &rates, 0, 36.0), Quote::default());
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        let q = quote(&counts(), &rates, 2, bad);
        close(q.total_s, 1294.0);
        assert_eq!((q.per_piece_cost, q.total_cost), (0.0, 0.0));
    }
}

/// Only a release build checks the time: `cargo test -p ricuci-doc --release
/// --test stats -- --nocapture`.
#[test]
fn two_million_records_stay_under_50_ms() {
    let count: u32 = if cfg!(debug_assertions) {
        20_000
    } else {
        2_000_000
    };
    let d = MachineDesign {
        records: (0..count)
            .map(|i| {
                let command = if i % 1000 == 999 { ColorChange } else { Stitch };
                Record::new(f64::from(i % 100), f64::from(i % 70), command)
            })
            .collect(),
        ..MachineDesign::default()
    };
    let start = Instant::now();
    let s = stats(&d, &ThreadUse::default());
    let elapsed = start.elapsed();
    eprintln!("stats on {count} records: {elapsed:?}");
    assert_eq!(s.stitches + s.color_changes, d.records.len());
    if !cfg!(debug_assertions) {
        assert!(elapsed < Duration::from_millis(50), "{elapsed:?}");
    }
}
