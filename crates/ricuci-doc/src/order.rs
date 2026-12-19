// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sewing order with the fewest colour changes (ADR 0017, point 7).
//!
//! # Contract
//!
//! - [`optimal_order`] returns every id of the document once.
//! - Two objects whose covers (or, for running stitches and stitch blocks,
//!   bounding boxes) overlap keep their relative order: what is on top stays
//!   on top.
//! - Among the orders that respect that, one with the fewest colour changes,
//!   found greedily: start from the colour of the first object; at each step
//!   take every object of the current colour whose predecessors are placed,
//!   in their original order; then switch to the colour of the earliest
//!   object that can be placed. Deterministic; with no constraint it is the
//!   stable grouping by first use of the colour of the P5 Sequence.
//! - Two objects «have the same colour» when both have a thread and the
//!   threads are equal, as in the export (ADR 0013, point 9).

use crate::document::Document;
use crate::object::ObjectId;

/// The order of `doc` with the fewest colour changes (see the module
/// contract).
#[must_use]
pub fn optimal_order(doc: &Document) -> Vec<ObjectId> {
    // Slice K of the P6.
    doc.objects.iter().map(|o| o.id).collect()
}

/// Colour changes of the order `ids` in `doc`, as the export counts them.
#[must_use]
pub fn color_changes(doc: &Document, ids: &[ObjectId]) -> usize {
    let threads: Vec<_> = ids
        .iter()
        .filter_map(|id| doc.object(*id))
        .map(|o| o.thread.as_ref())
        .collect();
    threads
        .windows(2)
        .filter(|w| !matches!((w[0], w[1]), (Some(a), Some(b)) if a == b))
        .count()
}
