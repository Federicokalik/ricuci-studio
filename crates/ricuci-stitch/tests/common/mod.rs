// SPDX-License-Identifier: AGPL-3.0-or-later

//! Helpers shared by the integration tests of the stitch engine (P2): the
//! sample reader, the metrics, the test inputs and the values measured on the
//! PE-DESIGN samples. Written by the coordinator: the expected values change
//! only with the coordinator's agreement.

// Each test binary uses a different subset of the helpers.
#![allow(dead_code)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod cases;
pub mod metrics;
pub mod pec;
pub mod samples;
