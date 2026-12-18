// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/vip.ts and
// packages/core/src/writers/vip.ts (MIT, same author), in turn a port of
// pyembroidery the HUS/VIP command conventions (MIT, see NOTICE).

//! VIP (Pfaff).
use crate::{
    Command, MachineDesign, ReadError, Record, Thread, UnsupportedReason, WriteError, WriteOptions,
    Written,
    binary::{ByteReader, ByteWriter},
    charts::vip_table::VIP_COLOR_TABLE,
    embcompress, hus_vip_body,
};

/// Whether data starts with the VIP signature.
pub(crate) fn sniff(data: &[u8]) -> bool {
    data.len() >= 0x20 && data.starts_with(&[0x5d, 0xfc, 0x90, 0x01])
}

/// Reads a VIP file.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if !sniff(data) {
        return Err(ReadError::BadSignature);
    }
    let mut r = ByteReader::new(data);
    r.skip(4);
    let count = r.i32le().ok_or(ReadError::Truncated)?;
    let colors = r.i32le().ok_or(ReadError::Truncated)?;
    r.skip(8);
    let a = r.i32le().ok_or(ReadError::Truncated)?;
    let b = r.i32le().ok_or(ReadError::Truncated)?;
    let c = r.i32le().ok_or(ReadError::Truncated)?;
    if count < 0 || a < 0x20 || b < a || c < b || c as usize > data.len() {
        return Err(ReadError::Corrupt {
            what: "VIP header offsets",
        });
    }
    if count as usize > crate::MAX_RECORDS {
        return Err(ReadError::TooLarge);
    }
    let (a, b, c) = (a as usize, b as usize, c as usize);
    let commands = embcompress::expand(&data[a..b], Some(count as usize))?;
    let xs = embcompress::expand(&data[b..c], Some(count as usize))?;
    let ys = embcompress::expand(&data[c..], Some(count as usize))?;
    let mut design = MachineDesign::default();
    if colors > 0 {
        let n = colors as usize;
        if n <= VIP_COLOR_TABLE.len() / 4 && data.len() >= 0x2e + 4 * n {
            let mut decoded = Vec::new();
            let mut prev = 0;
            for i in 0..4 * n {
                let input = data[0x2e + i];
                decoded.push(input ^ VIP_COLOR_TABLE[i] ^ prev);
                prev = input;
            }
            for rgb in decoded.as_chunks::<4>().0 {
                design.threads.push(Thread::rgb(
                    (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2]),
                ));
            }
        }
    }
    let (mut x, mut y) = (0.0, 0.0);
    for (i, cmd) in commands.iter().take(count as usize).enumerate() {
        let command = match cmd {
            0x80 => Command::Stitch,
            0x81 => Command::Jump,
            0x84 => Command::ColorChange,
            0x88 => Command::Trim,
            0x90 => break,
            _ => {
                return Err(ReadError::Corrupt {
                    what: "VIP command",
                });
            }
        };
        x += f64::from(xs.get(i).copied().unwrap_or(0) as i8);
        y -= f64::from(ys.get(i).copied().unwrap_or(0) as i8);
        design.records.push(Record::new(x, y, command));
    }
    Ok(design)
}

/// Writes a VIP file.
pub(crate) fn write(
    design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    let body = hus_vip_body::build(design)?;
    let threads = if body.threads.is_empty() {
        vec![Thread::rgb(0x348d1a)]
    } else {
        body.threads
    };
    let n = threads.len();
    if n > VIP_COLOR_TABLE.len() / 4 {
        return Err(WriteError::Unsupported(UnsupportedReason::MultiColor));
    }
    let a = 0x34 + 8 * n;
    let b = a + body.commands.len();
    let c = b + body.xs.len();
    let mut w = ByteWriter::new();
    w.u32le(0x0190fc5d);
    w.u32le(body.count as i64);
    w.u32le(n as i64);
    for v in body.extents {
        w.u16le(v);
    }
    w.u32le(a as i64);
    w.u32le(b as i64);
    w.u32le(c as i64);
    w.fill(0, 8);
    w.u16le(0);
    w.u32le((0x2e + 8 * n) as i64);
    let mut prev = 0;
    for i in 0..4 * n {
        let rgb = threads[i / 4].rgb;
        let byte = match i % 4 {
            0 => (rgb >> 16) as u8,
            1 => (rgb >> 8) as u8,
            2 => rgb as u8,
            _ => 0,
        };
        prev ^= byte ^ VIP_COLOR_TABLE[i];
        w.u8(i64::from(prev));
    }
    for _ in 0..=n {
        w.u32le(1);
    }
    w.u16le(0);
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
    fn rejects_non_vip_and_round_trips_trim() {
        assert!(!sniff(&[0; 32]));
        let design = MachineDesign {
            records: vec![
                Record::new(10.0, 20.0, Command::Stitch),
                Record::new(10.0, 20.0, Command::Trim),
            ],
            threads: vec![Thread::rgb(0x123456)],
            ..MachineDesign::default()
        };
        let bytes = write(&design, &WriteOptions::default()).unwrap().bytes;
        let decoded = read(&bytes).unwrap();
        assert_eq!(decoded.threads[0].rgb, 0x123456);
        assert!(decoded.records.iter().any(|r| r.command == Command::Trim));
    }
}
