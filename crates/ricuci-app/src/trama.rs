// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Trama: the bar of the sewing order with its player (ADR 0015,
//! point 7). The P5 slice R writes it.
//!
//! - One block per object, as wide as its stitches, in the colour of its
//!   thread; a click selects the object and moves the playhead after it.
//! - Player: play and pause, previous and next colour; while it plays or
//!   stands before the end, the stitches after the playhead are drawn faded
//!   ([`TramaState::playhead`] → `canvas::Scene::playhead`).
//! - Estimated time at 700 stitches per minute.

use eframe::egui;

use crate::editor::Editor;

/// State of the Trama across frames.
#[derive(Debug, Default)]
pub struct TramaState {
    _private: (),
}

impl TramaState {
    /// The instance index of the playhead for the renderer: instances from it
    /// on are drawn faded. `None` at the end (every stitch sewn).
    #[must_use]
    pub fn playhead(&self) -> Option<u32> {
        None
    }
}

/// Draws the Trama into `ui` (the slot the panels give it) and handles its
/// input: selection of an object, playhead, player.
pub fn show(ui: &mut egui::Ui, state: &mut TramaState, editor: &mut Editor) {
    let _ = (ui, state, editor);
}
