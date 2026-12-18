// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of opening and saving (ADR 0012, point 6).
//! Slice F removes the `#[ignore]` (`docs/plans/P4-specs/files.md`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::i18n::tr;
use ricuci_app::{RicuciApp, StartOptions};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

fn corpus(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts")
        .join(name);
    std::fs::read(path).unwrap()
}

#[test]
fn open_and_save_have_buttons() {
    let harness = harness();
    harness.get_by_label(tr("file.open_name"));
    harness.get_by_label(tr("file.save_as_name"));
}

#[test]
fn an_opened_file_names_the_document_and_the_hoop() {
    let mut harness = harness();
    harness
        .state_mut()
        .open_bytes("lobster.pes", &corpus("lobster.pes"))
        .unwrap();
    harness.run();
    assert_eq!(harness.state().document_name(), "lobster");
    let design = harness.state().design().unwrap();
    assert_eq!(design.mesh.stats.stitches, 9_302);
    // The status bar gives the figures of the design.
    let status = ricuci_app::i18n::tr_args(
        "status.design",
        &[
            ("stitches", "9302"),
            ("colors", &design.mesh.stats.colors.to_string()),
        ],
    );
    harness.get_by_label(&status);
}

#[test]
fn a_bad_file_shows_a_message_and_keeps_the_design() {
    let mut harness = harness();
    harness
        .state_mut()
        .open_bytes("lobster.pes", &corpus("lobster.pes"))
        .unwrap();
    assert!(
        harness
            .state_mut()
            .open_bytes("x.pes", b"#PES0001")
            .is_err()
    );
    harness.run();
    assert_eq!(harness.state().document_name(), "lobster");
}

#[test]
fn save_as_lists_the_ten_writable_formats() {
    let mut harness = harness();
    harness
        .state_mut()
        .open_bytes("lobster.pes", &corpus("lobster.pes"))
        .unwrap();
    harness.run();
    harness.get_by_label(tr("file.save_as_name")).click();
    harness.run();
    for format in ricuci_formats::WRITABLE {
        harness.get_by_label(&ricuci_app::files::format_label(format));
    }
}

#[test]
fn an_opened_file_shows_the_opened_message() {
    let mut harness = harness();
    harness
        .state_mut()
        .open_bytes("lobster.pes", &corpus("lobster.pes"))
        .unwrap();
    harness.run();
    let colors = harness
        .state()
        .design()
        .unwrap()
        .mesh
        .stats
        .colors
        .to_string();
    let text = ricuci_app::i18n::tr_args(
        "message.opened",
        &[
            ("file", "lobster.pes"),
            ("stitches", "9302"),
            ("colors", &colors),
        ],
    );
    harness.get_by_label(&text);
}

#[test]
fn an_error_message_stays_until_closed() {
    let mut harness = harness();
    assert!(
        harness
            .state_mut()
            .open_bytes("x.xyz", b"not a stitch file")
            .is_err()
    );
    harness.run();
    let reason = tr("error.unknown_format");
    let text = ricuci_app::i18n::tr_args(
        "message.open_failed",
        &[("file", "x.xyz"), ("reason", reason)],
    );
    harness.get_by_label(&text);
    harness.get_by_label(tr("message.close")).click();
    harness.run();
    assert!(harness.query_by_label(&text).is_none());
}
