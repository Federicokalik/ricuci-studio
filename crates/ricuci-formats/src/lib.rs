// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machine embroidery formats for Ricuci Studio.
//!
//! Planned content (P3): one module per format with `read(&[u8])` and, where
//! supported, `write(&Design, &Options)`, plus a format registry.
//!
//! Rules (ADR 0004, ADR 0005):
//! - bytes in, values out: the caller reads and writes files;
//! - machine units are integers of 0.1 mm with y pointing down.
