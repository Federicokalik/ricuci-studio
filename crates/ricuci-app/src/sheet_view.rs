// SPDX-License-Identifier: AGPL-3.0-or-later

//! Preview of a [`ricuci_print::Sheet`] page in egui (ADR 0024): the same
//! items the PDF holds, drawn on a paper card. The work sheet and the
//! placement print pages show it beside their options.
//!
//! # Contract (W0 of the P8; slice A writes the body in W2)
//!
//! - `rect` is the screen area of the page; the page keeps its proportions
//!   and is centred in it, white, with a light shadow.
//! - Paths, polylines and texts map from page mm to screen points with one
//!   scale; texts use the app's fonts by [`ricuci_print::FontRole`].
//! - Thousands of polylines (the stitches of a design) draw in one mesh per
//!   colour, without a shape per stitch.

use eframe::egui::{Painter, Rect};
use ricuci_print::SheetPage;

use crate::theme::Palette;

/// Paints `page` into `rect`.
pub fn paint_page(painter: &Painter, rect: Rect, page: &SheetPage, palette: &Palette) {
    // W0 placeholder of the P8 contracts: slice A writes the body.
    let _ = (painter, rect, page, palette);
}
