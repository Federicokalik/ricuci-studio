// SPDX-License-Identifier: AGPL-3.0-or-later

//! The hoop: the stage around it, the field, the rounded frame, the grid, the
//! marks at the centre and the stitches of the open design.
//!
//! The hoop has the size of the [`Scene`], [`DEFAULT_HOOP_MM`] without a design,
//! with the origin at its centre. The grid lives inside the field only: a line
//! every [`GRID_FINE_MM`] in `line` and every [`GRID_COARSE_MM`] in `line2`; the
//! fine lines go away when they would sit closer than [`GRID_MIN_SPACING_PT`].
//!
//! [`RicuciApp`](crate::RicuciApp) owns the [`CanvasState`] and passes it with
//! the [`Scene`] at every frame.

use eframe::egui::{
    self, CornerRadius, PointerButton, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Vec2,
    WidgetInfo,
};

use crate::bench::BenchRun;
use crate::camera::Camera;
use crate::document::LoadedDesign;
use crate::format;
use crate::frame_stats::FrameStats;
use crate::i18n::tr_args;
use crate::theme::{self, Palette};
use crate::view::ViewMode;

/// Width and height of the hoop without a design, in millimetres.
pub const DEFAULT_HOOP_MM: [f64; 2] = [100.0, 100.0];
/// Distance of the rounded frame from the field, in millimetres.
pub const FRAME_MM: f32 = 5.0;
/// Step of the fine grid, in millimetres.
pub const GRID_FINE_MM: f32 = 2.5;
/// Step of the coarse grid, in millimetres.
pub const GRID_COARSE_MM: f32 = 10.0;
/// The fine grid stays away when its lines are closer than this, in points.
pub const GRID_MIN_SPACING_PT: f32 = 6.0;
/// Empty border left around the hoop when it is framed to the viewport.
pub const FIT_MARGIN_PT: f32 = 24.0;
/// Length of the two marks at the centre, in millimetres.
const CENTRE_MARK_MM: f32 = 3.0;

/// State of the canvas that lives across frames.
#[derive(Debug)]
pub struct CanvasState {
    /// Where the view looks.
    pub camera: Camera,
    /// How the stitches are drawn.
    pub view: ViewMode,
    /// Frame the hoop in the viewport at the next frame.
    pub fit_pending: bool,
    /// Frame times for the counter.
    pub frame_stats: FrameStats,
    /// Whether the frame counter is shown (development mode only).
    pub show_counter: bool,
    /// The measurement in progress, if any.
    pub bench: Option<BenchRun>,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            camera: Camera::new(),
            view: ViewMode::default(),
            fit_pending: true,
            frame_stats: FrameStats::new(),
            show_counter: true,
            bench: None,
        }
    }
}

/// What the canvas shows this frame.
#[derive(Debug, Clone, Copy)]
pub struct Scene<'a> {
    /// Width and height of the hoop, in millimetres.
    pub hoop_mm: [f64; 2],
    /// The open design, if any.
    pub design: Option<&'a LoadedDesign>,
    /// Development mode: frame counter and continuous repaint.
    pub dev: bool,
    /// CPU time of the previous frame in seconds, from eframe, if known.
    pub cpu_s: Option<f32>,
}

impl Scene<'_> {
    /// The scene of an empty hoop.
    #[must_use]
    pub fn empty() -> Self {
        Scene {
            hoop_mm: DEFAULT_HOOP_MM,
            design: None,
            dev: false,
            cpu_s: None,
        }
    }
}

/// The field of a hoop of `hoop_mm` in model millimetres.
#[must_use]
pub fn hoop_rect(hoop_mm: [f64; 2]) -> Rect {
    Rect::from_center_size(Pos2::ZERO, Vec2::new(hoop_mm[0] as f32, hoop_mm[1] as f32))
}

/// What «Adatta» frames: the field plus the rounded frame around it.
#[must_use]
pub fn fit_rect(hoop_mm: [f64; 2]) -> Rect {
    hoop_rect(hoop_mm).expand(FRAME_MM)
}

/// Accessible name of the canvas: «Telaio vuoto, 100 × 100 mm».
#[must_use]
pub fn canvas_label(hoop_mm: [f64; 2]) -> String {
    tr_args(
        "hoop.canvas_label",
        &[
            ("width", &format::length(hoop_mm[0])),
            ("height", &format::length(hoop_mm[1])),
        ],
    )
}

/// What the canvas did this frame.
pub struct CanvasOutput {
    /// The rectangle the canvas filled, in screen points.
    pub viewport: Rect,
    /// The pointer position on the hoop, in millimetres, or `None` outside it.
    pub cursor_mm: Option<Vec2>,
    /// The interaction of the canvas.
    pub response: egui::Response,
}

/// Draws the hoop and handles wheel, pinch and drag on it.
///
/// When `state.fit_pending` is set, the hoop is framed in the viewport first;
/// the application asks for it on the first frame, when a design opens and when
/// the user presses «Adatta».
pub fn show(ui: &mut egui::Ui, state: &mut CanvasState, scene: &Scene<'_>) -> CanvasOutput {
    let palette = theme::palette_of(ui);
    let size = ui.available_size();
    let (viewport, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let camera = &mut state.camera;

    if std::mem::take(&mut state.fit_pending) {
        camera.fit(fit_rect(scene.hoop_mm), viewport, FIT_MARGIN_PT);
    }

    // Before painting, so that the frame shows the view the input just asked for.
    interact(ui, camera, &response, viewport);

    let painter = ui.painter_at(viewport);
    paint(&painter, camera, viewport, scene.hoop_mm, &palette);

    let cursor_mm = response
        .hover_pos()
        .or_else(|| {
            ui.input(|i| i.pointer.hover_pos())
                .filter(|p| viewport.contains(*p))
        })
        .map(|pos| camera.to_model(pos, viewport))
        .filter(|model| hoop_rect(scene.hoop_mm).contains(Pos2::new(model.x, model.y)));

    let label = canvas_label(scene.hoop_mm);
    response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, label.clone()));

    CanvasOutput {
        viewport,
        cursor_mm,
        response,
    }
}

/// Paints the stage, the field, the frame, the grid and the centre marks.
fn paint(painter: &egui::Painter, camera: &Camera, viewport: Rect, hoop_mm: [f64; 2], p: &Palette) {
    painter.rect_filled(viewport, 0, p.stage);

    let hoop = hoop_rect(hoop_mm);
    let field = Rect::from_two_pos(
        camera.to_screen(hoop.min.to_vec2(), viewport),
        camera.to_screen(hoop.max.to_vec2(), viewport),
    );
    painter.rect_filled(field, 0, p.panel_solid);

    paint_grid(painter, camera, viewport, hoop, field, p);

    painter.rect_stroke(field, 0, Stroke::new(1.0, p.ink3), StrokeKind::Inside);

    let margin = FRAME_MM * camera.points_per_mm();
    let frame = field.expand(margin);
    painter.rect_stroke(
        frame,
        frame_radius(margin),
        Stroke::new(1.2, p.ink2),
        StrokeKind::Outside,
    );

    paint_centre_marks(painter, camera, viewport, p);
}

/// The radius of the frame around the field: 60 % of the margin, between 2 and
/// 40 points, so that it stays rounded at every zoom.
fn frame_radius(margin: f32) -> CornerRadius {
    let radius = (margin * 0.6).round().clamp(2.0, 40.0);
    CornerRadius::same(radius as u8)
}

/// The grid inside `field`, the screen rectangle of `hoop` (model mm).
fn paint_grid(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    hoop: Rect,
    field: Rect,
    p: &Palette,
) {
    let points_per_mm = camera.points_per_mm();
    let fine = Stroke::new(1.0, p.line);
    let coarse = Stroke::new(1.0, p.line2);
    let show_fine = fine_grid_visible(points_per_mm);

    for (axis, half) in [
        (Axis::X, hoop.width() / 2.0),
        (Axis::Y, hoop.height() / 2.0),
    ] {
        let steps = (half / GRID_FINE_MM).floor() as i32;
        for step in -steps..=steps {
            // Every fourth fine line is a coarse one, in its own colour.
            let stroke = if step % 4 == 0 {
                coarse
            } else if show_fine {
                fine
            } else {
                continue;
            };
            let mm = step as f32 * GRID_FINE_MM;
            line_at(painter, camera, viewport, field, axis, mm, stroke);
        }
    }
}

/// The axis a grid line crosses.
#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

/// One grid line at `mm` from the centre: vertical for [`Axis::X`],
/// horizontal for [`Axis::Y`].
fn line_at(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    field: Rect,
    axis: Axis,
    mm: f32,
    stroke: Stroke,
) {
    match axis {
        Axis::X => {
            let x = camera.to_screen(Vec2::new(mm, 0.0), viewport).x;
            painter.line_segment(
                [Pos2::new(x, field.min.y), Pos2::new(x, field.max.y)],
                stroke,
            );
        }
        Axis::Y => {
            let y = camera.to_screen(Vec2::new(0.0, mm), viewport).y;
            painter.line_segment(
                [Pos2::new(field.min.x, y), Pos2::new(field.max.x, y)],
                stroke,
            );
        }
    }
}

/// A short cross at the centre of the hoop, in the accent colour.
fn paint_centre_marks(painter: &egui::Painter, camera: &Camera, viewport: Rect, p: &Palette) {
    let centre = camera.to_screen(Vec2::ZERO, viewport);
    let arm = 0.5 * CENTRE_MARK_MM * camera.points_per_mm();
    let stroke = Stroke::new(1.0, p.acc);
    painter.line_segment(
        [centre - Vec2::new(arm, 0.0), centre + Vec2::new(arm, 0.0)],
        stroke,
    );
    painter.line_segment(
        [centre - Vec2::new(0.0, arm), centre + Vec2::new(0.0, arm)],
        stroke,
    );
}

/// Ctrl + wheel and pinch zoom about the pointer, the wheel and a drag pan.
fn interact(ui: &egui::Ui, camera: &mut Camera, response: &egui::Response, viewport: Rect) {
    let (zoom_delta, scroll, space_down) = ui.input(|i| {
        (
            i.zoom_delta(),
            i.smooth_scroll_delta,
            i.key_down(egui::Key::Space),
        )
    });

    if (zoom_delta - 1.0).abs() > f32::EPSILON {
        let anchor = response.hover_pos().unwrap_or_else(|| viewport.center());
        camera.zoom_about(zoom_delta, anchor, viewport);
    }

    if scroll != Vec2::ZERO && response.hovered() {
        camera.pan_by(scroll);
    }

    let panning = response.dragged_by(PointerButton::Middle)
        || (space_down && response.dragged_by(PointerButton::Primary));
    if panning {
        camera.pan_by(response.drag_delta());
    }
}

/// `true` when the fine grid is dense enough to be drawn at `points_per_mm`.
#[must_use]
pub fn fine_grid_visible(points_per_mm: f32) -> bool {
    GRID_FINE_MM * points_per_mm >= GRID_MIN_SPACING_PT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hoop_is_centred_on_the_origin() {
        let hoop = hoop_rect(DEFAULT_HOOP_MM);
        assert_eq!(hoop.width(), 100.0);
        assert_eq!(hoop.height(), 100.0);
        assert_eq!(hoop.center(), Pos2::ZERO);
        assert_eq!(hoop.min, Pos2::new(-50.0, -50.0));
        assert_eq!(hoop.max, Pos2::new(50.0, 50.0));
        let tall = hoop_rect([130.0, 180.0]);
        assert_eq!(tall.min, Pos2::new(-65.0, -90.0));
    }

    #[test]
    fn the_canvas_label_gives_the_hoop_size() {
        assert_eq!(
            canvas_label([130.0, 180.0]),
            "Telaio vuoto, 130 \u{d7} 180 mm"
        );
    }

    #[test]
    fn fit_keeps_the_frame_inside_the_viewport() {
        let viewport = Rect::from_min_size(Pos2::new(0.0, 60.0), Vec2::new(1280.0, 700.0));
        let mut camera = Camera::new();
        camera.fit(fit_rect(DEFAULT_HOOP_MM), viewport, FIT_MARGIN_PT);

        let hoop = hoop_rect(DEFAULT_HOOP_MM);
        let field = Rect::from_two_pos(
            camera.to_screen(hoop.min.to_vec2(), viewport),
            camera.to_screen(hoop.max.to_vec2(), viewport),
        );
        let frame = field.expand(FRAME_MM * camera.points_per_mm());
        assert!(
            viewport.shrink(FIT_MARGIN_PT - 0.01).contains_rect(frame),
            "frame {frame:?} outside {viewport:?}"
        );
    }

    #[test]
    fn fine_grid_disappears_when_too_dense() {
        // 2.5 mm at 6 pt apart is the threshold.
        assert!(fine_grid_visible(2.4));
        assert!(!fine_grid_visible(2.0));
    }

    #[test]
    fn the_frame_radius_stays_readable() {
        assert_eq!(frame_radius(1.0).nw as f32, 2.0);
        assert!(frame_radius(1000.0).nw as f32 <= 40.0);
    }
}
