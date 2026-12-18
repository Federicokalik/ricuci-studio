// SPDX-License-Identifier: AGPL-3.0-or-later

//! The automatic frame-rate measurement (ADR 0012, point 7).
//!
//! `--bench [file]` on the desktop and `?bench` in the browser: the canvas
//! follows a fixed camera path for [`BenchOptions::seconds_per_view`] in each
//! view and prints one `RICUCI_BENCH` line per view.
//!
//! Slice R fills in [`BenchRun`] (`docs/plans/P4-specs/render.md`).

use crate::bench_design;

/// What to measure.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchOptions {
    /// Stitches of the synthetic design, used when no file is open.
    pub stitches: usize,
    /// Seconds of camera path in each view.
    pub seconds_per_view: f64,
}

impl Default for BenchOptions {
    fn default() -> Self {
        Self {
            stitches: bench_design::STITCHES,
            seconds_per_view: 5.0,
        }
    }
}

/// A measurement in progress.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchRun {
    options: BenchOptions,
}

impl BenchRun {
    /// A measurement that has not started yet.
    #[must_use]
    pub fn new(options: BenchOptions) -> Self {
        Self { options }
    }

    /// The options of the measurement.
    #[must_use]
    pub fn options(&self) -> &BenchOptions {
        &self.options
    }
}
