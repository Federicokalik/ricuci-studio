// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/exp.ts and
// packages/core/src/writers/exp.ts (MIT, same author), in turn a port of
// pyembroidery ExpReader.py and ExpWriter.py (MIT, see NOTICE).

//! EXP (Melco).

use crate::{Command, MachineDesign, ReadError, Record, WriteError, WriteOptions, Written};

/// Reads complete records; trailing incomplete records are ignored as in the oracle.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    let mut design = MachineDesign::default();
    let (mut x, mut y, mut pos) = (0.0, 0.0, 0);
    while pos + 2 <= data.len() {
        let (b0, b1) = (data[pos], data[pos + 1]);
        pos += 2;
        if b0 != 0x80 {
            x += f64::from(b0 as i8);
            y -= f64::from(b1 as i8);
            design.records.push(Record::new(x, y, Command::Stitch));
            continue;
        }
        if pos + 2 > data.len() {
            break;
        }
        let dx = f64::from(data[pos] as i8);
        let dy = -f64::from(data[pos + 1] as i8);
        pos += 2;
        match b1 {
            0x80 => design.records.push(Record::new(x, y, Command::Trim)),
            0x02 | 0x04 => {
                x += dx;
                y += dy;
                design.records.push(Record::new(
                    x,
                    y,
                    if b1 == 2 {
                        Command::Stitch
                    } else {
                        Command::Jump
                    },
                ));
            }
            0x01 => {
                design.records.push(Record::new(x, y, Command::ColorChange));
                if dx != 0.0 || dy != 0.0 {
                    x += dx;
                    y += dy;
                    design.records.push(Record::new(x, y, Command::Jump));
                }
            }
            _ => break,
        }
    }
    Ok(design)
}

/// Writes normalized records with signed-byte deltas.
pub(crate) fn write(
    design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    let normalized = crate::encoder::normalize(design, &crate::settings::EXP)?;
    let mut bytes = Vec::new();
    let (mut x, mut y) = (0.0, 0.0);
    for r in normalized.records {
        let dx = crate::binary::pyround(r.x - x);
        let dy = crate::binary::pyround(r.y - y);
        x += dx;
        y += dy;
        match r.command {
            Command::Stitch => bytes.extend_from_slice(&[dx as i32 as u8, (-dy) as i32 as u8]),
            Command::Jump => {
                bytes.extend_from_slice(&[0x80, 0x04, dx as i32 as u8, (-dy) as i32 as u8])
            }
            Command::Trim => bytes.extend_from_slice(&[0x80, 0x80, 0x07, 0]),
            Command::ColorChange | Command::Stop => bytes.extend_from_slice(&[0x80, 0x01, 0, 0]),
            Command::End => {}
        }
    }
    Ok(Written {
        bytes,
        warnings: normalized.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_and_incomplete_tail() {
        let d = read(&[1, 255, 0x80, 1, 2, 254, 0x80]).unwrap();
        assert_eq!(
            d.records,
            vec![
                Record::new(1.0, 1.0, Command::Stitch),
                Record::new(1.0, 1.0, Command::ColorChange),
                Record::new(3.0, 3.0, Command::Jump)
            ]
        );
    }
}
