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

/// Most owned threads the colour replacement considers; with more, the
/// colours of the file stay ([`Note::OwnedSkipped`]).
pub const MAX_OWNED_THREADS: usize = 1000;

/// Most colour comparisons (distinct colours × owned threads) of one
/// replacement; beyond, the colours of the file stay.
pub const MAX_COLOR_WORK: usize = 2_000_000;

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
    /// Too many owned threads or colours to compare: the colours of the
    /// file stay for every target.
    OwnedSkipped {
        /// Owned threads given.
        owned: usize,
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
/// `FillerThread` is informational: missing source colours do not make a conversion changed.
#[must_use]
pub fn convert(bytes: &[u8], name: &str, targets: &[Target], options: &Options) -> FileReport {
    let from = crate::detect(bytes).or_else(|| Format::from_name(name));
    let result = from.map_or(Err(ReadError::BadSignature), |format| {
        crate::read(format, bytes)
    });
    match result {
        Ok(design) => convert_design(&design, from, name, targets, options),
        Err(error) => FileReport {
            name: name.to_owned(),
            from,
            size: None,
            stitches: 0,
            outcome: Outcome::Unreadable,
            notes: vec![Note::Read(error)],
            outputs: Vec::new(),
        },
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
    let extents = design.extents();
    let mut report = FileReport {
        name: name.to_owned(),
        from,
        size: Some((
            extents.width().max(0.0).ceil() as u32,
            extents.height().max(0.0).ceil() as u32,
        )),
        stitches: design
            .records
            .iter()
            .filter(|r| r.command == crate::Command::Stitch)
            .count(),
        outcome: Outcome::Done,
        notes: Vec::new(),
        outputs: Vec::new(),
    };
    let mut changed = false;
    let mut too_large = false;
    // The replacement does not depend on the target: once per design, one
    // comparison per distinct colour (review P9).
    let replacement = options
        .owned_threads
        .as_deref()
        .and_then(|owned| owned_replacement(&design.threads, owned, &mut report.notes));
    for (index, target) in targets.iter().enumerate() {
        let format = target.format();
        let mut current = design.clone();
        let mut scale = 100_u8;
        let mut chosen = None;
        if let Target::Machine { hoops, .. } = target {
            let fitting = hoops
                .iter()
                .enumerate()
                .filter(|(_, h)| {
                    (extents.width() <= f64::from(h.width)
                        && extents.height() <= f64::from(h.height))
                        || (extents.width() <= f64::from(h.height)
                            && extents.height() <= f64::from(h.width))
                })
                .min_by_key(|(_, h)| u64::from(h.width) * u64::from(h.height));
            if let Some((_, hoop)) = fitting {
                if extents.width() > f64::from(hoop.width)
                    || extents.height() > f64::from(hoop.height)
                {
                    report.notes.push(Note::FitsTurned { target: index });
                }
                chosen = Some(hoop.clone());
            } else if options.fit
                && let Some(hoop) = hoops
                    .iter()
                    .max_by_key(|h| u64::from(h.width) * u64::from(h.height))
            {
                let percent = (f64::from(hoop.width) * 100.0 / extents.width())
                    .min(f64::from(hoop.height) * 100.0 / extents.height())
                    .floor()
                    .clamp(0.0, 100.0) as u8;
                if percent >= MIN_FIT_PERCENT {
                    let cx = (extents.min_x + extents.max_x) / 2.0;
                    let cy = (extents.min_y + extents.max_y) / 2.0;
                    for record in &mut current.records {
                        record.x = (cx + (record.x - cx) * f64::from(percent) / 100.0).round();
                        record.y = (cy + (record.y - cy) * f64::from(percent) / 100.0).round();
                    }
                    scale = percent;
                    chosen = Some(hoop.clone());
                    report.notes.push(Note::Scaled {
                        target: index,
                        percent,
                    });
                    changed = true;
                }
            }
            if chosen.is_none() {
                report.notes.push(Note::TooLarge { target: index });
                too_large = true;
                continue;
            }
        }
        if let Some(map) = &replacement {
            let mut count = 0;
            for thread in &mut current.threads {
                if let Some(&rgb) = map.get(&thread.rgb)
                    && rgb != thread.rgb
                {
                    *thread = crate::Thread::rgb(rgb);
                    count += 1;
                }
            }
            if count > 0 {
                report.notes.push(Note::ColorsReplaced {
                    target: index,
                    count,
                });
                changed = true;
            }
        }
        let write_options = crate::WriteOptions {
            label: options.label.clone(),
            hoop: chosen.clone(),
            ..Default::default()
        };
        if matches!(format, Format::Dst | Format::Exp) {
            report.notes.push(Note::NoColors { target: index });
        }
        match crate::write(format, &current, &write_options) {
            Ok(written) => {
                for warning in written.warnings {
                    report.notes.push(Note::Warning {
                        target: index,
                        code: warning.code,
                    });
                    if warning.code != WarningCode::FillerThread {
                        changed = true;
                    }
                }
                report.outputs.push(Output {
                    target: index,
                    format,
                    hoop: chosen,
                    scale_percent: scale,
                    bytes: written.bytes,
                });
            }
            Err(error) => report.notes.push(Note::Write {
                target: index,
                error,
            }),
        }
    }
    report.outcome = if report.outputs.len() == targets.len() {
        if changed {
            Outcome::Changed
        } else {
            Outcome::Done
        }
    } else if report.outputs.is_empty() && too_large {
        Outcome::NeedsSplit
    } else {
        Outcome::PartlySkipped
    };
    report
}

/// The owned thread nearest to each distinct colour of `threads`, or
/// `None` with [`Note::OwnedSkipped`] when the work is beyond the limits.
fn owned_replacement(
    threads: &[crate::Thread],
    owned: &[u32],
    notes: &mut Vec<Note>,
) -> Option<std::collections::BTreeMap<u32, u32>> {
    if owned.is_empty() {
        return None;
    }
    let distinct: std::collections::BTreeSet<u32> = threads.iter().map(|t| t.rgb).collect();
    if owned.len() > MAX_OWNED_THREADS
        || distinct.len().saturating_mul(owned.len()) > MAX_COLOR_WORK
    {
        notes.push(Note::OwnedSkipped { owned: owned.len() });
        return None;
    }
    let labs: Vec<ricuci_threads::Lab> =
        owned.iter().map(|&rgb| ricuci_threads::lab(rgb)).collect();
    let mut map = std::collections::BTreeMap::new();
    for rgb in distinct {
        let target = ricuci_threads::lab(rgb);
        let mut best: Option<(usize, f64)> = None;
        for (i, lab) in labs.iter().enumerate() {
            let d = ricuci_threads::delta_e(target, *lab);
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((i, d));
            }
        }
        if let Some((i, _)) = best {
            map.insert(rgb, owned[i]);
        }
    }
    Some(map)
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
    let extents = design.extents();
    let (index, hoop) = hoops
        .iter()
        .enumerate()
        .filter(|(_, h)| {
            (extents.width() <= f64::from(h.width) && extents.height() <= f64::from(h.height))
                || (extents.width() <= f64::from(h.height)
                    && extents.height() <= f64::from(h.width))
        })
        .min_by_key(|(_, h)| u64::from(h.width) * u64::from(h.height))?;
    let options = crate::WriteOptions {
        hoop: Some(hoop.clone()),
        ..Default::default()
    };
    Some((
        index,
        crate::compat::compatibility(design, format, Some(hoop), &options),
    ))
}
