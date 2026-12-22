// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Select tool: pick, selection rectangle, move, scale, rotate, arrow
//! steps and the node squares of a single shape (ADR 0015, points 4, 9, 10).

use eframe::egui::{Modifiers, Rect};
use ricuci_doc::{Bounds, Command, CommandKind, ObjectId, TransformOp, Vec2 as ModelVec2};

use crate::camera::Camera;
use crate::editor::{Editor, NodeRef};

use super::nodes;
use super::tools::{
    Gesture, GestureKind, Handle, PointerInput, PreviewState, ToolState, ctrl_down, hit_handle,
    scale_handles_allowed, set_preview, single_shape, snap_point, tolerance_mm,
};

/// The current drag point of a gesture.
fn gesture_current(gesture: &Gesture) -> ModelVec2 {
    match &gesture.kind {
        GestureKind::MoveObjects { current, .. }
        | GestureKind::Marquee { current, .. }
        | GestureKind::Scale { current, .. }
        | GestureKind::Rotate { current, .. }
        | GestureKind::NodeDrag { current, .. }
        | GestureKind::HandleDrag { current, .. } => *current,
    }
}

/// The command of a scale handle drag.
fn scale_command(
    ids: &[ObjectId],
    bounds: Bounds,
    handle: Handle,
    current: ModelVec2,
    uniform: bool,
    from_center: bool,
) -> Option<Command> {
    let (hx, hy, x_axis, y_axis, left, bottom) = match handle {
        Handle::Nw => (bounds.min.x, bounds.max.y, true, true, true, false),
        Handle::N => (bounds.center().x, bounds.max.y, false, true, false, false),
        Handle::Ne => (bounds.max.x, bounds.max.y, true, true, false, false),
        Handle::E => (bounds.max.x, bounds.center().y, true, false, false, false),
        Handle::Se => (bounds.max.x, bounds.min.y, true, true, false, true),
        Handle::S => (bounds.center().x, bounds.min.y, false, true, false, true),
        Handle::Sw => (bounds.min.x, bounds.min.y, true, true, true, true),
        Handle::W => (bounds.min.x, bounds.center().y, true, false, true, false),
        Handle::Rotation => return None,
    };

    let (cx, mut sx) = if !x_axis {
        (bounds.center().x, 1.0)
    } else {
        let (center, original) = if from_center {
            let c = bounds.center().x;
            (c, hx - c)
        } else {
            let anchor = if left { bounds.max.x } else { bounds.min.x };
            (anchor, hx - anchor)
        };
        let factor = if original.abs() < 1e-12 {
            1.0
        } else {
            (current.x - center) / original
        };
        (center, factor)
    };
    let (cy, mut sy) = if !y_axis {
        (bounds.center().y, 1.0)
    } else {
        let (center, original) = if from_center {
            let c = bounds.center().y;
            (c, hy - c)
        } else {
            let anchor = if bottom { bounds.max.y } else { bounds.min.y };
            (anchor, hy - anchor)
        };
        let factor = if original.abs() < 1e-12 {
            1.0
        } else {
            (current.y - center) / original
        };
        (center, factor)
    };

    if uniform && x_axis && y_axis {
        let s = if (sx - 1.0).abs() >= (sy - 1.0).abs() {
            sx
        } else {
            sy
        };
        sx = s;
        sy = s;
    }

    if sx == 1.0 && sy == 1.0 {
        return None;
    }
    Some(Command::Transform {
        ids: ids.to_vec(),
        op: TransformOp::Scale {
            center: ModelVec2::new(cx, cy),
            sx,
            sy,
        },
    })
}

/// The command of a rotation drag: angle of `current` about `center` minus
/// the angle where the drag started.
fn rotate_command(
    ids: &[ObjectId],
    center: ModelVec2,
    start_angle: f64,
    current: ModelVec2,
    snap_15: bool,
) -> Option<Command> {
    let v = current - center;
    let angle = f64::atan2(v.y, v.x);
    let mut deg = (angle - start_angle).to_degrees();
    if snap_15 {
        deg = (deg / 15.0).round() * 15.0;
    }
    if deg.abs() < 1e-12 {
        return None;
    }
    Some(Command::Transform {
        ids: ids.to_vec(),
        op: TransformOp::Rotate { center, deg },
    })
}

/// Updates the preview of the active gesture at `current`.
fn update_gesture(
    editor: &mut Editor,
    gesture: &mut Gesture,
    current: ModelVec2,
    modifiers: Modifiers,
) -> bool {
    match &mut gesture.kind {
        GestureKind::MoveObjects {
            ids,
            start,
            current: stored,
        } => {
            *stored = current;
            let delta = snap_point(current - *start, ctrl_down(modifiers));
            let command = if delta == ModelVec2::ZERO {
                None
            } else {
                Some(Command::Transform {
                    ids: ids.clone(),
                    op: TransformOp::Translate(delta),
                })
            };
            set_preview(editor, &mut gesture.preview, command).changed
        }
        GestureKind::Marquee {
            current: stored, ..
        } => {
            let moved = *stored != current;
            *stored = current;
            moved
        }
        GestureKind::Scale {
            ids,
            bounds,
            handle,
            current: stored,
            ..
        } => {
            *stored = current;
            let command = scale_command(
                ids,
                *bounds,
                *handle,
                current,
                modifiers.shift,
                modifiers.alt,
            );
            set_preview(editor, &mut gesture.preview, command).changed
        }
        GestureKind::Rotate {
            ids,
            center,
            start_angle,
            current: stored,
        } => {
            *stored = current;
            let command = rotate_command(ids, *center, *start_angle, current, modifiers.shift);
            set_preview(editor, &mut gesture.preview, command).changed
        }
        GestureKind::NodeDrag { .. } | GestureKind::HandleDrag { .. } => false,
    }
}

/// What finishing a gesture does.
enum Finish {
    None,
    Commit(CommandKind),
    Marquee {
        start: ModelVec2,
        current: ModelVec2,
        additive: bool,
    },
}

/// Continues the active gesture and finishes it on release.
fn continue_gesture(editor: &mut Editor, input: &PointerInput, state: &mut ToolState) -> bool {
    let mut changed = false;
    let mut finish = Finish::None;
    if let Some(gesture) = state.gesture.as_mut() {
        let current = input
            .pointer_model
            .unwrap_or_else(|| gesture_current(gesture));
        changed |= update_gesture(editor, gesture, current, input.modifiers);
        if input.drag_stopped {
            finish = match &gesture.kind {
                GestureKind::Marquee {
                    start,
                    current,
                    additive,
                } => Finish::Marquee {
                    start: *start,
                    current: *current,
                    additive: *additive,
                },
                _ => Finish::Commit(gesture.kind.command_kind()),
            };
        }
    }
    match finish {
        Finish::None => {}
        Finish::Commit(kind) => {
            if editor.in_preview() {
                let _ = editor.commit(Some(kind));
            }
            state.gesture = None;
            changed = true;
        }
        Finish::Marquee {
            start,
            current,
            additive,
        } => {
            let bounds = Bounds {
                min: ModelVec2::new(start.x.min(current.x), start.y.min(current.y)),
                max: ModelVec2::new(start.x.max(current.x), start.y.max(current.y)),
            };
            let picked = editor.pick_rect(bounds);
            if additive {
                let mut ids = editor.selection().to_vec();
                for id in picked {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                editor.set_selection(ids);
            } else {
                editor.set_selection(picked);
            }
            if editor.selected_node().is_some() {
                editor.set_selected_node(None);
            }
            state.gesture = None;
            changed = true;
        }
    }
    changed
}

/// Input of the Select tool.
pub(crate) fn interact(
    editor: &mut Editor,
    camera: &Camera,
    viewport: Rect,
    input: &PointerInput,
    state: &mut ToolState,
) -> bool {
    if state.gesture.is_some() {
        if let Some(gesture) = state.gesture.as_ref()
            && matches!(
                gesture.kind,
                GestureKind::NodeDrag { .. } | GestureKind::HandleDrag { .. }
            )
        {
            return nodes::continue_gesture(editor, input, state);
        }
        return continue_gesture(editor, input, state);
    }

    let tolerance = tolerance_mm(camera);

    if input.drag_started {
        let Some(press) = input.press_model else {
            return false;
        };
        let current = input.pointer_model.unwrap_or(press);

        if let (Some(bounds), Some(press_pos)) =
            (editor.bounds_of(editor.selection()), input.press_origin)
            && let Some(handle) = hit_handle(
                bounds,
                camera,
                viewport,
                press_pos,
                scale_handles_allowed(editor),
            )
        {
            let ids = editor.selection().to_vec();
            let mut gesture = match handle {
                Handle::Rotation => {
                    let center = bounds.center();
                    let v = press - center;
                    let start_angle = f64::atan2(v.y, v.x);
                    Gesture {
                        kind: GestureKind::Rotate {
                            ids,
                            center,
                            start_angle,
                            current,
                        },
                        preview: PreviewState::default(),
                    }
                }
                _ => Gesture {
                    kind: GestureKind::Scale {
                        ids,
                        bounds,
                        handle,
                        current,
                    },
                    preview: PreviewState::default(),
                },
            };
            let _ = update_gesture(editor, &mut gesture, current, input.modifiers);
            state.gesture = Some(gesture);
            return true;
        }

        if let Some(id) = single_shape(editor)
            && let Some(hit) = editor.document().pick_node(id, press, tolerance, false)
        {
            let _ = nodes::start_node_drag(
                editor,
                state,
                id,
                hit.contour,
                hit.index,
                press,
                current,
                ctrl_down(input.modifiers),
            );
            return true;
        }

        if let Some(id) = editor.pick(press, tolerance) {
            if !editor.is_selected(id) {
                if input.modifiers.shift {
                    editor.toggle_selection(id);
                } else {
                    editor.set_selection(vec![id]);
                }
                editor.set_selected_node(None);
            }
            let ids = editor.selection().to_vec();
            if ids.is_empty() {
                return false;
            }
            let mut gesture = Gesture {
                kind: GestureKind::MoveObjects {
                    ids,
                    start: press,
                    current,
                },
                preview: PreviewState::default(),
            };
            let _ = update_gesture(editor, &mut gesture, current, input.modifiers);
            state.gesture = Some(gesture);
            return true;
        }

        state.gesture = Some(Gesture {
            kind: GestureKind::Marquee {
                start: press,
                current,
                additive: input.modifiers.shift,
            },
            preview: PreviewState::default(),
        });
        return true;
    }

    // A double click on a text opens it in the Lettering page.
    if input.double_clicked
        && let Some(click) = input.click_model
        && let Some(id) = editor.pick(click, tolerance)
        && matches!(
            editor.document().object(id).map(|o| &o.body),
            Some(ricuci_doc::ObjectBody::Text(_))
        )
    {
        editor.set_selection(vec![id]);
        editor.set_selected_node(None);
        editor.request_open_text(id);
        return true;
    }

    if input.clicked
        && let Some(click) = input.click_model
    {
        if let Some(id) = single_shape(editor)
            && let Some(hit) = editor.document().pick_node(id, click, tolerance, false)
        {
            editor.set_selected_node(Some(NodeRef {
                object: id,
                contour: hit.contour,
                index: hit.index,
            }));
            return true;
        }
        if let Some(id) = editor.pick(click, tolerance) {
            if input.modifiers.shift {
                editor.toggle_selection(id);
            } else {
                editor.set_selection(vec![id]);
            }
            editor.set_selected_node(None);
            return true;
        }
        if !input.modifiers.shift {
            editor.clear_selection();
        }
        editor.set_selected_node(None);
        return true;
    }

    false
}
