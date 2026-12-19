// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Nodes tool and the node drag of the Select tool (ADR 0015, points 4
//! and 9).

use eframe::egui::Rect;
use ricuci_doc::{
    Command, CommandKind, NodeKind, NodePart, ObjectBody, ObjectId, Shape, Vec2 as ModelVec2,
};

use crate::camera::Camera;
use crate::editor::{Editor, NodeRef};

use super::tools::{
    Gesture, GestureKind, PointerInput, PreviewState, ToolState, ctrl_down, set_preview,
    single_shape, snap_point, tolerance_mm,
};

/// The current drag point of a node gesture.
fn gesture_current(gesture: &Gesture) -> ModelVec2 {
    match &gesture.kind {
        GestureKind::NodeDrag { current, .. } | GestureKind::HandleDrag { current, .. } => *current,
        _ => ModelVec2::ZERO,
    }
}

/// Starts dragging node `index` of shape `id` from `press` to `current`.
pub(crate) fn start_node_drag(
    editor: &mut Editor,
    state: &mut ToolState,
    id: ObjectId,
    index: usize,
    press: ModelVec2,
    current: ModelVec2,
    snap: bool,
) -> bool {
    let (nodes, closed, start_node) = {
        let Some(object) = editor.document().object(id) else {
            return false;
        };
        let ObjectBody::Shape { shape, .. } = &object.body else {
            return false;
        };
        let Some(node) = shape.nodes.get(index) else {
            return false;
        };
        (shape.nodes.clone(), shape.closed, node.pos)
    };
    editor.set_selected_node(Some(NodeRef {
        object: id,
        contour: None,
        index,
    }));
    let mut gesture = Gesture {
        kind: GestureKind::NodeDrag {
            id,
            index,
            start_node,
            nodes,
            closed,
            start: press,
            current,
        },
        preview: PreviewState::default(),
    };
    let changed = update_node_preview(editor, &mut gesture, current, false, snap);
    state.gesture = Some(gesture);
    changed
}

/// Starts dragging handle `part` of node `index` of shape `id`.
pub(crate) fn start_handle_drag(
    editor: &mut Editor,
    state: &mut ToolState,
    id: ObjectId,
    index: usize,
    part: NodePart,
    press: ModelVec2,
    current: ModelVec2,
) -> bool {
    let (nodes, closed, base_handles) = {
        let Some(object) = editor.document().object(id) else {
            return false;
        };
        let ObjectBody::Shape { shape, .. } = &object.body else {
            return false;
        };
        let Some(handles) = shape.handles(index) else {
            return false;
        };
        if handles.0 == ModelVec2::ZERO && handles.1 == ModelVec2::ZERO {
            return false;
        }
        (shape.nodes.clone(), shape.closed, handles)
    };
    editor.set_selected_node(Some(NodeRef {
        object: id,
        contour: None,
        index,
    }));
    let mut gesture = Gesture {
        kind: GestureKind::HandleDrag {
            id,
            index,
            part,
            base_handles,
            nodes,
            closed,
            start: press,
            current,
        },
        preview: PreviewState::default(),
    };
    let changed = update_node_preview(editor, &mut gesture, current, false, false);
    state.gesture = Some(gesture);
    changed
}

/// Updates the preview of a node or handle drag and returns whether it
/// changed.
fn update_node_preview(
    editor: &mut Editor,
    gesture: &mut Gesture,
    current: ModelVec2,
    alt: bool,
    snap: bool,
) -> bool {
    let command = match &mut gesture.kind {
        GestureKind::NodeDrag {
            id,
            index,
            start_node,
            nodes,
            closed,
            start,
            current: stored,
        } => {
            *stored = current;
            let delta = current - *start;
            let mut new_nodes = nodes.clone();
            if let Some(node) = new_nodes.get_mut(*index) {
                let moved = *start_node + delta;
                node.pos = if snap { snap_point(moved, true) } else { moved };
            }
            if delta == ModelVec2::ZERO {
                None
            } else {
                Some(Command::SetNodes {
                    id: *id,
                    nodes: new_nodes,
                    closed: *closed,
                })
            }
        }
        GestureKind::HandleDrag {
            id,
            index,
            part,
            base_handles,
            nodes,
            closed,
            start,
            current: stored,
        } => {
            *stored = current;
            let delta = current - *start;
            let mut new_nodes = nodes.clone();
            if let Some(node) = new_nodes.get_mut(*index) {
                let (base_in, base_out) = *base_handles;
                let (handle_in, handle_out) = match part {
                    NodePart::HandleIn => {
                        let handle_in = base_in + delta;
                        let handle_out = if alt { base_out } else { -handle_in };
                        (handle_in, handle_out)
                    }
                    NodePart::HandleOut => {
                        let handle_out = base_out + delta;
                        let handle_in = if alt { base_in } else { -handle_out };
                        (handle_in, handle_out)
                    }
                    NodePart::Node => (base_in, base_out),
                };
                node.kind = NodeKind::Curve {
                    handle_in,
                    handle_out,
                };
            }
            if delta == ModelVec2::ZERO {
                None
            } else {
                Some(Command::SetNodes {
                    id: *id,
                    nodes: new_nodes,
                    closed: *closed,
                })
            }
        }
        _ => None,
    };
    set_preview(editor, &mut gesture.preview, command).changed
}

/// Continues the active node gesture and commits it on release.
pub(crate) fn continue_gesture(
    editor: &mut Editor,
    input: &PointerInput,
    state: &mut ToolState,
) -> bool {
    let mut changed = false;
    if let Some(gesture) = state.gesture.as_mut() {
        let current = input
            .pointer_model
            .unwrap_or_else(|| gesture_current(gesture));
        changed |= update_node_preview(
            editor,
            gesture,
            current,
            input.modifiers.alt,
            ctrl_down(input.modifiers),
        );
        if input.drag_stopped {
            let kind = gesture.kind.command_kind();
            if editor.in_preview() {
                let _ = editor.commit(Some(kind));
            }
            state.gesture = None;
            changed = true;
        }
    }
    changed
}

/// Removes the node chosen in the Nodes tool if the shape keeps enough nodes.
pub(crate) fn delete_selected_node(editor: &mut Editor) -> bool {
    if editor.in_preview() {
        return false;
    }
    let Some(NodeRef { object, index, .. }) = editor.selected_node() else {
        return false;
    };
    let (nodes, closed) = {
        let Some(obj) = editor.document().object(object) else {
            return false;
        };
        let ObjectBody::Shape { shape, .. } = &obj.body else {
            return false;
        };
        let min = if shape.closed {
            Shape::MIN_CLOSED_NODES
        } else {
            Shape::MIN_OPEN_NODES
        };
        if shape.nodes.len() <= min || index >= shape.nodes.len() {
            return false;
        }
        let mut nodes = shape.nodes.clone();
        nodes.remove(index);
        (nodes, shape.closed)
    };
    let command = Command::SetNodes {
        id: object,
        nodes,
        closed,
    };
    if editor.execute_as(command, CommandKind::EditNodes).is_ok() {
        editor.set_selected_node(None);
        true
    } else {
        false
    }
}

/// Input of the Nodes tool.
pub(crate) fn interact(
    editor: &mut Editor,
    camera: &Camera,
    _viewport: Rect,
    input: &PointerInput,
    state: &mut ToolState,
) -> bool {
    if state.gesture.is_some() {
        return continue_gesture(editor, input, state);
    }

    let tolerance = tolerance_mm(camera);

    if input.drag_started {
        let Some(press) = input.press_model else {
            return false;
        };
        let current = input.pointer_model.unwrap_or(press);
        if let Some(id) = single_shape(editor)
            && let Some(hit) = editor.document().pick_node(id, press, tolerance, true)
        {
            return match hit.part {
                NodePart::Node => start_node_drag(
                    editor,
                    state,
                    id,
                    hit.index,
                    press,
                    current,
                    ctrl_down(input.modifiers),
                ),
                NodePart::HandleIn | NodePart::HandleOut => {
                    start_handle_drag(editor, state, id, hit.index, hit.part, press, current)
                }
            };
        }
        if let Some(id) = editor.document().pick(press, tolerance) {
            if !editor.is_selected(id) {
                editor.set_selection(vec![id]);
            }
            return true;
        }
        return false;
    }

    if input.clicked
        && let Some(click) = input.click_model
    {
        if let Some(id) = single_shape(editor)
            && let Some(hit) = editor.document().pick_node(id, click, tolerance, true)
        {
            editor.set_selected_node(Some(NodeRef {
                object: id,
                contour: None,
                index: hit.index,
            }));
            return true;
        }
        if let Some(id) = editor.document().pick(click, tolerance) {
            let already = editor.selection().len() == 1 && editor.selection()[0] == id;
            if already {
                if editor.selected_node().is_some() {
                    editor.set_selected_node(None);
                    return true;
                }
            } else {
                editor.set_selection(vec![id]);
                return true;
            }
        } else if !editor.selection().is_empty() || editor.selected_node().is_some() {
            editor.clear_selection();
            editor.set_selected_node(None);
            return true;
        }
    }
    false
}
