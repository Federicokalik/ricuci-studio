// SPDX-License-Identifier: AGPL-3.0-or-later

//! Texts in the document (ADR 0019): stitches, groups of letters, holes,
//! picking, conversion into shapes and times.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use ricuci_doc::auto::{AutoEffect, on_add};
use ricuci_doc::check::{self, NoFix, Rule};
use ricuci_doc::machine::Command as Machine;
use ricuci_doc::text::{MISSING_FONT, to_shapes};
use ricuci_doc::{
    Bounds, BuiltinFont, Command, ContourRole, Document, FillParams, Font, FontRef, Object,
    ObjectBody, ObjectId, Placement, RunningParams, SatinFillParams, Shape, StitchCache,
    StitchSpec, TextLayout, TextObject, TextSpec, TextStitch, Thread, TransformOp, Vec2,
};
use ricuci_stitch::{Kind, StitchPoint};

fn satin() -> TextStitch {
    TextStitch::Satin(SatinFillParams::default())
}

fn text(id: u64, text: &str, font: BuiltinFont, height_mm: f64, stitch: TextStitch) -> Object {
    Object {
        id: ObjectId(id),
        name: "Testo 1".into(),
        thread: Some(Thread::rgb(0x001F_2E5A)),
        body: ObjectBody::Text(TextObject {
            spec: TextSpec {
                text: text.into(),
                font: FontRef::Builtin(font),
                height_mm,
                spacing_mm: 0.0,
                kerning: true,
                layout: TextLayout::Line { curvature: 0.0 },
                tie_letters: true,
            },
            stitch,
            placement: Placement {
                origin: Vec2::ZERO,
                angle_deg: 0.0,
            },
        }),
    }
}

fn spec_of(object: &mut Object) -> &mut TextObject {
    match &mut object.body {
        ObjectBody::Text(text) => text,
        _ => panic!("not a text"),
    }
}

fn background(id: u64) -> Object {
    Object {
        id: ObjectId(id),
        name: "Sfondo".into(),
        thread: Some(Thread::rgb(0x00C0_392B)),
        body: ObjectBody::shape(
            Shape::rect(Vec2::new(-45.0, -15.0), Vec2::new(45.0, 30.0)),
            StitchSpec::Fill(FillParams::default()),
        ),
    }
}

fn doc_of(objects: Vec<Object>) -> Document {
    let mut doc = Document::new();
    doc.next_id = objects.iter().map(|o| o.id.0 + 1).max().unwrap_or(0);
    doc.objects = objects;
    doc
}

fn sewn(doc: &Document, cache: &mut StitchCache, index: usize) -> Arc<[StitchPoint]> {
    cache.stitches(doc, &doc.objects[index]).unwrap()
}

fn count(points: &[StitchPoint], kind: Kind) -> usize {
    points.iter().filter(|p| p.kind == kind).count()
}

fn fnv1a(points: &[StitchPoint]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for p in points {
        let kind = p.kind as u8;
        for byte in
            p.x.to_le_bytes()
                .into_iter()
                .chain(p.y.to_le_bytes())
                .chain([kind])
        {
            h = (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// «Giulia & Marco», 18 mm, on an arc of 35 %, satin.
fn names() -> Document {
    let mut object = text(0, "Giulia & Marco", BuiltinFont::BebasNeue, 18.0, satin());
    spec_of(&mut object).spec.layout = TextLayout::Line { curvature: 0.35 };
    doc_of(vec![object])
}

#[test]
fn two_names_are_sewn_in_time_and_the_same_every_time() {
    let doc = names();
    // The best of three: other tests share the processor.
    let mut first = Duration::MAX;
    let mut second = Duration::MAX;
    let mut hashes = Vec::new();
    for _ in 0..3 {
        let mut cache = StitchCache::new();
        let start = Instant::now();
        let points = sewn(&doc, &mut cache, 0);
        first = first.min(start.elapsed());
        let start = Instant::now();
        let again = sewn(&doc, &mut cache, 0);
        second = second.min(start.elapsed());
        assert!(Arc::ptr_eq(&points, &again), "from the cache");
        hashes.push(fnv1a(&points));
    }
    println!("first {first:?}, second {second:?}");
    let (first_ms, second_ms) = if cfg!(debug_assertions) {
        (1500, 20)
    } else {
        (30, 1)
    };
    assert!(first < Duration::from_millis(first_ms), "{first:?}");
    assert!(second < Duration::from_millis(second_ms), "{second:?}");
    assert_eq!(hashes, [NAMES; 3], "{:#x}", hashes[0]);
}

/// Hash of the stitches of [`names`]: the same on every platform.
const NAMES: u64 = 0x564e_3914_3bfc_351e;

#[test]
fn every_stitch_type_sews_each_letter_apart() {
    for stitch in [
        satin(),
        TextStitch::Fill(FillParams::default()),
        TextStitch::Running(RunningParams::default()),
    ] {
        let doc = doc_of(vec![text(0, "HTL", BuiltinFont::BebasNeue, 20.0, stitch)]);
        let points = sewn(&doc, &mut StitchCache::new(), 0);
        assert_eq!(count(&points, Kind::Jump), 3, "{stitch:?}");
        assert_eq!(points[0].kind, Kind::Jump);
        assert!(count(&points, Kind::Stitch) > 50, "{stitch:?}");
        // Writing order: each jump goes further right.
        let starts: Vec<_> = points
            .iter()
            .filter(|p| p.kind == Kind::Jump)
            .map(|p| p.x)
            .collect();
        assert!(starts.windows(2).all(|w| w[0] < w[1]), "{starts:?}");
    }
}

#[test]
fn letters_that_overlap_are_one_group() {
    let mut object = text(0, "HH", BuiltinFont::BebasNeue, 20.0, satin());
    let apart = doc_of(vec![object.clone()]);
    assert_eq!(
        count(&sewn(&apart, &mut StitchCache::new(), 0), Kind::Jump),
        2
    );
    spec_of(&mut object).spec.spacing_mm = -4.0;
    for stitch in [satin(), TextStitch::Running(RunningParams::default())] {
        spec_of(&mut object).stitch = stitch;
        let doc = doc_of(vec![object.clone()]);
        let mut cache = StitchCache::new();
        let points = sewn(&doc, &mut cache, 0);
        // One satin; one outline, plus the hole between the crossbars.
        assert!(count(&points, Kind::Jump) <= 2, "{stitch:?}");
        let Command::Batch(commands) = to_shapes(&mut cache, &doc, ObjectId(0)).unwrap() else {
            panic!("a batch");
        };
        let Command::AddObjects { objects, .. } = &commands[1] else {
            panic!("an addition");
        };
        if matches!(stitch, TextStitch::Satin(_)) {
            assert_eq!(objects.len(), 1);
        }
    }
}

#[test]
fn trims_between_letters_follow_the_setting() {
    let mut object = text(0, "A A A", BuiltinFont::BebasNeue, 20.0, satin());
    spec_of(&mut object).spec.spacing_mm = 10.0;
    let doc = doc_of(vec![object.clone()]);
    let points = sewn(&doc, &mut StitchCache::new(), 0);
    assert_eq!(count(&points, Kind::Trim), 2);
    spec_of(&mut object).spec.tie_letters = false;
    let mut doc = doc_of(vec![object]);
    doc.settings.trim_jump_mm = 100.0;
    let points = sewn(&doc, &mut StitchCache::new(), 0);
    assert_eq!(count(&points, Kind::Trim), 0);
    // The check sees the long jumps, and its correction trims them.
    let jumps = |doc: &Document| {
        let mut cache = StitchCache::new();
        let output = doc.to_machine(&mut cache);
        check::check(doc, &output, &mut cache)
            .into_iter()
            .find(|i| i.rule() == Rule::JumpWithoutTrim)
    };
    let fix = jumps(&doc).unwrap().fix.unwrap();
    fix.apply(&mut doc).unwrap();
    assert_eq!(jumps(&doc), None);
}

#[test]
fn a_text_over_a_fill_makes_a_hole() {
    for (stitch, holes) in [
        (satin(), true),
        (TextStitch::Fill(FillParams::default()), true),
        (TextStitch::Running(RunningParams::default()), false),
    ] {
        let mut doc = doc_of(vec![background(0)]);
        let mut cache = StitchCache::new();
        let before = sewn(&doc, &mut cache, 0);
        let object = text(1, "HI", BuiltinFont::BebasNeue, 20.0, stitch);
        let added = on_add(&doc, 1, object, &mut cache);
        let expected = if holes {
            AutoEffect::Holes {
                under: vec![ObjectId(0)],
            }
        } else {
            AutoEffect::None
        };
        assert_eq!(added.effect, expected, "{stitch:?}");
        added.command.apply(&mut doc).unwrap();
        let output = doc.to_machine(&mut cache);
        assert!(output.skipped.is_empty(), "{:?}", output.skipped);
        let after = sewn(&doc, &mut cache, 0);
        assert_eq!(after != before, holes);
        // No penetration of the fill deep inside a letter: the hole keeps
        // the overlap of the settings around its edge.
        let inside = |points: &[StitchPoint]| {
            points
                .iter()
                .filter(|p| p.kind == Kind::Stitch)
                .filter(|p| {
                    let p = p.to_mm();
                    let d = doc.settings.overlap_mm + 0.2;
                    // Diagonals too: the inner corners of the «H».
                    [-d, 0.0, d]
                        .iter()
                        .flat_map(|&x| [-d, 0.0, d].map(|y| (x, y)))
                        .all(|(x, y)| {
                            doc.pick_with(&cache, p + Vec2::new(x, y), 0.0) == Some(ObjectId(1))
                        })
                })
                .count()
        };
        if holes {
            assert!(inside(&before) > 0);
            assert_eq!(inside(&after), 0, "{stitch:?}");
            // No layers to correct: the text has its hole.
            let issues = check::check(&doc, &output, &mut cache);
            assert!(issues.iter().all(|i| i.rule() != Rule::Layers));
        }
    }
}

#[test]
fn the_check_asks_for_the_hole_of_a_filled_text() {
    let filled = TextStitch::Fill(FillParams::default());
    let mut doc = doc_of(vec![
        background(0),
        text(1, "HI", BuiltinFont::BebasNeue, 20.0, filled),
    ]);
    let layers = |doc: &Document| {
        let mut cache = StitchCache::new();
        let output = doc.to_machine(&mut cache);
        check::check(doc, &output, &mut cache)
            .into_iter()
            .find(|i| i.rule() == Rule::Layers)
    };
    let issue = layers(&doc).unwrap();
    issue.fix.unwrap().apply(&mut doc).unwrap();
    assert_eq!(layers(&doc), None);
}

#[test]
fn a_text_is_picked_moved_and_rotated() {
    let mut doc = doc_of(vec![
        background(0),
        text(1, "I", BuiltinFont::BebasNeue, 20.0, satin()),
    ]);
    let mut cache = StitchCache::new();
    let id = ObjectId(1);
    let middle = Vec2::new(0.0, 10.0);
    // The pointer never lays out a text: nothing before the first export.
    assert_eq!(doc.pick_with(&cache, middle, 0.5), Some(ObjectId(0)));
    assert_eq!(doc.bounds_of_with(&cache, &[id]), None);
    assert!(cache.text_rings(&doc.objects[1]).is_empty());
    let _ = doc.to_machine(&mut cache);
    assert!(!cache.text_rings(&doc.objects[1]).is_empty());
    assert_eq!(doc.pick_with(&cache, middle, 0.5), Some(id));
    assert_eq!(doc.pick(middle, 0.5), Some(ObjectId(0)), "no fonts there");
    assert_eq!(
        doc.pick_with(&cache, Vec2::new(10.0, 10.0), 0.5),
        Some(ObjectId(0))
    );
    let b = doc.bounds_of_with(&cache, &[id]).unwrap();
    assert!((b.max.y - b.min.y - 20.0).abs() < 0.1, "{b:?}");
    let around = Bounds {
        min: Vec2::new(-10.0, -1.0),
        max: Vec2::new(10.0, 21.0),
    };
    assert_eq!(doc.pick_rect_with(&cache, around), [id]);

    // The outline of the letters follows the commands once the design is
    // exported again, warm cache or not.
    let mut warm = StitchCache::new();
    let _ = sewn(&doc, &mut warm, 1);
    for op in [
        TransformOp::Translate(Vec2::new(5.0, -3.0)),
        TransformOp::Rotate {
            center: Vec2::new(1.0, 2.0),
            deg: 90.0,
        },
    ] {
        let before = doc.bounds_of_with(&cache, &[id]).unwrap();
        Command::Transform { ids: vec![id], op }
            .apply(&mut doc)
            .unwrap();
        assert_eq!(doc.bounds_of_with(&warm, &[id]), None, "an old outline");
        let _ = doc.to_machine(&mut warm);
        cache = StitchCache::new();
        let _ = doc.to_machine(&mut cache);
        let after = doc.bounds_of_with(&warm, &[id]).unwrap();
        assert_eq!(doc.bounds_of_with(&cache, &[id]), Some(after));
        let expected = op.apply_point(before.center());
        assert!(expected.distance(after.center()) < 1e-9);
        assert_eq!(doc.pick_with(&warm, expected, 0.0), Some(id));
        assert_eq!(
            sewn(&doc, &mut warm, 1),
            sewn(&doc, &mut StitchCache::new(), 1)
        );
    }

    // A running text is picked on its outlines only.
    let running = TextStitch::Running(RunningParams::default());
    let line = doc_of(vec![text(0, "I", BuiltinFont::BebasNeue, 20.0, running)]);
    let _ = line.to_machine(&mut cache);
    assert_eq!(line.pick_with(&cache, middle, 0.1), None);
    let edge = line.bounds_of_with(&cache, &[ObjectId(0)]).unwrap().max;
    assert!(
        line.pick_with(&cache, Vec2::new(edge.x, 10.0), 0.1)
            .is_some()
    );
}

/// A rotated text is crossed along its own strokes: the mean stitch is as
/// long as in the straight one, on a line and on an arc.
#[test]
fn the_direction_follows_the_text() {
    let mean = |angle_deg: f64, curvature: f64| {
        let mut object = text(0, "TELE", BuiltinFont::BebasNeue, 20.0, satin());
        let turned = spec_of(&mut object);
        turned.placement.angle_deg = angle_deg;
        // Room for the tops, that an arc under a circle brings together.
        turned.spec.spacing_mm = 6.0;
        turned.spec.layout = TextLayout::Line { curvature };
        let points = sewn(&doc_of(vec![object]), &mut StitchCache::new(), 0);
        let lengths: Vec<f64> = points
            .windows(2)
            .filter(|w| w[0].kind == Kind::Stitch && w[1].kind == Kind::Stitch)
            .map(|w| w[0].to_mm().distance(w[1].to_mm()))
            .collect();
        lengths.iter().sum::<f64>() / lengths.len() as f64
    };
    let straight = mean(0.0, 0.0);
    for (angle_deg, curvature) in [(37.0, 0.0), (-120.0, 0.0), (0.0, 0.6), (25.0, -0.15)] {
        let turned = mean(angle_deg, curvature);
        assert!(
            (turned - straight).abs() < 0.1 * straight,
            "{angle_deg} {curvature}: {turned} and {straight}"
        );
    }
}

#[test]
fn a_text_waits_for_its_font() {
    let bytes: Arc<[u8]> = Arc::from(BuiltinFont::Caveat.bytes());
    let font = Font::from_bytes(bytes).unwrap();
    let mut object = text(0, "Anna", BuiltinFont::Caveat, 18.0, satin());
    spec_of(&mut object).spec.font = FontRef::Local {
        family: "Caveat".into(),
        digest: font.digest(),
    };
    let doc = doc_of(vec![object]);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    assert_eq!(output.skipped[0].error, MISSING_FONT);
    let issues = check::check(&doc, &output, &mut cache);
    assert_eq!(issues[0].no_fix, Some(NoFix::FontMissing));
    assert!(to_shapes(&mut cache, &doc, ObjectId(0)).is_none());
    cache.add_font(font);
    let output = doc.to_machine(&mut cache);
    assert!(output.skipped.is_empty());
    let builtin = doc_of(vec![text(0, "Anna", BuiltinFont::Caveat, 18.0, satin())]);
    assert_eq!(
        output.design.records,
        builtin.to_machine(&mut StitchCache::new()).design.records
    );
}

/// The order of today stays while the box of a text is unknown.
#[test]
fn a_missing_font_keeps_the_order() {
    let mut object = text(1, "Anna", BuiltinFont::Caveat, 18.0, satin());
    spec_of(&mut object).spec.font = FontRef::Local {
        family: "Ignoto".into(),
        digest: ricuci_doc::FontDigest([1; 32]),
    };
    let mut last = background(2);
    let ObjectBody::Shape { shape, .. } = &mut last.body else {
        panic!("shape");
    };
    *shape = Shape::rect(Vec2::new(-5.0, -40.0), Vec2::new(5.0, -30.0));
    let mut doc = doc_of(vec![background(0), object, last]);
    let now: Vec<_> = doc.objects.iter().map(|o| o.id).collect();
    assert_eq!(ricuci_doc::order::optimal_order(&doc), now);
    // With a font that is there, the last fill joins the first.
    spec_of(&mut doc.objects[1]).spec.font = FontRef::Builtin(BuiltinFont::Caveat);
    assert_ne!(ricuci_doc::order::optimal_order(&doc), now);
}

#[test]
fn a_text_becomes_shapes_in_its_place() {
    for stitch in [
        satin(),
        TextStitch::Fill(FillParams::default()),
        TextStitch::Running(RunningParams::default()),
    ] {
        let mut doc = doc_of(vec![background(0), background(2)]);
        let mut cache = StitchCache::new();
        let id = ObjectId(1);
        let mut object = text(1, "Bio", BuiltinFont::Caveat, 20.0, stitch);
        spec_of(&mut object).placement.angle_deg = 20.0;
        on_add(&doc, 1, object, &mut cache)
            .command
            .apply(&mut doc)
            .unwrap();
        let before = doc.clone();
        let command = to_shapes(&mut cache, &doc, id).unwrap();
        let inverse = command.apply(&mut doc).unwrap();
        let shapes = &doc.objects[1..doc.objects.len() - 1];
        assert_eq!(doc.objects[0].id, ObjectId(0));
        assert_eq!(doc.objects.last().unwrap().id, ObjectId(2));
        assert_eq!(shapes[0].name, "Testo 1 1");
        assert!(
            shapes.iter().all(|o| o.thread == before.objects[1].thread
                && matches!(o.body, ObjectBody::Shape { .. }))
        );
        let ObjectBody::Shape { knockouts, .. } = &doc.objects[0].body else {
            panic!("shape");
        };
        if matches!(stitch, TextStitch::Running(_)) {
            assert!(knockouts.is_empty());
        } else {
            // The hole goes on under the new shapes.
            let ids: Vec<_> = shapes.iter().map(|o| o.id).collect();
            assert_eq!(*knockouts, ids);
            // The counters are cut, the dot is there.
            let roles: Vec<_> = shapes
                .iter()
                .filter_map(|o| match &o.body {
                    ObjectBody::Shape { contours, .. } => Some(contours),
                    _ => None,
                })
                .flatten()
                .map(|c| c.role)
                .collect();
            assert!(roles.contains(&ContourRole::Cut), "{roles:?}");
            assert!(roles.contains(&ContourRole::Add), "{roles:?}");
        }
        let output = doc.to_machine(&mut cache);
        assert!(output.skipped.is_empty(), "{:?}", output.skipped);
        // The shapes lie where the text was.
        let old = before.bounds_of_with(&cache, &[id]).unwrap();
        let new = shapes
            .iter()
            .filter_map(Object::bounds)
            .reduce(Bounds::union)
            .unwrap();
        assert!(old.min.distance(new.min) < 0.1 && old.max.distance(new.max) < 0.1);
        inverse.apply(&mut doc).unwrap();
        assert_eq!(doc, before);
    }
}

/// The same export whatever the cache holds, and the stitches of a text come
/// back from the cache after a change elsewhere.
#[test]
fn a_warm_cache_changes_nothing() {
    let mut doc = names();
    doc.objects.push(text(
        1,
        "ciao",
        BuiltinFont::Caveat,
        25.0,
        TextStitch::Running(RunningParams::default()),
    ));
    doc.objects.insert(0, background(2));
    doc.next_id = 3;
    let mut warm = StitchCache::new();
    let _ = doc.to_machine(&mut warm);
    warm.retain(&doc);
    let kept = sewn(&doc, &mut warm, 1);
    Command::Transform {
        ids: vec![ObjectId(2)],
        op: TransformOp::Translate(Vec2::new(1.0, 0.0)),
    }
    .apply(&mut doc)
    .unwrap();
    let output = doc.to_machine(&mut warm);
    assert_eq!(output, doc.to_machine(&mut StitchCache::new()));
    assert!(Arc::ptr_eq(&kept, &sewn(&doc, &mut warm, 1)));
    assert!(
        output
            .design
            .records
            .iter()
            .any(|r| r.command == Machine::Stitch)
    );
}

#[test]
fn a_text_without_letters_is_refused_not_a_panic() {
    for (words, height) in [("", 18.0), ("   ", 18.0), ("漢", 18.0)] {
        let doc = doc_of(vec![text(
            0,
            words,
            BuiltinFont::BebasNeue,
            height,
            satin(),
        )]);
        let output = doc.to_machine(&mut StitchCache::new());
        assert_eq!(output.skipped.len(), 1, "{words:?}");
    }
    // 100 m of letters: past the range of the engine.
    let doc = doc_of(vec![text(
        0,
        &"W".repeat(200),
        BuiltinFont::BebasNeue,
        500.0,
        satin(),
    )]);
    let output = doc.to_machine(&mut StitchCache::new());
    assert_eq!(output.skipped[0].error, ricuci_doc::StitchError::TooLarge);
}

/// At most 1000 texts and 40 000 characters, from a file or a command; undo
/// always works.
#[test]
fn a_document_has_a_limit_of_texts() {
    use ricuci_doc::{MAX_TEXT_CHARACTERS, MAX_TEXTS, validate};
    let many = |count: usize, characters: usize| {
        let words = "a".repeat(characters);
        doc_of(
            (0..count as u64)
                .map(|id| text(id, &words, BuiltinFont::Pacifico, 10.0, satin()))
                .collect(),
        )
    };
    let refused = Err(ricuci_doc::CommandError::InvalidParameter("too many texts"));
    assert_eq!(validate::document(&many(MAX_TEXTS + 1, 1)), refused);
    assert_eq!(
        validate::document(&many(MAX_TEXT_CHARACTERS / 200 + 1, 200)),
        refused
    );
    for full in [many(MAX_TEXTS, 1), many(MAX_TEXT_CHARACTERS / 200, 200)] {
        assert_eq!(validate::document(&full), Ok(()));
        let mut doc = full.clone();
        let one = text(doc.next_id, "a", BuiltinFont::Pacifico, 10.0, satin());
        let add = Command::AddObjects {
            index: 0,
            objects: vec![one],
        };
        assert_eq!(add.apply(&mut doc).map(|_| ()), refused);
        assert_eq!(doc, full, "a refused command changes nothing");
        let undo = Command::RemoveObjects {
            ids: vec![ObjectId(0), ObjectId(1)],
        }
        .apply(&mut doc)
        .unwrap();
        undo.apply(&mut doc).unwrap();
        assert_eq!(doc.objects, full.objects);
    }
    // A longer text in the place of a short one.
    let mut objects = many(MAX_TEXT_CHARACTERS / 200, 200).objects;
    spec_of(&mut objects[0]).spec.text = "a".into();
    let mut doc = doc_of(objects);
    let grown = |characters: usize| {
        let mut object = doc.objects[0].clone();
        spec_of(&mut object).spec.text = "a".repeat(characters);
        object
    };
    let extra = text(
        doc.next_id,
        &"a".repeat(199),
        BuiltinFont::Pacifico,
        10.0,
        satin(),
    );
    let (short, long) = (grown(1), grown(2));
    Command::AddObjects {
        index: 0,
        objects: vec![extra],
    }
    .apply(&mut doc)
    .unwrap();
    let replace = |object: &Object| Command::ReplaceObjects {
        objects: vec![object.clone()],
    };
    assert!(replace(&short).apply(&mut doc).is_ok());
    assert_eq!(replace(&long).apply(&mut doc).map(|_| ()), refused);
    let mut long = long;
    let text = spec_of(&mut long);
    let set = Command::SetText {
        id: ObjectId(0),
        spec: text.spec.clone(),
        stitch: text.stitch,
    };
    assert_eq!(set.apply(&mut doc).map(|_| ()), refused);
}
