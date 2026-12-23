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

use crate::hoops::fits_hoop;
use crate::{Command, Extents, Format, Hoop, MachineDesign, WarningCode, WriteError, WriteOptions};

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
    let mut checks = Vec::with_capacity(3);
    let mut fit_percent = None;
    if let Some(hoop) = hoop {
        let extents = design.extents();
        let check = hoop_check(&extents, hoop);
        if check.verdict != Verdict::Ok {
            fit_percent = scale_to_fit(&extents, hoop);
        }
        checks.push(check);
    }
    checks.push(write_check(design, format, options));
    checks.push(colors_check(design, format));
    Compatibility {
        checks,
        fit_percent,
    }
}

/// Machine units (0.1 mm) in one mm.
const UNITS_PER_MM: f64 = 10.0;

fn hoop_check(extents: &Extents, hoop: &Hoop) -> Check {
    let turned_hoop = Hoop {
        width: hoop.height,
        height: hoop.width,
        name: None,
    };
    let as_is = fits_hoop(extents, hoop);
    let turned = !as_is && fits_hoop(extents, &turned_hoop);
    Check {
        kind: CheckKind::Hoop {
            design_mm: [
                extents.width() / UNITS_PER_MM,
                extents.height() / UNITS_PER_MM,
            ],
            hoop_mm: [
                f64::from(hoop.width) / UNITS_PER_MM,
                f64::from(hoop.height) / UNITS_PER_MM,
            ],
            turned,
        },
        verdict: match (as_is, turned) {
            (true, _) => Verdict::Ok,
            (false, true) => Verdict::Warning,
            (false, false) => Verdict::Blocked,
        },
    }
}

/// Largest whole percent, at most 100, that brings the design into the hoop
/// as it is; `None` when the size of the design is not finite.
fn scale_to_fit(extents: &Extents, hoop: &Hoop) -> Option<u32> {
    let (width, height) = (extents.width(), extents.height());
    if !width.is_finite() || !height.is_finite() {
        return None;
    }
    // The product comes first: 29 mm over 100 mm is 29 %, while
    // `0.29 * 100.0` is just below 29 and would lose one percent.
    let percent = (f64::from(hoop.width) * 100.0 / width)
        .min(f64::from(hoop.height) * 100.0 / height)
        .floor()
        .clamp(0.0, 100.0);
    Some(percent as u32)
}

fn write_check(design: &MachineDesign, format: Format, options: &WriteOptions) -> Check {
    let (error, warnings) = match crate::write(format, design, options) {
        Ok(written) => (None, written.warnings.iter().map(|w| w.code).collect()),
        Err(error) => (Some(error), Vec::new()),
    };
    let verdict = if error.is_some() {
        Verdict::Blocked
    } else if warnings.is_empty() {
        Verdict::Ok
    } else {
        Verdict::Warning
    };
    Check {
        kind: CheckKind::Write { error, warnings },
        verdict,
    }
}

fn colors_check(design: &MachineDesign, format: Format) -> Check {
    let kept = !matches!(format, Format::Dst | Format::Exp);
    let blocks = color_blocks(design);
    Check {
        kind: CheckKind::Colors { kept, blocks },
        verdict: if blocks > 1 && !kept {
            Verdict::Warning
        } else {
            Verdict::Ok
        },
    }
}

/// Colour blocks, counted as `ricuci_doc::stats` does: one with the first
/// record, one more per colour change, none in an empty design.
fn color_blocks(design: &MachineDesign) -> usize {
    let count =
        |wanted: fn(Command) -> bool| design.records.iter().filter(|r| wanted(r.command)).count();
    if count(|c| c != Command::End) == 0 {
        0
    } else {
        1 + count(|c| c == Command::ColorChange)
    }
}
