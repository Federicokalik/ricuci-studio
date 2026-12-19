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

use ricuci_geom::{Area, BooleanError, FillRule, Vec2, flatten, offset, ring_from_path, stroke};

use crate::document::Document;
use crate::object::{ContourRole, Object, ObjectBody, ObjectId, Shape, StitchSpec};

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
                stroke(&points, shape.closed, p.width / 2.0).map(Some)
            }
            StitchSpec::Fill(_) => {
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
                let cover = union_of(added)?;
                let holes = union_of(cut)?;
                if holes.is_empty() {
                    Ok(Some(cover))
                } else {
                    cover.difference(&holes).map(Some)
                }
            }
        }
    }
}

/// The union of the closed `shapes`, each on its own: the orientation of a
/// shape never turns it into a hole of another.
fn union_of<'a>(shapes: impl Iterator<Item = &'a Shape>) -> Result<Area, BooleanError> {
    let mut areas = Vec::new();
    for shape in shapes {
        let Some(path) = shape.to_path() else {
            continue;
        };
        if let Some(ring) = ring_from_path(&path, AREA_TOLERANCE_MM) {
            areas.push(Area::from_rings(&[ring], FillRule::NonZero)?);
        }
    }
    match areas.len() {
        0 => Ok(Area::empty()),
        1 => Ok(areas.pop().unwrap_or_default()),
        _ => Area::union_all(&areas),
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
        let mut cuts = Vec::new();
        for knockout in knockouts {
            let Some(above) = self.index_of(*knockout).filter(|&i| i > index) else {
                continue;
            };
            if let Some(area) = self.objects[above].coverage()? {
                let shrunk = offset(&area, -self.settings.overlap_mm, KNOCKOUT_MITER_LIMIT)?;
                if !shrunk.is_empty() {
                    cuts.push(shrunk);
                }
            }
        }
        if cuts.is_empty() {
            return Ok(Some(cover));
        }
        cover.difference(&Area::union_all(&cuts)?).map(Some)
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
}
