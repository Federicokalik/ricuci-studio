// SPDX-License-Identifier: AGPL-3.0-or-later

//! The work budget of boolean operations (P6 security review, second round).
//!
//! # Contract
//!
//! - One [`Work`] can pass through many operations: each phase of each
//!   operation charges its units to it, and the caller reads what is
//!   [`spent`](Work::spent) and what is [`left`](Work::left).
//! - **Deterministic**: the units charged depend only on the input geometry,
//!   never on time, memory addresses or the platform. Counts are `u64`, and
//!   the memory charges below are fixed numbers, not `size_of` (a `usize` is
//!   4 bytes on `wasm32` and 8 on a desktop).
//! - **Work and memory**: the units count the work (nodes and items visited,
//!   crossings, winding and tracing steps) and also the memory, in proportion
//!   to its size: input segments, hot pixels, fragments and the vertices of
//!   the result rings. Memory is charged before it is allocated, and so are
//!   the sorts of the plane graph: when the budget runs out, the large
//!   structures of the next phase are not built yet.
//! - **Peak**: with the work of the same phase, the charges keep the memory
//!   of an operation under about 1.6 bytes per unit spent on the worst
//!   inputs measured (crossing bars, random long edges, dense polygons), so
//!   under about 160 MB, well within the 300 MB of the review, when
//!   [`Work::DEFAULT_UNITS`] are spent. Work alone allowed 2.5 bytes per
//!   unit. `tests/boolean.rs` measures the peaks with a counting allocator.
//! - **Past the budget** an operation stops with
//!   [`BooleanError::TooComplex`], and the budget stays spent: `left` is 0.
//!   [`Work::spent`] plus [`Work::left`] is always the initial budget.

use super::BooleanError;

/// Work units of one operation: about half a second in a release build on
/// the worst inputs measured (`tests/boolean.rs`), 1 % of it for the shapes
/// of the editor.
const WORK_BUDGET: u64 = 100_000_000;

/// Units for one input segment of an operation, for the memory it keeps
/// alive until the operation ends: the copy of the vertex, the segment, its
/// box and its share of the hierarchy (about 100 bytes on a 64-bit target;
/// the sort of the segments charges the rest).
pub(super) const SEGMENT_MEMORY: u64 = 8;

/// Units for one hot pixel: its center, its box and its share of the
/// hierarchy (about 70 bytes; the crossing and the sorts charge the rest).
pub(super) const HOT_PIXEL_MEMORY: u64 = 8;

/// Units for one fragment of the snap rounding: the fragment, the edge and
/// the two half-edges of the plane graph with their order, faces, boxes and
/// hierarchy (about 300 bytes). The largest charge: a crossing is cheap to
/// find and makes two fragments.
pub(super) const FRAGMENT_MEMORY: u64 = 64;

/// Units for one vertex of a result ring: the boundary edge, the index of
/// the outgoing edges, the ring on the grid and in millimetres (about
/// 150 bytes; the sort of the edges charges the rest).
pub(super) const RING_VERTEX_MEMORY: u64 = 16;

/// Work units of boolean operations; deterministic: the units charged depend
/// only on the input geometry, never on time or memory addresses.
///
/// One `Work` can pass through many operations, so that a caller gives them
/// a single budget (`Area::union_within`, `offset_within`, …). The functions
/// without `_within` use a new `Work` of [`Self::DEFAULT_UNITS`] each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    /// The initial budget.
    units: u64,
    /// The units still available.
    left: u64,
}

impl Work {
    /// The budget of one operation today (`WORK_BUDGET`).
    pub const DEFAULT_UNITS: u64 = WORK_BUDGET;

    /// A budget of `units`.
    #[must_use]
    pub const fn new(units: u64) -> Self {
        Self { units, left: units }
    }

    /// Units still available.
    #[must_use]
    pub const fn left(&self) -> u64 {
        self.left
    }

    /// Units spent so far.
    #[must_use]
    pub const fn spent(&self) -> u64 {
        self.units - self.left
    }

    /// Charge `units`; [`BooleanError::TooComplex`] when the budget runs out,
    /// and then nothing is left.
    pub(super) fn charge(&mut self, units: u64) -> Result<(), BooleanError> {
        if let Some(left) = self.left.checked_sub(units) {
            self.left = left;
            Ok(())
        } else {
            self.left = 0;
            Err(BooleanError::TooComplex)
        }
    }

    /// Charge `units` counted as a `usize`.
    pub(super) fn spend(&mut self, units: usize) -> Result<(), BooleanError> {
        self.charge(units_of(units))
    }

    /// Charge `cost` for each of `count` items.
    pub(crate) fn spend_each(&mut self, count: usize, cost: u64) -> Result<(), BooleanError> {
        self.charge(units_of(count).saturating_mul(cost))
    }

    /// Charge a sort, a tree or an index over `n` items: `n (1 + log₂ n)`.
    pub(super) fn spend_sort(&mut self, n: usize) -> Result<(), BooleanError> {
        let n = units_of(n);
        self.charge(n.saturating_mul(1 + u64::from(n.max(1).ilog2())))
    }
}

/// A count as units: lossless on every target (`usize` has at most 64 bits).
fn units_of(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_runs_out_and_stays_spent() {
        let mut work = Work::new(Work::DEFAULT_UNITS);
        assert!(work.spend(1).is_ok());
        assert_eq!(work.spent(), 1);
        assert_eq!(work.left(), Work::DEFAULT_UNITS - 1);
        assert_eq!(work.spend(usize::MAX), Err(BooleanError::TooComplex));
        assert_eq!(work.left(), 0);
        assert_eq!(work.spent(), Work::DEFAULT_UNITS);
        assert_eq!(work.spend(1), Err(BooleanError::TooComplex));
        // Nothing to charge still succeeds on an empty budget.
        assert_eq!(work.spend(0), Ok(()));
    }

    #[test]
    fn sorts_and_items_are_charged_in_u64() {
        let mut work = Work::new(u64::MAX);
        work.spend_sort(1024).unwrap();
        assert_eq!(work.spent(), 1024 * 11);
        work.spend_each(3, FRAGMENT_MEMORY).unwrap();
        assert_eq!(work.spent(), 1024 * 11 + 3 * FRAGMENT_MEMORY);
        assert!(Work::new(5).spend_each(usize::MAX, 2).is_err());
    }
}
