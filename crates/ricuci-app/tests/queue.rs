// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the production queue archive (ADR 0023, point 8, slice Q): the
//! desktop folder saves and reads orders and jobs; the frozen copy does not
//! change when the document changes; entries out of the limits are dropped; a
//! huge or broken archive is put aside without a panic; a broken copy is
//! `MissingCopy`; removing an order removes its jobs and copies.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use ricuci_app::queue::{Job, MAX_QUEUE_BYTES, MAX_TEXT_BYTES, Order, QueueError, QueueStore};
use ricuci_doc::{
    Command, Document, FillParams, History, Object, ObjectBody, Shape, StitchSpec, Thread, Vec2,
};

fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-queue-{}-{}", std::process::id(), tag));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn design() -> Document {
    let mut doc = Document::new();
    let ids = doc.new_ids(1);
    let objects = vec![Object {
        id: ids[0],
        name: "Toppa".into(),
        thread: Some(Thread::rgb(0x00D8_738D)),
        body: ObjectBody::Shape {
            shape: Shape::rect(Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0)),
            stitch: StitchSpec::Fill(FillParams::default()),
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    }];
    History::new()
        .execute(&mut doc, Command::AddObjects { index: 0, objects })
        .unwrap();
    doc
}

fn open(folder: &Path) -> QueueStore {
    let mut store = QueueStore::in_folder(folder);
    store.ensure_loaded();
    store
}

#[test]
fn orders_and_jobs_survive_a_new_store() {
    let dir = temp_folder("roundtrip");
    let mut store = open(&dir);
    let order = store
        .add_order("Pro Loco", Some("2026-12-24"), 0x2F_55_D4)
        .unwrap();
    let job = store
        .add_job(order, "Toppa Ciociaria", &design(), 30)
        .unwrap();
    assert!(dir.join("queue.json").is_file());
    assert!(dir.join(format!("{job}.ric")).is_file());
    assert_eq!(store.jobs()[0].pieces, 30);
    assert!(store.jobs()[0].summary.stitches > 0);
    assert!(store.jobs()[0].summary.piece_s > 0.0);

    let again = open(&dir);
    assert_eq!(again.orders(), store.orders());
    assert_eq!(again.jobs(), store.jobs());
    assert_eq!(
        again.orders(),
        &[Order {
            id: order,
            client: "Pro Loco".into(),
            due: Some("2026-12-24".into()),
            color: 0x2F_55_D4,
        }]
    );
    assert_eq!(again.design(job).unwrap(), design());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_frozen_copy_does_not_follow_the_document() {
    let dir = temp_folder("frozen");
    let mut store = open(&dir);
    let order = store.add_order("Bar", None, 0x1F_8A_5B).unwrap();
    let mut doc = design();
    let job = store.add_job(order, "Stemma", &doc, 2).unwrap();
    let before = store.design(job).unwrap();
    doc.objects[0].name = "Cambiato".into();
    assert_ne!(doc, before);
    assert_eq!(store.design(job).unwrap(), before);
    let again = open(&dir);
    assert_eq!(again.design(job).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn edits_save_and_read_back_in_order() {
    let dir = temp_folder("edits");
    let mut store = open(&dir);
    let order = store
        .add_order("Pro Loco", Some("2026-12-24"), 0x2F_55_D4)
        .unwrap();
    let first = store.add_job(order, "Primo", &design(), 5).unwrap();
    let second = store.add_job(order, "Secondo", &design(), 7).unwrap();
    store.set_job_pieces(first, 9).unwrap();
    store.set_job_done(first, 4).unwrap();
    store.set_job_machine(first, Some(2)).unwrap();
    store.set_job_notes(first, "Nota\nsu due righe").unwrap();
    store.move_job(second, -1).unwrap();
    store
        .update_order(order, "Pro Loco", Some("2026-12-25"), 0xE2_70_2F)
        .unwrap();

    let again = open(&dir);
    let jobs: &[Job] = again.jobs();
    assert_eq!(jobs[0].id, second);
    assert_eq!(jobs[1].id, first);
    let edited = &jobs[1];
    assert_eq!(edited.pieces, 9);
    assert_eq!(edited.done, 4);
    assert_eq!(edited.machine, Some(2));
    assert_eq!(edited.notes, "Nota\nsu due righe");
    assert_eq!(again.orders()[0].due.as_deref(), Some("2026-12-25"));
    assert_eq!(again.orders()[0].color, 0xE2_70_2F);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn entries_out_of_the_limits_are_dropped() {
    let dir = temp_folder("limits");
    let huge = "x".repeat(MAX_TEXT_BYTES + 10);
    let archive = format!(
        r#"{{
          "next_order": 3,
          "next_job": 3,
          "orders": [
            {{"id":1,"client":"Pro Loco","due":"2026-12-24","color":3098068}},
            {{"id":1,"client":"Duplicato","color":0}},
            {{"id":2,"client":"","color":0}},
            {{"id":3,"client":"{huge}","color":0}},
            {{"id":4,"client":"Data rotta","due":"2026-02-30","color":0}},
            {{"id":5,"client":"Colore","color":4294967295}}
          ],
          "jobs": [
            {{"id":1,"order":1,"design":"Buono","pieces":2,"done":1,
              "summary":{{"size_mm":[80.0,60.0],"stitches":120,"threads":[{{"rgb":1479155}}],"piece_s":12.5}}}},
            {{"id":2,"order":99,"design":"Ordine assente","pieces":1,"done":0,
              "summary":{{"size_mm":[10.0,10.0],"stitches":1,"threads":[],"piece_s":1.0}}}},
            {{"id":3,"order":1,"design":"Fuori misura","pieces":1,"done":0,
              "summary":{{"size_mm":[999999.0,10.0],"stitches":1,"threads":[],"piece_s":1.0}}}},
            {{"id":4,"order":1,"design":"Fatti oltre i pezzi","pieces":1,"done":2,
              "summary":{{"size_mm":[10.0,10.0],"stitches":1,"threads":[],"piece_s":1.0}}}},
            {{"id":5,"order":1,"design":"Tempo negativo","pieces":1,"done":0,
              "summary":{{"size_mm":[10.0,10.0],"stitches":1,"threads":[],"piece_s":-1.0}}}},
            {{"id":6,"order":1,"design":"Filo oltre","pieces":1,"done":0,
              "summary":{{"size_mm":[10.0,10.0],"stitches":1,"threads":[{{"rgb":4294967295}}],"piece_s":1.0}}}}
          ]
        }}"#
    );
    std::fs::write(dir.join("queue.json"), archive).unwrap();
    let mut store = open(&dir);
    assert_eq!(store.orders().len(), 1);
    assert_eq!(store.orders()[0].client, "Pro Loco");
    assert_eq!(store.jobs().len(), 1);
    assert_eq!(store.jobs()[0].design, "Buono");
    assert_eq!(store.jobs()[0].done, 1);
    // The next id comes from the archive, past the valid ids read.
    let next = store.add_order("Nuovo", None, 0).unwrap();
    assert_eq!(next, 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn broken_and_huge_archives_are_put_aside() {
    let dir = temp_folder("broken");
    std::fs::write(dir.join("queue.json"), b"{non json").unwrap();
    let store = open(&dir);
    assert!(store.orders().is_empty());
    assert!(store.jobs().is_empty());
    assert!(dir.join("queue.json.bad").is_file());
    assert!(!dir.join("queue.json").exists());

    // A huge file is refused before reading and put aside as well.
    let huge = vec![b' '; MAX_QUEUE_BYTES + 7];
    std::fs::write(dir.join("queue.json"), &huge).unwrap();
    let mut store = open(&dir);
    assert!(store.orders().is_empty());
    assert!(store.jobs().is_empty());
    assert_eq!(
        std::fs::metadata(dir.join("queue.json.bad")).unwrap().len(),
        huge.len() as u64
    );
    assert!(!dir.join("queue.json").exists());

    // The store saves a fresh archive again.
    store.add_order("Dopo", None, 0).unwrap();
    assert!(dir.join("queue.json").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_broken_or_missing_copy_is_missing() {
    let dir = temp_folder("copy");
    let mut store = open(&dir);
    let order = store.add_order("Pro Loco", None, 0x2F_55_D4).unwrap();
    let job = store.add_job(order, "Toppa", &design(), 1).unwrap();
    let copy = dir.join(format!("{job}.ric"));
    assert!(store.design(job).is_ok());

    std::fs::write(&copy, b"rotto").unwrap();
    assert_eq!(store.design(job), Err(QueueError::MissingCopy(job)));
    let again = open(&dir);
    assert_eq!(again.jobs().len(), 1);
    assert_eq!(again.design(job), Err(QueueError::MissingCopy(job)));

    std::fs::remove_file(&copy).unwrap();
    assert_eq!(store.design(job), Err(QueueError::MissingCopy(job)));
    assert!(!store.has_copy(job));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn removing_an_order_removes_its_jobs_and_copies() {
    let dir = temp_folder("remove-order");
    let mut store = open(&dir);
    let first = store.add_order("Primo", None, 0x2F_55_D4).unwrap();
    let second = store.add_order("Secondo", None, 0x1F_8A_5B).unwrap();
    let a = store.add_job(first, "A", &design(), 1).unwrap();
    let b = store.add_job(first, "B", &design(), 2).unwrap();
    let c = store.add_job(second, "C", &design(), 3).unwrap();
    assert!(dir.join(format!("{a}.ric")).is_file());
    assert!(dir.join(format!("{b}.ric")).is_file());

    store.remove_order(first).unwrap();
    assert_eq!(store.orders().len(), 1);
    assert_eq!(store.orders()[0].id, second);
    assert_eq!(store.jobs().len(), 1);
    assert_eq!(store.jobs()[0].id, c);
    assert!(!dir.join(format!("{a}.ric")).exists());
    assert!(!dir.join(format!("{b}.ric")).exists());
    assert!(dir.join(format!("{c}.ric")).is_file());

    let again = open(&dir);
    assert_eq!(again.orders().len(), 1);
    assert_eq!(again.jobs().len(), 1);
    assert_eq!(again.design(c).unwrap(), design());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_write_leaves_the_store_as_it_was() {
    let parent = temp_folder("write-failure");
    let file = parent.join("not-a-folder");
    std::fs::write(&file, b"x").unwrap();
    let mut store = QueueStore::in_folder(&file);
    store.ensure_loaded();
    assert!(store.orders().is_empty());
    assert_eq!(
        store.add_order("Pro Loco", None, 0).unwrap_err(),
        QueueError::Write
    );
    assert!(store.orders().is_empty());
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn a_session_store_keeps_copies_in_memory() {
    let mut store = QueueStore::session();
    let order = store.add_order("Pro Loco", None, 0x2F_55_D4).unwrap();
    let job = store.add_job(order, "Toppa", &design(), 1).unwrap();
    assert_eq!(store.design(job).unwrap(), design());
    assert!(store.has_copy(job));
    assert_eq!(store.remove_job(job), Ok(()));
    assert_eq!(store.design(job), Err(QueueError::Unknown(job)));
    assert_eq!(store.remove_order(order), Ok(()));
    assert_eq!(store.remove_order(order), Err(QueueError::Unknown(order)));
}
