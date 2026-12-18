// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/zhs.ts and packages/core/src/writers/zhs.ts (MIT, same
// author), in turn a port of pyembroidery ZhsReader.py (reader only) (MIT, see NOTICE).

//! ZHS (Zeng Hsing); the writer is original work of the converter.
//!
//! Skeleton of the P3 contract: slice B3 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Whether `data` starts with the ZHS signature.
pub(crate) fn sniff(_data: &[u8]) -> bool {
    false
}

/// Reads a ZHS file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Zhs))
}

/// Writes a ZHS file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Zhs))
}
