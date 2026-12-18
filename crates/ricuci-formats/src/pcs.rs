// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/pcs.ts
// (MIT, same author), in turn a port of pyembroidery PcsReader.py (MIT, see
// NOTICE).

//! PCS (Pfaff), read only.

use crate::binary::ByteReader;
use crate::{Command, Hoop, MachineDesign, ReadError, Record, Thread};

fn signed24(value: u32) -> i32 {
    if value > 0x7f_ffff {
        value as i32 - 0x100_0000
    } else {
        value as i32
    }
}

/// Reads absolute PCS coordinates, preserving their fractional precision.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    let mut r = ByteReader::new(data);
    r.u8().ok_or(ReadError::Truncated)?;
    let hoop = r.u8().ok_or(ReadError::Truncated)?;
    let colors = r.u16le().ok_or(ReadError::Truncated)?;
    let mut design = MachineDesign::default();
    for _ in 0..colors {
        let rgb = r.u24be().ok_or(ReadError::Truncated)?;
        r.u8().ok_or(ReadError::Truncated)?;
        design.threads.push(Thread::rgb(rgb));
    }
    r.u16le().ok_or(ReadError::Truncated)?;
    if hoop == 2 {
        design.hoop = Some(Hoop {
            width: 800,
            height: 800,
            name: Some("80x80".into()),
        });
    }
    let (mut x, mut y) = (0.0, 0.0);
    while !r.eof() {
        // A partial record cannot supply the coordinates JavaScript assumes.
        r.u8().ok_or(ReadError::Truncated)?;
        let px = f64::from(signed24(r.u24le().ok_or(ReadError::Truncated)?)) * (5.0 / 3.0);
        r.u8().ok_or(ReadError::Truncated)?;
        let py = -f64::from(signed24(r.u24le().ok_or(ReadError::Truncated)?)) * (5.0 / 3.0);
        let ctrl = r.u8().ok_or(ReadError::Truncated)?;
        let command = if ctrl == 0 {
            x = px;
            y = py;
            Command::Stitch
        } else if ctrl & 1 != 0 {
            Command::ColorChange
        } else if ctrl & 4 != 0 {
            x = px;
            y = py;
            Command::Jump
        } else {
            break;
        };
        design.records.push(Record::new(x, y, command));
    }
    Ok(design)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_absolute_positions_and_hoop() {
        let data = [
            1, 2, 1, 0, 0x12, 0x34, 0x56, 0, 1, 0, 0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0,
        ];
        let design = read(&data).unwrap();
        assert_eq!(design.threads[0].rgb, 0x123456);
        assert_eq!(design.hoop.as_ref().map(|h| h.width), Some(800));
        assert_eq!(
            design.records,
            vec![Record::new(5.0 / 3.0, 5.0 / 3.0, Command::Stitch)]
        );
    }

    #[test]
    fn partial_record_is_truncated() {
        assert_eq!(read(&[1, 2, 0, 0, 0, 0, 1]), Err(ReadError::Truncated));
    }
}
