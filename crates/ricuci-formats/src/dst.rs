// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/dst.ts and packages/core/src/writers/dst.ts (MIT, same
// author), in turn a port of pyembroidery DstReader.py and DstWriter.py (MIT, see NOTICE).

//! DST (Tajima).
//!
//! Skeleton of the P3 contract: slice B1 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Reads a DST file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Dst))
}

/// Writes a DST file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Dst))
}
