// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Proprietà tab: what the selection is and its attributes, applied to
//! the selected objects (ADR 0015, point 4). The P5 slice P writes it.
//!
//! - Nothing selected: the empty state of `Nuovo.dc.html`, the thread of the
//!   new objects and the hoop.
//! - One or more objects: name, kind, stitches and size; position and size;
//!   thread; stitch type; column width; Quality (Simple); the parameters of
//!   the Expert mode; the node kind with the Nodes tool.
//! - A shape without stitches shows why (`Editor::stitch_error`).

use eframe::egui;

use crate::editor::Editor;

/// Draws the Proprietà tab into `ui`; changes go through the editor's
/// commands.
pub fn show(ui: &mut egui::Ui, editor: &mut Editor) {
    let _ = (ui, editor);
}
