// SPDX-License-Identifier: AGPL-3.0-or-later

//! PES v11 (`#PES0110`) header: design texts and thread palette, and the
//! match between palette threads and PEC colour blocks.
//! Source: `spec/formats/pes-v11-objects.md` §1–2 and
//! `spec/formats/pes-objects-primitives.md` §1 (clean room, ADR 0002); the
//! converter v0.4.0 has no v11 branch (ADR 0005).
//!
//! Skeleton of the P3 contract: slice V (coordinator) implements it; the PES
//! reader (slice B1) calls it for `#PES0110` files:
//! 1. `header(data)`; on error the reader behaves like the converter;
//! 2. `info` goes into `MachineDesign::info`;
//! 3. `assign(&header, pec_colour_bytes)`: when `Some`, those threads replace
//!    the PEC chart threads, before the duplicate-colour rule.

use crate::{DesignInfo, ReadError, Thread};

/// One thread of the v11 palette, with its kind (spec §2: 10 Brother chart,
/// 1 and 0 other brands, 2 appliqué pseudo-thread).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaletteThread {
    /// The thread as the design shows it.
    pub thread: Thread,
    /// Kind field of the record.
    pub kind: u32,
}

/// What the v11 header holds before the objects.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct V11Header {
    /// Name, category, author, keywords and comments.
    pub info: DesignInfo,
    /// Thread palette; empty when the file has none or when pattern tables
    /// come first (not specified yet).
    pub palette: Vec<PaletteThread>,
}

/// Reads the header of a `#PES0110` file.
pub(crate) fn header(_data: &[u8]) -> Result<V11Header, ReadError> {
    Ok(V11Header::default())
}

/// One thread per PEC colour byte of `pec_slots`, by the rule of spec §2;
/// `None` when the palette is empty.
pub(crate) fn assign(_header: &V11Header, _pec_slots: &[u8]) -> Option<Vec<Thread>> {
    None
}
