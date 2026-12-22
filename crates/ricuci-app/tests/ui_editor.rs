// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the P5 canvas tools: drawing, selection, transforms,
//! nodes and measure (ADR 0015).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::camera::ZOOM_100;
use ricuci_app::canvas::{self, DEFAULT_HOOP_MM};
use ricuci_app::editor::{Editor, Mode, NodeRef, ShapeKind, Tool};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::threads;
use ricuci_app::view::ViewMode;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::machine::Command as Machine;
use ricuci_doc::{
    Bounds, Command, CommandKind, ContourRole, Node, NodeKind, Object, ObjectBody, ObjectId, Shape,
    StitchKind, StitchSpec, Thread, Vec2,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

fn canvas_rect(harness: &Harness<'static, RicuciApp>) -> Rect {
    let name = canvas::canvas_label(DEFAULT_HOOP_MM);
    harness.get_by_label(&name).rect()
}

fn scale(harness: &Harness<'static, RicuciApp>) -> f32 {
    ZOOM_100 * harness.state().zoom_percent() / 100.0
}

/// Screen point of the model point `(x, y)` (mm) on the fitted hoop.
fn at(harness: &Harness<'static, RicuciApp>, viewport: Rect, x: f32, y: f32) -> Pos2 {
    let s = scale(harness);
    viewport.center() + egui::vec2(x * s, -y * s)
}

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}

fn click_with(harness: &mut Harness<'static, RicuciApp>, pos: Pos2, modifiers: Modifiers) {
    if modifiers.any() {
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run();
    }
    harness.hover_at(pos);
    harness.run();
    harness.event(button(pos, true, modifiers));
    harness.run();
    harness.event(button(pos, false, modifiers));
    harness.run();
    if modifiers.any() {
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run();
    }
}

fn click(harness: &mut Harness<'static, RicuciApp>, pos: Pos2) {
    click_with(harness, pos, Modifiers::NONE);
}

fn drag_with(
    harness: &mut Harness<'static, RicuciApp>,
    from: Pos2,
    to: Pos2,
    modifiers: Modifiers,
) {
    if modifiers.any() {
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run();
    }
    harness.hover_at(from);
    harness.run();
    harness.event(button(from, true, modifiers));
    harness.run();
    const STEPS: u32 = 4;
    for i in 1..=STEPS {
        let t = i as f32 / STEPS as f32;
        let p = from + (to - from) * t;
        harness.hover_at(p);
        harness.run();
    }
    harness.event(button(to, false, modifiers));
    harness.run();
    if modifiers.any() {
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run();
    }
}

fn drag(harness: &mut Harness<'static, RicuciApp>, from: Pos2, to: Pos2) {
    drag_with(harness, from, to, Modifiers::NONE);
}

fn set_tool(harness: &mut Harness<'static, RicuciApp>, tool: Tool) {
    harness.state_mut().editor_mut().tool = tool;
}

fn draw_rectangle(
    harness: &mut Harness<'static, RicuciApp>,
    viewport: Rect,
    from: (f32, f32),
    to: (f32, f32),
) {
    set_tool(harness, Tool::Shapes);
    harness.state_mut().editor_mut().shape_kind = ShapeKind::Rectangle;
    let a = at(harness, viewport, from.0, from.1);
    let b = at(harness, viewport, to.0, to.1);
    drag(harness, a, b);
}

fn draw_ellipse(
    harness: &mut Harness<'static, RicuciApp>,
    viewport: Rect,
    from: (f32, f32),
    to: (f32, f32),
) {
    set_tool(harness, Tool::Shapes);
    harness.state_mut().editor_mut().shape_kind = ShapeKind::Ellipse;
    let a = at(harness, viewport, from.0, from.1);
    let b = at(harness, viewport, to.0, to.1);
    drag(harness, a, b);
}

fn draw_line_clicks(
    harness: &mut Harness<'static, RicuciApp>,
    viewport: Rect,
    points: &[(f32, f32)],
) {
    set_tool(harness, Tool::Line);
    for &(x, y) in points {
        let p = at(harness, viewport, x, y);
        click(harness, p);
    }
    harness.key_press(Key::Enter);
    harness.run();
}

fn shape_of(editor: &Editor, index: usize) -> (Shape, StitchSpec) {
    match &editor.document().objects[index].body {
        ObjectBody::Shape { shape, stitch, .. } => (shape.clone(), *stitch),
        _ => panic!("object {index} is not a shape"),
    }
}

fn approx(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

fn approx_vec(a: Vec2, b: Vec2, tolerance: f64) -> bool {
    approx(a.x, b.x, tolerance) && approx(a.y, b.y, tolerance)
}

fn approx_bounds(bounds: Bounds, min: (f64, f64), max: (f64, f64), tolerance: f64) -> bool {
    approx(bounds.min.x, min.0, tolerance)
        && approx(bounds.min.y, min.1, tolerance)
        && approx(bounds.max.x, max.0, tolerance)
        && approx(bounds.max.y, max.1, tolerance)
}

#[test]
fn dod_draw_rectangle_ellipse_and_line_then_export_pes_and_dst() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);

    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    draw_ellipse(&mut harness, viewport, (5.0, 5.0), (35.0, 25.0));
    draw_line_clicks(
        &mut harness,
        viewport,
        &[(-35.0, -30.0), (-15.0, -10.0), (5.0, -30.0), (30.0, -15.0)],
    );

    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 3);
    let names: Vec<&str> = editor
        .document()
        .objects
        .iter()
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(names, ["Rettangolo 1", "Ellisse 2", "Linea 3"]);

    let (rect, rect_stitch) = shape_of(editor, 0);
    assert_eq!(rect.nodes.len(), 4);
    assert!(rect.closed);
    assert_eq!(rect_stitch.kind(), StitchKind::Fill);
    let (ellipse, ellipse_stitch) = shape_of(editor, 1);
    assert_eq!(ellipse.nodes.len(), 4);
    assert!(ellipse.closed);
    assert_eq!(ellipse_stitch.kind(), StitchKind::Fill);
    let (line, line_stitch) = shape_of(editor, 2);
    assert_eq!(line.nodes.len(), 4);
    assert!(!line.closed);
    assert!(line.nodes.iter().all(|n| n.kind == NodeKind::Auto));
    assert_eq!(line_stitch.kind(), StitchKind::Running);
    assert_eq!(editor.selection(), &[editor.document().objects[2].id]);

    let output = editor.output().clone();
    assert!(output.skipped.is_empty(), "{:?}", output.skipped);
    let needle_points: Vec<(i64, i64)> = output
        .design
        .records
        .iter()
        .filter(|r| r.command == Machine::Stitch)
        .map(|r| (r.x.round() as i64, r.y.round() as i64))
        .collect();
    assert!(
        needle_points.len() > 500,
        "{} stitches",
        needle_points.len()
    );

    for format in [ricuci_formats::Format::Pes, ricuci_formats::Format::Dst] {
        let written =
            ricuci_app::document::export(&output, format, "DoD", "20261219000000").unwrap();
        let read = ricuci_formats::read(format, &written.bytes).unwrap();
        let read_points: Vec<(i64, i64)> = read
            .records
            .iter()
            .filter(|r| r.command == Machine::Stitch)
            .map(|r| (r.x.round() as i64, r.y.round() as i64))
            .collect();
        assert_eq!(read_points, needle_points, "{format:?}");
    }
}

#[test]
fn undo_and_redo_after_each_drawing() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);

    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    assert_eq!(harness.state().editor().document().objects.len(), 1);
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Add)
    );
    assert!(harness.state().editor().document().objects.is_empty());
    assert_eq!(
        harness.state_mut().editor_mut().redo(),
        Some(CommandKind::Add)
    );
    assert_eq!(harness.state().editor().document().objects.len(), 1);

    draw_ellipse(&mut harness, viewport, (5.0, 5.0), (35.0, 25.0));
    assert_eq!(harness.state().editor().document().objects.len(), 2);
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Add)
    );
    assert_eq!(harness.state().editor().document().objects.len(), 1);
    assert_eq!(
        harness.state_mut().editor_mut().redo(),
        Some(CommandKind::Add)
    );
    assert_eq!(harness.state().editor().document().objects.len(), 2);

    draw_line_clicks(&mut harness, viewport, &[(-10.0, -30.0), (10.0, -20.0)]);
    assert_eq!(harness.state().editor().document().objects.len(), 3);
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Add)
    );
    assert_eq!(harness.state().editor().document().objects.len(), 2);
    assert_eq!(
        harness.state_mut().editor_mut().redo(),
        Some(CommandKind::Add)
    );
    assert_eq!(harness.state().editor().document().objects.len(), 3);
}

#[test]
fn ctrl_z_undoes_the_last_drawing_from_the_keyboard() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    assert_eq!(harness.state().editor().document().objects.len(), 1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert!(harness.state().editor().document().objects.is_empty());
}

#[test]
fn select_clicks_shift_clicks_and_marquee() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    draw_ellipse(&mut harness, viewport, (5.0, 5.0), (35.0, 25.0));
    let ids: Vec<_> = harness
        .state()
        .editor()
        .document()
        .objects
        .iter()
        .map(|o| o.id)
        .collect();
    set_tool(&mut harness, Tool::Select);

    // Click selects the object under the pointer.
    let rect_center = at(&harness, viewport, -20.0, 15.0);
    click(&mut harness, rect_center);
    assert_eq!(harness.state().editor().selection(), &[ids[0]]);

    // Shift click adds, another shift click removes.
    let ellipse_center = at(&harness, viewport, 20.0, 15.0);
    click_with(&mut harness, ellipse_center, Modifiers::SHIFT);
    assert_eq!(harness.state().editor().selection(), &[ids[0], ids[1]]);
    click_with(&mut harness, ellipse_center, Modifiers::SHIFT);
    assert_eq!(harness.state().editor().selection(), &[ids[0]]);

    // Click on empty clears.
    let empty = at(&harness, viewport, 0.0, -35.0);
    click(&mut harness, empty);
    assert!(harness.state().editor().selection().is_empty());

    // Drag in empty space selects the objects fully inside the rectangle.
    let from = at(&harness, viewport, -45.0, 0.0);
    let to = at(&harness, viewport, 45.0, 30.0);
    drag(&mut harness, from, to);
    assert_eq!(harness.state().editor().selection(), &[ids[0], ids[1]]);
}

#[test]
fn shape_click_places_the_default_measure_centred_on_the_click() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Shapes);

    harness.state_mut().editor_mut().shape_kind = ShapeKind::Rectangle;
    let p = at(&harness, viewport, -25.0, 25.0);
    click(&mut harness, p);
    let editor = harness.state().editor();
    let bounds = editor.document().objects[0].bounds().unwrap();
    assert!(
        approx_bounds(bounds, (-40.0, 15.0), (-10.0, 35.0), 0.05),
        "{bounds:?}"
    );
    assert_eq!(editor.document().objects[0].name, "Rettangolo 1");

    harness.state_mut().editor_mut().shape_kind = ShapeKind::Ellipse;
    let p = at(&harness, viewport, 25.0, 25.0);
    click(&mut harness, p);
    let editor = harness.state().editor();
    let bounds = editor.document().objects[1].bounds().unwrap();
    assert!(
        approx_bounds(bounds, (10.0, 10.0), (40.0, 40.0), 0.05),
        "{bounds:?}"
    );
    assert_eq!(editor.document().objects[1].name, "Ellisse 2");

    harness.state_mut().editor_mut().shape_kind = ShapeKind::Polygon;
    harness.state_mut().editor_mut().polygon_sides = 5;
    let p = at(&harness, viewport, -25.0, -25.0);
    click(&mut harness, p);
    let editor = harness.state().editor();
    let (shape, stitch) = shape_of(editor, 2);
    assert_eq!(shape.nodes.len(), 5);
    assert_eq!(stitch.kind(), StitchKind::Fill);
    assert_eq!(editor.document().objects[2].name, "Poligono 3");
    assert_eq!(editor.selection(), &[editor.document().objects[2].id]);
}

#[test]
fn drag_moves_selection_with_one_history_step_and_arrows_step() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    set_tool(&mut harness, Tool::Select);
    let before_doc = harness.state().editor().document().clone();
    let start_pos = shape_of(harness.state().editor(), 0).0.nodes[0].pos;

    let from = at(&harness, viewport, -20.0, 15.0);
    let to = at(&harness, viewport, -10.0, 20.0);
    drag(&mut harness, from, to);

    let after_doc = harness.state().editor().document().clone();
    let moved = shape_of(harness.state().editor(), 0).0.nodes[0].pos;
    assert!(
        approx_vec(moved, start_pos + Vec2::new(10.0, 5.0), 0.05),
        "{moved:?}"
    );
    // One step only, labelled Move.
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Move)
    );
    assert_eq!(harness.state().editor().document(), &before_doc);
    assert_eq!(
        harness.state_mut().editor_mut().redo(),
        Some(CommandKind::Move)
    );
    assert_eq!(harness.state().editor().document(), &after_doc);

    // Arrow keys move by 0.1 mm, Shift by 1 mm, one step per press.
    let before_arrow = shape_of(harness.state().editor(), 0).0.nodes[0].pos;
    harness.key_press(Key::ArrowRight);
    harness.run();
    let after_small = shape_of(harness.state().editor(), 0).0.nodes[0].pos;
    assert!(approx_vec(
        after_small,
        before_arrow + Vec2::new(0.1, 0.0),
        1e-9
    ));
    harness.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    harness.run();
    let after_big = shape_of(harness.state().editor(), 0).0.nodes[0].pos;
    assert!(approx_vec(
        after_big,
        after_small + Vec2::new(0.0, 1.0),
        1e-9
    ));
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Move)
    );
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Move)
    );
}

#[test]
fn corner_scale_and_rotation_handles_transform_the_selection() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    set_tool(&mut harness, Tool::Select);
    let before = harness.state().editor().document().clone();

    // Top-right corner handle: drag it to (5, 35), anchored at (-35, 5).
    let handle = at(&harness, viewport, -5.0, 25.0);
    let target = at(&harness, viewport, 5.0, 35.0);
    drag(&mut harness, handle, target);
    let bounds = harness
        .state()
        .editor()
        .document()
        .bounds_of(harness.state().editor().selection())
        .unwrap();
    assert!(
        approx_bounds(bounds, (-35.0, 5.0), (5.0, 35.0), 0.1),
        "{bounds:?}"
    );
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Scale)
    );
    assert_eq!(harness.state().editor().document(), &before);

    // Rotation handle: from straight above the top centre to the right of
    // the centre, a quarter turn clockwise (0° right, counter-clockwise).
    let top_mid = at(&harness, viewport, -20.0, 25.0);
    let rotate_handle = Pos2::new(top_mid.x, top_mid.y - 28.0);
    let right_of_centre = at(&harness, viewport, -10.0, 15.0);
    drag(&mut harness, rotate_handle, right_of_centre);
    let bounds = harness
        .state()
        .editor()
        .document()
        .bounds_of(harness.state().editor().selection())
        .unwrap();
    // Centre (-20, 15), half-sizes 15 and 10 swap after the quarter turn.
    assert!(
        approx_bounds(bounds, (-30.0, 0.0), (-10.0, 30.0), 0.1),
        "{bounds:?}"
    );
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Rotate)
    );
    assert_eq!(harness.state().editor().document(), &before);
}

#[test]
fn fill_closes_on_first_node_backspace_removes_and_esc_cancels() {
    // Close on the first node.
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Fill);
    let a = (-20.0, -20.0);
    let b = (20.0, -20.0);
    let c = (0.0, 20.0);
    for &(x, y) in &[a, b, c] {
        let p = at(&harness, viewport, x, y);
        click(&mut harness, p);
    }
    // A click near the first node closes the shape.
    let near_first = at(&harness, viewport, a.0 + 0.2, a.1 + 0.2);
    click(&mut harness, near_first);
    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    let (shape, stitch) = shape_of(editor, 0);
    assert!(shape.closed);
    assert_eq!(shape.nodes.len(), 3);
    assert_eq!(stitch.kind(), StitchKind::Fill);
    assert_eq!(editor.document().objects[0].name, "Riempimento 1");

    // Backspace removes the last placed point.
    let mut harness = self::harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Fill);
    for &(x, y) in &[a, b, c] {
        let p = at(&harness, viewport, x, y);
        click(&mut harness, p);
    }
    harness.key_press(Key::Backspace);
    harness.run();
    let d = (25.0, 10.0);
    let p = at(&harness, viewport, d.0, d.1);
    click(&mut harness, p);
    let first = at(&harness, viewport, a.0, a.1);
    click(&mut harness, first);
    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    let (shape, _) = shape_of(editor, 0);
    assert_eq!(shape.nodes.len(), 3);
    assert!(approx_vec(
        shape.nodes[0].pos,
        Vec2::new(f64::from(a.0), f64::from(a.1)),
        0.1
    ));
    assert!(approx_vec(
        shape.nodes[1].pos,
        Vec2::new(f64::from(b.0), f64::from(b.1)),
        0.1
    ));
    assert!(approx_vec(
        shape.nodes[2].pos,
        Vec2::new(f64::from(d.0), f64::from(d.1)),
        0.1
    ));

    // Esc cancels without history steps.
    let mut harness = self::harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Fill);
    for &(x, y) in &[a, b] {
        let p = at(&harness, viewport, x, y);
        click(&mut harness, p);
    }
    harness.key_press(Key::Escape);
    harness.run();
    let editor = harness.state().editor();
    assert!(editor.document().objects.is_empty());
    assert_eq!(editor.undo_kind(), None);
    assert!(!editor.is_dirty());
}

#[test]
fn concave_fill_is_stitched() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Fill);
    // A concave dart polygon.
    for &(x, y) in &[
        (-20.0, -20.0),
        (20.0, -20.0),
        (20.0, 20.0),
        (0.0, 0.0),
        (-20.0, 20.0),
    ] {
        let p = at(&harness, viewport, x, y);
        click(&mut harness, p);
    }
    let first = at(&harness, viewport, -20.0, -20.0);
    click(&mut harness, first);
    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    let id = editor.document().objects[0].id;
    assert!(editor.stitch_error(id).is_none());
    assert!(editor.stitch_count(id) > 0);
}

#[test]
fn nodes_tool_moves_a_node_and_drags_a_handle_into_a_curve() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_line_clicks(
        &mut harness,
        viewport,
        &[(-30.0, -10.0), (0.0, 10.0), (30.0, -10.0)],
    );
    let id = harness.state().editor().document().objects[0].id;
    set_tool(&mut harness, Tool::Nodes);

    // Click the middle node: it becomes the chosen node.
    let middle = at(&harness, viewport, 0.0, 10.0);
    click(&mut harness, middle);
    assert_eq!(
        harness.state().editor().selected_node(),
        Some(NodeRef {
            object: id,
            contour: None,
            index: 1
        })
    );

    // Drag the middle node by (5, 5) mm.
    let target = at(&harness, viewport, 5.0, 15.0);
    drag(&mut harness, middle, target);
    let (shape, _) = shape_of(harness.state().editor(), 0);
    assert!(approx_vec(shape.nodes[1].pos, Vec2::new(5.0, 15.0), 0.05));
    assert_eq!(shape.nodes[1].kind, NodeKind::Auto);
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::EditNodes)
    );
    let (shape, _) = shape_of(harness.state().editor(), 0);
    assert!(approx_vec(shape.nodes[1].pos, Vec2::new(0.0, 10.0), 0.05));
    assert_eq!(
        harness.state_mut().editor_mut().redo(),
        Some(CommandKind::EditNodes)
    );

    // Drag the out handle of the middle node by (5, 5) mm: the node becomes
    // a Curve with the dragged handle and its symmetric opposite.
    let (shape, _) = shape_of(harness.state().editor(), 0);
    let node = shape.nodes[1];
    let (handle_in, handle_out) = shape.handles(1).unwrap();
    let handle_pos = at(
        &harness,
        viewport,
        node.pos.x as f32 + handle_out.x as f32,
        node.pos.y as f32 + handle_out.y as f32,
    );
    let handle_target = at(
        &harness,
        viewport,
        node.pos.x as f32 + handle_out.x as f32 + 5.0,
        node.pos.y as f32 + handle_out.y as f32 + 5.0,
    );
    drag(&mut harness, handle_pos, handle_target);
    let (shape, _) = shape_of(harness.state().editor(), 0);
    match shape.nodes[1].kind {
        NodeKind::Curve {
            handle_in: new_in,
            handle_out: new_out,
        } => {
            assert!(
                approx_vec(new_out, handle_out + Vec2::new(5.0, 5.0), 0.15),
                "{new_out:?}"
            );
            assert!(approx_vec(new_in, -new_out, 1e-9), "{new_in:?} {new_out:?}");
            assert!(!approx_vec(handle_in, new_in, 1e-9));
        }
        other => panic!("expected Curve, got {other:?}"),
    }
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::EditNodes)
    );

    // Delete removes the chosen node (the node is still at the moved
    // position because the redo of the node drag stayed in history).
    let middle_again = at(&harness, viewport, 5.0, 15.0);
    click(&mut harness, middle_again);
    assert_eq!(
        harness.state().editor().selected_node(),
        Some(NodeRef {
            object: id,
            contour: None,
            index: 1
        })
    );
    harness.key_press(Key::Delete);
    harness.run();
    let (shape, _) = shape_of(harness.state().editor(), 0);
    assert_eq!(shape.nodes.len(), 2);
    assert_eq!(harness.state().editor().selected_node(), None);
}

#[test]
fn measure_shows_distance_and_angles_until_esc() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Measure);
    let from = at(&harness, viewport, -15.0, -20.0);
    let to = at(&harness, viewport, 15.0, 20.0);
    drag(&mut harness, from, to);

    let summary = tr_args(
        "measure.summary",
        &[
            (
                "distance",
                &tr_args("measure.distance", &[("value", "50,0")]),
            ),
            ("dx", &tr_args("measure.delta_x", &[("value", "30,0")])),
            ("dy", &tr_args("measure.delta_y", &[("value", "40,0")])),
            ("angle", &tr_args("measure.angle", &[("value", "53,1")])),
        ],
    );
    harness.get_by_label(&summary);
    assert!(harness.state().editor().document().objects.is_empty());

    // Esc clears it.
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(&summary).is_none());
}

#[test]
fn outlines_view_runs_with_objects_drawn() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    draw_ellipse(&mut harness, viewport, (5.0, 5.0), (35.0, 25.0));
    harness.get_by_label(tr("view.outlines_name")).click();
    harness.run();
    assert_eq!(harness.state().view(), ViewMode::Outlines);
    assert_eq!(harness.state().editor().document().objects.len(), 2);
}

#[test]
fn ctrl_snap_places_new_points_on_the_grid() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Line);
    let a = at(&harness, viewport, 3.1, 4.9);
    let b = at(&harness, viewport, 13.2, 7.6);
    click_with(&mut harness, a, Modifiers::CTRL);
    click_with(&mut harness, b, Modifiers::CTRL);
    harness.key_press(Key::Enter);
    harness.run();
    let (shape, _) = shape_of(harness.state().editor(), 0);
    assert!(
        approx_vec(shape.nodes[0].pos, Vec2::new(2.5, 5.0), 1e-9),
        "{:?}",
        shape.nodes[0].pos
    );
    assert!(
        approx_vec(shape.nodes[1].pos, Vec2::new(12.5, 7.5), 1e-9),
        "{:?}",
        shape.nodes[1].pos
    );
}

#[test]
fn canvas_name_gives_the_object_and_selection_counts() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-35.0, 5.0), (-5.0, 25.0));
    let objects = tr_args("object.count_one", &[("count", "1")]);
    let selected = tr_args("object.selected_one", &[("count", "1")]);
    let stitches = ricuci_app::format::count(harness.state().editor().mesh().stats.stitches);
    let label = tr_args(
        "object.canvas_label",
        &[
            ("width", "100"),
            ("height", "100"),
            ("stitches", &stitches),
            ("objects", &objects),
            ("selected", &selected),
        ],
    );
    harness.get_by_label(&label);
}

/// Found in the live run: after nodes placed in a quick rhythm, egui counts
/// the double click that ends a line as a triple click; the line went on
/// with the last node twice (a loop in the smooth curve).
#[test]
fn a_quick_double_click_ends_the_line_without_a_duplicate_node() {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(32)
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    let viewport = canvas_rect(&harness);
    harness.state_mut().editor_mut().tool = Tool::Line;
    harness.run();

    let press = |harness: &mut Harness<'static, RicuciApp>, pos: Pos2| {
        harness.event(button(pos, true, Modifiers::NONE));
        harness.step();
        harness.event(button(pos, false, Modifiers::NONE));
        harness.step();
    };
    // Three clicks, each well within egui's 0,3 s double-click delay of the
    // one before: the last two are a double click on the end point.
    let points = [
        viewport.center() + egui::vec2(-100.0, 0.0),
        viewport.center() + egui::vec2(0.0, -60.0),
        viewport.center() + egui::vec2(100.0, 0.0),
    ];
    for pos in points {
        harness.hover_at(pos);
        harness.step();
        press(&mut harness, pos);
    }
    press(&mut harness, points[2]);
    harness.run();

    let editor = harness.state().editor();
    assert!(!editor.in_preview(), "the line is finished");
    assert_eq!(editor.undo_kind(), Some(CommandKind::Add));
    let (shape, _) = shape_of(editor, 0);
    assert_eq!(shape.nodes.len(), 3, "no duplicate end node");
}

fn fill_object(id: ObjectId, name: &str, min: (f64, f64), max: (f64, f64), rgb: u32) -> Object {
    Object {
        id,
        name: name.to_owned(),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::shape(
            Shape::rect(Vec2::new(min.0, min.1), Vec2::new(max.0, max.1)),
            StitchSpec::default_for(StitchKind::Fill),
        ),
    }
}

#[test]
fn rectangle_over_ellipse_shows_hole_notice_and_annulla_removes_both() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_ellipse(&mut harness, viewport, (-20.0, -20.0), (20.0, 20.0));
    harness.state_mut().editor_mut().new_thread = threads::thread(1);
    draw_rectangle(&mut harness, viewport, (-10.0, -10.0), (10.0, 10.0));

    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 2);
    let ellipse = editor.document().objects[0].id;
    let rectangle = editor.document().objects[1].id;
    match &editor.document().object(ellipse).unwrap().body {
        ObjectBody::Shape { knockouts, .. } => assert_eq!(knockouts.as_slice(), &[rectangle]),
        other => panic!("expected a shape, got {other:?}"),
    }
    assert_eq!(editor.selection(), &[rectangle]);
    assert_eq!(editor.undo_kind(), Some(CommandKind::Add));

    let text = tr_args(
        "message.auto_holes",
        &[("names", "«Ellisse 1»"), ("overlap", "0,4")],
    );
    harness.get_by_label(&text);
    harness.get_by_label(tr("header.undo")).click();
    harness.run();

    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    assert!(editor.document().object(ellipse).is_some());
    match &editor.document().object(ellipse).unwrap().body {
        ObjectBody::Shape { knockouts, .. } => assert!(knockouts.is_empty()),
        other => panic!("expected a shape, got {other:?}"),
    }
    assert!(harness.query_by_label(&text).is_none());
}

#[test]
fn two_equal_touching_fills_merge_with_a_notice() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-20.0, -10.0), (0.0, 10.0));
    draw_rectangle(&mut harness, viewport, (0.0, -10.0), (20.0, 10.0));

    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    let id = editor.document().objects[0].id;
    match &editor.document().objects[0].body {
        ObjectBody::Shape { contours, .. } => {
            assert_eq!(contours.len(), 1);
            assert_eq!(contours[0].role, ContourRole::Add);
        }
        other => panic!("expected a shape, got {other:?}"),
    }
    assert_eq!(editor.selection(), &[id]);
    assert_eq!(editor.undo_kind(), Some(CommandKind::Merge));

    let text = tr_args("message.auto_merge", &[("name", "Rettangolo 1")]);
    harness.get_by_label(&text);
    harness.get_by_label(tr("header.undo")).click();
    harness.run();

    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    match &editor.document().objects[0].body {
        ObjectBody::Shape { contours, .. } => assert!(contours.is_empty()),
        other => panic!("expected a shape, got {other:?}"),
    }
    assert!(harness.query_by_label(&text).is_none());
}

#[test]
fn ring_heart_and_star_from_shapes_stitch_without_error() {
    for kind in [ShapeKind::Ring, ShapeKind::Heart, ShapeKind::Star] {
        let mut harness = harness();
        let viewport = canvas_rect(&harness);
        set_tool(&mut harness, Tool::Shapes);
        harness.state_mut().editor_mut().shape_kind = kind;
        let a = at(&harness, viewport, -20.0, -20.0);
        let b = at(&harness, viewport, 20.0, 20.0);
        drag(&mut harness, a, b);

        let editor = harness.state().editor();
        assert_eq!(editor.document().objects.len(), 1, "{kind:?}");
        let id = editor.document().objects[0].id;
        assert!(
            editor.stitch_error(id).is_none(),
            "{kind:?}: {:?}",
            editor.stitch_error(id)
        );
        assert!(editor.stitch_count(id) > 0, "{kind:?}: no stitches");
        if kind == ShapeKind::Ring {
            match &editor.document().objects[0].body {
                ObjectBody::Shape { contours, .. } => {
                    assert_eq!(contours.len(), 1, "{kind:?}");
                    assert_eq!(contours[0].role, ContourRole::Cut, "{kind:?}");
                }
                other => panic!("expected a shape, got {other:?}"),
            }
        }
    }
}

#[test]
fn nodes_tool_edits_a_ring_contour_hole_in_one_undo_step() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    set_tool(&mut harness, Tool::Shapes);
    harness.state_mut().editor_mut().shape_kind = ShapeKind::Ring;
    let a = at(&harness, viewport, -20.0, -20.0);
    let b = at(&harness, viewport, 20.0, 20.0);
    drag(&mut harness, a, b);
    harness.run();
    set_tool(&mut harness, Tool::Nodes);
    harness.run();

    let from = at(&harness, viewport, 10.0, 0.0);
    let to = at(&harness, viewport, 15.0, 0.0);
    drag(&mut harness, from, to);

    let editor = harness.state().editor();
    let ObjectBody::Shape { contours, .. } = &editor.document().objects[0].body else {
        panic!("expected a shape");
    };
    assert_eq!(contours.len(), 1);
    assert!(
        approx_vec(contours[0].shape.nodes[2].pos, Vec2::new(15.0, 0.0), 0.1),
        "{:?}",
        contours[0].shape.nodes[2].pos
    );
    assert_eq!(editor.undo_kind(), Some(CommandKind::Contours));

    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo(), Some(CommandKind::Contours));
    let ObjectBody::Shape { contours, .. } = &editor.document().objects[0].body else {
        panic!("expected a shape");
    };
    assert!(
        approx_vec(contours[0].shape.nodes[2].pos, Vec2::new(10.0, 0.0), 0.1),
        "{:?}",
        contours[0].shape.nodes[2].pos
    );
}

#[test]
fn double_click_on_a_stroke_adds_a_node() {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(32)
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    let viewport = canvas_rect(&harness);
    draw_rectangle(&mut harness, viewport, (-20.0, -10.0), (20.0, 10.0));
    set_tool(&mut harness, Tool::Nodes);
    harness.run();

    let pos = at(&harness, viewport, 0.0, 10.0);
    harness.hover_at(pos);
    harness.step();
    for _ in 0..2 {
        harness.event(button(pos, true, Modifiers::NONE));
        harness.step();
        harness.event(button(pos, false, Modifiers::NONE));
        harness.step();
    }
    harness.run();

    let editor = harness.state().editor();
    let (shape, _) = shape_of(editor, 0);
    assert_eq!(shape.nodes.len(), 5, "a node was added");
    assert!(
        shape
            .nodes
            .iter()
            .any(|node| approx_vec(node.pos, Vec2::new(0.0, 10.0), 0.2)),
        "{:?}",
        shape.nodes.iter().map(|n| n.pos).collect::<Vec<_>>()
    );
    assert_eq!(editor.undo_kind(), Some(CommandKind::EditNodes));
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::EditNodes)
    );
    assert_eq!(shape_of(harness.state().editor(), 0).0.nodes.len(), 4);
}

fn open_palette(harness: &mut Harness<'static, RicuciApp>, query: &str) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness.get_by_label(tr("command.search")).type_text(query);
    harness.run();
}

#[test]
fn merge_and_subtract_run_from_the_palette_and_are_off_with_a_reason() {
    use egui_kittest::kittest::NodeT;

    let mut harness = harness();
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();

    // Unisci: two overlapping fills of different threads become one.
    let ids = harness.state().editor().document().new_ids(2);
    let objects = vec![
        fill_object(ids[0], "A", (-20.0, -10.0), (0.0, 10.0), 0x00C0_392B),
        fill_object(ids[1], "B", (-10.0, -10.0), (10.0, 10.0), 0x001F_4E79),
    ];
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
    harness
        .state_mut()
        .editor_mut()
        .set_selection(vec![ids[0], ids[1]]);
    harness.run();
    open_palette(&mut harness, "unisci");
    harness.key_press(Key::Enter);
    harness.run();
    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 1);
    assert_eq!(editor.undo_kind(), Some(CommandKind::Merge));
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Merge)
    );
    harness.run();
    assert_eq!(harness.state().editor().document().objects.len(), 2);

    // Sottrai: the upper selected fill becomes the hole of the lower one,
    // whichever order they were selected in.
    let ids = harness.state().editor().document().new_ids(2);
    let bottom = ids[0];
    let top = ids[1];
    let objects = vec![
        fill_object(bottom, "Sotto", (-20.0, -20.0), (20.0, 20.0), 0x00C0_392B),
        fill_object(top, "Sopra", (-10.0, -10.0), (10.0, 5.0), 0x001F_4E79),
    ];
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
    harness
        .state_mut()
        .editor_mut()
        .set_selection(vec![top, bottom]);
    harness.run();
    open_palette(&mut harness, "sottrai");
    harness.key_press(Key::Enter);
    harness.run();
    let editor = harness.state().editor();
    assert_eq!(editor.document().objects.len(), 3);
    assert!(editor.document().object(top).is_none());
    let ObjectBody::Shape { contours, .. } = &editor.document().object(bottom).unwrap().body else {
        panic!("expected a shape");
    };
    assert_eq!(contours.len(), 1);
    assert_eq!(contours[0].role, ContourRole::Cut);
    assert!(
        approx_vec(
            contours[0].shape.nodes[0].pos,
            Vec2::new(-10.0, -10.0),
            0.05
        ),
        "{:?}",
        contours[0].shape.nodes[0].pos
    );
    assert!(
        approx_vec(contours[0].shape.nodes[2].pos, Vec2::new(10.0, 5.0), 0.05),
        "{:?}",
        contours[0].shape.nodes[2].pos
    );
    assert_eq!(editor.undo_kind(), Some(CommandKind::Subtract));
    assert_eq!(
        harness.state_mut().editor_mut().undo(),
        Some(CommandKind::Subtract)
    );
    harness.run();

    // A wrong selection turns both off and the palette says why.
    let selection = vec![bottom];
    harness.state_mut().editor_mut().set_selection(selection);
    harness.run();
    open_palette(&mut harness, "unisci");
    let merge = harness.get_by_label(tr("command.merge"));
    assert!(merge.accesskit_node().is_disabled());
    harness.get_by_label(tr("command.reason_refusal_count"));
    harness.key_press(Key::Escape);
    harness.run();
    open_palette(&mut harness, "sottrai");
    let subtract = harness.get_by_label(tr("command.subtract"));
    assert!(subtract.accesskit_node().is_disabled());
    harness.get_by_label(tr("command.reason_refusal_exactly_two"));
}

const RELEASE: bool = !cfg!(debug_assertions);

/// `count` stars of `nodes` nodes, named «r0», «r1» and so on: small and in
/// rows of a hundred, or large and nearly over each other. The threads are the
/// first `colours` of the palette, in turn.
fn add_stars(
    harness: &mut Harness<'static, RicuciApp>,
    count: usize,
    nodes: usize,
    colours: usize,
) -> Vec<ObjectId> {
    let ids = harness.state().editor().document().new_ids(count);
    let small = nodes < 100;
    let radii = if small { [0.9, 0.7] } else { [36.0, 28.0] };
    let objects = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let center = if small {
                Vec2::new((i % 100) as f64 - 50.0, (i / 100) as f64 - 45.0)
            } else {
                Vec2::new(i as f64 * 0.1, 0.0)
            };
            let nodes = (0..nodes)
                .map(|n| {
                    let angle = n as f64 / nodes as f64 * std::f64::consts::TAU;
                    let radius = radii[n % 2];
                    let offset = Vec2::new(angle.cos() * radius, angle.sin() * radius);
                    Node::new(center + offset, NodeKind::Auto)
                })
                .collect();
            Object {
                id,
                name: format!("r{i}"),
                thread: Some(threads::thread(i % colours)),
                body: ObjectBody::shape(
                    Shape {
                        nodes,
                        closed: true,
                    },
                    StitchSpec::default_for(StitchKind::Running),
                ),
            }
        })
        .collect();
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
    harness.run();
    ids
}

fn open_sequence(harness: &mut Harness<'static, RicuciApp>) {
    harness.state_mut().editor_mut().mode = Mode::Expert;
    harness.run();
    harness.get_by_label(tr("panel.sequence")).click();
    harness.run();
}

/// The rows the Sequenza tab draws, by their «Sposta … dopo» button: the
/// number of the object and the box of the button.
fn sequence_rows(harness: &Harness<'static, RicuciApp>) -> Vec<(usize, Rect)> {
    let pattern = tr_args("sequence.move_down_name", &[("name", "|")]);
    let (before, after) = pattern.split_once('|').unwrap();
    let mut rows: Vec<(usize, Rect)> = harness
        .query_all_by_label_contains(before)
        .filter_map(|node| {
            let label = node.accesskit_node().label()?;
            let name = label.strip_prefix(before)?.strip_suffix(after)?;
            Some((name.strip_prefix('r')?.parse().ok()?, node.rect()))
        })
        .collect();
    rows.sort_by_key(|row| row.0);
    rows
}

fn wheel(harness: &mut Harness<'static, RicuciApp>, pos: Pos2, delta: f32) {
    harness.event(Event::PointerMoved(pos));
    harness.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, delta),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    for _ in 0..12 {
        harness.step();
    }
}

#[test]
fn the_sequence_draws_only_the_rows_in_view() {
    let count = 300;
    let mut harness = harness();
    let ids = add_stars(&mut harness, count, 4, 1);
    open_sequence(&mut harness);
    // A window of 700 points has room for less than twenty rows; a few more
    // are drawn above and below.
    let first = sequence_rows(&harness);
    assert!((5..30).contains(&first.len()), "{} rows", first.len());
    assert_eq!(first[0].0, 0);

    // One after the other, at the same distance.
    let step = first[1].1.top() - first[0].1.top();
    for pair in first.windows(2) {
        assert_eq!(pair[1].0, pair[0].0 + 1);
        assert!((pair[1].1.top() - pair[0].1.top() - step).abs() < 0.1);
    }

    // The end of the list is where the height of all the rows puts it.
    let over = first[3].1.center() - egui::vec2(100.0, 0.0);
    wheel(&mut harness, over, -1.0e6);
    let last = sequence_rows(&harness);
    assert!((5..30).contains(&last.len()), "{} rows", last.len());
    assert_eq!(last.last().unwrap().0, count - 1);
    let bottom = last.last().unwrap().1.bottom();
    assert!((600.0..700.0).contains(&bottom), "last row at {bottom}");

    // A click there selects that object, and moves it.
    let (index, button) = last[last.len() - 4];
    click(&mut harness, button.center() - egui::vec2(100.0, 0.0));
    harness.run();
    assert_eq!(harness.state().editor().selection(), &[ids[index]]);
    click(&mut harness, button.center());
    harness.run();
    let editor = harness.state().editor();
    assert_eq!(editor.document().index_of(ids[index]), Some(index + 1));
    assert_eq!(editor.undo_kind(), Some(CommandKind::Reorder));

    wheel(&mut harness, over, 1.0e6);
    assert_eq!(sequence_rows(&harness)[0], first[0]);
}

#[test]
fn tab_reaches_the_rows_out_of_view() {
    let mut harness = harness();
    let _ = add_stars(&mut harness, 120, 4, 1);
    open_sequence(&mut harness);
    let drawn = sequence_rows(&harness).len();
    let label = tr_args("sequence.move_down_name", &[("name", "r0")]);
    harness.get_by_label(&label).focus();
    harness.run();
    // Three stops in each row: the object, before and after.
    let target = drawn + 10;
    for _ in 0..3 * target {
        harness.key_press(Key::Tab);
        for _ in 0..3 {
            harness.step();
        }
    }
    let label = tr_args(
        "sequence.move_down_name",
        &[("name", &format!("r{target}"))],
    );
    assert!(harness.get_by_label(&label).accesskit_node().is_focused());
}

/// The best of a few still frames, interface and tessellation, ms.
fn still_ms(harness: &mut Harness<'static, RicuciApp>, name: &str) -> f64 {
    let mut best = [f64::MAX; 2];
    for _ in 0..8 {
        let start = Instant::now();
        harness.step();
        let interface = start.elapsed().as_secs_f64() * 1e3;
        let output = harness.output();
        let (shapes, scale) = (output.shapes.clone(), output.pixels_per_point);
        let start = Instant::now();
        let _ = harness.ctx.tessellate(shapes, scale);
        let tessellation = start.elapsed().as_secs_f64() * 1e3;
        if interface + tessellation < best[0] + best[1] {
            best = [interface, tessellation];
        }
    }
    println!("{name}: {:.1} + {:.1} ms", best[0], best[1]);
    best[0] + best[1]
}

#[test]
fn many_shapes_still_and_selected_draw_within_a_frame() {
    let cases = if RELEASE {
        [(39, 5_000, 1), (9_000, 4, 1), (9_000, 4, 2)]
    } else {
        [(2, 100, 1), (40, 4, 1), (40, 4, 2)]
    };
    let mut slow = Vec::new();
    for (count, nodes, colours) in cases {
        let mut harness = harness();
        let ids = add_stars(&mut harness, count, nodes, colours);
        for tab in [None, Some("panel.properties"), Some("panel.sequence")] {
            harness.state_mut().editor_mut().clear_selection();
            if let Some(tab) = tab {
                harness.state_mut().editor_mut().mode = Mode::Expert;
                harness.run();
                harness.get_by_label(tr(tab)).click();
            }
            harness.run();
            for selected in [false, true] {
                if selected {
                    harness.state_mut().editor_mut().set_selection(ids.clone());
                    harness.run();
                }
                let tab = tab.unwrap_or("simple");
                let name =
                    format!("{count} x {nodes}, {colours} colours, {tab}, selected {selected}");
                let ms = still_ms(&mut harness, &name);
                // The target is 16 ms (13 ms measured at worst); the test
                // fails at three frames so that a loaded machine does not
                // fail it, while the old costs (190 to 360 ms) still do.
                if RELEASE && ms >= 48.0 {
                    slow.push(format!("{name}: {ms:.1} ms"));
                }
            }
        }
    }
    assert!(slow.is_empty(), "over 48 ms: {slow:?}");
}
