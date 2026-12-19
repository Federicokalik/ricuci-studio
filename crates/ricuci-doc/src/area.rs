// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cover and sewn area of the objects (ADR 0017, points 1, 2 and 4).
//!
//! # Contract
//!
//! - **Cover** of a shape object ([`Object::coverage`]):
//!   - fill: (main shape ∪ `Add` contours) − `Cut` contours;
//!   - satin: `stroke` of the flattened path with half the width;
//!   - running stitch and stitch blocks: no cover (`None`).
//! - **Sewn area** of a fill ([`Document::sewn_area`]): its cover minus the
//!   union of the covers of its knockouts, each shrunk by
//!   [`DocSettings::overlap_mm`]. Knockouts that are missing, or not after
//!   the object in the sewing order, are ignored.
//! - Curves are flattened within [`AREA_TOLERANCE_MM`].
//! - Deterministic: only the operations of `ricuci-geom` (ADR 0016).
//!
//! [`DocSettings::overlap_mm`]: crate::DocSettings::overlap_mm

use ricuci_geom::{Area, BooleanError};

use crate::document::Document;
use crate::object::{Object, ObjectId};

/// Flattening tolerance of curves before boolean operations, mm.
pub const AREA_TOLERANCE_MM: f64 = 0.01;

/// Mitre limit of the shrink of a knockout.
pub const KNOCKOUT_MITER_LIMIT: f64 = 2.0;

impl Object {
    /// The area the object covers (see the module contract); `None` for a
    /// running stitch or a stitch block.
    ///
    /// # Errors
    ///
    /// [`BooleanError`] from the geometry (limits of untrusted input).
    pub fn coverage(&self) -> Result<Option<Area>, BooleanError> {
        Err(BooleanError::NotImplemented)
    }
}

impl Document {
    /// The area the fill object `id` sews (see the module contract); `None`
    /// for an object that is not a fill shape or is not in the document.
    ///
    /// # Errors
    ///
    /// [`BooleanError`] from the geometry (limits of untrusted input).
    pub fn sewn_area(&self, id: ObjectId) -> Result<Option<Area>, BooleanError> {
        let _ = id;
        Err(BooleanError::NotImplemented)
    }
}
