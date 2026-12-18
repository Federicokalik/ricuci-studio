// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/vp3.ts and packages/core/src/writers/vp3.ts (MIT, same
// author), in turn a port of pyembroidery Vp3Reader.py and Vp3Writer.py (MIT, see NOTICE).

//! VP3 (Pfaff).
//!
//! Skeleton of the P3 contract: slice B2 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Whether `data` starts with the VP3 signature.
pub(crate) fn sniff(_data: &[u8]) -> bool {
    false
}

/// Reads a VP3 file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Vp3))
}

/// Writes a VP3 file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Vp3))
}
