// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of «Converti in blocco» (P9, ADR 0027): files chosen and
//! removed, destinations, jobs on the interface thread, the report with its
//! five outcomes, writing into a folder and the «Sostituisci» window.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::files::PickedFile;
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::machines::{MachineProfile, MachineStore, OwnedHoop};
use ricuci_app::pages::Page;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_formats::{Command, Format, MachineDesign, Record, Thread, WriteOptions, write};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(80)
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.state_mut().machines = MachineStore::session(vec![
        machine(1, "Grande", 130.0, 180.0),
        machine(2, "Piccola", 100.0, 100.0),
    ]);
    harness.state_mut().open_page(Page::Convert);
    harness.run();
    harness
}

fn machine(id: u64, name: &str, width_mm: f64, height_mm: f64) -> MachineProfile {
    MachineProfile {
        id,
        name: name.into(),
        preset: "brother".into(),
        format: Format::Pes,
        hoops: vec![OwnedHoop {
            name: format!("{}x{}", width_mm as u32, height_mm as u32),
            width_mm,
            height_mm,
        }],
        stitches_per_minute: 700.0,
        destination: ricuci_app::machines::PreferredDestination::Usb,
    }
}

/// The outline of a `width` × `height` mm box in 2 mm stitches.
fn outline(width: i32, height: i32) -> MachineDesign {
    let (x, y) = (width * 5, height * 5);
    let corners = [(-x, -y), (x, -y), (x, y), (-x, y), (-x, -y)];
    let mut records = vec![Record::new(f64::from(-x), f64::from(-y), Command::Jump)];
    for side in corners.windows(2) {
        let ((ax, ay), (bx, by)) = (side[0], side[1]);
        let steps = ((bx - ax).abs() + (by - ay).abs()) / 20;
        for i in 1..=steps {
            records.push(Record::new(
                f64::from(ax + (bx - ax) * i / steps),
                f64::from(ay + (by - ay) * i / steps),
                Command::Stitch,
            ));
        }
    }
    MachineDesign {
        records,
        threads: vec![Thread::rgb(0x00E5_482D)],
        ..MachineDesign::default()
    }
}

fn embroidery(width: i32, height: i32) -> Vec<u8> {
    write(
        Format::Dst,
        &outline(width, height),
        &WriteOptions::default(),
    )
    .unwrap()
    .bytes
}

fn picked(name: &str, bytes: Vec<u8>) -> PickedFile {
    PickedFile {
        name: name.into(),
        bytes: Ok(bytes),
        path: None,
    }
}

fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-ui-convert-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn files_and_destinations_are_chosen() {
    let mut harness = harness();
    harness.get_by_label(tr("page.convert"));
    harness.get_by_label(tr("convert.choose_files"));
    harness.get_by_label(tr("convert.choose_folder_source"));
    harness.get_by_label(tr("convert.mode_machines"));
    harness.get_by_label(tr("convert.mode_formats"));
    harness.get_by_label("Grande");
    harness.get_by_label("Piccola");
    let owned = harness.get_by_label(tr("convert.opt_owned"));
    assert!(owned.accesskit_node().is_disabled(), "empty drawer: off");
    assert_eq!(
        owned.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );

    // With no files the start button is off.
    let start0 = tr_args("convert.start", &[("files", "0")]);
    assert!(harness.get_by_label(&start0).accesskit_node().is_disabled());

    // Files chosen by the dialog land in the page.
    harness.state_mut().picked_files = Some(vec![
        picked("Primo.dst", embroidery(60, 40)),
        picked("Secondo.dst", embroidery(60, 40)),
    ]);
    harness.run();
    harness.get_by_label("Primo.dst");
    harness.get_by_label("Secondo.dst");
    harness.get_by_label(&tr_args("convert.queue_count", &[("count", "2")]));

    // «Togli» on one row removes only that file.
    let remove = tr_args("convert.remove_named", &[("name", "Secondo.dst")]);
    harness.get_by_label(&remove).click();
    harness.run();
    assert!(harness.query_by_label("Secondo.dst").is_none());
    harness.get_by_label("Primo.dst");

    // A machine and a format can both be chosen; the start button wakes up.
    harness.get_by_label("Grande").click();
    harness.run();
    let start1 = tr_args("convert.start", &[("files", "1")]);
    assert!(!harness.get_by_label(&start1).accesskit_node().is_disabled());
    harness.get_by_label(tr("convert.mode_formats")).click();
    harness.run();
    harness.get_by_label("PES").click();
    harness.run();
    harness.get_by_label("VP3").click();
    harness.run();
    harness.get_by_label(tr("convert.formats_hint"));

    // «Togli tutti» empties the list.
    harness.get_by_label(tr("convert.remove_all")).click();
    harness.run();
    harness.get_by_label(tr("convert.no_files"));
    assert!(harness.query_by_label("Primo.dst").is_none());
}

#[test]
fn five_outcomes_report_write_and_replace() {
    let dir = temp_folder("main");
    let mut harness = harness();
    harness.state_mut().picked_files = Some(vec![
        picked("piccolo.dst", embroidery(60, 40)),
        picked("medio.dst", embroidery(110, 110)),
        picked("grande.dst", embroidery(140, 140)),
        picked("rotto.pes", b"non un ricamo".to_vec()),
        picked("enorme.dst", embroidery(300, 300)),
    ]);
    harness.run();

    // Two machines: Grande 130×180, Piccola 100×100.
    harness.get_by_label("Grande").click();
    harness.run();
    harness.get_by_label("Piccola").click();
    harness.run();

    // Jobs on the interface thread (the test runner is not started).
    assert!(!harness.state().jobs.is_started());
    let start = tr_args("convert.start", &[("files", "5")]);
    harness.get_by_label(&start).click();
    harness.run();

    // Five outcomes, one each.
    let filter = |label_key: &'static str, count: &str| {
        tr_args(
            "convert.filter_outcome",
            &[("label", tr(label_key)), ("count", count)],
        )
    };
    harness.get_by_label(&tr_args("convert.filter_all", &[("count", "5")]));
    harness.get_by_label(&filter("convert.outcome_done", "1"));
    harness.get_by_label(&filter("convert.outcome_changed", "1"));
    harness.get_by_label(&filter("convert.outcome_partly", "1"));
    harness.get_by_label(&filter("convert.outcome_unreadable", "1"));
    harness.get_by_label(&filter("convert.outcome_split", "1"));
    assert_eq!(
        harness
            .query_all_by_label(tr("convert.outcome_done"))
            .count(),
        1
    );
    assert_eq!(
        harness
            .query_all_by_label(tr("convert.outcome_changed"))
            .count(),
        1
    );
    assert_eq!(
        harness
            .query_all_by_label(tr("convert.outcome_partly"))
            .count(),
        1
    );
    assert_eq!(
        harness
            .query_all_by_label(tr("convert.outcome_unreadable"))
            .count(),
        1
    );
    assert_eq!(
        harness
            .query_all_by_label(tr("convert.outcome_split"))
            .count(),
        1
    );
    // The notes say what changed and why.
    assert!(
        harness
            .query_all_by_label_contains("ridotto al 90% per Piccola")
            .count()
            >= 1
    );
    assert!(
        harness
            .query_all_by_label_contains("ridotto al 92% per Grande")
            .count()
            >= 1
    );
    assert!(
        harness
            .query_all_by_label_contains("troppo grande per Piccola: da dividere")
            .count()
            >= 1
    );

    // A filter hides the other rows, and «Tutti» brings them back.
    harness
        .get_by_label(&filter("convert.outcome_unreadable", "1"))
        .click();
    harness.run();
    assert!(harness.query_by_label("piccolo.dst").is_none());
    harness.get_by_label("rotto.pes");
    harness
        .get_by_label(&tr_args("convert.filter_all", &[("count", "5")]))
        .click();
    harness.run();
    harness.get_by_label("piccolo.dst");

    // Write into the folder chosen by the dialog.
    harness.get_by_label(tr("convert.write_folder"));
    harness.state_mut().picked_folder = Some(dir.clone());
    harness.run();
    for name in [
        "piccolo_Grande.pes",
        "piccolo_Piccola.pes",
        "medio_Grande.pes",
        "medio_Piccola.pes",
        "grande_Grande.pes",
    ] {
        assert!(dir.join(name).is_file(), "{name} written");
    }
    assert!(!dir.join("grande_Piccola.pes").exists());
    let csv = std::fs::read_to_string(dir.join("rapporto.csv")).unwrap();
    assert!(csv.starts_with('\u{feff}'));
    assert_eq!(csv.lines().filter(|l| !l.trim().is_empty()).count(), 6);
    let messages = tr_args(
        "convert.written_in_many",
        &[("count", "5"), ("folder", &dir.display().to_string())],
    );
    assert!(harness.query_all_by_label(&messages).count() >= 1);

    // Run again and try to write into the same folder: the window asks.
    harness.get_by_label(tr("convert.start_again")).click();
    harness.run();
    harness.state_mut().picked_folder = Some(dir.clone());
    harness.run();
    harness.get_by_label(tr("convert.replace_title"));
    harness.get_by_label(tr("convert.replace"));
    harness.get_by_label(tr("convert.cancel")).click();
    harness.run();
    assert!(
        harness
            .query_by_label(tr("convert.replace_title"))
            .is_none()
    );
    // Nothing was replaced without permission: the files are still there.
    assert!(dir.join("piccolo_Grande.pes").is_file());

    // Choosing «Sostituisci» writes them again.
    harness.state_mut().picked_folder = Some(dir.clone());
    harness.run();
    harness.get_by_label(tr("convert.replace_title"));
    harness.get_by_label(tr("convert.replace")).click();
    harness.run();
    assert!(
        harness
            .query_by_label(tr("convert.replace_title"))
            .is_none()
    );
    assert_eq!(
        std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .count(),
        6
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancel_keeps_the_files_already_done() {
    let mut harness = harness();
    let ctx = harness.ctx.clone();
    harness.state_mut().jobs.start_without_worker(&ctx);
    harness.state_mut().picked_files = Some(
        (0..10)
            .map(|i| picked(&format!("file-{i}.dst"), embroidery(60, 40)))
            .collect(),
    );
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "10")]);
    harness.get_by_label(&start).click();
    // Frames until at least one file is done.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        harness.step();
        if harness
            .query_all_by_label(tr("convert.outcome_done"))
            .count()
            >= 1
        {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no file finished");
    }
    harness.get_by_label(tr("convert.cancel")).click();
    harness.step();
    harness.run();
    assert!(
        harness
            .query_all_by_label(tr("convert.outcome_done"))
            .count()
            >= 1,
        "the files already done stay in the report"
    );
    assert!(
        harness
            .query_all_by_label(tr("convert.status_cancelled"))
            .count()
            >= 1,
        "the files not done are marked"
    );
}

#[test]
fn a_hundred_files_keep_the_frames_short() {
    let release = !cfg!(debug_assertions);
    let mut harness = harness();
    let ctx = harness.ctx.clone();
    harness.state_mut().jobs.start(&ctx);
    harness.state_mut().picked_files = Some(
        (0..100)
            .map(|i| picked(&format!("file-{i}.dst"), embroidery(60, 40)))
            .collect(),
    );
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "100")]);
    harness.get_by_label(&start).click();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut worst_ms = 0.0_f64;
    let mut frames = 0_u32;
    let mut worst_frame = 0_u32;
    loop {
        frames += 1;
        let begin = std::time::Instant::now();
        harness.step();
        let elapsed = begin.elapsed().as_secs_f64() * 1_000.0;
        if elapsed > worst_ms {
            worst_ms = elapsed;
            worst_frame = frames;
        }
        if harness.query_by_label(tr("convert.start_again")).is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the hundred files do not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    println!("worst frame with 100 files: {worst_ms:.1} ms (frame {worst_frame} of {frames})");
    if release {
        assert!(worst_ms < 16.0, "{worst_ms:.1} ms");
    }
}
