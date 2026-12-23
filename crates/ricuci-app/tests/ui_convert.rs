// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of «Converti in blocco» (P9, ADR 0027) and of the
//! corrections of the second security review: jobs on the interface thread,
//! report with its five outcomes, folder writes with confirmation, skip mode,
//! streaming to a chosen folder, reset that cancels jobs, and folder choices
//! that belong to the page.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::files::PickedFile;
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::jobs::Key;
use ricuci_app::machines::{MachineProfile, MachineStore, OwnedHoop};
use ricuci_app::pages::Page;
use ricuci_app::pages::convert::answer_next_folder;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_formats::{Command, Format, MachineDesign, Record, Thread, WriteOptions, write};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(120)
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

/// Chooses `dir` as output folder through the page: the answer is ready before
/// the click, so no dialog opens.
fn choose_output_folder(harness: &mut Harness<'static, RicuciApp>, dir: &std::path::Path) {
    answer_next_folder(&harness.ctx, dir.to_path_buf());
    let label = if harness
        .query_by_label(tr("convert.change_folder"))
        .is_some()
    {
        tr("convert.change_folder")
    } else {
        tr("convert.choose_folder")
    };
    harness.get_by_label(label).click();
    harness.run();
}

fn step_for(
    harness: &mut Harness<'static, RicuciApp>,
    mut done: impl FnMut(&Harness<'static, RicuciApp>) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        harness.step();
        if done(harness) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "condition not reached"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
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
    // The misleading «Controlla prima di scrivere» option is gone (m5).
    assert!(
        harness
            .query_by_label("Controlla prima di scrivere")
            .is_none()
    );
    let owned = harness.get_by_label(tr("convert.opt_owned"));
    assert!(owned.accesskit_node().is_disabled(), "empty drawer: off");
    assert_eq!(
        owned.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );

    let start0 = tr_args("convert.start", &[("files", "0")]);
    assert!(harness.get_by_label(&start0).accesskit_node().is_disabled());

    harness.state_mut().picked_files = Some(vec![
        picked("Primo.dst", embroidery(60, 40)),
        picked("Secondo.dst", embroidery(60, 40)),
    ]);
    harness.run();
    harness.get_by_label("Primo.dst");
    harness.get_by_label("Secondo.dst");
    harness.get_by_label(&tr_args("convert.queue_count", &[("count", "2")]));

    let remove = tr_args("convert.remove_named", &[("name", "Secondo.dst")]);
    harness.get_by_label(&remove).click();
    harness.run();
    assert!(harness.query_by_label("Secondo.dst").is_none());
    harness.get_by_label("Primo.dst");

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

    harness.get_by_label(tr("convert.remove_all")).click();
    harness.run();
    harness.get_by_label(tr("convert.no_files"));
    assert!(harness.query_by_label("Primo.dst").is_none());
}

#[test]
fn five_outcomes_report_and_write_folder() {
    let out = temp_folder("main-out");
    let mut harness = harness();
    harness.state_mut().picked_files = Some(vec![
        picked("piccolo.dst", embroidery(60, 40)),
        picked("medio.dst", embroidery(110, 110)),
        picked("grande.dst", embroidery(140, 140)),
        picked("rotto.pes", b"non un ricamo".to_vec()),
        picked("enorme.dst", embroidery(300, 300)),
    ]);
    harness.run();

    harness.get_by_label("Grande").click();
    harness.run();
    harness.get_by_label("Piccola").click();
    harness.run();

    assert!(!harness.state().jobs.is_started());
    let start = tr_args("convert.start", &[("files", "5")]);
    harness.get_by_label(&start).click();
    harness.run();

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
    for (key, count) in [
        ("convert.outcome_done", 1),
        ("convert.outcome_changed", 1),
        ("convert.outcome_partly", 1),
        ("convert.outcome_unreadable", 1),
        ("convert.outcome_split", 1),
    ] {
        assert_eq!(harness.query_all_by_label(tr(key)).count(), count, "{key}");
    }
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
    // The new note of the owned threads is shown by the report.
    assert!(
        harness
            .query_all_by_label_contains("fili posseduti")
            .count()
            == 0
    );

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

    // «Scrivi» without a folder asks for it, and the choice alone writes
    // nothing (m4).
    answer_next_folder(&harness.ctx, out.clone());
    harness.get_by_label(tr("convert.write_folder")).click();
    harness.run();
    harness.get_by_label(tr("convert.change_folder"));
    std::thread::sleep(std::time::Duration::from_millis(100));
    harness.run();
    assert!(std::fs::read_dir(&out).unwrap().next().is_none());
    harness.get_by_label(tr("convert.write_folder")).click();
    step_for(&mut harness, |h| {
        h.query_all_by_label_contains("file scritti in").count() >= 1
    });
    for name in [
        "piccolo_Grande.pes",
        "piccolo_Piccola.pes",
        "medio_Grande.pes",
        "medio_Piccola.pes",
        "grande_Grande.pes",
    ] {
        assert!(out.join(name).is_file(), "{name} written");
    }
    assert!(!out.join("grande_Piccola.pes").exists());
    let csv = std::fs::read_to_string(out.join("rapporto.csv")).unwrap();
    assert!(csv.starts_with('\u{feff}'));
    assert_eq!(csv.lines().filter(|l| !l.trim().is_empty()).count(), 6);
    // The report says what was written.
    assert!(csv.contains("piccolo_Grande.pes (scritto)"), "{csv}");
    let messages = tr_args(
        "convert.written_in_many",
        &[("count", "5"), ("folder", &out.display().to_string())],
    );
    assert!(
        harness.query_all_by_label(&messages).count() >= 1,
        "{messages}"
    );
    let _ = std::fs::remove_dir_all(&out);
}

fn two_files_ready_to_write(out: &std::path::Path) -> Harness<'static, RicuciApp> {
    std::fs::write(out.join("uno_Grande.pes"), b"vecchio").unwrap();
    let mut harness = harness();
    harness.state_mut().picked_files = Some(vec![
        picked("uno.dst", embroidery(60, 40)),
        picked("due.dst", embroidery(60, 40)),
    ]);
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "2")]);
    harness.get_by_label(&start).click();
    harness.run();
    choose_output_folder(&mut harness, out);
    harness
}

#[test]
fn replace_window_cancel_keeps_the_existing_files() {
    let out = temp_folder("replace-cancel-out");
    let mut harness = two_files_ready_to_write(&out);
    harness.get_by_label(tr("convert.write_folder")).click();
    step_for(&mut harness, |h| {
        h.query_by_label(tr("convert.replace_title")).is_some()
    });
    harness.get_by_label(tr("convert.replace_title"));
    assert!(
        harness
            .query_all_by_label_contains("uno_Grande.pes")
            .count()
            >= 1,
        "the window names the file"
    );
    // Nothing was touched before the confirmation.
    assert_eq!(
        std::fs::read(out.join("uno_Grande.pes")).unwrap(),
        b"vecchio"
    );
    harness.get_by_label(tr("convert.cancel")).click();
    harness.run();
    assert!(
        harness
            .query_by_label(tr("convert.replace_title"))
            .is_none()
    );
    assert_eq!(
        std::fs::read(out.join("uno_Grande.pes")).unwrap(),
        b"vecchio"
    );
    assert!(!out.join("due_Grande.pes").exists());
    step_for(&mut harness, |_| {
        let csv = std::fs::read_to_string(out.join("rapporto.csv")).unwrap_or_default();
        csv.contains("uno_Grande.pes (saltato: esisteva)")
            && csv.contains("due_Grande.pes (non scritto: annullato)")
    });
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn replace_window_confirms_only_names_it_showed() {
    let out = temp_folder("replace-out");
    let mut harness = two_files_ready_to_write(&out);
    harness.get_by_label(tr("convert.write_folder")).click();
    step_for(&mut harness, |h| {
        h.query_by_label(tr("convert.replace_title")).is_some()
    });
    // A file with the other name appears before the confirmation: it was not
    // in the window and must not be replaced (m2, m6).
    std::fs::write(out.join("due_Grande.pes"), b"comparso").unwrap();
    harness.get_by_label(tr("convert.replace")).click();
    step_for(&mut harness, |h| {
        h.query_by_label(tr("convert.replace_title")).is_none()
            && out.join("rapporto.csv").is_file()
    });
    harness.run();
    assert_ne!(
        std::fs::read(out.join("uno_Grande.pes")).unwrap(),
        b"vecchio"
    );
    assert_eq!(
        std::fs::read(out.join("due_Grande.pes")).unwrap(),
        b"comparso"
    );
    let csv = std::fs::read_to_string(out.join("rapporto.csv")).unwrap();
    assert!(csv.contains("uno_Grande.pes (scritto)"), "{csv}");
    assert!(csv.contains("due_Grande.pes (saltato: esisteva)"), "{csv}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn skip_mode_writes_a_new_report_and_marks_the_skipped_files() {
    let out = temp_folder("skip-out");
    std::fs::write(out.join("uno_Grande.pes"), b"vecchio").unwrap();
    std::fs::write(out.join("rapporto.csv"), "vecchio rapporto").unwrap();
    let mut harness = harness();
    harness.state_mut().picked_files = Some(vec![
        picked("uno.dst", embroidery(60, 40)),
        picked("due.dst", embroidery(60, 40)),
    ]);
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    harness.get_by_label(tr("convert.opt_skip")).click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "2")]);
    harness.get_by_label(&start).click();
    harness.run();
    choose_output_folder(&mut harness, &out);
    harness.get_by_label(tr("convert.write_folder")).click();
    // The report exists: the window asks to replace it.
    step_for(&mut harness, |h| {
        h.query_by_label(tr("convert.replace_title")).is_some()
    });
    let message = tr_args(
        "convert.written_in_one",
        &[("folder", &out.display().to_string())],
    );
    harness.get_by_label(tr("convert.replace")).click();
    step_for(&mut harness, |h| {
        let csv = std::fs::read_to_string(out.join("rapporto.csv")).unwrap_or_default();
        !csv.contains("vecchio rapporto")
            && csv.contains("due_Grande.pes (scritto)")
            && h.query_all_by_label(&message).count() >= 1
    });
    assert_eq!(
        std::fs::read(out.join("uno_Grande.pes")).unwrap(),
        b"vecchio"
    );
    assert!(out.join("due_Grande.pes").is_file());
    let csv = std::fs::read_to_string(out.join("rapporto.csv")).unwrap();
    assert!(csv.contains("uno_Grande.pes (saltato: esisteva)"), "{csv}");
    assert!(csv.contains("due_Grande.pes (scritto)"), "{csv}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_chosen_folder_streams_writes_and_does_not_write_before_start() {
    let out = temp_folder("stream-out");
    let mut harness = harness();
    harness.state_mut().picked_files = Some(vec![
        picked("uno.dst", embroidery(60, 40)),
        picked("due.dst", embroidery(60, 40)),
    ]);
    harness.run();
    // A folder chosen before the conversion is only a destination (m4): no
    // file is written until the conversion starts.
    choose_output_folder(&mut harness, &out);
    assert!(std::fs::read_dir(&out).unwrap().next().is_none());
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "2")]);
    harness.get_by_label(&start).click();
    step_for(&mut harness, |h| {
        h.query_by_label(tr("convert.start_again")).is_some() && out.join("rapporto.csv").is_file()
    });
    assert!(out.join("uno_Grande.pes").is_file());
    assert!(out.join("due_Grande.pes").is_file());
    let csv = std::fs::read_to_string(out.join("rapporto.csv")).unwrap();
    assert!(csv.contains("uno_Grande.pes (scritto)"), "{csv}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_folder_chosen_by_another_page_is_ignored() {
    let other = temp_folder("other-out");
    let mut harness = harness();
    harness.state_mut().picked_files = Some(vec![picked("uno.dst", embroidery(60, 40))]);
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "1")]);
    harness.get_by_label(&start).click();
    harness.run();
    // No request of this page: the folder belongs to another page (m4).
    harness.state_mut().picked_folder = Some(other.clone());
    harness.run();
    assert!(std::fs::read_dir(&other).unwrap().next().is_none());
    assert!(harness.state().picked_folder.is_some());
    // Asking for a folder does not take the one of the other page.
    let mine = temp_folder("mine-out");
    choose_output_folder(&mut harness, &mine);
    harness.get_by_label(&mine.display().to_string());
    assert!(harness.state().picked_folder.is_none());
    let _ = std::fs::remove_dir_all(&mine);
    let _ = std::fs::remove_dir_all(&other);
}

#[test]
fn resetting_the_page_cancels_the_jobs_in_flight() {
    let mut harness = harness();
    let ctx = harness.ctx.clone();
    harness.state_mut().jobs.start_without_worker(&ctx);
    harness.state_mut().picked_files = Some(
        (0..10)
            .map(|i| picked(&format!("vecchio-{i}.dst"), embroidery(60, 40)))
            .collect(),
    );
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "10")]);
    harness.get_by_label(&start).click();
    harness.step();
    harness.step();
    // Adding files resets the conversion: the old jobs are cancelled and
    // their answers discarded (m3); the list goes back to the queue.
    harness.state_mut().picked_files = Some(vec![picked("nuovo.dst", embroidery(60, 40))]);
    harness.run();
    for index in 0..10_u64 {
        assert!(
            !harness.state_mut().jobs.is_busy(Key::File(index)),
            "old job {index} still busy"
        );
    }
    harness.get_by_label("nuovo.dst");
    harness.get_by_label("vecchio-0.dst");
    assert_eq!(
        harness
            .query_all_by_label(tr("convert.outcome_done"))
            .count(),
        0
    );
    // The old answers never come back as a report.
    for _ in 0..4 {
        harness.step();
    }
    assert_eq!(
        harness
            .query_all_by_label(tr("convert.outcome_done"))
            .count(),
        0
    );
}

#[test]
fn leaving_the_page_cancels_the_jobs() {
    let mut harness = harness();
    let ctx = harness.ctx.clone();
    harness.state_mut().jobs.start_without_worker(&ctx);
    harness.state_mut().picked_files = Some(
        (0..5)
            .map(|i| picked(&format!("vai-{i}.dst"), embroidery(60, 40)))
            .collect(),
    );
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "5")]);
    harness.get_by_label(&start).click();
    harness.step();
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert!(harness.state().page() != Page::Convert);
    for index in 0..5_u64 {
        assert!(
            !harness.state_mut().jobs.is_busy(Key::File(index)),
            "job {index} still busy after leaving"
        );
    }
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

fn click_start_again(harness: &mut Harness<'static, RicuciApp>) {
    harness.get_by_label(tr("convert.start_again")).click();
    harness.step();
    step_for(harness, |h| {
        h.query_by_label(tr("convert.start_again")).is_some()
    });
}

#[test]
fn a_chosen_folder_asks_once_and_reports_the_unreadable_files() {
    let out = temp_folder("stream-replace-out");
    for name in ["uno_Grande.pes", "due_Grande.pes"] {
        std::fs::write(out.join(name), b"vecchio").unwrap();
    }
    let mut harness = harness();
    harness.state_mut().picked_files = Some(vec![
        picked("uno.dst", embroidery(60, 40)),
        picked("rotto.pes", b"non un ricamo".to_vec()),
        picked("due.dst", embroidery(60, 40)),
    ]);
    harness.run();
    choose_output_folder(&mut harness, &out);
    harness.get_by_label("Grande").click();
    harness.run();
    let start = tr_args("convert.start", &[("files", "3")]);
    harness.get_by_label(&start).click();
    step_for(&mut harness, |h| {
        h.query_by_label(tr("convert.replace_title")).is_some()
    });
    // One window for both files, then the report.
    harness.get_by_label("uno_Grande.pes\ndue_Grande.pes");
    harness.get_by_label(tr("convert.replace")).click();
    step_for(&mut harness, |h| {
        assert!(h.query_by_label_contains("rapporto.csv").is_none());
        out.join("rapporto.csv").is_file()
    });
    for name in ["uno_Grande.pes", "due_Grande.pes"] {
        assert_ne!(std::fs::read(out.join(name)).unwrap(), b"vecchio", "{name}");
    }
    let csv = std::fs::read_to_string(out.join("rapporto.csv")).unwrap();
    assert!(csv.contains("rotto.pes"), "{csv}");
    assert!(csv.contains(tr("convert.outcome_unreadable")), "{csv}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_second_conversion_reads_the_files_again_and_says_what_changed() {
    let source = temp_folder("again-in");
    let names = ["fermo.dst", "cambiato.dst", "sparito.dst"];
    let mut files = Vec::new();
    for name in names {
        let path = source.join(name);
        std::fs::write(&path, embroidery(60, 40)).unwrap();
        let mut file = picked(name, embroidery(60, 40));
        file.path = Some(path);
        files.push(file);
    }
    // Like the files of the browser: no path to read again.
    files.push(picked("senza-percorso.dst", embroidery(60, 40)));
    let mut harness = harness();
    harness.state_mut().picked_files = Some(files);
    harness.run();
    harness.get_by_label("Grande").click();
    harness.run();
    harness
        .get_by_label(&tr_args("convert.start", &[("files", "4")]))
        .click();
    harness.run();
    let count =
        |h: &Harness<'static, RicuciApp>, key: &'static str| h.query_all_by_label(tr(key)).count();
    assert_eq!(count(&harness, "convert.outcome_done"), 4);

    std::fs::write(source.join("cambiato.dst"), embroidery(80, 40)).unwrap();
    std::fs::remove_file(source.join("sparito.dst")).unwrap();
    click_start_again(&mut harness);
    assert_eq!(count(&harness, "convert.outcome_done"), 3);
    assert_eq!(count(&harness, "convert.outcome_unreadable"), 1);
    for key in ["convert.note_disk_changed", "convert.note_disk_unreadable"] {
        assert_eq!(
            harness.query_all_by_label_contains(tr(key)).count(),
            1,
            "{key}"
        );
    }
    let _ = std::fs::remove_dir_all(&source);
}
