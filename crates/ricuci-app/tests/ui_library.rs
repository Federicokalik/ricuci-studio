// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the Library page (P9, ADR 0026): thread search, the
//! equivalents of the selected thread, adding it to the drawer, marking it
//! «quasi finito» and finding it in the shopping list, importing a `.gpl`
//! catalogue written by the test, and the Designs tab with a scanned temporary
//! folder and «Apri» opening the design.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::library::Library;
use ricuci_app::machines::{MachineProfile, MachineStore, OwnedHoop, PreferredDestination};
use ricuci_app::pages::Page;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_formats::Format;
use ricuci_threads::CATALOGS;

struct Temp {
    path: PathBuf,
}

impl Temp {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("ricuci-ui-library-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

fn open_library(harness: &mut Harness<'static, RicuciApp>) {
    harness.state_mut().open_page(Page::Library);
    harness.run();
    harness.get_by_label(tr("page.library"));
}

fn fill(harness: &mut Harness<'static, RicuciApp>, label: &str, text: &str) {
    harness.get_by_label(label).focus();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
    harness.key_press(Key::Backspace);
    harness.run();
    harness.get_by_label(label).type_text(text);
    harness.run();
}

fn click(harness: &mut Harness<'static, RicuciApp>, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

fn wait_scan(harness: &mut Harness<'static, RicuciApp>) {
    let start = Instant::now();
    loop {
        harness.run();
        if !harness.state().library.is_scanning() {
            break;
        }
        if start.elapsed() > Duration::from_secs(15) {
            panic!("the scan did not finish in time");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.run();
}

/// A thread whose code alone finds it among all catalogues.
fn unique_thread() -> (String, String, String) {
    let all: Vec<(String, String)> = CATALOGS
        .iter()
        .flat_map(|catalog| {
            catalog
                .entries
                .iter()
                .map(|entry| (entry.code.to_lowercase(), entry.name.to_lowercase()))
        })
        .collect();
    for catalog in CATALOGS {
        for entry in catalog.entries {
            if entry.code.is_empty() || entry.name.is_empty() {
                continue;
            }
            let code = entry.code.to_lowercase();
            let matches = all
                .iter()
                .filter(|(other_code, other_name)| {
                    other_code.contains(&code) || other_name.contains(&code)
                })
                .count();
            if matches == 1 {
                return (
                    catalog.id.to_owned(),
                    entry.code.to_owned(),
                    entry.name.to_owned(),
                );
            }
        }
    }
    panic!("no unique thread code in the shipped catalogues");
}

#[test]
fn threads_search_equivalents_drawer_shopping_list_and_import() {
    let temp = Temp::new("threads");
    let mut harness = harness();
    open_library(&mut harness);

    let (catalog, code, name) = unique_thread();
    fill(&mut harness, tr("library.search_threads"), &code);
    let item_label = tr_args("library.thread_item", &[("code", &code), ("name", &name)]);
    click(&mut harness, &item_label);

    // The selected thread has its equivalents from the other brands.
    harness.get_by_label(tr("library.equivalents"));
    let badges = harness
        .query_all_by_label(tr("library.match_equal"))
        .count()
        + harness.query_all_by_label(tr("library.match_near")).count()
        + harness.query_all_by_label(tr("library.match_far")).count();
    assert!(badges > 0, "no equivalent visible");

    // Add to the drawer and mark it almost finished.
    click(&mut harness, tr("library.add_to_drawer"));
    assert_eq!(harness.state().library.owned().len(), 1);
    assert_eq!(harness.state().library.owned()[0].catalog, catalog);
    assert_eq!(harness.state().library.owned()[0].code, code);
    click(&mut harness, tr("library.almost_finished"));
    assert!(harness.state().library.owned()[0].almost_finished);

    // «Il mio cassetto» shows it in the shopping list.
    click(&mut harness, tr("library.drawer"));
    harness.get_by_label(tr("library.shopping_list"));
    let list = harness.state().library.shopping_list();
    assert_eq!(list.len(), 1);
    assert!(list[0].text.contains(&code));
    assert!(list[0].almost_finished);
    harness.get_by_label(&list[0].text);
    harness.get_by_label(tr("library.shopping_copy"));

    // Import a .gpl catalogue written by the test.
    let gpl_path = temp.path.join("palette-test.gpl");
    std::fs::write(
        &gpl_path,
        "GIMP Palette\nName: Palette Test\nColumns: 2\n#\n229  72  45\t9001 Rosso Prova\n 18  18  16\t9002 Nero Prova\n",
    )
    .unwrap();
    let bytes = std::fs::read(&gpl_path).unwrap();
    let imported = harness
        .state_mut()
        .library
        .import_catalog("palette-test.gpl", &bytes)
        .unwrap();
    assert_eq!(imported, "Palette Test");
    harness.run();
    assert_eq!(harness.state().library.user_catalogs().len(), 1);
    harness.get_by_label("Palette Test");
}

fn machine() -> MachineProfile {
    MachineProfile {
        id: 1,
        name: "Laboratorio".into(),
        preset: "brother".into(),
        format: Format::Pes,
        hoops: vec![OwnedHoop {
            name: "130x180".into(),
            width_mm: 130.0,
            height_mm: 180.0,
        }],
        stitches_per_minute: 700.0,
        destination: PreferredDestination::Usb,
    }
}

#[test]
fn designs_tab_scans_a_temporary_folder_and_opens_a_design() {
    let temp = Temp::new("designs");
    let data = temp.path.join("data");
    let scan = temp.path.join("ricami");
    std::fs::create_dir_all(&scan).unwrap();
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts/lobster.pes");
    std::fs::copy(&corpus, scan.join("lobster.pes")).unwrap();
    let folder = scan.to_string_lossy().into_owned();

    let mut harness = harness();
    harness.state_mut().machines = MachineStore::session(vec![machine()]);
    harness.state_mut().library = Library::in_folder(&data, &[folder]);
    harness.state_mut().library.set_machines(&[machine()]);
    wait_scan(&mut harness);
    assert_eq!(harness.state().library.designs().len(), 1);
    assert!(harness.state().library.designs()[0].fits_machines);

    open_library(&mut harness);
    click(&mut harness, tr("library.tab_designs"));

    let item_label = tr_args(
        "library.design_item",
        &[("name", "lobster"), ("format", "PES")],
    );
    click(&mut harness, &item_label);
    click(&mut harness, tr("library.fits_machine"));
    harness.get_by_label(&item_label);
    click(&mut harness, tr("library.fits_machine"));
    harness.get_by_label(tr("library.detail_size"));
    harness.get_by_label(tr("library.detail_stitches"));
    harness.get_by_label("9302");
    harness.get_by_label(tr("library.detail_machines"));
    harness.get_by_label_contains(tr("library.machine_fits"));

    click(&mut harness, tr("library.open"));
    assert_eq!(harness.state().page(), Page::Editor);
    assert_eq!(harness.state().document_name(), "lobster");
    assert_eq!(harness.state().editor().mesh().stats.stitches, 9_302);
}

/// Milliseconds of one frame: the interface and its tessellation.
fn frame_ms(harness: &mut Harness<'static, RicuciApp>) -> f64 {
    let start = Instant::now();
    harness.step();
    let interface = start.elapsed().as_secs_f64() * 1e3;
    let output = harness.output();
    let (shapes, scale) = (output.shapes.clone(), output.pixels_per_point);
    let start = Instant::now();
    let primitives = harness.ctx.tessellate(shapes, scale);
    assert!(!primitives.is_empty());
    interface + start.elapsed().as_secs_f64() * 1e3
}

#[test]
fn searching_all_threads_stays_within_a_frame() {
    let release = cfg!(not(debug_assertions));
    let mut harness = harness();
    open_library(&mut harness);
    fill(&mut harness, tr("library.search_threads"), "1");
    let mut best = f64::MAX;
    for _ in 0..6 {
        best = best.min(frame_ms(&mut harness));
    }
    println!("library search over all threads: {best:.1} ms");
    if release {
        assert!(best < 8.0, "search frame took {best:.1} ms");
    }
}

#[test]
fn a_thousand_files_scan_off_the_interface_thread() {
    if cfg!(debug_assertions) {
        return;
    }
    let temp = Temp::new("scan1000");
    let data = temp.path.join("data");
    let scan = temp.path.join("ricami");
    std::fs::create_dir_all(&scan).unwrap();
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts/longjump.pes");
    let bytes = std::fs::read(&corpus).unwrap();
    for index in 0..1000 {
        std::fs::write(scan.join(format!("d{index:04}.pes")), &bytes).unwrap();
    }
    let folder = scan.to_string_lossy().into_owned();
    let mut harness = harness();
    harness.state_mut().library = Library::in_folder(&data, &[folder]);
    open_library(&mut harness);
    click(&mut harness, tr("library.tab_designs"));
    let mut worst = 0.0_f64;
    let start = Instant::now();
    loop {
        let running = harness.state().library.is_scanning();
        let ms = frame_ms(&mut harness);
        if running && harness.state().library.is_scanning() {
            worst = worst.max(ms);
        }
        if !harness.state().library.is_scanning() {
            break;
        }
        if start.elapsed() > Duration::from_secs(30) {
            panic!("the scan of 1000 files did not end in time");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    println!("worst frame while scanning 1000 files: {worst:.1} ms");
    assert_eq!(harness.state().library.designs().len(), 1000);
    assert!(worst < 16.0, "frame while scanning took {worst:.1} ms");
}
