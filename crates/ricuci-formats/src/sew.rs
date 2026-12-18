// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/sew.ts (MIT, same
// author), in turn a port of pyembroidery SewReader.py (MIT, see NOTICE).

//! SEW (Janome), read only.
//!
//! Skeleton of the P3 contract: slice B2 ports the converter here.

use crate::{Format, MachineDesign, ReadError};

/// Reads a SEW file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Sew))
}
