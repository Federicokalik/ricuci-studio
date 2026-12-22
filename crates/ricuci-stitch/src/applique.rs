// SPDX-License-Identifier: AGPL-3.0-or-later

//! Appliqué passes with stops (ADR 0020, point 3). P7 slice S.

use crate::{AppliqueParams, Region, StitchError, StitchPoint};

pub(crate) fn generate(
    region: &Region,
    params: &AppliqueParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    let _ = (region, params);
    Err(StitchError::NotImplemented)
}
