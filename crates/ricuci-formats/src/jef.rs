// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/jef.ts and packages/core/src/writers/jef.ts (MIT, same
// author), in turn a port of pyembroidery JefReader.py and JefWriter.py (MIT, see NOTICE).

//! JEF (Janome).
//!
//! Skeleton of the P3 contract: slice B3 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Reads a JEF file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Jef))
}

/// Writes a JEF file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Jef))
}
