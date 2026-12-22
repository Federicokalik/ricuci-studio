// SPDX-License-Identifier: AGPL-3.0-or-later

//! Full-screen pages beside the editor (P7): Lettering and monograms
//! (mockup `Lettering.dc.html`) and Guided appliqué (mockup
//! `Applique.dc.html`). The header keeps the document name; «Annulla»
//! goes back to the editor without changes; «Inserisci nel disegno» adds
//! the result as one step of Undo.

pub mod applique;
pub mod lettering;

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
}
