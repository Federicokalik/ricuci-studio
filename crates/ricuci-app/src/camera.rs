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
/// Duration of a smooth zoom or framing, in seconds.
pub const ZOOM_ANIMATION_S: f64 = 0.18;

/// A zoom or a framing in progress, eased over [`ZOOM_ANIMATION_S`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Animation {
    /// Time of the first frame, from `egui::InputState::time`; set by
    /// [`Camera::step`] when the animation starts.
    start: Option<f64>,
    from_zoom: f32,
    to_zoom: f32,
    from_center: Vec2,
    to_center: Vec2,
    /// For a zoom about a point: the offset of the point from the centre of
    /// the viewport (screen points) and the model point that stays under it.
    anchor: Option<(Vec2, Vec2)>,
}

/// Where the view looks at the hoop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Zoom factor, `1.0` at 100 %.
    zoom: f32,
    /// Model millimetres at the centre of the viewport.
    center: Vec2,
    /// The smooth zoom in progress, if any.
    animation: Option<Animation>,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            center: Vec2::ZERO,
            animation: None,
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

    /// Sets the zoom factor, clamped to [`ZOOM_MIN`] and [`ZOOM_MAX`]. Stops a
    /// smooth zoom in progress.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.animation = None;
        if zoom.is_finite() {
            self.zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        }
    }

    /// Moves the model point at the centre of the viewport, in millimetres.
    pub fn set_center(&mut self, center: Vec2) {
        self.animation = None;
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
        self.animation = None;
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
        self.animation = None;
        let scale = self.points_per_mm();
        self.center.x -= delta.x / scale;
        self.center.y += delta.y / scale;
    }

    /// Frames `model` (millimetres) in `viewport`, leaving at least `margin`
    /// points on every side.
    pub fn fit(&mut self, model: Rect, viewport: Rect, margin: f32) {
        self.fit_in(model, viewport, viewport, margin);
    }

    /// Frames `model` (millimetres) inside `area`, a part of `viewport` not
    /// covered by floating panels: the zoom fits `area` and the model centre
    /// lands on the centre of `area`.
    pub fn fit_in(&mut self, model: Rect, viewport: Rect, area: Rect, margin: f32) {
        if !model.is_positive() || model.width() <= f32::EPSILON || model.height() <= f32::EPSILON {
            return;
        }
        let area = if area.is_positive() { area } else { viewport };
        let margin = margin.max(0.0);
        let width = (area.width() - 2.0 * margin).max(1.0);
        let height = (area.height() - 2.0 * margin).max(1.0);
        let scale = (width / model.width()).min(height / model.height());
        self.set_zoom(scale / ZOOM_100);
        let scale = self.points_per_mm();
        let offset = area.center() - viewport.center();
        let center = model.center().to_vec2();
        self.center = if offset.is_finite() && scale > 0.0 {
            Vec2::new(center.x - offset.x / scale, center.y + offset.y / scale)
        } else {
            center
        };
    }

    /// Like [`Camera::zoom_about`], eased over [`ZOOM_ANIMATION_S`]: the model
    /// point under `anchor` stays there during the whole animation. A second
    /// step during the animation adds to its target.
    pub fn zoom_about_smooth(&mut self, factor: f32, anchor: Pos2, viewport: Rect) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let target = self.animation.map_or(self.zoom, |a| a.to_zoom);
        let to_zoom = (target * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        let offset = anchor - viewport.center();
        let model = self.to_model(anchor, viewport);
        let to_center = center_for_anchor(model, offset, ZOOM_100 * to_zoom);
        self.animation = Some(Animation {
            start: None,
            from_zoom: self.zoom,
            to_zoom,
            from_center: self.center,
            to_center,
            anchor: Some((offset, model)),
        });
    }

    /// Like [`Camera::fit`], eased over [`ZOOM_ANIMATION_S`].
    pub fn fit_smooth(&mut self, model: Rect, viewport: Rect, margin: f32) {
        self.fit_in_smooth(model, viewport, viewport, margin);
    }

    /// Like [`Camera::fit_in`], eased over [`ZOOM_ANIMATION_S`].
    pub fn fit_in_smooth(&mut self, model: Rect, viewport: Rect, area: Rect, margin: f32) {
        let mut target = *self;
        target.fit_in(model, viewport, area, margin);
        self.animation = Some(Animation {
            start: None,
            from_zoom: self.zoom,
            to_zoom: target.zoom,
            from_center: self.center,
            to_center: target.center,
            anchor: None,
        });
    }

    /// `true` while a smooth zoom is in progress.
    #[must_use]
    pub fn is_animating(&self) -> bool {
        self.animation.is_some()
    }

    /// Moves a smooth zoom to `time` (seconds, from `egui::InputState::time`).
    /// Returns `true` while it is still in progress: the caller asks for one
    /// more frame.
    pub fn step(&mut self, time: f64) -> bool {
        let Some(mut animation) = self.animation else {
            return false;
        };
        let start = *animation.start.get_or_insert(time);
        // A millionth of slack, so that rounding of the clock does not leave a
        // last frame of almost nothing.
        let t = if ZOOM_ANIMATION_S > 0.0 && time.is_finite() {
            ((time - start) / ZOOM_ANIMATION_S + 1e-6).clamp(0.0, 1.0)
        } else {
            1.0
        };
        // Ease out: fast at first, soft at the end.
        let eased = (1.0 - (1.0 - t).powi(3)) as f32;
        let from = animation.from_zoom.max(f32::MIN_POSITIVE).ln();
        let to = animation.to_zoom.max(f32::MIN_POSITIVE).ln();
        self.zoom = (from + (to - from) * eased).exp().clamp(ZOOM_MIN, ZOOM_MAX);
        self.center = match animation.anchor {
            Some((offset, model)) => center_for_anchor(model, offset, self.points_per_mm()),
            None => animation.from_center + (animation.to_center - animation.from_center) * eased,
        };
        if t >= 1.0 {
            self.zoom = animation.to_zoom;
            self.center = animation.to_center;
            self.animation = None;
            false
        } else {
            self.animation = Some(animation);
            true
        }
    }
}

/// The camera centre that puts `model` at `offset` points from the centre of
/// the viewport, at `scale` points per millimetre (y up in the model, down on
/// screen).
fn center_for_anchor(model: Vec2, offset: Vec2, scale: f32) -> Vec2 {
    Vec2::new(model.x - offset.x / scale, model.y + offset.y / scale)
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
    fn a_smooth_zoom_eases_to_the_same_view_as_a_direct_one() {
        let anchor = Pos2::new(600.0, 200.0);
        let mut direct = Camera::new();
        direct.set_zoom(2.0);
        let mut smooth = direct;
        direct.zoom_about(ZOOM_STEP, anchor, viewport());
        smooth.zoom_about_smooth(ZOOM_STEP, anchor, viewport());
        let under = smooth.to_model(anchor, viewport());

        assert!(smooth.step(10.0));
        assert!(close(smooth.zoom(), 2.0), "starts where it was");
        assert!(smooth.step(10.0 + ZOOM_ANIMATION_S / 2.0));
        assert!(smooth.zoom() > 2.0 && smooth.zoom() < 2.0 * ZOOM_STEP);
        // The point under the pointer stays there during the animation.
        let now = smooth.to_model(anchor, viewport());
        assert!(
            close(now.x, under.x) && close(now.y, under.y),
            "{now:?} {under:?}"
        );
        assert!(!smooth.step(10.0 + ZOOM_ANIMATION_S));
        assert!(!smooth.is_animating());
        assert!(close(smooth.zoom(), direct.zoom()));
        assert!(close(smooth.center().x, direct.center().x));
        assert!(close(smooth.center().y, direct.center().y));
    }

    #[test]
    fn steps_during_a_smooth_zoom_add_up_and_a_pan_stops_it() {
        let mut camera = Camera::new();
        camera.zoom_about_smooth(2.0, viewport().center(), viewport());
        camera.step(0.0);
        camera.zoom_about_smooth(2.0, viewport().center(), viewport());
        camera.step(0.0);
        camera.step(1.0);
        assert!(close(camera.zoom(), 4.0));

        camera.fit_smooth(
            Rect::from_center_size(Pos2::ZERO, Vec2::splat(100.0)),
            viewport(),
            0.0,
        );
        camera.step(2.0);
        camera.pan_by(Vec2::new(5.0, 0.0));
        assert!(!camera.is_animating());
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

    #[test]
    fn fit_in_centres_the_model_in_the_free_area() {
        let view = viewport();
        // The free lane between floating panels: off the viewport centre.
        let area = Rect::from_min_max(Pos2::new(140.0, 90.0), Pos2::new(560.0, 480.0));
        let model = Rect::from_center_size(Pos2::new(10.0, -5.0), Vec2::new(100.0, 100.0));
        let mut camera = Camera::new();
        camera.fit_in(model, view, area, 20.0);

        let centre = camera.to_screen(model.center().to_vec2(), view);
        assert!(close(centre.x, area.center().x) && close(centre.y, area.center().y));
        let corner = camera.to_screen(Vec2::new(model.max.x, model.max.y), view);
        assert!(corner.x <= area.right() - 19.9 && corner.y >= area.top() + 19.9);
    }
}
