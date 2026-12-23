// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the Home (P9, ADR 0025, point 6): actions, recent files,
//! machines and search.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::actions::Action as AppAction;
use ricuci_app::i18n::tr;
use ricuci_app::machines::{MachineProfile, MachineStore, OwnedHoop, PreferredDestination};
use ricuci_app::pages::Page;
use ricuci_app::settings::{Settings, SettingsStore};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_formats::Format;

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(40)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.state_mut().machines = MachineStore::session(Vec::new());
    harness.state_mut().settings = SettingsStore::session(Settings::default());
    harness.state_mut().open_page(Page::Home);
    harness.run();
    harness
}

fn machine(id: u64, name: &str, hoop: (&str, f64, f64)) -> MachineProfile {
    let (hoop_name, width_mm, height_mm) = hoop;
    MachineProfile {
        id,
        name: name.to_owned(),
        preset: "brother".into(),
        format: Format::Pes,
        hoops: vec![
            OwnedHoop {
                name: "100x100".into(),
                width_mm: 100.0,
                height_mm: 100.0,
            },
            OwnedHoop {
                name: hoop_name.to_owned(),
                width_mm,
                height_mm,
            },
        ],
        stitches_per_minute: 700.0,
        destination: PreferredDestination::Usb,
    }
}

fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-ui-home-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn actions_open_pages_and_multi_hoop_is_off_when_empty() {
    let mut harness = harness();
    harness.get_by_label(tr("home.title"));
    harness.get_by_label(tr("home.action_new"));
    harness.get_by_label(tr("home.action_lettering"));
    harness.get_by_label(tr("home.action_convert"));
    harness.get_by_label(tr("home.action_open"));
    assert!(AppAction::Open.enabled(harness.state()).is_ok());
    let multi = harness.get_by_label(tr("home.action_multi_hoop"));
    assert!(
        multi.accesskit_node().is_disabled(),
        "Disegno grande is off with an empty design"
    );
    harness.get_by_label(tr("command.reason_empty_design"));

    harness.get_by_label(tr("home.action_lettering")).click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Lettering);

    harness.state_mut().open_page(Page::Home);
    harness.run();
    harness.get_by_label(tr("home.action_convert")).click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Convert);
}

#[test]
fn new_design_starts_in_the_largest_hoop_of_the_current_machine() {
    let mut harness = harness();
    let machine = machine(1, "Laboratorio", ("300x180", 300.0, 180.0));
    harness.state_mut().machines = MachineStore::session(vec![machine]);
    harness.run();
    harness.get_by_label(tr("home.action_new")).click();
    harness.run();

    let app = harness.state();
    assert_eq!(app.page(), Page::Editor);
    let hoop = &app.editor().document().hoop;
    assert_eq!(hoop.width_mm, 300.0);
    assert_eq!(hoop.height_mm, 180.0);
    assert_eq!(hoop.name.as_deref(), Some("300x180"));
    assert!(hoop.declared);
}

#[test]
fn a_recent_file_opens_the_design_and_goes_back_to_the_editor() {
    let dir = temp_folder("recent");
    let file = dir.join("prova.pes");
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts/lobster.pes");
    std::fs::copy(&corpus, &file).unwrap();
    let settings = Settings {
        recent_files: vec![file.to_string_lossy().into_owned()],
        ..Settings::default()
    };

    let mut harness = harness();
    harness.state_mut().settings = SettingsStore::session(settings);
    harness.run();
    assert!(harness.query_by_label(tr("home.recent_empty")).is_none());
    harness.get_by_label("prova.pes").click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Editor);
    assert_eq!(harness.state().document_name(), "prova");

    harness.state_mut().open_page(Page::Home);
    harness.run();
    harness.get_by_label(tr("page.back")).click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Editor);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_empty_home_invites_to_add_machines_and_open_designs() {
    let harness = harness();
    harness.get_by_label(tr("home.recent_empty"));
    harness.get_by_label(tr("home.machines_title"));
    harness.get_by_label(tr("home.machines_empty"));
    harness.get_by_label(tr("home.machines_add"));
}

#[test]
fn a_machine_click_makes_it_current_and_add_opens_send() {
    let mut harness = harness();
    harness.state_mut().machines = MachineStore::session(vec![
        machine(1, "Laboratorio", ("130x180", 130.0, 180.0)),
        machine(2, "Studio", ("300x180", 300.0, 180.0)),
    ]);
    harness.run();
    harness.get_by_label("Laboratorio");
    harness.get_by_label("Studio");
    assert_eq!(harness.state().machines.current().unwrap().id, 1);

    harness.get_by_label("Studio").click();
    harness.run();
    assert_eq!(harness.state().machines.current().unwrap().id, 2);
    assert_eq!(harness.state().page(), Page::Home);

    harness.get_by_label(tr("home.machines_add")).click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Send);
}

#[test]
fn search_filters_and_enter_opens_the_first_result() {
    let mut harness = harness();
    harness.state_mut().machines = MachineStore::session(vec![
        machine(1, "Laboratorio", ("130x180", 130.0, 180.0)),
        machine(2, "Studio", ("300x180", 300.0, 180.0)),
    ]);
    harness.run();
    harness.get_by_label(tr("home.search")).focus();
    harness.run();
    harness
        .get_by_label(tr("home.search"))
        .type_text("monogrammi");
    harness.run();
    assert!(harness.query_by_label(tr("home.action_new")).is_none());
    harness.get_by_label(tr("home.action_lettering"));
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(harness.state().page(), Page::Lettering);

    harness.state_mut().open_page(Page::Home);
    harness.run();
    harness.get_by_label(tr("home.search")).focus();
    harness.run();
    harness.get_by_label(tr("home.search")).type_text("studio");
    harness.run();
    assert!(harness.query_by_label("Laboratorio").is_none());
    harness.get_by_label("Studio");
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(harness.state().machines.current().unwrap().id, 2);
    assert_eq!(harness.state().page(), Page::Home);

    harness.get_by_label(tr("home.search")).focus();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.key_press(Key::Backspace);
    harness
        .get_by_label(tr("home.search"))
        .type_text("nessun-risultato");
    harness.run();
    harness.get_by_label(&ricuci_app::i18n::tr_args(
        "home.no_results",
        &[("query", "nessun-risultato")],
    ));
}
