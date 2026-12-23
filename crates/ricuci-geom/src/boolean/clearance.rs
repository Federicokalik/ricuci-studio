// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which convex shapes come close to an area: the shrink of an area leaves
//! out the parts of its bands that cannot change the result, and this check
//! proves it afterwards (`crate::offset`).

use super::snap::{Bounds, Bvh};
use super::{Area, BooleanError, GRID_MM, GridSegment, Work, grid_segments};
use crate::Vec2;

/// Distance under which a shape is close to an area, mm: 8 grid cells. The
/// two snap roundings of a shrink move a point by less than 2 cells.
const CLEARANCE_MM: f64 = 8.0 * GRID_MM;

/// Units for one test of a segment against a shape: up to five directions,
/// each with a square root.
const SEPARATION_COST: usize = 16;

/// The boundary of an area, ready for the queries.
pub(crate) struct Clearance {
    segments: Vec<GridSegment>,
    boxes: Vec<Bounds>,
    tree: Bvh,
}

impl Clearance {
    /// # Errors
    /// [`BooleanError::TooComplex`] when `work` runs out; the limits of the
    /// input as in the boolean operations.
    pub(crate) fn new(area: &Area, work: &mut Work) -> Result<Self, BooleanError> {
        work.spend_sort(area.vertex_count())?;
        let segments = grid_segments(&area.rings().cloned().collect::<Vec<_>>())?;
        let boxes: Vec<Bounds> = segments.iter().map(|&s| Bounds::of_segment(s)).collect();
        let tree = Bvh::new(&boxes);
        Ok(Self {
            segments,
            boxes,
            tree,
        })
    }

    /// The filled convex `shape` may come within [`CLEARANCE_MM`] of the
    /// boundary of the area, or hold a part of it. Never `false` when it
    /// does; `true` for some shapes a little further away.
    ///
    /// # Errors
    /// [`BooleanError::TooComplex`] when `work` runs out.
    pub(crate) fn is_near(&self, shape: &[Vec2], work: &mut Work) -> Result<bool, BooleanError> {
        let Some(&first) = shape.first() else {
            return Ok(false);
        };
        let (lo, hi) = shape.iter().fold((first, first), |(lo, hi), p| {
            (
                Vec2::new(lo.x.min(p.x), lo.y.min(p.y)),
                Vec2::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        });
        // Doubled grid coordinates, as in `Bounds`.
        let low = |v: f64| (2.0 * (v - CLEARANCE_MM) / GRID_MM).floor() as i64;
        let high = |v: f64| (2.0 * (v + CLEARANCE_MM) / GRID_MM).ceil() as i64;
        let reach = Bounds::of_corners((low(lo.x), low(lo.y)), (high(hi.x), high(hi.y)));
        let mut visited = 1;
        let mut tested = 0;
        let near = self.tree.search(
            |bounds| bounds.overlaps(reach),
            None,
            &mut visited,
            |item| {
                if !self.boxes[item].overlaps(reach) {
                    return false;
                }
                tested += 1;
                let segment = self.segments[item];
                let point = |x: i64, y: i64| Vec2::new(x as f64 * GRID_MM, y as f64 * GRID_MM);
                !separated(
                    shape,
                    point(segment.start.x, segment.start.y),
                    point(segment.end.x, segment.end.y),
                )
            },
        );
        work.spend(visited + tested * SEPARATION_COST)?;
        Ok(near)
    }
}

/// A side of the convex `shape`, or the segment from `a` to `b`, gives a
/// direction along which the two are more than [`CLEARANCE_MM`] apart.
fn separated(shape: &[Vec2], a: Vec2, b: Vec2) -> bool {
    let apart = |direction: Vec2| {
        let Some(unit) = direction.normalized() else {
            return false;
        };
        let axis = Vec2::new(-unit.y, unit.x);
        let (s, t) = (axis.dot(a), axis.dot(b));
        let (lo, hi) = shape
            .iter()
            .map(|p| axis.dot(*p))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                (lo.min(d), hi.max(d))
            });
        s.min(t) > hi + CLEARANCE_MM || s.max(t) < lo - CLEARANCE_MM
    };
    apart(b - a) || (0..shape.len()).any(|i| apart(shape[(i + 1) % shape.len()] - shape[i]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FillRule, Ring};

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring {
        vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ]
    }

    #[test]
    fn near_far_and_around() {
        let area = Area::from_rings(&[rect(0.0, 0.0, 10.0, 10.0)], FillRule::NonZero).unwrap();
        let mut work = Work::new(Work::DEFAULT_UNITS);
        let clearance = Clearance::new(&area, &mut work).unwrap();
        let mut near = |shape: Ring| clearance.is_near(&shape, &mut work).unwrap();
        assert!(!near(rect(10.1, 0.0, 11.0, 10.0)));
        assert!(near(rect(10.005, 0.0, 11.0, 10.0)));
        assert!(near(rect(9.0, 4.0, 11.0, 5.0)));
        assert!(near(rect(-1.0, -1.0, 11.0, 11.0)));
        // A slanted shape whose box meets the corner, but not the shape.
        assert!(!near(vec![
            Vec2::new(12.0, 9.0),
            Vec2::new(9.0, 12.0),
            Vec2::new(12.0, 12.0),
        ]));
        let empty = Clearance::new(&Area::empty(), &mut work).unwrap();
        assert!(!empty.is_near(&rect(0.0, 0.0, 1.0, 1.0), &mut work).unwrap());
    }
}
