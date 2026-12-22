// SPDX-License-Identifier: AGPL-3.0-or-later

//! From a machine design to a document of stitch blocks (ADR 0013,
//! point 10).
//!
//! # Rules
//!
//! - One [`ObjectBody::StitchBlock`] per colour block, with the thread of the
//!   block (`None` when the file has none for it). The `ColorChange` record
//!   that opens a block is kept in `color_change_at`; `End` records are
//!   dropped.
//! - **Hoop**: the hoop of the file when the design is not larger than it;
//!   otherwise, for each axis, the size of the design plus 10 mm, rounded up
//!   to 10 mm, at least 100 mm (P4). A hoop computed here is not declared:
//!   the export does not write it.
//! - **Centring**: a design that does not fit in its hoop around the origin
//!   moves so that the centre of its bounding box is at the origin. The move
//!   is a whole number of 0.1 mm, applied to the records before the
//!   conversion: an imported file exports with the same stitches, shifted.
//! - **Units**: this is the only conversion from machine records (0.1 mm,
//!   y down) to the model (mm, y up): `x / 10`, `−y / 10`.
//! - **Limits**: at most [`MAX_OBJECTS`] blocks and [`MAX_BLOCK_POINTS`]
//!   records, finite coordinates within
//!   [`ricuci_stitch::MAX_COORDINATE_MM`] after centring.

use std::fmt;

use ricuci_geom::Vec2;

use crate::document::{DocSettings, Document, HoopSize, MAX_BLOCK_POINTS, MAX_OBJECTS};
use crate::machine::{Command, MachineDesign};
use crate::object::{BlockKind, BlockPoint, Object, ObjectBody, ObjectId};

/// Margin around a design without a hoop that fits, mm.
const HOOP_MARGIN_MM: f64 = 10.0;
/// Step of a computed hoop, mm.
const HOOP_STEP_MM: f64 = 10.0;

/// Why a machine design cannot become a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportError {
    /// More than [`MAX_OBJECTS`] colour blocks.
    TooManyObjects,
    /// More than [`MAX_BLOCK_POINTS`] records.
    TooManyPoints,
    /// A coordinate is NaN or infinite.
    NonFinite,
    /// The design is larger than the engine's coordinate range.
    OutOfRange,
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooManyObjects => "too many colour blocks",
            Self::TooManyPoints => "too many records",
            Self::NonFinite => "a coordinate is not finite",
            Self::OutOfRange => "the design is too large",
        })
    }
}

impl std::error::Error for ImportError {}

impl Document {
    /// The document of a machine design: one stitch block per colour block,
    /// named by `block_name(n)` with `n` from 1.
    ///
    /// # Errors
    ///
    /// [`ImportError`] beyond the limits of the module rules.
    pub fn from_machine(
        design: &MachineDesign,
        block_name: impl Fn(usize) -> String,
    ) -> Result<Self, ImportError> {
        let records: Vec<_> = design
            .records
            .iter()
            .filter(|r| r.command != Command::End)
            .collect();
        if records.len() > MAX_BLOCK_POINTS {
            return Err(ImportError::TooManyPoints);
        }
        if records.iter().any(|r| !r.x.is_finite() || !r.y.is_finite()) {
            return Err(ImportError::NonFinite);
        }
        let blocks = 1 + records
            .iter()
            .filter(|r| r.command == Command::ColorChange)
            .count();
        if blocks > MAX_OBJECTS {
            return Err(ImportError::TooManyObjects);
        }

        let mut doc = Self {
            info: {
                let mut info = design.info.clone();
                for field in [
                    &mut info.name,
                    &mut info.category,
                    &mut info.author,
                    &mut info.keywords,
                    &mut info.comments,
                ] {
                    truncate_option(field);
                }
                info
            },
            hoop: HoopSize {
                declared: false,
                ..HoopSize::default()
            },
            // A file read from a machine: no automatic holes or merges
            // (ADR 0017, point 3).
            settings: DocSettings::imported(),
            ..Self::default()
        };
        let Some(e) = extents(&records) else {
            if let Some(h) = &design.hoop
                && h.width > 0
                && h.height > 0
                && h.width <= 40_000
                && h.height <= 40_000
            {
                doc.hoop = file_hoop(h);
            }
            return Ok(doc);
        };

        let size = [(e[2] - e[0]) / 10.0, (e[3] - e[1]) / 10.0];
        doc.hoop = match &design.hoop {
            Some(h) if h.width > 0 && h.height > 0 && h.width <= 40_000 && h.height <= 40_000 => {
                let hoop = file_hoop(h);
                if size[0] <= hoop.width_mm && size[1] <= hoop.height_mm {
                    hoop
                } else {
                    computed_hoop(size)
                }
            }
            _ => computed_hoop(size),
        };

        // Half the hoop in 0.1 mm; the design fits if no record is outside.
        let half = [doc.hoop.width_mm * 5.0, doc.hoop.height_mm * 5.0];
        let fits = e[0] >= -half[0] && e[2] <= half[0] && e[1] >= -half[1] && e[3] <= half[1];
        let shift = if fits {
            [0.0, 0.0]
        } else {
            [
                -((e[0] + e[2]) / 2.0).round(),
                -((e[1] + e[3]) / 2.0).round(),
            ]
        };
        let to_model = |x: f64, y: f64| Vec2::new((x + shift[0]) / 10.0, -(y + shift[1]) / 10.0);
        let limit = ricuci_stitch::MAX_COORDINATE_MM;
        for corner in [to_model(e[0], e[1]), to_model(e[2], e[3])] {
            if !corner.x.is_finite()
                || !corner.y.is_finite()
                || corner.x.abs() > limit
                || corner.y.abs() > limit
            {
                return Err(ImportError::OutOfRange);
            }
        }

        let mut points: Vec<BlockPoint> = Vec::new();
        let mut color_change_at = None;
        for r in &records {
            let pos = to_model(r.x, r.y);
            let kind = match r.command {
                Command::Stitch => BlockKind::Stitch,
                Command::Jump => BlockKind::Jump,
                Command::Trim => BlockKind::Trim,
                Command::Stop => BlockKind::Stop,
                Command::ColorChange => {
                    push_block(
                        &mut doc,
                        design,
                        &block_name,
                        std::mem::take(&mut points),
                        color_change_at,
                    );
                    color_change_at = Some(pos);
                    continue;
                }
                Command::End => continue,
            };
            points.push(BlockPoint { pos, kind });
        }
        push_block(&mut doc, design, &block_name, points, color_change_at);
        crate::validate::document(&doc).map_err(|_| ImportError::OutOfRange)?;
        Ok(doc)
    }
}

fn truncate(mut value: String) -> String {
    let mut end = value.len().min(crate::validate::MAX_TEXT_BYTES);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value.truncate(end);
    value
}

fn truncate_option(value: &mut Option<String>) {
    if let Some(text) = value.take() {
        *value = Some(truncate(text));
    }
}

/// Appends the next block, with the thread of its index.
fn push_block(
    doc: &mut Document,
    design: &MachineDesign,
    block_name: &impl Fn(usize) -> String,
    points: Vec<BlockPoint>,
    color_change_at: Option<Vec2>,
) {
    let index = doc.objects.len();
    doc.objects.push(Object {
        id: ObjectId(doc.next_id),
        name: truncate(block_name(index + 1)),
        thread: design.threads.get(index).cloned().map(|mut thread| {
            for field in [
                &mut thread.catalog,
                &mut thread.description,
                &mut thread.brand,
                &mut thread.chart,
            ] {
                truncate_option(field);
            }
            thread.rgb &= 0x00ff_ffff;
            thread
        }),
        body: ObjectBody::StitchBlock {
            points,
            color_change_at,
        },
    });
    doc.next_id += 1;
}

/// `[min_x, min_y, max_x, max_y]` of the records, 0.1 mm.
fn extents(records: &[&crate::machine::Record]) -> Option<[f64; 4]> {
    records.iter().fold(None, |acc, r| {
        Some(acc.map_or([r.x, r.y, r.x, r.y], |b: [f64; 4]| {
            [b[0].min(r.x), b[1].min(r.y), b[2].max(r.x), b[3].max(r.y)]
        }))
    })
}

fn file_hoop(h: &crate::machine::Hoop) -> HoopSize {
    HoopSize {
        width_mm: f64::from(h.width) / 10.0,
        height_mm: f64::from(h.height) / 10.0,
        name: h.name.clone().map(truncate),
        declared: true,
    }
}

fn computed_hoop(size: [f64; 2]) -> HoopSize {
    let side = |s: f64| {
        (((s + HOOP_MARGIN_MM) / HOOP_STEP_MM).ceil() * HOOP_STEP_MM)
            .clamp(HoopSize::MIN_MM, 2.0 * ricuci_stitch::MAX_COORDINATE_MM)
    };
    HoopSize {
        width_mm: side(size[0]),
        height_mm: side(size[1]),
        name: None,
        declared: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::{Hoop, Record, Thread};
    use crate::stitching::StitchCache;

    fn name(n: usize) -> String {
        format!("Blocco {n}")
    }

    fn design(records: &[(f64, f64, Command)]) -> MachineDesign {
        MachineDesign {
            records: records
                .iter()
                .map(|&(x, y, c)| Record::new(x, y, c))
                .collect(),
            ..MachineDesign::default()
        }
    }

    #[test]
    fn colour_blocks_become_objects_and_export_unchanged() {
        let mut d = design(&[
            (0.0, 0.0, Command::Jump),
            (10.0, -20.0, Command::Stitch),
            (10.0, -20.0, Command::Trim),
            (12.0, -20.0, Command::ColorChange),
            (30.0, 10.0, Command::Stitch),
            (30.0, 10.0, Command::Stop),
            (31.0, 10.0, Command::Stitch),
            (31.0, 10.0, Command::End),
        ]);
        d.threads = vec![Thread::rgb(0x112233), Thread::rgb(0x445566)];
        let doc = Document::from_machine(&d, name).unwrap();
        assert_eq!(doc.objects.len(), 2);
        assert_eq!(doc.objects[1].name, "Blocco 2");
        assert_eq!(doc.objects[1].thread, Some(Thread::rgb(0x445566)));
        assert_eq!(doc.next_id, 2);
        assert!(!doc.hoop.declared);
        assert_eq!((doc.hoop.width_mm, doc.hoop.height_mm), (100.0, 100.0));
        match &doc.objects[0].body {
            ObjectBody::StitchBlock { points, .. } => {
                assert_eq!(points[1].pos, Vec2::new(1.0, 2.0));
            }
            ObjectBody::Shape { .. } | ObjectBody::Text(_) => panic!("a block"),
        }

        let out = doc.to_machine(&mut StitchCache::new());
        d.records.pop();
        assert_eq!(out.design.records, d.records);
        assert_eq!(out.design.threads, d.threads);
        assert_eq!(out.design.hoop, None);
    }

    #[test]
    fn a_design_outside_its_hoop_is_centred_by_whole_tenths() {
        // From (1000, 0) to (1201, 300): 20.1 × 30 mm, centre (1100.5, 150).
        let mut d = design(&[
            (1000.0, 0.0, Command::Stitch),
            (1201.0, 300.0, Command::Stitch),
        ]);
        d.hoop = Some(Hoop {
            width: 1300,
            height: 1800,
            name: Some("130x180".into()),
        });
        let doc = Document::from_machine(&d, name).unwrap();
        assert_eq!(doc.hoop.width_mm, 130.0);
        assert!(doc.hoop.declared);
        match &doc.objects[0].body {
            ObjectBody::StitchBlock { points, .. } => {
                // Shift −1101 (round half away from zero), −150.
                assert_eq!(points[0].pos, Vec2::new(-10.1, 15.0));
                assert_eq!(points[1].pos, Vec2::new(10.0, -15.0));
            }
            ObjectBody::Shape { .. } | ObjectBody::Text(_) => panic!("a block"),
        }
    }

    #[test]
    fn limits_are_checked() {
        let nan = design(&[(f64::NAN, 0.0, Command::Stitch)]);
        assert_eq!(
            Document::from_machine(&nan, name),
            Err(ImportError::NonFinite)
        );
        let huge = design(&[
            (-50_000.0, 0.0, Command::Stitch),
            (50_000.0, 0.0, Command::Stitch),
        ]);
        assert_eq!(
            Document::from_machine(&huge, name),
            Err(ImportError::OutOfRange)
        );
        let empty = Document::from_machine(&MachineDesign::default(), name).unwrap();
        assert!(empty.objects.is_empty());
        assert!(!empty.hoop.declared);
        assert_eq!(empty.hoop.width_mm, HoopSize::MIN_MM);
    }
}
