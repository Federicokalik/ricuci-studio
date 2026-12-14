// SPDX-License-Identifier: AGPL-3.0-or-later

//! Geometry for Ricuci Studio.
//!
//! Planned content (P2): `Vec2`, polylines, Bézier curves, flattening, offsets
//! and intersections; boolean operations come in P6.
//!
//! Rules (ADR 0004, ADR 0006):
//! - only `std`, no external dependencies;
//! - model units are millimetres as `f64`, with y pointing up;
//! - no I/O, no clock, no global state: pure functions only.
