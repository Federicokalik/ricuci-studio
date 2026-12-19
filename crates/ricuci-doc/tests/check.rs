// SPDX-License-Identifier: AGPL-3.0-or-later

//! P6 DoD: every rule of the sewing check has a positive and a negative test
//! (ADR 0017, point 7).
//!
//! [`case`] has an exhaustive `match` on [`Rule`]: a new rule does not compile
//! until it has its two documents here. The coordinator wrote the cases of
//! `WideSatin`, `OutsideHoop` and `NotStitched` (W0); slice K writes the
//! others and removes the `#[ignore]` marks.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::check::{self, Issue, NoFix, Rule, Severity};
use ricuci_doc::{
    Command, Document, FillParams, HoopSize, Object, ObjectBody, ObjectId, RunningParams,
    SatinParams, Shape, StitchCache, StitchSpec, Thread, Vec2,
};

fn object(id: u64, shape: Shape, stitch: StitchSpec, rgb: u32) -> Object {
    Object {
        id: ObjectId(id),
        name: format!("o{id}"),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::shape(shape, stitch),
    }
}

fn doc_of(objects: Vec<Object>) -> Document {
    let mut doc = Document::new();
    doc.next_id = objects.iter().map(|o| o.id.0 + 1).max().unwrap_or(0);
    doc.objects = objects;
    doc
}

fn issues(doc: &Document) -> Vec<Issue> {
    let output = doc.to_machine(&mut StitchCache::new());
    check::check(doc, &output)
}

fn of_rule(doc: &Document, rule: Rule) -> Vec<Issue> {
    issues(doc)
        .into_iter()
        .filter(|i| i.rule() == rule)
        .collect()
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
        // Slice K of the P6: positive and negative documents.
        Rule::Layers | Rule::JumpWithoutTrim | Rule::ColorChanges | Rule::SeparateTwins => {
            panic!("slice K: case for {rule:?}")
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
#[ignore = "P6 K"]
fn layers() {
    assert_rule(Rule::Layers);
}

#[test]
#[ignore = "P6 K"]
fn jump_without_trim() {
    assert_rule(Rule::JumpWithoutTrim);
}

#[test]
#[ignore = "P6 K"]
fn color_changes() {
    assert_rule(Rule::ColorChanges);
}

#[test]
#[ignore = "P6 K"]
fn separate_twins() {
    assert_rule(Rule::SeparateTwins);
}

/// Every rule has its case: the list of tests above covers [`Rule::ALL`].
#[test]
fn every_rule_has_a_test() {
    assert_eq!(Rule::ALL.len(), 7);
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
