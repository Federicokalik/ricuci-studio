// SPDX-License-Identifier: AGPL-3.0-or-later

//! Blanket stitch along a path (ADR 0020, point 3). P7 slice S.

use crate::{BlanketParams, Path, StitchError, StitchPoint};

pub(crate) fn generate(
    path: &Path,
    params: &BlanketParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    let _ = (path, params);
    Err(StitchError::NotImplemented)
}
