// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/sew.ts
// (MIT, same author), in turn a port of pyembroidery SewReader.py (MIT, see
// NOTICE).

//! SEW (Janome), read only.

use crate::{
    Command, MachineDesign, ReadError, Record, Thread, binary::ByteReader, charts::sew::SEW_THREADS,
};

/// Reads the palette and the fixed-offset stitch stream.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    let mut r = ByteReader::new(data);
    let colors = r.u16le().ok_or(ReadError::Truncated)?;
    let mut design = MachineDesign::default();
    for _ in 0..colors {
        let Some(index) = r.u16le() else { break };
        design.threads.push(
            SEW_THREADS[usize::from(index) % SEW_THREADS.len()]
                .map_or_else(|| Thread::rgb(0), |t| t.to_thread()),
        );
    }
    r.seek(0x1d78);
    let (mut x, mut y) = (0.0, 0.0);
    while let (Some(a), Some(b)) = (r.u8(), r.u8()) {
        let (dx, dy, command) = if a != 0x80 {
            (a as i8, b as i8, Command::Stitch)
        } else {
            let (Some(c), Some(d)) = (r.u8(), r.u8()) else {
                break;
            };
            if b & 1 != 0 {
                design.records.push(Record::new(x, y, Command::ColorChange));
                continue;
            }
            match b {
                2 | 4 => (c as i8, d as i8, Command::Jump),
                16 => (c as i8, d as i8, Command::Stitch),
                _ => break,
            }
        };
        x += f64::from(dx);
        y -= f64::from(dy);
        design.records.push(Record::new(x, y, command));
    }
    Ok(design)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_commands_and_color_change() {
        let mut data = vec![0; 0x1d78];
        data[0..4].copy_from_slice(&[1, 0, 0, 0]);
        data.extend_from_slice(&[5, 0xfe, 0x80, 1, 0, 0, 0x80, 4, 0xfd, 2]);
        let design = read(&data).unwrap();
        assert_eq!(design.threads.len(), 1);
        assert_eq!(
            design.records,
            vec![
                Record::new(5.0, 2.0, Command::Stitch),
                Record::new(5.0, 2.0, Command::ColorChange),
                Record::new(2.0, 0.0, Command::Jump)
            ]
        );
    }
}
