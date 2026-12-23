// SPDX-License-Identifier: AGPL-3.0-or-later

//! First start (mockup PrimoAvvio.dc.html): machine, level, look, folder of the designs (ADR 0025, point 3). Slice U1.
//!
//! W0 contract of the P9: a provisional page with its header; the slice
//! replaces the body.

use eframe::egui::{self, RichText};

use crate::app::RicuciApp;
use crate::i18n::tr;
use crate::theme::Palette;

/// Shows the page.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    if super::page_header(
        ui,
        app,
        palette,
        "first_start_header",
        tr("page.first_start"),
        |_| {},
    ) {
        app.page = super::Page::Editor;
    }
    egui::CentralPanel::default().show(ui, |ui| {
        ui.centered_and_justified(|ui| {
            ui.label(RichText::new(tr("page.in_progress")).color(palette.ink2));
        });
    });
}
