// SPDX-License-Identifier: AGPL-3.0-or-later

//! The glass backdrop of the floating panels (ADR 0015, point 2).
//!
//! A floating panel calls [`paint_backdrop`] with its rectangle before its
//! content. With the blurred texture of the canvas (P5 slice R) the backdrop
//! shows the canvas blurred and tinted; without it (interface tests, a GPU
//! error) it is the translucent `glass` colour alone.

use eframe::egui::{Color32, CornerRadius, Painter, Rect};
use eframe::egui_wgpu::Callback;

use crate::render::glass::GlassCallback;

/// Paints the backdrop of a floating panel: `rect` in screen points, rounded
/// by `radius`, tinted with `tint` (the `glass` token of the theme).
pub fn paint_backdrop(painter: &Painter, rect: Rect, radius: CornerRadius, tint: Color32) {
    painter.add(eframe::egui::Shape::Callback(Callback::new_paint_callback(
        rect,
        GlassCallback::new(rect, radius),
    )));
    painter.rect_filled(rect, radius, tint);
}
