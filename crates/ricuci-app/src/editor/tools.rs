// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared state and input rules of the canvas tools (ADR 0015, points 4, 5,
//! 9 and 10).
//!
//! The tools live in the modules of this folder; this module turns the egui
//! pointer and keyboard into a small [`PointerInput`], dispatches to the
//! active tool, keeps the gesture state across frames and handles undo of a
//! gesture with [`set_preview`].

use eframe::egui::{
    self, CursorIcon, Event, Key, Modifiers, PointerButton, Pos2, Rect, Response, Ui,
};
use ricuci_doc::auto::AutoEffect;
use ricuci_doc::{
    Bounds, Command, CommandKind, Contour, Node, NodePart, ObjectBody, ObjectId, TransformOp,
    Vec2 as ModelVec2,
};

use crate::camera::Camera;
use crate::editor::{Editor, Tool};

use super::{draw, measure, nodes, select};

/// Selection tolerance on screen, in points.
pub const TOLERANCE_PT: f32 = 6.0;
/// Grid step of the Ctrl snap, mm.
pub const SNAP_MM: f64 = 2.5;
/// Side of a scale handle and of a node square, in points.
pub const HANDLE_SIZE_PT: f32 = 8.0;
/// Radius around a scale handle that catches the pointer, in points.
pub const HANDLE_HIT_PT: f32 = 7.0;
/// Distance of the rotation handle above the top side, in points.
pub const ROTATE_DISTANCE_PT: f32 = 28.0;
/// Radius around the rotation handle that catches the pointer, in points.
pub const ROTATE_HIT_PT: f32 = 9.0;
/// Radius of a handle dot, in points.
pub const HANDLE_DOT_PT: f32 = 3.5;
/// Radius of the placed nodes of a drawing line, in points.
pub const NODE_DOT_PT: f32 = 3.5;
/// Radius of the first node of a fill when the pointer is close, in points.
pub const FIRST_NODE_NEAR_PT: f32 = 7.0;

/// The eight scale handles and the rotation handle of the selection box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Handle {
    /// Top-left corner (scales both axes).
    Nw,
    /// Top side (scales y).
    N,
    /// Top-right corner (scales both axes).
    Ne,
    /// Right side (scales x).
    E,
    /// Bottom-right corner (scales both axes).
    Se,
    /// Bottom side (scales y).
    S,
    /// Bottom-left corner (scales both axes).
    Sw,
    /// Left side (scales x).
    W,
    /// Handle above the top side (rotates).
    Rotation,
}

impl Handle {
    /// The cursor shown over the handle.
    #[must_use]
    pub const fn cursor(self) -> CursorIcon {
        match self {
            Self::Nw | Self::Se => CursorIcon::ResizeNwSe,
            Self::Ne | Self::Sw => CursorIcon::ResizeNeSw,
            Self::N | Self::S => CursorIcon::ResizeVertical,
            Self::E | Self::W => CursorIcon::ResizeHorizontal,
            Self::Rotation => CursorIcon::Alias,
        }
    }
}

/// What the pointer and the keyboard did this frame.
#[derive(Debug, Clone)]
pub(crate) struct PointerInput {
    /// Latest pointer position, even outside the canvas.
    pub pointer: Option<Pos2>,
    /// Pointer on the canvas, if it is inside the viewport.
    pub hover: Option<Pos2>,
    /// `pointer` in model millimetres.
    pub pointer_model: Option<ModelVec2>,
    /// Pointer on the canvas in model millimetres.
    pub hover_model: Option<ModelVec2>,
    /// Position of a click (on release) in model millimetres.
    pub click_model: Option<ModelVec2>,
    /// Where the active press started, in screen points.
    pub press_origin: Option<Pos2>,
    /// Where the active press started, in model millimetres.
    pub press_model: Option<ModelVec2>,
    /// Keyboard modifiers of this frame.
    pub modifiers: Modifiers,
    /// Space is held: the view pans instead of the tool acting.
    pub space_down: bool,
    /// Primary click on release.
    pub clicked: bool,
    /// Double click of the primary button.
    pub double_clicked: bool,
    /// A primary drag started this frame.
    pub drag_started: bool,
    /// The primary button is dragging the canvas.
    pub dragged: bool,
    /// The primary button was released (ends a gesture).
    pub drag_stopped: bool,
}

/// State of the preview of a gesture (ADR 0013, point 7).
#[derive(Debug, Default)]
pub(crate) struct PreviewState {
    /// The last command asked for; `None` means no preview was asked yet,
    /// `Some(None)` a no-op that cancelled the preview.
    last_attempted: Option<Option<Command>>,
    /// The last command that the document accepted.
    last_valid: Option<Command>,
}

/// Result of asking the editor to show `command`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreviewResult {
    /// The document or the preview changed this frame.
    pub changed: bool,
    /// `command` is the one currently shown as the preview.
    pub valid: bool,
}

/// A notice for the application after adding an object: the automatic hole
/// or merge that `Editor::add_object` applied.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AddNotice {
    /// What the addition did besides adding.
    pub effect: AutoEffect,
    /// The id of the object that was added (ignored in a merge).
    pub added: ObjectId,
}

/// The shape a node drag edits: the main shape or one more contour.
#[derive(Debug, Clone)]
pub(crate) enum NodeEdit {
    /// Nodes of the main shape and whether it is closed.
    Main {
        /// Nodes.
        nodes: Vec<Node>,
        /// Closed shape.
        closed: bool,
    },
    /// More contours of a fill, with the contour being edited.
    Contour {
        /// All contours of the object.
        contours: Vec<Contour>,
        /// Index of the contour being edited.
        index: usize,
    },
}

impl NodeEdit {
    /// `true` when it edits a more contour rather than the main shape.
    #[must_use]
    pub(crate) fn is_contour(&self) -> bool {
        matches!(self, Self::Contour { .. })
    }

    /// Nodes of the edited shape.
    #[must_use]
    pub(crate) fn nodes(&self) -> &[Node] {
        match self {
            Self::Main { nodes, .. } => nodes,
            Self::Contour { contours, index } => contours
                .get(*index)
                .map_or(&[], |contour| contour.shape.nodes.as_slice()),
        }
    }

    /// A node of the edited shape.
    pub(crate) fn node_mut(&mut self, index: usize) -> Option<&mut Node> {
        match self {
            Self::Main { nodes, .. } => nodes.get_mut(index),
            Self::Contour {
                contours,
                index: ci,
            } => contours.get_mut(*ci)?.shape.nodes.get_mut(index),
        }
    }

    /// The command that applies the edited nodes to `id`.
    #[must_use]
    pub(crate) fn command(&self, id: ObjectId) -> Command {
        match self {
            Self::Main { nodes, closed } => Command::SetNodes {
                id,
                nodes: nodes.clone(),
                closed: *closed,
            },
            Self::Contour { contours, .. } => Command::SetContours {
                id,
                contours: contours.clone(),
            },
        }
    }
}

/// What one drag does.
#[derive(Debug)]
pub(crate) enum GestureKind {
    /// Moves the selection by the pointer delta.
    MoveObjects {
        ids: Vec<ObjectId>,
        start: ModelVec2,
        current: ModelVec2,
    },
    /// Rubber-band selection of the objects fully inside the rectangle.
    Marquee {
        start: ModelVec2,
        current: ModelVec2,
        additive: bool,
    },
    /// Scales the selection from one handle.
    Scale {
        ids: Vec<ObjectId>,
        bounds: Bounds,
        handle: Handle,
        current: ModelVec2,
    },
    /// Rotates the selection about its centre.
    Rotate {
        ids: Vec<ObjectId>,
        center: ModelVec2,
        start_angle: f64,
        current: ModelVec2,
    },
    /// Moves one node of a shape or of one of its more contours.
    NodeDrag {
        id: ObjectId,
        index: usize,
        edit: NodeEdit,
        start_node: ModelVec2,
        start: ModelVec2,
        current: ModelVec2,
    },
    /// Moves one handle of a curve node.
    HandleDrag {
        id: ObjectId,
        index: usize,
        part: NodePart,
        base_handles: (ModelVec2, ModelVec2),
        edit: NodeEdit,
        start: ModelVec2,
        current: ModelVec2,
    },
}

impl GestureKind {
    /// Label of the history step when the gesture is committed.
    #[must_use]
    pub fn command_kind(&self) -> CommandKind {
        match self {
            Self::MoveObjects { .. } => CommandKind::Move,
            Self::Marquee { .. } => CommandKind::Edit,
            Self::Scale { .. } => CommandKind::Scale,
            Self::Rotate { .. } => CommandKind::Rotate,
            Self::NodeDrag { edit, .. } | Self::HandleDrag { edit, .. } => {
                if edit.is_contour() {
                    CommandKind::Contours
                } else {
                    CommandKind::EditNodes
                }
            }
        }
    }
}

/// A drag in progress.
#[derive(Debug)]
pub(crate) struct Gesture {
    /// What the drag does.
    pub kind: GestureKind,
    /// Preview bookkeeping.
    pub preview: PreviewState,
}

/// State of the tools across frames; owned by [`crate::canvas::CanvasState`].
#[derive(Debug, Default)]
pub struct ToolState {
    /// The tool shown on the last frame, to cancel on a change.
    last_tool: Option<Tool>,
    /// The active drag, if any.
    pub(crate) gesture: Option<Gesture>,
    /// The line, column or fill being drawn.
    pub(crate) drawing: Option<draw::Drawing>,
    /// The shape being dragged.
    pub(crate) shape_drag: Option<draw::ShapeDrag>,
    /// The last measure, kept until the next one or Esc.
    pub(crate) measure: Option<measure::Measure>,
    /// The measure being dragged.
    pub(crate) measure_drag: Option<measure::Measure>,
    /// The object under the pointer, for the light outline.
    pub(crate) hover: Option<ObjectId>,
    /// Notice of the last addition with automatic holes or merge, for the
    /// application to show.
    pub(crate) notice: Option<AddNotice>,
}

impl ToolState {
    /// Consumes the notice of an automatic hole or merge, if any.
    pub(crate) fn take_notice(&mut self) -> Option<AddNotice> {
        self.notice.take()
    }
}

/// Screen points to model millimetres.
#[must_use]
pub fn to_model(camera: &Camera, viewport: Rect, pos: Pos2) -> ModelVec2 {
    let p = camera.to_model(pos, viewport);
    ModelVec2::new(f64::from(p.x), f64::from(p.y))
}

/// Model millimetres to screen points.
#[must_use]
pub fn to_screen(camera: &Camera, viewport: Rect, p: ModelVec2) -> Pos2 {
    camera.to_screen(egui::vec2(p.x as f32, p.y as f32), viewport)
}

/// Selection tolerance in model millimetres.
#[must_use]
pub fn tolerance_mm(camera: &Camera) -> f64 {
    let scale = f64::from(camera.points_per_mm());
    if scale > 0.0 {
        f64::from(TOLERANCE_PT) / scale
    } else {
        0.0
    }
}

/// Snaps `p` to the [`SNAP_MM`] grid when `snap` is true.
#[must_use]
pub fn snap_point(p: ModelVec2, snap: bool) -> ModelVec2 {
    if snap {
        ModelVec2::new(
            (p.x / SNAP_MM).round() * SNAP_MM,
            (p.y / SNAP_MM).round() * SNAP_MM,
        )
    } else {
        p
    }
}

/// Ctrl (or the command key on macOS) is held.
#[must_use]
pub fn ctrl_down(modifiers: Modifiers) -> bool {
    modifiers.ctrl || modifiers.command
}

/// The bounding box of the selection, if any.
#[must_use]
pub fn selection_bounds(editor: &Editor) -> Option<Bounds> {
    editor.document().bounds_of(editor.selection())
}

/// Scale handles exist only when every selected object is a vector shape:
/// a stitch block cannot be scaled (ADR 0013, point 6).
#[must_use]
pub fn scale_handles_allowed(editor: &Editor) -> bool {
    !editor.selection().is_empty()
        && editor.selection().iter().all(|&id| {
            editor
                .document()
                .object(id)
                .is_some_and(|o| matches!(o.body, ObjectBody::Shape { .. }))
        })
}

/// The single selected vector shape, if the selection is exactly one shape.
#[must_use]
pub fn single_shape(editor: &Editor) -> Option<ObjectId> {
    let [id] = editor.selection() else {
        return None;
    };
    editor
        .document()
        .object(*id)
        .filter(|o| matches!(o.body, ObjectBody::Shape { .. }))
        .map(|o| o.id)
}

/// Screen rectangle of a model bounding box.
#[must_use]
pub fn bounds_screen_rect(camera: &Camera, viewport: Rect, bounds: Bounds) -> Rect {
    Rect::from_two_pos(
        to_screen(camera, viewport, bounds.min),
        to_screen(camera, viewport, bounds.max),
    )
}

/// Screen positions of the eight scale handles and the rotation handle.
#[must_use]
pub fn handle_positions(bounds: Bounds, camera: &Camera, viewport: Rect) -> [(Handle, Pos2); 9] {
    let rect = bounds_screen_rect(camera, viewport, bounds);
    let cx = rect.center().x;
    let cy = rect.center().y;
    let top = Pos2::new(cx, rect.top());
    [
        (Handle::Nw, rect.left_top()),
        (Handle::N, top),
        (Handle::Ne, rect.right_top()),
        (Handle::E, Pos2::new(rect.right(), cy)),
        (Handle::Se, rect.right_bottom()),
        (Handle::S, Pos2::new(cx, rect.bottom())),
        (Handle::Sw, rect.left_bottom()),
        (Handle::W, Pos2::new(rect.left(), cy)),
        (
            Handle::Rotation,
            Pos2::new(cx, rect.top() - ROTATE_DISTANCE_PT),
        ),
    ]
}

/// Picks the selection handle under `pointer` in screen points.
#[must_use]
pub fn hit_handle(
    bounds: Bounds,
    camera: &Camera,
    viewport: Rect,
    pointer: Pos2,
    scale_allowed: bool,
) -> Option<Handle> {
    let positions = handle_positions(bounds, camera, viewport);
    let rotation = positions
        .iter()
        .find(|(h, _)| *h == Handle::Rotation)
        .map(|(_, p)| *p)?;
    if rotation.distance(pointer) <= ROTATE_HIT_PT {
        return Some(Handle::Rotation);
    }
    if !scale_allowed {
        return None;
    }
    let mut best: Option<(f32, Handle)> = None;
    for (handle, pos) in positions {
        if handle == Handle::Rotation {
            continue;
        }
        let distance = pos.distance(pointer);
        if distance <= HANDLE_HIT_PT && best.is_none_or(|(d, _)| distance < d) {
            best = Some((distance, handle));
        }
    }
    best.map(|(_, h)| h)
}

/// Shows `command` as the gesture preview, starting every time from the
/// document before the gesture.
///
/// A refused command does not stop the gesture: the last valid preview is
/// shown again and stays in place. `None` cancels the preview (a no-op).
pub(crate) fn set_preview(
    editor: &mut Editor,
    preview: &mut PreviewState,
    command: Option<Command>,
) -> PreviewResult {
    if preview.last_attempted.as_ref() == Some(&command) {
        return PreviewResult {
            changed: false,
            valid: match &command {
                Some(c) => preview.last_valid.as_ref() == Some(c) && editor.in_preview(),
                None => !editor.in_preview(),
            },
        };
    }
    preview.last_attempted = Some(command.clone());
    match command {
        None => {
            let changed = editor.in_preview();
            if changed {
                editor.cancel();
            }
            preview.last_valid = None;
            PreviewResult {
                changed,
                valid: false,
            }
        }
        Some(cmd) => match editor.preview(cmd.clone()) {
            Ok(()) => {
                preview.last_valid = Some(cmd);
                PreviewResult {
                    changed: true,
                    valid: true,
                }
            }
            Err(_) => {
                let mut changed = true;
                if let Some(valid) = preview.last_valid.clone()
                    && editor.preview(valid).is_err()
                {
                    changed = editor.in_preview();
                }
                PreviewResult {
                    changed,
                    valid: false,
                }
            }
        },
    }
}

/// Cancels the active gesture, putting the document back as before it.
pub(crate) fn cancel_gesture(editor: &mut Editor, state: &mut ToolState) -> bool {
    if state.gesture.take().is_some() {
        if editor.in_preview() {
            editor.cancel();
        }
        return true;
    }
    false
}

/// Applies the canvas tools to `editor` for one frame and shows the cursor.
pub fn interact(
    ui: &mut Ui,
    editor: &mut Editor,
    camera: &Camera,
    viewport: Rect,
    response: &Response,
    state: &mut ToolState,
) {
    let tool = editor.tool;
    let mut changed = false;
    if state.last_tool.is_some_and(|last| last != tool) {
        changed |= cancel_gesture(editor, state);
        changed |= draw::cancel_drawing(editor, state);
        changed |= draw::cancel_shape(editor, state);
    }
    state.last_tool = Some(tool);

    let (modifiers, space_down, latest_pos, raw_hover, press_origin, primary_released) =
        ui.input(|i| {
            (
                i.modifiers,
                i.key_down(Key::Space),
                i.pointer.latest_pos(),
                i.pointer.hover_pos().filter(|p| viewport.contains(*p)),
                i.pointer.press_origin(),
                i.pointer.primary_released(),
            )
        });
    let press_origin = press_origin.filter(|p| viewport.contains(*p));
    let click_pos = response
        .interact_pointer_pos()
        .filter(|p| viewport.contains(*p));
    let input = PointerInput {
        pointer: latest_pos,
        hover: raw_hover,
        pointer_model: latest_pos.map(|p| to_model(camera, viewport, p)),
        hover_model: raw_hover.map(|p| to_model(camera, viewport, p)),
        click_model: click_pos
            .or(raw_hover)
            .map(|p| to_model(camera, viewport, p)),
        press_origin,
        press_model: press_origin.map(|p| to_model(camera, viewport, p)),
        modifiers,
        space_down,
        clicked: response.clicked_by(PointerButton::Primary) && !space_down,
        // egui counts a third quick click as a triple click, not a double:
        // after nodes placed in a quick rhythm the double click that ends a
        // line is a «triple» one.
        double_clicked: (response.double_clicked_by(PointerButton::Primary)
            || response.triple_clicked_by(PointerButton::Primary))
            && !space_down,
        drag_started: response.drag_started_by(PointerButton::Primary) && !space_down,
        dragged: response.dragged_by(PointerButton::Primary) && !space_down,
        drag_stopped: response.drag_stopped_by(PointerButton::Primary) || primary_released,
    };

    if !ui.ctx().egui_wants_keyboard_input() {
        changed |= handle_keys(ui, editor, state);
    }

    match tool {
        Tool::Select => changed |= select::interact(editor, camera, viewport, &input, state),
        Tool::Pan => {}
        Tool::Nodes => changed |= nodes::interact(editor, camera, viewport, &input, state),
        Tool::Line | Tool::Column | Tool::Fill => {
            changed |= draw::interact_stroke(editor, camera, viewport, &input, state);
        }
        Tool::Shapes => changed |= draw::interact_shapes(editor, camera, viewport, &input, state),
        Tool::Measure => {
            changed |= measure::interact(editor, camera, viewport, &input, state);
        }
    }

    // Hover outline of the object under the pointer in the editing tools.
    state.hover = if matches!(tool, Tool::Select | Tool::Nodes)
        && state.gesture.is_none()
        && state.drawing.is_none()
        && state.shape_drag.is_none()
    {
        input
            .hover_model
            .and_then(|m| editor.document().pick(m, tolerance_mm(camera)))
    } else {
        None
    };

    update_cursor(ui, editor, camera, viewport, &input, state);

    if changed {
        ui.ctx().request_repaint();
    }
}

/// Keyboard of the canvas: Esc, Enter, Backspace, Delete and the arrows.
fn handle_keys(ui: &mut Ui, editor: &mut Editor, state: &mut ToolState) -> bool {
    let mut changed = false;

    let has_cancel = state.gesture.is_some()
        || state.drawing.is_some()
        || state.shape_drag.is_some()
        || state.measure_drag.is_some()
        || state.measure.is_some();
    if has_cancel && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        if state.gesture.is_some() {
            changed |= cancel_gesture(editor, state);
        } else if state.drawing.is_some() {
            changed |= draw::cancel_drawing(editor, state);
        } else if state.shape_drag.is_some() {
            changed |= draw::cancel_shape(editor, state);
        } else if state.measure_drag.is_some() {
            state.measure_drag = None;
            changed = true;
        } else if state.measure.is_some() {
            state.measure = None;
            changed = true;
        }
    }

    let tool = editor.tool;
    if matches!(tool, Tool::Line | Tool::Column | Tool::Fill) && state.drawing.is_some() {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            changed |= draw::finish_drawing(editor, state);
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace)) {
            changed |= draw::remove_last_point(editor, state);
        }
    }

    if tool == Tool::Nodes && editor.selected_node().is_some() {
        let delete = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete));
        let backspace = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace));
        if delete || backspace {
            changed |= nodes::delete_selected_node(editor);
        }
    }

    if tool == Tool::Select
        && !editor.selection().is_empty()
        && state.gesture.is_none()
        && state.drawing.is_none()
        && state.shape_drag.is_none()
    {
        let arrows: Vec<(Key, Modifiers)> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if matches!(
                        key,
                        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown
                    ) && !modifiers.command
                        && !modifiers.ctrl
                        && !modifiers.alt =>
                    {
                        Some((*key, *modifiers))
                    }
                    _ => None,
                })
                .collect()
        });
        if !arrows.is_empty() {
            ui.input_mut(|i| {
                i.events.retain(|event| {
                    !matches!(
                        event,
                        Event::Key {
                            key: Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown,
                            pressed: true,
                            ..
                        }
                    )
                });
            });
            for (key, mods) in arrows {
                let step = if mods.shift { 1.0 } else { 0.1 };
                let delta = match key {
                    Key::ArrowLeft => ModelVec2::new(-step, 0.0),
                    Key::ArrowRight => ModelVec2::new(step, 0.0),
                    Key::ArrowUp => ModelVec2::new(0.0, step),
                    Key::ArrowDown => ModelVec2::new(0.0, -step),
                    _ => continue,
                };
                if move_selection(editor, delta) {
                    changed = true;
                }
            }
        }
    }

    changed
}

/// Moves the selection by `delta` as one history step.
fn move_selection(editor: &mut Editor, delta: ModelVec2) -> bool {
    if editor.selection().is_empty() || editor.in_preview() {
        return false;
    }
    let ids = editor.selection().to_vec();
    editor
        .execute(Command::Transform {
            ids,
            op: TransformOp::Translate(delta),
        })
        .is_ok()
}

/// Sets the cursor of the canvas for the active tool and what is under the
/// pointer.
fn update_cursor(
    ui: &Ui,
    editor: &Editor,
    camera: &Camera,
    viewport: Rect,
    input: &PointerInput,
    state: &ToolState,
) {
    let Some(pos) = input.hover else {
        return;
    };
    if input.space_down {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
        return;
    }
    let icon = match editor.tool {
        Tool::Pan => {
            if input.dragged || (input.pointer.is_some() && ui.input(|i| i.pointer.any_down())) {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            }
        }
        Tool::Line | Tool::Column | Tool::Fill | Tool::Shapes | Tool::Measure => {
            CursorIcon::Crosshair
        }
        Tool::Select => {
            if let Some(gesture) = &state.gesture {
                match gesture.kind {
                    GestureKind::MoveObjects { .. }
                    | GestureKind::NodeDrag { .. }
                    | GestureKind::HandleDrag { .. } => CursorIcon::Move,
                    GestureKind::Scale { handle, .. } => handle.cursor(),
                    GestureKind::Rotate { .. } => CursorIcon::Alias,
                    GestureKind::Marquee { .. } => CursorIcon::Crosshair,
                }
            } else if let Some(bounds) = selection_bounds(editor)
                && let Some(handle) =
                    hit_handle(bounds, camera, viewport, pos, scale_handles_allowed(editor))
            {
                handle.cursor()
            } else if let Some(id) = single_shape(editor)
                && let Some(model) = input.hover_model
                && editor
                    .document()
                    .pick_node(id, model, tolerance_mm(camera), false)
                    .is_some()
            {
                CursorIcon::Move
            } else if state.hover.is_some() {
                CursorIcon::PointingHand
            } else {
                CursorIcon::Default
            }
        }
        Tool::Nodes => {
            if let Some(id) = single_shape(editor)
                && let Some(model) = input.hover_model
                && editor
                    .document()
                    .pick_node(id, model, tolerance_mm(camera), true)
                    .is_some()
            {
                CursorIcon::Move
            } else if state.hover.is_some() {
                CursorIcon::PointingHand
            } else {
                CursorIcon::Default
            }
        }
    };
    ui.ctx().set_cursor_icon(icon);
}
