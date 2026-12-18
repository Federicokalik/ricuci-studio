// SPDX-License-Identifier: AGPL-3.0-or-later

//! The view of the hoop: the only place where model millimetres become screen
//! points (`docs/adr/0006-modello-e-punti.md`, «Unità»).
//!
//! - The model uses millimetres with y up, the origin at the centre of the
//!   hoop; the screen uses egui points with y down.
//! - [`Camera::zoom`] is a factor: `1.0` is 100 %, `ZOOM_100` points per mm,
//!   the real size. The zoom stays between 10 % and 6400 %.
//! - The camera keeps the model point at the centre of the viewport
//!   ([`Camera::center`]), so the hoop stays put when the window is resized.

use eframe::egui::{Pos2, Rect, Vec2};

/// Zoom factor of 100 %: points per millimetre at the real size.
pub const ZOOM_100: f32 = 96.0 / 25.4;
/// Lowest zoom factor, 10 %.
pub const ZOOM_MIN: f32 = 0.10;
/// Highest zoom factor, 6400 %.
pub const ZOOM_MAX: f32 = 64.0;
/// Zoom step of Ctrl + «+» and Ctrl + «−».
pub const ZOOM_STEP: f32 = 1.25;

/// Where the view looks at the hoop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Zoom factor, `1.0` at 100 %.
    zoom: f32,
    /// Model millimetres at the centre of the viewport.
    center: Vec2,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            center: Vec2::ZERO,
        }
    }
}

impl Camera {
    /// A camera at 100 %, centred on the origin of the hoop.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The zoom factor.
    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The zoom as a percentage of the real size.
    #[must_use]
    pub fn zoom_percent(&self) -> f32 {
        self.zoom * 100.0
    }

    /// The model point at the centre of the viewport, in millimetres.
    #[must_use]
    pub fn center(&self) -> Vec2 {
        self.center
    }

    /// Screen points per model millimetre.
    #[must_use]
    pub fn points_per_mm(&self) -> f32 {
        ZOOM_100 * self.zoom
    }

    /// Sets the zoom factor, clamped to [`ZOOM_MIN`] and [`ZOOM_MAX`].
    pub fn set_zoom(&mut self, zoom: f32) {
        if zoom.is_finite() {
            self.zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        }
    }

    /// Moves the model point at the centre of the viewport, in millimetres.
    pub fn set_center(&mut self, center: Vec2) {
        if center.x.is_finite() && center.y.is_finite() {
            self.center = center;
        }
    }

    /// Where `model` (millimetres) lands on screen.
    #[must_use]
    pub fn to_screen(&self, model: Vec2, viewport: Rect) -> Pos2 {
        let scale = self.points_per_mm();
        viewport.center() + Vec2::new(model.x - self.center.x, self.center.y - model.y) * scale
    }

    /// Which model point (millimetres) sits at `screen`.
    #[must_use]
    pub fn to_model(&self, screen: Pos2, viewport: Rect) -> Vec2 {
        let scale = self.points_per_mm();
        let offset = screen - viewport.center();
        Vec2::new(
            self.center.x + offset.x / scale,
            self.center.y - offset.y / scale,
        )
    }

    /// Multiplies the zoom by `factor`, keeping the model point under `anchor`
    /// where it is.
    pub fn zoom_about(&mut self, factor: f32, anchor: Pos2, viewport: Rect) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let under_pointer = self.to_model(anchor, viewport);
        self.set_zoom(self.zoom * factor);
        let moved = self.to_model(anchor, viewport);
        // Move the camera so that the same model point is under the pointer.
        self.center += under_pointer - moved;
    }

    /// Moves the content by `delta` screen points: positive x moves it right,
    /// positive y moves it down.
    pub fn pan_by(&mut self, delta: Vec2) {
        if !delta.is_finite() {
            return;
        }
        let scale = self.points_per_mm();
        self.center.x -= delta.x / scale;
        self.center.y += delta.y / scale;
    }

    /// Frames `model` (millimetres) in `viewport`, leaving at least `margin`
    /// points on every side.
    pub fn fit(&mut self, model: Rect, viewport: Rect, margin: f32) {
        if !model.is_positive() || model.width() <= f32::EPSILON || model.height() <= f32::EPSILON {
            return;
        }
        let margin = margin.max(0.0);
        let width = (viewport.width() - 2.0 * margin).max(1.0);
        let height = (viewport.height() - 2.0 * margin).max(1.0);
        let scale = (width / model.width()).min(height / model.height());
        self.set_zoom(scale / ZOOM_100);
        self.center = model.center().to_vec2();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport() -> Rect {
        Rect::from_min_size(Pos2::new(40.0, 20.0), Vec2::new(800.0, 600.0))
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn screen_and_model_round_trip() {
        let mut camera = Camera::new();
        camera.set_zoom(2.5);
        camera.center = Vec2::new(12.0, -8.0);
        let view = viewport();

        for point in [
            Vec2::new(0.0, 0.0),
            Vec2::new(50.0, 50.0),
            Vec2::new(-50.0, -50.0),
            Vec2::new(12.5, -3.0),
        ] {
            let screen = camera.to_screen(point, view);
            let back = camera.to_model(screen, view);
            assert!(close(back.x, point.x), "{point:?} -> {back:?}");
            assert!(close(back.y, point.y), "{point:?} -> {back:?}");
        }
    }

    #[test]
    fn y_goes_up_in_the_model_and_down_on_screen() {
        let camera = Camera::new();
        let view = viewport();
        let low = camera.to_screen(Vec2::new(0.0, -10.0), view);
        let high = camera.to_screen(Vec2::new(0.0, 10.0), view);
        assert!(high.y < low.y, "higher y is higher on screen");
        assert!(close(high.x, low.x));
    }

    #[test]
    fn the_origin_is_at_the_centre_of_the_viewport() {
        let mut camera = Camera::new();
        camera.set_zoom(3.0);
        let view = viewport();
        assert!(close(camera.to_screen(Vec2::ZERO, view).x, view.center().x));
        assert!(close(camera.to_screen(Vec2::ZERO, view).y, view.center().y));
    }

    #[test]
    fn zoom_about_keeps_the_model_point_under_the_pointer() {
        let mut camera = Camera::new();
        let view = viewport();
        let anchor = Pos2::new(120.0, 90.0);
        let before = camera.to_model(anchor, view);

        camera.zoom_about(1.6, anchor, view);

        let after = camera.to_model(anchor, view);
        assert!(close(after.x, before.x), "{before:?} -> {after:?}");
        assert!(close(after.y, before.y), "{before:?} -> {after:?}");
        assert!(camera.zoom() > 1.0);
    }

    #[test]
    fn zoom_stays_between_the_limits() {
        let mut camera = Camera::new();
        let view = viewport();
        camera.zoom_about(1e6, view.center(), view);
        assert!(close(camera.zoom(), ZOOM_MAX));
        camera.zoom_about(1e-6, view.center(), view);
        assert!(close(camera.zoom(), ZOOM_MIN));
        assert_eq!(camera.zoom_percent(), ZOOM_MIN * 100.0);
    }

    #[test]
    fn pan_moves_the_content_with_the_pointer() {
        let mut camera = Camera::new();
        let view = viewport();
        let start = camera.to_screen(Vec2::ZERO, view);

        camera.pan_by(Vec2::new(30.0, -12.0));

        let moved = camera.to_screen(Vec2::ZERO, view);
        assert!(close(moved.x - start.x, 30.0));
        assert!(close(moved.y - start.y, -12.0));
    }

    #[test]
    fn fit_shows_the_whole_hoop_with_the_margin() {
        let mut camera = Camera::new();
        let view = viewport();
        let hoop = Rect::from_center_size(Pos2::ZERO, Vec2::splat(100.0));
        let margin = 24.0;

        camera.fit(hoop, view, margin);

        let corners = [
            camera.to_screen(hoop.left_top().to_vec2(), view),
            camera.to_screen(hoop.right_top().to_vec2(), view),
            camera.to_screen(hoop.left_bottom().to_vec2(), view),
            camera.to_screen(hoop.right_bottom().to_vec2(), view),
        ];
        for corner in corners {
            assert!(
                view.min.x + margin - 0.01 <= corner.x && corner.x <= view.max.x - margin + 0.01,
                "x {corner:?}"
            );
            assert!(
                view.min.y + margin - 0.01 <= corner.y && corner.y <= view.max.y - margin + 0.01,
                "y {corner:?}"
            );
        }
        // The hoop is square, so one side fills the viewport exactly.
        assert!(close(camera.center().x, 0.0) && close(camera.center().y, 0.0));
    }

    #[test]
    fn fit_is_the_same_after_a_resize_keeps_the_centre() {
        let mut camera = Camera::new();
        let hoop = Rect::from_center_size(Pos2::ZERO, Vec2::splat(100.0));
        let small = viewport();
        let large = Rect::from_min_size(small.min, Vec2::new(1200.0, 900.0));

        camera.fit(hoop, large, 24.0);
        let centre = camera.to_screen(Vec2::ZERO, large);
        assert!(close(centre.x, large.center().x) && close(centre.y, large.center().y));

        // A different window keeps the same model point in the middle.
        let before = camera.to_model(small.center(), small);
        assert!(close(before.x, 0.0) && close(before.y, 0.0));
    }
}
