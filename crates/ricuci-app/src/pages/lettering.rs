// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lettering and monograms (ADR 0019): text, font, height with the minimum of the font and its warning, curvature, spacing, stitch type, thread, options; monogram with three initials and a frame. P7 slice L.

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
            ui.heading(tr("lettering.title"));
            ui.add_space(12.0);
            if ui.button(tr("page.back")).clicked() {
                app.page = Page::Editor;
            }
        });
}
