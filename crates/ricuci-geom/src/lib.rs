// SPDX-License-Identifier: AGPL-3.0-or-later

//! Geometry for Ricuci Studio.
//!
//! Content: `Vec2`, paths of lines and cubic Bézier curves, regions and a
//! deterministic sine and cosine. Flattening, offsets, intersections and the
//! other algorithms of the P2 live in their own modules. Boolean operations,
//! offsets and strokes (P6, ADR 0016) work on [`Area`]s on an integer grid of
//! [`GRID_MM`].
//!
//! Rules (ADR 0004, ADR 0006, ADR 0010):
//! - only `std`, no external dependencies;
//! - model units are millimetres as `f64`, with y pointing up;
//! - no I/O, no clock, no global state: pure functions only;
//! - only IEEE-exact arithmetic: no `sin`, `cos`, `atan2`, `exp`, `powf`,
//!   `hypot` or `mul_add` from `std` (the crate's `clippy.toml` rejects them).
//!   Use [`sin_cos_deg`].
//!
//! The types in this file are a contract (AGENTS.md): only the coordinator
//! changes them.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

mod boolean;
mod offset;
mod polyline;
mod trig;

pub use boolean::{
    Area, BooleanError, FillRule, GRID_MM, MAX_BOOLEAN_COORDINATE_MM, MAX_BOOLEAN_VERTICES, Piece,
    Ring, Work, ring_from_path,
};
pub use offset::{offset, offset_within, stroke, stroke_within};

pub use polyline::{
    Vertex, bounds, divide_segment, flatten, horizontal_intersections, inset_polygon, is_convex,
    point_at_distance, polyline_length, reduce_vertices, rotate_closed, segment_intersection,
    signed_area,
};
pub use trig::sin_cos_deg;

/// Ellipse approximation constant for one quarter arc: `4/3 · (√2 − 1)`.
pub const KAPPA: f64 = 0.552_284_749_830_793_4;

/// A point or a vector in millimetres, y pointing up (user view).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    /// Horizontal coordinate, mm.
    pub x: f64,
    /// Vertical coordinate, mm, growing upwards.
    pub y: f64,
}

impl Vec2 {
    /// The origin.
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    /// A vector from its coordinates.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Dot product.
    #[must_use]
    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    /// z component of the cross product: positive when `other` turns
    /// counter-clockwise from `self`.
    #[must_use]
    pub fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }

    /// Squared length.
    #[must_use]
    pub fn length_squared(self) -> f64 {
        self.dot(self)
    }

    /// Length (`sqrt` is IEEE-exact, ADR 0010).
    #[must_use]
    pub fn length(self) -> f64 {
        self.length_squared().sqrt()
    }

    /// Unit vector in the same direction, or `None` for a zero or non-finite
    /// vector.
    #[must_use]
    pub fn normalized(self) -> Option<Self> {
        let len = self.length();
        if len > 0.0 && len.is_finite() {
            Some(self / len)
        } else {
            None
        }
    }

    /// The vector turned 90° counter-clockwise: `(−y, x)`.
    #[must_use]
    pub const fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }

    /// Distance to another point.
    #[must_use]
    pub fn distance(self, other: Self) -> f64 {
        (other - self).length()
    }

    /// Linear interpolation: `self` at `t = 0`, `other` at `t = 1`.
    #[must_use]
    pub fn lerp(self, other: Self, t: f64) -> Self {
        self + (other - self) * t
    }

    /// The vector rotated counter-clockwise by an angle given as its sine and
    /// cosine (from [`sin_cos_deg`]).
    #[must_use]
    pub fn rotated(self, sin: f64, cos: f64) -> Self {
        Self::new(self.x * cos - self.y * sin, self.x * sin + self.y * cos)
    }

    /// Both coordinates are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl SubAssign for Vec2 {
    fn sub_assign(&mut self, rhs: Self) {
        *self = *self - rhs;
    }
}

impl Mul<f64> for Vec2 {
    type Output = Self;
    fn mul(self, rhs: f64) -> Self {
        Self::new(self.x * rhs, self.y * rhs)
    }
}

impl Div<f64> for Vec2 {
    type Output = Self;
    fn div(self, rhs: f64) -> Self {
        Self::new(self.x / rhs, self.y / rhs)
    }
}

impl Neg for Vec2 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

/// One segment of a [`Path`]; it starts where the previous one ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    /// Straight line to the end point.
    Line(Vec2),
    /// Cubic Bézier curve: first control point, second control point, end
    /// point.
    Cubic(Vec2, Vec2, Vec2),
}

impl Seg {
    /// The end point.
    #[must_use]
    pub const fn end(&self) -> Vec2 {
        match *self {
            Self::Line(end) | Self::Cubic(_, _, end) => end,
        }
    }

    /// The segment with every point mapped by `f`. Exact for affine maps.
    #[must_use]
    pub fn map(&self, f: impl Fn(Vec2) -> Vec2) -> Self {
        match *self {
            Self::Line(end) => Self::Line(f(end)),
            Self::Cubic(c1, c2, end) => Self::Cubic(f(c1), f(c2), f(end)),
        }
    }
}

/// A sequence of segments from a start point. The segment end points are the
/// user's nodes: stitch generators always put a penetration on them.
///
/// A closed path returns to `start`: the closing segment is implicit when the
/// last end point differs from `start`, and absent when it is equal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    /// First node.
    pub start: Vec2,
    /// The segments, in drawing order.
    pub segs: Vec<Seg>,
    /// The path returns to `start`.
    pub closed: bool,
}

impl Path {
    /// Closed polygon through `points`, in the given order. With no points it
    /// is an empty path at the origin.
    #[must_use]
    pub fn polygon(points: &[Vec2]) -> Self {
        let (start, rest) = match points.split_first() {
            Some((first, rest)) => (*first, rest),
            None => (Vec2::ZERO, &[][..]),
        };
        Self {
            start,
            segs: rest.iter().map(|p| Seg::Line(*p)).collect(),
            closed: true,
        }
    }

    /// Open polyline through `points`, in the given order.
    #[must_use]
    pub fn polyline(points: &[Vec2]) -> Self {
        Self {
            closed: false,
            ..Self::polygon(points)
        }
    }

    /// Axis-aligned rectangle, clockwise in the user view (y up): from the
    /// bottom-left corner `min` up to the top-left corner, then right, down
    /// and back.
    #[must_use]
    pub fn rect(min: Vec2, max: Vec2) -> Self {
        Self::polygon(&[min, Vec2::new(min.x, max.y), max, Vec2::new(max.x, min.y)])
    }

    /// Ellipse with axes parallel to x and y, made of four cubic Bézier
    /// curves ([`KAPPA`]). Clockwise in the user view, from the leftmost
    /// point: up, right, down and back.
    #[must_use]
    pub fn ellipse(center: Vec2, rx: f64, ry: f64) -> Self {
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        let c = center;
        let left = Vec2::new(c.x - rx, c.y);
        let top = Vec2::new(c.x, c.y + ry);
        let right = Vec2::new(c.x + rx, c.y);
        let bottom = Vec2::new(c.x, c.y - ry);
        Self {
            start: left,
            segs: vec![
                Seg::Cubic(
                    Vec2::new(left.x, left.y + ky),
                    Vec2::new(top.x - kx, top.y),
                    top,
                ),
                Seg::Cubic(
                    Vec2::new(top.x + kx, top.y),
                    Vec2::new(right.x, right.y + ky),
                    right,
                ),
                Seg::Cubic(
                    Vec2::new(right.x, right.y - ky),
                    Vec2::new(bottom.x + kx, bottom.y),
                    bottom,
                ),
                Seg::Cubic(
                    Vec2::new(bottom.x - kx, bottom.y),
                    Vec2::new(left.x, left.y - ky),
                    left,
                ),
            ],
            closed: true,
        }
    }

    /// The path with every point mapped by `f`. Exact for affine maps such as
    /// translations and rotations.
    #[must_use]
    pub fn map(&self, f: impl Fn(Vec2) -> Vec2) -> Self {
        Self {
            start: f(self.start),
            segs: self.segs.iter().map(|s| s.map(&f)).collect(),
            closed: self.closed,
        }
    }

    /// Every coordinate, control points included, is finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.start.is_finite()
            && self.segs.iter().all(|s| match *s {
                Seg::Line(end) => end.is_finite(),
                Seg::Cubic(c1, c2, end) => c1.is_finite() && c2.is_finite() && end.is_finite(),
            })
    }
}

/// A filled region: one connected piece with its holes (ADR 0016, point 8).
///
/// A region without holes goes to the fill generator with its curves, as in
/// the P2. Regions with holes come from [`Area`] pieces (polylines).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    /// The outer contour; it must be closed.
    pub outer: Path,
    /// Holes inside `outer`, closed, disjoint from each other.
    pub holes: Vec<Path>,
}

impl Region {
    /// A region without holes.
    #[must_use]
    pub const fn new(outer: Path) -> Self {
        Self {
            outer,
            holes: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, Seg, Vec2};

    #[test]
    fn vector_operations() {
        let a = Vec2::new(3.0, 4.0);
        assert_eq!(a.length(), 5.0);
        assert_eq!(a.normalized(), Some(Vec2::new(0.6, 0.8)));
        assert_eq!(Vec2::ZERO.normalized(), None);
        assert_eq!(a.perp(), Vec2::new(-4.0, 3.0));
        assert_eq!(a.cross(a.perp()), 25.0);
        assert_eq!(a.dot(a.perp()), 0.0);
        assert_eq!(a - a, Vec2::ZERO);
        assert_eq!(-a * 2.0, Vec2::new(-6.0, -8.0));
        assert_eq!(Vec2::new(1.0, 0.0).rotated(1.0, 0.0), Vec2::new(0.0, 1.0));
    }

    #[test]
    fn rect_is_clockwise_from_the_bottom_left() {
        let r = Path::rect(Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0));
        assert_eq!(r.start, Vec2::new(-15.0, -10.0));
        assert_eq!(r.segs.len(), 3);
        assert_eq!(r.segs[0], Seg::Line(Vec2::new(-15.0, 10.0)));
        assert!(r.closed);
    }

    #[test]
    fn ellipse_passes_through_its_axes() {
        let e = Path::ellipse(Vec2::ZERO, 15.0, 10.0);
        let ends: Vec<Vec2> = e.segs.iter().map(Seg::end).collect();
        assert_eq!(
            ends,
            [
                Vec2::new(0.0, 10.0),
                Vec2::new(15.0, 0.0),
                Vec2::new(0.0, -10.0),
                Vec2::new(-15.0, 0.0),
            ]
        );
        assert_eq!(e.start, Vec2::new(-15.0, 0.0));
    }

    #[test]
    fn map_translates_every_point() {
        let r = Path::rect(Vec2::ZERO, Vec2::new(2.0, 1.0)).map(|p| p + Vec2::new(10.0, 0.0));
        assert_eq!(r.start, Vec2::new(10.0, 0.0));
        assert!(r.is_finite());
        let bad = Path::polyline(&[Vec2::ZERO, Vec2::new(f64::NAN, 0.0)]);
        assert!(!bad.is_finite());
    }
}
