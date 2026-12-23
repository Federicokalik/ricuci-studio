// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the production queue archive (ADR 0023, point 8, slice Q): the
//! desktop folder saves and reads orders and jobs; the frozen copy does not
//! change when the document changes; entries out of the limits are kept as
//! they are and written back; a huge or broken archive is put aside without a
//! panic; a broken or changed copy is `MissingCopy`; removing an order removes
//! its jobs and copies.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ricuci_app::queue::{
    Job, MAX_NAME_BYTES, MAX_QUEUE_BYTES, MAX_TEXT_BYTES, Order, QueueError, QueueStore,
};
use ricuci_doc::{
    BuiltinFont, Command, Document, FillParams, Font, FontLibrary, FontRef, History, Object,
    ObjectBody, Placement, SatinFillParams, Shape, StitchSpec, TextLayout, TextObject, TextSpec,
    TextStitch, Thread, Vec2,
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
        .add_job(order, "Toppa Ciociaria", &design(), &FontLibrary::new(), 30)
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
    let job = store
        .add_job(order, "Stemma", &doc, &FontLibrary::new(), 2)
        .unwrap();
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
    let first = store
        .add_job(order, "Primo", &design(), &FontLibrary::new(), 5)
        .unwrap();
    let second = store
        .add_job(order, "Secondo", &design(), &FontLibrary::new(), 7)
        .unwrap();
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
fn entries_out_of_the_limits_are_kept_as_they_are() {
    let dir = temp_folder("limits");
    let huge = "x".repeat(MAX_NAME_BYTES + 1);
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
    // The next id comes after every id of the archive, the kept ones too.
    let next = store.add_order("Nuovo", None, 0).unwrap();
    assert_eq!(next, 6);
    // The entries that were not read are written back as they were.
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("queue.json")).unwrap()).unwrap();
    let orders = saved["orders"].as_array().unwrap();
    let jobs = saved["jobs"].as_array().unwrap();
    assert_eq!(orders.len(), 2 + 5, "{orders:?}");
    assert_eq!(jobs.len(), 1 + 5, "{jobs:?}");
    assert!(
        orders
            .iter()
            .any(|o| o["client"] == "Data rotta" && o["due"] == "2026-02-30")
    );
    assert!(
        jobs.iter()
            .any(|j| j["design"] == "Ordine assente" && j["order"] == 99)
    );
    let again = open(&dir);
    assert_eq!(again.orders().len(), 2);
    assert_eq!(again.jobs().len(), 1);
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

    // A huge file is put aside as well, next to the first one.
    let huge = vec![b' '; MAX_QUEUE_BYTES + 7];
    std::fs::write(dir.join("queue.json"), &huge).unwrap();
    let mut store = open(&dir);
    assert!(store.orders().is_empty());
    assert!(store.jobs().is_empty());
    assert_eq!(
        std::fs::read(dir.join("queue.json.bad")).unwrap(),
        b"{non json"
    );
    assert_eq!(
        std::fs::metadata(dir.join("queue.json.bad.1"))
            .unwrap()
            .len(),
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
    let job = store
        .add_job(order, "Toppa", &design(), &FontLibrary::new(), 1)
        .unwrap();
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
    let a = store
        .add_job(first, "A", &design(), &FontLibrary::new(), 1)
        .unwrap();
    let b = store
        .add_job(first, "B", &design(), &FontLibrary::new(), 2)
        .unwrap();
    let c = store
        .add_job(second, "C", &design(), &FontLibrary::new(), 3)
        .unwrap();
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
    let job = store
        .add_job(order, "Toppa", &design(), &FontLibrary::new(), 1)
        .unwrap();
    assert_eq!(store.design(job).unwrap(), design());
    assert!(store.has_copy(job));
    assert_eq!(store.remove_job(job), Ok(()));
    assert_eq!(store.design(job), Err(QueueError::Unknown(job)));
    assert_eq!(store.remove_order(order), Ok(()));
    assert_eq!(store.remove_order(order), Err(QueueError::Unknown(order)));
}

#[test]
fn a_changed_copy_is_missing() {
    let dir = temp_folder("changed-copy");
    let mut store = open(&dir);
    let fonts = FontLibrary::new();
    let order = store.add_order("Pro Loco", None, 0).unwrap();
    let a = store.add_job(order, "A", &design(), &fonts, 1).unwrap();
    let mut other = design();
    other.objects[0].name = "Altro".into();
    let b = store.add_job(order, "B", &other, &fonts, 1).unwrap();
    assert_eq!(store.jobs()[0].copy_sha256.as_ref().unwrap().len(), 64);

    // A valid `.ric`, but of another job.
    std::fs::copy(dir.join(format!("{b}.ric")), dir.join(format!("{a}.ric"))).unwrap();
    assert_eq!(store.design(a), Err(QueueError::MissingCopy(a)));
    assert_eq!(store.design(b).unwrap(), other);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_job_without_a_valid_hash_has_no_copy() {
    let dir = temp_folder("no-hash");
    let mut store = open(&dir);
    let order = store.add_order("Pro Loco", None, 0).unwrap();
    let job = store
        .add_job(order, "A", &design(), &FontLibrary::new(), 1)
        .unwrap();
    let path = dir.join("queue.json");
    let hash = store.jobs()[0].copy_sha256.clone().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for changed in [
        text.replace(&format!(r#""copy_sha256":"{hash}","#), ""),
        text.replace(&hash, "../../altro"),
        text.replace(&format!(r#""{hash}""#), "7"),
    ] {
        assert_ne!(changed, text);
        std::fs::write(&path, changed).unwrap();
        let again = open(&dir);
        assert_eq!(again.jobs().len(), 1, "the job stays in the list");
        assert_eq!(again.jobs()[0].copy_sha256, None);
        assert!(!again.has_copy(job));
        assert!(again.jobs_with_copy().is_empty());
        assert_eq!(again.design(job), Err(QueueError::MissingCopy(job)));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_windows_never_lose_a_job_or_a_copy() {
    let dir = temp_folder("two");
    let fonts = FontLibrary::new();
    let mut first = open(&dir);
    let mut second = open(&dir);
    let order = first.add_order("Pro Loco", None, 0).unwrap();
    // The archive appeared after the second window read the folder.
    assert_eq!(second.add_order("Bar", None, 0), Err(QueueError::Changed));
    assert_eq!(second.orders(), first.orders(), "read again");

    let a = first.add_job(order, "A", &design(), &fonts, 1).unwrap();
    let bytes = std::fs::read(dir.join(format!("{a}.ric"))).unwrap();
    let mut other = design();
    other.objects[0].name = "Altro".into();
    assert_eq!(
        second.add_job(order, "B", &other, &fonts, 1),
        Err(QueueError::Changed)
    );
    assert_eq!(second.jobs().len(), 1);
    let b = second.add_job(order, "B", &other, &fonts, 1).unwrap();
    assert_ne!(a, b);
    assert_eq!(std::fs::read(dir.join(format!("{a}.ric"))).unwrap(), bytes);

    // The first one is behind now: it cannot remove or edit over the second.
    assert_eq!(first.set_job_done(a, 1), Err(QueueError::Changed));
    first.set_job_done(a, 1).unwrap();
    let last = open(&dir);
    assert_eq!(last.jobs().len(), 2);
    assert_eq!(last.jobs()[0].done, 1);
    assert_eq!(last.design(a).unwrap(), design());
    assert_eq!(last.design(b).unwrap(), other);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn windows_that_write_together_keep_every_job() {
    const WINDOWS: usize = 4;
    const JOBS: usize = 6;
    let dir = temp_folder("race");
    let order = open(&dir).add_order("Pro Loco", None, 0).unwrap();
    std::thread::scope(|scope| {
        for window in 0..WINDOWS {
            let dir = &dir;
            scope.spawn(move || {
                let mut store = open(dir);
                let fonts = FontLibrary::new();
                for n in 0..JOBS {
                    let mut doc = design();
                    let name = format!("{window}-{n}");
                    doc.objects[0].name = name.clone();
                    // The loser of a race reads the archive and repeats.
                    while let Err(error) = store.add_job(order, &name, &doc, &fonts, 1) {
                        assert!(
                            matches!(error, QueueError::Changed | QueueError::Write),
                            "{error:?}"
                        );
                    }
                }
            });
        }
    });
    let last = open(&dir);
    assert_eq!(last.jobs().len(), WINDOWS * JOBS);
    for job in last.jobs() {
        assert_eq!(last.design(job.id).unwrap().objects[0].name, job.design);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_copy_takes_the_next_free_id() {
    let dir = temp_folder("taken");
    let mut store = open(&dir);
    let order = store.add_order("Pro Loco", None, 0).unwrap();
    std::fs::write(dir.join("1.ric"), b"di un altro").unwrap();
    std::fs::write(dir.join("2.ric"), b"di un altro ancora").unwrap();
    let job = store
        .add_job(order, "A", &design(), &FontLibrary::new(), 1)
        .unwrap();
    assert_eq!(job, 3);
    assert_eq!(std::fs::read(dir.join("1.ric")).unwrap(), b"di un altro");
    let again = open(&dir);
    assert_eq!(again.jobs(), store.jobs());
    assert_eq!(again.design(job).unwrap(), design());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_put_aside_archive_leaves_its_copies_alone() {
    let dir = temp_folder("aside-copies");
    let mut store = open(&dir);
    let fonts = FontLibrary::new();
    let order = store.add_order("Pro Loco", None, 0).unwrap();
    for name in ["A", "B", "C"] {
        store.add_job(order, name, &design(), &fonts, 1).unwrap();
    }
    std::fs::write(dir.join("queue.json"), b"{rotto").unwrap();
    std::fs::write(dir.join("007.ric"), b"non nostro").unwrap();
    let mut store = open(&dir);
    assert!(store.jobs().is_empty());
    let order = store.add_order("Dopo", None, 0).unwrap();
    let job = store.add_job(order, "D", &design(), &fonts, 1).unwrap();
    assert_eq!(job, 4, "past the copies of the old archive");
    for id in 1..=4 {
        assert!(dir.join(format!("{id}.ric")).is_file());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ten_broken_archives_are_kept_and_then_the_oldest_goes() {
    let dir = temp_folder("ten");
    let name = |n: u32| match n {
        0 => dir.join("queue.json.bad"),
        n => dir.join(format!("queue.json.bad.{n}")),
    };
    for n in 0..10 {
        std::fs::write(dir.join("queue.json"), format!("{{{n}")).unwrap();
        open(&dir);
        assert_eq!(std::fs::read_to_string(name(n)).unwrap(), format!("{{{n}"));
    }
    let hour = std::time::Duration::from_secs(3600);
    let old = std::fs::File::options().write(true).open(name(4)).unwrap();
    old.set_modified(std::time::SystemTime::now() - hour)
        .unwrap();
    drop(old);
    std::fs::write(dir.join("queue.json"), "{ultimo").unwrap();
    open(&dir);
    for n in 0..10 {
        let expected = if n == 4 {
            "{ultimo".to_owned()
        } else {
            format!("{{{n}")
        };
        assert_eq!(std::fs::read_to_string(name(n)).unwrap(), expected);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_archive_the_disk_does_not_read_is_left_alone() {
    let dir = temp_folder("io-error");
    // A folder in its place opens or reads with an error on every system.
    std::fs::create_dir(dir.join("queue.json")).unwrap();
    let mut store = open(&dir);
    assert!(store.is_unreadable());
    assert_eq!(
        store.add_order("Pro Loco", None, 0),
        Err(QueueError::Unreadable)
    );
    assert!(dir.join("queue.json").is_dir());
    assert!(!dir.join("queue.json.bad").exists());

    std::fs::remove_dir(dir.join("queue.json")).unwrap();
    store.retry();
    assert!(!store.is_unreadable());
    store.add_order("Pro Loco", None, 0).unwrap();
    assert_eq!(open(&dir).orders().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_archive_that_stops_reading_keeps_the_store_from_writing() {
    let dir = temp_folder("io-later");
    let mut store = open(&dir);
    store.add_order("Pro Loco", None, 0).unwrap();
    let saved = std::fs::read(dir.join("queue.json")).unwrap();
    std::fs::remove_file(dir.join("queue.json")).unwrap();
    std::fs::create_dir(dir.join("queue.json")).unwrap();
    assert_eq!(store.add_order("Bar", None, 0), Err(QueueError::Unreadable));
    std::fs::remove_dir(dir.join("queue.json")).unwrap();
    std::fs::write(dir.join("queue.json"), saved).unwrap();
    store.retry();
    assert_eq!(store.orders()[0].client, "Pro Loco");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn names_have_their_own_limit_and_notes_the_long_one() {
    let mut store = QueueStore::session();
    let fonts = FontLibrary::new();
    let longest = "x".repeat(MAX_NAME_BYTES);
    let over = "x".repeat(MAX_NAME_BYTES + 1);
    assert_eq!(
        store.add_order(&over, None, 0),
        Err(QueueError::Invalid("client"))
    );
    let order = store.add_order(&longest, None, 0).unwrap();
    assert_eq!(
        store.add_job(order, &over, &design(), &fonts, 1),
        Err(QueueError::Invalid("design"))
    );
    let job = store
        .add_job(order, &longest, &design(), &fonts, 1)
        .unwrap();
    store
        .set_job_notes(job, &"n".repeat(MAX_TEXT_BYTES))
        .unwrap();
}

#[test]
fn the_summary_counts_the_stitches_of_a_local_font() {
    // Bytes after the tables change the digest, not the letters.
    let mut bytes = BuiltinFont::Caveat.bytes().to_vec();
    bytes.extend_from_slice(b"coda");
    let font = Font::from_bytes(Arc::from(bytes)).unwrap();
    let mut doc = design();
    let id = doc.objects[0].id;
    let mut text = TextObject {
        spec: TextSpec {
            text: "Rita".into(),
            font: FontRef::Local {
                family: "Mio".into(),
                digest: font.digest(),
            },
            height_mm: 20.0,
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
    };
    let object = |text: &TextObject| Object {
        id,
        name: "Nome".into(),
        thread: Some(Thread::rgb(0)),
        body: ObjectBody::Text(text.clone()),
    };
    doc.objects[0] = object(&text);
    let mut fonts = FontLibrary::new();
    fonts.add(font);

    let mut store = QueueStore::session();
    let order = store.add_order("Pro Loco", None, 0).unwrap();
    store.add_job(order, "Nome", &doc, &fonts, 1).unwrap();
    text.spec.font = FontRef::Builtin(BuiltinFont::Caveat);
    doc.objects[0] = object(&text);
    store.add_job(order, "Uguale", &doc, &fonts, 1).unwrap();
    let count = |n: usize| store.jobs()[n].summary.stitches;
    assert!(count(0) > 0);
    assert_eq!(count(0), count(1));
}
