// SPDX-License-Identifier: AGPL-3.0-or-later

//! Satin column along a path (`spec/stitches/02-satin.md`,
//! `spec/DIRETTIVE-MOTORE.md` §6).
//!
//! Skeleton of the P2 contract: slice C of `docs/plans/P2-motore-punti.md`
//! implements it.

use crate::{Path, SatinParams, StitchError, StitchPoint};

pub(crate) fn generate(
    _path: &Path,
    _params: &SatinParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    Ok(Vec::new())
}
