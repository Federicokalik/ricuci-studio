// SPDX-License-Identifier: AGPL-3.0-or-later

//! Production queue (ADR 0023), mockup Coda.dc.html. Slice Q.

use eframe::egui;

use crate::app::RicuciApp;
use crate::i18n::tr;
use crate::theme::Palette;

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    super::placeholder(ui, app, palette, "queue_header", tr("page.queue"));
}
