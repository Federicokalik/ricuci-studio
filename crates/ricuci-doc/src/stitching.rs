// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stitches of each shape, generated once and kept (ADR 0013, point 8).
//!
//! # Contract
//!
//! - The key of an entry is the object id plus the [`Fingerprint`] of its
//!   shape and stitch parameters. A changed fingerprint regenerates; one
//!   entry per object.
//! - Generation calls `ricuci_stitch::{running, satin_line, fill}` on
//!   `Shape::to_path()` (a fill on `Region { outer: path }`).
//! - A shape that cannot be stitched keeps its error: the app shows it and the
//!   export skips the object.
//! - Deterministic: the same shape and parameters give the same stitches.

use std::sync::Arc;

use ricuci_stitch::{StitchError, StitchPoint};

use crate::document::Document;
use crate::object::{ObjectId, Shape, StitchSpec};

/// FNV-1a 64-bit fingerprint of a shape and its stitch parameters: every
/// `f64` by its bits, every enum by its index, in field order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub u64);

impl Fingerprint {
    /// The fingerprint of `shape` sewn with `stitch`.
    #[must_use]
    pub fn of(shape: &Shape, stitch: &StitchSpec) -> Self {
        let _ = (shape, stitch);
        Self(0)
    }
}

/// The stitches of one shape, or why it has none.
pub type Stitched = Result<Arc<[StitchPoint]>, StitchError>;

/// Cache of the stitches of the shapes of one document.
#[derive(Clone, Debug, Default)]
pub struct StitchCache {
    _private: (),
}

impl StitchCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The stitches of the shape object `id`, generated if its fingerprint
    /// changed.
    pub fn stitches(&mut self, id: ObjectId, shape: &Shape, stitch: &StitchSpec) -> Stitched {
        let _ = (id, shape, stitch);
        Err(StitchError::EmptyGeometry)
    }

    /// Drops the entries of the objects that are no longer in `doc`.
    pub fn retain(&mut self, doc: &Document) {
        let _ = doc;
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        0
    }

    /// The cache has no entry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
