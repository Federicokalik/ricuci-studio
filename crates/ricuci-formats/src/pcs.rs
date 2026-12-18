// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/pcs.ts (MIT, same
// author), in turn a port of pyembroidery PcsReader.py (MIT, see NOTICE).

//! PCS (Pfaff), read only.
//!
//! Skeleton of the P3 contract: slice B3 ports the converter here.

use crate::{Format, MachineDesign, ReadError};

/// Reads a PCS file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Pcs))
}
