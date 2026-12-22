// SPDX-License-Identifier: AGPL-3.0-or-later

//! Full-screen pages beside the editor.
//!
//! - P7: Lettering and monograms (mockup `Lettering.dc.html`) and Guided
//!   appliqué (mockup `Applique.dc.html`). «Annulla» goes back to the editor
//!   without changes; «Inserisci nel disegno» adds the result as one step of
//!   Undo.
//! - P8 (ADR 0022–0024): Divide on more hoops (`MultiTelaio.dc.html`),
//!   Simulate and work sheet (`Produzione.dc.html`), Send to the machine
//!   (`Invia.dc.html`), Production queue (`Coda.dc.html`) and Placement print
//!   (`Stampa.dc.html`). The header keeps the document name and «Torna al
//!   disegno» (also Esc).

pub mod applique;
pub mod lettering;
pub mod multi_hoop;
pub mod print;
pub mod production;
pub mod queue;
pub mod send;

use eframe::egui::{
    self, Align, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers, RichText, Stroke,
};

use crate::app::RicuciApp;
use crate::fonts;
use crate::i18n::tr;
use crate::panels::layout::HEADER_HEIGHT;
use crate::theme::{self, Palette};

/// What the window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// The editor with the hoop.
    #[default]
    Editor,
    /// Lettering and monograms (link «Testo», key T).
    Lettering,
    /// Guided appliqué (link «Appliqué», key P).
    Applique,
    /// Divide on more hoops (link «Più telai», key G; ADR 0022).
    MultiHoop,
    /// Simulate and work sheet (ADR 0023, ADR 0024).
    Production,
    /// Send to the machine (Ctrl+Invio; ADR 0023).
    Send,
    /// Production queue (ADR 0023).
    Queue,
    /// Placement print (ADR 0024).
    Print,
}

/// The header of a P8 page: «Torna al disegno», the document name, the page
/// title; `right` fills the right end. Esc goes back too. Returns `true`
/// when the user leaves the page.
pub(crate) fn page_header(
    ui: &mut egui::Ui,
    app: &RicuciApp,
    palette: &Palette,
    id: &'static str,
    title: &str,
    right: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut leave = false;
    egui::Panel::top(id)
        .exact_size(HEADER_HEIGHT)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let back = ui
                    .add(theme::small_button(tr("page.back")))
                    .accessible_name(tr("page.back"));
                leave |= back.clicked();
                ui.add(
                    egui::Label::new(
                        RichText::new(app.document_name())
                            .font(FontId::new(12.5, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .selectable(false),
                );
                ui.add(egui::Label::new(RichText::new("/").color(palette.ink3)).selectable(false));
                ui.add(
                    egui::Label::new(
                        RichText::new(title)
                            .font(fonts::sans_medium(15.0))
                            .color(palette.ink),
                    )
                    .selectable(false),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), right);
            });
        });
    let typing = ui.ctx().egui_wants_keyboard_input();
    leave |= !typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    leave
}

/// The body of a page that its slice has not written yet (W0 of the P8):
/// the header and an empty stage.
pub(crate) fn placeholder(
    ui: &mut egui::Ui,
    app: &mut RicuciApp,
    palette: &Palette,
    id: &'static str,
    title: &str,
) {
    if page_header(ui, app, palette, id, title, |_| {}) {
        app.page = Page::Editor;
    }
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.stage))
        .show(ui, |_| {});
}
