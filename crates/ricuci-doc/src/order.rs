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
    let n = doc.objects.len();
    let bounds: Vec<_> = doc.objects.iter().map(|o| o.bounds()).collect();
    let covers: Vec<_> = doc.objects.iter().map(|o| o.coverage()).collect();
    let mut predecessors = vec![Vec::new(); n];
    for upper in 0..n {
        for lower in 0..upper {
            if !boxes_overlap(bounds[lower], bounds[upper]) {
                continue;
            }
            let overlap = match (&covers[lower], &covers[upper]) {
                (Ok(Some(a)), Ok(Some(b))) => a.intersection(b).is_ok_and(|area| area.area() > 0.0),
                (Ok(_), Ok(_)) => true,
                _ => false,
            };
            if overlap {
                predecessors[upper].push(lower);
            }
        }
    }
    let mut placed = vec![false; n];
    let mut result = Vec::with_capacity(n);
    let mut current = 0;
    while result.len() < n {
        let available =
            |i: usize, placed: &[bool]| !placed[i] && predecessors[i].iter().all(|&p| placed[p]);
        let same = (0..n).find(|&i| available(i, &placed) && matches!((&doc.objects[current].thread, &doc.objects[i].thread), (Some(a), Some(b)) if a == b));
        let next = same.or_else(|| (0..n).find(|&i| available(i, &placed)));
        let Some(i) = next else {
            break;
        };
        placed[i] = true;
        result.push(doc.objects[i].id);
        current = i;
    }
    result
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

pub(crate) fn boxes_overlap(
    a: Option<crate::object::Bounds>,
    b: Option<crate::object::Bounds>,
) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::Thread;
    use crate::object::{Object, ObjectBody, Shape, StitchSpec};
    use ricuci_geom::Vec2;
    use ricuci_stitch::FillParams;

    fn rect(id: u64, x: f64, color: u32) -> Object {
        Object {
            id: ObjectId(id),
            name: String::new(),
            thread: Some(Thread::rgb(color)),
            body: ObjectBody::shape(
                Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
                StitchSpec::Fill(FillParams::default()),
            ),
        }
    }
    #[test]
    fn groups_colors_but_preserves_overlapping_order() {
        let mut doc = Document::new();
        doc.objects = vec![rect(0, 0.0, 1), rect(1, 20.0, 2), rect(2, 40.0, 1)];
        assert_eq!(
            optimal_order(&doc),
            vec![ObjectId(0), ObjectId(2), ObjectId(1)]
        );
        doc.objects[2] = rect(2, 25.0, 1);
        assert_eq!(
            optimal_order(&doc),
            vec![ObjectId(0), ObjectId(1), ObjectId(2)]
        );
    }
}
