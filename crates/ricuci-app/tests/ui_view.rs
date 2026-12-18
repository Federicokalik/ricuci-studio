// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the view switch and the frame counter (ADR 0012).
//! Slice R removes the `#[ignore]` (`docs/plans/P4-specs/render.md`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::view::ViewMode;
use ricuci_app::{RicuciApp, StartOptions};

fn harness(options: StartOptions) -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, options, None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

#[test]
#[ignore = "P4 R: view switch"]
fn the_three_views_have_buttons() {
    let mut harness = harness(StartOptions::default());
    assert_eq!(harness.state().view(), ViewMode::Realistic);
    for view in ViewMode::ALL {
        harness.get_by_label(view.accessible_name()).click();
        harness.run();
        assert_eq!(harness.state().view(), view);
    }
}

#[test]
#[ignore = "P4 R: view keys"]
fn keys_one_two_three_switch_the_view() {
    let mut harness = harness(StartOptions::default());
    for view in [ViewMode::Outlines, ViewMode::Stitches, ViewMode::Realistic] {
        harness.key_press(view.key());
        harness.run();
        assert_eq!(harness.state().view(), view);
    }
}

#[test]
#[ignore = "P4 R: view keys"]
fn digits_typed_in_the_name_do_not_switch_the_view() {
    let mut harness = harness(StartOptions::default());
    harness
        .get_by_label(ricuci_app::i18n::tr("header.document_name"))
        .click();
    harness.run();
    harness.key_press(Key::Num2);
    harness.run();
    assert_eq!(harness.state().view(), ViewMode::Realistic);
}

#[test]
#[ignore = "P4 R: frame counter"]
fn the_frame_counter_shows_in_development_mode_and_hides() {
    let options = StartOptions {
        dev: true,
        ..StartOptions::default()
    };
    let mut harness = harness(options);
    let name = ricuci_app::i18n::tr("dev.frame_counter_name");
    harness.get_by_label(name);
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    harness.run();
    assert!(harness.query_by_label(name).is_none());
}
