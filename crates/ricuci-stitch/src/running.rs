// SPDX-License-Identifier: AGPL-3.0-or-later

//! Running stitch (`spec/stitches/01-filza.md`, `spec/DIRETTIVE-MOTORE.md` §5).
//!
//! Skeleton of the P2 contract: slice A of `docs/plans/P2-motore-punti.md`
//! implements it.

use crate::{Path, RunningParams, StitchError, StitchPoint};

pub(crate) fn generate(
    _path: &Path,
    _params: &RunningParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    Ok(Vec::new())
}
