// SPDX-License-Identifier: AGPL-3.0-or-later

//! P8 DoD (ADR 0022): a design larger than the hoop is divided and the parts
//! recompose within 0.1 mm.
//!
//! The design is 256 × about 110 mm on a 130 × 180 mm hoop: two leaves that
//! fit a part whole, a fill band, a running line and an imported stitch block
//! that fit no hoop and are cut. Machine records are in 0.1 mm with y down;
//! a part's record goes back to the design by adding the part offset
//! (`x + off_x`, `y - off_y`). The PES and DST round trip of the parts is in
//! `crates/ricuci-app/tests/split_dod.rs` (formats depend on this crate).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeSet, HashMap};

use ricuci_doc::machine::Command as Machine;
use ricuci_doc::split::{self, Assignment, Part, Source, SplitOptions};
use ricuci_doc::{
    BlockKind, BlockPoint, Command, Document, FillParams, History, MachineOutput, Node, NodeKind,
    Object, ObjectBody, ObjectId, RunningParams, Shape, StitchCache, StitchSpec, Thread, Vec2,
};

const LEFT_LEAF: &str = "Foglia sinistra";
const RIGHT_LEAF: &str = "Foglia destra";
const BAND: &str = "Tralcio";
const LINE: &str = "Viticcio";
const BLOCK: &str = "Blocco importato";

fn shape_object(id: ObjectId, name: &str, rgb: u32, shape: Shape, stitch: StitchSpec) -> Object {
    Object {
        id,
        name: name.into(),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::Shape {
            shape,
            stitch,
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    }
}

/// Rows at 0°, no underlay: every stitch of the band lies on a row.
fn rows_only() -> FillParams {
    FillParams {
        angle_deg: 0.0,
        underlay: false,
        ..FillParams::default()
    }
}

fn design() -> Document {
    let mut doc = Document::new();
    let ids = doc.new_ids(5);
    let line = Shape {
        nodes: [(-120.0, 48.0), (-40.0, 54.0), (40.0, 42.0), (120.0, 50.0)]
            .into_iter()
            .map(|(x, y)| Node::new(Vec2::new(x, y), NodeKind::Auto))
            .collect(),
        closed: false,
    };
    let block = ObjectBody::StitchBlock {
        points: (0..=128)
            .map(|i| BlockPoint {
                pos: Vec2::new(-128.0 + 2.0 * f64::from(i), 2.0 * f64::from(i % 3)),
                kind: BlockKind::Stitch,
            })
            .collect(),
        color_change_at: None,
    };
    let objects = vec![
        shape_object(
            ids[0],
            LEFT_LEAF,
            0x0055_7F49,
            Shape::ellipse(Vec2::new(-90.0, 20.0), 20.0, 12.0),
            StitchSpec::Fill(rows_only()),
        ),
        shape_object(
            ids[1],
            RIGHT_LEAF,
            0x0055_7F49,
            Shape::ellipse(Vec2::new(95.0, -15.0), 18.0, 10.0),
            StitchSpec::Fill(rows_only()),
        ),
        shape_object(
            ids[2],
            BAND,
            0x00D8_738D,
            Shape::rect(Vec2::new(-125.0, -55.0), Vec2::new(125.0, -35.0)),
            StitchSpec::Fill(rows_only()),
        ),
        shape_object(
            ids[3],
            LINE,
            0x006B_4A2F,
            line,
            StitchSpec::Running(RunningParams::default()),
        ),
        Object {
            id: ids[4],
            name: BLOCK.into(),
            thread: Some(Thread::rgb(0x002E_4F8F)),
            body: block,
        },
    ];
    let mut history = History::new();
    history
        .execute(&mut doc, Command::AddObjects { index: 0, objects })
        .unwrap();
    doc
}

fn id_of(doc: &Document, name: &str) -> ObjectId {
    doc.objects.iter().find(|o| o.name == name).unwrap().id
}

/// The records of object `id` in `output`.
fn records_of(output: &MachineOutput, id: ObjectId) -> &[ricuci_doc::Record] {
    let span = output.spans.iter().find(|s| s.id == id).unwrap();
    &output.design.records[span.records.clone()]
}

/// A part's record position, back in design 0.1 mm (y down).
fn back(part: &Part, x: f64, y: f64) -> (f64, f64) {
    let [ox, oy] = part.offset_01mm;
    (x + ox as f64, y - oy as f64)
}

fn rounded(p: (f64, f64)) -> (i64, i64) {
    (p.0.round() as i64, p.1.round() as i64)
}

/// The stitches of every object of `part` that comes from `source`, back in
/// design coordinates.
fn stitches_from(part: &Part, output: &MachineOutput, source: ObjectId) -> Vec<(f64, f64)> {
    part.sources
        .iter()
        .filter(|(_, s)| *s == Source::Object(source))
        .flat_map(|(id, _)| records_of(output, *id).iter())
        .filter(|r| r.command == Machine::Stitch)
        .map(|r| back(part, r.x, r.y))
        .collect()
}

fn plan() -> (Document, split::SplitPlan) {
    let doc = design();
    let mut cache = StitchCache::new();
    let plan = split::split(&doc, &mut cache, &SplitOptions::default()).unwrap();
    (doc, plan)
}

#[test]
#[ignore = "P8 D"]
fn the_layout_needs_two_turned_hoops() {
    let doc = design();
    let mut cache = StitchCache::new();
    let layout = split::layout(&doc, &mut cache, &SplitOptions::default()).unwrap();
    assert!(layout.turned, "the 180 mm side goes along x");
    assert_eq!(layout.field_mm, [180.0, 130.0]);
    assert_eq!((layout.columns, layout.rows), (2, 1));
    assert_eq!(layout.cells.len(), 2);
    assert_eq!(layout.cuts.len(), 1);
    assert_eq!(layout.marks.len(), 2, "two marks for the one cut line");
    let assignment: HashMap<_, _> = layout.assignment.iter().cloned().collect();
    assert!(matches!(
        assignment[&id_of(&doc, LEFT_LEAF)],
        Assignment::Whole(_)
    ));
    assert!(matches!(
        assignment[&id_of(&doc, RIGHT_LEAF)],
        Assignment::Whole(_)
    ));
    for name in [BAND, LINE, BLOCK] {
        assert_eq!(
            assignment[&id_of(&doc, name)],
            Assignment::Cut(vec![0, 1]),
            "{name}"
        );
    }
}

#[test]
#[ignore = "P8 D"]
fn every_part_fits_its_hoop_and_its_offset_is_exact() {
    let (_, plan) = plan();
    assert_eq!(plan.parts.len(), 2);
    for part in &plan.parts {
        let c = part.cell.hoop_center;
        assert_eq!(
            part.offset_01mm,
            [(c.x * 10.0).round() as i64, (c.y * 10.0).round() as i64]
        );
        assert!(((c.x * 10.0) - (c.x * 10.0).round()).abs() < 1e-9);
        assert!(((c.y * 10.0) - (c.y * 10.0).round()).abs() < 1e-9);
        let output = part.document.to_machine(&mut StitchCache::new());
        assert!(output.skipped.is_empty());
        let e = output.design.extents();
        assert!(e.min_x >= -900.0 && e.max_x <= 900.0, "{e:?}");
        assert!(e.min_y >= -650.0 && e.max_y <= 650.0, "{e:?}");
    }
    assert_eq!(plan.parts[0].move_from_previous_mm, Vec2::new(0.0, 0.0));
}

#[test]
#[ignore = "P8 D"]
fn whole_objects_recompose_exactly() {
    let (doc, plan) = plan();
    let original = doc.to_machine(&mut StitchCache::new());
    for name in [LEFT_LEAF, RIGHT_LEAF] {
        let id = id_of(&doc, name);
        let want: Vec<_> = records_of(&original, id)
            .iter()
            .filter(|r| r.command == Machine::Stitch)
            .map(|r| rounded((r.x, r.y)))
            .collect();
        let mut found = 0;
        for part in &plan.parts {
            let output = part.document.to_machine(&mut StitchCache::new());
            let got: Vec<_> = stitches_from(part, &output, id)
                .into_iter()
                .map(rounded)
                .collect();
            if !got.is_empty() {
                found += 1;
                assert_eq!(got, want, "{name}");
            }
        }
        assert_eq!(found, 1, "{name} is in one part");
    }
}

#[test]
#[ignore = "P8 D"]
fn shared_marks_are_at_the_same_place_and_sewn_first() {
    let (_, plan) = plan();
    for part in &plan.parts {
        assert_eq!(part.marks.len(), 2);
        let output = part.document.to_machine(&mut StitchCache::new());
        let records = &output.design.records;
        for mark in &part.marks {
            let at = (mark.center.x * 10.0, -mark.center.y * 10.0);
            let hit = records.iter().any(|r| {
                let p = back(part, r.x, r.y);
                r.command == Machine::Stitch
                    && (p.0 - at.0).abs() <= 1.0
                    && (p.1 - at.1).abs() <= 1.0
            });
            assert!(hit, "mark {} in part {}", mark.label, part.cell.index);
        }
        // Marks first: the first stitch is a mark centre, and a stop follows
        // the marks before the content.
        let first = records
            .iter()
            .find(|r| r.command == Machine::Stitch)
            .unwrap();
        let first = back(part, first.x, first.y);
        assert!(part.marks.iter().any(|m| {
            (first.0 - m.center.x * 10.0).abs() <= 1.0 && (first.1 + m.center.y * 10.0).abs() <= 1.0
        }));
        assert!(records.iter().any(|r| r.command == Machine::Stop));
        assert_eq!(part.sources.first().map(|s| s.1), Some(Source::Marks));
    }
    let a: BTreeSet<_> = plan.parts[0].marks.iter().map(|m| m.label).collect();
    let b: BTreeSet<_> = plan.parts[1].marks.iter().map(|m| m.label).collect();
    assert_eq!(a, b, "the two parts share the marks of their cut line");
}

#[test]
#[ignore = "P8 D"]
fn a_cut_fill_keeps_the_rows_of_the_whole_and_covers_it() {
    let (doc, plan) = plan();
    let original = doc.to_machine(&mut StitchCache::new());
    let id = id_of(&doc, BAND);
    let whole = records_of(&original, id);
    let rows: BTreeSet<i64> = whole
        .iter()
        .filter(|r| r.command == Machine::Stitch)
        .map(|r| r.y.round() as i64)
        .collect();
    let (min_x, max_x) = whole
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(r.x), b.max(r.x)));
    let mut pieces = Vec::new();
    for part in &plan.parts {
        let output = part.document.to_machine(&mut StitchCache::new());
        pieces.push(stitches_from(part, &output, id));
    }
    let all: Vec<_> = pieces.iter().flatten().collect();
    let on_rows = all
        .iter()
        .filter(|p| rows.contains(&(p.1.round() as i64)))
        .count();
    assert!(
        on_rows * 10 >= all.len() * 9,
        "{on_rows} of {} on the rows of the whole",
        all.len()
    );
    let lo = all.iter().map(|p| p.0).fold(f64::MAX, f64::min);
    let hi = all.iter().map(|p| p.0).fold(f64::MIN, f64::max);
    assert!((lo - min_x).abs() <= 10.0 && (hi - max_x).abs() <= 10.0);
    // The two pieces meet with the seam: the left one reaches past the right
    // one's start.
    let left_max = pieces[0].iter().map(|p| p.0).fold(f64::MIN, f64::max);
    let right_min = pieces[1].iter().map(|p| p.0).fold(f64::MAX, f64::min);
    assert!(left_max >= right_min, "{left_max} < {right_min}");
}

#[test]
#[ignore = "P8 D"]
fn every_stitch_of_a_cut_block_is_in_one_part() {
    let (doc, plan) = plan();
    let original = doc.to_machine(&mut StitchCache::new());
    let id = id_of(&doc, BLOCK);
    let outputs: Vec<_> = plan
        .parts
        .iter()
        .map(|p| p.document.to_machine(&mut StitchCache::new()))
        .collect();
    let per_part: Vec<BTreeSet<(i64, i64)>> = plan
        .parts
        .iter()
        .zip(&outputs)
        .map(|(part, output)| {
            stitches_from(part, output, id)
                .into_iter()
                .map(rounded)
                .collect()
        })
        .collect();
    for r in records_of(&original, id)
        .iter()
        .filter(|r| r.command == Machine::Stitch)
    {
        let p = rounded((r.x, r.y));
        let parts = per_part.iter().filter(|set| set.contains(&p)).count();
        assert_eq!(parts, 1, "stitch {p:?}");
    }
}

#[test]
#[ignore = "P8 D"]
fn the_division_is_deterministic() {
    let (_, a) = plan();
    let (_, b) = plan();
    assert_eq!(a, b);
}
