// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/hus.ts and
// packages/core/src/writers/hus.ts (MIT, same author), in turn a port of
// pyembroidery HusReader.py and the HUS command conventions (MIT, see NOTICE).

//! HUS (Husqvarna Viking).
use crate::{
    Command, MachineDesign, ReadError, Record, Thread, WriteError, WriteOptions, Written,
    binary::{ByteReader, ByteWriter},
    charts::hus::HUS_THREADS,
    color, embcompress, hus_vip_body,
};

/// Reads the HUS header and its three compressed streams.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if data.len() < 0x2a {
        return Err(ReadError::Truncated);
    }
    let mut r = ByteReader::new(data);
    r.skip(4);
    let count = r.i32le().ok_or(ReadError::Truncated)?;
    let colors = r.i32le().ok_or(ReadError::Truncated)?;
    r.skip(8);
    let a = r.i32le().ok_or(ReadError::Truncated)?;
    let b = r.i32le().ok_or(ReadError::Truncated)?;
    let c = r.i32le().ok_or(ReadError::Truncated)?;
    if count < 0 || colors < 0 || a < 0x2a || b < a || c < b || c as usize > data.len() {
        return Err(ReadError::Corrupt {
            what: "HUS header offsets",
        });
    }
    r.skip(10);
    if count as usize > crate::MAX_RECORDS {
        return Err(ReadError::TooLarge);
    }
    if colors as usize > r.remaining() / 2 || colors > 65_535 {
        return Err(ReadError::Corrupt {
            what: "HUS colour count",
        });
    }
    let mut design = MachineDesign::default();
    for _ in 0..colors {
        let index = r.u16le().ok_or(ReadError::Truncated)?;
        design.threads.push(
            HUS_THREADS[usize::from(index) % HUS_THREADS.len()]
                .map_or_else(|| Thread::rgb(0), |t| t.to_thread()),
        );
    }
    let (a, b, c) = (a as usize, b as usize, c as usize);
    let commands = embcompress::expand(&data[a..b], Some(count as usize))?;
    let xs = embcompress::expand(&data[b..c], Some(count as usize))?;
    let ys = embcompress::expand(&data[c..], Some(count as usize))?;
    let (mut x, mut y) = (0.0, 0.0);
    for ((cmd, dx), dy) in commands.iter().zip(xs.iter()).zip(ys.iter()) {
        let dx = f64::from(*dx as i8);
        let dy = -f64::from(*dy as i8);
        match cmd {
            0x80 | 0x81 | 0x84 => {
                x += dx;
                y += dy;
                let command = match cmd {
                    0x80 => Command::Stitch,
                    0x81 => Command::Jump,
                    _ => Command::ColorChange,
                };
                design.records.push(Record::new(x, y, command));
            }
            0x88 => {
                if dx != 0.0 || dy != 0.0 {
                    x += dx;
                    y += dy;
                    design.records.push(Record::new(x, y, Command::Jump));
                }
                design.records.push(Record::new(x, y, Command::Trim));
            }
            _ => break,
        }
    }
    Ok(design)
}

/// Writes a HUS file.
pub(crate) fn write(
    design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    let body = hus_vip_body::build(design)?;
    let a = 0x2a + 2 * body.threads.len();
    let b = a + body.commands.len();
    let c = b + body.xs.len();
    let mut w = ByteWriter::new();
    w.u32le(0x00c8af5b);
    w.u32le(body.count as i64);
    w.u32le(body.threads.len() as i64);
    for v in body.extents {
        w.u16le(v);
    }
    w.u32le(a as i64);
    w.u32le(b as i64);
    w.u32le(c as i64);
    w.fill(0, 8);
    w.u16le(0);
    for t in &body.threads {
        w.u16le(color::find_nearest_color_index(t.rgb, &HUS_THREADS).unwrap_or(0) as i64);
    }
    w.bytes(&body.commands);
    w.bytes(&body.xs);
    w.bytes(&body.ys);
    Ok(Written {
        bytes: w.into_bytes(),
        warnings: body.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_trim() {
        let design = MachineDesign {
            records: vec![
                Record::new(10.0, 20.0, Command::Stitch),
                Record::new(10.0, 20.0, Command::Trim),
            ],
            ..MachineDesign::default()
        };
        let bytes = write(&design, &WriteOptions::default()).unwrap().bytes;
        assert!(
            read(&bytes)
                .unwrap()
                .records
                .iter()
                .any(|r| r.command == Command::Trim)
        );
    }
}
