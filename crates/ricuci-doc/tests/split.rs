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
use std::time::{Duration, Instant};

use ricuci_doc::machine::Command as Machine;
use ricuci_doc::split::{
    self, Assignment, Orientation, Part, Source, SplitError, SplitOptions, SplitProblem,
};
use ricuci_doc::{
    AppliqueParams, BlockKind, BlockPoint, BuiltinFont, Command, Contour, ContourRole, Document,
    FillParams, FontRef, History, MAX_BLOCK_POINTS, MAX_NEXT_ID, MachineOutput, Node, NodeKind,
    Object, ObjectBody, ObjectId, Placement, RunningParams, SatinFillParams, SatinParams, Shape,
    StitchCache, StitchSpec, TextLayout, TextObject, TextSpec, TextStitch, Thread, Vec2,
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

/// A part's record position, back in design 0.1 mm (y down): undo the turn
/// of a turned part (90° clockwise, y up), then the offset.
fn back(part: &Part, x: f64, y: f64) -> (f64, f64) {
    let [ox, oy] = part.offset_01mm;
    // The record in the part, 0.1 mm, y up, with the turn undone.
    let (px, py) = if part.turned { (y, x) } else { (x, -y) };
    (px + ox as f64, -(py + oy as f64))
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
        // Turned into the 130 × 180 hoop as the machine holds it.
        assert!(part.turned);
        assert_eq!(
            (part.document.hoop.width_mm, part.document.hoop.height_mm),
            (130.0, 180.0)
        );
        let e = output.design.extents();
        assert!(e.min_x >= -650.0 && e.max_x <= 650.0, "{e:?}");
        assert!(e.min_y >= -900.0 && e.max_y <= 900.0, "{e:?}");
    }
    assert_eq!(plan.parts[0].move_from_previous_mm, Vec2::new(0.0, 0.0));
}

#[test]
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
fn the_division_is_deterministic() {
    let (_, a) = plan();
    let (_, b) = plan();
    assert_eq!(a, b);
}

// Beyond the DoD: options, problems, empty cells, times.

fn doc_of(objects: Vec<Object>) -> Document {
    let mut doc = Document::new();
    doc.next_id = objects.iter().map(|o| o.id.0 + 1).max().unwrap_or(0);
    doc.objects = objects;
    doc
}

fn fill_rect(id: u64, min: (f64, f64), max: (f64, f64)) -> Object {
    shape_object(
        ObjectId(id),
        "Rettangolo",
        0x0055_7F49,
        Shape::rect(Vec2::new(min.0, min.1), Vec2::new(max.0, max.1)),
        StitchSpec::Fill(FillParams::default()),
    )
}

fn split_of(doc: &Document, options: &SplitOptions) -> split::SplitPlan {
    split::split(doc, &mut StitchCache::new(), options).unwrap()
}

/// What holds for every division: the parts follow the preview, every record
/// is in the hoop field, the ids are unique, the marks come first.
fn assert_sound(name: &str, plan: &split::SplitPlan) {
    let layout = &plan.layout;
    assert_eq!(layout.cells.len(), layout.columns * layout.rows, "{name}");
    for (i, cell) in layout.cells.iter().enumerate() {
        assert_eq!(cell.index, i, "{name}");
    }
    let full: BTreeSet<usize> = layout
        .assignment
        .iter()
        .flat_map(|(_, a)| match a {
            Assignment::Whole(cell) => vec![*cell],
            Assignment::Letters(cells) | Assignment::Cut(cells) => cells.clone(),
            Assignment::Left => Vec::new(),
        })
        .collect();
    let indices: Vec<usize> = plan.parts.iter().map(|p| p.cell.index).collect();
    assert_eq!(indices, full.into_iter().collect::<Vec<_>>(), "{name}");
    let mut previous: Option<&Part> = None;
    for part in &plan.parts {
        // The hoop as the machine holds it: the field of the layout, turned
        // back for a turned part.
        assert_eq!(part.turned, layout.turned, "{name}");
        let [fw, fh] = layout.field_mm;
        let hoop = if part.turned { [fh, fw] } else { [fw, fh] };
        assert_eq!(
            [part.document.hoop.width_mm, part.document.hoop.height_mm],
            hoop,
            "{name}"
        );
        let half = hoop.map(|side| side * 5.0 + 0.5);
        assert_eq!(part.cell, layout.cells[part.cell.index], "{name}");
        let ids: BTreeSet<_> = part.document.objects.iter().map(|o| o.id).collect();
        assert_eq!(ids.len(), part.document.objects.len(), "{name}");
        assert!(ids.iter().all(|id| id.0 < part.document.next_id), "{name}");
        let order: Vec<_> = part.sources.iter().map(|s| s.0).collect();
        let objects: Vec<_> = part.document.objects.iter().map(|o| o.id).collect();
        assert_eq!(order, objects, "{name}");
        let output = part.document.to_machine(&mut StitchCache::new());
        assert!(output.skipped.is_empty(), "{name}: {:?}", output.skipped);
        let e = output.design.extents();
        assert!(
            e.min_x >= -half[0] && e.max_x <= half[0] && e.min_y >= -half[1] && e.max_y <= half[1],
            "{name}, part {}: {e:?} in {half:?}",
            part.cell.index
        );
        for mark in &part.marks {
            assert!(mark.parts.contains(&part.cell.index), "{name}");
            assert!(mark.parts.iter().all(|p| indices.contains(p)), "{name}");
        }
        let moved = previous.map_or(Vec2::ZERO, |p| part.cell.hoop_center - p.cell.hoop_center);
        assert!(
            (part.move_from_previous_mm - moved).length() < 1e-9,
            "{name}"
        );
        previous = Some(part);
    }
}

#[test]
fn invalid_options_and_an_empty_document_are_errors() {
    let doc = design();
    let with = |change: fn(&mut SplitOptions)| {
        let mut options = SplitOptions::default();
        change(&mut options);
        split::layout(&doc, &mut StitchCache::new(), &options)
    };
    for change in [
        (|o| o.hoop_mm = [0.0, 180.0]) as fn(&mut SplitOptions),
        |o| o.hoop_mm = [130.0, -1.0],
        |o| o.hoop_mm = [f64::NAN, 180.0],
        |o| o.hoop_mm = [f64::INFINITY, 180.0],
    ] {
        assert_eq!(with(change), Err(SplitError::InvalidOptions("hoop_mm")));
    }
    for change in [
        (|o| o.overlap_mm = -0.1) as fn(&mut SplitOptions),
        |o| o.overlap_mm = 30.1,
        |o| o.overlap_mm = f64::NAN,
        |o| {
            o.hoop_mm = [39.0, 180.0];
            o.overlap_mm = 30.0;
        },
    ] {
        assert_eq!(with(change), Err(SplitError::InvalidOptions("overlap_mm")));
    }
    assert_eq!(
        with(|o| {
            o.hoop_mm = [15.0, 15.0];
            o.overlap_mm = 0.0;
        }),
        Err(SplitError::TooManyParts)
    );
    let empty = Document::new();
    let options = SplitOptions::default();
    assert_eq!(
        split::layout(&empty, &mut StitchCache::new(), &options),
        Err(SplitError::Empty)
    );
    assert_eq!(
        split::split(&empty, &mut StitchCache::new(), &options),
        Err(SplitError::Empty)
    );
}

#[test]
fn a_design_that_fits_gives_one_part_without_marks() {
    let doc = doc_of(vec![fill_rect(3, (200.0, 100.0), (260.0, 140.0))]);
    let plan = split_of(&doc, &SplitOptions::default());
    assert_sound("one hoop", &plan);
    assert_eq!(plan.parts.len(), 1);
    assert!(plan.layout.cuts.is_empty() && plan.layout.marks.is_empty());
    let part = &plan.parts[0];
    assert_eq!(part.sources, [(ObjectId(1), Source::Object(ObjectId(3)))]);
    let output = part.document.to_machine(&mut StitchCache::new());
    assert!(
        output
            .design
            .records
            .iter()
            .all(|r| r.command != Machine::Stop)
    );
}

/// Every option of the interface on the design of the DoD.
#[test]
fn every_option_gives_parts_that_fit() {
    let doc = design();
    for smart in [true, false] {
        for overlap_mm in [0.0, 0.5, 3.0, 20.0, 30.0] {
            for orientation in [
                Orientation::Auto,
                Orientation::Horizontal,
                Orientation::Vertical,
            ] {
                let options = SplitOptions {
                    overlap_mm,
                    orientation,
                    smart,
                    basting: true,
                    ..SplitOptions::default()
                };
                let name = format!("{options:?}");
                let plan = split_of(&doc, &options);
                assert_sound(&name, &plan);
                assert!(plan.layout.problems.is_empty(), "{name}");
                assert_eq!(plan.layout.marks.is_empty(), overlap_mm < 2.2, "{name}");
                for part in &plan.parts {
                    assert_eq!(part.sources[0].1, Source::Basting, "{name}");
                }
            }
        }
    }
}

#[test]
fn upright_hoops_need_three_parts_from_the_centre() {
    let options = SplitOptions {
        orientation: Orientation::Vertical,
        ..SplitOptions::default()
    };
    let plan = split_of(&design(), &options);
    assert!(!plan.layout.turned);
    assert_eq!((plan.layout.columns, plan.layout.rows), (3, 1));
    let columns: Vec<_> = plan.layout.cells.iter().map(|c| c.column).collect();
    assert_eq!(columns, [1, 0, 2], "the centre, then the left one on a tie");
    assert_eq!(plan.parts.len(), 3);
}

#[test]
fn without_the_smart_cut_an_object_on_the_line_is_cut() {
    // On the cut line, but it fits either hoop.
    let mut doc = design();
    doc.objects.push(fill_rect(50, (-3.0, 10.0), (4.0, 30.0)));
    doc.next_id = 51;
    let assignment = |smart: bool| {
        let options = SplitOptions {
            smart,
            ..SplitOptions::default()
        };
        let plan = split_of(&doc, &options);
        assert_sound("on the line", &plan);
        let place = plan.layout.assignment.last().unwrap().1.clone();
        (plan, place)
    };
    let (plan, place) = assignment(true);
    assert!(matches!(place, Assignment::Whole(_)), "{place:?}");
    assert!(
        plan.layout.cuts[0].points.len() > 2,
        "the line goes around it"
    );
    let (plan, place) = assignment(false);
    assert_eq!(place, Assignment::Cut(vec![0, 1]));
    assert_eq!(plan.layout.cuts[0].points.len(), 2);
}

#[test]
fn an_applique_is_never_cut() {
    let applique = |id: u64, half: f64| {
        shape_object(
            ObjectId(id),
            "Appliqué",
            0x00C0_392B,
            Shape::ellipse(Vec2::ZERO, half, 20.0),
            StitchSpec::Applique(AppliqueParams::default()),
        )
    };
    for smart in [true, false] {
        let options = SplitOptions {
            smart,
            ..SplitOptions::default()
        };
        // Too large for any hoop.
        let doc = doc_of(vec![
            applique(1, 120.0),
            fill_rect(2, (-120.0, 25.0), (-100.0, 40.0)),
        ]);
        let plan = split_of(&doc, &options);
        assert_sound("large appliqué", &plan);
        assert_eq!(
            plan.layout.problems,
            [SplitProblem::TooLarge(ObjectId(1))],
            "smart {smart}"
        );
        assert_eq!(plan.layout.assignment[0].1, Assignment::Left);
        assert_eq!(plan.parts.len(), 1);
        // On the line, whole in one part.
        let doc = doc_of(vec![
            applique(1, 3.0),
            fill_rect(2, (-120.0, 25.0), (120.0, 40.0)),
        ]);
        let plan = split_of(&doc, &options);
        assert_sound("appliqué on the line", &plan);
        assert!(matches!(plan.layout.assignment[0].1, Assignment::Whole(_)));
    }
}

fn text(id: u64, content: &str, height_mm: f64) -> Object {
    Object {
        id: ObjectId(id),
        name: "Testo".into(),
        thread: Some(Thread::rgb(0x001F_2E5A)),
        body: ObjectBody::Text(TextObject {
            spec: TextSpec {
                text: content.into(),
                font: FontRef::Builtin(BuiltinFont::BebasNeue),
                height_mm,
                spacing_mm: 2.0,
                kerning: true,
                layout: TextLayout::Line { curvature: 0.0 },
                tie_letters: true,
            },
            stitch: TextStitch::Satin(SatinFillParams::default()),
            placement: Placement {
                origin: Vec2::ZERO,
                angle_deg: 0.0,
            },
        }),
    }
}

fn stitch_set(points: impl IntoIterator<Item = (f64, f64)>) -> BTreeSet<(i64, i64)> {
    points.into_iter().map(rounded).collect()
}

#[test]
fn a_wide_text_is_divided_by_letters() {
    let doc = doc_of(vec![text(1, "RICUCI STUDIO", 50.0)]);
    let original = doc.to_machine(&mut StitchCache::new());
    let whole = stitch_set(
        records_of(&original, ObjectId(1))
            .iter()
            .filter(|r| r.command == Machine::Stitch)
            .map(|r| (r.x, r.y)),
    );
    for smart in [true, false] {
        let options = SplitOptions {
            smart,
            ..SplitOptions::default()
        };
        let plan = split_of(&doc, &options);
        assert_sound("text", &plan);
        let Assignment::Letters(cells) = &plan.layout.assignment[0].1 else {
            panic!("{:?}", plan.layout.assignment);
        };
        assert!(cells.len() >= 2);
        // Letters are never cut: apart from the joins between them, which
        // depend on the neighbours, the parts have the stitches of the whole.
        let mut parts = BTreeSet::new();
        for part in &plan.parts {
            let output = part.document.to_machine(&mut StitchCache::new());
            let own = stitch_set(stitches_from(part, &output, ObjectId(1)));
            assert!(parts.is_disjoint(&own), "a letter is in one part");
            parts.extend(own);
        }
        let same = whole.intersection(&parts).count();
        assert!(
            same * 100 >= whole.len() * 95,
            "{same} of {} stitches",
            whole.len()
        );
    }
}

#[test]
fn a_letter_larger_than_the_hoop_is_a_problem() {
    let doc = doc_of(vec![
        text(1, "MM", 200.0),
        fill_rect(2, (0.0, 0.0), (20.0, 20.0)),
    ]);
    let plan = split_of(&doc, &SplitOptions::default());
    assert_sound("large letter", &plan);
    assert_eq!(plan.layout.assignment[0].1, Assignment::Left);
    assert_eq!(plan.layout.problems, [SplitProblem::TooLarge(ObjectId(1))]);
}

/// Two objects in opposite corners: the other two cells are empty.
#[test]
fn an_empty_cell_gives_no_part_and_no_marks() {
    let options = SplitOptions {
        orientation: Orientation::Horizontal,
        ..SplitOptions::default()
    };
    let near = fill_rect(1, (-150.0, 60.0), (-110.0, 100.0));
    let far = fill_rect(2, (110.0, -100.0), (150.0, -60.0));
    let doc = doc_of(vec![near.clone(), far.clone()]);
    let plan = split_of(&doc, &options);
    assert_sound("two corners", &plan);
    assert_eq!((plan.layout.columns, plan.layout.rows), (2, 2));
    assert_eq!(plan.layout.cells.len(), 4, "the preview keeps every cell");
    let indices: Vec<_> = plan.parts.iter().map(|p| p.cell.index).collect();
    assert_eq!(indices, [0, 3], "cell indices, not positions");
    assert_eq!(plan.layout.cuts.len(), 4);
    assert!(
        plan.layout.marks.is_empty(),
        "no line between two full cells"
    );
    // From the first part to the second one, over the empty cells.
    let step = plan.parts[1].move_from_previous_mm;
    assert!(step.x > 100.0 && step.y < -50.0, "{step:?}");

    // A third corner: marks only on the two lines between full cells.
    let third = fill_rect(3, (110.0, 60.0), (150.0, 100.0));
    let plan = split_of(&doc_of(vec![near, far, third]), &options);
    assert_sound("three corners", &plan);
    let indices: Vec<_> = plan.parts.iter().map(|p| p.cell.index).collect();
    assert_eq!(indices, [0, 1, 3]);
    let lines: BTreeSet<_> = plan
        .layout
        .marks
        .iter()
        .map(|m| (m.label, m.parts))
        .collect();
    assert_eq!(
        lines.into_iter().collect::<Vec<_>>(),
        [('A', [0, 1]), ('B', [1, 3])]
    );
    assert_eq!(plan.layout.marks.len(), 4);
}

/// Fills with a hole and a knockout, columns, closed lines and curves on a
/// grid of four cells, with whole objects around the crossing of the lines.
#[test]
fn every_kind_of_object_is_cut_on_a_grid_of_four() {
    let mut ring = shape_object(
        ObjectId(1),
        "Anello",
        0x0055_7F49,
        Shape::ellipse(Vec2::ZERO, 150.0, 105.0),
        StitchSpec::Fill(FillParams::default()),
    );
    if let ObjectBody::Shape {
        contours,
        knockouts,
        ..
    } = &mut ring.body
    {
        contours.push(Contour {
            shape: Shape::ellipse(Vec2::ZERO, 90.0, 60.0),
            role: ContourRole::Cut,
        });
        knockouts.push(ObjectId(2));
    }
    let above = fill_rect(2, (-20.0, 70.0), (15.0, 95.0));
    let column = shape_object(
        ObjectId(3),
        "Colonna",
        0x00D8_738D,
        Shape::ellipse(Vec2::ZERO, 80.0, 50.0),
        StitchSpec::Satin(SatinParams::default()),
    );
    let line = shape_object(
        ObjectId(4),
        "Linea",
        0x006B_4A2F,
        Shape::ellipse(Vec2::ZERO, 70.0, 40.0),
        StitchSpec::Running(RunningParams::default()),
    );
    let small = fill_rect(5, (-6.0, -25.0), (8.0, -10.0));
    let doc = doc_of(vec![ring, above, column, line, small]);
    for smart in [true, false] {
        for overlap_mm in [1.0, 20.0, 30.0] {
            let options = SplitOptions {
                smart,
                overlap_mm,
                orientation: Orientation::Horizontal,
                ..SplitOptions::default()
            };
            let name = format!("smart {smart}, overlap {overlap_mm}");
            let plan = split_of(&doc, &options);
            assert_sound(&name, &plan);
            assert_eq!(plan.parts.len(), 4, "{name}");
            for index in [0, 2, 3] {
                assert_eq!(
                    plan.layout.assignment[index].1,
                    Assignment::Cut(vec![0, 1, 2, 3]),
                    "{name}, object {index}"
                );
            }
            // The pieces of the ring sew the same places as the whole, with
            // its hole and its knockout: squares of 3 mm, or the next ones.
            let original = doc.to_machine(&mut StitchCache::new());
            let squares = |points: Vec<(f64, f64)>| -> BTreeSet<(i64, i64)> {
                points
                    .into_iter()
                    .map(|p| ((p.0 / 30.0).floor() as i64, (p.1 / 30.0).floor() as i64))
                    .collect()
            };
            let stitches = records_of(&original, ObjectId(1))
                .iter()
                .filter(|r| r.command == Machine::Stitch);
            let whole = squares(stitches.map(|r| (r.x, r.y)).collect());
            let pieces = squares(
                plan.parts
                    .iter()
                    .flat_map(|part| {
                        let output = part.document.to_machine(&mut StitchCache::new());
                        stitches_from(part, &output, ObjectId(1))
                    })
                    .collect(),
            );
            for (a, b) in [(&whole, &pieces), (&pieces, &whole)] {
                for &(x, y) in a {
                    let near = (-1..=1).any(|dx| (-1..=1).any(|dy| b.contains(&(x + dx, y + dy))));
                    assert!(near, "{name}: ring at {x}, {y}");
                }
            }
            // The pieces cover the lines: a stitch of a piece within a
            // stitch length of every stitch of the whole.
            for id in [3, 4].map(ObjectId) {
                let pieces: Vec<(f64, f64)> = plan
                    .parts
                    .iter()
                    .flat_map(|part| {
                        let output = part.document.to_machine(&mut StitchCache::new());
                        stitches_from(part, &output, id)
                    })
                    .collect();
                for r in records_of(&original, id)
                    .iter()
                    .filter(|r| r.command == Machine::Stitch)
                {
                    let near = pieces.iter().any(|p| {
                        let (dx, dy) = (p.0 - r.x, p.1 - r.y);
                        dx * dx + dy * dy <= 20.0 * 20.0
                    });
                    assert!(near, "{name}, object {id:?} at {}, {}", r.x, r.y);
                }
            }
        }
    }
}

/// A block of long stitches, jumps, trims and stops: nothing is lost, and
/// the pieces have a tie at both ends.
#[test]
fn a_cut_block_keeps_its_commands_and_gets_ties() {
    let point = |x: f64, y: f64, kind| BlockPoint {
        pos: Vec2::new(x, y),
        kind,
    };
    let mut points = vec![point(-130.0, 0.0, BlockKind::Jump)];
    for i in 0..=26 {
        points.push(point(-130.0 + 5.0 * f64::from(i), 0.0, BlockKind::Stitch));
    }
    points.push(point(0.0, 0.0, BlockKind::Stop));
    for i in 0..=26 {
        points.push(point(5.0 * f64::from(i), 4.0, BlockKind::Stitch));
    }
    points.push(point(130.0, 4.0, BlockKind::Trim));
    points.push(point(-125.0, 10.0, BlockKind::Jump));
    points.push(point(-120.0, 10.0, BlockKind::Stitch));
    let block = Object {
        id: ObjectId(1),
        name: BLOCK.into(),
        thread: Some(Thread::rgb(0x002E_4F8F)),
        body: ObjectBody::StitchBlock {
            points,
            color_change_at: None,
        },
    };
    let doc = doc_of(vec![block]);
    let options = SplitOptions {
        marks: false,
        ..SplitOptions::default()
    };
    let plan = split_of(&doc, &options);
    assert_sound("block", &plan);
    assert_eq!(plan.parts.len(), 2);
    let mut stops = 0;
    for part in &plan.parts {
        let ObjectBody::StitchBlock { points, .. } = &part.document.objects[0].body else {
            panic!("a part has only blocks");
        };
        assert_eq!(points[0].kind, BlockKind::Jump);
        stops += points.iter().filter(|p| p.kind == BlockKind::Stop).count();
        // The tie at the start: 0.5, 1.0 and 0.5 mm from it.
        let from = points[0].pos;
        let first = points
            .iter()
            .position(|p| p.kind == BlockKind::Stitch && (p.pos - from).length() > 0.01);
        let tie: Vec<f64> = points[first.unwrap()..][..3]
            .iter()
            .map(|p| ((p.pos - from).length() * 10.0).round() / 10.0)
            .collect();
        assert_eq!(tie, [0.5, 1.0, 0.5]);
        // And at the end, back along the last stitch.
        let stitches: Vec<Vec2> = points
            .iter()
            .filter(|p| p.kind == BlockKind::Stitch)
            .map(|p| p.pos)
            .collect();
        let [end, a, b, c] = stitches[stitches.len() - 4..] else {
            panic!("a run with a tie");
        };
        let tie = [a, b, c].map(|p| ((p - end).length() * 10.0).round() / 10.0);
        assert_eq!(tie, [0.5, 1.0, 0.5]);
    }
    assert_eq!(stops, 1);
}

/// The hash of the parts of the DoD design: the same on every platform.
#[test]
fn the_parts_do_not_change() {
    let (_, plan) = plan();
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for part in &plan.parts {
        for r in part
            .document
            .to_machine(&mut StitchCache::new())
            .design
            .records
        {
            let record = [r.x.round() as i64, r.y.round() as i64, r.command as i64];
            for byte in record.into_iter().flat_map(i64::to_le_bytes) {
                h = (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    assert_eq!(h, PARTS, "{h:#x}");
}

const PARTS: u64 = 0x11c9_3823_fa5b_4557;

/// The best of five: other tests share the processor.
fn best(mut run: impl FnMut()) -> Duration {
    (0..5)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn the_preview_of_a_thousand_objects_is_fast() {
    let objects = (0..1000u32)
        .map(|i| {
            let (x, y) = (f64::from(i % 40) * 9.0, f64::from(i / 40) * 9.0);
            fill_rect(u64::from(i), (x, y), (x + 7.0, y + 7.0))
        })
        .collect();
    let doc = doc_of(objects);
    let mut cache = StitchCache::new();
    let options = SplitOptions::default();
    let layout = split::layout(&doc, &mut cache, &options).unwrap();
    assert!(layout.cells.len() >= 4);
    assert!(
        layout
            .assignment
            .iter()
            .all(|(_, a)| matches!(a, Assignment::Whole(_)))
    );
    let time = best(|| {
        split::layout(&doc, &mut cache, &options).unwrap();
    });
    println!("layout of 1000 objects: {time:?}");
    if !cfg!(debug_assertions) {
        assert!(time < Duration::from_millis(5), "{time:?}");
    }
}

#[test]
fn the_division_is_fast() {
    let doc = design();
    let time = best(|| {
        split_of(&doc, &SplitOptions::default());
    });
    println!("split of the design: {time:?}");
    if !cfg!(debug_assertions) {
        assert!(time < Duration::from_millis(200), "{time:?}");
    }
}

// The limits of the security review of the P8.

fn block_of(points: impl IntoIterator<Item = (f64, f64)>) -> Document {
    doc_of(vec![Object {
        id: ObjectId(1),
        name: BLOCK.into(),
        thread: Some(Thread::rgb(0x002E_4F8F)),
        body: ObjectBody::StitchBlock {
            points: points
                .into_iter()
                .map(|(x, y)| BlockPoint {
                    pos: Vec2::new(x, y),
                    kind: BlockKind::Stitch,
                })
                .collect(),
            color_change_at: None,
        },
    }])
}

/// The block of the review: every stitch crosses all the columns.
fn wide_zigzag(count: usize) -> Document {
    block_of((0..count).map(|i| {
        let x = if i % 2 == 0 { -1900.0 } else { 1900.0 };
        (x, 80.0 * i as f64 / count as f64)
    }))
}

fn small_hoop() -> SplitOptions {
    SplitOptions {
        hoop_mm: [100.0, 100.0],
        ..SplitOptions::default()
    }
}

fn records_in(plan: &split::SplitPlan) -> usize {
    plan.parts
        .iter()
        .map(|p| p.document.block_point_count())
        .sum()
}

/// The records of a part besides the stitches of its content: the marks, the
/// ties and the commands of one run.
const PART_RECORDS: usize = 300;

#[test]
fn a_stitch_over_many_cells_gives_one_record_for_each() {
    let count = 16_000;
    let doc = wide_zigzag(count);
    let mut plan = None;
    let time = best(|| plan = Some(split_of(&doc, &small_hoop())));
    let plan = plan.unwrap();
    assert_sound("wide zigzag", &plan);
    let cells = plan.layout.columns;
    assert_eq!((cells, plan.layout.rows), (43, 1));
    let records = records_in(&plan);
    println!("wide zigzag: {time:?}, {records} records");
    assert!(
        records <= cells * (count + PART_RECORDS),
        "{records} records"
    );
    if !cfg!(debug_assertions) {
        assert!(time < Duration::from_millis(200), "{time:?}");
    }
}

#[test]
fn the_largest_block_stays_in_the_limits() {
    // Over the budget.
    let doc = wide_zigzag(MAX_BLOCK_POINTS);
    assert_eq!(
        split::split(&doc, &mut StitchCache::new(), &small_hoop()),
        Err(SplitError::TooLarge)
    );
    // Whole in one part: just in the limits, and one object more is over.
    let small = (0..MAX_BLOCK_POINTS).map(|i| ((i % 90) as f64, (i % 70) as f64));
    let mut doc = block_of(small);
    let plan = split_of(&doc, &small_hoop());
    assert_eq!(plan.parts.len(), 1);
    assert_eq!(records_in(&plan), MAX_BLOCK_POINTS);
    doc.objects.push(fill_rect(2, (0.0, 0.0), (20.0, 20.0)));
    doc.next_id = 3;
    assert_eq!(
        split::split(&doc, &mut StitchCache::new(), &small_hoop()),
        Err(SplitError::TooLarge)
    );
}

/// Stitches up to 12 mm across the cut lines and along them.
#[test]
fn real_stitches_over_many_cells_at_most_double() {
    let count = 6_000;
    // Along x over four columns, and up and down on the line at x = 0.
    let along = (0..count).map(|i| {
        let y = if i % 2 == 0 { 0.0 } else { 11.9 };
        (-170.0 + 340.0 * i as f64 / count as f64, y)
    });
    let across = (0..count).map(|i| {
        let x = if i % 2 == 0 { -4.5 } else { 4.5 };
        (x, -42.0 + 84.0 * i as f64 / count as f64)
    });
    // Two far ends put a cut line at x = 0.
    let ends = |id: u64, x: f64| fill_rect(id, (x, -5.0), (x + 5.0, 5.0));
    let mut second = block_of(across);
    second.objects.push(ends(2, -90.0));
    second.objects.push(ends(3, 85.0));
    second.next_id = 4;
    for (name, doc) in [("along", block_of(along)), ("across", second)] {
        for smart in [true, false] {
            let options = SplitOptions {
                smart,
                ..small_hoop()
            };
            let plan = split_of(&doc, &options);
            assert_sound(name, &plan);
            assert!(plan.parts.len() >= 2, "{name}");
            let source = Source::Object(ObjectId(1));
            let records: usize = plan
                .parts
                .iter()
                .flat_map(|part| part.document.objects.iter().zip(&part.sources))
                .filter(|(_, (_, from))| *from == source)
                .map(|(object, _)| match &object.body {
                    ObjectBody::StitchBlock { points, .. } => points.len(),
                    _ => 0,
                })
                .sum();
            println!("{name}, smart {smart}: {records} records of {count}");
            assert!(
                records <= 2 * count + 20 * plan.parts.len(),
                "{name}: {records}"
            );
            // Every stitch of the design is sewn.
            let sewn: BTreeSet<(i64, i64)> = plan
                .parts
                .iter()
                .flat_map(|part| {
                    let output = part.document.to_machine(&mut StitchCache::new());
                    stitches_from(part, &output, ObjectId(1))
                })
                .map(rounded)
                .collect();
            let original = doc.to_machine(&mut StitchCache::new());
            for r in records_of(&original, ObjectId(1)) {
                assert!(sewn.contains(&rounded((r.x, r.y))), "{name}: {r:?}");
            }
        }
    }
}

/// A line that crosses the cut again 50 mm farther: two tied runs in the
/// first cell, not a loose thread between them.
#[test]
fn a_far_return_into_a_cell_starts_a_tied_run() {
    // Right on y = -25, up on x = 60, back on y = 25; stitches of 2 mm.
    let mut points: Vec<(f64, f64)> = (0..=60)
        .map(|i| (-60.0 + 2.0 * f64::from(i), -25.0))
        .collect();
    points.extend((1..=25).map(|i| (60.0, -25.0 + 2.0 * f64::from(i))));
    points.extend((1..=60).map(|i| (60.0 - 2.0 * f64::from(i), 25.0)));
    let count = points.len();
    let options = SplitOptions {
        marks: false,
        ..small_hoop()
    };
    let plan = split_of(&block_of(points), &options);
    assert_sound("far return", &plan);
    assert_eq!(plan.parts.len(), 2);
    assert!(records_in(&plan) <= 2 * count);
    let of = |column: usize| {
        let part = plan.parts.iter().find(|p| p.cell.column == column).unwrap();
        let ObjectBody::StitchBlock { points, .. } = &part.document.objects[0].body else {
            panic!("a part has only blocks");
        };
        points
    };
    let jumps = |points: &[BlockPoint]| -> Vec<usize> {
        (0..points.len())
            .filter(|&i| points[i].kind == BlockKind::Jump)
            .collect()
    };
    assert_eq!(jumps(of(1)).len(), 1, "one run on the far side");
    let left = of(0);
    let [_, second] = jumps(left)[..] else {
        panic!("two runs in the first cell");
    };
    assert_eq!(left[second - 1].kind, BlockKind::Trim);
    let tie = |end: Vec2, tie: &[BlockPoint]| -> Vec<f64> {
        tie.iter()
            .map(|p| ((p.pos - end).length() * 10.0).round() / 10.0)
            .collect()
    };
    let start = left[second].pos;
    assert_eq!(tie(start, &left[second + 1..second + 4]), [0.5, 1.0, 0.5]);
    let end = left[second - 5].pos;
    assert_eq!(tie(end, &left[second - 4..second - 1]), [0.5, 1.0, 0.5]);
}

/// The ids of the parts do not come from those of the design: nothing is
/// lost when the design has no id left.
#[test]
fn a_design_without_free_ids_is_divided_the_same() {
    let doc = design();
    let mut last = doc.clone();
    last.next_id = MAX_NEXT_ID;
    let options = SplitOptions {
        basting: true,
        ..SplitOptions::default()
    };
    let (plan, last) = (split_of(&doc, &options), split_of(&last, &options));
    assert_sound("no free ids", &last);
    assert_eq!(plan, last);
    for part in &last.parts {
        let ids: Vec<u64> = part.sources.iter().map(|(id, _)| id.0).collect();
        assert_eq!(ids, (1..=ids.len() as u64).collect::<Vec<_>>());
        assert_eq!(part.sources[0].1, Source::Basting);
        assert_eq!(part.sources[1].1, Source::Marks);
    }
}

#[test]
fn the_boxes_give_the_preview_of_every_hoop() {
    let doc = design();
    let boxes = split::object_boxes(&doc, &mut StitchCache::new());
    for hoop_mm in [[100.0, 100.0], [130.0, 180.0], [360.0, 200.0], [0.0, 1.0]] {
        let options = SplitOptions {
            hoop_mm,
            ..SplitOptions::default()
        };
        assert_eq!(
            split::layout_with(&boxes, &options),
            split::layout(&doc, &mut StitchCache::new(), &options)
        );
    }
}
