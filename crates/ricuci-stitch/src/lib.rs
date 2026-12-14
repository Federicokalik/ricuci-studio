// SPDX-License-Identifier: AGPL-3.0-or-later

//! Stitch engine for Ricuci Studio.
//!
//! Planned content (P2): running stitch, satin column, row fill, tie-ins,
//! travel and quantisation, as described in `spec/DIRETTIVE-MOTORE.md`.
//!
//! Rules (ADR 0004, ADR 0006):
//! - only `std` and `ricuci-geom`;
//! - deterministic output: same input, same stitches, bit for bit;
//! - quantisation to 0.1 mm with y pointing down happens here, once.
