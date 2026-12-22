// SPDX-License-Identifier: AGPL-3.0-or-later

//! Divide on more hoops (ADR 0022), mockup MultiTelaio.dc.html. Slice U1.

use eframe::egui;

use crate::app::RicuciApp;
use crate::i18n::tr;
use crate::theme::Palette;

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    super::placeholder(ui, app, palette, "multi_hoop_header", tr("page.multi_hoop"));
}
