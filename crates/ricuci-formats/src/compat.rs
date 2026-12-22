// SPDX-License-Identifier: AGPL-3.0-or-later

//! Compatibility of a design with a machine format and hoop (ADR 0023,
//! point 3).
//!
//! # Rules
//!
//! - No machine limit we do not know: only the hoop, a trial write in the
//!   format (an error blocks, a warning is shown) and whether the format
//!   keeps the colours. The sewing check of the document is the app's part.
//! - **Hoop**: the box of the records fits the hoop as it is, or turned by
//!   90° (then the design must be turned: a warning with the action). Without
//!   a hoop the check is skipped.
//! - **Scale to fit**: the largest scale, at most 1, that makes the design
//!   fit the hoop as it is, rounded down to a whole percent.
//! - **Colours**: DST and EXP keep no colours; the sequence goes on the work
//!   sheet (a warning, never a block).
//! - Pure: the trial write is the real [`crate::write`], its bytes thrown
//!   away.

use crate::{Format, Hoop, MachineDesign, WarningCode, WriteError, WriteOptions};

/// What one check looked at.
#[derive(Debug, Clone, PartialEq)]
pub enum CheckKind {
    /// The design in the hoop: sizes in mm.
    Hoop {
        /// Width and height of the design.
        design_mm: [f64; 2],
        /// Width and height of the hoop.
        hoop_mm: [f64; 2],
        /// It fits only turned by 90°.
        turned: bool,
    },
    /// The trial write in the format.
    Write {
        /// The error, when the format cannot store the design.
        error: Option<WriteError>,
        /// The changes the writer had to make.
        warnings: Vec<WarningCode>,
    },
    /// The format keeps the colours of the threads.
    Colors {
        /// `true` when the file keeps them.
        kept: bool,
        /// Colour blocks of the design.
        blocks: usize,
    },
}

/// How a check went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Verdict {
    /// Nothing to do.
    Ok,
    /// The file is written; something to know or to do by hand.
    Warning,
    /// The file cannot go to this machine as it is.
    Blocked,
}

/// One check with its verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// What was checked.
    pub kind: CheckKind,
    /// How it went.
    pub verdict: Verdict,
}

/// Every check of a design for one format and hoop.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Compatibility {
    /// In the order of the rules: hoop, write, colours.
    pub checks: Vec<Check>,
    /// Largest whole-percent scale ≤ 100 that fits the hoop as it is; `None`
    /// without a hoop or when it fits already.
    pub fit_percent: Option<u32>,
}

impl Compatibility {
    /// The worst verdict; [`Verdict::Ok`] without checks.
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        self.checks
            .iter()
            .map(|c| c.verdict)
            .max()
            .unwrap_or(Verdict::Ok)
    }

    /// Nothing blocks the file.
    #[must_use]
    pub fn can_send(&self) -> bool {
        self.verdict() != Verdict::Blocked
    }
}

/// The checks of `design` for `format` and `hoop` (module rules). `options`
/// are the ones of the real write: name, date, hoop, trims.
#[must_use]
pub fn compatibility(
    design: &MachineDesign,
    format: Format,
    hoop: Option<&Hoop>,
    options: &WriteOptions,
) -> Compatibility {
    // W0 placeholder of the P8 contracts: slice M writes the body.
    let _ = (design, format, hoop, options);
    Compatibility::default()
}
