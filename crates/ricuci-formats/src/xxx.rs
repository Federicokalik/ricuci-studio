// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/xxx.ts and packages/core/src/writers/xxx.ts (MIT, same
// author), in turn a port of pyembroidery XxxReader.py and XxxWriter.py (MIT, see NOTICE).

//! XXX (Singer).
//!
//! Skeleton of the P3 contract: slice B3 ports the converter here.

use crate::{Format, MachineDesign, ReadError, WriteError, WriteOptions, Written};

/// Reads a XXX file.
pub(crate) fn read(_data: &[u8]) -> Result<MachineDesign, ReadError> {
    Err(ReadError::NotReadable(Format::Xxx))
}

/// Writes a XXX file.
pub(crate) fn write(
    _design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    Err(WriteError::NotWritable(Format::Xxx))
}
