// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/xxx.ts and
// packages/core/src/writers/xxx.ts (MIT, same author), in turn a port of
// pyembroidery XxxReader.py and XxxWriter.py (MIT, see NOTICE).

//! XXX (Singer).
use crate::binary::{ByteReader, ByteWriter, pyround};
use crate::{Command, MachineDesign, ReadError, Record, Thread, WriteError, WriteOptions, Written};

pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if data.len() < 0x100 {
        return Err(ReadError::Truncated);
    }
    let mut r = ByteReader::new(data);
    r.seek(0x27);
    let colors = r.u16le().ok_or(ReadError::Truncated)?;
    r.seek(0x100);
    let mut design = MachineDesign::default();
    let (mut x, mut y) = (0.0, 0.0);
    while let Some(b1) = r.u8() {
        if b1 == 0x7d || b1 == 0x7e {
            let dx = r.i16le().ok_or(ReadError::Truncated)?;
            let dy = r.i16le().ok_or(ReadError::Truncated)?;
            x += f64::from(dx);
            y -= f64::from(dy);
            design.records.push(Record::new(x, y, Command::Jump));
            continue;
        }
        let b2 = r.u8().ok_or(ReadError::Truncated)?;
        if b1 != 0x7f {
            x += f64::from(b1 as i8);
            y -= f64::from(b2 as i8);
            design.records.push(Record::new(x, y, Command::Stitch));
            continue;
        }
        let b3 = r.u8().ok_or(ReadError::Truncated)?;
        let b4 = r.u8().ok_or(ReadError::Truncated)?;
        match b2 {
            1 | 3 => {
                if b2 == 3 {
                    design.records.push(Record::new(x, y, Command::Trim));
                }
                let (dx, dy) = (f64::from(b3 as i8), -f64::from(b4 as i8));
                if b2 == 1 || dx != 0.0 || dy != 0.0 {
                    x += dx;
                    y += dy;
                    design.records.push(Record::new(x, y, Command::Jump));
                }
            }
            8 | 10..=23 => design.records.push(Record::new(x, y, Command::ColorChange)),
            0x7f | 0x18 => break,
            _ => {}
        }
    }
    r.skip(2);
    for _ in 0..colors {
        let Some(rgb) = r.u32be() else {
            break;
        };
        design.threads.push(Thread::rgb(rgb & 0xff_ffff));
    }
    Ok(design)
}

pub(crate) fn write(
    design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    let n = crate::encoder::normalize(design, &crate::settings::XXX)?;
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for s in &n.records {
        min_x = min_x.min(s.x);
        max_x = max_x.max(s.x);
        min_y = min_y.min(s.y);
        max_y = max_y.max(s.y);
    }
    let (last_x, last_y) = n.records.last().map_or((0.0, 0.0), |r| (r.x, r.y));
    let mut w = ByteWriter::new();
    w.fill(0, 0x17);
    w.u32le(n.records.len().saturating_sub(1) as i64);
    w.fill(0, 0x0c);
    w.u32le(n.threads.len() as i64);
    w.u16le(0);
    w.u16le((max_x - min_x).trunc() as i64);
    w.u16le((max_y - min_y).trunc() as i64);
    w.u16le(last_x.trunc() as i64);
    w.u16le((-last_y).trunc() as i64);
    w.u16le((-min_x).trunc() as i64);
    w.u16le(max_y.trunc() as i64);
    w.fill(0, 0x42);
    w.u16le(0);
    w.u16le(0);
    w.fill(0, 0x73);
    w.u16le(0x20);
    w.fill(0, 8);
    let end_offset = w.len();
    w.u32le(0);
    let (mut x, mut y) = (0.0, 0.0);
    for s in &n.records {
        let dx = pyround(s.x - x);
        let dy = pyround(s.y - y);
        x += dx;
        y += dy;
        let (a, b) = (dx as i64, -dy as i64);
        match s.command {
            Command::ColorChange | Command::Stop => {
                w.u8(0x7f);
                w.u8(8);
                w.u8(a);
                w.u8(b);
            }
            Command::End => break,
            Command::Stitch if dx > -124.0 && dx < 124.0 && dy > -124.0 && dy < 124.0 => {
                w.u8(a);
                w.u8(b);
            }
            Command::Stitch => {
                w.u8(0x7d);
                w.u16le(a);
                w.u16le(b);
            }
            Command::Trim | Command::Jump => {
                w.u8(0x7f);
                w.u8(if s.command == Command::Trim { 3 } else { 1 });
                w.u8(a);
                w.u8(b);
            }
        }
    }
    w.patch_u32le(end_offset, w.len() as i64);
    w.bytes(&[0x7f, 0x7f, 2, 0x14, 0, 0]);
    for t in &n.threads {
        w.u32be(i64::from(t.rgb));
    }
    for _ in n.threads.len()..21 {
        w.u32le(0);
    }
    w.u32le(0xffff_ff00);
    w.u8(0);
    w.u8(1);
    Ok(Written {
        bytes: w.into_bytes(),
        warnings: n.warnings,
    })
}
