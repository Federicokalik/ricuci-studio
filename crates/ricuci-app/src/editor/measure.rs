// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Measure tool: drag from A to B, show distance, Δx, Δy and angle
//! (ADR 0015). The document is never changed.

use eframe::egui::Rect;
use ricuci_doc::Vec2 as ModelVec2;

use crate::camera::Camera;
use crate::editor::Editor;

use super::tools::{PointerInput, ToolState};

/// A measurement between two model points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    /// Start point, model millimetres.
    pub a: ModelVec2,
    /// End point, model millimetres.
    pub b: ModelVec2,
}

impl Measure {
    /// Horizontal difference, mm.
    #[must_use]
    pub fn dx(&self) -> f64 {
        self.b.x - self.a.x
    }

    /// Vertical difference, mm.
    #[must_use]
    pub fn dy(&self) -> f64 {
        self.b.y - self.a.y
    }

    /// Distance, mm.
    #[must_use]
    pub fn distance(&self) -> f64 {
        self.dx().hypot(self.dy())
    }

    /// Angle from A to B in degrees, counter-clockwise from +x, in `[0, 360)`.
    #[must_use]
    pub fn angle_deg(&self) -> f64 {
        let deg = self.dy().atan2(self.dx()).to_degrees().rem_euclid(360.0);
        if deg >= 360.0 || deg == 0.0 { 0.0 } else { deg }
    }
}

/// Input of the Measure tool.
pub(crate) fn interact(
    _editor: &mut Editor,
    _camera: &Camera,
    _viewport: Rect,
    input: &PointerInput,
    state: &mut ToolState,
) -> bool {
    let mut changed = false;
    if input.drag_started
        && let Some(press) = input.press_model
    {
        let current = input.pointer_model.unwrap_or(press);
        let _ = state.measure.take();
        state.measure_drag = Some(Measure {
            a: press,
            b: current,
        });
        return true;
    }
    if state.measure_drag.is_some() {
        if let Some(current) = input.pointer_model
            && let Some(measure) = state.measure_drag.as_mut()
            && measure.b != current
        {
            measure.b = current;
            changed = true;
        }
        if input.drag_stopped {
            state.measure = state.measure_drag.take();
            changed = true;
        }
    }
    changed
}
