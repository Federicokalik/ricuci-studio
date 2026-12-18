// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/pes.ts and packages/core/src/writers/pes.ts (MIT, same
// author), in turn a port of pyembroidery PesReader.py and PesWriter.py (MIT, see NOTICE).

//! PES (Brother), up to v10; v11 threads come from `pes_v11`.
//!
//! Skeleton of the P3 contract: slice B1 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Whether `data` starts with the PES signature.
pub(crate) fn sniff(_data: &[u8]) -> bool {
    false
}

/// Reads a PES file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Pes))
}

/// Writes a PES file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Pes))
}
