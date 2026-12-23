// SPDX-License-Identifier: AGPL-3.0-or-later

//! DoD of P9: the first start leads to a hoop of the user's own machine
//! (ADR 0025, point 3). The page is slice U1; the test is the contract.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::i18n::tr;
use ricuci_app::machines::MachineStore;
use ricuci_app::pages::Page;
use ricuci_app::settings::{Settings, SettingsStore};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_formats::machine_models::MACHINE_MODELS;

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
    harness.state_mut().open_page(Page::FirstStart);
    harness.run();
    harness
}

#[test]
fn the_first_start_leads_to_the_hoop_of_the_machine() {
    let model = MACHINE_MODELS
        .iter()
        .find(|m| m.id == "brother-pe800")
        .expect("the PE800 is among the checked models");
    let largest = model.largest_hoop().unwrap();
    let mut harness = harness();

    // Step 1: brand, then the model by search.
    harness.get_by_label(model.brand).click();
    harness.run();
    harness
        .get_by_label(tr("first_start.search"))
        .type_text("PE800");
    harness.run();
    harness.get_by_label(model.label).click();
    harness.run();
    harness.get_by_label(tr("first_start.next")).click();
    harness.run();
    // Steps 2 and 3 keep their defaults.
    harness.get_by_label(tr("first_start.next")).click();
    harness.run();
    harness.get_by_label(tr("first_start.next")).click();
    harness.run();
    // Step 4, then the end.
    harness.get_by_label(tr("first_start.next")).click();
    harness.run();
    harness.get_by_label(tr("first_start.finish")).click();
    harness.run();

    let app = harness.state();
    assert_eq!(app.page(), Page::Editor);
    assert!(app.settings.current().first_start_done);
    let machine = app.machines.current().expect("the machine is current");
    assert_eq!(machine.name, model.label);
    assert_eq!(machine.format, model.format);
    // The multi-position 5x12 hoop is not a field the PE800 sews at once.
    assert_eq!(machine.hoops.len(), model.single_hoops().count());
    assert!(machine.hoops.len() < model.hoops.len());
    let hoop = &app.editor().document().hoop;
    assert!((hoop.width_mm - f64::from(largest.width) / 10.0).abs() < 1e-9);
    assert!((hoop.height_mm - f64::from(largest.height) / 10.0).abs() < 1e-9);
    assert!((hoop.width_mm - 130.0).abs() < 1e-9 && (hoop.height_mm - 180.0).abs() < 1e-9);
}

#[test]
fn skipping_the_first_start_opens_the_home_once() {
    let mut harness = harness();
    harness.get_by_label(tr("first_start.skip")).click();
    harness.run();
    let app = harness.state();
    assert_eq!(app.page(), Page::Home);
    assert!(app.settings.current().first_start_done);
    assert!(app.machines.machines().is_empty());
}

#[test]
fn back_returns_to_the_previous_step() {
    let mut harness = harness();
    harness.get_by_label(tr("first_start.title_machine"));
    harness.get_by_label(tr("first_start.next")).click();
    harness.run();
    harness.get_by_label(tr("first_start.title_level"));
    harness.get_by_label(tr("first_start.back")).click();
    harness.run();
    harness.get_by_label(tr("first_start.title_machine"));
    assert!(
        harness
            .query_by_label(tr("first_start.title_level"))
            .is_none()
    );
}

#[test]
fn without_a_model_the_default_hoop_opens() {
    let mut harness = harness();
    harness.get_by_label(tr("first_start.no_machine")).click();
    harness.run();
    harness.get_by_label(tr("first_start.title_level"));
    for _ in 0..3 {
        harness.get_by_label(tr("first_start.next")).click();
        harness.run();
    }
    harness.get_by_label(tr("first_start.finish")).click();
    harness.run();

    let app = harness.state();
    assert_eq!(app.page(), Page::Editor);
    assert!(app.settings.current().first_start_done);
    assert!(app.machines.machines().is_empty());
    let default = ricuci_doc::Document::new().hoop;
    let hoop = &app.editor().document().hoop;
    assert_eq!(hoop.width_mm, default.width_mm);
    assert_eq!(hoop.height_mm, default.height_mm);
}

#[test]
fn the_chosen_accent_applies_after_the_end() {
    let mut harness = harness();
    harness.get_by_label(tr("first_start.next")).click();
    harness.run();
    harness.get_by_label(tr("first_start.next")).click();
    harness.run();
    harness.get_by_label(tr("first_start.title_look"));
    let accent = ricuci_app::settings::ACCENTS[2];
    harness.get_by_label(tr("first_start.accent_green")).click();
    harness.run();
    for _ in 0..2 {
        harness.get_by_label(tr("first_start.next")).click();
        harness.run();
    }
    harness.get_by_label(tr("first_start.finish")).click();
    harness.run();

    let app = harness.state();
    assert_eq!(app.page(), Page::Editor);
    assert_eq!(app.settings.current().accent, accent);
}

#[test]
fn skipping_keeps_the_other_settings() {
    let mut harness = harness();
    for _ in 0..2 {
        harness.get_by_label(tr("first_start.next")).click();
        harness.run();
    }
    harness.get_by_label(tr("first_start.accent_green")).click();
    harness.run();
    harness.get_by_label(tr("first_start.skip")).click();
    harness.run();

    let app = harness.state();
    assert_eq!(app.page(), Page::Home);
    assert!(app.settings.current().first_start_done);
    assert_eq!(app.settings.current().accent, Settings::default().accent);
}

#[test]
fn a_search_without_results_shows_a_message() {
    let mut harness = harness();
    let model = MACHINE_MODELS
        .iter()
        .find(|m| m.id == "brother-pe800")
        .expect("the PE800 is among the checked models");
    harness.get_by_label(model.brand).click();
    harness.run();
    harness.get_by_label(tr("first_start.search")).focus();
    harness.run();
    harness
        .get_by_label(tr("first_start.search"))
        .type_text("modello-che-non-esiste");
    harness.run();
    harness.get_by_label(tr("first_start.no_results"));
    assert!(harness.query_by_label(model.label).is_none());
}
