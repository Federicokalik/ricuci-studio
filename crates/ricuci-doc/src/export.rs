// SPDX-License-Identifier: AGPL-3.0-or-later

//! From the document to the machine design (ADR 0013, point 9).
//!
//! # Rules
//!
//! - The stitches of the objects follow the sewing order.
//! - **Units**: a shape's stitches are [`StitchPoint`]s (0.1 mm integers,
//!   y down, from the one quantisation of `ricuci-stitch`) and become
//!   records unchanged. A stitch block's points go back to records as
//!   `x · 10`, `−y · 10`, without rounding: the writer quantises them, as it
//!   did when the file was read.
//! - **Colour change** between two objects unless both have a thread and the
//!   threads are equal. Before a stitch block with `color_change_at`, the
//!   `ColorChange` record goes there (the file comes back unchanged);
//!   otherwise at the last record of the previous object.
//! - **Trim** between two objects with the same thread when the next one
//!   starts with a jump longer than [`DocSettings::trim_jump_mm`], unless the
//!   previous object already ends with a trim.
//! - No `End` record: like a design that was read, the writer ends the file.
//! - **Threads**: one per colour block. Without any thread (a DST opened and
//!   exported) the list stays empty, as in the file; otherwise a block without
//!   a thread gets [`FALLBACK_PALETTE`] by block index.
//! - The hoop goes into the design only when it is declared.
//! - **Budget** (second and third round of the P6 review): the boolean
//!   operations of the fills with contours or knockouts charge one budget of
//!   [`DOC_WORK_UNITS`], in sewing order, each distinct task once
//!   ([`crate::stitching`]): a knockout shared by many fills costs its cover
//!   and its shrunk cover once. A fill whose operations do not fit is
//!   skipped with [`StitchError::TooLarge`]; the objects after it that need
//!   no boolean operation are sewn.
//!
//! [`DocSettings::trim_jump_mm`]: crate::DocSettings::trim_jump_mm
//! [`FALLBACK_PALETTE`]: crate::FALLBACK_PALETTE

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use ricuci_stitch::{AppliqueParams, Kind, StitchError, StitchPoint};

use crate::FALLBACK_PALETTE;
use crate::document::{Document, MAX_DOCUMENT_STITCHES};
use crate::machine::{Command, Hoop, MachineDesign, Record, Thread};
use crate::object::{BlockKind, BlockPoint, Object, ObjectBody, ObjectId, StitchSpec};
use crate::stitching::{Budget, StitchCache, Tasks};

/// Units of boolean work of one export: the fills that do not fit have no
/// stitches (module rules). Tuned in the third round of the P6 review, with
/// every task charged once per export: 1000 ellipses with four holes each
/// take 442 M units and are all sewn (2.4 s); a document that spends them
/// all opens in about 3 s in a release build (5.8 ns a unit on the
/// shrinks of curved fills, the costliest tasks measured).
pub const DOC_WORK_UNITS: u64 = 500_000_000;

/// The records of one object in the machine design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectSpan {
    /// The object.
    pub id: ObjectId,
    /// Its records, without the colour change or trim before them.
    pub records: Range<usize>,
}

/// An object left out of the export because it has no stitches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedObject {
    /// The object.
    pub id: ObjectId,
    /// Why the engine refused it.
    pub error: StitchError,
}

/// The machine design of a document, with where each object went.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MachineOutput {
    /// Records, threads, hoop and texts for `ricuci_formats::write`.
    pub design: MachineDesign,
    /// One span per exported object, in sewing order.
    pub spans: Vec<ObjectSpan>,
    /// Shapes without stitches, in sewing order.
    pub skipped: Vec<SkippedObject>,
}

impl Document {
    /// The machine design of the document (see the module rules).
    pub fn to_machine(&self, cache: &mut StitchCache) -> MachineOutput {
        self.to_machine_within(cache, &mut Budget::new(DOC_WORK_UNITS))
    }

    /// As [`Self::to_machine`], charging `budget`.
    pub(crate) fn to_machine_within(
        &self,
        cache: &mut StitchCache,
        budget: &mut Budget,
    ) -> MachineOutput {
        // The outlines of the texts come first and leave less to the rest; a
        // budget that ends here refuses the tasks below, one by one.
        let _ = budget.spend(cache.lay_out(self));
        // One map for every object: a knockout costs one lookup.
        let positions: HashMap<ObjectId, usize> = self
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        let mut tasks = Tasks::new(budget);
        let mut out = MachineOutput::default();
        let mut threads: Vec<Option<Thread>> = Vec::new();
        let mut previous: Option<&Object> = None;

        for object in &self.objects {
            if out.design.records.len() > MAX_DOCUMENT_STITCHES {
                out.skipped.push(SkippedObject {
                    id: object.id,
                    error: StitchError::TooLarge,
                });
                continue;
            }
            let records = match object_records(self, object, cache, &positions, &mut tasks) {
                Ok(records) => records,
                Err(error) => {
                    out.skipped.push(SkippedObject {
                        id: object.id,
                        error,
                    });
                    continue;
                }
            };
            let block_colour_change = matches!(
                object.body,
                ObjectBody::StitchBlock {
                    color_change_at: Some(_),
                    ..
                }
            );
            // An empty block keeps its colour change, so the file comes back
            // unchanged; any other empty object is left out.
            if records.is_empty() && !(block_colour_change && previous.is_some()) {
                continue;
            }
            let design = &mut out.design;
            match (previous, design.records.last().copied()) {
                (Some(before), Some(last)) => {
                    if new_colour_block(before, object) {
                        let at = match &object.body {
                            ObjectBody::StitchBlock {
                                color_change_at: Some(p),
                                ..
                            } => Record::new(p.x * 10.0, -p.y * 10.0, Command::ColorChange),
                            _ => Record::new(last.x, last.y, Command::ColorChange),
                        };
                        design.records.push(at);
                        threads.push(object.thread.clone());
                    } else if records
                        .first()
                        .is_some_and(|first| needs_trim(last, first, self.settings.trim_jump_mm))
                    {
                        design
                            .records
                            .push(Record::new(last.x, last.y, Command::Trim));
                    }
                }
                _ => threads.push(object.thread.clone()),
            }
            let start = design.records.len();
            // ADR 0020, point 4: with the automatic stops off, a stop is a
            // colour change to the same thread.
            let stops_as_changes = matches!(
                object.body,
                ObjectBody::Shape {
                    stitch: StitchSpec::Applique(AppliqueParams {
                        auto_stops: false,
                        ..
                    }),
                    ..
                }
            );
            records.append_to(&mut design.records, stops_as_changes);
            if stops_as_changes {
                let changes = design.records[start..]
                    .iter()
                    .filter(|r| r.command == Command::ColorChange)
                    .count();
                threads.extend(std::iter::repeat_n(object.thread.clone(), changes));
            }
            out.spans.push(ObjectSpan {
                id: object.id,
                records: start..design.records.len(),
            });
            previous = Some(object);
        }

        out.design.threads = if threads.iter().all(Option::is_none) {
            Vec::new()
        } else {
            threads
                .into_iter()
                .enumerate()
                .map(|(i, t)| {
                    t.unwrap_or_else(|| Thread::rgb(FALLBACK_PALETTE[i % FALLBACK_PALETTE.len()]))
                })
                .collect()
        };
        out.design.hoop = self.hoop.declared.then(|| Hoop {
            width: tenths(self.hoop.width_mm),
            height: tenths(self.hoop.height_mm),
            name: self.hoop.name.clone(),
        });
        out.design.info = self.info.clone();
        out
    }
}

/// The records of one object: its stitches, or the points of a block.
enum Records<'a> {
    Stitches(Arc<[StitchPoint]>),
    Block(&'a [BlockPoint]),
}

impl Records<'_> {
    fn is_empty(&self) -> bool {
        match self {
            Self::Stitches(points) => points.is_empty(),
            Self::Block(points) => points.is_empty(),
        }
    }

    fn first(&self) -> Option<Record> {
        match self {
            Self::Stitches(points) => points.first().map(|p| stitch_record(p, false)),
            Self::Block(points) => points.first().map(block_record),
        }
    }

    /// Appends the records to `out`, without a copy in between; with
    /// `stops_as_changes`, a stop of the engine is a colour change.
    fn append_to(&self, out: &mut Vec<Record>, stops_as_changes: bool) {
        match self {
            Self::Stitches(points) => {
                out.extend(points.iter().map(|p| stitch_record(p, stops_as_changes)))
            }
            Self::Block(points) => out.extend(points.iter().map(block_record)),
        }
    }
}

/// The records of one object, or the error of its shape.
fn object_records<'a>(
    doc: &Document,
    object: &'a Object,
    cache: &mut StitchCache,
    positions: &HashMap<ObjectId, usize>,
    tasks: &mut Tasks<'_>,
) -> Result<Records<'a>, StitchError> {
    match &object.body {
        ObjectBody::Shape { .. } | ObjectBody::Text(_) => cache
            .stitches_at(doc, object, |id| positions.get(&id).copied(), tasks)
            .map(Records::Stitches),
        ObjectBody::StitchBlock { points, .. } => Ok(Records::Block(points)),
    }
}

fn block_record(p: &BlockPoint) -> Record {
    let command = match p.kind {
        BlockKind::Stitch => Command::Stitch,
        BlockKind::Jump => Command::Jump,
        BlockKind::Trim => Command::Trim,
        BlockKind::Stop => Command::Stop,
    };
    Record::new(p.pos.x * 10.0, -p.pos.y * 10.0, command)
}

fn stitch_record(p: &StitchPoint, stops_as_changes: bool) -> Record {
    let command = match p.kind {
        Kind::Stitch => Command::Stitch,
        Kind::Jump => Command::Jump,
        Kind::Trim => Command::Trim,
        Kind::Stop if stops_as_changes => Command::ColorChange,
        Kind::Stop => Command::Stop,
    };
    Record::new(f64::from(p.x), f64::from(p.y), command)
}

/// A colour change separates the objects unless both have the same thread.
fn new_colour_block(before: &Object, next: &Object) -> bool {
    if matches!(
        next.body,
        ObjectBody::StitchBlock {
            color_change_at: Some(_),
            ..
        }
    ) {
        return true;
    }
    match (&before.thread, &next.thread) {
        (Some(a), Some(b)) => a != b,
        _ => true,
    }
}

/// A trim goes before `first` when it is a long jump and `last` is not a trim.
fn needs_trim(last: Record, first: Record, trim_jump_mm: f64) -> bool {
    if last.command == Command::Trim || first.command != Command::Jump {
        return false;
    }
    let (dx, dy) = (first.x - last.x, first.y - last.y);
    let limit = trim_jump_mm * 10.0;
    dx * dx + dy * dy > limit * limit
}

/// Millimetres to the 0.1 mm of a machine hoop, rounded, at least 0.
fn tenths(mm: f64) -> u32 {
    let t = (mm * 10.0).round();
    if t.is_finite() && t > 0.0 {
        t.min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::BlockPoint;
    use ricuci_geom::Vec2;

    #[test]
    fn imported_colour_change_is_preserved_even_for_identical_threads() {
        let mut doc = Document::new();
        let first = block(0, Some(0x123456), &[(0.0, 0.0, BlockKind::Stitch)]);
        let mut second = block(1, Some(0x123456), &[(1.0, 0.0, BlockKind::Stitch)]);
        if let ObjectBody::StitchBlock {
            color_change_at, ..
        } = &mut second.body
        {
            *color_change_at = Some(Vec2::new(0.5, 0.0));
        }
        doc.objects = vec![first, second];
        let out = doc.to_machine(&mut StitchCache::new());
        assert_eq!(
            out.design.records[1],
            Record::new(5.0, 0.0, Command::ColorChange)
        );
    }

    fn block(id: u64, thread: Option<u32>, points: &[(f64, f64, BlockKind)]) -> Object {
        Object {
            id: ObjectId(id),
            name: format!("b{id}"),
            thread: thread.map(Thread::rgb),
            body: ObjectBody::StitchBlock {
                points: points
                    .iter()
                    .map(|&(x, y, kind)| BlockPoint {
                        pos: Vec2::new(x, y),
                        kind,
                    })
                    .collect(),
                color_change_at: None,
            },
        }
    }

    #[test]
    fn blocks_come_back_as_records_with_colour_changes() {
        let mut doc = Document::new();
        doc.hoop.declared = false;
        doc.objects = vec![
            block(
                0,
                None,
                &[(0.0, 0.0, BlockKind::Jump), (1.0, 2.0, BlockKind::Stitch)],
            ),
            block(1, None, &[(3.0, -1.0, BlockKind::Stitch)]),
        ];
        let out = doc.to_machine(&mut StitchCache::new());
        let r = &out.design.records;
        assert_eq!(r.len(), 4);
        assert_eq!(r[1], Record::new(10.0, -20.0, Command::Stitch));
        assert_eq!(r[2], Record::new(10.0, -20.0, Command::ColorChange));
        assert_eq!(r[3], Record::new(30.0, 10.0, Command::Stitch));
        assert!(out.design.threads.is_empty());
        assert_eq!(out.design.hoop, None);
        assert_eq!(
            out.spans,
            vec![
                ObjectSpan {
                    id: ObjectId(0),
                    records: 0..2
                },
                ObjectSpan {
                    id: ObjectId(1),
                    records: 3..4
                },
            ]
        );
    }

    #[test]
    fn same_thread_gets_a_trim_before_a_long_jump() {
        let mut doc = Document::new();
        doc.objects = vec![
            block(0, Some(0xFF0000), &[(0.0, 0.0, BlockKind::Stitch)]),
            block(
                1,
                Some(0xFF0000),
                &[(5.0, 0.0, BlockKind::Jump), (5.0, 1.0, BlockKind::Stitch)],
            ),
            block(
                2,
                Some(0xFF0000),
                &[(6.0, 1.0, BlockKind::Jump), (6.0, 2.0, BlockKind::Stitch)],
            ),
            block(3, None, &[(7.0, 2.0, BlockKind::Stitch)]),
        ];
        let out = doc.to_machine(&mut StitchCache::new());
        let commands: Vec<Command> = out.design.records.iter().map(|r| r.command).collect();
        assert_eq!(
            commands,
            vec![
                Command::Stitch,
                Command::Trim,
                Command::Jump,
                Command::Stitch,
                // 1 mm jump: no trim.
                Command::Jump,
                Command::Stitch,
                Command::ColorChange,
                Command::Stitch,
            ]
        );
        assert_eq!(
            out.design.threads,
            vec![Thread::rgb(0xFF0000), Thread::rgb(FALLBACK_PALETTE[1])]
        );
        assert_eq!(
            out.design.hoop,
            Some(Hoop {
                width: 1000,
                height: 1000,
                name: None
            })
        );
    }
}
