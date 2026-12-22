// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cover and sewn area of the objects (ADR 0017, points 1, 2 and 4).
//!
//! # Contract
//!
//! - **Cover** of a shape object ([`Object::coverage`]):
//!   - fill: (main shape ∪ `Add` contours) − `Cut` contours;
//!   - satin: `stroke` of the flattened path with half the width;
//!   - running stitch and stitch blocks: no cover (`None`);
//!   - text: its letters, except for a running stitch. They need the font:
//!     [`Object::coverage`] and [`Document::sewn_area`] do not see them, the
//!     [`StitchCache`](crate::StitchCache) of the export and of the check
//!     does ([`crate::text`]).
//! - **Sewn area** of a fill ([`Document::sewn_area`]): its cover minus the
//!   union of the covers of its knockouts, each shrunk by
//!   [`DocSettings::overlap_mm`]. Knockouts that are missing, not after the
//!   object in the sewing order, or whose box cannot reach the box of the
//!   object ([`reaches`]) are ignored.
//! - Curves are flattened within [`AREA_TOLERANCE_MM`].
//! - Deterministic: only the operations of `ricuci-geom` (ADR 0016).
//! - **Difference in steps** (third round of the P6 review, R3): the shrunk
//!   knockouts are cut from the cover a group at a time ([`steps`]): the
//!   knockouts in their order, each group of at most [`STEP_VERTICES`]
//!   vertices (a larger knockout is a group alone). A step is one boolean
//!   operation: the pieces of every knockout of the group go in as one area,
//!   which the difference reads with the non-zero rule (their union),
//!   without a union of their own.
//! - **Work**: one cover, one shrunk cover and one step of the difference
//!   are each a task of at most [`TASK_UNITS`] units of boolean work,
//!   whatever the budget of the caller ([`crate::stitching`]).
//!
//! [`DocSettings::overlap_mm`]: crate::DocSettings::overlap_mm

use std::ops::Range;
use std::sync::Arc;

use ricuci_geom::{
    Area, BooleanError, FillRule, GRID_MM, Piece, Vec2, Work, flatten, offset_within,
    ring_from_path, stroke_within,
};

use crate::document::Document;
use crate::object::{Bounds, ContourRole, Object, ObjectBody, ObjectId, Shape, StitchSpec};

/// Flattening tolerance of curves before boolean operations, mm.
pub const AREA_TOLERANCE_MM: f64 = 0.01;

/// Mitre limit of the shrink of a knockout.
pub const KNOCKOUT_MITER_LIMIT: f64 = 2.0;

/// Most units of boolean work of one task (a cover, a shrunk cover, a
/// difference, a test of two covers): the budget of one operation of
/// `ricuci-geom` before the shared budget.
pub const TASK_UNITS: u64 = Work::DEFAULT_UNITS;

/// Most vertices of the knockouts cut in one step of a difference
/// ([`steps`]): a step of this size and the cover of a fill cost a few
/// percent of [`TASK_UNITS`] when their edges do not cross much.
pub const STEP_VERTICES: usize = 50_000;

impl Object {
    /// The area the object covers (see the module contract); `None` for a
    /// running stitch or a stitch block.
    ///
    /// # Errors
    ///
    /// [`BooleanError`] from the geometry (limits of untrusted input).
    pub fn coverage(&self) -> Result<Option<Area>, BooleanError> {
        self.coverage_within(&mut Work::new(TASK_UNITS))
    }

    /// As [`Self::coverage`], charging `work`.
    pub(crate) fn coverage_within(&self, work: &mut Work) -> Result<Option<Area>, BooleanError> {
        let ObjectBody::Shape {
            shape,
            stitch,
            contours,
            ..
        } = &self.body
        else {
            return Ok(None);
        };
        match stitch {
            StitchSpec::Running(_) => Ok(None),
            StitchSpec::Satin(p) => {
                let Some(path) = shape.to_path() else {
                    return Ok(Some(Area::empty()));
                };
                let Some(vertices) = flatten(&path, AREA_TOLERANCE_MM) else {
                    return Err(BooleanError::OutOfRange);
                };
                let points: Vec<Vec2> = vertices.into_iter().map(|v| v.point).collect();
                stroke_within(&points, shape.closed, p.width / 2.0, work).map(Some)
            }
            StitchSpec::Fill(_) | StitchSpec::Applique(_) => {
                let added = std::iter::once(shape).chain(
                    contours
                        .iter()
                        .filter(|c| c.role == ContourRole::Add)
                        .map(|c| &c.shape),
                );
                let cut = contours
                    .iter()
                    .filter(|c| c.role == ContourRole::Cut)
                    .map(|c| &c.shape);
                let cover = union_of(added, work)?;
                let holes = union_of(cut, work)?;
                let base = if holes.is_empty() {
                    cover
                } else {
                    cover.difference_within(&holes, work)?
                };
                // ADR 0020, point 6: an appliqué also covers half of its
                // border, on every ring.
                let StitchSpec::Applique(p) = stitch else {
                    return Ok(Some(base));
                };
                let mut parts = vec![base];
                for ring in std::iter::once(shape).chain(contours.iter().map(|c| &c.shape)) {
                    let Some(path) = ring.to_path() else {
                        continue;
                    };
                    let Some(vertices) = flatten(&path, AREA_TOLERANCE_MM) else {
                        return Err(BooleanError::OutOfRange);
                    };
                    let points: Vec<Vec2> = vertices.into_iter().map(|v| v.point).collect();
                    parts.push(stroke_within(&points, true, p.border_width / 2.0, work)?);
                }
                Area::union_all_within(&parts, work).map(Some)
            }
        }
    }
}

/// The union of the closed `shapes`, each on its own: the orientation of a
/// shape never turns it into a hole of another.
fn union_of<'a>(
    shapes: impl Iterator<Item = &'a Shape>,
    work: &mut Work,
) -> Result<Area, BooleanError> {
    let mut areas = Vec::new();
    for shape in shapes {
        let Some(path) = shape.to_path() else {
            continue;
        };
        if let Some(ring) = ring_from_path(&path, AREA_TOLERANCE_MM) {
            areas.push(Area::from_rings_within(&[ring], FillRule::NonZero, work)?);
        }
    }
    match areas.len() {
        0 => Ok(Area::empty()),
        1 => Ok(areas.pop().unwrap_or_default()),
        _ => Area::union_all_within(&areas, work),
    }
}

/// The cover of a knockout shrunk by `overlap_mm`.
pub(crate) fn shrunk_within(
    cover: &Area,
    overlap_mm: f64,
    work: &mut Work,
) -> Result<Area, BooleanError> {
    offset_within(cover, -overlap_mm, KNOCKOUT_MITER_LIMIT, work)
}

/// The steps of a difference: consecutive groups of the cuts whose
/// `vertices` are given, each of at most [`STEP_VERTICES`] vertices unless
/// one cut alone has more (module contract). No cut, no step.
pub(crate) fn steps(vertices: impl IntoIterator<Item = usize>) -> Vec<Range<usize>> {
    let mut steps: Vec<Range<usize>> = Vec::new();
    let mut held = 0usize;
    for (i, count) in vertices.into_iter().enumerate() {
        match steps.last_mut() {
            Some(step) if held.saturating_add(count) <= STEP_VERTICES => {
                step.end = i + 1;
                held += count;
            }
            _ => {
                steps.push(i..i + 1);
                held = count;
            }
        }
    }
    steps
}

/// One step of a difference: `area` minus the union of `cuts`, in one
/// boolean operation (module contract).
pub(crate) fn cut_within(
    area: &Area,
    cuts: &[Arc<Area>],
    work: &mut Work,
) -> Result<Area, BooleanError> {
    match cuts {
        [] => Ok(area.clone()),
        [one] => area.difference_within(one, work),
        _ => {
            // Every cut is canonical: its winding is 1 inside, 0 outside.
            // Side by side their windings add up, and the difference takes
            // a point out where the sum is not zero: in their union.
            let pieces: Vec<Piece> = cuts
                .iter()
                .flat_map(|cut| cut.pieces.iter().cloned())
                .collect();
            area.difference_within(&Area { pieces }, work)
        }
    }
}

/// The box that surely holds the cover of `object` when its bounds are
/// `bounds`: a satin stroke reaches its mitre limit (twice the half width,
/// the bounds hold one) and the grid rounds by half a cell.
pub(crate) fn cover_box(object: &Object, bounds: Option<Bounds>) -> Option<Bounds> {
    let extra = match &object.body {
        ObjectBody::Shape {
            stitch: StitchSpec::Satin(p),
            ..
        } => p.width / 2.0,
        ObjectBody::Shape { .. } | ObjectBody::Text(_) => 0.0,
        ObjectBody::StitchBlock { .. } => return bounds,
    } + 4.0 * GRID_MM;
    bounds.map(|b| Bounds {
        min: b.min - Vec2::new(extra, extra),
        max: b.max + Vec2::new(extra, extra),
    })
}

/// Whether the cover of a knockout whose [`cover_box`] is `knockout` can
/// reach an object whose bounds are `own`: their boxes meet. An object
/// without bounds (nothing to flatten) is never reached.
pub(crate) fn reaches(own: Option<Bounds>, knockout: Option<Bounds>) -> bool {
    match (own, knockout) {
        (Some(a), Some(b)) => {
            a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
        }
        _ => false,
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
        let Some(index) = self.index_of(id) else {
            return Ok(None);
        };
        let object = &self.objects[index];
        let ObjectBody::Shape {
            stitch: StitchSpec::Fill(_),
            knockouts,
            ..
        } = &object.body
        else {
            return Ok(None);
        };
        let Some(cover) = object.coverage()? else {
            return Ok(None);
        };
        let own = object.bounds();
        let mut cuts = Vec::new();
        for knockout in knockouts {
            let Some(above) = self.index_of(*knockout).filter(|&i| i > index) else {
                continue;
            };
            let above = &self.objects[above];
            if !reaches(own, cover_box(above, above.bounds())) {
                continue;
            }
            if let Some(area) = above.coverage()? {
                let shrunk =
                    shrunk_within(&area, self.settings.overlap_mm, &mut Work::new(TASK_UNITS))?;
                if !shrunk.is_empty() {
                    cuts.push(Arc::new(shrunk));
                }
            }
        }
        let mut sewn = cover;
        for step in steps(cuts.iter().map(|cut| cut.vertex_count())) {
            sewn = cut_within(&sewn, &cuts[step], &mut Work::new(TASK_UNITS))?;
        }
        Ok(Some(sewn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::Thread;
    use crate::object::{Contour, Node, NodeKind};
    use ricuci_stitch::{FillParams, RunningParams, SatinParams};

    fn object(id: u64, shape: Shape, stitch: StitchSpec) -> Object {
        Object {
            id: ObjectId(id),
            name: String::new(),
            thread: Some(Thread::rgb(0x0011_2233)),
            body: ObjectBody::shape(shape, stitch),
        }
    }

    fn fill() -> StitchSpec {
        StitchSpec::Fill(FillParams::default())
    }

    fn close(a: f64, b: f64, tolerance: f64) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn cover_of_fills_satins_and_running_stitches() {
        let rect = object(0, Shape::rect(Vec2::ZERO, Vec2::new(20.0, 10.0)), fill());
        assert_eq!(rect.coverage().unwrap().unwrap().area(), 200.0);

        // A ring: an ellipse with a Cut contour of half its radii.
        let mut ring = object(1, Shape::ellipse(Vec2::ZERO, 20.0, 10.0), fill());
        if let ObjectBody::Shape { contours, .. } = &mut ring.body {
            contours.push(Contour {
                shape: Shape::ellipse(Vec2::ZERO, 10.0, 5.0),
                role: ContourRole::Cut,
            });
        }
        let expected = std::f64::consts::PI * (200.0 - 50.0);
        let area = ring.coverage().unwrap().unwrap();
        assert!(
            close(area.area(), expected, expected * 0.002),
            "{}",
            area.area()
        );
        assert_eq!(area.pieces[0].holes.len(), 1);

        // Two Add contours drawn in opposite directions still add up.
        let mut merged = object(2, Shape::rect(Vec2::ZERO, Vec2::new(10.0, 10.0)), fill());
        let mut reversed = Shape::rect(Vec2::new(5.0, 0.0), Vec2::new(15.0, 10.0));
        reversed.nodes.reverse();
        if let ObjectBody::Shape { contours, .. } = &mut merged.body {
            contours.push(Contour {
                shape: reversed,
                role: ContourRole::Add,
            });
        }
        assert_eq!(merged.coverage().unwrap().unwrap().area(), 150.0);

        let line = Shape {
            nodes: vec![
                Node::new(Vec2::ZERO, NodeKind::Corner),
                Node::new(Vec2::new(30.0, 0.0), NodeKind::Corner),
            ],
            closed: false,
        };
        let satin = object(
            3,
            line.clone(),
            StitchSpec::Satin(SatinParams {
                width: 4.0,
                ..SatinParams::default()
            }),
        );
        assert_eq!(satin.coverage().unwrap().unwrap().area(), 120.0);
        let running = object(4, line, StitchSpec::Running(RunningParams::default()));
        assert_eq!(running.coverage().unwrap(), None);
    }

    #[test]
    fn knockouts_above_are_cut_with_the_overlap() {
        let mut doc = Document::new();
        let mut base = object(0, Shape::rect(Vec2::ZERO, Vec2::new(40.0, 20.0)), fill());
        if let ObjectBody::Shape { knockouts, .. } = &mut base.body {
            knockouts.extend([ObjectId(1), ObjectId(2), ObjectId(9)]);
        }
        let top = object(
            1,
            Shape::rect(Vec2::new(10.0, 5.0), Vec2::new(20.0, 15.0)),
            fill(),
        );
        doc.objects = vec![base, top];
        doc.next_id = 2;
        // The 10 × 10 square shrunk by 0.4 mm: 9.2 × 9.2, within the grid
        // of the booleans (the perimeter times 1/1024 mm).
        let sewn = doc.sewn_area(ObjectId(0)).unwrap().unwrap();
        assert!(
            close(sewn.area(), 800.0 - 9.2 * 9.2, 0.04),
            "{}",
            sewn.area()
        );
        assert_eq!(sewn.pieces[0].holes.len(), 1);
        // A knockout below the object is ignored; so is a missing id.
        doc.objects.swap(0, 1);
        assert_eq!(doc.sewn_area(ObjectId(0)).unwrap().unwrap().area(), 800.0);
        // Only fills have a sewn area.
        assert_eq!(doc.sewn_area(ObjectId(7)).unwrap(), None);
    }

    #[test]
    fn steps_group_the_cuts_by_vertices() {
        assert!(steps(Vec::new()).is_empty());
        assert_eq!(steps([10, 20, 30]), vec![0..3]);
        let big = STEP_VERTICES;
        assert_eq!(
            steps([big / 2, big / 2, 1, big + 1, 5, big]),
            vec![0..2, 2..3, 3..4, 4..5, 5..6]
        );
    }

    /// One step cuts overlapping and separate knockouts as their union does.
    #[test]
    fn a_step_cuts_the_union_of_its_cuts() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let shape = Shape::rect(Vec2::new(x0, y0), Vec2::new(x1, y1));
            Arc::new(object(9, shape, fill()).coverage().unwrap().unwrap())
        };
        let cover = rect(0.0, 0.0, 40.0, 20.0);
        let cuts = vec![
            rect(5.0, 5.0, 15.0, 15.0),
            rect(10.0, 2.0, 20.0, 12.0),
            rect(30.0, -5.0, 45.0, 5.0),
            rect(31.0, 6.0, 35.0, 10.0),
        ];
        let all: Vec<Area> = cuts.iter().map(|c| Area::clone(c)).collect();
        let expected = cover.difference(&Area::union_all(&all).unwrap()).unwrap();
        let mut work = Work::new(TASK_UNITS);
        let sewn = cut_within(&cover, &cuts, &mut work).unwrap();
        assert_eq!(sewn, expected);
        // 165 mm² of the two crossing squares, 50 of the one on the edge, 16.
        assert!(
            close(sewn.area(), 800.0 - 165.0 - 50.0 - 16.0, 1e-6),
            "{}",
            sewn.area()
        );
        // In steps, the same area.
        let mut stepped = Area::clone(&cover);
        for range in [0..1, 1..3, 3..4] {
            stepped = cut_within(&stepped, &cuts[range], &mut work).unwrap();
        }
        assert!(close(stepped.area(), sewn.area(), 1e-6));
        assert_eq!(stepped.pieces.len(), sewn.pieces.len());
    }
}
