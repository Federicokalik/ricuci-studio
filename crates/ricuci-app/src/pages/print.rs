// SPDX-License-Identifier: AGPL-3.0-or-later

//! Placement print (ADR 0024), mockup Stampa.dc.html. Slice U3.

use eframe::egui;

use crate::app::RicuciApp;
use crate::i18n::tr;
use crate::theme::Palette;

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    super::placeholder(ui, app, palette, "print_header", tr("page.print"));
}
