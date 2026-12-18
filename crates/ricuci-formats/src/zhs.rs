// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/zhs.ts and
// packages/core/src/writers/zhs.ts (MIT, same author), in turn a port of
// pyembroidery ZhsReader.py (reader only) (MIT, see NOTICE).

//! ZHS (Zeng Hsing); the writer is original work of the converter.
//!
//! Skeleton of the P3 contract: slice B3 ports the converter here.

use crate::{
    Command, Hoop, MachineDesign, ReadError, Record, Thread, WriteError, WriteOptions, Written,
};

/// Whether `data` starts with the ZHS signature.
pub(crate) fn sniff(data: &[u8]) -> bool {
    data.len() >= 0x9b && data.starts_with(b"HSING12")
}

/// Reads a ZHS file.
pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if !sniff(data) {
        return Err(ReadError::BadSignature);
    }
    let u32_at = |at: usize| -> Result<usize, ReadError> {
        let b: [u8; 4] = data
            .get(at..at + 4)
            .ok_or(ReadError::Truncated)?
            .try_into()
            .map_err(|_| ReadError::Truncated)?;
        Ok(u32::from_le_bytes(b) as usize)
    };
    let stitch_start = u32_at(0x0f)?;
    let header = u32_at(0x13)?;
    if stitch_start >= data.len() || header >= data.len() {
        return Err(ReadError::Corrupt {
            what: "ZHS offsets",
        });
    }
    let mut r = crate::binary::ByteReader::new(data);
    r.seek(header);
    let count = r.u8().ok_or(ReadError::Truncated)?;
    let mut colors = Vec::new();
    for _ in 0..count {
        colors.push(r.u24be().ok_or(ReadError::Truncated)?);
    }
    let len = usize::from(r.u16le().ok_or(ReadError::Truncated)?);
    if r.remaining() < len {
        return Err(ReadError::Truncated);
    }
    let metadata = r.utf8(len);
    let entries: Vec<Vec<&str>> = metadata
        .split("&$")
        .skip(1)
        .map(|p| p.split("&#").collect())
        .collect();
    let mut indices = vec![usize::from(data[0x67])];
    let mut design = MachineDesign::default();
    let (mut x, mut y, mut xx, mut yy) = (0.0, 0.0, 0.0, 0.0);
    for row in data[stitch_start..].as_chunks::<3>().0 {
        if row[0] == 0x10 {
            continue;
        }
        let (dx, dy) = crate::zhs_codec::decode_delta(row[1], row[2]);
        xx += f64::from(dx);
        yy += f64::from(dy);
        match row[0] {
            1 | 2 => {
                x += xx;
                y -= yy;
                design.records.push(Record::new(
                    x,
                    y,
                    if row[0] == 1 {
                        Command::Jump
                    } else {
                        Command::Stitch
                    },
                ));
                xx = 0.0;
                yy = 0.0;
            }
            4 => {
                if indices.len() > 65_535 {
                    return Err(ReadError::Corrupt {
                        what: "ZHS colour changes",
                    });
                }
                indices.push(usize::try_from(dx).unwrap_or(usize::MAX));
                design.records.push(Record::new(x, y, Command::ColorChange));
                xx = 0.0;
                yy = 0.0;
            }
            0x80 => break,
            _ => {}
        }
    }
    for (i, index) in indices.into_iter().enumerate() {
        let mut thread = Thread::rgb(colors.get(index).copied().unwrap_or(0));
        if let Some(fields) = entries.get(i) {
            thread.chart = fields
                .first()
                .filter(|s| !s.is_empty())
                .map(|s| (*s).to_owned());
            thread.description = fields
                .get(1)
                .filter(|s| !s.is_empty())
                .map(|s| (*s).to_owned());
            thread.catalog = fields
                .get(2)
                .filter(|s| s.len() > 3 && s.is_char_boundary(s.len() - 2))
                .map(|s| s[..s.len() - 2].to_owned());
        }
        design.threads.push(thread);
    }
    let width = u16::from_le_bytes([data[0x2c], data[0x2d]]);
    let height = u16::from_le_bytes([data[0x2e], data[0x2f]]);
    if width > 0 && height > 0 {
        design.hoop = Some(Hoop {
            width: u32::from(width),
            height: u32::from(height),
            name: Some(format!(
                "{}x{}",
                f64::from(width) / 10.0,
                f64::from(height) / 10.0
            )),
        });
    }
    Ok(design)
}

/// Writes blocks, palette and checksummed stitch records.
pub(crate) fn write(design: &MachineDesign, options: &WriteOptions) -> Result<Written, WriteError> {
    use crate::{Extents, TrimMode, UnsupportedReason as Reason, Warning, WarningCode};
    let fail = |reason| WriteError::Unsupported(reason);
    // ZHS stores integer deltas. Fractional coordinates (VP3, PCS) are
    // rounded to 0.1 mm first, with Python rounding like the other writers:
    // the converter passes them on unrounded and its move loop may never
    // reach the target. Integer coordinates are unchanged.
    let raw: Vec<Record> = design
        .records
        .iter()
        .filter(|r| r.command != Command::End)
        .map(|r| {
            Record::new(
                crate::binary::pyround(r.x),
                crate::binary::pyround(r.y),
                r.command,
            )
        })
        .collect();
    if raw.is_empty() {
        return Err(fail(Reason::Empty));
    }
    let mut warnings = Vec::new();
    // For each record, the first later command that is not a jump or a trim,
    // computed once from the end.
    let mut following: Vec<Option<Command>> = vec![None; raw.len()];
    let mut seen = None;
    for (i, r) in raw.iter().enumerate().rev() {
        following[i] = seen;
        if !matches!(r.command, Command::Jump | Command::Trim) {
            seen = Some(r.command);
        }
    }
    let mut stitches = Vec::new();
    let mut dropped = 0;
    for (i, r) in raw.iter().enumerate() {
        if r.command != Command::Trim {
            stitches.push(*r);
            continue;
        }
        if options.trims == TrimMode::Pause
            && following[i].is_some_and(|c| !matches!(c, Command::Stop | Command::ColorChange))
        {
            stitches.push(Record::new(r.x, r.y, Command::Stop));
        } else {
            dropped += 1;
        }
    }
    if dropped > 0 && options.trims == TrimMode::Drop {
        warnings.push(Warning {
            code: WarningCode::TrimDropped,
            message: format!(
                "{dropped} trim command(s) dropped: ZHS has no known trim record (the \
                    machine has no thread trimmer); floating threads between color \
                    blocks must be cut by hand. Use the pause-at-trims option to stop \
                    the machine at each mid-color trim instead."
            ),
        });
    }
    let mut threads = design.threads.clone();
    crate::transforms::interpolate_stop_as_duplicate_color(&mut stitches, &mut threads);
    let mut blocks = vec![Vec::new()];
    for r in &stitches {
        if r.command == Command::ColorChange {
            blocks.push(Vec::new());
        } else if let Some(block) = blocks.last_mut() {
            block.push(*r);
        }
    }
    if blocks.len() > 255 {
        return Err(fail(Reason::TooManyRecords));
    }
    let block_threads: Vec<Thread> = (0..blocks.len())
        .map(|i| threads.get(i).cloned().unwrap_or_default())
        .collect();
    if threads.len() < blocks.len() {
        warnings.push(Warning {
            code: WarningCode::FillerThread,
            message: "The design has more color blocks than threads; missing colors were \
                    written as black."
                .into(),
        });
    }
    let mut palette: Vec<Thread> = Vec::new();
    let mut indices = Vec::new();
    for t in &block_threads {
        let idx = palette
            .iter()
            .position(|p| p.rgb & 0xffffff == t.rgb & 0xffffff)
            .unwrap_or_else(|| {
                palette.push(t.clone());
                palette.len() - 1
            });
        indices.push(idx);
    }
    if palette.len() > 62 {
        return Err(fail(Reason::MultiColor));
    }
    // Coordinates are integers here; the header and the delta codec need
    // them inside the int16 range.
    if stitches
        .iter()
        .any(|r| r.x.abs() > 32767.0 || r.y.abs() > 32767.0)
    {
        return Err(fail(Reason::TooLarge));
    }
    fn adjust(v: i32) -> i32 {
        if v >= 64 {
            v - 1
        } else if v <= -64 {
            v + 1
        } else {
            v
        }
    }
    fn chunk(v: i32) -> i32 {
        match v.clamp(-128, 128) {
            63 => 64,
            -63 => -64,
            n => n,
        }
    }
    /// More data records than a ZHS file can count (65 535 plus the
    /// markers): the design fails with `TooManyRecords` in any case.
    const STREAM_LIMIT: usize = 65_537;
    #[derive(Default)]
    struct Stream {
        records: Vec<(u8, i32, i32)>,
        x: i32,
        y: i32,
        sx: i32,
        sy: i32,
        overflow: bool,
    }
    impl Stream {
        fn emit(&mut self, ctrl: u8, dx: i32, dy: i32) {
            if self.records.len() > STREAM_LIMIT {
                // Keep the position exact so the move loops still end.
                self.overflow = true;
            } else {
                self.records.push((ctrl, dx, dy));
            }
            self.x += dx;
            self.y += dy;
            self.sx += adjust(dx);
            self.sy += adjust(dy);
        }
        fn move_to(&mut self, x: i32, y: i32) {
            while self.x != x || self.y != y {
                self.emit(1, chunk(x - self.x), chunk(y - self.y));
            }
        }
        fn stitch_to(&mut self, x: i32, y: i32, warnings: &mut Vec<Warning>) {
            while (x - self.x).abs() > 128 || (y - self.y).abs() > 128 {
                self.emit(1, chunk(x - self.x), chunk(y - self.y));
            }
            let (mut dx, mut dy) = (x - self.x, y - self.y);
            for (axis, v) in [("dx", &mut dx), ("dy", &mut dy)] {
                if *v == 63 || *v == -63 {
                    let old = *v;
                    *v = if old == 63 { 64 } else { -64 };
                    warnings.push(Warning {
                        code: WarningCode::Delta63Shifted,
                        message: format!(
                            "A {axis} delta of {old} is not representable in ZHS and was written \
                                as {} (one stitch deviates by 0.1 mm; the rest of the design is \
                                unaffected).",
                            *v
                        ),
                    });
                }
            }
            self.emit(2, dx, dy);
        }
    }
    let mut stream = Stream::default();
    let mut infos = Vec::new();
    for (b, block) in blocks.iter().enumerate() {
        let first = block.iter().position(|r| r.command == Command::Stitch);
        let lead = first.unwrap_or(block.len());
        let (start_x, start_y) = (stream.sx, stream.sy);
        for r in &block[..lead] {
            stream.move_to(r.x as i32, -(r.y as i32));
        }
        if let Some(r) = first
            .and_then(|i| block.get(i))
            .or_else(|| lead.checked_sub(1).and_then(|i| block.get(i)))
        {
            stream.move_to(r.x as i32, -(r.y as i32));
        }
        let (land_x, land_y, tie) = (
            stream.sx - start_x,
            stream.sy - start_y,
            stream.records.len(),
        );
        stream.emit(2, 0, 0);
        let mut count = 1usize;
        for r in block.iter().skip(lead.saturating_add(1)) {
            match r.command {
                Command::Stitch => {
                    stream.stitch_to(r.x as i32, -(r.y as i32), &mut warnings);
                    count += 1;
                }
                Command::Jump => stream.move_to(r.x as i32, -(r.y as i32)),
                _ => {}
            }
        }
        if count > 65535 || stream.overflow {
            return Err(fail(Reason::TooManyRecords));
        }
        infos.push((indices[b], count, land_x, land_y, tie));
        if b + 1 < blocks.len() {
            stream.records.push((4, indices[b + 1] as i32, 0));
        }
    }
    let mut encoded = Vec::new();
    let mut part = Vec::new();
    fn flush(encoded: &mut Vec<u8>, part: &mut Vec<u8>) {
        let sum: u16 = part.iter().fold(0u16, |s, b| s.wrapping_add(u16::from(*b)));
        encoded.append(part);
        encoded.extend_from_slice(&[0x10, sum as u8, (sum >> 8) as u8]);
    }
    for (i, (ctrl, dx, dy)) in stream.records.iter().copied().enumerate() {
        let (a, b) = crate::zhs_codec::encode_delta(dx, dy);
        part.extend_from_slice(&[ctrl, a, b]);
        if (i + 1) % 84 == 0 {
            flush(&mut encoded, &mut part);
        }
    }
    part.extend_from_slice(&[0x80, 0, 0]);
    flush(&mut encoded, &mut part);
    let total = encoded.len() / 3;
    if total - 2 > 65535 {
        return Err(fail(Reason::TooManyRecords));
    }
    let metadata: String = block_threads
        .iter()
        .map(|t| {
            format!(
                "&${}&#{}&#{}&%",
                t.chart.as_deref().unwrap_or(""),
                t.description.as_deref().unwrap_or(""),
                t.catalog.as_deref().unwrap_or("")
            )
        })
        .collect();
    if metadata.len() > 65535 {
        return Err(fail(Reason::TooLarge));
    }
    let header_start = 0x5e + 20 * (blocks.len() + 1);
    let stitch_start = header_start + 1 + palette.len() * 3 + 2 + metadata.len() + 7;
    let mut ext = Extents::default();
    if let Some(first) = stitches.first() {
        ext = Extents {
            min_x: first.x,
            max_x: first.x,
            min_y: first.y,
            max_y: first.y,
        };
    }
    for r in &stitches {
        ext.min_x = ext.min_x.min(r.x);
        ext.max_x = ext.max_x.max(r.x);
        ext.min_y = ext.min_y.min(r.y);
        ext.max_y = ext.max_y.max(r.y);
    }
    let catalog = crate::hoops::catalog(crate::hoops::HoopBrand::Zenghsing);
    let fallback = catalog.last().map(|h| h.to_hoop()).unwrap_or(Hoop {
        width: 2600,
        height: 1600,
        name: None,
    });
    let hoop = options
        .hoop
        .clone()
        .or_else(|| design.hoop.clone())
        .or_else(|| crate::hoops::select_smallest_hoop(&ext, catalog).map(|h| h.to_hoop()))
        .unwrap_or(fallback);
    if ext.width() > f64::from(hoop.width) || ext.height() > f64::from(hoop.height) {
        warnings.push(Warning {
            code: WarningCode::HoopFitExceeded,
            message: format!(
                "Design {}x{} mm exceeds the {}x{} mm hoop.",
                ext.width() / 10.0,
                ext.height() / 10.0,
                f64::from(hoop.width) / 10.0,
                f64::from(hoop.height) / 10.0
            ),
        });
    }
    let mut header = vec![0u8; stitch_start];
    fn put16(h: &mut [u8], at: usize, n: i32) {
        h[at..at + 2].copy_from_slice(&(n as u16).to_le_bytes());
    }
    fn put32(h: &mut [u8], at: usize, n: usize) {
        h[at..at + 4].copy_from_slice(&(n as u32).to_le_bytes());
    }
    header[..7].copy_from_slice(b"HSING12");
    put32(&mut header, 7, stream.records.len() + 1);
    put32(&mut header, 11, infos.iter().map(|i| i.1).sum());
    put32(&mut header, 15, stitch_start);
    put32(&mut header, 19, header_start);
    put32(&mut header, 23, stitch_start - 5);
    for (at, value) in [
        (0x1c, ext.max_x),
        (0x1e, ext.min_x),
        (0x22, -ext.min_y),
        (0x24, -ext.max_y),
    ] {
        if !(-32768.0..=32767.0).contains(&value) {
            return Err(fail(Reason::TooLarge));
        }
        put16(&mut header, at, value as i32);
    }
    header[0x28..0x2c].copy_from_slice(b"0000");
    put16(&mut header, 0x2c, hoop.width as i32);
    put16(&mut header, 0x2e, hoop.height as i32);
    header[0x65] = blocks.len() as u8;
    for (b, (index, count, lx, ly, tie)) in infos.iter().copied().enumerate() {
        if !(-32768..=32767).contains(&lx) || !(-32768..=32767).contains(&ly) {
            return Err(fail(Reason::TooLarge));
        }
        let o = 0x5e + 20 * b;
        header[o + 9] = index as u8;
        put16(&mut header, o + 10, count as i32);
        put16(&mut header, o + 14, lx);
        put16(&mut header, o + 16, ly);
        put16(&mut header, o + 18, (tie + tie / 84 + 1) as i32);
    }
    if !(-32768..=32767).contains(&stream.sx) || !(-32768..=32767).contains(&stream.sy) {
        return Err(fail(Reason::TooLarge));
    }
    let t = 0x5e + 20 * blocks.len();
    put16(&mut header, t + 2, 140);
    put16(&mut header, t + 9, stream.sx);
    put16(&mut header, t + 11, stream.sy);
    put16(&mut header, t + 13, (total - 2) as i32);
    warnings.push(Warning {
        code: WarningCode::Metadata0x83Zeroed,
        message: "Output matches Artist Toolkit byte-for-byte except editor-metadata \
                words (terminator row) that embroidery machines ignore."
            .into(),
    });
    let mut p = header_start;
    header[p] = palette.len() as u8;
    p += 1;
    for t in &palette {
        header[p] = (t.rgb >> 16) as u8;
        header[p + 1] = (t.rgb >> 8) as u8;
        header[p + 2] = t.rgb as u8;
        p += 3;
    }
    put16(&mut header, p, metadata.len() as i32);
    p += 2;
    header[p..p + metadata.len()].copy_from_slice(metadata.as_bytes());
    header.extend_from_slice(&encoded);
    Ok(Written {
        bytes: header,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UnsupportedReason, WarningCode};

    #[test]
    fn multi_color_round_trip_and_signature() {
        let design = MachineDesign {
            records: vec![
                Record::new(0.0, 0.0, Command::Stitch),
                Record::new(63.0, 0.0, Command::Stitch),
                Record::new(63.0, 0.0, Command::ColorChange),
                Record::new(200.0, 10.0, Command::Stitch),
            ],
            threads: vec![Thread::rgb(0x123456), Thread::rgb(0xabcdef)],
            ..MachineDesign::default()
        };
        let written = write(&design, &WriteOptions::default()).unwrap();
        assert!(sniff(&written.bytes));
        assert!(
            written
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::Delta63Shifted)
        );
        let decoded = read(&written.bytes).unwrap();
        assert_eq!(
            decoded.threads.iter().map(|t| t.rgb).collect::<Vec<_>>(),
            vec![0x123456, 0xabcdef]
        );
        assert!(
            decoded
                .records
                .iter()
                .any(|r| r.command == Command::ColorChange)
        );
        assert_eq!(
            decoded.records.last().map(|r| (r.x, r.y)),
            Some((200.0, 10.0))
        );
    }

    #[test]
    fn empty_design_is_rejected() {
        assert_eq!(
            write(&MachineDesign::default(), &WriteOptions::default()),
            Err(WriteError::Unsupported(UnsupportedReason::Empty))
        );
        assert_eq!(read(b"HSING12"), Err(ReadError::BadSignature));
    }

    #[test]
    fn trim_modes_and_long_jumps() {
        let design = MachineDesign {
            records: vec![
                Record::new(0.0, 0.0, Command::Stitch),
                Record::new(0.0, 0.0, Command::Trim),
                Record::new(400.0, -300.0, Command::Jump),
                Record::new(410.0, -300.0, Command::Stitch),
            ],
            threads: vec![Thread::rgb(0x123456)],
            ..MachineDesign::default()
        };
        let dropped = write(&design, &WriteOptions::default()).unwrap();
        assert!(
            dropped
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::TrimDropped)
        );
        let decoded = read(&dropped.bytes).unwrap();
        assert_eq!(
            decoded.records.last().map(|r| (r.x, r.y)),
            Some((410.0, -300.0))
        );
        assert!(
            decoded
                .records
                .iter()
                .filter(|r| r.command == Command::Jump)
                .count()
                > 1
        );
        let paused = write(
            &design,
            &WriteOptions {
                trims: crate::TrimMode::Pause,
                ..WriteOptions::default()
            },
        )
        .unwrap();
        let decoded = read(&paused.bytes).unwrap();
        assert!(
            decoded
                .records
                .iter()
                .any(|r| r.command == Command::ColorChange)
        );
        assert_eq!(
            decoded.threads.iter().map(|t| t.rgb).collect::<Vec<_>>(),
            vec![0x123456, 0x123456]
        );
    }

    #[test]
    fn fractional_coordinates_are_rounded_not_refused() {
        let design = MachineDesign {
            records: vec![
                Record::new(0.0, 0.0, Command::Stitch),
                Record::new(12.34, -5.5, Command::Stitch),
                Record::new(30.5, 7.49, Command::Stitch),
            ],
            threads: vec![Thread::rgb(0x00aa00)],
            ..MachineDesign::default()
        };
        let rounded = MachineDesign {
            records: vec![
                Record::new(0.0, 0.0, Command::Stitch),
                Record::new(12.0, -6.0, Command::Stitch),
                Record::new(30.0, 7.0, Command::Stitch),
            ],
            ..design.clone()
        };
        let options = WriteOptions::default();
        let a = write(&design, &options).expect("fractional design");
        let b = write(&rounded, &options).expect("rounded design");
        assert_eq!(a.bytes, b.bytes);
    }
}
