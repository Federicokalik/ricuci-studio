// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the P8 links in the editor: «Invia» and Ctrl+Invio,
//! G for «Dividi su più telai», «Scheda di lavoro» and «Dividi su più telai»
//! in the check card, the fabric in the status bar.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    Command, Fabric, FillParams, Object, ObjectBody, Production, Shape, StitchSpec, Thread, Vec2,
};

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

/// Adds a filled rectangle from `min` to `max`, mm.
fn add_rect(harness: &mut Harness<'static, RicuciApp>, min: Vec2, max: Vec2) {
    let editor = harness.state_mut().editor_mut();
    let id = editor.document().new_ids(1)[0];
    let index = editor.document().objects.len();
    editor
        .execute(Command::AddObjects {
            index,
            objects: vec![Object {
                id,
                name: "Rettangolo".into(),
                thread: Some(Thread::rgb(0x00D8_738D)),
                body: ObjectBody::Shape {
                    shape: Shape::rect(min, max),
                    stitch: StitchSpec::Fill(FillParams::default()),
                    contours: Vec::new(),
                    knockouts: Vec::new(),
                },
            }],
        })
        .unwrap();
    harness.run();
}

fn on_page(harness: &Harness<'static, RicuciApp>, title: &str) -> bool {
    harness.query_by_label(tr("page.back")).is_some() && harness.query_by_label(title).is_some()
}

#[test]
fn send_is_off_on_an_empty_design_and_opens_the_page() {
    let mut harness = harness();
    assert!(
        harness
            .get_by_label(tr("header.send"))
            .accesskit_node()
            .is_disabled()
    );

    add_rect(&mut harness, Vec2::new(-20.0, -10.0), Vec2::new(20.0, 10.0));
    harness.get_by_label(tr("header.send")).click();
    harness.run();
    assert!(on_page(&harness, tr("page.send")));

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("page.back")).is_none());

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    harness.run();
    assert!(on_page(&harness, tr("page.send")));
}

#[test]
fn g_opens_the_division_and_the_bar_has_its_link() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-20.0, -10.0), Vec2::new(20.0, 10.0));
    let link = tr_args("link.multi_hoop_tooltip", &[("key", "G")]);
    harness.get_by_label(&link);
    harness.key_press(Key::G);
    harness.run();
    assert!(on_page(&harness, tr("page.multi_hoop")));
}

#[test]
fn the_check_card_opens_the_work_sheet_and_the_division() {
    let mut harness = harness();
    // Wider than the 100 mm hoop of a new design: «fuori dal telaio».
    add_rect(&mut harness, Vec2::new(-80.0, -10.0), Vec2::new(80.0, 10.0));
    harness
        .get_by_label(tr("check.divide_outside_hoop"))
        .click();
    harness.run();
    assert!(on_page(&harness, tr("page.multi_hoop")));

    harness.key_press(Key::Escape);
    harness.run();
    harness.get_by_label(tr("check.work_sheet")).click();
    harness.run();
    assert!(on_page(&harness, tr("page.production")));
}

#[test]
fn the_status_bar_names_the_fabric() {
    let mut harness = harness();
    let text = tr_args("status.fabric", &[("fabric", tr("fabric.denim"))]);
    assert!(harness.query_by_label(&text).is_none());
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::SetProduction {
            production: Production {
                fabric: Some(Fabric::Denim),
                ..Production::default()
            },
        })
        .unwrap();
    harness.run();
    harness.get_by_label(&text);
}
