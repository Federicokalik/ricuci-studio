// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the Trama: blocks, selection, playhead and player
//! (ADR 0015, point 7).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ricuci_app::RicuciApp;
use ricuci_app::document;
use ricuci_app::editor::Editor;
use ricuci_app::i18n::tr;
use ricuci_app::trama::{self, TramaState};

struct TestState {
    editor: Editor,
    trama: TramaState,
}

fn lobster_editor() -> Editor {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts/lobster.pes");
    let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let opened = document::open("lobster.pes", &bytes).unwrap();
    Editor::from_document(opened.document, opened.file_name, opened.format)
}

fn harness(editor: Editor) -> Harness<'static, TestState> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 360.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(
            |ui, state: &mut TestState| trama::show(ui, &mut state.trama, &mut state.editor),
            TestState {
                editor,
                trama: TramaState::default(),
            },
        );
    harness.run();
    harness
}

#[test]
fn every_object_has_a_block_with_its_name() {
    let editor = lobster_editor();
    let names: Vec<String> = editor
        .document()
        .objects
        .iter()
        .map(|object| object.name.clone())
        .collect();
    let spans = editor.mesh().spans.len();
    assert!(!names.is_empty());
    assert_eq!(names.len(), spans);

    let harness = harness(editor);
    assert!(
        harness.query_by_label(tr("trama.name")).is_some(),
        "the Trama section has no accessible name"
    );
    for name in &names {
        assert!(
            harness.query_by_label(name).is_some(),
            "block `{name}` has no accessible name"
        );
    }
}

#[test]
fn clicking_a_block_selects_its_object_and_moves_the_playhead_after_it() {
    let editor = lobster_editor();
    let total = editor.mesh().instances.len() as u32;
    let spans = editor.mesh().spans.clone();
    let names: Vec<String> = editor
        .document()
        .objects
        .iter()
        .map(|object| object.name.clone())
        .collect();
    let (index, span) = spans
        .iter()
        .enumerate()
        .find(|(_, span)| span.count > 0 && (span.first as u32 + span.count as u32) < total)
        .expect("a block before the last one");
    let name = names.get(index).expect("name of the block").clone();

    let mut harness = harness(editor);
    harness.get_by_label(&name).click();
    harness.run();

    let state = harness.state();
    assert_eq!(state.editor.selection(), &[span.id]);
    assert_eq!(
        state.trama.playhead(),
        Some(span.first as u32 + span.count as u32)
    );
}

#[test]
fn play_runs_and_stops_at_the_end() {
    let editor = lobster_editor();
    let total = editor.mesh().instances.len() as u32;
    let mut harness = harness(editor);
    assert_eq!(harness.state().trama.playhead(), None);

    let start = 100.0;
    harness.input_mut().time = Some(start);
    harness.get_by_label(tr("trama.play")).click();
    harness.step();
    assert_eq!(harness.state().trama.playhead(), Some(0));

    harness.input_mut().time = Some(start + 1.0);
    harness.step();
    let mid = harness
        .state()
        .trama
        .playhead()
        .expect("the playhead is some during playback");
    assert!(mid < total, "playhead {mid} past total {total}");
    assert!(mid > 0, "playhead did not advance after one second");

    harness.input_mut().time = Some(start + 10.5);
    harness.step();
    assert_eq!(harness.state().trama.playhead(), None);
}

fn group_starts(editor: &Editor) -> Vec<u32> {
    let mesh = editor.mesh();
    let mut starts = Vec::new();
    let mut previous: Option<[u8; 3]> = None;
    for span in &mesh.spans {
        let rgb = mesh
            .instances
            .get(span.first)
            .map(|instance| [instance.rgba[0], instance.rgba[1], instance.rgba[2]]);
        if previous != rgb {
            starts.push(span.first as u32);
            previous = rgb;
        }
    }
    starts
}

#[test]
fn previous_and_next_color_move_to_group_boundaries() {
    let editor = lobster_editor();
    let starts = group_starts(&editor);
    assert!(
        starts.len() >= 2,
        "lobster has several colour groups: {starts:?}"
    );
    let last = *starts.last().unwrap();
    let before_last = starts[starts.len() - 2];

    let mut harness = harness(editor);
    // From the end, previous goes to the start of the last colour group.
    harness.get_by_label(tr("trama.prev_color")).click();
    harness.run();
    assert_eq!(harness.state().trama.playhead(), Some(last));

    // Previous again, from that group start, goes to the one before.
    harness.get_by_label(tr("trama.prev_color")).click();
    harness.run();
    assert_eq!(harness.state().trama.playhead(), Some(before_last));

    // Next goes back to the start of the next group.
    harness.get_by_label(tr("trama.next_color")).click();
    harness.run();
    assert_eq!(harness.state().trama.playhead(), Some(last));

    // Next from the last group reaches the end.
    harness.get_by_label(tr("trama.next_color")).click();
    harness.run();
    assert_eq!(harness.state().trama.playhead(), None);
}
