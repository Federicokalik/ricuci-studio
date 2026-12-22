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
use ricuci_app::format;
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::trama::{self, TramaState};
use ricuci_doc::{
    Command, Object, ObjectBody, ObjectId, Shape, StitchKind, StitchSpec, Thread, Vec2,
};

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

/// `count` equal squares, red and blue in turn.
fn squares(count: usize) -> (Editor, Vec<ObjectId>) {
    let mut editor = Editor::new();
    let ids = editor.document().new_ids(count);
    let objects = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let at = Vec2::new((i % 60) as f64 - 30.0, (i / 60) as f64 - 30.0);
            let colour = if i % 2 == 0 { 0x00C8_0000 } else { 0x0000_00C8 };
            Object {
                id,
                name: format!("q{i}"),
                thread: Some(Thread::rgb(colour)),
                body: ObjectBody::shape(
                    Shape::rect(at, at + Vec2::new(0.8, 0.8)),
                    StitchSpec::default_for(StitchKind::Running),
                ),
            }
        })
        .collect();
    editor
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
    editor.refresh();
    (editor, ids)
}

#[test]
fn thousands_of_blocks_are_one_strip_that_selects_the_one_under_the_pointer() {
    let count = 2_400;
    let (editor, ids) = squares(count);
    assert_eq!(editor.mesh().spans.len(), count);
    let mut harness = harness(editor);
    // One node for all, which tells how many they are.
    let name = tr_args("trama.strip", &[("count", &format::count(count))]);
    let rect = harness.get_by_label(&name).rect();
    assert_eq!(harness.query_all_by_label_contains("q").count(), 0);

    // The first, the one in the middle and the last.
    for (fraction, expected) in [(0.0002, 0), (0.500_1, count / 2), (0.9999, count - 1)] {
        let pos = egui::pos2(rect.left() + rect.width() * fraction, rect.center().y);
        for pressed in [true, false] {
            harness.event(egui::Event::PointerMoved(pos));
            harness.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.step();
        }
        harness.run();
        let selection = harness.state().editor.selection();
        assert_eq!(selection.len(), 1);
        let index = ids.iter().position(|id| *id == selection[0]).unwrap();
        assert!(index.abs_diff(expected) <= 1, "{index}, not {expected}");
    }

    // The colour buttons stop at every block: each is a colour group.
    let spans: Vec<u32> = harness.state().editor.mesh().spans[count - 3..]
        .iter()
        .map(|span| u32::try_from(span.first).unwrap())
        .collect();
    harness.state_mut().trama = TramaState::default();
    harness.run();
    for &first in spans.iter().rev() {
        harness.get_by_label(tr("trama.prev_color")).click();
        harness.run();
        assert_eq!(harness.state().trama.playhead(), Some(first));
    }
    for &first in &spans[1..] {
        harness.get_by_label(tr("trama.next_color")).click();
        harness.run();
        assert_eq!(harness.state().trama.playhead(), Some(first));
    }
}
