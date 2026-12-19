// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Sequenza tab of the Expert mode: the objects in sewing order, grouped
//! by thread, with selection, move up and down, and «Ottimizza ordine»
//! (ADR 0015, point 4). The P5 slice P writes it.

use eframe::egui;

use crate::editor::Editor;

/// Draws the Sequenza tab into `ui`; changes go through the editor's
/// commands.
pub fn show(ui: &mut egui::Ui, editor: &mut Editor) {
    let _ = (ui, editor);
}
