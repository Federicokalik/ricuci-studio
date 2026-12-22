// SPDX-License-Identifier: AGPL-3.0-or-later

//! Drawing on the canvas above the stitches: the true outline of shapes in
//! the Contorni view, the selected and hovered contours, the selection box
//! with its handles, the nodes and curve handles, the drawing in progress and
//! the measure (ADR 0015, point 10).
//!
//! # Work of a frame
//!
//! A small file can hold millions of outline points, so the drawing has a
//! budget ([`Ink`]):
//!
//! - the outlines stay ready in the design ([`OutlineCache`], kept by the
//!   [`Editor`]) and are made again only when their object changes;
//! - an outline outside the view costs only the test of its box, and points
//!   closer than half a pixel are skipped;
//! - past [`MAX_DASHES`] dashes in a frame the dashed outlines are solid; an
//!   outline that does not fit in [`MAX_SEGMENTS`] is drawn as its box.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Margin, Order, Pos2, RichText, Role,
    Shadow, Stroke, StrokeKind, Vec2, WidgetInfo,
};
use ricuci_doc::{ContourRole, Object, ObjectBody, ObjectId, Shape, TextObject, Vec2 as ModelVec2};

use crate::camera::Camera;
use crate::editor::tools::{
    FIRST_NODE_NEAR_PT, HANDLE_DOT_PT, HANDLE_SIZE_PT, Handle, NODE_DOT_PT, ToolState,
    bounds_screen_rect, handle_positions, selection_bounds, single_shape, to_screen, tolerance_mm,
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

/// The tolerance of the outlines kept across frames: the power of two below
/// [`outline_tolerance`], so that a zoom makes them again only now and then.
fn kept_tolerance(camera: &Camera) -> f64 {
    outline_tolerance(camera).log2().floor().exp2()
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

/// Largest number of dashes in one frame; past it the outlines are solid
/// (egui makes one shape per dash: a file with long outlines cost seconds and
/// gigabytes per frame).
const MAX_DASHES: f32 = 8_000.0;
/// Largest number of outline segments in one frame; an outline that does not
/// fit is drawn as its box.
const MAX_SEGMENTS: usize = 30_000;
/// Budget of segments under which the rest of a frame has only boxes.
const SMALLEST_BUDGET: usize = 500;
/// Largest number of outline points read in one frame.
const MAX_POINTS_READ: usize = 500_000;
/// Segments a separate polyline counts for, besides its own.
const LINE_COST: usize = 2;
/// Points closer than this to the one before are skipped, in pixels.
const MIN_STEP_PX: f32 = 0.5;

/// What is left of the budget of one frame (module documentation).
#[derive(Debug)]
struct Ink {
    dashes: f32,
    segments: usize,
    points: usize,
    /// The boxes of the outlines that did not fit: one mesh for all, since
    /// thousands of separate shapes would cost more than the outlines.
    boxes: egui::Mesh,
}

impl Ink {
    fn new() -> Self {
        Self {
            dashes: MAX_DASHES,
            segments: MAX_SEGMENTS,
            points: MAX_POINTS_READ,
            boxes: egui::Mesh::default(),
        }
    }

    /// Adds the four sides of `rect`, centred on them.
    fn add_box(&mut self, rect: egui::Rect, stroke: Stroke) {
        let half = stroke.width * 0.5;
        let (outer, inner) = (rect.expand(half), rect.shrink(half));
        if inner.width() <= 0.0 || inner.height() <= 0.0 {
            self.boxes.add_colored_rect(outer, stroke.color);
            return;
        }
        let (o, i) = (outer, inner);
        let sides = [
            [o.left(), o.top(), o.right(), i.top()],
            [o.left(), i.bottom(), o.right(), o.bottom()],
            [o.left(), i.top(), i.left(), i.bottom()],
            [i.right(), i.top(), o.right(), i.bottom()],
        ];
        for [left, top, right, bottom] in sides {
            let side = egui::Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, bottom));
            self.boxes.add_colored_rect(side, stroke.color);
        }
    }

    /// Draws the boxes kept so far.
    fn paint_boxes(&mut self, painter: &egui::Painter) {
        if !self.boxes.is_empty() {
            painter.add(egui::Shape::mesh(std::mem::take(&mut self.boxes)));
        }
    }
}

/// One polyline of an outline, in the design (mm, y up).
#[derive(Debug)]
struct OutlineLine {
    points: Vec<egui::Vec2>,
    /// Smallest and largest coordinates.
    min: egui::Vec2,
    max: egui::Vec2,
    length: f32,
}

impl OutlineLine {
    /// The polyline of `points`, back to its first point when `closed`;
    /// `None` with fewer than two points.
    fn new(points: &[ModelVec2], closed: bool) -> Option<Self> {
        let to_f32 = |p: &ModelVec2| egui::vec2(p.x as f32, p.y as f32);
        let mut line: Vec<egui::Vec2> = Vec::with_capacity(points.len() + 1);
        line.extend(points.iter().map(to_f32));
        if line.len() < 2 {
            return None;
        }
        if closed && line.first() != line.last() {
            line.push(line[0]);
        }
        let (min, max) = line.iter().fold((line[0], line[0]), |(min, max), &p| {
            (min.min(p), max.max(p))
        });
        let length = line.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        Some(Self {
            points: line,
            min,
            max,
            length,
        })
    }

    /// The box on the screen.
    fn rect(&self, camera: &Camera, viewport: egui::Rect) -> egui::Rect {
        screen_rect(self.min, self.max, camera, viewport)
    }
}

fn screen_rect(
    min: egui::Vec2,
    max: egui::Vec2,
    camera: &Camera,
    viewport: egui::Rect,
) -> egui::Rect {
    egui::Rect::from_two_pos(
        camera.to_screen(min, viewport),
        camera.to_screen(max, viewport),
    )
}

/// The outline of an object, ready to draw.
#[derive(Debug)]
pub(crate) struct Outline {
    lines: Vec<OutlineLine>,
    min: egui::Vec2,
    max: egui::Vec2,
}

impl Outline {
    fn new(lines: Vec<OutlineLine>) -> Option<Self> {
        let min = lines.iter().map(|l| l.min).reduce(egui::Vec2::min)?;
        let max = lines.iter().map(|l| l.max).reduce(egui::Vec2::max)?;
        Some(Self { lines, min, max })
    }
}

/// What an outline was made from.
#[derive(Debug, PartialEq)]
enum Source {
    Text(Box<TextObject>),
    /// A shape and the tolerance of its flattening.
    Shape(Shape, f64),
}

impl Source {
    /// The outline of `object` at `tolerance` would be the same; the object
    /// itself is known to be the same when `same_object`.
    fn matches(&self, object: &Object, tolerance: f64, same_object: bool) -> bool {
        match (self, &object.body) {
            (Self::Text(text), ObjectBody::Text(now)) => same_object || **text == *now,
            (Self::Shape(shape, made), ObjectBody::Shape { shape: now, .. }) => {
                *made == tolerance && (same_object || shape == now)
            }
            _ => false,
        }
    }
}

#[derive(Debug)]
struct KeptOutline {
    source: Source,
    /// Generation of the document it was last found right for.
    generation: Option<u64>,
    outline: Option<Arc<Outline>>,
}

/// The outlines drawn so far, by object: made when the overlay first needs
/// them and again when the object changes.
#[derive(Debug, Default)]
pub(crate) struct OutlineCache {
    kept: HashMap<ObjectId, KeptOutline>,
}

impl OutlineCache {
    /// The outline of `object`, `None` for a stitch block and for an object
    /// without one.
    ///
    /// - `generation` is the one of the document, `None` while it changes;
    /// - `laid_out` tells whether a text has its letters in the stitch cache,
    ///   and `rings` gives them.
    pub(crate) fn get(
        &mut self,
        object: &Object,
        tolerance: f64,
        generation: Option<u64>,
        laid_out: impl FnOnce() -> bool,
        rings: impl FnOnce() -> Vec<Vec<ModelVec2>>,
    ) -> Option<Arc<Outline>> {
        if let Some(kept) = self.kept.get_mut(&object.id) {
            let same_object = generation.is_some() && kept.generation == generation;
            if kept.source.matches(object, tolerance, same_object)
                && (same_object
                    || matches!(kept.source, Source::Shape(..))
                    || laid_out() == kept.outline.is_some())
            {
                kept.generation = generation;
                return kept.outline.clone();
            }
        }
        let (source, lines) = match &object.body {
            ObjectBody::Text(text) => (
                Source::Text(Box::new(text.clone())),
                rings()
                    .iter()
                    .filter_map(|ring| OutlineLine::new(ring, true))
                    .collect(),
            ),
            ObjectBody::Shape { shape, .. } => (
                Source::Shape(shape.clone(), tolerance),
                shape
                    .outline(tolerance)
                    .and_then(|points| OutlineLine::new(&points, false))
                    .into_iter()
                    .collect(),
            ),
            ObjectBody::StitchBlock { .. } => return None,
        };
        let outline = Outline::new(lines).map(Arc::new);
        self.kept.insert(
            object.id,
            KeptOutline {
                source,
                generation,
                outline: outline.clone(),
            },
        );
        outline
    }

    /// Drops the outlines of the objects that are not in `objects`.
    pub(crate) fn retain(&mut self, objects: &[Object]) {
        if self.kept.is_empty() {
            return;
        }
        let ids: HashSet<ObjectId> = objects.iter().map(|object| object.id).collect();
        self.kept.retain(|id, _| ids.contains(id));
    }
}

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

/// Dashed polylines, already cut to the view; all solid when their dashes do
/// not fit in what is left of [`MAX_DASHES`].
fn paint_dashed(
    painter: &egui::Painter,
    runs: &[Vec<Pos2>],
    stroke: Stroke,
    (dash, gap): (f32, f32),
    ink: &mut Ink,
) {
    let length: f32 = runs
        .iter()
        .flat_map(|run| run.windows(2).map(|w| w[0].distance(w[1])))
        .sum();
    // A dash over a vertex is drawn as two: the vertices under a dash count.
    let vertices: usize = runs.iter().map(Vec::len).sum();
    let period = (dash + gap).max(1.0);
    let dashes = (length + vertices as f32 * dash) / period + runs.len() as f32;
    if !dashes.is_finite() || dashes > ink.dashes {
        for run in runs {
            painter.add(egui::Shape::line(run.clone(), stroke));
        }
        return;
    }
    ink.dashes -= dashes;
    for run in runs {
        painter.extend(egui::Shape::dashed_line(run, stroke, dash, gap));
    }
}

/// `line` on the screen without the points closer than `step` to the one
/// before; the last point stays.
fn thinned(line: &OutlineLine, camera: &Camera, viewport: egui::Rect, step: f32) -> Vec<Pos2> {
    let mut out: Vec<Pos2> = Vec::new();
    let last = line.points.len().saturating_sub(1);
    for (index, &point) in line.points.iter().enumerate() {
        let pos = camera.to_screen(point, viewport);
        if index == last
            || out
                .last()
                .is_none_or(|before| before.distance_sq(pos) >= step * step)
        {
            out.push(pos);
        }
    }
    out
}

/// How one pass over an outline is drawn.
#[derive(Debug, Clone, Copy)]
struct Pass {
    stroke: Stroke,
    /// Length of the dashes and of the gaps; `None` for a solid line.
    dash: Option<(f32, f32)>,
}

/// The parts of `outline` in the view, thinned to the screen; `None` when
/// drawing them `passes` times does not fit in what is left of `ink`.
fn outline_runs(
    outline: &Outline,
    camera: &Camera,
    viewport: egui::Rect,
    clip: egui::Rect,
    step: f32,
    passes: usize,
    ink: &mut Ink,
) -> Option<Vec<Vec<Pos2>>> {
    let scale = camera.points_per_mm();
    let allowed = ink.segments / passes.max(1);
    if allowed == 0 {
        return None;
    }
    // From the lengths first: most of what does not fit is not even read.
    let mut lines = Vec::new();
    let (mut whole, mut read) = (0_usize, 0_usize);
    for line in &outline.lines {
        let rect = line.rect(camera, viewport);
        if !rect.intersects(clip) {
            continue;
        }
        read = read.saturating_add(line.points.len());
        if clip.contains_rect(rect) {
            let by_length = (line.length * scale / step) as usize;
            whole = whole.saturating_add(line.points.len().min(by_length) / 2 + LINE_COST);
        }
        lines.push(line);
    }
    if whole > allowed || read > ink.points {
        return None;
    }
    ink.points -= read;
    let mut runs = Vec::new();
    let mut segments = 0_usize;
    for line in lines {
        for run in visible_runs(&thinned(line, camera, viewport, step), clip) {
            segments += run.len() + LINE_COST;
            runs.push(run);
        }
        if segments > allowed {
            // The crumbs of the budget would have every object after this one
            // read for nothing.
            if allowed < SMALLEST_BUDGET {
                ink.segments = 0;
            }
            return None;
        }
    }
    ink.segments = ink.segments.saturating_sub(segments * passes);
    Some(runs)
}

/// Draws `outline` with each of `passes`, or its box (module documentation).
fn paint_outline(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: egui::Rect,
    outline: &Outline,
    passes: &[Pass],
    ink: &mut Ink,
) {
    let clip = painter.clip_rect();
    let rect = screen_rect(outline.min, outline.max, camera, viewport);
    if passes.is_empty() || !rect.expand(4.0).intersects(clip) {
        return;
    }
    let step = MIN_STEP_PX / painter.pixels_per_point().max(0.1);
    let count = passes.len();
    let Some(runs) = outline_runs(
        outline,
        camera,
        viewport,
        clip.expand(4.0),
        step,
        count,
        ink,
    ) else {
        for pass in passes {
            ink.add_box(rect, pass.stroke);
        }
        return;
    };
    for pass in passes {
        match pass.dash {
            Some(dash) => paint_dashed(painter, &runs, pass.stroke, dash, ink),
            None => {
                for run in &runs {
                    painter.add(egui::Shape::line(run.clone(), pass.stroke));
                }
            }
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
    // Nodes far from the view are not drawn.
    let clip = painter.clip_rect().expand(HANDLE_SIZE_PT);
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
            if !egui::Rect::from_two_pos(origin, tip).intersects(clip) {
                continue;
            }
            painter.line_segment([origin, tip], Stroke::new(1.0, p.acc));
            painter.circle(tip, HANDLE_DOT_PT, p.panel_solid, Stroke::new(1.4, p.acc));
        }
    }
    for (index, node) in shape.nodes.iter().enumerate() {
        let pos = to_screen(camera, viewport, node.pos);
        if !clip.contains(pos) {
            continue;
        }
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
    let mut ink = Ink::new();
    let tolerance = kept_tolerance(camera);
    let selected_ids: HashSet<ObjectId> = editor.selection().iter().copied().collect();
    // Outlines of the shapes and of the letters of the texts, and error
    // contours.
    for (index, object) in editor.document().objects.iter().enumerate() {
        let selected = selected_ids.contains(&object.id);
        let hovered = state.hover == Some(object.id);
        if let ObjectBody::StitchBlock { .. } = &object.body {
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
            continue;
        }
        let solid = |width: f32, color: Color32| Pass {
            stroke: Stroke::new(width, color),
            dash: None,
        };
        let state_pass = if editor.stitch_error(object.id).is_some() {
            Some(Pass {
                stroke: Stroke::new(1.6, p.err),
                dash: Some((6.0, 3.0)),
            })
        } else if view == ViewMode::Outlines {
            Some(solid(1.4, object_color(index, object)))
        } else {
            None
        };
        let pointer_pass = if selected {
            Some(solid(1.6, p.acc))
        } else if hovered {
            Some(solid(1.0, p.ink3))
        } else {
            None
        };
        // The outline is made only when something draws it.
        let passes: Vec<Pass> = state_pass.into_iter().chain(pointer_pass).collect();
        if !passes.is_empty()
            && let Some(outline) = editor.outline(object, tolerance)
        {
            paint_outline(painter, camera, viewport, &outline, &passes, &mut ink);
        }
    }

    ink.paint_boxes(painter);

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
        // As `scale_handles_allowed`, without a search for each object.
        let scalable = editor
            .document()
            .objects
            .iter()
            .filter(|object| selected_ids.contains(&object.id))
            .all(|object| matches!(object.body, ObjectBody::Shape { .. }));
        if scalable {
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
                    &visible_runs(&points, painter.clip_rect()),
                    Stroke::new(1.2, p.acc.gamma_multiply(0.75)),
                    (dash, gap),
                    &mut ink,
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
                &[vec![last, hover_pos]],
                Stroke::new(1.2, p.acc),
                (4.0, 3.0),
                &mut ink,
            );
            if drawing.closed
                && let Some(&first) = points.first()
            {
                paint_dashed(
                    painter,
                    &[vec![hover_pos, first]],
                    Stroke::new(1.2, p.acc),
                    (4.0, 3.0),
                    &mut ink,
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

    fn viewport() -> egui::Rect {
        egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))
    }

    fn circles(count: usize, points: usize) -> Outline {
        let lines = (0..count)
            .map(|i| {
                let ring: Vec<ModelVec2> = (0..points)
                    .map(|n| {
                        let angle = n as f64 / points as f64 * std::f64::consts::TAU;
                        ModelVec2::new(angle.cos() * 20.0 + i as f64 * 1e-3, angle.sin() * 20.0)
                    })
                    .collect();
                OutlineLine::new(&ring, true).unwrap()
            })
            .collect();
        Outline::new(lines).unwrap()
    }

    fn shapes_of(outlines: &[Outline], dash: Option<(f32, f32)>) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().with_clip_rect(viewport());
            let mut ink = Ink::new();
            let pass = Pass {
                stroke: Stroke::new(1.0, Color32::RED),
                dash,
            };
            for outline in outlines {
                paint_outline(
                    &painter,
                    &Camera::new(),
                    viewport(),
                    outline,
                    &[pass],
                    &mut ink,
                );
            }
            ink.paint_boxes(&painter);
        });
        output.textures_delta.clear();
        output.shapes.into_iter().map(|s| s.shape).collect()
    }

    #[test]
    fn the_dashes_of_a_frame_have_a_ceiling() {
        let few = shapes_of(&[circles(1, 200)], Some((6.0, 3.0)));
        assert!(few.len() > 20, "{} dashes", few.len());
        // Each on its own has few dashes; together they would have 60 000.
        let outlines: Vec<Outline> = (0..1200).map(|_| circles(1, 20)).collect();
        let many = shapes_of(&outlines, Some((6.0, 3.0)));
        assert!(many.len() as f32 <= MAX_DASHES * 1.2 + 1200.0);
        assert!(many.len() > 1200);
    }

    #[test]
    fn an_outline_that_does_not_fit_is_its_box() {
        let shapes = shapes_of(&[circles(2_000, 200)], None);
        assert_eq!(shapes.len(), 1);
        let egui::Shape::Mesh(mesh) = &shapes[0] else {
            panic!("{:?}", shapes[0]);
        };
        // The four sides of one box, two triangles each.
        assert_eq!(mesh.indices.len(), 4 * 6);
        // A thousand boxes are still one shape.
        let outlines: Vec<Outline> = (0..1000).map(|_| circles(20, 200)).collect();
        let shapes = shapes_of(&outlines, None);
        let meshes = shapes.iter().filter(|s| matches!(s, egui::Shape::Mesh(_)));
        assert_eq!(meshes.count(), 1);
        assert!(shapes.len() <= MAX_SEGMENTS / 20);
    }

    #[test]
    fn a_kept_outline_follows_its_object() {
        let mut object = Object {
            id: ObjectId(3),
            name: String::new(),
            thread: None,
            body: ObjectBody::shape(
                Shape::rect(ModelVec2::ZERO, ModelVec2::new(10.0, 10.0)),
                ricuci_doc::StitchSpec::default_for(ricuci_doc::StitchKind::Fill),
            ),
        };
        let mut cache = OutlineCache::default();
        let mut get = |object: &Object, tolerance: f64, generation: Option<u64>| {
            cache
                .get(object, tolerance, generation, || false, Vec::new)
                .unwrap()
        };
        let first = get(&object, 0.1, Some(1));
        assert!(Arc::ptr_eq(&first, &get(&object, 0.1, Some(1))));
        assert!(Arc::ptr_eq(&first, &get(&object, 0.1, Some(2))));
        assert!(!Arc::ptr_eq(&first, &get(&object, 0.05, Some(2))));
        // Changed in the middle of a frame: the generation is not known yet.
        if let ObjectBody::Shape { shape, .. } = &mut object.body {
            shape.nodes[0].pos = ModelVec2::new(-5.0, -5.0);
        }
        let moved = get(&object, 0.05, None);
        assert_eq!(moved.min, Vec2::new(-5.0, -5.0));
        cache.retain(&[]);
        assert!(cache.kept.is_empty());
    }
}
