// SPDX-License-Identifier: AGPL-3.0-or-later
//! Security limits for native documents and stitch generation.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::native::SaveMeta;
use ricuci_doc::{
    Document, MachineDesign, Node, NodeKind, Object, ObjectBody, ObjectId, RunningParams, Shape,
    StitchCache, StitchSpec, Thread, Vec2,
};
use ricuci_doc::{MAX_DOCUMENT_STITCHES, MAX_NEXT_ID};
use ricuci_doc::{native, validate};
use ricuci_stitch::StitchError;

fn meta() -> SaveMeta {
    SaveMeta {
        saved_at: String::new(),
        app: String::new(),
    }
}

#[test]
fn invalid_ids_nodes_and_save_are_rejected() {
    let mut doc = Document::new();
    doc.next_id = u64::MAX;
    assert!(validate::document(&doc).is_err());
    assert!(native::save(&doc, &meta()).is_err());
    assert!(doc.new_ids(2).is_empty());
    doc.next_id = MAX_NEXT_ID - 1;
    assert_eq!(doc.new_ids(2), vec![ObjectId(MAX_NEXT_ID - 1)]);
    let shape = Shape {
        nodes: vec![Node::new(Vec2::ZERO, NodeKind::Corner); 5001],
        closed: false,
    };
    assert!(validate::shape(&shape).is_err());
}

#[test]
fn oversized_import_text_and_hoop_roundtrip() {
    let mut design = MachineDesign::default();
    let mut thread = Thread::rgb(0x123456);
    thread.description = Some("è".repeat(1500));
    design.threads.push(thread);
    design.records.push(ricuci_doc::Record::new(
        0.0,
        0.0,
        ricuci_doc::machine::Command::Stitch,
    ));
    design.hoop = Some(ricuci_doc::machine::Hoop {
        width: 65535,
        height: 65535,
        name: None,
    });
    let doc = Document::from_machine(&design, |_| "x".into()).unwrap();
    assert!(validate::document(&doc).is_ok());
    assert!(!doc.hoop.declared);
    assert_eq!(
        native::load(&native::save(&doc, &meta()).unwrap()).unwrap(),
        doc
    );
}

#[test]
fn document_budget_stops_generating_objects() {
    let shape = Shape {
        nodes: (0..5)
            .map(|i| {
                Node::new(
                    Vec2::new(if i % 2 == 0 { -2000.0 } else { 2000.0 }, 0.0),
                    NodeKind::Corner,
                )
            })
            .collect(),
        closed: false,
    };
    let mut doc = Document::new();
    doc.objects = (0..6)
        .map(|i| Object {
            id: ObjectId(i),
            name: String::new(),
            thread: None,
            body: ObjectBody::Shape {
                shape: shape.clone(),
                stitch: StitchSpec::Running(RunningParams {
                    pitch: 0.1,
                    passes: 3,
                    ..RunningParams::default()
                }),
                contours: Vec::new(),
                knockouts: Vec::new(),
            },
        })
        .collect();
    doc.next_id = 6;
    let out = doc.to_machine(&mut StitchCache::new());
    assert!(out.design.records.len() > MAX_DOCUMENT_STITCHES);
    assert!(out.design.records.len() <= MAX_DOCUMENT_STITCHES + 1_000_001);
    assert_eq!(out.skipped.len(), 1);
    assert_eq!(out.skipped[0].error, StitchError::TooLarge);
}
