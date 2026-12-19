// SPDX-License-Identifier: AGPL-3.0-or-later

//! Drawing tools: Line, Column, Fill and Shapes (ADR 0015, points 5 and 9).
//!
//! Line, Column and Fill place one node per click and preview the new object
//! with the nodes placed plus the pointer, so the stitches follow the gesture.
//! Shapes drag from the corner to the measure and preview their new object the
//! same way; a click without drag places the default measure.

use eframe::egui::{Modifiers, Rect};
use ricuci_doc::auto::AutoEffect;
use ricuci_doc::{
    Command, Contour, ContourRole, Node, NodeKind, Object, ObjectBody, ObjectId, Shape, StitchKind,
    StitchSpec, Thread, Vec2 as ModelVec2,
};

use crate::camera::Camera;
use crate::editor::{Editor, ShapeKind as ToolShapeKind, Tool};
use crate::i18n::tr_args;

use super::tools::{
    AddNotice, PointerInput, PreviewState, ToolState, ctrl_down, set_preview, snap_point,
    tolerance_mm,
};

/// A Line, Column or Fill being drawn.
#[derive(Debug)]
pub(crate) struct Drawing {
    /// The id of the new object.
    pub id: ObjectId,
    /// Name of the new object.
    pub name: String,
    /// Insertion index in the sewing order.
    pub index: usize,
    /// Thread of the new object.
    pub thread: Thread,
    /// Stitch type and parameters of the new object.
    pub stitch: StitchSpec,
    /// The nodes placed so far.
    pub nodes: Vec<Node>,
    /// Closed shape (Fill).
    pub closed: bool,
    /// Last pointer on the canvas while drawing, snapped.
    pub hover: Option<ModelVec2>,
    /// Preview bookkeeping.
    pub preview: PreviewState,
}

/// A shape being dragged to its measure.
#[derive(Debug)]
pub(crate) struct ShapeDrag {
    /// The corner (or centre with Alt) where the drag started.
    pub start: ModelVec2,
    /// The current pointer, snapped.
    pub current: ModelVec2,
    /// The id of the new object.
    pub id: ObjectId,
    /// Name of the new object.
    pub name: String,
    /// Insertion index in the sewing order.
    pub index: usize,
    /// Thread of the new object.
    pub thread: Thread,
    /// Which shape is being drawn.
    pub kind: ToolShapeKind,
    /// Sides of the polygon.
    pub sides: u8,
    /// The shape at the current drag point.
    pub shape: Shape,
    /// Preview bookkeeping.
    pub preview: PreviewState,
}

/// Cancels a drawing in progress and its preview.
pub(crate) fn cancel_drawing(editor: &mut Editor, state: &mut ToolState) -> bool {
    if state.drawing.take().is_some() {
        if editor.in_preview() {
            editor.cancel();
        }
        return true;
    }
    false
}

/// Cancels a shape drag and its preview.
pub(crate) fn cancel_shape(editor: &mut Editor, state: &mut ToolState) -> bool {
    if state.shape_drag.take().is_some() {
        if editor.in_preview() {
            editor.cancel();
        }
        return true;
    }
    false
}

/// The node kind of a new point of the Line, Column or Fill tool.
fn node_kind(editor: &Editor) -> NodeKind {
    if editor.smooth_curves {
        NodeKind::Auto
    } else {
        NodeKind::Corner
    }
}

/// Name of a new Line, Column or Fill object.
fn stroke_name(tool: Tool, id: ObjectId) -> String {
    let n = (id.0 + 1).to_string();
    match tool {
        Tool::Line => tr_args("object.line", &[("n", &n)]),
        Tool::Column => tr_args("object.column", &[("n", &n)]),
        Tool::Fill => tr_args("object.fill", &[("n", &n)]),
        _ => tr_args("object.fill", &[("n", &n)]),
    }
}

/// Name of a new shape object.
fn shape_name(kind: ToolShapeKind, id: ObjectId) -> String {
    let n = (id.0 + 1).to_string();
    match kind {
        ToolShapeKind::Rectangle => tr_args("object.rectangle", &[("n", &n)]),
        ToolShapeKind::Ellipse => tr_args("object.ellipse", &[("n", &n)]),
        ToolShapeKind::Polygon => tr_args("object.polygon", &[("n", &n)]),
        ToolShapeKind::Heart => tr_args("object.heart", &[("n", &n)]),
        ToolShapeKind::Star => tr_args("object.star", &[("n", &n)]),
        ToolShapeKind::Ring => tr_args("object.ring", &[("n", &n)]),
    }
}

/// Stitch type of a drawing tool.
fn stroke_stitch(tool: Tool) -> Option<StitchSpec> {
    match tool {
        Tool::Line => Some(StitchSpec::default_for(StitchKind::Running)),
        Tool::Column => Some(StitchSpec::default_for(StitchKind::Satin)),
        Tool::Fill => Some(StitchSpec::default_for(StitchKind::Fill)),
        _ => None,
    }
}

/// The object of `drawing`, optionally with the pointer as the next node
/// (not when it coincides with the last placed node).
fn drawing_object(drawing: &Drawing, editor: &Editor, extra: Option<ModelVec2>) -> Option<Object> {
    let mut nodes = drawing.nodes.clone();
    if let Some(point) = extra
        && nodes.last().is_none_or(|last| last.pos != point)
    {
        nodes.push(Node::new(point, node_kind(editor)));
    }
    let min = if drawing.closed {
        Shape::MIN_CLOSED_NODES
    } else {
        Shape::MIN_OPEN_NODES
    };
    if nodes.len() < min {
        return None;
    }
    Some(Object {
        id: drawing.id,
        name: drawing.name.clone(),
        thread: Some(drawing.thread.clone()),
        body: ObjectBody::Shape {
            shape: Shape {
                nodes,
                closed: drawing.closed,
            },
            stitch: drawing.stitch,
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    })
}

/// The preview command of the object of `drawing`.
fn drawing_command(
    drawing: &Drawing,
    editor: &Editor,
    extra: Option<ModelVec2>,
) -> Option<Command> {
    drawing_object(drawing, editor, extra).map(|object| Command::AddObjects {
        index: drawing.index,
        objects: vec![object],
    })
}

/// Adds a drawn object through the automatic holes and merges, in one step of
/// the history. Selects the object added, or the one that received a merge,
/// and remembers the notice for the application.
fn add_drawn_object(editor: &mut Editor, state: &mut ToolState, object: Object) -> bool {
    let added = object.id;
    match editor.add_object(object) {
        Ok(effect) => {
            let selected = match &effect {
                AutoEffect::Merged { into } => *into,
                AutoEffect::None | AutoEffect::Holes { .. } => added,
            };
            editor.set_selection(vec![selected]);
            state.notice = Some(AddNotice { effect, added });
            true
        }
        Err(err) => {
            log::warn!("adding a drawn object failed: {err}");
            false
        }
    }
}

/// Updates the preview of the drawing with the pointer `extra`.
fn refresh_drawing_preview(
    editor: &mut Editor,
    state: &mut ToolState,
    extra: Option<ModelVec2>,
) -> bool {
    let Some(drawing) = state.drawing.as_mut() else {
        return false;
    };
    let command = drawing_command(drawing, editor, extra);
    set_preview(editor, &mut drawing.preview, command).changed
}

/// Removes the last placed node from the drawing (Backspace).
pub(crate) fn remove_last_point(editor: &mut Editor, state: &mut ToolState) -> bool {
    let Some(drawing) = state.drawing.as_mut() else {
        return false;
    };
    if drawing.nodes.pop().is_none() {
        return false;
    }
    if drawing.nodes.is_empty() {
        if editor.in_preview() {
            editor.cancel();
        }
        state.drawing = None;
        return true;
    }
    let hover = drawing.hover;
    refresh_drawing_preview(editor, state, hover);
    true
}

/// Finishes the drawing in progress with the nodes placed only.
pub(crate) fn finish_drawing(editor: &mut Editor, state: &mut ToolState) -> bool {
    let Some(drawing) = state.drawing.as_ref() else {
        return false;
    };
    let min = if drawing.closed {
        Shape::MIN_CLOSED_NODES
    } else {
        Shape::MIN_OPEN_NODES
    };
    if drawing.nodes.len() < min {
        return false;
    }
    let Some(object) = drawing_object(drawing, editor, None) else {
        return false;
    };
    let command = Command::AddObjects {
        index: drawing.index,
        objects: vec![object.clone()],
    };
    let valid = {
        let Some(drawing) = state.drawing.as_mut() else {
            return false;
        };
        set_preview(editor, &mut drawing.preview, Some(command)).valid
    };
    if valid && editor.in_preview() {
        editor.cancel();
        state.drawing = None;
        return add_drawn_object(editor, state, object);
    }
    false
}

/// Handles a click of the Line, Column or Fill tool.
fn handle_stroke_click(
    editor: &mut Editor,
    camera: &Camera,
    state: &mut ToolState,
    click: ModelVec2,
) -> bool {
    if let Some(drawing) = state.drawing.as_ref()
        && drawing.closed
        && drawing.nodes.len() >= Shape::MIN_CLOSED_NODES
        && (click - drawing.nodes[0].pos).length() <= tolerance_mm(camera)
    {
        return finish_drawing(editor, state);
    }
    let kind = node_kind(editor);
    // A click on the last node adds nothing: two nodes in the same place make
    // a loop in a smooth curve (the first click of a double click that ends
    // the line lands there too).
    if let Some(drawing) = state.drawing.as_ref()
        && drawing
            .nodes
            .last()
            .is_some_and(|last| (click - last.pos).length() <= tolerance_mm(camera))
    {
        return false;
    }
    if let Some(drawing) = state.drawing.as_mut() {
        drawing.nodes.push(Node::new(click, kind));
        drawing.hover = Some(click);
    } else {
        let tool = editor.tool;
        let Some(stitch) = stroke_stitch(tool) else {
            return false;
        };
        let Some(&id) = editor.document().new_ids(1).first() else {
            return false;
        };
        state.drawing = Some(Drawing {
            id,
            name: stroke_name(tool, id),
            index: editor.document().objects.len(),
            thread: editor.new_thread.clone(),
            stitch,
            nodes: vec![Node::new(click, kind)],
            closed: tool == Tool::Fill,
            hover: Some(click),
            preview: PreviewState::default(),
        });
    }
    let hover = state.drawing.as_ref().and_then(|d| d.hover);
    refresh_drawing_preview(editor, state, hover);
    true
}

/// Input of Line, Column and Fill.
pub(crate) fn interact_stroke(
    editor: &mut Editor,
    camera: &Camera,
    _viewport: Rect,
    input: &PointerInput,
    state: &mut ToolState,
) -> bool {
    let mut changed = false;
    if input.double_clicked {
        if state.drawing.is_some() {
            changed |= finish_drawing(editor, state);
        }
        return changed;
    }
    if input.clicked {
        if let Some(model) = input.click_model {
            let click = snap_point(model, ctrl_down(input.modifiers));
            let done = handle_stroke_click(editor, camera, state, click);
            // The placed node and the rubber band change even without a
            // valid preview.
            return changed || done || state.drawing.is_some();
        }
        return changed;
    }
    if state.drawing.is_some() {
        let snap = ctrl_down(input.modifiers);
        let hover = input.hover_model.map(|p| snap_point(p, snap));
        let Some(drawing) = state.drawing.as_mut() else {
            return changed;
        };
        let hover_changed = drawing.hover != hover;
        drawing.hover = hover;
        let command = drawing_command(drawing, editor, hover);
        let result = set_preview(editor, &mut drawing.preview, command);
        changed |= hover_changed || result.changed;
    }
    changed
}

/// Builds the shape of a drag from `start` to `current`.
#[must_use]
pub(crate) fn shape_from_drag(
    kind: ToolShapeKind,
    sides: u8,
    start: ModelVec2,
    current: ModelVec2,
    uniform: bool,
    from_center: bool,
) -> Shape {
    let dx = current.x - start.x;
    let dy = current.y - start.y;
    let (center, rx, ry) = if from_center {
        let mut rx = dx.abs();
        let mut ry = dy.abs();
        if uniform {
            let r = rx.max(ry);
            rx = r;
            ry = r;
        }
        (start, rx, ry)
    } else {
        let sx = if dx < 0.0 { -1.0 } else { 1.0 };
        let sy = if dy < 0.0 { -1.0 } else { 1.0 };
        let mut w = dx.abs();
        let mut h = dy.abs();
        if uniform {
            let side = w.max(h);
            w = side;
            h = side;
        }
        let center = ModelVec2::new(start.x + sx * w / 2.0, start.y + sy * h / 2.0);
        (center, w / 2.0, h / 2.0)
    };
    match kind {
        ToolShapeKind::Rectangle => {
            let min = ModelVec2::new(center.x - rx, center.y - ry);
            let max = ModelVec2::new(center.x + rx, center.y + ry);
            Shape::rect(min, max)
        }
        ToolShapeKind::Ellipse | ToolShapeKind::Ring => Shape::ellipse(center, rx, ry),
        ToolShapeKind::Polygon => Shape::polygon(center, rx, ry, sides),
        ToolShapeKind::Heart => Shape::heart(center, rx, ry),
        ToolShapeKind::Star => Shape::star(center, rx, ry, STAR_POINTS, STAR_INNER),
    }
}

/// The default measure of a shape placed with a click.
fn shape_default(kind: ToolShapeKind, sides: u8, center: ModelVec2) -> Shape {
    match kind {
        ToolShapeKind::Rectangle => {
            let half = ModelVec2::new(15.0, 10.0);
            Shape::rect(center - half, center + half)
        }
        ToolShapeKind::Ellipse | ToolShapeKind::Ring => Shape::ellipse(center, 15.0, 15.0),
        ToolShapeKind::Polygon => Shape::polygon(center, 15.0, 15.0, sides),
        ToolShapeKind::Heart => Shape::heart(center, 15.0, 13.5),
        ToolShapeKind::Star => Shape::star(center, 15.0, 15.0, STAR_POINTS, STAR_INNER),
    }
}

/// Points of the star of the Shapes tool.
const STAR_POINTS: u8 = 5;

/// Inner radius of the star of the Shapes tool, relative to the outer one.
const STAR_INNER: f64 = 0.4;

/// Hole of the ring of the Shapes tool, relative to its radii.
const RING_HOLE: f64 = 0.5;

/// The body of a new shape of the Shapes tool: a fill, and for a ring the
/// hole as a `Cut` contour of half the radii (ADR 0017, point 1).
fn shape_body(kind: ToolShapeKind, shape: Shape) -> ObjectBody {
    let contours = if kind == ToolShapeKind::Ring {
        ring_hole(&shape).into_iter().collect()
    } else {
        Vec::new()
    };
    ObjectBody::Shape {
        shape,
        stitch: StitchSpec::default_for(StitchKind::Fill),
        contours,
        knockouts: Vec::new(),
    }
}

/// The hole of a ring whose outer shape is the ellipse `outer` (nodes left,
/// top, right, bottom, as `Shape::ellipse` makes them).
fn ring_hole(outer: &Shape) -> Option<Contour> {
    let [left, top, right, bottom] = outer.nodes.as_slice() else {
        return None;
    };
    let center = ModelVec2::new(
        (left.pos.x + right.pos.x) / 2.0,
        (top.pos.y + bottom.pos.y) / 2.0,
    );
    let rx = (right.pos.x - left.pos.x) / 2.0 * RING_HOLE;
    let ry = (top.pos.y - bottom.pos.y) / 2.0 * RING_HOLE;
    (rx > 0.0 && ry > 0.0).then(|| Contour {
        shape: Shape::ellipse(center, rx, ry),
        role: ContourRole::Cut,
    })
}

/// The command that adds the dragged shape.
fn shape_command(drag: &ShapeDrag) -> Command {
    Command::AddObjects {
        index: drag.index,
        objects: vec![Object {
            id: drag.id,
            name: drag.name.clone(),
            thread: Some(drag.thread.clone()),
            body: shape_body(drag.kind, drag.shape.clone()),
        }],
    }
}

/// Updates the shape drag preview from its current fields.
fn refresh_shape_preview(editor: &mut Editor, state: &mut ToolState, modifiers: Modifiers) -> bool {
    let Some(drag) = state.shape_drag.as_mut() else {
        return false;
    };
    drag.shape = shape_from_drag(
        drag.kind,
        drag.sides,
        drag.start,
        drag.current,
        modifiers.shift,
        modifiers.alt,
    );
    let command = shape_command(drag);
    set_preview(editor, &mut drag.preview, Some(command)).changed
}

/// Inserts the default shape centred on `center`.
fn place_default_shape(editor: &mut Editor, state: &mut ToolState, center: ModelVec2) -> bool {
    let kind = editor.shape_kind;
    let sides = editor.polygon_sides;
    let Some(&id) = editor.document().new_ids(1).first() else {
        return false;
    };
    let object = Object {
        id,
        name: shape_name(kind, id),
        thread: Some(editor.new_thread.clone()),
        body: shape_body(kind, shape_default(kind, sides, center)),
    };
    add_drawn_object(editor, state, object)
}

/// Input of the Shapes tool.
pub(crate) fn interact_shapes(
    editor: &mut Editor,
    _camera: &Camera,
    _viewport: Rect,
    input: &PointerInput,
    state: &mut ToolState,
) -> bool {
    let mut changed = false;
    if state.shape_drag.is_some() {
        let snap = ctrl_down(input.modifiers);
        if let Some(drag) = state.shape_drag.as_mut()
            && let Some(point) = input.pointer_model
        {
            drag.current = snap_point(point, snap);
        }
        changed |= refresh_shape_preview(editor, state, input.modifiers);
        if input.drag_stopped {
            let drag = state.shape_drag.take();
            let had_preview = editor.in_preview();
            if had_preview {
                editor.cancel();
            }
            if let Some(drag) = drag
                && had_preview
            {
                let object = Object {
                    id: drag.id,
                    name: drag.name,
                    thread: Some(drag.thread),
                    body: shape_body(drag.kind, drag.shape),
                };
                let _ = add_drawn_object(editor, state, object);
            }
            return true;
        }
    }

    if input.drag_started {
        if let Some(start_model) = input.press_model {
            let snap = ctrl_down(input.modifiers);
            let start = snap_point(start_model, snap);
            let Some(&id) = editor.document().new_ids(1).first() else {
                return false;
            };
            let kind = editor.shape_kind;
            let sides = editor.polygon_sides;
            let current = input.pointer_model.map_or(start, |p| snap_point(p, snap));
            state.shape_drag = Some(ShapeDrag {
                start,
                current,
                id,
                name: shape_name(kind, id),
                index: editor.document().objects.len(),
                thread: editor.new_thread.clone(),
                kind,
                sides,
                shape: Shape::default(),
                preview: PreviewState::default(),
            });
            let _ = refresh_shape_preview(editor, state, input.modifiers);
            return true;
        }
        return false;
    }

    if input.clicked
        && let Some(model) = input.click_model
    {
        let center = snap_point(model, ctrl_down(input.modifiers));
        changed |= place_default_shape(editor, state, center);
    }
    changed
}
