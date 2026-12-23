// SPDX-License-Identifier: AGPL-3.0-or-later

//! Library of threads and designs (mockup Libreria.dc.html, ADR 0026). Slice U2.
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
        "library_header",
        tr("page.library"),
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
