// SPDX-License-Identifier: AGPL-3.0-or-later

//! P6 DoD: holes with a 0.4 mm overlap and merges of equal objects
//! (ADR 0017, points 2–4). Written by the coordinator before slice D: they
//! are the contract. Slice D removes the `#[ignore]` marks.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::auto::{self, AutoEffect, Refusal};
use ricuci_doc::{
    Command, Document, FillParams, History, MachineOutput, Object, ObjectBody, ObjectId, Record,
    RunningParams, Shape, StitchCache, StitchSpec, Thread, TransformOp, Vec2,
};

const RED: u32 = 0x00C0_392B;
const BLUE: u32 = 0x001F_4E79;

fn fill(id: u64, shape: Shape, rgb: u32) -> Object {
    Object {
        id: ObjectId(id),
        name: format!("o{id}"),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::shape(shape, StitchSpec::Fill(FillParams::default())),
    }
}

/// Adds `object` the way the app does: through `auto::on_add`.
fn add(doc: &mut Document, history: &mut History, object: Object) -> AutoEffect {
    let addition = auto::on_add(doc, doc.objects.len(), object, &mut StitchCache::new());
    history.execute(doc, addition.command).unwrap();
    addition.effect
}

fn output(doc: &Document) -> MachineOutput {
    doc.to_machine(&mut StitchCache::new())
}

fn model(r: &Record) -> Vec2 {
    Vec2::new(r.x / 10.0, -r.y / 10.0)
}

/// Needle points of the object `id`.
fn needles(out: &MachineOutput, id: ObjectId) -> Vec<Vec2> {
    let span = out.spans.iter().find(|s| s.id == id).unwrap();
    out.design.records[span.records.clone()]
        .iter()
        .filter(|r| r.command == ricuci_doc::machine::Command::Stitch)
        .map(model)
        .collect()
}

#[test]
fn a_shape_on_top_makes_a_hole_with_overlap() {
    let mut doc = Document::new();
    let mut history = History::new();
    let ellipse = Shape::ellipse(Vec2::ZERO, 30.0, 20.0);
    add(&mut doc, &mut history, fill(0, ellipse, BLUE));
    let (lo, hi) = (Vec2::new(-10.0, -8.0), Vec2::new(10.0, 8.0));
    let effect = add(&mut doc, &mut history, fill(1, Shape::rect(lo, hi), RED));
    assert_eq!(
        effect,
        AutoEffect::Holes {
            under: vec![ObjectId(0)]
        }
    );
    // How deep the needles of the ellipse go inside the rectangle.
    let depth = |p: Vec2| (p.x - lo.x).min(hi.x - p.x).min(p.y - lo.y).min(hi.y - p.y);
    let deepest = needles(&output(&doc), ObjectId(0))
        .into_iter()
        .map(depth)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        deepest <= 0.4 + 0.1,
        "needles {deepest} mm inside the shape above"
    );
    assert!(
        deepest >= 0.2,
        "the fill stops {deepest} mm before the edge"
    );

    // One step of Undo removes the shape and the hole.
    history.undo(&mut doc).unwrap();
    assert_eq!(doc.objects.len(), 1);
    assert!(matches!(
        &doc.objects[0].body,
        ObjectBody::Shape { knockouts, .. } if knockouts.is_empty()
    ));
}

#[test]
fn the_hole_follows_the_shape_above() {
    let mut doc = Document::new();
    let mut history = History::new();
    add(
        &mut doc,
        &mut history,
        fill(0, Shape::ellipse(Vec2::ZERO, 30.0, 20.0), BLUE),
    );
    add(
        &mut doc,
        &mut history,
        fill(
            1,
            Shape::rect(Vec2::new(-5.0, -5.0), Vec2::new(5.0, 5.0)),
            RED,
        ),
    );
    let before = needles(&output(&doc), ObjectId(0));
    history
        .execute(
            &mut doc,
            Command::Transform {
                ids: vec![ObjectId(1)],
                op: TransformOp::Translate(Vec2::new(12.0, 0.0)),
            },
        )
        .unwrap();
    let after = needles(&output(&doc), ObjectId(0));
    assert_ne!(before, after);
    // No needle in the middle of the moved square.
    assert!(
        after
            .iter()
            .all(|p| (p.x - 12.0).abs() > 4.0 || p.y.abs() > 4.0)
    );
}

#[test]
fn equal_fills_that_touch_are_merged() {
    let mut doc = Document::new();
    let mut history = History::new();
    add(
        &mut doc,
        &mut history,
        fill(
            0,
            Shape::rect(Vec2::new(-20.0, -10.0), Vec2::new(0.0, 10.0)),
            RED,
        ),
    );
    let effect = add(
        &mut doc,
        &mut history,
        fill(
            1,
            Shape::rect(Vec2::new(0.0, -10.0), Vec2::new(20.0, 10.0)),
            RED,
        ),
    );
    assert_eq!(effect, AutoEffect::Merged { into: ObjectId(0) });
    assert_eq!(doc.objects.len(), 1);
    let out = output(&doc);
    assert_eq!(out.spans.len(), 1);
    let records = &out.design.records;
    let count = |c| records.iter().filter(|r| r.command == c).count();
    // One piece: one entry jump, no trim, one tie-in and one tie-off.
    assert_eq!(count(ricuci_doc::machine::Command::Jump), 1);
    assert_eq!(count(ricuci_doc::machine::Command::Trim), 0);
    history.undo(&mut doc).unwrap();
    assert_eq!(doc.objects.len(), 1);
    assert!(matches!(
        &doc.objects[0].body,
        ObjectBody::Shape { contours, .. } if contours.is_empty()
    ));
}

#[test]
fn different_threads_running_stitches_and_switches_off_only_add() {
    let base = || {
        let mut doc = Document::new();
        let mut history = History::new();
        add(
            &mut doc,
            &mut history,
            fill(
                0,
                Shape::rect(Vec2::new(-20.0, -10.0), Vec2::new(0.0, 10.0)),
                RED,
            ),
        );
        (doc, history)
    };
    // Different thread, touching only: neither merge nor hole.
    let (mut doc, mut history) = base();
    let touching = fill(
        1,
        Shape::rect(Vec2::new(0.0, -10.0), Vec2::new(20.0, 10.0)),
        BLUE,
    );
    assert_eq!(add(&mut doc, &mut history, touching), AutoEffect::None);
    // A running stitch never merges and never makes holes.
    let (mut doc, mut history) = base();
    let run = Object {
        body: ObjectBody::shape(
            Shape::rect(Vec2::new(-15.0, -5.0), Vec2::new(-5.0, 5.0)),
            StitchSpec::Running(RunningParams::default()),
        ),
        ..fill(1, Shape::default(), RED)
    };
    assert_eq!(add(&mut doc, &mut history, run), AutoEffect::None);
    // Switches off.
    let (mut doc, mut history) = base();
    doc.settings.auto_holes = false;
    doc.settings.auto_merge = false;
    let over = fill(
        1,
        Shape::rect(Vec2::new(-15.0, -5.0), Vec2::new(-5.0, 5.0)),
        RED,
    );
    assert_eq!(add(&mut doc, &mut history, over), AutoEffect::None);
    assert_eq!(doc.objects.len(), 2);
}

#[test]
fn unisci_and_sottrai() {
    let mut doc = Document::new();
    doc.settings.auto_holes = false;
    doc.settings.auto_merge = false;
    let mut history = History::new();
    add(
        &mut doc,
        &mut history,
        fill(0, Shape::ellipse(Vec2::ZERO, 30.0, 30.0), RED),
    );
    add(
        &mut doc,
        &mut history,
        fill(1, Shape::ellipse(Vec2::ZERO, 15.0, 15.0), BLUE),
    );
    add(
        &mut doc,
        &mut history,
        fill(
            2,
            Shape::rect(Vec2::new(40.0, 0.0), Vec2::new(50.0, 10.0)),
            BLUE,
        ),
    );

    // Sottrai: the small circle becomes the hole of the large one: a donut.
    let ring = auto::subtract_command(&doc, ObjectId(1), ObjectId(0)).unwrap();
    history.execute(&mut doc, ring).unwrap();
    assert_eq!(doc.objects.len(), 2);
    let area = doc.sewn_area(ObjectId(0)).unwrap().unwrap();
    let expected = std::f64::consts::PI * (900.0 - 225.0);
    assert!((area.area() - expected).abs() < expected * 0.002);
    // Disjoint shapes cannot be subtracted.
    assert_eq!(
        auto::subtract_command(&doc, ObjectId(2), ObjectId(0)),
        Err(Refusal::NoOverlap)
    );

    // Unisci: one object, the first keeps its thread.
    // The first object may keep its own hole; disjoint fills may be joined;
    // the order of the ids does not matter.
    assert!(auto::merge_command(&doc, &[ObjectId(2), ObjectId(0)]).is_ok());
    assert_eq!(
        auto::merge_command(&doc, &[ObjectId(2), ObjectId(0)]),
        auto::merge_command(&doc, &[ObjectId(0), ObjectId(2)])
    );
    // An object other than the first may not bring a hole of its own.
    let mut swapped = doc.clone();
    Command::Reorder {
        order: vec![ObjectId(2), ObjectId(0)],
    }
    .apply(&mut swapped)
    .unwrap();
    assert_eq!(
        auto::merge_command(&swapped, &[ObjectId(0), ObjectId(2)]),
        Err(Refusal::HasContours(ObjectId(0)))
    );
    let mut plain = Document::new();
    plain.settings = doc.settings;
    let mut h = History::new();
    add(
        &mut plain,
        &mut h,
        fill(
            0,
            Shape::rect(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0)),
            RED,
        ),
    );
    add(
        &mut plain,
        &mut h,
        fill(
            1,
            Shape::rect(Vec2::new(5.0, 5.0), Vec2::new(15.0, 15.0)),
            BLUE,
        ),
    );
    let merged = auto::merge_command(&plain, &[ObjectId(1), ObjectId(0)]).unwrap();
    h.execute(&mut plain, merged).unwrap();
    assert_eq!(plain.objects.len(), 1);
    assert_eq!(plain.objects[0].thread, Some(Thread::rgb(RED)));
    assert_eq!(plain.sewn_area(ObjectId(0)).unwrap().unwrap().area(), 175.0);
    assert_eq!(
        auto::merge_command(&plain, &[ObjectId(0)]),
        Err(Refusal::WrongCount)
    );
}

#[test]
fn cache_tracks_linked_geometry_and_ignores_unrelated_objects() {
    let mut doc = Document::new();
    let mut base = fill(0, Shape::rect(Vec2::ZERO, Vec2::new(10.0, 10.0)), RED);
    if let ObjectBody::Shape { knockouts, .. } = &mut base.body {
        knockouts.push(ObjectId(1));
    }
    doc.objects = vec![
        base,
        fill(
            1,
            Shape::rect(Vec2::new(6.0, 2.0), Vec2::new(14.0, 6.0)),
            BLUE,
        ),
        fill(
            2,
            Shape::rect(Vec2::new(30.0, 0.0), Vec2::new(35.0, 5.0)),
            BLUE,
        ),
    ];
    let mut cache = StitchCache::new();
    let a = cache.stitches(&doc, &doc.objects[0]).unwrap();
    // An unrelated object moves: the cache holds.
    if let ObjectBody::Shape { shape, .. } = &mut doc.objects[2].body {
        shape.nodes[0].pos.x += 1.0;
    }
    let b = cache.stitches(&doc, &doc.objects[0]).unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    // The linked shape above changes where it overlaps: new stitches.
    if let ObjectBody::Shape { shape, .. } = &mut doc.objects[1].body {
        shape.nodes[0].pos.x += 1.0;
    }
    let c = cache.stitches(&doc, &doc.objects[0]).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&b, &c));
    // The linked shape moves far away: no hole, the stitches of the cover,
    // and moving it further keeps them in the cache.
    if let ObjectBody::Shape { shape, .. } = &mut doc.objects[1].body {
        for node in &mut shape.nodes {
            node.pos.x += 40.0;
        }
    }
    let d = cache.stitches(&doc, &doc.objects[0]).unwrap();
    // Same as a knockout that does not exist: the stitches of the cover.
    let mut plain = doc.clone();
    if let ObjectBody::Shape { knockouts, .. } = &mut plain.objects[0].body {
        *knockouts = vec![ObjectId(99)];
    }
    let without = StitchCache::new()
        .stitches(&plain, &plain.objects[0])
        .unwrap();
    assert_eq!(*d, *without);
    if let ObjectBody::Shape { shape, .. } = &mut doc.objects[1].body {
        shape.nodes[0].pos.x += 1.0;
    }
    let e = cache.stitches(&doc, &doc.objects[0]).unwrap();
    assert!(std::sync::Arc::ptr_eq(&d, &e));
}

#[test]
fn disjoint_pieces_generate_trim_and_pick_contours() {
    use ricuci_doc::{Contour, ContourRole};
    let mut doc = Document::new();
    let mut object = fill(0, Shape::rect(Vec2::ZERO, Vec2::new(10.0, 10.0)), RED);
    if let ObjectBody::Shape { contours, .. } = &mut object.body {
        contours.push(Contour {
            shape: Shape::rect(Vec2::new(50.0, 0.0), Vec2::new(60.0, 10.0)),
            role: ContourRole::Add,
        });
        contours.push(Contour {
            shape: Shape::rect(Vec2::new(2.0, 2.0), Vec2::new(4.0, 4.0)),
            role: ContourRole::Cut,
        });
    }
    doc.objects.push(object);
    assert_eq!(doc.pick(Vec2::new(55.0, 5.0), 0.0), Some(ObjectId(0)));
    assert_eq!(doc.pick(Vec2::new(3.0, 3.0), 0.0), None);
    assert_eq!(
        doc.pick_node(ObjectId(0), Vec2::new(50.0, 0.0), 0.01, false)
            .unwrap()
            .contour,
        Some(0)
    );
    // Remove the hole so this test does not depend on the zone worker.
    if let ObjectBody::Shape { contours, .. } = &mut doc.objects[0].body {
        contours.pop();
    }
    let out = output(&doc);
    assert_eq!(
        out.design
            .records
            .iter()
            .filter(|r| r.command == ricuci_doc::machine::Command::Trim)
            .count(),
        1
    );
}

#[test]
fn command_refusals_report_the_reason() {
    use ricuci_doc::{Contour, ContourRole};
    let mut doc = Document::new();
    let rect = Shape::rect(Vec2::ZERO, Vec2::new(10.0, 10.0));
    doc.objects = vec![fill(0, rect.clone(), RED), fill(1, rect.clone(), BLUE)];
    assert_eq!(
        auto::merge_command(&doc, &[ObjectId(0)]),
        Err(Refusal::WrongCount)
    );
    assert_eq!(
        auto::subtract_command(&doc, ObjectId(0), ObjectId(0)),
        Err(Refusal::WrongCount)
    );
    let mut open = rect.clone();
    open.closed = false;
    if let ObjectBody::Shape { shape, .. } = &mut doc.objects[1].body {
        *shape = open;
    }
    assert_eq!(
        auto::subtract_command(&doc, ObjectId(1), ObjectId(0)),
        Err(Refusal::Open(ObjectId(1)))
    );
    if let ObjectBody::Shape {
        shape, contours, ..
    } = &mut doc.objects[1].body
    {
        *shape = rect.clone();
        contours.push(Contour {
            shape: rect.clone(),
            role: ContourRole::Cut,
        });
    }
    assert_eq!(
        auto::subtract_command(&doc, ObjectId(1), ObjectId(0)),
        Err(Refusal::HasContours(ObjectId(1)))
    );
    assert_eq!(
        auto::merge_command(&doc, &[ObjectId(0), ObjectId(1)]),
        Err(Refusal::HasContours(ObjectId(1)))
    );
    assert_eq!(
        auto::merge_command(&doc, &[ObjectId(0), ObjectId(9)]),
        Err(Refusal::NotAFill(ObjectId(9)))
    );
    if let ObjectBody::Shape {
        contours, shape, ..
    } = &mut doc.objects[1].body
    {
        contours.clear();
        *shape = Shape::rect(Vec2::new(30.0, 30.0), Vec2::new(40.0, 40.0));
    }
    assert_eq!(
        auto::subtract_command(&doc, ObjectId(1), ObjectId(0)),
        Err(Refusal::NoOverlap)
    );
}

/// The app adds with the cache of its export (third round of the review,
/// R1): the same commands as with a cold cache, after every refresh; a
/// shape far from every fill, a merge and holes.
#[test]
fn additions_read_the_cache_of_the_export() {
    let mut doc = Document::new();
    let mut history = History::new();
    let mut cache = StitchCache::new();
    let shapes = [
        fill(0, Shape::ellipse(Vec2::ZERO, 30.0, 20.0), BLUE),
        fill(1, Shape::ellipse(Vec2::new(80.0, 0.0), 10.0, 10.0), RED),
        fill(
            2,
            Shape::rect(Vec2::new(-10.0, -5.0), Vec2::new(85.0, 5.0)),
            RED,
        ),
        fill(
            3,
            Shape::rect(Vec2::new(200.0, 200.0), Vec2::new(210.0, 210.0)),
            BLUE,
        ),
        fill(
            4,
            Shape::rect(Vec2::new(-5.0, -15.0), Vec2::new(5.0, 15.0)),
            0x0011_2233,
        ),
    ];
    let mut effects = Vec::new();
    for object in shapes {
        let index = doc.objects.len();
        let cold = auto::on_add(&doc, index, object.clone(), &mut StitchCache::new());
        let warm = auto::on_add(&doc, index, object, &mut cache);
        assert_eq!(warm, cold);
        effects.push(warm.effect);
        history.execute(&mut doc, warm.command).unwrap();
        let _ = doc.to_machine(&mut cache);
        cache.retain(&doc);
    }
    assert_eq!(
        effects,
        vec![
            AutoEffect::None,
            AutoEffect::None,
            AutoEffect::Merged { into: ObjectId(1) },
            AutoEffect::None,
            AutoEffect::Holes {
                under: vec![ObjectId(0), ObjectId(1)]
            },
        ]
    );
}
