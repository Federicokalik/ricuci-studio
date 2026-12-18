// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/vp3.ts and
// packages/core/src/writers/vp3.ts (MIT, same author), in turn a port of
// pyembroidery Vp3Reader.py and Vp3Writer.py (MIT, see NOTICE).

//! VP3 (Pfaff).
use crate::{
    Command, MachineDesign, ReadError, Record, Thread, WriteError, WriteOptions, Written,
    binary::{ByteReader, ByteWriter, to_int32},
    encoder, settings,
};

/// Whether data starts with the VP3 signature.
pub(crate) fn sniff(data: &[u8]) -> bool {
    data.len() >= 6 && data.starts_with(b"%vsm%")
}
fn skip_string(r: &mut ByteReader<'_>) -> Result<(), ReadError> {
    let len = usize::from(r.u16be().ok_or(ReadError::Truncated)?);
    if len > r.remaining() {
        return Err(ReadError::Truncated);
    }
    r.skip(len);
    Ok(())
}
fn read_string(r: &mut ByteReader<'_>) -> Result<String, ReadError> {
    let len = usize::from(r.u16be().ok_or(ReadError::Truncated)?);
    if len > r.remaining() {
        return Err(ReadError::Truncated);
    }
    Ok(r.utf8(len))
}
fn skip(r: &mut ByteReader<'_>, n: usize) -> Result<(), ReadError> {
    if n > r.remaining() {
        return Err(ReadError::Truncated);
    }
    r.skip(n);
    Ok(())
}

/// Reads VP3 blocks, retaining fractional positions.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if !sniff(data) {
        return Err(ReadError::BadSignature);
    }
    let mut r = ByteReader::new(data);
    r.seek(6);
    skip_string(&mut r)?;
    skip(&mut r, 7)?;
    skip_string(&mut r)?;
    skip(&mut r, 32)?;
    let cx = f64::from(r.i32be().ok_or(ReadError::Truncated)?) / 100.0;
    let cy = -(f64::from(r.i32be().ok_or(ReadError::Truncated)?) / 100.0);
    skip(&mut r, 27)?;
    skip_string(&mut r)?;
    skip(&mut r, 24)?;
    skip_string(&mut r)?;
    let count = r.u16be().ok_or(ReadError::Truncated)?;
    if count > 255 {
        return Err(ReadError::Corrupt {
            what: "VP3 color count",
        });
    }
    let mut design = MachineDesign::default();
    let (mut x, mut y) = (0.0, 0.0);
    for index in 0..count {
        skip(&mut r, 3)?;
        let len = r.u32be().ok_or(ReadError::Truncated)? as usize;
        let end = r
            .pos()
            .checked_add(len)
            .filter(|end| *end <= data.len())
            .ok_or(ReadError::Truncated)?;
        let ax = f64::from(r.i32be().ok_or(ReadError::Truncated)?) / 100.0 + cx;
        let ay = -(f64::from(r.i32be().ok_or(ReadError::Truncated)?) / 100.0) + cy;
        if ax != 0.0 && ay != 0.0 {
            x = ax;
            y = ay;
            design.records.push(Record::new(x, y, Command::Jump));
        }
        let colors = r.u8().ok_or(ReadError::Truncated)?;
        skip(&mut r, 1)?;
        let mut rgb = 0;
        for _ in 0..colors {
            rgb = r.u24be().ok_or(ReadError::Truncated)?;
            skip(&mut r, 3)?;
        }
        skip(&mut r, 2)?;
        let catalog = read_string(&mut r)?;
        let description = read_string(&mut r)?;
        let _brand = read_string(&mut r)?;
        let mut thread = Thread::rgb(rgb);
        if !catalog.is_empty() {
            thread.catalog = Some(catalog);
        }
        if !description.is_empty() {
            thread.description = Some(description);
        }
        design.threads.push(thread);
        skip(&mut r, 18)?;
        if r.pos() > end {
            return Err(ReadError::Corrupt {
                what: "VP3 block length",
            });
        }
        let raw = r.slice(end - r.pos());
        let mut i = 0;
        while i + 1 < raw.len() {
            let a = raw[i];
            let b = raw[i + 1];
            i += 2;
            if a != 0x80 {
                x += f64::from(a as i8);
                y += f64::from(b as i8);
                design.records.push(Record::new(x, y, Command::Stitch));
            } else if b == 1 {
                if raw.len() - i < 6 {
                    return Err(ReadError::Truncated);
                }
                x += f64::from(i16::from_be_bytes([raw[i], raw[i + 1]]));
                y += f64::from(i16::from_be_bytes([raw[i + 2], raw[i + 3]]));
                i += 6;
                design.records.push(Record::new(x, y, Command::Stitch));
            } else if b == 3 {
                design.records.push(Record::new(x, y, Command::Trim));
            }
        }
        if index + 1 < count {
            design.records.push(Record::new(x, y, Command::ColorChange));
        }
    }
    Ok(design)
}

const PRODUCED: &str = "Produced by     Software Ltd";
fn string16(w: &mut ByteWriter, s: &str) {
    w.u16be((s.encode_utf16().count() * 2) as i64);
    for c in s.encode_utf16() {
        w.u16be(i64::from(c));
    }
}
/// One-byte text with its length: ASCII, so the length counts the bytes.
fn string8(w: &mut ByteWriter, s: &str) {
    let s = crate::binary::ascii_text(s);
    w.u16be(s.len() as i64);
    w.utf8(&s);
}
fn patch(w: &mut ByteWriter, p: usize) {
    w.patch_u32be(p, (w.len() - p - 4) as i64);
}
fn number(v: f64) -> i64 {
    i64::from(to_int32(v))
}
fn thread(w: &mut ByteWriter, t: &Thread) {
    w.bytes(&[1, 0]);
    w.u24be(i64::from(t.rgb));
    w.bytes(&[0, 0, 0, 5, 40]);
    string8(w, t.catalog.as_deref().unwrap_or(""));
    string8(
        w,
        &t.description
            .clone()
            .unwrap_or_else(|| format!("#{:06x}", t.rgb & 0xffffff)),
    );
    string8(w, "");
}
fn color_block(w: &mut ByteWriter, records: &[Record], t: &Thread, first: bool, cx: f64, cy: f64) {
    w.bytes(&[0, 5, 0]);
    let p = w.len();
    w.u32be(0);
    let (mut fx, mut fy) = records.first().map_or((0.0, 0.0), |r| (r.x, r.y));
    if first {
        fx = 0.0;
        fy = 0.0;
    }
    let (lx, ly) = records.last().map_or((0.0, 0.0), |r| (r.x, r.y));
    w.u32be(number((fx - cx).trunc() * 100.0));
    w.u32be(number((-(fy - cy)).trunc() * 100.0));
    thread(w, t);
    w.u32be(number((lx - fx).trunc() * 100.0));
    w.u32be(number((-(ly - fy)).trunc() * 100.0));
    w.bytes(&[0, 1, 0]);
    let q = w.len();
    w.u32be(0);
    w.bytes(&[10, 246, 0]);
    let (mut x, mut y) = (fx, fy);
    for r in records {
        match r.command {
            Command::End => {
                w.bytes(&[128, 3]);
                break;
            }
            Command::ColorChange | Command::Stop | Command::Jump => continue,
            Command::Trim => {
                w.bytes(&[128, 3]);
                continue;
            }
            Command::Stitch => (),
        }
        let dx = (r.x - x).trunc();
        let dy = (r.y - y).trunc();
        x += dx;
        y += dy;
        if (-127.0..=127.0).contains(&dx) && (-127.0..=127.0).contains(&dy) {
            w.u8(number(dx));
            w.u8(number(dy));
        } else {
            w.bytes(&[128, 1]);
            w.u16be(number(dx));
            w.u16be(number(dy));
            w.bytes(&[128, 2]);
        }
    }
    patch(w, q);
    w.u8(0);
    patch(w, p);
}
/// Writes a VP3 file.
pub(crate) fn write(
    design: &MachineDesign,
    _options: &WriteOptions,
) -> Result<Written, WriteError> {
    let normalized = encoder::normalize(design, &settings::VP3)?;
    let records = &normalized.records;
    let mut blocks = Vec::new();
    let mut start = 0;
    for (i, r) in records.iter().enumerate() {
        if r.command == Command::ColorChange {
            blocks.push(&records[start..i]);
            start = i;
        }
    }
    blocks.push(&records[start..]);
    let (mut minx, mut miny, mut maxx, mut maxy) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for r in records {
        minx = minx.min(r.x);
        miny = miny.min(r.y);
        maxx = maxx.max(r.x);
        maxy = maxy.max(r.y);
    }
    let mut w = ByteWriter::new();
    w.utf8("%vsm%");
    w.u8(0);
    string16(&mut w, PRODUCED);
    w.bytes(&[0, 2, 0]);
    let file = w.len();
    w.u32be(0);
    string16(&mut w, "");
    for v in [maxx * 100.0, miny * -100.0, minx * 100.0, maxy * -100.0] {
        w.u32be(number(v.trunc()));
    }
    w.u32be((records.len() - records.iter().filter(|r| r.command == Command::End).count()) as i64);
    w.bytes(&[0, blocks.len() as u8, 12, 0, 1, 0, 3, 0]);
    let dp = w.len();
    w.u32be(0);
    let width = maxx - minx;
    let height = maxy - miny;
    let hw = width / 2.0;
    let hh = height / 2.0;
    let cx = maxx - hw;
    let cy = maxy - hh;
    w.u32be(number(cx.trunc() * 100.0));
    w.u32be(number(cy.trunc() * -100.0));
    w.bytes(&[0, 0, 0]);
    for v in [
        hw.trunc() * -100.0,
        hw.trunc() * 100.0,
        hh.trunc() * -100.0,
        hh.trunc() * 100.0,
        width.trunc() * 100.0,
        height.trunc() * 100.0,
    ] {
        w.u32be(number(v));
    }
    string16(&mut w, "");
    w.bytes(&[100, 100]);
    w.u32be(4096);
    w.u32be(0);
    w.u32be(0);
    w.u32be(4096);
    w.ascii("xxPP");
    w.bytes(&[1, 0]);
    string16(&mut w, PRODUCED);
    w.u16be(blocks.len() as i64);
    let filler = Thread::rgb(0);
    for (i, block) in blocks.iter().enumerate() {
        color_block(
            &mut w,
            block,
            normalized.threads.get(i).unwrap_or(&filler),
            i == 0,
            cx,
            cy,
        );
    }
    patch(&mut w, dp);
    patch(&mut w, file);
    Ok(Written {
        bytes: w.into_bytes(),
        warnings: normalized.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_round_trip_and_signature() {
        let design = MachineDesign {
            records: vec![
                Record::new(10.0, 20.0, Command::Stitch),
                Record::new(30.0, 40.0, Command::Stitch),
            ],
            threads: vec![Thread::rgb(0x123456)],
            ..MachineDesign::default()
        };
        let bytes = write(&design, &WriteOptions::default()).unwrap().bytes;
        assert!(sniff(&bytes));
        let decoded = read(&bytes).unwrap();
        assert_eq!(decoded.threads[0].rgb, 0x123456);
        assert!(decoded.records.iter().any(|r| r.x == 30.0 && r.y == 40.0));
    }
}
