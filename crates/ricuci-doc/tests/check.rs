// SPDX-License-Identifier: AGPL-3.0-or-later

//! P6 DoD: every rule of the sewing check has a positive and a negative test
//! (ADR 0017, point 7).
//!
//! [`case`] has an exhaustive `match` on [`Rule`]: a new rule does not compile
//! until it has its two documents here. The coordinator wrote the cases of
//! `WideSatin`, `OutsideHoop` and `NotStitched` (W0); slice K writes the
//! others and removes the `#[ignore]` marks.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::check::{self, Detail, Issue, NoFix, Rule, Severity};
use ricuci_doc::{
    BuiltinFont, Command, Document, FillParams, FontDigest, FontRef, HoopSize, Object, ObjectBody,
    ObjectId, Placement, RunningParams, SatinFillParams, SatinParams, Shape, StitchCache,
    StitchSpec, TextLayout, TextObject, TextSpec, TextStitch, Thread, Vec2,
};

fn object(id: u64, shape: Shape, stitch: StitchSpec, rgb: u32) -> Object {
    Object {
        id: ObjectId(id),
        name: format!("o{id}"),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::shape(shape, stitch),
    }
}

fn bebas() -> FontRef {
    FontRef::Builtin(BuiltinFont::BebasNeue)
}

fn text(text: &str, font: FontRef, height_mm: f64) -> Object {
    Object {
        id: ObjectId(0),
        name: "Testo".into(),
        thread: Some(Thread::rgb(0x0011_2233)),
        body: ObjectBody::Text(TextObject {
            spec: TextSpec {
                text: text.into(),
                font,
                height_mm,
                spacing_mm: 0.0,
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

fn doc_of(objects: Vec<Object>) -> Document {
    let mut doc = Document::new();
    doc.next_id = objects.iter().map(|o| o.id.0 + 1).max().unwrap_or(0);
    doc.objects = objects;
    doc
}

fn issues(doc: &Document) -> Vec<Issue> {
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    check::check(doc, &output, &mut cache)
}

/// Units of boolean work of the check of the [`Rule::Unfinished`] case: less
/// than any test of two covers.
const SMALL_BUDGET: u64 = 1;

fn of_rule(doc: &Document, rule: Rule) -> Vec<Issue> {
    let found = if rule == Rule::Unfinished {
        let mut cache = StitchCache::new();
        let output = doc.to_machine(&mut cache);
        check::check_within(doc, &output, &mut cache, SMALL_BUDGET)
    } else {
        issues(doc)
    };
    found.into_iter().filter(|i| i.rule() == rule).collect()
}

fn satin(width: f64, split_mm: Option<f64>) -> StitchSpec {
    StitchSpec::Satin(SatinParams {
        width,
        split_mm,
        ..SatinParams::default()
    })
}

fn line(from: Vec2, to: Vec2) -> Shape {
    Shape {
        nodes: vec![
            ricuci_doc::Node::new(from, ricuci_doc::NodeKind::Corner),
            ricuci_doc::Node::new(to, ricuci_doc::NodeKind::Corner),
        ],
        closed: false,
    }
}

/// The document that breaks `rule` (positive) and a close one that does not
/// (negative).
fn case(rule: Rule) -> (Document, Document) {
    match rule {
        Rule::WideSatin => (
            doc_of(vec![object(
                0,
                line(Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0)),
                satin(8.0, None),
                0x0011_2233,
            )]),
            doc_of(vec![object(
                0,
                line(Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0)),
                satin(8.0, Some(7.0)),
                0x0011_2233,
            )]),
        ),
        Rule::OutsideHoop => {
            let square = |x: f64| {
                object(
                    0,
                    Shape::rect(Vec2::new(x, -10.0), Vec2::new(x + 20.0, 10.0)),
                    StitchSpec::Fill(FillParams::default()),
                    0x0011_2233,
                )
            };
            (doc_of(vec![square(40.0)]), doc_of(vec![square(10.0)]))
        }
        Rule::NotStitched => {
            // A running stitch of 3 µm: the engine finds no length.
            let tiny = line(Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.0));
            (
                doc_of(vec![object(
                    0,
                    tiny,
                    StitchSpec::Running(RunningParams::default()),
                    0x0011_2233,
                )]),
                doc_of(vec![object(
                    0,
                    line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
                    StitchSpec::Running(RunningParams::default()),
                    0x0011_2233,
                )]),
            )
        }
        Rule::Layers => {
            let fill = |id, x| {
                object(
                    id,
                    Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
                    StitchSpec::Fill(FillParams::default()),
                    0x112233 + id as u32,
                )
            };
            (
                doc_of(vec![fill(0, 0.0), fill(1, 5.0)]),
                doc_of(vec![fill(0, 0.0), fill(1, 20.0)]),
            )
        }
        Rule::ColorChanges => {
            let make = |id, x, color| {
                object(
                    id,
                    line(Vec2::new(x, 0.0), Vec2::new(x + 4.0, 0.0)),
                    StitchSpec::Running(RunningParams::default()),
                    color,
                )
            };
            (
                doc_of(vec![make(0, -20.0, 1), make(1, 0.0, 2), make(2, 20.0, 1)]),
                doc_of(vec![make(0, -20.0, 1), make(1, 0.0, 1), make(2, 20.0, 2)]),
            )
        }
        Rule::JumpWithoutTrim => {
            use ricuci_doc::{BlockKind, BlockPoint};
            let block = |trim| {
                let mut points = vec![BlockPoint {
                    pos: Vec2::ZERO,
                    kind: BlockKind::Stitch,
                }];
                if trim {
                    points.push(BlockPoint {
                        pos: Vec2::ZERO,
                        kind: BlockKind::Trim,
                    });
                }
                points.extend([
                    BlockPoint {
                        pos: Vec2::new(10.0, 0.0),
                        kind: BlockKind::Jump,
                    },
                    BlockPoint {
                        pos: Vec2::new(11.0, 0.0),
                        kind: BlockKind::Stitch,
                    },
                ]);
                doc_of(vec![Object {
                    id: ObjectId(0),
                    name: String::new(),
                    thread: Some(Thread::rgb(1)),
                    body: ObjectBody::StitchBlock {
                        points,
                        color_change_at: None,
                    },
                }])
            };
            (block(false), block(true))
        }
        // Bebas Neue has a minimum height of 6 mm and no «漢».
        Rule::SmallText => (
            doc_of(vec![text("Anna", bebas(), 4.0)]),
            doc_of(vec![text("Anna", bebas(), 8.0)]),
        ),
        Rule::MissingFont => {
            let library = FontRef::Library {
                source: ricuci_text::catalog::SourceId::GoogleFonts,
                key: "ofl/lobster".into(),
                family: "Lobster".into(),
                url: "https://example.org/Lobster.ttf".into(),
                digest: FontDigest([7; 32]),
            };
            (
                doc_of(vec![text("Anna", library, 18.0)]),
                doc_of(vec![text("Anna", bebas(), 18.0)]),
            )
        }
        Rule::MissingGlyphs => (
            doc_of(vec![text("A漢B漢", bebas(), 18.0)]),
            doc_of(vec![text("AB", bebas(), 18.0)]),
        ),
        Rule::Unfinished => {
            // Checked with `SMALL_BUDGET`: two fills that overlap need a
            // test of their covers, two apart need none.
            let fill = |id, x| {
                object(
                    id,
                    Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
                    StitchSpec::Fill(FillParams::default()),
                    0x112233 + id as u32,
                )
            };
            (
                doc_of(vec![fill(0, 0.0), fill(1, 5.0)]),
                doc_of(vec![fill(0, 0.0), fill(1, 20.0)]),
            )
        }
        Rule::SeparateTwins => {
            let fill = |id, x| {
                object(
                    id,
                    Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
                    StitchSpec::Fill(FillParams::default()),
                    1,
                )
            };
            (
                doc_of(vec![fill(0, 0.0), fill(1, 10.0)]),
                doc_of(vec![fill(0, 0.0), fill(1, 20.0)]),
            )
        }
    }
}

fn assert_rule(rule: Rule) {
    let (positive, negative) = case(rule);
    let found = of_rule(&positive, rule);
    assert_eq!(found.len(), 1, "{rule:?}: positive: {found:?}");
    assert!(of_rule(&negative, rule).is_empty(), "{rule:?}: negative");
    // The correction removes the issue, and is one step of Undo.
    let issue = &found[0];
    if let Some(fix) = &issue.fix {
        let mut fixed = positive.clone();
        let inverse = fix.apply(&mut fixed).unwrap();
        assert!(of_rule(&fixed, rule).is_empty(), "{rule:?}: after the fix");
        inverse.apply(&mut fixed).unwrap();
        assert_eq!(fixed, positive, "{rule:?}: undo");
    } else {
        assert!(issue.no_fix.is_some(), "{rule:?}: no fix and no reason");
    }
}

#[test]
fn wide_satin() {
    assert_rule(Rule::WideSatin);
    let (positive, _) = case(Rule::WideSatin);
    assert_eq!(
        of_rule(&positive, Rule::WideSatin)[0].severity,
        Severity::Warning
    );
}

#[test]
fn outside_hoop() {
    assert_rule(Rule::OutsideHoop);
    // Larger than the hoop: no fix, with the reason.
    let (mut big, _) = case(Rule::OutsideHoop);
    big.hoop = HoopSize::new(15.0, 15.0);
    let found = of_rule(&big, Rule::OutsideHoop);
    assert_eq!(found[0].fix, None);
    assert_eq!(found[0].no_fix, Some(NoFix::DesignTooLarge));
    assert_eq!(found[0].severity, Severity::Error);
}

#[test]
fn not_stitched() {
    assert_rule(Rule::NotStitched);
}

#[test]
fn layers() {
    assert_rule(Rule::Layers);
}

#[test]
fn jump_without_trim() {
    assert_rule(Rule::JumpWithoutTrim);
}

#[test]
fn color_changes() {
    assert_rule(Rule::ColorChanges);
}

#[test]
fn separate_twins() {
    assert_rule(Rule::SeparateTwins);
}

#[test]
fn unfinished() {
    assert_rule(Rule::Unfinished);
    let (positive, _) = case(Rule::Unfinished);
    let found = of_rule(&positive, Rule::Unfinished);
    assert_eq!(
        found[0].detail,
        Detail::Unfinished {
            rules: vec![Rule::Layers]
        }
    );
    assert_eq!(found[0].severity, Severity::Info);
    assert_eq!(found[0].no_fix, Some(NoFix::TooMuchWork));
    assert!(found[0].objects.is_empty());
    // With the budget of the check the same document is checked in full.
    assert!(
        issues(&positive)
            .iter()
            .all(|i| i.rule() != Rule::Unfinished)
    );
}

/// DoD of the P7: the warning appears under the minimum height, and its
/// correction brings the text to the minimum.
#[test]
fn small_text() {
    assert_rule(Rule::SmallText);
    let (positive, _) = case(Rule::SmallText);
    let found = of_rule(&positive, Rule::SmallText);
    assert_eq!(found[0].severity, Severity::Warning);
    assert_eq!(
        found[0].detail,
        Detail::SmallText {
            height_mm: 4.0,
            min_mm: 6.0
        }
    );
}

#[test]
fn missing_font() {
    assert_rule(Rule::MissingFont);
    let (positive, _) = case(Rule::MissingFont);
    // One issue only: the object without stitches is not reported twice.
    let found = issues(&positive);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(found[0].no_fix, Some(NoFix::FontMissing));
    assert_eq!(
        found[0].detail,
        Detail::MissingFont {
            family: "Lobster".into()
        }
    );
}

#[test]
fn missing_glyphs() {
    assert_rule(Rule::MissingGlyphs);
    let (positive, _) = case(Rule::MissingGlyphs);
    let found = of_rule(&positive, Rule::MissingGlyphs);
    assert_eq!(found[0].severity, Severity::Warning);
    assert_eq!(found[0].no_fix, Some(NoFix::GlyphsMissing));
    assert_eq!(found[0].detail, Detail::MissingGlyphs { chars: vec!['漢'] });
}

/// Every rule has its case: the list of tests above covers [`Rule::ALL`].
#[test]
fn every_rule_has_a_test() {
    assert_eq!(Rule::ALL.len(), 11);
}

/// «Correggi tutto» is one step and leaves no fixable issue of the W0 rules.
#[test]
fn fix_all_applies_every_correction() {
    let (mut doc, _) = case(Rule::WideSatin);
    let (outside, _) = case(Rule::OutsideHoop);
    let mut moved = outside.objects[0].clone();
    moved.id = ObjectId(1);
    doc.objects.push(moved);
    doc.next_id = 2;
    let found = issues(&doc);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].rule(), Rule::OutsideHoop, "errors first");
    let all = check::fix_all(&doc, &found).unwrap();
    assert!(matches!(all, Command::Batch(ref c) if c.len() == 2));
    let mut fixed = doc.clone();
    all.apply(&mut fixed).unwrap();
    assert!(issues(&fixed).is_empty(), "{:?}", issues(&fixed));
}

#[test]
fn reorder_keeps_overlapping_objects_in_order() {
    let (mut doc, _) = case(Rule::ColorChanges);
    doc.objects[2] = object(
        2,
        line(Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0)),
        StitchSpec::Running(RunningParams::default()),
        1,
    );
    assert!(of_rule(&doc, Rule::ColorChanges).is_empty());
}

#[test]
fn check_performance() {
    use ricuci_doc::{BlockKind, BlockPoint};
    use std::time::{Duration, Instant};
    let objects = (0..200)
        .map(|id| {
            object(
                id,
                Shape::rect(
                    Vec2::new((id % 20) as f64 * 5.0, (id / 20) as f64 * 5.0),
                    Vec2::new((id % 20) as f64 * 5.0 + 3.0, (id / 20) as f64 * 5.0 + 3.0),
                ),
                StitchSpec::Fill(FillParams::default()),
                id as u32,
            )
        })
        .collect();
    let doc = doc_of(objects);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let start = Instant::now();
    let _ = check::check(&doc, &output, &mut cache);
    let shapes = start.elapsed();
    let points = vec![
        BlockPoint {
            pos: Vec2::ZERO,
            kind: BlockKind::Stitch
        };
        2_000_000
    ];
    let doc = doc_of(vec![Object {
        id: ObjectId(0),
        name: String::new(),
        thread: None,
        body: ObjectBody::StitchBlock {
            points,
            color_change_at: None,
        },
    }]);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let start = Instant::now();
    let _ = check::check(&doc, &output, &mut cache);
    let imported = start.elapsed();
    eprintln!("check: shapes={shapes:?}, imported={imported:?}");
    assert!(shapes < Duration::from_secs(10) && imported < Duration::from_secs(10));
}

#[test]
fn fix_all_keeps_multiple_knockouts_for_the_same_fill() {
    let fill = |id, x| {
        object(
            id,
            Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
            StitchSpec::Fill(FillParams::default()),
            id as u32 + 1,
        )
    };
    let doc = doc_of(vec![fill(0, 0.0), fill(1, 2.0), fill(2, 4.0)]);
    let found = issues(&doc);
    let command = check::fix_all(&doc, &found).unwrap();
    let mut fixed = doc.clone();
    command.apply(&mut fixed).unwrap();
    assert!(of_rule(&fixed, Rule::Layers).is_empty());
}

#[test]
fn fix_all_covers_every_rule() {
    use ricuci_doc::TransformOp;
    let mut objects = Vec::new();
    let fixtures = [
        (Rule::Layers, Vec2::new(-20.0, -20.0)),
        (Rule::WideSatin, Vec2::new(0.0, -30.0)),
        (Rule::JumpWithoutTrim, Vec2::new(-10.0, 15.0)),
        (Rule::ColorChanges, Vec2::new(0.0, 25.0)),
        (Rule::OutsideHoop, Vec2::ZERO),
        (Rule::SeparateTwins, Vec2::new(-10.0, 35.0)),
        (Rule::NotStitched, Vec2::new(0.0, -10.0)),
    ];
    for (rule, shift) in fixtures {
        let (mut part, _) = case(rule);
        let ids = part.objects.iter().map(|o| o.id).collect();
        Command::Transform {
            ids,
            op: TransformOp::Translate(shift),
        }
        .apply(&mut part)
        .unwrap();
        for mut object in part.objects {
            object.id = ObjectId(objects.len() as u64);
            objects.push(object);
        }
    }
    let doc = doc_of(objects);
    let found = issues(&doc);
    // `Unfinished` needs a smaller budget: its own test.
    for (rule, _) in fixtures {
        assert!(
            found.iter().any(|issue| issue.rule() == rule),
            "missing {rule:?}"
        );
    }
    let mut fixed = doc.clone();
    check::fix_all(&doc, &found)
        .unwrap()
        .apply(&mut fixed)
        .unwrap();
    assert!(issues(&fixed).iter().all(|issue| issue.fix.is_none()));
}

/// N8: the trims of a block that would pass `MAX_BLOCK_POINTS` are no
/// correction, with the reason.
#[test]
fn jump_fix_within_the_records_of_a_document() {
    use ricuci_doc::{BlockKind, BlockPoint, MAX_BLOCK_POINTS};
    let block = |count: usize| {
        let mut points = vec![
            BlockPoint {
                pos: Vec2::new(20.0, 0.0),
                kind: BlockKind::Stitch,
            };
            count
        ];
        points[0].pos = Vec2::ZERO;
        points[1].kind = BlockKind::Jump;
        doc_of(vec![Object {
            id: ObjectId(0),
            name: String::new(),
            thread: Some(Thread::rgb(1)),
            body: ObjectBody::StitchBlock {
                points,
                color_change_at: None,
            },
        }])
    };
    // One run of jumps: one trim more.
    let fits = of_rule(&block(MAX_BLOCK_POINTS - 1), Rule::JumpWithoutTrim);
    assert!(fits[0].fix.is_some() && fits[0].no_fix.is_none());
    let full = of_rule(&block(MAX_BLOCK_POINTS), Rule::JumpWithoutTrim);
    assert_eq!(full[0].fix, None);
    assert_eq!(full[0].no_fix, Some(NoFix::TooManyPoints));
}
