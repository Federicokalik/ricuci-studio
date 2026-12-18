// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/exp.ts and packages/core/src/writers/exp.ts (MIT, same
// author), in turn a port of pyembroidery ExpReader.py and ExpWriter.py (MIT, see NOTICE).

//! EXP (Melco).
//!
//! Skeleton of the P3 contract: slice B1 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Reads a EXP file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Exp))
}

/// Writes a EXP file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Exp))
}
