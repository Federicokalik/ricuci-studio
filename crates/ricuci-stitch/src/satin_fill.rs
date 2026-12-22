// SPDX-License-Identifier: AGPL-3.0-or-later

//! Satin of a region with a direction per zone (ADR 0019, point 8). P7 slice S.

use crate::{Region, SatinFillParams, StitchError, StitchPoint};

pub(crate) fn generate(
    region: &Region,
    params: &SatinFillParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    let _ = (region, params);
    Err(StitchError::NotImplemented)
}
