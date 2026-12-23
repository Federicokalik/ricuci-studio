// SPDX-License-Identifier: AGPL-3.0-or-later

//! An SVG opens off the interface thread on the desktop (ADR 0030, review
//! of P9): the app keeps drawing and the design arrives a few frames later.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use eframe::egui;
use egui_kittest::Harness;
use ricuci_app::{RicuciApp, StartOptions};

const LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
  <rect x="2" y="2" width="30" height="20" fill="#e5482d"/>
  <circle cx="45" cy="25" r="10" fill="#2f6fdb"/>
</svg>"##;

#[test]
fn an_svg_arrives_after_a_few_frames() {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run_steps(2);
    harness
        .state_mut()
        .open_bytes("logo.svg", LOGO_SVG.as_bytes())
        .unwrap();
    let start = Instant::now();
    while harness.state().editor().document().objects.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(10), "import too slow");
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(harness.state().editor().document().objects.len(), 2);
    assert_eq!(harness.state().document_name(), "logo");
}
