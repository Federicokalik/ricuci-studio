// SPDX-License-Identifier: AGPL-3.0-or-later

//! Batch conversion, one file at a time (ADR 0027).
//!
//! [`convert`] reads a machine file, [`convert_design`] takes a design the
//! caller already has (for example a `.ric` stitched by the app); both apply
//! the [`Options`] and write one file per [`Target`]. The result is a
//! [`FileReport`]: an [`Outcome`], [`Note`]s and the written [`Output`]s.
//!
//! Rules:
//! - pure: no I/O, no clock; the caller reads the input and writes the
//!   outputs (names follow the app's rules, ADR 0027 point 5);
//! - a failure on one target never stops the others; a failure to read gives
//!   [`Outcome::Unreadable`] and no output;
//! - deterministic: same input, same report and same bytes.

use crate::compat::Compatibility;
use crate::{Format, Hoop, MachineDesign, ReadError, WarningCode, WriteError};

/// Smallest scale of «adatta al telaio», percent (ADR 0027, point 3).
pub const MIN_FIT_PERCENT: u8 = 80;

/// Where a file goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A machine of «Le mie macchine»: its format and its hoops, smallest
    /// first. The design goes in the smallest hoop it fits.
    Machine {
        /// Name, for the report and the file name.
        name: String,
        /// The format the machine reads.
        format: Format,
        /// The machine's hoops.
        hoops: Vec<Hoop>,
    },
    /// A format without a machine: rewrite only, no hoop check.
    Format(Format),
}

impl Target {
    /// The format written for this target.
    #[must_use]
    pub fn format(&self) -> Format {
        match self {
            Self::Machine { format, .. } | Self::Format(format) => *format,
        }
    }
}

/// What the conversion may change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Check before writing: hoop, number of colours, stitches too long.
    pub check: bool,
    /// Scale down to fit the hoop, to [`MIN_FIT_PERCENT`] at most; beyond, the
    /// file needs a division and is not written for that target.
    pub fit: bool,
    /// Owned threads (`0xRRGGBB`): every colour becomes the nearest of these.
    /// `None` keeps the colours.
    pub owned_threads: Option<Vec<u32>>,
    /// Design name written into the formats that keep it.
    pub label: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            check: true,
            fit: true,
            owned_threads: None,
            label: None,
        }
    }
}

/// The result of a file, for the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// Every target written without changes.
    Done,
    /// Every target written, some with changes (scale, colours).
    Changed,
    /// Some targets written, others not.
    PartlySkipped,
    /// The file cannot be read: nothing written.
    Unreadable,
    /// Too large for every machine target even at [`MIN_FIT_PERCENT`]:
    /// nothing written, divide it on more hoops.
    NeedsSplit,
}

/// A detail of the report, turned into text by the app.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Note {
    /// The file cannot be read.
    Read(ReadError),
    /// The design was scaled to `percent` for target `target` (index).
    Scaled {
        /// Index of the target.
        target: usize,
        /// Scale, percent.
        percent: u8,
    },
    /// `count` colours were replaced with owned threads for `target`.
    ColorsReplaced {
        /// Index of the target.
        target: usize,
        /// Replaced colours.
        count: usize,
    },
    /// The design fits the hoop of `target` only turned by 90°: the file is
    /// written as it is, the user turns it on the machine (as the hoop check
    /// of ADR 0023 says).
    FitsTurned {
        /// Index of the target.
        target: usize,
    },
    /// The design does not fit the hoops of `target`, even scaled.
    TooLarge {
        /// Index of the target.
        target: usize,
    },
    /// The format of `target` keeps no colours: they go on the work sheet.
    NoColors {
        /// Index of the target.
        target: usize,
    },
    /// The writer of `target` changed something.
    Warning {
        /// Index of the target.
        target: usize,
        /// What.
        code: WarningCode,
    },
    /// The writer of `target` refused the design.
    Write {
        /// Index of the target.
        target: usize,
        /// Why.
        error: WriteError,
    },
}

/// A written file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Index of the target.
    pub target: usize,
    /// Format written.
    pub format: Format,
    /// The hoop chosen for a machine target.
    pub hoop: Option<Hoop>,
    /// Scale applied, percent (100 when none).
    pub scale_percent: u8,
    /// File content.
    pub bytes: Vec<u8>,
}

/// The report of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReport {
    /// File name as given.
    pub name: String,
    /// Format read; `None` when not recognised.
    pub from: Option<Format>,
    /// Size of the design, 0.1 mm (width, height); `None` when unreadable.
    pub size: Option<(u32, u32)>,
    /// Stitches of the design.
    pub stitches: usize,
    /// The result.
    pub outcome: Outcome,
    /// Details, in order.
    pub notes: Vec<Note>,
    /// Written files, in target order.
    pub outputs: Vec<Output>,
}

/// Convert the machine file `bytes` named `name` for every target.
#[must_use]
pub fn convert(bytes: &[u8], name: &str, targets: &[Target], options: &Options) -> FileReport {
    // W0 skeleton (slice T).
    let _ = (bytes, targets, options);
    FileReport {
        name: name.to_owned(),
        from: None,
        size: None,
        stitches: 0,
        outcome: Outcome::Unreadable,
        notes: Vec::new(),
        outputs: Vec::new(),
    }
}

/// Convert a design the caller already has (`from`: its format, if any).
#[must_use]
pub fn convert_design(
    design: &MachineDesign,
    from: Option<Format>,
    name: &str,
    targets: &[Target],
    options: &Options,
) -> FileReport {
    // W0 skeleton (slice T).
    let _ = (design, targets, options);
    FileReport {
        name: name.to_owned(),
        from,
        size: None,
        stitches: 0,
        outcome: Outcome::Unreadable,
        notes: Vec::new(),
        outputs: Vec::new(),
    }
}

/// The compatibility used by [`convert`] for a machine target, exposed for
/// the Libreria's «Sulle tue macchine» (ADR 0026, point 5): the smallest hoop
/// of `hoops` the design fits, with its checks.
#[must_use]
pub fn best_hoop(
    design: &MachineDesign,
    format: Format,
    hoops: &[Hoop],
) -> Option<(usize, Compatibility)> {
    // W0 skeleton (slice T).
    let _ = (design, format, hoops);
    None
}
