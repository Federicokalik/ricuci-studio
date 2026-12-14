// SPDX-License-Identifier: AGPL-3.0-or-later

//! The empty hoop: the stage around it, the field, the rounded frame, the grid
//! and the marks at the centre.
//!
//! The hoop is 100 × 100 mm, from −50 to +50 mm on both axes with the origin at
//! its centre. The grid lives inside the field only: a line every
//! [`GRID_FINE_MM`] in `line` and every [`GRID_COARSE_MM`] in `line2`; the fine
//! lines go away when they would sit closer than [`GRID_MIN_SPACING_PT`].

use eframe::egui::{
    self, CornerRadius, PointerButton, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Vec2,
    WidgetInfo,
};

use crate::camera::Camera;
use crate::i18n::tr;
use crate::theme::{self, Palette};

/// Side of the hoop, in millimetres.
pub const HOOP_MM: f32 = 100.0;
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

/// The field of the hoop in model millimetres.
#[must_use]
pub fn hoop_rect() -> Rect {
    Rect::from_center_size(Pos2::ZERO, Vec2::splat(HOOP_MM))
}

/// What «Adatta» frames: the field plus the rounded frame around it.
#[must_use]
pub fn fit_rect() -> Rect {
    hoop_rect().expand(FRAME_MM)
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
/// `fit` frames the hoop in the viewport first; the application asks for it on
/// the first frame and when the user presses «Adatta».
pub fn show(ui: &mut egui::Ui, camera: &mut Camera, fit: bool) -> CanvasOutput {
    let palette = theme::palette_of(ui);
    let size = ui.available_size();
    let (viewport, response) = ui.allocate_exact_size(size, Sense::click_and_drag());

    if fit {
        camera.fit(fit_rect(), viewport, FIT_MARGIN_PT);
    }

    // Before painting, so that the frame shows the view the input just asked for.
    interact(ui, camera, &response, viewport);

    let painter = ui.painter_at(viewport);
    paint(&painter, camera, viewport, &palette);

    let cursor_mm = response
        .hover_pos()
        .or_else(|| {
            ui.input(|i| i.pointer.hover_pos())
                .filter(|p| viewport.contains(*p))
        })
        .map(|pos| camera.to_model(pos, viewport))
        .filter(|model| hoop_rect().contains(Pos2::new(model.x, model.y)));

    response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, tr("hoop.canvas_label")));

    CanvasOutput {
        viewport,
        cursor_mm,
        response,
    }
}

/// Paints the stage, the field, the frame, the grid and the centre marks.
fn paint(painter: &egui::Painter, camera: &Camera, viewport: Rect, p: &Palette) {
    painter.rect_filled(viewport, 0, p.stage);

    let hoop = hoop_rect();
    let field = Rect::from_two_pos(
        camera.to_screen(hoop.min.to_vec2(), viewport),
        camera.to_screen(hoop.max.to_vec2(), viewport),
    );
    painter.rect_filled(field, 0, p.panel_solid);

    paint_grid(painter, camera, viewport, field, p);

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

/// The grid inside `field`.
fn paint_grid(painter: &egui::Painter, camera: &Camera, viewport: Rect, field: Rect, p: &Palette) {
    let points_per_mm = camera.points_per_mm();
    let steps = (HOOP_MM / GRID_FINE_MM / 2.0).ceil() as i32;

    if fine_grid_visible(points_per_mm) {
        let stroke = Stroke::new(1.0, p.line);
        for step in -steps..=steps {
            // The coarse lines are drawn below, in their own colour.
            if step % 4 == 0 {
                continue;
            }
            let mm = step as f32 * GRID_FINE_MM;
            line_at(painter, camera, viewport, field, mm, stroke);
        }
    }

    let stroke = Stroke::new(1.0, p.line2);
    for step in -(steps / 4)..=(steps / 4) {
        let mm = step as f32 * GRID_COARSE_MM;
        line_at(painter, camera, viewport, field, mm, stroke);
    }
}

/// One vertical and one horizontal grid line at `mm` from the centre.
fn line_at(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    field: Rect,
    mm: f32,
    stroke: Stroke,
) {
    let x = camera.to_screen(Vec2::new(mm, 0.0), viewport).x;
    painter.line_segment(
        [Pos2::new(x, field.min.y), Pos2::new(x, field.max.y)],
        stroke,
    );
    let y = camera.to_screen(Vec2::new(0.0, mm), viewport).y;
    painter.line_segment(
        [Pos2::new(field.min.x, y), Pos2::new(field.max.x, y)],
        stroke,
    );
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
        let hoop = hoop_rect();
        assert_eq!(hoop.width(), HOOP_MM);
        assert_eq!(hoop.height(), HOOP_MM);
        assert_eq!(hoop.center(), Pos2::ZERO);
        assert_eq!(hoop.min, Pos2::new(-50.0, -50.0));
        assert_eq!(hoop.max, Pos2::new(50.0, 50.0));
    }

    #[test]
    fn fit_keeps_the_frame_inside_the_viewport() {
        let viewport = Rect::from_min_size(Pos2::new(0.0, 60.0), Vec2::new(1280.0, 700.0));
        let mut camera = Camera::new();
        camera.fit(fit_rect(), viewport, FIT_MARGIN_PT);

        let hoop = hoop_rect();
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
