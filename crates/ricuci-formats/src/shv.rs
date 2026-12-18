// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/shv.ts
// (MIT, same author), in turn a port of pyembroidery ShvReader.py (MIT, see
// NOTICE).

//! SHV (Husqvarna Viking), read only.

use crate::{
    Command, MachineDesign, ReadError, Record, Thread, binary::ByteReader, charts::shv::SHV_THREADS,
};

/// Reads the palette, color budgets, and stitch stream.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if data.len() < 0x59 {
        return Err(ReadError::Truncated);
    }
    let mut r = ByteReader::new(data);
    r.skip(0x56);
    let name = r.u8().ok_or(ReadError::Truncated)?;
    r.skip(usize::from(name));
    let width = r.u8().ok_or(ReadError::Truncated)?;
    let height = r.u8().ok_or(ReadError::Truncated)?;
    r.skip(4 + usize::from(height).div_ceil(2) * usize::from(width));
    let colors = r.u8().ok_or(ReadError::Truncated)?;
    if colors == 0 {
        return Err(ReadError::Corrupt {
            what: "SHV color table",
        });
    }
    r.skip(18);
    let mut design = MachineDesign::default();
    let mut budgets = Vec::new();
    for _ in 0..colors {
        let count = r.u32be().ok_or(ReadError::Truncated)?;
        let color = r.u8().ok_or(ReadError::Truncated)?;
        if r.remaining() < 9 {
            return Err(ReadError::Truncated);
        }
        r.skip(9);
        budgets.push(count);
        design.threads.push(
            SHV_THREADS[usize::from(color) % SHV_THREADS.len()]
                .map_or_else(|| Thread::rgb(0), |t| t.to_thread()),
        );
    }
    r.seek(r.pos() - 2);
    let (mut x, mut y) = (0.0, 0.0);
    let (mut in_jump, mut since, mut color) = (false, 0u32, 0usize);
    while let (Some(a), Some(b)) = (r.u8(), r.u8()) {
        let command = if in_jump {
            Command::Jump
        } else {
            Command::Stitch
        };
        if since >= budgets.get(color).copied().unwrap_or(u32::MAX) {
            design.records.push(Record::new(x, y, Command::ColorChange));
            since = 0;
            color += 1;
        }
        if a == 0x80 {
            since = since.saturating_add(1);
            match b {
                3 => continue,
                2 => {
                    in_jump = false;
                    continue;
                }
                1 => {
                    since = since.saturating_add(2);
                    // Missing wide deltas are invalid instead of propagating JS sentinel values.
                    let dx = r.i16be().ok_or(ReadError::Truncated)?;
                    let dy = r.i16be().ok_or(ReadError::Truncated)?;
                    in_jump = true;
                    x += f64::from(dx);
                    y += f64::from(dy);
                    design.records.push(Record::new(x, y, Command::Jump));
                    continue;
                }
                _ => (),
            }
        }
        since = since.saturating_add(1);
        x += f64::from(a as i8);
        y += f64::from(b as i8);
        design.records.push(Record::new(x, y, command));
    }
    Ok(design)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_or_empty_color_table() {
        assert_eq!(read(&[]), Err(ReadError::Truncated));
        assert!(matches!(read(&[0; 0x80]), Err(ReadError::Corrupt { .. })));
    }
}
