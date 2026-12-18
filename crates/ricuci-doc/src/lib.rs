// SPDX-License-Identifier: AGPL-3.0-or-later

//! Document model for Ricuci Studio.
//!
//! Content:
//! - [`machine`] (P3): the machine design that `ricuci-formats` reads and
//!   writes (ADR 0011).
//!
//! Planned content (P5): objects (vector geometry plus parameters), threads,
//! hoop, undoable commands and the per-object stitch cache.
//!
//! Rules (ADR 0004, ADR 0006):
//! - the object is the source of truth; stitches are derived;
//! - no UI dependency and no platform I/O;
//! - the shared contract types live here and change only with the coordinator.

pub mod machine;

pub use machine::{Command, DesignInfo, Extents, Hoop, MachineDesign, Record, Thread};
