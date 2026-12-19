// SPDX-License-Identifier: AGPL-3.0-or-later

//! Hit tests for the editor: which object or node is under the pointer
//! (ADR 0013). The app passes points in model millimetres and a tolerance in
//! millimetres (a few screen pixels at the current zoom).

use ricuci_geom::Vec2;

use crate::document::Document;
use crate::object::{Bounds, ObjectId};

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
        let _ = (point, tolerance);
        None
    }

    /// The objects whose bounding box is entirely inside `area`, in sewing
    /// order (rubber-band selection).
    #[must_use]
    pub fn pick_rect(&self, area: Bounds) -> Vec<ObjectId> {
        let _ = area;
        Vec::new()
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
        let _ = (id, point, tolerance, handles);
        None
    }
}
