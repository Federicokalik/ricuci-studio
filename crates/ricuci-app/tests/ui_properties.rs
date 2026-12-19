// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the P5 proprietà panel and Sequenza tab (ADR 0015).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::editor::{Editor, Mode, NodeRef, Tool};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::threads;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    Command, CommandKind, Contour, ContourRole, FillParams, NodeKind, Object, ObjectBody, ObjectId,
    Shape, StitchKind, StitchSpec, Thread, Vec2,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 1300.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

fn add_object(harness: &mut Harness<'static, RicuciApp>, mut object: Object) -> ObjectId {
    let editor = harness.state_mut().editor_mut();
    let id = editor.document().new_ids(1)[0];
    object.id = id;
    let index = editor.document().objects.len();
    editor
        .execute(Command::AddObjects {
            index,
            objects: vec![object],
        })
        .unwrap();
    id
}

fn shape_object(name: &str, shape: Shape, stitch: StitchSpec, thread: Option<Thread>) -> Object {
    Object {
        id: ObjectId(0),
        name: name.to_owned(),
        thread,
        body: ObjectBody::Shape {
            shape,
            stitch,
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    }
}

fn rect(min: (f64, f64), max: (f64, f64)) -> Shape {
    Shape::rect(Vec2::new(min.0, min.1), Vec2::new(max.0, max.1))
}

fn open_line() -> Shape {
    Shape {
        nodes: vec![
            ricuci_doc::Node::new(Vec2::new(-10.0, 0.0), ricuci_doc::NodeKind::Auto),
            ricuci_doc::Node::new(Vec2::new(10.0, 0.0), ricuci_doc::NodeKind::Auto),
        ],
        closed: false,
    }
}

fn click_row(harness: &Harness<'static, RicuciApp>, label: &str, modifiers: Modifiers) {
    let node = harness
        .get_all_by_label(label)
        .max_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .unwrap();
    if modifiers.any() {
        node.click_modifiers(modifiers);
    } else {
        node.click();
    }
}

fn select(harness: &mut Harness<'static, RicuciApp>, ids: Vec<ObjectId>) {
    harness.state_mut().editor_mut().set_selection(ids);
    harness.run();
}

fn switch_expert(harness: &mut Harness<'static, RicuciApp>) {
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    assert_eq!(harness.state().editor().mode, Mode::Expert);
}

fn set_field(harness: &mut Harness<'static, RicuciApp>, label: &str, text: &str) {
    harness.get_by_label(label).click();
    harness.run();
    harness.get_by_label(label).type_text(text);
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
}

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn shape_of(editor: &Editor, id: ObjectId) -> (Shape, StitchSpec) {
    match &editor.document().object(id).unwrap().body {
        ObjectBody::Shape { shape, stitch, .. } => (shape.clone(), *stitch),
        _ => panic!("object {id:?} is not a shape"),
    }
}

#[test]
fn empty_state_shows_hoop_thread_and_sets_the_hoop_in_one_step() {
    let mut harness = harness();
    harness.get_by_label(tr("props.empty_hoop_cap"));
    harness.get_by_label(tr("props.empty_hoop_title"));
    harness.get_by_label(tr("props.new_thread"));
    harness.get_by_label(tr("props.hoop"));

    // The palette of new objects changes the editor's thread, not the doc.
    harness.get_by_label(threads::name(4)).click();
    harness.run();
    assert_eq!(
        harness.state().editor().new_thread,
        threads::thread(4),
        "new object thread"
    );

    set_field(&mut harness, tr("props.hoop_width"), "150");
    assert!(approx(harness.state().hoop_mm()[0], 150.0));
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Hoop));
    assert_eq!(editor.undo(), Some(CommandKind::Hoop));
    assert!(approx(harness.state().hoop_mm()[0], 100.0));
}

#[test]
fn fill_attributes_change_with_one_undo_step_each() {
    let mut harness = harness();
    let id = add_object(
        &mut harness,
        shape_object(
            "Rettangolo 1",
            rect((-15.0, -10.0), (15.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(1)),
        ),
    );
    select(&mut harness, vec![id]);
    harness.get_by_label(&tr_args(
        "props.object_index",
        &[("index", "1"), ("total", "1")],
    ));
    assert!(harness.query_by_label("—").is_none());

    // Thread: one step.
    harness.get_by_label(threads::name(0)).click();
    harness.run();
    let editor = harness.state_mut().editor_mut();
    assert_eq!(
        editor
            .document()
            .object(id)
            .unwrap()
            .thread
            .as_ref()
            .map(|t| t.rgb),
        Some(threads::rgb(0))
    );
    assert_eq!(editor.undo_kind(), Some(CommandKind::Thread));
    assert_eq!(editor.undo(), Some(CommandKind::Thread));
    assert_eq!(
        editor
            .document()
            .object(id)
            .unwrap()
            .thread
            .as_ref()
            .map(|t| t.rgb),
        Some(threads::rgb(1))
    );

    // Stitch type: Satin gives profile 0 with the current Quality.
    harness.get_by_label(tr("stitch.satin")).click();
    harness.run();
    let (_, stitch) = shape_of(harness.state().editor(), id);
    assert_eq!(stitch.kind(), StitchKind::Satin);
    match stitch {
        StitchSpec::Satin(params) => {
            assert!(approx(params.width, 2.0));
            assert!(approx(params.density, 4.5));
        }
        other => panic!("expected satin, got {other:?}"),
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));
    let (_, stitch) = shape_of(harness.state().editor(), id);
    assert_eq!(stitch.kind(), StitchKind::Fill);
    harness.run();

    // Quality Dense multiplies the fill density by 1.15.
    harness.get_by_label(tr("props.quality_dense")).click();
    harness.run();
    let (_, stitch) = shape_of(harness.state().editor(), id);
    match stitch {
        StitchSpec::Fill(params) => assert!(approx(params.density, 4.5 * 1.15)),
        other => panic!("expected fill, got {other:?}"),
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Quality));
    assert_eq!(editor.undo(), Some(CommandKind::Quality));
    let (_, stitch) = shape_of(harness.state().editor(), id);
    match stitch {
        StitchSpec::Fill(params) => assert!(approx(params.density, 4.5)),
        other => panic!("expected fill, got {other:?}"),
    }
    harness.run();

    // X moves the selection: Move.
    let before_x = harness.state().editor().document().clone();
    set_field(&mut harness, tr("props.x"), "5");
    let bounds = harness
        .state()
        .editor()
        .document()
        .bounds_of(&[id])
        .unwrap();
    assert!(approx(bounds.center().x, 5.0), "{bounds:?}");
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Move));
    assert_eq!(editor.undo(), Some(CommandKind::Move));
    assert_eq!(harness.state().editor().document(), &before_x);
    harness.run();

    // L scales about the centre: Scale.
    let before_l = harness.state().editor().document().clone();
    set_field(&mut harness, tr("props.width"), "40");
    let bounds = harness
        .state()
        .editor()
        .document()
        .bounds_of(&[id])
        .unwrap();
    assert!(approx(bounds.width(), 40.0), "{bounds:?}");
    assert!(approx(bounds.height(), 20.0), "{bounds:?}");
    assert!(approx(bounds.center().x, 0.0), "{bounds:?}");
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Scale));
    assert_eq!(editor.undo(), Some(CommandKind::Scale));
    assert_eq!(harness.state().editor().document(), &before_l);
    harness.run();

    // Name: one Rename step when the field is confirmed.
    let before_name = harness.state().editor().document().clone();
    harness.get_by_label(tr("props.name")).click();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
    harness
        .get_by_label(tr("props.name"))
        .type_text("Nuovo nome");
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(
        harness.state().editor().document().object(id).unwrap().name,
        "Nuovo nome"
    );
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Rename));
    assert_eq!(editor.undo(), Some(CommandKind::Rename));
    assert_eq!(harness.state().editor().document(), &before_name);
}

#[test]
fn fill_is_off_on_an_open_shape_with_its_reason() {
    let mut harness = harness();
    let id = add_object(
        &mut harness,
        shape_object(
            "Linea 1",
            open_line(),
            StitchSpec::default_for(StitchKind::Running),
            Some(threads::thread(0)),
        ),
    );
    select(&mut harness, vec![id]);
    let fill = harness.get_by_label(tr("stitch.fill"));
    assert!(fill.accesskit_node().is_disabled());
    harness.get_by_label(tr("props.fill_open_reason"));
    // Corsa and Satin stay available.
    assert!(
        !harness
            .get_by_label(tr("stitch.satin"))
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn expert_angle_passes_and_column_width() {
    // Angle of a fill.
    let mut fill_harness = harness();
    let fill_id = add_object(
        &mut fill_harness,
        shape_object(
            "Rettangolo 1",
            rect((-15.0, -10.0), (15.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(0)),
        ),
    );
    select(&mut fill_harness, vec![fill_id]);
    switch_expert(&mut fill_harness);
    fill_harness.get_by_label(tr("props.angle_plus")).click();
    fill_harness.run();
    let (_, stitch) = shape_of(fill_harness.state().editor(), fill_id);
    match stitch {
        StitchSpec::Fill(params) => assert!(approx(params.angle_deg, 50.0)),
        other => panic!("expected fill, got {other:?}"),
    }
    let editor = fill_harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));

    // Passes 3 on a running line.
    let mut run_harness = harness();
    let run_id = add_object(
        &mut run_harness,
        shape_object(
            "Linea 1",
            open_line(),
            StitchSpec::default_for(StitchKind::Running),
            Some(threads::thread(0)),
        ),
    );
    select(&mut run_harness, vec![run_id]);
    switch_expert(&mut run_harness);
    run_harness.get_by_label(tr("props.passes_3")).click();
    run_harness.run();
    let (_, stitch) = shape_of(run_harness.state().editor(), run_id);
    match stitch {
        StitchSpec::Running(params) => assert_eq!(params.passes, 3),
        other => panic!("expected running, got {other:?}"),
    }
    let editor = run_harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));

    // Column width of a satin, with the warning above 7 mm.
    let mut satin_harness = harness();
    let satin_id = add_object(
        &mut satin_harness,
        shape_object(
            "Colonna 1",
            open_line(),
            StitchSpec::default_for(StitchKind::Satin),
            Some(threads::thread(0)),
        ),
    );
    select(&mut satin_harness, vec![satin_id]);
    switch_expert(&mut satin_harness);
    assert!(
        satin_harness
            .query_by_label(tr("props.column_width_warning"))
            .is_none()
    );
    satin_harness
        .get_by_label(tr("props.column_width"))
        .set_value_accesskit(8.0);
    satin_harness.run();
    let (_, stitch) = shape_of(satin_harness.state().editor(), satin_id);
    match stitch {
        StitchSpec::Satin(params) => assert!(approx(params.width, 8.0), "{:?}", params.width),
        other => panic!("expected satin, got {other:?}"),
    }
    satin_harness.get_by_label(tr("props.column_width_warning"));
    let editor = satin_harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));
    let (_, stitch) = shape_of(satin_harness.state().editor(), satin_id);
    match stitch {
        StitchSpec::Satin(params) => assert!(approx(params.width, 2.0)),
        other => panic!("expected satin, got {other:?}"),
    }
    satin_harness.run();

    // A click on the slider track is also one step, committed on release.
    satin_harness.get_by_label(tr("props.column_width")).click();
    satin_harness.run();
    assert!(!satin_harness.state().editor().in_preview());
    assert_eq!(
        satin_harness.state().editor().undo_kind(),
        Some(CommandKind::Stitch)
    );
}

#[test]
fn expert_switches_and_pull_compensation_are_direct_steps() {
    let mut harness = harness();
    let id = add_object(
        &mut harness,
        shape_object(
            "Rettangolo 1",
            rect((-15.0, -10.0), (15.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(0)),
        ),
    );
    select(&mut harness, vec![id]);
    switch_expert(&mut harness);

    harness.get_by_label(tr("props.underlay")).click();
    harness.run();
    let (_, stitch) = shape_of(harness.state().editor(), id);
    match stitch {
        StitchSpec::Fill(params) => assert!(!params.underlay),
        other => panic!("expected fill, got {other:?}"),
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));
    harness.run();

    harness.get_by_label(tr("props.pull_up")).click();
    harness.run();
    let (_, stitch) = shape_of(harness.state().editor(), id);
    match stitch {
        StitchSpec::Fill(params) => assert!(approx(params.pull_comp, 0.05)),
        other => panic!("expected fill, got {other:?}"),
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));
}

#[test]
fn node_kind_follows_the_nodes_tool_and_the_chosen_node() {
    let mut harness = harness();
    let id = add_object(
        &mut harness,
        shape_object(
            "Linea 1",
            open_line(),
            StitchSpec::default_for(StitchKind::Running),
            Some(threads::thread(0)),
        ),
    );
    select(&mut harness, vec![id]);
    switch_expert(&mut harness);
    harness.state_mut().editor_mut().tool = Tool::Nodes;
    harness
        .state_mut()
        .editor_mut()
        .set_selected_node(Some(NodeRef {
            object: id,
            contour: None,
            index: 1,
        }));
    harness.run();
    harness.get_by_label(&tr_args("props.node", &[("index", "2")]));
    let expected = {
        let (shape, _) = shape_of(harness.state().editor(), id);
        shape.handles(1).unwrap()
    };
    harness.get_by_label(tr("props.node_curve")).click();
    harness.run();
    let (shape, _) = shape_of(harness.state().editor(), id);
    assert_eq!(
        shape.nodes[1].kind,
        NodeKind::Curve {
            handle_in: expected.0,
            handle_out: expected.1,
        }
    );
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::EditNodes));
    assert_eq!(editor.undo(), Some(CommandKind::EditNodes));
    let (shape, _) = shape_of(harness.state().editor(), id);
    assert_eq!(shape.nodes[1].kind, NodeKind::Auto);
}

#[test]
fn mixed_threads_show_a_dash_and_one_click_changes_all() {
    let mut harness = harness();
    let a = add_object(
        &mut harness,
        shape_object(
            "Rettangolo 1",
            rect((-15.0, -10.0), (-5.0, 10.0)),
            StitchSpec::Fill(FillParams::default()),
            Some(threads::thread(0)),
        ),
    );
    let b = add_object(
        &mut harness,
        shape_object(
            "Rettangolo 2",
            rect((5.0, -10.0), (15.0, 10.0)),
            StitchSpec::Fill(FillParams::default()),
            Some(threads::thread(6)),
        ),
    );
    select(&mut harness, vec![a, b]);
    harness.get_by_label("—");
    harness.get_by_label(threads::name(1)).click();
    harness.run();
    for id in [a, b] {
        assert_eq!(
            harness
                .state()
                .editor()
                .document()
                .object(id)
                .unwrap()
                .thread
                .as_ref()
                .map(|t| t.rgb),
            Some(threads::rgb(1))
        );
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Thread));
    assert_eq!(editor.undo(), Some(CommandKind::Thread));
    assert_eq!(
        editor
            .document()
            .object(a)
            .unwrap()
            .thread
            .as_ref()
            .map(|t| t.rgb),
        Some(threads::rgb(0))
    );
    assert_eq!(
        editor
            .document()
            .object(b)
            .unwrap()
            .thread
            .as_ref()
            .map(|t| t.rgb),
        Some(threads::rgb(6))
    );
}

#[test]
fn refused_fill_shows_the_error_box() {
    let mut harness = harness();
    let shape = Shape {
        nodes: [(-20.0, -20.0), (0.0, 0.0), (20.0, 20.0)]
            .into_iter()
            .map(|(x, y)| ricuci_doc::Node::new(Vec2::new(x, y), ricuci_doc::NodeKind::Corner))
            .collect(),
        closed: true,
    };
    let id = add_object(
        &mut harness,
        shape_object(
            "Riempimento 1",
            shape,
            StitchSpec::Fill(FillParams {
                angle_deg: 0.0,
                ..FillParams::default()
            }),
            Some(threads::thread(0)),
        ),
    );
    select(&mut harness, vec![id]);
    assert!(harness.state().editor().stitch_error(id).is_some());
    harness.get_by_label(tr("props.error_empty"));
}

#[test]
fn sequence_optimizes_moves_and_selects_rows() {
    let mut harness = harness();
    let a = add_object(
        &mut harness,
        shape_object(
            "A",
            rect((-30.0, -10.0), (-20.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(0)),
        ),
    );
    let b = add_object(
        &mut harness,
        shape_object(
            "B",
            rect((-5.0, -10.0), (5.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(6)),
        ),
    );
    let c = add_object(
        &mut harness,
        shape_object(
            "C",
            rect((20.0, -10.0), (30.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(0)),
        ),
    );
    select(&mut harness, vec![]);
    switch_expert(&mut harness);
    harness.get_by_label(tr("panel.sequence")).click();
    harness.run();
    harness.get_by_label(&tr_args(
        "sequence.summary",
        &[("objects", "3"), ("changes", "2")],
    ));
    harness.get_by_label("Colore 1 · Corallo");
    harness.get_by_label("Colore 2 · Blu notte");
    harness.get_by_label("Colore 3 · Corallo");

    // Clicking a row selects it; Shift adds. The Trama also names its blocks
    // with the object name, so take the sequence row in the right panel.
    click_row(&harness, "B", Modifiers::NONE);
    harness.run();
    assert_eq!(harness.state().editor().selection(), &[b]);
    click_row(&harness, "A", Modifiers::SHIFT);
    harness.run();
    assert_eq!(harness.state().editor().selection(), &[b, a]);

    // Move after swaps A with B.
    let down = tr_args("sequence.move_down_name", &[("name", "A")]);
    harness.get_by_label(&down).click();
    harness.run();
    let order: Vec<ObjectId> = harness
        .state()
        .editor()
        .document()
        .objects
        .iter()
        .map(|o| o.id)
        .collect();
    assert_eq!(order, [b, a, c]);
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Reorder));
    assert_eq!(editor.undo(), Some(CommandKind::Reorder));
    assert_eq!(
        harness
            .state()
            .editor()
            .document()
            .objects
            .iter()
            .map(|o| o.id)
            .collect::<Vec<_>>(),
        [a, b, c]
    );
    harness.run();

    // Optimize groups the threads: A and C first, then B.
    harness.get_by_label(tr("sequence.optimize")).click();
    harness.run();
    let order: Vec<ObjectId> = harness
        .state()
        .editor()
        .document()
        .objects
        .iter()
        .map(|o| o.id)
        .collect();
    assert_eq!(order, [a, c, b]);
    harness.get_by_label(&tr_args(
        "sequence.summary",
        &[("objects", "3"), ("changes", "1")],
    ));
    assert!(
        harness
            .get_by_label(tr("sequence.optimize"))
            .accesskit_node()
            .is_disabled()
    );
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Reorder));
    assert_eq!(editor.undo(), Some(CommandKind::Reorder));
    assert_eq!(
        harness
            .state()
            .editor()
            .document()
            .objects
            .iter()
            .map(|o| o.id)
            .collect::<Vec<_>>(),
        [a, b, c]
    );
}

/// Found in the live run: in Esperto a slider row with a long unit
/// («4,50 linee/mm») was wider than the panel and pushed it under the canvas.
#[test]
fn expert_properties_of_every_stitch_kind_fit_in_the_panel() {
    let cases = [
        (StitchKind::Running, open_line()),
        (StitchKind::Satin, open_line()),
        (StitchKind::Fill, rect((-20.0, -15.0), (20.0, 15.0))),
    ];
    for (kind, shape) in cases {
        let bootstrap = egui::Context::default();
        let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1280.0, 800.0))
            .with_max_steps(32)
            .with_context_setup(RicuciApp::install)
            .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
        harness.run();
        let id = add_object(
            &mut harness,
            shape_object("O", shape, StitchSpec::default_for(kind), None),
        );
        harness.state_mut().editor_mut().set_selection(vec![id]);
        harness.state_mut().editor_mut().mode = Mode::Expert;
        harness.run();

        let right_edge = harness
            .root()
            .children_recursive()
            .filter_map(|n| n.accesskit_node().bounding_box())
            .map(|b| b.x1)
            .fold(0.0_f64, f64::max);
        assert!(
            right_edge <= 1280.0,
            "{kind:?}: a control ends at {right_edge}"
        );
        let canvas = harness
            .root()
            .children_recursive()
            .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Canvas)
            .and_then(|n| n.accesskit_node().bounding_box())
            .unwrap();
        assert!(
            canvas.x1 <= 1280.0 - 340.0,
            "{kind:?}: the canvas reaches {} under the panel",
            canvas.x1
        );
    }
}

fn ring_object(name: &str, thread: Thread) -> Object {
    Object {
        id: ObjectId(0),
        name: name.to_owned(),
        thread: Some(thread),
        body: ObjectBody::Shape {
            shape: Shape::rect(Vec2::new(-20.0, -20.0), Vec2::new(20.0, 20.0)),
            stitch: StitchSpec::default_for(StitchKind::Fill),
            contours: vec![Contour {
                shape: Shape::rect(Vec2::new(-8.0, -8.0), Vec2::new(8.0, 8.0)),
                role: ContourRole::Cut,
            }],
            knockouts: Vec::new(),
        },
    }
}

#[test]
fn satin_split_switch_turns_on_at_seven_millimetres_and_back_off() {
    let mut harness = harness();
    let id = add_object(
        &mut harness,
        shape_object(
            "Colonna 1",
            open_line(),
            StitchSpec::default_for(StitchKind::Satin),
            Some(threads::thread(0)),
        ),
    );
    select(&mut harness, vec![id]);
    switch_expert(&mut harness);

    harness.get_by_label(tr("props.split_long")).click();
    harness.run();
    let (_, stitch) = shape_of(harness.state().editor(), id);
    match stitch {
        StitchSpec::Satin(params) => {
            assert!(
                approx(params.split_mm.unwrap_or(0.0), 7.0),
                "{:?}",
                params.split_mm
            );
        }
        other => panic!("expected satin, got {other:?}"),
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));
    let (_, stitch) = shape_of(harness.state().editor(), id);
    match stitch {
        StitchSpec::Satin(params) => assert_eq!(params.split_mm, None),
        other => panic!("expected satin, got {other:?}"),
    }
    harness.run();

    harness.get_by_label(tr("props.split_long")).click();
    harness.run();
    harness
        .get_by_label(tr("props.split_over"))
        .set_value_accesskit(10.0);
    harness.run();
    let (_, stitch) = shape_of(harness.state().editor(), id);
    match stitch {
        StitchSpec::Satin(params) => {
            assert!(
                approx(params.split_mm.unwrap_or(0.0), 10.0),
                "{:?}",
                params.split_mm
            );
        }
        other => panic!("expected satin, got {other:?}"),
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Stitch));
    assert_eq!(editor.undo(), Some(CommandKind::Stitch));
}

#[test]
fn stitch_types_are_off_on_an_object_with_contours() {
    let mut harness = harness();
    let id = add_object(&mut harness, ring_object("Anello 1", threads::thread(0)));
    select(&mut harness, vec![id]);
    switch_expert(&mut harness);

    assert!(
        harness
            .get_by_label(tr("stitch.satin"))
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        harness
            .get_by_label(tr("stitch.running"))
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !harness
            .get_by_label(tr("stitch.fill"))
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label(tr("props.contours_fill_only"));
}

#[test]
fn node_kind_changes_on_a_contour() {
    let mut harness = harness();
    let id = add_object(&mut harness, ring_object("Anello 1", threads::thread(0)));
    select(&mut harness, vec![id]);
    switch_expert(&mut harness);
    harness.state_mut().editor_mut().tool = Tool::Nodes;
    harness
        .state_mut()
        .editor_mut()
        .set_selected_node(Some(NodeRef {
            object: id,
            contour: Some(0),
            index: 0,
        }));
    harness.run();
    harness.get_by_label(&tr_args("props.node", &[("index", "1")]));
    harness.get_by_label(tr("props.node_auto")).click();
    harness.run();

    let ObjectBody::Shape { contours, .. } =
        &harness.state().editor().document().object(id).unwrap().body
    else {
        panic!("expected a shape");
    };
    assert_eq!(contours[0].shape.nodes[0].kind, NodeKind::Auto);
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Contours));
    assert_eq!(editor.undo(), Some(CommandKind::Contours));
    let ObjectBody::Shape { contours, .. } = &editor.document().object(id).unwrap().body else {
        panic!("expected a shape");
    };
    assert_eq!(contours[0].shape.nodes[0].kind, NodeKind::Corner);
}

#[test]
fn multiple_selection_shows_merge_and_subtract_buttons_in_expert() {
    let mut harness = harness();
    let a = add_object(
        &mut harness,
        shape_object(
            "A",
            rect((-20.0, -10.0), (0.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(0)),
        ),
    );
    let b = add_object(
        &mut harness,
        shape_object(
            "B",
            rect((-10.0, -10.0), (10.0, 10.0)),
            StitchSpec::default_for(StitchKind::Fill),
            Some(threads::thread(1)),
        ),
    );
    select(&mut harness, vec![a, b]);
    assert!(harness.query_by_label(tr("command.merge")).is_none());
    switch_expert(&mut harness);

    let merge = harness.get_by_label(tr("command.merge"));
    assert!(!merge.accesskit_node().is_disabled());
    let subtract = harness.get_by_label(tr("command.subtract"));
    assert!(!subtract.accesskit_node().is_disabled());

    harness.get_by_label(tr("command.merge")).click();
    harness.run();
    assert_eq!(harness.state().editor().document().objects.len(), 1);
    assert_eq!(
        harness.state().editor().undo_kind(),
        Some(CommandKind::Merge)
    );
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Merge)
    );
    harness.run();

    select(&mut harness, vec![b, a]);
    harness.get_by_label(tr("command.subtract")).click();
    harness.run();
    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    let ObjectBody::Shape { contours, .. } = &editor.document().objects[0].body else {
        panic!("expected a shape");
    };
    assert_eq!(contours.len(), 1);
    assert_eq!(contours[0].role, ContourRole::Cut);
    assert_eq!(editor.undo_kind(), Some(CommandKind::Subtract));
}
