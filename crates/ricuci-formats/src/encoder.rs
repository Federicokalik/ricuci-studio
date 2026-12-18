// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/encoder.ts (MIT,
// same author), in turn a port of pyembroidery EmbEncoder.py (MIT, see NOTICE).

//! Pattern normalizer: the port of pyembroidery's `EmbEncoder.Transcoder`
//! that every writer runs with its own settings (maximum stitch and jump,
//! full jumps, rounding).
//!
//! Skeleton of the P3 contract: slice A ports the converter here. The types
//! and the signature of [`normalize`] are fixed; the body is A's.

use crate::{MachineDesign, Record, Thread, Warning};

/// Settings of the normalizer, like `EncoderSettings` of the converter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EncoderSettings {
    /// Longest stitch, in 0.1 mm; longer ones are split.
    pub max_stitch: f64,
    /// Longest jump, in 0.1 mm; longer ones are split.
    pub max_jump: f64,
    /// Whether jumps are always split into full-length steps.
    pub full_jump: bool,
    /// Whether top-level coordinates are rounded (Python rounding).
    pub round: bool,
    /// Whether trims are written as explicit records.
    pub explicit_trim: bool,
}

impl Default for EncoderSettings {
    fn default() -> Self {
        Self {
            max_stitch: f64::INFINITY,
            max_jump: f64::INFINITY,
            full_jump: false,
            round: false,
            explicit_trim: false,
        }
    }
}

/// Output of [`normalize`]: coordinates may stay fractional where the
/// converter keeps them so (gap interpolation).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Normalized {
    /// Normalized records.
    pub records: Vec<Record>,
    /// One thread per colour block.
    pub threads: Vec<Thread>,
    /// Changes made on the way (for example a filler thread).
    pub warnings: Vec<Warning>,
}

/// Normalizes `design` for a writer with `settings`.
pub(crate) fn normalize(_design: &MachineDesign, _settings: &EncoderSettings) -> Normalized {
    Normalized::default()
}
