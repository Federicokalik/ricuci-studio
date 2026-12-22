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
use crate::object::{
    Bounds, ContourRole, NodeKind, Object, ObjectBody, ObjectId, Shape, StitchSpec,
};
use crate::stitching::StitchCache;
use ricuci_geom::flatten;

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
        match *self {
            Self::Translate(v) => p + v,
            Self::Scale { center, .. }
            | Self::Rotate { center, .. }
            | Self::Mirror { center, .. } => center + self.apply_vector(p - center),
        }
    }

    /// The image of the vector `v` (linear part only: no translation).
    #[must_use]
    pub fn apply_vector(&self, v: Vec2) -> Vec2 {
        match *self {
            Self::Translate(_) => v,
            Self::Scale { sx, sy, .. } => Vec2::new(v.x * sx, v.y * sy),
            Self::Rotate { deg, .. } => {
                let (s, c) = ricuci_geom::sin_cos_deg(deg);
                Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
            }
            Self::Mirror {
                axis: MirrorAxis::Horizontal,
                ..
            } => Vec2::new(-v.x, v.y),
            Self::Mirror {
                axis: MirrorAxis::Vertical,
                ..
            } => Vec2::new(v.x, -v.y),
        }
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
        let valid = match *op {
            TransformOp::Translate(v) => v.is_finite(),
            TransformOp::Scale { center, sx, sy } => {
                center.is_finite() && sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0
            }
            TransformOp::Rotate { center, deg } => center.is_finite() && deg.is_finite(),
            TransformOp::Mirror { center, .. } => center.is_finite(),
        };
        if !valid {
            return Err(CommandError::InvalidParameter("transform"));
        }
        let mut result = self.clone();
        let transform_shape = |shape: &mut Shape| {
            for node in &mut shape.nodes {
                node.pos = op.apply_point(node.pos);
                if let NodeKind::Curve {
                    handle_in,
                    handle_out,
                } = &mut node.kind
                {
                    *handle_in = op.apply_vector(*handle_in);
                    *handle_out = op.apply_vector(*handle_out);
                }
            }
        };
        match &mut result.body {
            ObjectBody::Shape {
                shape,
                stitch,
                contours,
                ..
            } => {
                transform_shape(shape);
                for contour in contours.iter_mut() {
                    transform_shape(&mut contour.shape);
                }
                if let StitchSpec::Fill(p) = stitch {
                    p.angle_deg = match *op {
                        TransformOp::Rotate { deg, .. } => {
                            (p.angle_deg + deg.rem_euclid(180.0)).rem_euclid(180.0)
                        }
                        TransformOp::Mirror { .. } => (180.0 - p.angle_deg).rem_euclid(180.0),
                        _ => p.angle_deg,
                    };
                }
            }
            ObjectBody::Text(text) => {
                // ADR 0019, point 7: move, rotate, scale proportionally.
                let placement = &mut text.placement;
                match *op {
                    TransformOp::Translate(_) => {}
                    TransformOp::Rotate { deg, .. } => {
                        placement.angle_deg = (placement.angle_deg + deg).rem_euclid(360.0);
                    }
                    TransformOp::Scale { sx, sy, .. } if sx == sy => {
                        text.spec.height_mm *= sx;
                        text.spec.spacing_mm *= sx;
                    }
                    TransformOp::Scale { .. } | TransformOp::Mirror { .. } => {
                        return Err(CommandError::TextTransform(self.id));
                    }
                }
                placement.origin = op.apply_point(placement.origin);
            }
            ObjectBody::StitchBlock {
                points,
                color_change_at,
            } => {
                if matches!(op, TransformOp::Scale { .. }) {
                    return Err(CommandError::ScaleStitchBlock(self.id));
                }
                for point in points {
                    point.pos = op.apply_point(point.pos);
                }
                *color_change_at = color_change_at.map(|p| op.apply_point(p));
            }
        }
        crate::validate::object(&result).map_err(|_| CommandError::OutOfRange)?;
        Ok(result)
    }

    /// Bounding box of what the object sews: the curve of a shape and of its
    /// added contours (satin width included), the records of a block. `None`
    /// for an empty object, and for a text: its outlines need the font
    /// ([`Document::bounds_of_with`]).
    #[must_use]
    pub fn bounds(&self) -> Option<Bounds> {
        let (points, width): (Vec<Vec2>, f64) = match &self.body {
            ObjectBody::Shape {
                shape,
                stitch,
                contours,
                ..
            } => {
                let mut points = Vec::new();
                let added = contours
                    .iter()
                    .filter(|c| c.role == ContourRole::Add)
                    .map(|c| &c.shape);
                for s in std::iter::once(shape).chain(added) {
                    let path = s.to_path()?;
                    points.extend(flatten(&path, 0.01)?.into_iter().map(|v| v.point));
                }
                let width = match stitch {
                    StitchSpec::Satin(p) => p.width / 2.0,
                    StitchSpec::Applique(p) => p.border_width / 2.0,
                    _ => 0.0,
                };
                (points, width)
            }
            ObjectBody::StitchBlock { points, .. } => (points.iter().map(|p| p.pos).collect(), 0.0),
            ObjectBody::Text(_) => return None,
        };
        let mut bounds = Bounds::point(*points.first()?);
        for p in points {
            bounds = bounds.including(p);
        }
        let margin = Vec2::new(width, width);
        Some(Bounds {
            min: bounds.min - margin,
            max: bounds.max + margin,
        })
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

    /// As [`Self::bounds_of`], texts included, with the fonts and the
    /// outlines of `cache`.
    #[must_use]
    pub fn bounds_of_with(&self, cache: &StitchCache, ids: &[ObjectId]) -> Option<Bounds> {
        ids.iter()
            .filter_map(|&id| cache.peek_bounds(self.object(id)?))
            .reduce(Bounds::union)
    }

    /// Bounding box of every object, texts left out.
    #[must_use]
    pub fn bounds(&self) -> Option<Bounds> {
        self.objects
            .iter()
            .filter_map(Object::bounds)
            .reduce(Bounds::union)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quarter_turn_and_mirror_are_exact() {
        let point = Vec2::new(2.0, 3.0);
        assert_eq!(
            TransformOp::Rotate {
                center: Vec2::ZERO,
                deg: 90.0
            }
            .apply_point(point),
            Vec2::new(-3.0, 2.0)
        );
        assert_eq!(
            TransformOp::Mirror {
                axis: MirrorAxis::Horizontal,
                center: Vec2::ZERO
            }
            .apply_point(point),
            Vec2::new(-2.0, 3.0)
        );
    }
}
