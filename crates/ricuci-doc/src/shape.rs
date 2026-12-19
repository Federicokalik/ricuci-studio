// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shapes: from nodes to paths, and the shapes of the Shapes tool
//! (ADR 0013, point 3).
//!
//! # Rules
//!
//! - **Tangent of an Auto node**: `(next − previous) / 6`. On an open shape
//!   the first and last node use themselves in place of the missing
//!   neighbour. The handle out is `+tangent`, the handle in `−tangent`.
//! - **Corner**: no handle of its own (zero).
//! - **Curve**: the user's handles, relative to the node.
//! - A segment whose two facing handles are both zero is a straight
//!   [`Seg::Line`]; otherwise a [`Seg::Cubic`] with control points
//!   `a + handle_out(a)` and `b + handle_in(b)`.
//! - Only `+ − × ÷` (ADR 0010): the same shape gives the same path on every
//!   platform.
//!
//! [`Seg::Line`]: ricuci_geom::Seg::Line
//! [`Seg::Cubic`]: ricuci_geom::Seg::Cubic

use ricuci_geom::{Path, Vec2};

use crate::object::Shape;

impl Shape {
    /// Smallest number of nodes of an open shape.
    pub const MIN_OPEN_NODES: usize = 2;
    /// Smallest number of nodes of a closed shape.
    pub const MIN_CLOSED_NODES: usize = 3;

    /// The path of the shape; `None` with too few nodes
    /// ([`Self::MIN_OPEN_NODES`], [`Self::MIN_CLOSED_NODES`]).
    #[must_use]
    pub fn to_path(&self) -> Option<Path> {
        None
    }

    /// Axis-aligned rectangle from `min` to `max`: four Corner nodes, closed,
    /// in the order of [`Path::rect`] (bottom-left, top-left, top-right,
    /// bottom-right), so that `to_path` equals `Path::rect(min, max)`.
    #[must_use]
    pub fn rect(min: Vec2, max: Vec2) -> Self {
        let _ = (min, max);
        Self::default()
    }

    /// Ellipse with axes parallel to x and y: four Curve nodes with the
    /// handles of [`ricuci_geom::KAPPA`], closed, in the order of
    /// [`Path::ellipse`] (left, top, right, bottom), so that `to_path` equals
    /// `Path::ellipse(center, rx, ry)`.
    #[must_use]
    pub fn ellipse(center: Vec2, rx: f64, ry: f64) -> Self {
        let _ = (center, rx, ry);
        Self::default()
    }

    /// Regular convex polygon with `sides` corners (clamped to 3–12) inscribed
    /// in the ellipse of radii `rx`, `ry`, the first corner at the top,
    /// clockwise in the user view; angles with
    /// [`ricuci_geom::sin_cos_deg`].
    #[must_use]
    pub fn polygon(center: Vec2, rx: f64, ry: f64, sides: u8) -> Self {
        let _ = (center, rx, ry, sides);
        Self::default()
    }
}
