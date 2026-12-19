// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the shell of P5: header, tool bar, panels, command
//! palette and the unsaved-changes modal (ADR 0015).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::editor::{Mode, PanelStyle, Tool};
use ricuci_app::i18n::tr;
use ricuci_app::theme;
use ricuci_app::view::ViewMode;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    Command, CommandKind, Object, ObjectBody, ObjectId, Shape, StitchKind, StitchSpec, Thread, Vec2,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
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

fn is_selected(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn simple_shows_named_tools_without_expert_ones() {
    let harness = harness();
    assert_eq!(harness.state().editor().mode, Mode::Simple);
    for name in [
        tr("tool.select"),
        tr("tool.pan"),
        tr("tool.line"),
        tr("tool.column"),
        tr("tool.fill"),
        tr("tool.shapes"),
    ] {
        harness.get_by_label(name);
    }
    assert!(harness.query_by_label(tr("tool.nodes")).is_none());
    assert!(harness.query_by_label(tr("tool.measure")).is_none());
    assert!(harness.query_by_label(tr("panel.sequence")).is_none());
}

#[test]
fn expert_shows_nodes_measure_and_the_sequence_tab() {
    let mut harness = harness();
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    assert_eq!(harness.state().editor().mode, Mode::Expert);
    harness.get_by_label("Nodi (A)");
    harness.get_by_label("Misura (M)");
    harness.get_by_label(tr("panel.sequence"));
    harness.get_by_label(tr("panel.properties"));
}

#[test]
fn shift_e_and_the_button_change_mode_and_expert_tools_fall_back() {
    let mut harness = harness();
    harness.key_press_modifiers(Modifiers::SHIFT, Key::E);
    harness.run();
    assert_eq!(harness.state().editor().mode, Mode::Expert);

    harness.get_by_label("Nodi (A)").click();
    harness.run();
    assert_eq!(harness.state().editor().tool, Tool::Nodes);

    harness.get_by_label(tr("header.mode_simple")).click();
    harness.run();
    assert_eq!(harness.state().editor().mode, Mode::Simple);
    assert_eq!(harness.state().editor().tool, Tool::Select);
}

#[test]
fn panels_switch_between_docked_and_floating_with_glass_cards() {
    let mut harness = harness();
    assert_eq!(harness.state().editor().panels, PanelStyle::Docked);
    assert!(is_selected(&harness, tr("header.panels_docked")));
    assert!(!is_selected(&harness, tr("header.panels_floating")));

    harness.get_by_label(tr("header.panels_floating")).click();
    harness.run();
    assert_eq!(harness.state().editor().panels, PanelStyle::Floating);
    assert!(is_selected(&harness, tr("header.panels_floating")));
    assert!(!is_selected(&harness, tr("header.panels_docked")));

    let has_glass = harness.output().shapes.iter().any(|clipped| {
        let mut stack = vec![&clipped.shape];
        while let Some(shape) = stack.pop() {
            match shape {
                egui::Shape::Rect(rect) => {
                    if rect.fill == theme::LIGHT.glass || rect.fill == theme::DARK.glass {
                        return true;
                    }
                }
                egui::Shape::Vec(shapes) => stack.extend(shapes.iter()),
                _ => {}
            }
        }
        false
    });
    assert!(has_glass, "a floating card paints the glass backdrop");

    harness.get_by_label(tr("header.panels_docked")).click();
    harness.run();
    assert_eq!(harness.state().editor().panels, PanelStyle::Docked);
}

#[test]
fn ctrl_k_opens_the_palette_and_punti_enter_switches_the_view() {
    let mut harness = harness();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness.get_by_label(tr("command.search"));
    harness
        .get_by_label(tr("command.search"))
        .type_text("punti");
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(harness.state().view(), ViewMode::Stitches);
    assert!(harness.query_by_label(tr("command.search")).is_none());

    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness.get_by_label(tr("command.search"));
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("command.search")).is_none());
}

fn canvas_rect(harness: &Harness<'static, RicuciApp>) -> egui::Rect {
    harness
        .get_by_label(&ricuci_app::canvas::canvas_label(
            ricuci_app::canvas::DEFAULT_HOOP_MM,
        ))
        .rect()
}

#[test]
fn docked_and_floating_layouts_follow_the_mockup_measures() {
    let mut harness = harness();
    let simple = canvas_rect(&harness);
    let tool = harness.get_by_label(tr("tool.select")).rect();
    assert!((tool.width() - 66.0).abs() < 1.0, "tool 66: {tool:?}");
    assert!((tool.height() - 54.0).abs() < 1.0, "tool 54: {tool:?}");

    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    let expert = canvas_rect(&harness);
    assert!(
        (simple.left() - expert.left() - 24.0).abs() < 2.0,
        "tools 80 in Simple, 56 in Expert: {simple:?} {expert:?}"
    );
    assert!((simple.top() - expert.top()).abs() < 1.0);
    let tool = harness.get_by_label("Seleziona (V)").rect();
    assert!((tool.width() - 42.0).abs() < 1.0, "tool 42: {tool:?}");
    assert!((tool.height() - 40.0).abs() < 1.0, "tool 40: {tool:?}");

    harness.get_by_label(tr("header.panels_floating")).click();
    harness.run();
    let floating = canvas_rect(&harness);
    assert!(
        (floating.left() - (expert.left() - 56.0)).abs() < 2.0,
        "floating starts left of the tools: {floating:?} {expert:?}"
    );
    assert!(
        (floating.top() - (expert.top() - 52.0)).abs() < 2.0,
        "header 52: {floating:?} {expert:?}"
    );
    assert!(
        (floating.right() - (expert.right() + 340.0)).abs() < 2.0,
        "right panel 340: {floating:?} {expert:?}"
    );
    assert!(
        (floating.bottom() - (expert.bottom() + 156.0)).abs() < 2.0,
        "trama 128 + status 28: {floating:?} {expert:?}"
    );
}

#[test]
fn palette_shows_disabled_actions_with_their_reason() {
    let mut harness = harness();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness.get_by_label(tr("command.search")).click();
    harness.run();
    harness
        .get_by_label(tr("command.search"))
        .type_text("incolla");
    harness.run();
    harness.get_by_label(tr("command.reason_empty_clipboard"));
    let node = harness.get_by_label(tr("command.paste"));
    assert!(node.accesskit_node().is_disabled());
    harness.key_press(Key::Escape);
    harness.run();
}

#[test]
fn undo_and_redo_are_off_without_steps() {
    let harness = harness();
    for label in [tr("header.undo"), tr("header.redo")] {
        let node = harness.get_by_label(label);
        assert!(node.accesskit_node().is_disabled(), "{label} is off");
    }
}

#[test]
fn new_on_a_dirty_document_asks_before_discarding() {
    use ricuci_doc::Command;

    let mut harness = harness();
    harness
        .state_mut()
        .open_bytes("lobster.pes", &corpus("lobster.pes"))
        .unwrap();
    harness.run();
    let id = harness.state().editor().document().objects[0].id;
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::RemoveObjects { ids: vec![id] })
        .unwrap();
    harness.run();
    assert!(harness.state().editor().is_dirty());

    harness.get_by_label(tr("file.new")).click();
    harness.run();
    harness.get_by_label(tr("message.unsaved_title"));
    harness.get_by_label(tr("message.unsaved_save_name"));
    harness.get_by_label(tr("message.unsaved_discard"));
    harness.get_by_label(tr("message.unsaved_cancel_name"));

    harness
        .get_by_label(tr("message.unsaved_cancel_name"))
        .click();
    harness.run();
    assert!(
        harness
            .query_by_label(tr("message.unsaved_title"))
            .is_none()
    );
    assert_eq!(harness.state().document_name(), "lobster");
}

#[test]
fn discarding_the_changes_starts_a_new_document() {
    use ricuci_doc::Command;

    let mut harness = harness();
    harness
        .state_mut()
        .open_bytes("lobster.pes", &corpus("lobster.pes"))
        .unwrap();
    harness.run();
    let id = harness.state().editor().document().objects[0].id;
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::RemoveObjects { ids: vec![id] })
        .unwrap();
    harness.run();

    harness.get_by_label(tr("file.new")).click();
    harness.run();
    // The dialog stays open until the user chooses (bug found at the merge:
    // it closed on the frame it opened).
    for _ in 0..3 {
        harness.step();
    }
    harness.get_by_label(tr("message.unsaved_discard")).click();
    harness.run();
    assert!(
        harness
            .query_by_label(tr("message.unsaved_title"))
            .is_none()
    );
    assert!(harness.state().editor().document().objects.is_empty());
    assert!(!harness.state().editor().is_dirty());
}

#[test]
fn opening_a_file_keeps_the_mode_and_the_panels() {
    let mut harness = harness();
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    harness
        .state_mut()
        .open_bytes("lobster.pes", &corpus("lobster.pes"))
        .unwrap();
    harness.run();
    assert_eq!(harness.state().editor().mode, Mode::Expert);
}

#[test]
fn optimize_order_does_not_bring_an_overlapping_object_on_top() {
    let mut harness = harness();
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    let ids = harness.state().editor().document().new_ids(4);
    let fill = |id: ObjectId, name: &str, min: (f64, f64), max: (f64, f64), rgb: u32| Object {
        id,
        name: name.to_owned(),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::shape(
            Shape::rect(Vec2::new(min.0, min.1), Vec2::new(max.0, max.1)),
            StitchSpec::default_for(StitchKind::Fill),
        ),
    };
    let red = 0x00C0_392B;
    let blue = 0x001F_4E79;
    let objects = vec![
        fill(ids[0], "A", (-40.0, -5.0), (-30.0, 5.0), red),
        fill(ids[1], "B", (-10.0, -5.0), (0.0, 5.0), blue),
        fill(ids[2], "C", (-5.0, -5.0), (5.0, 5.0), red),
        fill(ids[3], "D", (20.0, -5.0), (30.0, 5.0), blue),
    ];
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
    let expected = ricuci_doc::order::optimal_order(harness.state().editor().document());
    harness.run();
    harness.get_by_label(tr("panel.sequence")).click();
    harness.run();
    harness.get_by_label(tr("sequence.optimize")).click();
    harness.run();

    let after: Vec<ObjectId> = harness
        .state()
        .editor()
        .document()
        .objects
        .iter()
        .map(|object| object.id)
        .collect();
    assert_eq!(after, expected);
    let position = |id: ObjectId| after.iter().position(|other| *other == id).unwrap();
    assert!(
        position(ids[1]) < position(ids[2]),
        "B stays below the overlapping C: {after:?}"
    );
    assert_eq!(
        harness.state().editor().undo_kind(),
        Some(CommandKind::Reorder)
    );
}
