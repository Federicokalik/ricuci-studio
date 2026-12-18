// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/hus.ts and packages/core/src/writers/hus.ts (MIT, same
// author), in turn a port of pyembroidery HusReader.py and the HUS command conventions (MIT, see NOTICE).

//! HUS (Husqvarna Viking).
//!
//! Skeleton of the P3 contract: slice B2 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Reads a HUS file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Hus))
}

/// Writes a HUS file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Hus))
}
