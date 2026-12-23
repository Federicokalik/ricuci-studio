// SPDX-License-Identifier: AGPL-3.0-or-later

//! P9 DoD: the history restores an earlier version (ADR 0028).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::native::{self, SaveMeta};
use ricuci_doc::versions::{
    Change, KEEP_ALL_SECS, MAX_VERSIONS, Summary, VersionMeta, diff, restore, retain, snapshot,
};
use ricuci_doc::{
    Command, CommandKind, Document, FillParams, History, Node, NodeKind, Object, ObjectBody,
    ObjectId, Shape, StitchSpec, Thread, Vec2, document_id,
};

fn meta() -> SaveMeta {
    SaveMeta {
        saved_at: "2026-12-23T10:30:00Z".into(),
        app: "0.1.0".into(),
    }
}

fn square(id: u64, x: f64, rgb: u32) -> Object {
    Object {
        id: ObjectId(id),
        name: format!("Riempimento {id}"),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::Shape {
            shape: Shape {
                nodes: [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)]
                    .into_iter()
                    .map(|(px, py)| Node::new(Vec2::new(x + px, py), NodeKind::Corner))
                    .collect(),
                closed: true,
            },
            stitch: StitchSpec::Fill(FillParams::default()),
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    }
}

fn first_version() -> Document {
    let mut doc = Document::new();
    doc.id = Some(document_id([7; 16]));
    doc.objects = vec![square(1, 0.0, 0x00E5_482D), square(2, 30.0, 0x0012_1210)];
    doc.next_id = 3;
    doc
}

#[test]
#[ignore = "P9 V"]
fn a_snapshot_gives_back_the_same_bytes() {
    let ric = native::save(&first_version(), &meta()).unwrap();
    let snap = snapshot(&ric);
    assert!(!snap.is_empty());
    assert_eq!(restore(&snap).unwrap(), ric);
    assert_eq!(snapshot(&ric), snap, "deterministic");
    assert!(restore(b"not a snapshot").is_err());
    assert!(restore(&snap[..snap.len() / 2]).is_err());
}

#[test]
#[ignore = "P9 V"]
fn the_history_restores_an_earlier_version() {
    // Version 1 saved.
    let mut doc = first_version();
    let version_1 = snapshot(&native::save(&doc, &meta()).unwrap());
    // Edits after it.
    let mut history = History::new();
    history
        .execute(
            &mut doc,
            Command::SetThread {
                ids: vec![ObjectId(1)],
                thread: Thread::rgb(0x00D8_738D),
            },
        )
        .unwrap();
    history
        .execute(
            &mut doc,
            Command::RemoveObjects {
                ids: vec![ObjectId(2)],
            },
        )
        .unwrap();
    let edited = doc.clone();
    // Restore version 1: one step of Undo.
    let earlier = native::load(&restore(&version_1).unwrap()).unwrap();
    history
        .execute(
            &mut doc,
            Command::Restore {
                document: Box::new(earlier.clone()),
            },
        )
        .unwrap();
    assert_eq!(doc, first_version());
    assert_eq!(doc.id, first_version().id, "same document");
    assert_eq!(history.undo(&mut doc).unwrap(), Some(CommandKind::Restore));
    assert_eq!(doc, edited);
    assert_eq!(history.redo(&mut doc).unwrap(), Some(CommandKind::Restore));
    assert_eq!(doc, earlier);
}

#[test]
#[ignore = "P9 V"]
fn the_differences_name_the_objects() {
    let old = first_version();
    let mut new = old.clone();
    new.objects[0].thread = Some(Thread::rgb(0x00D8_738D));
    new.objects.remove(1);
    new.objects.push(square(3, 60.0, 0x0012_1210));
    let changes = diff(&old, &new, None, None);
    assert!(changes.contains(&Change::Color {
        id: ObjectId(1),
        name: "Riempimento 1".into(),
        from: Some(0x00E5_482D),
        to: Some(0x00D8_738D),
    }));
    assert!(changes.contains(&Change::Added {
        id: ObjectId(3),
        name: "Riempimento 3".into(),
    }));
    assert!(changes.contains(&Change::Removed {
        id: ObjectId(2),
        name: "Riempimento 2".into(),
    }));
    assert!(diff(&old, &old, None, None).is_empty());
}

#[test]
#[ignore = "P9 V"]
fn old_automatic_versions_thin_out_and_named_ones_stay() {
    let now = 400 * 24 * 3600;
    let version = |seq: u64, age: i64, named: bool| VersionMeta {
        seq,
        time: now - age,
        name: named.then(|| format!("Versione {seq}")),
        auto: !named,
        summary: Summary::default(),
        bytes: 1000,
    };
    // One automatic version an hour for 60 days, and a named one 59 days ago.
    let mut list: Vec<_> = (0..60 * 24)
        .map(|h| version(h, i64::try_from(h).unwrap() * 3600, false))
        .collect();
    list.push(version(10_000, 59 * 24 * 3600, true));
    let keep = retain(&list, now);
    assert_eq!(keep.len(), list.len());
    assert!(keep[list.len() - 1], "a named version stays");
    let kept: Vec<_> = list
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(v, _)| v)
        .collect();
    assert!(kept.len() <= MAX_VERSIONS);
    let last_day = kept.iter().filter(|v| now - v.time < KEEP_ALL_SECS).count();
    assert_eq!(last_day, 24, "every automatic version of the last 24 hours");
    assert_eq!(retain(&list, now), keep, "deterministic");
}
