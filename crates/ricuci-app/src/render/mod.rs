// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stitch renderer: a wgpu paint callback inside the egui render pass
//! (ADR 0003, ADR 0012).
//!
//! Slice R fills it in (`docs/plans/P4-specs/render.md`).

use eframe::egui_wgpu::RenderState;

/// Creates the pipeline and stores it in the callback resources of `render`.
///
/// [`crate::RicuciApp::new`] calls it once when the app runs on wgpu. Without
/// it (interface tests) the paint callback draws nothing.
pub fn install(render: &RenderState) {
    let _ = render;
}
