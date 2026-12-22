// SPDX-License-Identifier: AGPL-3.0-or-later

//! The appliqué of a closed shape (ADR 0020): its stitches come from
//! `ricuci_stitch::applique`; this module adds the cut shape for a cutting
//! plotter.

use crate::Object;

/// The cut shape of an appliqué object as an SVG document (ADR 0020,
/// point 5): every ring of the object (main shape, then its cut contours)
/// as a path, in millimetres with y down, numbers with 3 decimals, no fill,
/// a hairline stroke. `None` for an object that is not an appliqué.
#[must_use]
pub fn cut_svg(object: &Object) -> Option<String> {
    // P7 slice A.
    let _ = object;
    None
}
