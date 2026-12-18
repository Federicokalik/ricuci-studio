// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/encoder.ts (MIT,
// same author), in turn a port of pyembroidery EmbEncoder.py (MIT, see NOTICE).

//! Pattern normalizer: the port of pyembroidery's `EmbEncoder.Transcoder`
//! that every writer runs with its own settings (maximum stitch and jump,
//! full jumps, rounding).
//!
//! Skeleton of the P3 contract: slice A ports the converter here. The types
//! and the signature of [`normalize`] are fixed; the body is A's.

use crate::{MAX_RECORDS, MachineDesign, Record, Thread, UnsupportedReason, Warning, WriteError};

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
///
/// # Errors
///
/// `TooManyRecords` when the output would pass [`MAX_RECORDS`] (long moves
/// split into many steps).
pub(crate) fn normalize(
    design: &MachineDesign,
    settings: &EncoderSettings,
) -> Result<Normalized, WriteError> {
    use crate::{Command, WarningCode};
    struct Encoder<'a> {
        out: Normalized,
        design: &'a MachineDesign,
        settings: &'a EncoderSettings,
        x: f64,
        y: f64,
        trimmed: bool,
        order: usize,
        overflow: bool,
    }
    impl Encoder<'_> {
        fn add(&mut self, command: Command, x: f64, y: f64) {
            if self.out.records.len() >= MAX_RECORDS {
                self.overflow = true;
                return;
            }
            self.out.records.push(Record::new(x, y, command));
        }
        fn here(&mut self, command: Command) {
            self.add(command, self.x, self.y);
        }
        fn move_to(&mut self, command: Command, x: f64, y: f64) {
            self.add(command, x, y);
            self.x = x;
            self.y = y;
        }
        fn gap(&mut self, x: f64, y: f64, max: f64) {
            let dx = x - self.x;
            let dy = y - self.y;
            if dx.abs() > max || dy.abs() > max {
                let steps = (dx / max).abs().ceil().max((dy / max).abs().ceil());
                // Invalid limits cannot define a finite interpolation.
                if !steps.is_finite() || steps <= 1.0 {
                    return;
                }
                let sx = dx / steps;
                let sy = dy / steps;
                let mut q = 1.0;
                while q < steps && !self.overflow {
                    self.move_to(Command::Jump, self.x + sx, self.y + sy);
                    q += 1.0;
                }
            }
        }
        fn next(&mut self) {
            let thread = if let Some(t) = self.design.threads.get(self.order) {
                t.clone()
            } else {
                // A fixed filler, where pyembroidery picks a random thread.
                let warned = self
                    .out
                    .warnings
                    .iter()
                    .any(|w| w.code == WarningCode::FillerThread);
                if !warned {
                    self.out.warnings.push(Warning {
                        code: WarningCode::FillerThread,
                        message: "The design has more color blocks than threads; \
                                  missing colors were written as black."
                            .into(),
                    });
                }
                Thread {
                    rgb: 0,
                    description: Some("Filler".into()),
                    ..Thread::default()
                }
            };
            self.out.threads.push(thread);
            if self.order != 0 {
                self.here(Command::ColorChange);
            }
            self.order += 1;
            self.trimmed = true;
        }
    }
    let mut e = Encoder {
        out: Normalized::default(),
        design,
        settings,
        x: 0.0,
        y: 0.0,
        trimmed: true,
        order: 0,
        overflow: false,
    };
    let mut ended = false;
    for r in &design.records {
        let (x, y) = if e.settings.round {
            (crate::binary::pyround(r.x), crate::binary::pyround(r.y))
        } else {
            (r.x, r.y)
        };
        match r.command {
            Command::Stitch => {
                if e.trimmed {
                    if e.order == 0 {
                        e.next();
                    }
                    e.trimmed = false;
                    e.gap(x, y, e.settings.max_jump);
                    if e.settings.full_jump && (e.x != x || e.y != y) {
                        e.move_to(Command::Jump, x, y);
                    }
                } else {
                    e.gap(x, y, e.settings.max_stitch);
                }
                e.move_to(Command::Stitch, x, y);
            }
            Command::Jump => {
                e.gap(x, y, e.settings.max_jump);
                e.move_to(Command::Jump, x, y);
            }
            Command::Trim => {
                if !e.trimmed {
                    e.here(Command::Trim);
                    e.trimmed = true;
                }
            }
            Command::ColorChange => {
                if !e.trimmed && e.settings.explicit_trim {
                    e.here(Command::Trim);
                }
                e.next();
            }
            Command::Stop => {
                e.here(Command::Stop);
                e.trimmed = true;
            }
            Command::End => {
                e.here(Command::End);
                ended = true;
                break;
            }
        }
    }
    if !ended {
        e.here(Command::End);
    }
    if e.overflow {
        return Err(WriteError::Unsupported(UnsupportedReason::TooManyRecords));
    }
    Ok(e.out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;
    #[test]
    fn rounds_and_splits_long_stitches() {
        let design = MachineDesign {
            records: vec![
                Record::new(0.5, 1.5, Command::Stitch),
                Record::new(10.0, 2.0, Command::Stitch),
            ],
            threads: vec![Thread::rgb(42)],
            ..MachineDesign::default()
        };
        let settings = EncoderSettings {
            max_stitch: 4.0,
            round: true,
            ..EncoderSettings::default()
        };
        let out = normalize(&design, &settings).unwrap();
        assert_eq!(
            out.records,
            vec![
                Record::new(0.0, 2.0, Command::Stitch),
                Record::new(10.0 / 3.0, 2.0, Command::Jump),
                Record::new(20.0 / 3.0, 2.0, Command::Jump),
                Record::new(10.0, 2.0, Command::Stitch),
                Record::new(10.0, 2.0, Command::End)
            ]
        );
        assert!(out.warnings.is_empty());
    }
    #[test]
    fn missing_threads_report_once() {
        let d = MachineDesign {
            records: vec![
                Record::new(0.0, 0.0, Command::Stitch),
                Record::new(0.0, 0.0, Command::ColorChange),
            ],
            ..MachineDesign::default()
        };
        let out = normalize(&d, &EncoderSettings::default()).unwrap();
        assert_eq!(out.threads.len(), 2);
        assert_eq!(out.warnings.len(), 1);
    }
}
