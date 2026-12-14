// SPDX-License-Identifier: AGPL-3.0-or-later

//! Row fill of a region (`spec/stitches/03-riempimento.md`,
//! `spec/DIRETTIVE-MOTORE.md` §7).
//!
//! Skeleton of the P2 contract: slice B of `docs/plans/P2-motore-punti.md`
//! implements it.

use crate::{FillParams, Region, StitchError, StitchPoint};

pub(crate) fn generate(
    _region: &Region,
    _params: &FillParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    Ok(Vec::new())
}
