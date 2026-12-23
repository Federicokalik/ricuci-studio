// SPDX-License-Identifier: AGPL-3.0-or-later

//! DoD of P9: the history restores an earlier version (ADR 0028). The
//! versions stay in memory (`VersionStore::session`); slice U5 adds the
//! places on disk and in the browser, and the page.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use eframe::egui;
use egui_kittest::Harness;
use ricuci_app::versions::{VersionStore, VersionStoreError};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    Command, CommandKind, Document, FillParams, Object, ObjectBody, Shape, StitchSpec, Thread, Vec2,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(40)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.state_mut().versions = VersionStore::session();
    harness.run();
    harness
}

fn add_rect(harness: &mut Harness<'static, RicuciApp>, name: &str, x: f64) {
    let editor = harness.state_mut().editor_mut();
    let id = editor.document().new_ids(1)[0];
    let index = editor.document().objects.len();
    editor
        .execute(Command::AddObjects {
            index,
            objects: vec![Object {
                id,
                name: name.into(),
                thread: Some(Thread::rgb(0x00D8_738D)),
                body: ObjectBody::Shape {
                    shape: Shape::rect(Vec2::new(x, -10.0), Vec2::new(x + 20.0, 10.0)),
                    stitch: StitchSpec::Fill(FillParams::default()),
                    contours: Vec::new(),
                    knockouts: Vec::new(),
                },
            }],
        })
        .unwrap();
    harness.state_mut().editor_mut().refresh();
    harness.run();
}

/// The document without its id, for comparison.
fn content(doc: &Document) -> Document {
    let mut doc = doc.clone();
    doc.id = None;
    doc
}

#[test]
fn an_earlier_version_comes_back_and_the_restore_undoes_in_one_step() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", -40.0);
    let first = harness
        .state_mut()
        .record_version(Some("Prima"), false)
        .unwrap();
    let saved = content(harness.state().editor().document());
    let id = harness.state().document_id().unwrap().to_owned();

    add_rect(&mut harness, "Secondo", 0.0);
    add_rect(&mut harness, "Terzo", 30.0);
    let changed = content(harness.state().editor().document());
    assert_ne!(saved, changed);

    harness.state_mut().restore_version(first).unwrap();
    harness.run();
    let app = harness.state();
    assert_eq!(content(app.editor().document()), saved);
    assert_eq!(app.document_id(), Some(id.as_str()), "the id stays");
    // The state before the restore is a version too.
    let versions = app.versions.list(&id);
    assert_eq!(versions.len(), 2);
    assert!(versions[0].meta.auto);

    let undone = harness.state_mut().editor_mut().undo();
    assert_eq!(undone, Some(CommandKind::Restore));
    assert_eq!(content(harness.state().editor().document()), changed);
}

#[test]
fn a_missing_version_changes_nothing() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", 0.0);
    harness.state_mut().record_version(None, false).unwrap();
    let before = content(harness.state().editor().document());
    assert_eq!(
        harness.state_mut().restore_version(99),
        Err(VersionStoreError::NotFound)
    );
    assert_eq!(content(harness.state().editor().document()), before);
}
