// SPDX-License-Identifier: AGPL-3.0-or-later

//! Icons (ADR 0015, point 3): the paths of the mockup, drawn with `epaint`.
//!
//! [`data`] holds the paths as the mockup has them. The P5 slice S writes the
//! path parser and the painter here, and draws the icons the mockup lacks in
//! the same style.

pub mod data;
