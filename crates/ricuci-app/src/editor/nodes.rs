// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Nodes tool and the node drag of the Select tool (ADR 0015, points 4
//! and 9; ADR 0017, point 1).

use eframe::egui::Rect;
use ricuci_doc::{
    Command, CommandKind, Node, NodeKind, NodePart, ObjectBody, ObjectId, Path, Seg, Shape,
    Vec2 as ModelVec2, flatten,
};

use crate::camera::Camera;
use crate::editor::{Editor, NodeRef};

use super::tools::{
    Gesture, GestureKind, NodeEdit, PointerInput, PreviewState, ToolState, ctrl_down, set_preview,
    single_shape, snap_point, tolerance_mm,
};

/// The current drag point of a node gesture.
fn gesture_current(gesture: &Gesture) -> ModelVec2 {
    match &gesture.kind {
        GestureKind::NodeDrag { current, .. } | GestureKind::HandleDrag { current, .. } => *current,
        _ => ModelVec2::ZERO,
    }
}

/// The snapshot to edit for `id`, on its main shape or on contour
/// `contour`, together with the node at `index`.
fn node_edit(
    editor: &Editor,
    id: ObjectId,
    contour: Option<usize>,
    index: usize,
) -> Option<(NodeEdit, ModelVec2)> {
    let object = editor.document().object(id)?;
    let ObjectBody::Shape {
        shape, contours, ..
    } = &object.body
    else {
        return None;
    };
    let edit = match contour {
        None => NodeEdit::Main {
            nodes: shape.nodes.clone(),
            closed: shape.closed,
        },
        Some(ci) => {
            contours.get(ci)?;
            NodeEdit::Contour {
                contours: contours.clone(),
                index: ci,
            }
        }
    };
    let pos = edit.nodes().get(index)?.pos;
    Some((edit, pos))
}

/// The handles of node `index` of `id`, on its main shape or on contour
/// `contour`.
fn node_handles(
    editor: &Editor,
    id: ObjectId,
    contour: Option<usize>,
    index: usize,
) -> Option<(ModelVec2, ModelVec2)> {
    let object = editor.document().object(id)?;
    let ObjectBody::Shape {
        shape, contours, ..
    } = &object.body
    else {
        return None;
    };
    match contour {
        None => shape.handles(index),
        Some(ci) => contours.get(ci)?.shape.handles(index),
    }
}

/// Starts dragging node `index` of shape `id` from `press` to `current`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_node_drag(
    editor: &mut Editor,
    state: &mut ToolState,
    id: ObjectId,
    contour: Option<usize>,
    index: usize,
    press: ModelVec2,
    current: ModelVec2,
    snap: bool,
) -> bool {
    let Some((edit, start_node)) = node_edit(editor, id, contour, index) else {
        return false;
    };
    editor.set_selected_node(Some(NodeRef {
        object: id,
        contour,
        index,
    }));
    let mut gesture = Gesture {
        kind: GestureKind::NodeDrag {
            id,
            index,
            edit,
            start_node,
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
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_handle_drag(
    editor: &mut Editor,
    state: &mut ToolState,
    id: ObjectId,
    contour: Option<usize>,
    index: usize,
    part: NodePart,
    press: ModelVec2,
    current: ModelVec2,
) -> bool {
    let Some(base_handles) = node_handles(editor, id, contour, index) else {
        return false;
    };
    if base_handles.0 == ModelVec2::ZERO && base_handles.1 == ModelVec2::ZERO {
        return false;
    }
    let Some((edit, _)) = node_edit(editor, id, contour, index) else {
        return false;
    };
    editor.set_selected_node(Some(NodeRef {
        object: id,
        contour,
        index,
    }));
    let mut gesture = Gesture {
        kind: GestureKind::HandleDrag {
            id,
            index,
            part,
            base_handles,
            edit,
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
            edit,
            start_node,
            start,
            current: stored,
        } => {
            *stored = current;
            let delta = current - *start;
            let mut new_edit = edit.clone();
            if let Some(node) = new_edit.node_mut(*index) {
                let moved = *start_node + delta;
                node.pos = if snap { snap_point(moved, true) } else { moved };
            }
            if delta == ModelVec2::ZERO {
                None
            } else {
                Some(new_edit.command(*id))
            }
        }
        GestureKind::HandleDrag {
            id,
            index,
            part,
            base_handles,
            edit,
            start,
            current: stored,
        } => {
            *stored = current;
            let delta = current - *start;
            let mut new_edit = edit.clone();
            if let Some(node) = new_edit.node_mut(*index) {
                let (base_in, base_out) = *base_handles;
                let (handle_in, handle_out) = match *part {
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
                Some(new_edit.command(*id))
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
    let Some(NodeRef {
        object,
        contour,
        index,
    }) = editor.selected_node()
    else {
        return false;
    };
    let (command, kind) = {
        let Some(obj) = editor.document().object(object) else {
            return false;
        };
        let ObjectBody::Shape {
            shape, contours, ..
        } = &obj.body
        else {
            return false;
        };
        match contour {
            None => {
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
                (
                    Command::SetNodes {
                        id: object,
                        nodes,
                        closed: shape.closed,
                    },
                    CommandKind::EditNodes,
                )
            }
            Some(ci) => {
                let Some(contour_shape) = contours.get(ci) else {
                    return false;
                };
                if contour_shape.shape.nodes.len() <= Shape::MIN_CLOSED_NODES
                    || index >= contour_shape.shape.nodes.len()
                {
                    return false;
                }
                let mut new_contours = contours.clone();
                new_contours[ci].shape.nodes.remove(index);
                (
                    Command::SetContours {
                        id: object,
                        contours: new_contours,
                    },
                    CommandKind::Contours,
                )
            }
        }
    };
    if editor.execute_as(command, kind).is_ok() {
        editor.set_selected_node(None);
        true
    } else {
        false
    }
}

/// Closest point of the segment from `a` to `b` to `p`, with its squared
/// distance.
fn project_segment(p: ModelVec2, a: ModelVec2, b: ModelVec2) -> (f64, ModelVec2) {
    let v = b - a;
    let length = v.length_squared();
    let t = if length == 0.0 {
        0.0
    } else {
        ((p - a).dot(v) / length).clamp(0.0, 1.0)
    };
    let q = a + v * t;
    ((p - q).length_squared(), q)
}

/// Closest point of segment `seg` of `shape` to `p`: distance and point.
fn closest_on_segment(shape: &Shape, seg: usize, p: ModelVec2) -> Option<(f64, ModelVec2)> {
    let n = shape.nodes.len();
    if seg >= n || (!shape.closed && seg + 1 >= n) {
        return None;
    }
    let j = (seg + 1) % n;
    let a = shape.nodes[seg].pos;
    let b = shape.nodes[j].pos;
    let (_, out) = shape.handles(seg)?;
    let (inn, _) = shape.handles(j)?;
    if out == ModelVec2::ZERO && inn == ModelVec2::ZERO {
        let (dist2, q) = project_segment(p, a, b);
        return Some((dist2.sqrt(), q));
    }
    let path = Path {
        start: a,
        segs: vec![Seg::Cubic(a + out, b + inn, b)],
        closed: false,
    };
    let vertices = flatten(&path, 0.05)?;
    let mut best: Option<(f64, ModelVec2)> = None;
    for pair in vertices.windows(2) {
        let (dist2, q) = project_segment(p, pair[0].point, pair[1].point);
        if best.is_none_or(|(d, _)| dist2 < d * d) {
            best = Some((dist2, q));
        }
    }
    best.map(|(dist2, q)| (dist2.sqrt(), q))
}

/// Point of the cubic `p0 p1 p2 p3` at `t`.
fn cubic_at(p: [ModelVec2; 4], t: f64) -> ModelVec2 {
    let u = 1.0 - t;
    p[0] * (u * u * u) + p[1] * (3.0 * u * u * t) + p[2] * (3.0 * u * t * t) + p[3] * (t * t * t)
}

/// Parameter of the point of the cubic `p` nearest to `point`: a coarse scan
/// refined by a ternary search around the best sample.
fn nearest_t(p: [ModelVec2; 4], point: ModelVec2) -> f64 {
    const STEPS: u32 = 256;
    let distance = |t: f64| cubic_at(p, t).distance(point);
    let mut best = 0.0;
    let mut best_d = f64::INFINITY;
    for i in 0..=STEPS {
        let t = f64::from(i) / f64::from(STEPS);
        let d = distance(t);
        if d < best_d {
            best_d = d;
            best = t;
        }
    }
    let step = 1.0 / f64::from(STEPS);
    let (mut lo, mut hi) = ((best - step).max(0.0), (best + step).min(1.0));
    for _ in 0..40 {
        let a = lo + (hi - lo) / 3.0;
        let b = hi - (hi - lo) / 3.0;
        if distance(a) < distance(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    (lo + hi) * 0.5
}

/// The nodes of `shape` with a node added on segment `seg`, at the point of
/// the segment nearest to `point`, without changing the outline: the cubic is
/// split there (de Casteljau) and the two nodes of the segment keep the
/// handles they had, made explicit (an Auto node would otherwise recompute
/// them from the new neighbour). A straight segment between corners gets a
/// corner. `None` for a segment out of range.
fn split_nodes(shape: &Shape, seg: usize, point: ModelVec2) -> Option<Vec<Node>> {
    let n = shape.nodes.len();
    if seg >= n || (!shape.closed && seg + 1 >= n) {
        return None;
    }
    let j = (seg + 1) % n;
    let (in_i, out_i) = shape.handles(seg)?;
    let (in_j, out_j) = shape.handles(j)?;
    let p0 = shape.nodes[seg].pos;
    let p3 = shape.nodes[j].pos;
    let p = [p0, p0 + out_i, p3 + in_j, p3];
    let t = nearest_t(p, point);
    let q0 = p[0].lerp(p[1], t);
    let q1 = p[1].lerp(p[2], t);
    let q2 = p[2].lerp(p[3], t);
    let r0 = q0.lerp(q1, t);
    let r1 = q1.lerp(q2, t);
    let s = r0.lerp(r1, t);
    let explicit = |kind: NodeKind, handle_in: ModelVec2, handle_out: ModelVec2| {
        if kind == NodeKind::Corner && handle_in == ModelVec2::ZERO && handle_out == ModelVec2::ZERO
        {
            NodeKind::Corner
        } else {
            NodeKind::Curve {
                handle_in,
                handle_out,
            }
        }
    };
    let mut nodes = shape.nodes.clone();
    nodes[seg].kind = explicit(nodes[seg].kind, in_i, q0 - p0);
    nodes[j].kind = explicit(nodes[j].kind, q2 - p3, out_j);
    let kind = if out_i == ModelVec2::ZERO && in_j == ModelVec2::ZERO {
        NodeKind::Corner
    } else {
        NodeKind::Curve {
            handle_in: r0 - s,
            handle_out: r1 - s,
        }
    };
    nodes.insert(seg + 1, Node::new(s, kind));
    Some(nodes)
}

/// Adds a node on the stroke (main shape or more contour) of `id` nearest to
/// `point`, when one is within `tolerance`.
fn add_node_on_stroke(editor: &mut Editor, id: ObjectId, point: ModelVec2, tolerance: f64) -> bool {
    struct Found {
        dist: f64,
        contour: Option<usize>,
        seg: usize,
    }
    let found = {
        let Some(object) = editor.document().object(id) else {
            return false;
        };
        let ObjectBody::Shape {
            shape, contours, ..
        } = &object.body
        else {
            return false;
        };
        let mut best: Option<Found> = None;
        let search = |contour: Option<usize>, s: &Shape, best: &mut Option<Found>| {
            let n = s.nodes.len();
            let segments = if s.closed { n } else { n.saturating_sub(1) };
            for seg in 0..segments {
                let Some((dist, _)) = closest_on_segment(s, seg, point) else {
                    continue;
                };
                if dist <= tolerance && best.as_ref().is_none_or(|b| dist < b.dist) {
                    *best = Some(Found { dist, contour, seg });
                }
            }
        };
        search(None, shape, &mut best);
        for (index, contour) in contours.iter().enumerate() {
            search(Some(index), &contour.shape, &mut best);
        }
        best
    };
    let Some(found) = found else {
        return false;
    };
    let command = {
        let Some(object) = editor.document().object(id) else {
            return false;
        };
        let ObjectBody::Shape {
            shape, contours, ..
        } = &object.body
        else {
            return false;
        };
        match found.contour {
            None => {
                let Some(nodes) = split_nodes(shape, found.seg, point) else {
                    return false;
                };
                Command::SetNodes {
                    id,
                    nodes,
                    closed: shape.closed,
                }
            }
            Some(ci) => {
                let mut new_contours = contours.clone();
                let Some(contour) = new_contours.get_mut(ci) else {
                    return false;
                };
                let Some(nodes) = split_nodes(&contour.shape, found.seg, point) else {
                    return false;
                };
                contour.shape.nodes = nodes;
                Command::SetContours {
                    id,
                    contours: new_contours,
                }
            }
        }
    };
    let kind = if found.contour.is_some() {
        CommandKind::Contours
    } else {
        CommandKind::EditNodes
    };
    if editor.execute_as(command, kind).is_ok() {
        editor.set_selected_node(Some(NodeRef {
            object: id,
            contour: found.contour,
            index: found.seg + 1,
        }));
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
                    hit.contour,
                    hit.index,
                    press,
                    current,
                    ctrl_down(input.modifiers),
                ),
                NodePart::HandleIn | NodePart::HandleOut => start_handle_drag(
                    editor,
                    state,
                    id,
                    hit.contour,
                    hit.index,
                    hit.part,
                    press,
                    current,
                ),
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

    if input.double_clicked
        && let Some(click) = input.click_model
        && let Some(id) = single_shape(editor)
        && editor
            .document()
            .pick_node(id, click, tolerance, false)
            .is_none()
        && add_node_on_stroke(editor, id, click, tolerance)
    {
        return true;
    }

    if input.clicked
        && let Some(click) = input.click_model
    {
        if let Some(id) = single_shape(editor)
            && let Some(hit) = editor.document().pick_node(id, click, tolerance, true)
        {
            editor.set_selected_node(Some(NodeRef {
                object: id,
                contour: hit.contour,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Largest distance from a vertex of `a` to the polyline `b`.
    fn deviation(a: &[ModelVec2], b: &[ModelVec2]) -> f64 {
        a.iter()
            .map(|&p| {
                b.windows(2)
                    .map(|w| project_segment(p, w[0], w[1]).0.sqrt())
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn adding_a_node_keeps_the_outline() {
        let shapes = [
            Shape::ellipse(ModelVec2::new(0.0, 0.0), 30.0, 18.0),
            Shape::heart(ModelVec2::new(0.0, 0.0), 25.0, 22.0),
            Shape::rect(ModelVec2::new(-10.0, -5.0), ModelVec2::new(10.0, 5.0)),
        ];
        for shape in shapes {
            let before = shape.outline(0.01).expect("outline");
            for seg in 0..shape.nodes.len() {
                let j = (seg + 1) % shape.nodes.len();
                let target = shape.nodes[seg].pos.lerp(shape.nodes[j].pos, 0.37);
                let nodes = split_nodes(&shape, seg, target).expect("split");
                assert_eq!(nodes.len(), shape.nodes.len() + 1);
                let after = Shape {
                    nodes,
                    closed: shape.closed,
                }
                .outline(0.01)
                .expect("outline");
                let d = deviation(&after, &before).max(deviation(&before, &after));
                assert!(d < 0.02, "segment {seg}: the outline moved by {d} mm");
            }
        }
    }

    #[test]
    fn a_node_on_a_straight_side_is_a_corner() {
        let shape = Shape::rect(ModelVec2::new(0.0, 0.0), ModelVec2::new(10.0, 4.0));
        let nodes = split_nodes(&shape, 0, ModelVec2::new(0.0, 2.0)).expect("split");
        assert!(nodes.iter().all(|n| n.kind == NodeKind::Corner));
        assert!(nodes[1].pos.distance(ModelVec2::new(0.0, 2.0)) < 1e-9);
    }
}
