// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/pec.ts and packages/core/src/writers/pec.ts (MIT, same
// author), in turn a port of pyembroidery PecReader.py and PecWriter.py (MIT, see NOTICE).

//! PEC (Brother).
//!
//! Skeleton of the P3 contract: slice B1 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Whether `data` starts with the PEC signature.
pub(crate) fn sniff(_data: &[u8]) -> bool {
    false
}

/// Reads a PEC file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Pec))
}

/// Writes a PEC file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Pec))
}
