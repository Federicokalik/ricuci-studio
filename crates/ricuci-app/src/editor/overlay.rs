// SPDX-License-Identifier: AGPL-3.0-or-later

//! Drawing on the canvas above the stitches: the true outline of shapes in
//! the Contorni view, the selected and hovered contours, the selection box
//! with its handles, the nodes and curve handles, the drawing in progress and
//! the measure (ADR 0015, point 10).

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Order, Pos2, RichText, Role,
    Shadow, Stroke, StrokeKind, Vec2, WidgetInfo,
};
use ricuci_doc::{ContourRole, Object, ObjectBody, ObjectId, Shape, Vec2 as ModelVec2};

use crate::camera::Camera;
use crate::editor::tools::{
    FIRST_NODE_NEAR_PT, HANDLE_DOT_PT, HANDLE_SIZE_PT, Handle, NODE_DOT_PT, ToolState,
    bounds_screen_rect, handle_positions, scale_handles_allowed, selection_bounds, single_shape,
    to_screen, tolerance_mm,
};
use crate::editor::{Editor, NodeRef, Tool};
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::mesh::FALLBACK_PALETTE;
use crate::theme::Palette;
use crate::view::ViewMode;

use super::measure::Measure;

/// Colour of a thread from its `0xRRGGBB` value.
fn rgb_color(rgb: u32) -> Color32 {
    Color32::from_rgb(
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
    )
}

/// Colour of an object: its thread, or the fallback palette by position.
fn object_color(index: usize, object: &Object) -> Color32 {
    match &object.thread {
        Some(thread) => rgb_color(thread.rgb),
        None => rgb_color(FALLBACK_PALETTE[index % FALLBACK_PALETTE.len()]),
    }
}

/// Flattening tolerance of a shape outline at the current zoom, mm.
fn outline_tolerance(camera: &Camera) -> f64 {
    let scale = f64::from(camera.points_per_mm());
    if scale > 0.0 {
        (0.35 / scale).clamp(0.002, 0.25)
    } else {
        0.05
    }
}

/// Screen points of a shape outline, or `None` for a degenerate shape.
fn outline_points(shape: &Shape, camera: &Camera, viewport: egui::Rect) -> Option<Vec<Pos2>> {
    let outline = shape.outline(outline_tolerance(camera))?;
    if outline.len() < 2 {
        return None;
    }
    Some(
        outline
            .into_iter()
            .map(|p| to_screen(camera, viewport, p))
            .collect(),
    )
}

/// Largest number of dashes of one polyline; a longer one is drawn solid
/// (egui makes one shape per dash: a file with a long zig-zag outline cost
/// seconds and gigabytes per frame).
const MAX_DASHES: f32 = 4_000.0;

/// The runs of consecutive segments of `points` that touch `clip`: the parts
/// of an outline the canvas shows.
fn visible_runs(points: &[Pos2], clip: egui::Rect) -> Vec<Vec<Pos2>> {
    let mut runs: Vec<Vec<Pos2>> = Vec::new();
    let mut current: Vec<Pos2> = Vec::new();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if egui::Rect::from_two_pos(a, b).intersects(clip) {
            if current.is_empty() {
                current.push(a);
            }
            current.push(b);
        } else if current.len() >= 2 {
            runs.push(std::mem::take(&mut current));
        } else {
            current.clear();
        }
    }
    if current.len() >= 2 {
        runs.push(current);
    }
    runs
}

/// Solid polyline, only where it is visible.
fn paint_solid(painter: &egui::Painter, points: &[Pos2], stroke: Stroke) {
    for run in visible_runs(points, painter.clip_rect()) {
        painter.add(egui::Shape::line(run, stroke));
    }
}

/// Dashed polyline, only where it is visible; solid beyond [`MAX_DASHES`].
fn paint_dashed(painter: &egui::Painter, points: &[Pos2], stroke: Stroke, dash: f32, gap: f32) {
    let runs = visible_runs(points, painter.clip_rect());
    let length: f32 = runs
        .iter()
        .flat_map(|run| run.windows(2).map(|w| w[0].distance(w[1])))
        .sum();
    let period = (dash + gap).max(1.0);
    if !length.is_finite() || length / period > MAX_DASHES {
        for run in runs {
            painter.add(egui::Shape::line(run, stroke));
        }
        return;
    }
    for run in runs {
        for shape in egui::Shape::dashed_line(&run, stroke, dash, gap) {
            painter.add(shape);
        }
    }
}

/// Nodes and curve handles of `shape` (the main shape or more contour
/// `contour`) of the object `id`, for the Nodes tool.
#[allow(clippy::too_many_arguments)]
fn paint_shape_nodes(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: egui::Rect,
    id: ObjectId,
    contour: Option<usize>,
    shape: &Shape,
    selected_node: Option<NodeRef>,
    p: &Palette,
) {
    for (index, node) in shape.nodes.iter().enumerate() {
        let Some((handle_in, handle_out)) = shape.handles(index) else {
            continue;
        };
        let origin = to_screen(camera, viewport, node.pos);
        for handle in [handle_in, handle_out] {
            if handle == ModelVec2::ZERO {
                continue;
            }
            let tip = to_screen(camera, viewport, node.pos + handle);
            painter.line_segment([origin, tip], Stroke::new(1.0, p.acc));
            painter.circle(tip, HANDLE_DOT_PT, p.panel_solid, Stroke::new(1.4, p.acc));
        }
    }
    for (index, node) in shape.nodes.iter().enumerate() {
        let pos = to_screen(camera, viewport, node.pos);
        let rect = egui::Rect::from_center_size(pos, Vec2::splat(HANDLE_SIZE_PT));
        let on = selected_node
            == Some(NodeRef {
                object: id,
                contour,
                index,
            });
        painter.rect(
            rect,
            1,
            if on { p.acc } else { p.panel_solid },
            Stroke::new(1.4, p.acc),
            StrokeKind::Middle,
        );
    }
}

/// Paints the overlays above the stitches.
pub fn paint(
    painter: &egui::Painter,
    editor: &Editor,
    camera: &Camera,
    viewport: egui::Rect,
    state: &ToolState,
    p: &Palette,
    view: ViewMode,
) {
    // Outlines of the shapes and error contours.
    for (index, object) in editor.document().objects.iter().enumerate() {
        let selected = editor.is_selected(object.id);
        let hovered = state.hover == Some(object.id);
        let error = editor.stitch_error(object.id).is_some();
        match &object.body {
            ObjectBody::Shape { shape, .. } => {
                // The outline is flattened only when something draws it.
                let needed = error || selected || hovered || view == ViewMode::Outlines;
                let points = if needed {
                    outline_points(shape, camera, viewport)
                } else {
                    None
                };
                if error {
                    if let Some(points) = &points {
                        paint_dashed(painter, points, Stroke::new(1.6, p.err), 6.0, 3.0);
                    }
                } else if view == ViewMode::Outlines
                    && let Some(points) = &points
                {
                    paint_solid(
                        painter,
                        points,
                        Stroke::new(1.4, object_color(index, object)),
                    );
                }
                if selected {
                    if let Some(points) = &points {
                        paint_solid(painter, points, Stroke::new(1.6, p.acc));
                    }
                } else if hovered && let Some(points) = &points {
                    paint_solid(painter, points, Stroke::new(1.0, p.ink3));
                }
            }
            // The outline of a text: its glyph rings, in the design.
            ObjectBody::Text(_) => {
                let needed = error || selected || hovered || view == ViewMode::Outlines;
                if needed {
                    let rings: Vec<Vec<Pos2>> = editor
                        .text_rings(object.id)
                        .into_iter()
                        .filter_map(|ring| {
                            let mut points: Vec<Pos2> = ring
                                .into_iter()
                                .map(|point| to_screen(camera, viewport, point))
                                .collect();
                            if let (Some(first), Some(last)) =
                                (points.first().copied(), points.last().copied())
                                && points.len() >= 2
                                && first != last
                            {
                                points.push(first);
                            }
                            (points.len() >= 2).then_some(points)
                        })
                        .collect();
                    if error {
                        for ring in &rings {
                            paint_dashed(painter, ring, Stroke::new(1.6, p.err), 6.0, 3.0);
                        }
                    } else if view == ViewMode::Outlines {
                        for ring in &rings {
                            paint_solid(
                                painter,
                                ring,
                                Stroke::new(1.4, object_color(index, object)),
                            );
                        }
                    }
                    if selected {
                        for ring in &rings {
                            paint_solid(painter, ring, Stroke::new(1.6, p.acc));
                        }
                    } else if hovered {
                        for ring in &rings {
                            paint_solid(painter, ring, Stroke::new(1.0, p.ink3));
                        }
                    }
                }
            }
            ObjectBody::StitchBlock { .. } => {
                if (selected || hovered)
                    && let Some(bounds) = object.bounds()
                {
                    let rect = bounds_screen_rect(camera, viewport, bounds);
                    let stroke = if selected {
                        Stroke::new(1.6, p.acc)
                    } else {
                        Stroke::new(1.0, p.ink3)
                    };
                    painter.rect_stroke(rect, 0, stroke, StrokeKind::Outside);
                }
            }
        }
    }

    // Selection box, scale handles and rotation handle; not with Nodes, where
    // the squares are the nodes and the box handles would not respond.
    let selection = editor.selection();
    if !selection.is_empty()
        && editor.tool != Tool::Nodes
        && let Some(bounds) = selection_bounds(editor)
    {
        let rect = bounds_screen_rect(camera, viewport, bounds);
        painter.rect_stroke(
            rect,
            0,
            Stroke::new(1.0, p.acc.gamma_multiply(0.65)),
            StrokeKind::Outside,
        );
        let positions = handle_positions(bounds, camera, viewport);
        let top = positions
            .iter()
            .find(|(h, _)| *h == Handle::N)
            .map(|(_, pos)| *pos);
        let rotation = positions
            .iter()
            .find(|(h, _)| *h == Handle::Rotation)
            .map(|(_, pos)| *pos);
        if let (Some(top), Some(rotation)) = (top, rotation) {
            painter.line_segment([top, rotation], Stroke::new(1.0, p.acc));
            painter.circle(rotation, 4.5, p.panel_solid, Stroke::new(1.4, p.acc));
        }
        if scale_handles_allowed(editor) {
            for (handle, pos) in positions {
                if handle == Handle::Rotation {
                    continue;
                }
                let rect = egui::Rect::from_center_size(pos, Vec2::splat(HANDLE_SIZE_PT));
                painter.rect(
                    rect,
                    1,
                    p.panel_solid,
                    Stroke::new(1.4, p.acc),
                    StrokeKind::Middle,
                );
            }
        }
    }

    // Nodes and curve handles of the single selected shape, with Nodes only:
    // with Seleziona the squares are the scale handles.
    if editor.tool == Tool::Nodes
        && let Some(id) = single_shape(editor)
        && let Some(object) = editor.document().object(id)
        && let ObjectBody::Shape {
            shape, contours, ..
        } = &object.body
    {
        let selected_node = editor.selected_node();
        paint_shape_nodes(painter, camera, viewport, id, None, shape, selected_node, p);
        for (index, contour) in contours.iter().enumerate() {
            if let Some(points) = outline_points(&contour.shape, camera, viewport) {
                let (dash, gap) = match contour.role {
                    ContourRole::Add => (6.0, 3.0),
                    ContourRole::Cut => (2.0, 2.5),
                };
                paint_dashed(
                    painter,
                    &points,
                    Stroke::new(1.2, p.acc.gamma_multiply(0.75)),
                    dash,
                    gap,
                );
            }
            paint_shape_nodes(
                painter,
                camera,
                viewport,
                id,
                Some(index),
                &contour.shape,
                selected_node,
                p,
            );
        }
    }

    // Drawing in progress: rubber band, placed nodes and the larger first
    // node of a fill when the pointer is near it.
    if let Some(drawing) = &state.drawing {
        let points: Vec<Pos2> = drawing
            .nodes
            .iter()
            .map(|node| to_screen(camera, viewport, node.pos))
            .collect();
        let hover = drawing.hover.map(|h| to_screen(camera, viewport, h));
        if let (Some(&last), Some(hover_pos)) = (points.last(), hover) {
            paint_dashed(
                painter,
                &[last, hover_pos],
                Stroke::new(1.2, p.acc),
                4.0,
                3.0,
            );
            if drawing.closed
                && let Some(&first) = points.first()
            {
                paint_dashed(
                    painter,
                    &[hover_pos, first],
                    Stroke::new(1.2, p.acc),
                    4.0,
                    3.0,
                );
            }
        }
        let near_first = drawing.closed
            && drawing.nodes.len() >= Shape::MIN_CLOSED_NODES
            && drawing
                .hover
                .is_some_and(|hover| drawing.nodes[0].pos.distance(hover) <= tolerance_mm(camera));
        for (index, pos) in points.iter().enumerate() {
            let radius = if index == 0 && near_first {
                FIRST_NODE_NEAR_PT
            } else {
                NODE_DOT_PT
            };
            let fill = if index == 0 { p.acc } else { p.panel_solid };
            painter.circle(*pos, radius, fill, Stroke::new(1.6, p.acc));
        }
    }

    // Shape being dragged.
    if let Some(drag) = &state.shape_drag
        && let Some(points) = outline_points(&drag.shape, camera, viewport)
    {
        paint_solid(painter, &points, Stroke::new(1.4, p.acc));
    }

    // Measure line and its two end marks.
    if let Some(measure) = state.measure_drag.or(state.measure) {
        let a = to_screen(camera, viewport, measure.a);
        let b = to_screen(camera, viewport, measure.b);
        painter.line_segment([a, b], Stroke::new(1.4, p.acc));
        for point in [a, b] {
            painter.circle(point, 4.0, p.panel_solid, Stroke::new(1.4, p.acc));
        }
    }
}

/// Hint text of the active tool.
fn hint_text(editor: &Editor, state: &ToolState) -> String {
    match editor.tool {
        Tool::Select => tr("hint.select").to_owned(),
        Tool::Pan => tr("hint.pan").to_owned(),
        Tool::Nodes => {
            if single_shape(editor).is_some() {
                tr("hint.nodes").to_owned()
            } else {
                tr("hint.nodes_empty").to_owned()
            }
        }
        Tool::Line => {
            if state.drawing.is_some() {
                tr("hint.line_draw").to_owned()
            } else {
                tr("hint.line_idle").to_owned()
            }
        }
        Tool::Column => {
            if state.drawing.is_some() {
                tr("hint.column_draw").to_owned()
            } else {
                tr("hint.column_idle").to_owned()
            }
        }
        Tool::Fill => {
            if let Some(drawing) = &state.drawing {
                tr_args(
                    "hint.fill_draw",
                    &[("count", &drawing.nodes.len().to_string())],
                )
            } else {
                tr("hint.fill_idle").to_owned()
            }
        }
        Tool::Shapes => tr("hint.shapes").to_owned(),
        Tool::Measure => tr("hint.measure").to_owned(),
    }
}

/// Summary text of a measurement.
fn measure_summary(measure: &Measure) -> String {
    let distance = tr_args(
        "measure.distance",
        &[("value", &format::number(measure.distance(), 1))],
    );
    let dx = tr_args(
        "measure.delta_x",
        &[("value", &format::number(measure.dx(), 1))],
    );
    let dy = tr_args(
        "measure.delta_y",
        &[("value", &format::number(measure.dy(), 1))],
    );
    let angle = tr_args(
        "measure.angle",
        &[("value", &format::number(measure.angle_deg(), 1))],
    );
    tr_args(
        "measure.summary",
        &[
            ("distance", &distance),
            ("dx", &dx),
            ("dy", &dy),
            ("angle", &angle),
        ],
    )
}

/// Draws the hint at the top centre of `free` (the part of the canvas the
/// floating panels leave visible) and the measurement card.
pub fn show_hud(
    ctx: &egui::Context,
    editor: &Editor,
    camera: &Camera,
    viewport: egui::Rect,
    free: egui::Rect,
    state: &ToolState,
    p: &Palette,
) {
    let hint = hint_text(editor, state);
    egui::Area::new(egui::Id::unique("ricuci_tool_hint"))
        .order(Order::Foreground)
        .fixed_pos(Pos2::new(free.center().x, free.top() + 54.0))
        .pivot(Align2::CENTER_TOP)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.panel)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(CornerRadius::same(16))
                .shadow(Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 0,
                    color: Color32::from_black_alpha(30),
                })
                .inner_margin(Margin::symmetric(14, 5))
                .show(ui, |ui| {
                    let response = ui.add(
                        egui::Label::new(RichText::new(&hint).size(13.0).color(p.ink))
                            .selectable(false),
                    );
                    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, hint.clone()));
                });
        });

    if let Some(measure) = state.measure_drag.or(state.measure) {
        let summary = measure_summary(&measure);
        let mid_model = ModelVec2::new(
            (measure.a.x + measure.b.x) / 2.0,
            (measure.a.y + measure.b.y) / 2.0,
        );
        let mid = to_screen(camera, viewport, mid_model);
        let x = mid.x.clamp(free.left() + 120.0, free.right() - 120.0);
        let y = (mid.y - 14.0).clamp(free.top() + 100.0, free.bottom() - 8.0);
        egui::Area::new(egui::Id::unique("ricuci_measure"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(x, y))
            .pivot(Align2::CENTER_BOTTOM)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0, p.line2))
                    .corner_radius(CornerRadius::same(12))
                    .shadow(Shadow {
                        offset: [0, 4],
                        blur: 12,
                        spread: 0,
                        color: Color32::from_black_alpha(24),
                    })
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        let response = ui.add(
                            egui::Label::new(
                                RichText::new(&summary)
                                    .font(FontId::new(12.0, FontFamily::Monospace))
                                    .color(p.ink),
                            )
                            .selectable(false),
                        );
                        response.widget_info(|| {
                            WidgetInfo::labeled(Role::Label, true, summary.clone())
                        });
                    });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_visible_runs_of_an_outline_are_kept() {
        let clip = egui::Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0));
        let points = [
            Pos2::new(-50.0, 50.0),
            Pos2::new(50.0, 50.0),
            Pos2::new(50.0, 300.0),
            Pos2::new(400.0, 300.0),
            Pos2::new(400.0, 50.0),
            Pos2::new(80.0, 20.0),
        ];
        let runs = visible_runs(&points, clip);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0], vec![points[0], points[1], points[2]]);
        assert_eq!(runs[1], vec![points[4], points[5]]);
    }

    #[test]
    fn an_outline_far_from_the_view_gives_nothing() {
        let clip = egui::Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0));
        let points: Vec<Pos2> = (0..1000)
            .map(|i| Pos2::new(1_000.0 + i as f32, if i % 2 == 0 { 500.0 } else { 900.0 }))
            .collect();
        assert!(visible_runs(&points, clip).is_empty());
    }
}
