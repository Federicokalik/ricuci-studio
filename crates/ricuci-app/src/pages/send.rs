// SPDX-License-Identifier: AGPL-3.0-or-later

//! Send to the machine (ADR 0023), mockup Invia.dc.html. Slice U4.

use eframe::egui;

use crate::app::RicuciApp;
use crate::i18n::tr;
use crate::theme::Palette;

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    super::placeholder(ui, app, palette, "send_header", tr("page.send"));
}
