// SPDX-License-Identifier: AGPL-3.0-or-later

//! Quantisation of a whole object (`spec/DIRETTIVE-MOTORE.md` §4): model
//! points in mm become machine records through `StitchPoint::from_mm`, and
//! consecutive identical stitches are removed, except in the ties.
//!
//! Slice A of `docs/plans/P2-motore-punti.md` implements it.
