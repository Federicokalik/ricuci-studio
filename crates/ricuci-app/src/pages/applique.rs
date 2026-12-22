// SPDX-License-Identifier: AGPL-3.0-or-later

//! Guided appliqué (ADR 0020): shape (the selected closed shape or a preset), method, border, width, fabric preview, automatic stops, the passes step by step, cut shape export. P7 slice P.

use eframe::egui;

use crate::app::RicuciApp;
use crate::i18n::tr;
use crate::pages::Page;
use crate::theme::Palette;

/// Draws the page. Until the slice lands: its title and the way back.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(palette.bg).inner_margin(24))
        .show(ui, |ui| {
            ui.heading(tr("applique.title"));
            ui.add_space(12.0);
            if ui.button(tr("page.back")).clicked() {
                app.page = Page::Editor;
            }
        });
}
