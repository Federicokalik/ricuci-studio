// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the version history page (P9, ADR 0028).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::pages::Page;
use ricuci_app::pages::history::prepare_copy;
use ricuci_app::versions::VersionStore;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::versions::Summary;
use ricuci_doc::{
    Command, Document, FillParams, Object, ObjectBody, ObjectId, Shape, StitchSpec, Thread, Vec2,
    native,
};

const RED: u32 = 0x00D8_738D;
const BLUE: u32 = 0x002F_55D4;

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

fn execute(harness: &mut Harness<'static, RicuciApp>, command: Command) {
    harness.state_mut().editor_mut().execute(command).unwrap();
    harness.state_mut().editor_mut().refresh();
    harness.run();
}

fn add_rect(harness: &mut Harness<'static, RicuciApp>, name: &str, x: f64, rgb: u32) -> ObjectId {
    let editor = harness.state_mut().editor_mut();
    let id = editor.document().new_ids(1)[0];
    let index = editor.document().objects.len();
    editor
        .execute(Command::AddObjects {
            index,
            objects: vec![Object {
                id,
                name: name.into(),
                thread: Some(Thread::rgb(rgb)),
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
    id
}

/// The document without its id, for comparison.
fn content(doc: &Document) -> Document {
    let mut doc = doc.clone();
    doc.id = None;
    doc
}

fn open_history(harness: &mut Harness<'static, RicuciApp>) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness
        .get_by_label(tr("command.search"))
        .type_text("cronologia");
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert!(harness.query_by_label(tr("page.back")).is_some());
    harness.get_by_label(tr("page.history"));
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

fn click_containing(harness: &mut Harness<'static, RicuciApp>, text: &str) {
    harness.get_by_label_contains(text).click();
    harness.run();
}

fn temp_folder(name: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "ricuci-ui-history-{name}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn an_empty_history_offers_to_save_a_version() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", -40.0, RED);
    open_history(&mut harness);
    harness.get_by_label(tr("history.empty"));
    click(&mut harness, tr("history.save_now"));
    let id = harness.state().document_id().unwrap().to_owned();
    assert_eq!(harness.state().versions.list(&id).len(), 1);
    assert!(harness.query_by_label(tr("history.empty")).is_none());
    harness.get_by_label_contains(tr("history.save"));
    harness.get_by_label(tr("history.today"));
}

#[test]
fn versions_are_named_and_renamed_from_the_page() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", -40.0, RED);
    harness.state_mut().record_version(None, false).unwrap();
    harness.state_mut().record_version(None, true).unwrap();
    let id = harness.state().document_id().unwrap().to_owned();
    open_history(&mut harness);
    harness.get_by_label_contains(tr("history.auto"));
    harness.get_by_label_contains(tr("history.save"));
    harness.get_by_label(tr("history.today"));

    fill(&mut harness, tr("history.name_field"), "Approvata");
    click(&mut harness, tr("history.save_named"));
    assert_eq!(harness.state().versions.list(&id).len(), 3);
    assert!(
        harness
            .state()
            .versions
            .list(&id)
            .iter()
            .any(|v| v.meta.name.as_deref() == Some("Approvata"))
    );
    harness.get_by_label_contains("Approvata");

    click_containing(&mut harness, "Approvata");
    fill(&mut harness, tr("history.rename_field"), "Bozza cliente");
    click(&mut harness, tr("history.rename"));
    assert!(
        harness
            .state()
            .versions
            .list(&id)
            .iter()
            .any(|v| v.meta.name.as_deref() == Some("Bozza cliente"))
    );
    assert!(
        harness
            .state()
            .versions
            .list(&id)
            .iter()
            .all(|v| v.meta.name.as_deref() != Some("Approvata"))
    );
    assert!(harness.query_all_by_label_contains("Bozza cliente").count() >= 1);
    let bozza_seq = harness
        .state()
        .versions
        .list(&id)
        .into_iter()
        .find(|v| v.meta.name.as_deref() == Some("Bozza cliente"))
        .unwrap()
        .meta
        .seq;
    // An empty rename field takes the name away.
    fill(&mut harness, tr("history.rename_field"), "");
    click(&mut harness, tr("history.rename"));
    assert!(
        harness
            .state()
            .versions
            .list(&id)
            .iter()
            .any(|v| v.meta.seq == bozza_seq && v.meta.name.is_none())
    );
}

#[test]
fn a_full_named_cap_is_explained_when_naming() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", -40.0, RED);
    harness.state_mut().record_version(None, false).unwrap();
    let id = harness.state().document_id().unwrap().to_owned();
    let now = ricuci_app::files::now_unix_seconds();
    for i in 0..200u64 {
        harness
            .state_mut()
            .versions
            .record(
                &id,
                b"x",
                Some(&format!("versione {i}")),
                false,
                Summary::default(),
                now - i as i64 * 60,
            )
            .unwrap();
    }
    open_history(&mut harness);
    fill(&mut harness, tr("history.name_field"), "Troppo");
    click(&mut harness, tr("history.save_named"));
    assert_eq!(
        harness
            .state()
            .versions
            .list(&id)
            .iter()
            .filter(|v| v.meta.name.is_some())
            .count(),
        200
    );
    assert!(
        harness
            .query_all_by_label_contains(tr("history.error_named_limit"))
            .count()
            >= 1
    );
}

#[test]
fn the_comparison_lists_changes_and_switches_modes() {
    let mut harness = harness();
    let primo = add_rect(&mut harness, "Primo", -40.0, RED);
    let togliere = add_rect(&mut harness, "Da togliere", 0.0, RED);
    let first = harness
        .state_mut()
        .record_version(Some("Prima"), false)
        .unwrap();

    execute(
        &mut harness,
        Command::RemoveObjects {
            ids: vec![togliere],
        },
    );
    execute(
        &mut harness,
        Command::Rename {
            id: primo,
            name: "Primo nuovo".into(),
        },
    );
    execute(
        &mut harness,
        Command::SetThread {
            ids: vec![primo],
            thread: Thread::rgb(BLUE),
        },
    );
    add_rect(&mut harness, "Secondo", 30.0, RED);

    open_history(&mut harness);
    click_containing(&mut harness, "Prima");

    harness.get_by_label(&tr_args("history.change_added", &[("name", "Secondo")]));
    harness.get_by_label(&tr_args(
        "history.change_removed",
        &[("name", "Da togliere")],
    ));
    harness.get_by_label(&tr_args(
        "history.change_renamed",
        &[("from", "Primo"), ("to", "Primo nuovo")],
    ));
    harness.get_by_label(&tr_args(
        "history.change_color",
        &[
            ("name", "Primo nuovo"),
            ("from", "#D8738D"),
            ("to", "#2F55D4"),
        ],
    ));
    assert!(
        harness
            .query_all_by_label_contains(tr("history.changes_one"))
            .count()
            + harness.query_all_by_label_contains("modifiche").count()
            >= 1
    );
    harness.get_by_label(&tr_args("history.preview_version", &[("name", "Prima")]));
    harness.get_by_label(tr("history.preview_current"));
    let id = harness.state().document_id().unwrap().to_owned();
    assert_eq!(harness.state().versions.list(&id)[0].meta.seq, first);

    click(&mut harness, tr("history.overlay"));
    harness.get_by_label(tr("history.overlay_label"));
    click(&mut harness, tr("history.side_by_side"));
    harness.get_by_label(tr("history.preview_current"));
}

#[test]
fn restore_asks_confirmation_and_returns_to_the_editor() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", -40.0, RED);
    let seq = harness
        .state_mut()
        .record_version(Some("Prima"), false)
        .unwrap();
    let saved = content(harness.state().editor().document());
    let id = harness.state().document_id().unwrap().to_owned();
    add_rect(&mut harness, "Secondo", 30.0, RED);
    let changed = content(harness.state().editor().document());
    assert_ne!(saved, changed);

    open_history(&mut harness);
    click_containing(&mut harness, "Prima");
    click(&mut harness, tr("history.restore"));
    harness.get_by_label(&tr_args("history.confirm_title", &[("name", "Prima")]));
    harness.get_by_label(tr("history.confirm_body"));
    click(&mut harness, tr("history.cancel"));
    assert_eq!(harness.state().page(), Page::History);
    assert_eq!(content(harness.state().editor().document()), changed);

    click(&mut harness, tr("history.restore"));
    click(&mut harness, tr("history.confirm_yes"));
    let app = harness.state();
    assert_eq!(app.page(), Page::Editor);
    assert_eq!(content(app.editor().document()), saved);
    assert_eq!(app.document_id(), Some(id.as_str()));
    let versions = app.versions.list(&id);
    assert_eq!(versions.len(), 2);
    assert!(versions[0].meta.auto);
    assert_eq!(versions[1].meta.seq, seq);
}

#[test]
fn save_copy_prepares_a_new_document_and_keeps_the_open_one() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", -40.0, RED);
    let seq = harness
        .state_mut()
        .record_version(Some("Prima"), false)
        .unwrap();
    let saved = content(harness.state().editor().document());
    let id = harness.state().document_id().unwrap().to_owned();
    add_rect(&mut harness, "Secondo", 30.0, RED);
    let current = content(harness.state().editor().document());
    assert_ne!(saved, current);

    open_history(&mut harness);
    click_containing(&mut harness, "Prima");
    harness.get_by_label(tr("history.save_copy"));

    let (file_name, bytes) = prepare_copy(harness.state(), seq).unwrap();
    assert!(file_name.ends_with(".ric"), "{file_name}");
    assert!(file_name.contains("Prima"), "{file_name}");
    let copy = native::load(&bytes).unwrap();
    assert!(copy.id.is_none(), "the copy has no id");
    assert_eq!(content(&copy), saved);
    let app = harness.state();
    assert_eq!(
        content(app.editor().document()),
        current,
        "open document unchanged"
    );
    assert_eq!(app.document_id(), Some(id.as_str()));
}

#[test]
fn a_corrupt_version_shows_the_message() {
    let root = temp_folder("corrupt");
    let mut harness = harness();
    harness.state_mut().versions = VersionStore::in_folder(&root);
    add_rect(&mut harness, "Primo", -40.0, RED);
    let seq = harness
        .state_mut()
        .record_version(Some("Rotta"), false)
        .unwrap();
    let id = harness.state().document_id().unwrap().to_owned();
    let folder = root.join(&id);
    let path = folder.join(format!("{seq}.rvs"));
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] ^= 0xFF;
    std::fs::write(&path, bytes).unwrap();

    open_history(&mut harness);
    click_containing(&mut harness, "Rotta");
    assert!(
        harness
            .query_all_by_label(tr("history.error_corrupt"))
            .count()
            >= 1
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn two_hundred_versions_stay_light_on_screen() {
    let mut harness = harness();
    add_rect(&mut harness, "Primo", -40.0, RED);
    harness.state_mut().record_version(None, false).unwrap();
    let id = harness.state().document_id().unwrap().to_owned();
    let now = ricuci_app::files::now_unix_seconds();
    for i in 1..200u64 {
        harness
            .state_mut()
            .versions
            .record(
                &id,
                b"versione",
                None,
                i % 2 == 0,
                Summary::default(),
                now - i as i64 * 60,
            )
            .unwrap();
    }
    // The page must see the new revision.
    harness.state_mut().editor_mut().refresh();
    open_history(&mut harness);
    assert_eq!(harness.state().versions.list(&id).len(), 200);
    // Only the visible rows are widgets: the list is virtualized.
    let visible = harness.query_all_by_label_contains("oggetti").count();
    assert!(visible > 0 && visible < 40, "visible rows {visible}");

    let start = Instant::now();
    for _ in 0..20 {
        harness.step();
    }
    let per_frame = start.elapsed() / 20;
    if !cfg!(debug_assertions) {
        assert!(
            per_frame < Duration::from_millis(4),
            "frame with 200 versions took {per_frame:?}"
        );
    }
}
