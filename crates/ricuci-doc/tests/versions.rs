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

#[test]
fn snapshots_reject_invalid_headers_and_lengths() {
    use ricuci_doc::versions::{MAX_RESTORED_BYTES, VersionError};
    let snap = snapshot(b"hello world");
    for n in 0..snap.len() {
        assert!(restore(&snap[..n]).is_err());
    }
    let mut damaged = snap.clone();
    damaged[0] ^= 1;
    assert_eq!(restore(&damaged), Err(VersionError::Corrupt));
    let mut huge = snap.clone();
    huge[4..12].copy_from_slice(&((MAX_RESTORED_BYTES as u64) + 1).to_le_bytes());
    assert_eq!(restore(&huge), Err(VersionError::TooLarge));
    let mut wrong = snap;
    wrong[4..12].copy_from_slice(&3u64.to_le_bytes());
    assert!(restore(&wrong).is_err());
}

#[test]
fn diff_reports_order_geometry_stitch_and_machine_counts() {
    use ricuci_doc::machine::{Command as MachineCommand, MachineDesign, Record};
    let old = first_version();
    let mut new = old.clone();
    new.objects[0].name = "Nuovo".into();
    if let ObjectBody::Shape { shape, stitch, .. } = &mut new.objects[0].body {
        shape.nodes[0].pos.x += 1.0;
        *stitch = StitchSpec::Running(Default::default());
    }
    new.objects.swap(0, 1);
    new.hoop.width_mm += 10.0;
    let a = MachineDesign::default();
    let b = MachineDesign {
        records: vec![
            Record::new(0.0, 0.0, MachineCommand::Stitch),
            Record::new(0.0, 0.0, MachineCommand::ColorChange),
            Record::new(0.0, 0.0, MachineCommand::Trim),
        ],
        ..Default::default()
    };
    let changes = diff(&old, &new, Some(&a), Some(&b));
    assert!(changes.contains(&Change::Renamed {
        id: ObjectId(1),
        from: old.objects[0].name.clone(),
        to: "Nuovo".into()
    }));
    assert!(changes.contains(&Change::Geometry {
        id: ObjectId(1),
        name: "Nuovo".into()
    }));
    assert!(changes.contains(&Change::Stitch {
        id: ObjectId(1),
        name: "Nuovo".into()
    }));
    assert!(changes.contains(&Change::Order));
    assert!(changes.contains(&Change::Hoop {
        from: (100.0, 100.0),
        to: (110.0, 100.0)
    }));
    assert!(changes.contains(&Change::Stitches { from: 0, to: 1 }));
    assert!(changes.contains(&Change::ColorChanges { from: 0, to: 1 }));
    assert!(changes.contains(&Change::Trims { from: 0, to: 1 }));
    assert_eq!(
        ricuci_doc::versions::summary(&new, Some(&b)),
        Summary {
            objects: 2,
            stitches: 1,
            colors: 2
        }
    );
}

#[test]
fn retention_limits_and_named_versions() {
    use ricuci_doc::versions::MAX_VERSION_BYTES;
    let versions: Vec<_> = (0..205)
        .map(|i| VersionMeta {
            seq: i,
            time: i as i64,
            name: (i == 0).then(|| "x".repeat(500)),
            auto: true,
            summary: Summary::default(),
            bytes: MAX_VERSION_BYTES / 100,
        })
        .collect();
    let kept = retain(&versions, 205);
    assert!(kept[0]);
    assert_eq!(kept.iter().filter(|x| **x).count(), 100);
    assert!(!kept[1]);
    assert!(kept[204]);
}

#[test]
fn retention_uses_utc_day_and_week_buckets() {
    use ricuci_doc::versions::{DAILY_UNTIL_SECS, WEEK_SECS};
    let now = 100 * WEEK_SECS;
    let day = 24 * 3600;
    let times = [
        now - day,
        now - day - 1,
        now - 2 * day,
        now - DAILY_UNTIL_SECS,
        now - DAILY_UNTIL_SECS - 1,
        now - 42 * day,
        now - 42 * day - 1,
    ];
    let list: Vec<_> = times
        .iter()
        .enumerate()
        .map(|(i, &time)| VersionMeta {
            seq: i as u64,
            time,
            name: None,
            auto: true,
            summary: Summary::default(),
            bytes: 1,
        })
        .collect();
    let kept = retain(&list, now);
    assert!(kept[0]);
    assert!(kept[1]);
    assert!(!kept[2]);
    assert!(kept[3]);
    assert!(!kept[4]);
    assert!(kept[5]);
    assert!(kept[6]);
}

#[test]
fn measure_snapshot_and_retention() {
    use std::time::Instant;
    let mut doc = Document::new();
    use ricuci_doc::{BlockKind, BlockPoint};
    doc.objects.push(Object {
        id: ObjectId(1),
        name: "Points".into(),
        thread: None,
        body: ObjectBody::StitchBlock {
            points: vec![
                BlockPoint {
                    pos: Vec2::new(1.0, 2.0),
                    kind: BlockKind::Stitch
                };
                750_000
            ],
            color_change_at: None,
        },
    });
    doc.next_id = 2;
    let ric = native::save(&doc, &meta()).unwrap();
    let start = Instant::now();
    let compressed = snapshot(&ric);
    let compression_time = start.elapsed();
    let versions: Vec<_> = (0..10_000)
        .map(|i| VersionMeta {
            seq: i,
            time: i as i64 * 3600,
            name: None,
            auto: true,
            summary: Summary::default(),
            bytes: 100,
        })
        .collect();
    let start = Instant::now();
    let result = retain(&versions, 10_000 * 3600);
    let retention_time = start.elapsed();
    assert_eq!(restore(&compressed).unwrap(), ric);
    assert_eq!(result.len(), versions.len());
    eprintln!(
        "snapshot: {} bytes -> {} bytes in {:?}; retain: {:?}",
        ric.len(),
        compressed.len(),
        compression_time,
        retention_time
    );
}
