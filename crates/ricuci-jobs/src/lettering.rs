// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the Lettering page draws of its temporary document.

use ricuci_doc::machine::Command;
use ricuci_doc::{Bounds, Document, MachineOutput, ObjectId, StitchCache, Vec2};

/// The stitches of a text as lines, and their numbers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LetteringPreview {
    /// Runs of consecutive stitches, mm, y up.
    pub lines: Vec<Vec<Vec2>>,
    /// The box of the objects; without one, the box of the lines.
    pub bounds: Option<Bounds>,
    /// Needle penetrations.
    pub stitches: usize,
}

impl LetteringPreview {
    /// The preview of `document`, whose export with `cache` is `output`.
    pub(crate) fn of(document: &Document, output: &MachineOutput, cache: &StitchCache) -> Self {
        let mut lines: Vec<Vec<Vec2>> = Vec::new();
        let mut current: Vec<Vec2> = Vec::new();
        let mut stitches = 0;
        for record in &output.design.records {
            if record.command == Command::Stitch {
                stitches += 1;
                current.push(Vec2::new(record.x / 10.0, -record.y / 10.0));
            } else {
                end_line(&mut current, &mut lines);
            }
        }
        end_line(&mut current, &mut lines);

        let ids: Vec<ObjectId> = document.objects.iter().map(|object| object.id).collect();
        let bounds = document.bounds_of_with(cache, &ids).or_else(|| {
            let mut points = lines.iter().flatten().copied();
            let first = Bounds::point(points.next()?);
            Some(points.fold(first, Bounds::including))
        });
        Self {
            lines,
            bounds,
            stitches,
        }
    }
}

/// Moves `current` to `lines`; a single point draws nothing.
fn end_line(current: &mut Vec<Vec2>, lines: &mut Vec<Vec<Vec2>>) {
    if current.len() >= 2 {
        lines.push(std::mem::take(current));
    } else {
        current.clear();
    }
}
