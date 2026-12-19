// SPDX-License-Identifier: AGPL-3.0-or-later

//! Hit tests for the editor: which object or node is under the pointer
//! (ADR 0013). The app passes points in model millimetres and a tolerance in
//! millimetres (a few screen pixels at the current zoom).

use ricuci_geom::Vec2;

use crate::document::Document;
use crate::object::{BlockKind, Bounds, NodeKind, ObjectBody, ObjectId, StitchSpec};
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
    #[must_use]
    pub fn pick(&self, point: Vec2, tolerance: f64) -> Option<ObjectId> {
        if !point.is_finite() || !tolerance.is_finite() || tolerance < 0.0 {
            return None;
        }
        self.objects
            .iter()
            .rev()
            .find(|object| {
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
                    ObjectBody::Shape { shape, stitch, .. } => {
                        let Some(path) = shape.to_path() else {
                            return false;
                        };
                        let Some(vertices) = flatten(&path, 0.05) else {
                            return false;
                        };
                        let radius = tolerance
                            + match stitch {
                                StitchSpec::Satin(p) => p.width / 2.0,
                                _ => 0.0,
                            };
                        let near = vertices.windows(2).any(|w| {
                            segment_distance_squared(point, w[0].point, w[1].point)
                                <= radius * radius
                        });
                        if near {
                            return true;
                        }
                        if !matches!(stitch, StitchSpec::Fill(_)) {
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
                    ObjectBody::StitchBlock { points, .. } => points.windows(2).any(|w| {
                        matches!(w[1].kind, BlockKind::Stitch | BlockKind::Jump)
                            && segment_distance_squared(point, w[0].pos, w[1].pos)
                                <= tolerance * tolerance
                    }),
                }
            })
            .map(|o| o.id)
    }

    /// The objects whose bounding box is entirely inside `area`, in sewing
    /// order (rubber-band selection).
    #[must_use]
    pub fn pick_rect(&self, area: Bounds) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|o| o.bounds().is_some_and(|b| area.contains_bounds(&b)))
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
        let ObjectBody::Shape { shape, .. } = &self.object(id)?.body else {
            return None;
        };
        let mut best: Option<(f64, NodeHit)> = None;
        for (index, node) in shape.nodes.iter().enumerate() {
            let distance = (point - node.pos).length_squared();
            if distance <= tolerance * tolerance && best.as_ref().is_none_or(|(d, _)| distance < *d)
            {
                best = Some((
                    distance,
                    NodeHit {
                        index,
                        part: NodePart::Node,
                    },
                ));
            }
        }
        if handles {
            for (index, node) in shape.nodes.iter().enumerate() {
                if matches!(node.kind, NodeKind::Corner) {
                    continue;
                }
                if let Some((inn, out)) = shape.handles(index) {
                    for (offset, part) in [(inn, NodePart::HandleIn), (out, NodePart::HandleOut)] {
                        let distance = (point - (node.pos + offset)).length_squared();
                        if distance <= tolerance * tolerance
                            && best.as_ref().is_none_or(|(d, _)| distance < *d)
                        {
                            best = Some((distance, NodeHit { index, part }));
                        }
                    }
                }
            }
        }
        best.map(|(_, hit)| hit)
    }
}

fn segment_distance_squared(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let v = b - a;
    let length = v.length_squared();
    let t = if length == 0.0 {
        0.0
    } else {
        ((p - a).dot(v) / length).clamp(0.0, 1.0)
    };
    (p - (a + v * t)).length_squared()
}

fn coarse_bounds(object: &crate::object::Object) -> Option<Bounds> {
    match &object.body {
        ObjectBody::Shape { shape, stitch, .. } => {
            let first = shape.nodes.first()?;
            let mut bounds = Bounds::point(first.pos);
            for (i, node) in shape.nodes.iter().enumerate() {
                bounds = bounds.including(node.pos);
                if let Some((a, b)) = shape.handles(i) {
                    bounds = bounds.including(node.pos + a).including(node.pos + b);
                }
            }
            let width = match stitch {
                StitchSpec::Satin(p) => p.width / 2.0,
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
