// SPDX-License-Identifier: AGPL-3.0-or-later

//! Transformations and bounding boxes (ADR 0013, point 6).
//!
//! The operation stays explicit, so the fill angle follows it without
//! deriving an angle from a matrix (no `atan2`, ADR 0010):
//!
//! - **Translate**: angle unchanged.
//! - **Scale**: angle, density, stitch length and column width unchanged.
//!   Stitch blocks refuse it ([`CommandError::ScaleStitchBlock`]).
//! - **Rotate**: the fill angle grows by the same degrees; rotation with
//!   [`ricuci_geom::sin_cos_deg`].
//! - **Mirror**: the fill angle becomes 180° − angle.
//!
//! The fill angle is kept in [0, 180). Curve handles follow the linear part of
//! the operation.

use ricuci_geom::Vec2;

use crate::command::CommandError;
use crate::document::Document;
use crate::object::{Bounds, Object, ObjectId};

/// The line a mirror reflects across.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MirrorAxis {
    /// Left and right swap: reflection across the vertical line through the
    /// centre (`x' = 2·cx − x`).
    Horizontal,
    /// Top and bottom swap: reflection across the horizontal line through the
    /// centre (`y' = 2·cy − y`).
    Vertical,
}

/// One geometric operation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransformOp {
    /// Moves by the vector, mm.
    Translate(Vec2),
    /// Scales about `center`; factors finite and greater than zero.
    Scale {
        /// Fixed point.
        center: Vec2,
        /// Horizontal factor.
        sx: f64,
        /// Vertical factor.
        sy: f64,
    },
    /// Rotates about `center`, counter-clockwise in the user view.
    Rotate {
        /// Fixed point.
        center: Vec2,
        /// Degrees.
        deg: f64,
    },
    /// Reflects across a line through `center`.
    Mirror {
        /// Which sides swap.
        axis: MirrorAxis,
        /// A point of the line.
        center: Vec2,
    },
}

impl TransformOp {
    /// The image of the point `p`.
    #[must_use]
    pub fn apply_point(&self, p: Vec2) -> Vec2 {
        let _ = p;
        Vec2::ZERO
    }

    /// The image of the vector `v` (linear part only: no translation).
    #[must_use]
    pub fn apply_vector(&self, v: Vec2) -> Vec2 {
        let _ = v;
        Vec2::ZERO
    }
}

impl Object {
    /// The object after `op`, with its fill angle updated.
    ///
    /// # Errors
    ///
    /// [`CommandError::ScaleStitchBlock`] for a scaled stitch block,
    /// [`CommandError::InvalidParameter`] for a factor that is not finite or
    /// not greater than zero, [`CommandError::OutOfRange`] for a result beyond
    /// [`ricuci_stitch::MAX_COORDINATE_MM`].
    pub fn transformed(&self, op: &TransformOp) -> Result<Self, CommandError> {
        let _ = op;
        Err(CommandError::NotImplemented)
    }

    /// Bounding box of what the object sews: the curve of a shape (satin
    /// width included), the records of a block. `None` for an empty object.
    #[must_use]
    pub fn bounds(&self) -> Option<Bounds> {
        None
    }
}

impl Document {
    /// Bounding box of the objects `ids`; `None` if none has one.
    #[must_use]
    pub fn bounds_of(&self, ids: &[ObjectId]) -> Option<Bounds> {
        ids.iter()
            .filter_map(|&id| self.object(id).and_then(Object::bounds))
            .reduce(Bounds::union)
    }

    /// Bounding box of every object.
    #[must_use]
    pub fn bounds(&self) -> Option<Bounds> {
        self.objects
            .iter()
            .filter_map(Object::bounds)
            .reduce(Bounds::union)
    }
}
