// SPDX-License-Identifier: AGPL-3.0-or-later

//! Hit tests for the editor: which object or node is under the pointer
//! (ADR 0013). The app passes points in model millimetres and a tolerance in
//! millimetres (a few screen pixels at the current zoom).

use ricuci_geom::Vec2;

use crate::document::Document;
use crate::object::{
    BlockKind, Bounds, ContourRole, NodeKind, Object, ObjectBody, ObjectId, Shape, StitchSpec,
    TextStitch,
};
use crate::stitching::StitchCache;
use ricuci_geom::flatten;

/// Which part of a node is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodePart {
    /// The node itself.
    Node,
    /// Its handle towards the previous node.
    HandleIn,
    /// Its handle towards the next node.
    HandleOut,
}

/// A node of a shape found by [`Document::pick_node`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeHit {
    /// Extra contour index, or the main shape.
    pub contour: Option<usize>,
    /// Index of the node in the shape.
    pub index: usize,
    /// Node or handle.
    pub part: NodePart,
}

impl Document {
    /// The topmost object under `point` (the last in the sewing order):
    ///
    /// - a fill: inside the closed curve, or within `tolerance` of it;
    /// - a running stitch: within `tolerance` of the curve;
    /// - a satin column: within half the width plus `tolerance` of the curve;
    /// - a stitch block: within `tolerance` of a stitch or jump segment.
    ///
    /// Only the curves whose box (handles included, grown by `tolerance`)
    /// holds `point` are flattened: a pointer move costs little.
    ///
    /// A text is never found: its letters need the fonts, as in
    /// [`Self::pick_with`].
    #[must_use]
    pub fn pick(&self, point: Vec2, tolerance: f64) -> Option<ObjectId> {
        self.pick_in(point, tolerance, |_| false)
    }

    /// As [`Self::pick`], texts included, with the fonts and the outlines of
    /// `cache`:
    ///
    /// - a text in satin or fill: inside a letter, or within `tolerance` of
    ///   its outline;
    /// - a text in running stitch: within `tolerance` of an outline.
    #[must_use]
    pub fn pick_with(&self, cache: &StitchCache, point: Vec2, tolerance: f64) -> Option<ObjectId> {
        self.pick_in(point, tolerance, |object| {
            let ObjectBody::Text(text) = &object.body else {
                return false;
            };
            let inside = !matches!(text.stitch, TextStitch::Running(_));
            matches!(cache.peek_outline(object), Some(Ok(outline))
                if outline.hit(point, tolerance, inside))
        })
    }

    /// The topmost object under `point`; `text_hit` answers for the texts.
    fn pick_in(
        &self,
        point: Vec2,
        tolerance: f64,
        text_hit: impl Fn(&Object) -> bool,
    ) -> Option<ObjectId> {
        if !point.is_finite() || !tolerance.is_finite() || tolerance < 0.0 {
            return None;
        }
        self.objects
            .iter()
            .rev()
            .find(|object| {
                if matches!(object.body, ObjectBody::Text(_)) {
                    return text_hit(object);
                }
                let Some(bounds) = coarse_bounds(object) else {
                    return false;
                };
                let d = Vec2::new(tolerance, tolerance);
                if !(Bounds {
                    min: bounds.min - d,
                    max: bounds.max + d,
                })
                .contains(point)
                {
                    return false;
                }
                match &object.body {
                    ObjectBody::Shape {
                        shape,
                        stitch,
                        contours,
                        ..
                    } => {
                        if matches!(stitch, StitchSpec::Fill(_) | StitchSpec::Applique(_))
                            && !contours.is_empty()
                        {
                            let near = |shape: &Shape, margin: f64| {
                                shape_bounds(shape).is_some_and(|b| {
                                    let d = Vec2::new(margin, margin);
                                    Bounds {
                                        min: b.min - d,
                                        max: b.max + d,
                                    }
                                    .contains(point)
                                })
                            };
                            let hit = |shape: &Shape, margin: f64| {
                                near(shape, margin) && shape_hit(shape, point, margin, true)
                            };
                            let inside_add = hit(shape, tolerance)
                                || contours.iter().any(|c| {
                                    c.role == ContourRole::Add && hit(&c.shape, tolerance)
                                });
                            inside_add
                                && !contours
                                    .iter()
                                    .any(|c| c.role == ContourRole::Cut && hit(&c.shape, 0.0))
                        } else {
                            let radius = tolerance
                                + match stitch {
                                    StitchSpec::Satin(p) => p.width / 2.0,
                                    StitchSpec::Applique(p) => p.border_width / 2.0,
                                    _ => 0.0,
                                };
                            shape_hit(
                                shape,
                                point,
                                radius,
                                matches!(stitch, StitchSpec::Fill(_) | StitchSpec::Applique(_)),
                            )
                        }
                    }
                    ObjectBody::StitchBlock { points, .. } => points.windows(2).any(|w| {
                        matches!(w[1].kind, BlockKind::Stitch | BlockKind::Jump)
                            && segment_distance_squared(point, w[0].pos, w[1].pos)
                                <= tolerance * tolerance
                    }),
                    ObjectBody::Text(_) => false,
                }
            })
            .map(|o| o.id)
    }

    /// The objects whose bounding box is entirely inside `area`, in sewing
    /// order (rubber-band selection). No text, as in [`Self::pick`].
    #[must_use]
    pub fn pick_rect(&self, area: Bounds) -> Vec<ObjectId> {
        self.pick_rect_in(area, Object::bounds)
    }

    /// As [`Self::pick_rect`], texts included, with the outlines of `cache`.
    #[must_use]
    pub fn pick_rect_with(&self, cache: &StitchCache, area: Bounds) -> Vec<ObjectId> {
        self.pick_rect_in(area, |o| cache.peek_bounds(o))
    }

    fn pick_rect_in(
        &self,
        area: Bounds,
        bounds: impl Fn(&Object) -> Option<Bounds>,
    ) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|o| bounds(o).is_some_and(|b| area.contains_bounds(&b)))
            .map(|o| o.id)
            .collect()
    }

    /// The node (or, with `handles`, the handle of a Curve or Auto node) of
    /// the shape `id` within `tolerance` of `point`; the nearest wins, nodes
    /// before handles at the same distance. `None` for a stitch block.
    #[must_use]
    pub fn pick_node(
        &self,
        id: ObjectId,
        point: Vec2,
        tolerance: f64,
        handles: bool,
    ) -> Option<NodeHit> {
        if !point.is_finite() || !tolerance.is_finite() || tolerance < 0.0 {
            return None;
        }
        let ObjectBody::Shape {
            shape, contours, ..
        } = &self.object(id)?.body
        else {
            return None;
        };
        let mut best: Option<(f64, NodeHit)> = None;
        for (contour, shape) in std::iter::once((None, shape)).chain(
            contours
                .iter()
                .enumerate()
                .map(|(i, c)| (Some(i), &c.shape)),
        ) {
            for (index, node) in shape.nodes.iter().enumerate() {
                let mut candidates = vec![(node.pos, NodePart::Node)];
                if handles
                    && !matches!(node.kind, NodeKind::Corner)
                    && let Some((inn, out)) = shape.handles(index)
                {
                    candidates.extend([
                        (node.pos + inn, NodePart::HandleIn),
                        (node.pos + out, NodePart::HandleOut),
                    ]);
                }
                for (pos, part) in candidates {
                    let distance = (point - pos).length_squared();
                    if distance <= tolerance * tolerance
                        && best.as_ref().is_none_or(|(d, hit)| {
                            distance < *d
                                || (distance == *d
                                    && contour == hit.contour
                                    && matches!(part, NodePart::Node)
                                    && !matches!(hit.part, NodePart::Node))
                        })
                    {
                        best = Some((
                            distance,
                            NodeHit {
                                contour,
                                index,
                                part,
                            },
                        ));
                    }
                }
            }
        }
        best.map(|(_, hit)| hit)
    }
}

fn shape_hit(shape: &Shape, point: Vec2, tolerance: f64, fill: bool) -> bool {
    let Some(path) = shape.to_path() else {
        return false;
    };
    let Some(vertices) = flatten(&path, 0.05) else {
        return false;
    };
    if vertices
        .windows(2)
        .any(|w| segment_distance_squared(point, w[0].point, w[1].point) <= tolerance * tolerance)
    {
        return true;
    }
    if !fill {
        return false;
    }
    let mut inside = false;
    for w in vertices.windows(2) {
        let (a, b) = (w[0].point, w[1].point);
        if (a.y > point.y) != (b.y > point.y)
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
    }
    inside
}

pub(crate) fn segment_distance_squared(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let v = b - a;
    let length = v.length_squared();
    let t = if length == 0.0 {
        0.0
    } else {
        ((p - a).dot(v) / length).clamp(0.0, 1.0)
    };
    (p - (a + v * t)).length_squared()
}

/// Box of the nodes and handles of `shape`: the curve stays inside it.
fn shape_bounds(shape: &Shape) -> Option<Bounds> {
    let mut bounds = Bounds::point(shape.nodes.first()?.pos);
    for (i, node) in shape.nodes.iter().enumerate() {
        bounds = bounds.including(node.pos);
        if let Some((a, b)) = shape.handles(i) {
            bounds = bounds.including(node.pos + a).including(node.pos + b);
        }
    }
    Some(bounds)
}

fn coarse_bounds(object: &crate::object::Object) -> Option<Bounds> {
    match &object.body {
        ObjectBody::Shape {
            shape,
            stitch,
            contours,
            ..
        } => {
            let mut bounds = shape_bounds(shape)?;
            for contour in contours.iter().filter(|c| c.role == ContourRole::Add) {
                if let Some(b) = shape_bounds(&contour.shape) {
                    bounds = bounds.union(b);
                }
            }
            let width = match stitch {
                StitchSpec::Satin(p) => p.width / 2.0,
                StitchSpec::Applique(p) => p.border_width / 2.0,
                _ => 0.0,
            };
            let margin = Vec2::new(width, width);
            Some(Bounds {
                min: bounds.min - margin,
                max: bounds.max + margin,
            })
        }
        ObjectBody::StitchBlock { points, .. } => {
            let mut bounds = Bounds::point(points.first()?.pos);
            for point in points {
                bounds = bounds.including(point.pos);
            }
            Some(bounds)
        }
        // The outlines need the font: `Document::pick_with`.
        ObjectBody::Text(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distance_handles_degenerate_segments() {
        assert_eq!(
            segment_distance_squared(Vec2::new(3.0, 4.0), Vec2::ZERO, Vec2::ZERO),
            25.0
        );
    }
}
