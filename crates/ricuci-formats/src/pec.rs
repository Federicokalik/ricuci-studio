// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/pec.ts and
// packages/core/src/writers/pec.ts (MIT, same author), in turn a port of
// pyembroidery PecReader.py and PecWriter.py (MIT, see NOTICE).

//! PEC (Brother).
use crate::binary::ByteReader;
use crate::{Command, MachineDesign, ReadError, Record, Thread, WriteError, WriteOptions, Written};

pub(crate) fn sniff(data: &[u8]) -> bool {
    data.starts_with(b"#PEC0001")
}

type PecBlock = (Vec<Record>, Vec<Thread>, Vec<u8>);

/// The color count and its bytes are required; incomplete stitch records are ignored.
pub(crate) fn read_block(r: &mut ByteReader<'_>, chart: &[Thread]) -> Result<PecBlock, ReadError> {
    r.skip(48);
    let changes = r.u8().ok_or(ReadError::Truncated)?;
    let count = usize::from(changes) + 1;
    let colors = r.slice(count).to_vec();
    let table = &crate::charts::pec::PEC_THREADS;
    let fallback =
        |index: usize| table[index % table.len()].map_or_else(|| Thread::rgb(0), |t| t.to_thread());
    let mut threads = Vec::new();
    if chart.len() >= colors.len() && !chart.is_empty() {
        threads.extend_from_slice(chart);
    } else if chart.is_empty() {
        threads.extend(colors.iter().map(|&b| fallback(usize::from(b))));
    } else {
        let mut map: Vec<Option<Thread>> = vec![None; table.len()];
        let mut next = 0;
        for &b in &colors {
            let index = usize::from(b) % table.len();
            let t = map[index].get_or_insert_with(|| {
                let t = chart.get(next).cloned().unwrap_or_else(|| fallback(index));
                next += 1;
                t
            });
            threads.push(t.clone());
        }
    }
    r.skip(0x1d0 - usize::from(changes));
    r.skip(14);
    let (mut x, mut y) = (0.0, 0.0);
    let mut records = Vec::new();
    while let (Some(a), Some(mut b)) = (r.u8(), r.u8()) {
        if a == 0xff && b == 0 {
            break;
        }
        if a == 0xfe && b == 0xb0 {
            r.skip(1);
            records.push(Record::new(x, y, Command::ColorChange));
            continue;
        }
        let (mut jump, mut trim) = (false, false);
        let signed12 = |v: u16| {
            let n = i32::from(v & 0xfff);
            if n > 0x7ff { n - 0x1000 } else { n }
        };
        let signed7 = |v: u8| {
            let n = i32::from(v);
            if n > 63 { n - 128 } else { n }
        };
        let dx = if a & 0x80 != 0 {
            jump |= a & 0x10 != 0;
            trim |= a & 0x20 != 0;
            let v = signed12((u16::from(a) << 8) | u16::from(b));
            let Some(c) = r.u8() else { break };
            b = c;
            v
        } else {
            signed7(a)
        };
        let dy = if b & 0x80 != 0 {
            jump |= b & 0x10 != 0;
            trim |= b & 0x20 != 0;
            let Some(c) = r.u8() else { break };
            signed12((u16::from(b) << 8) | u16::from(c))
        } else {
            signed7(b)
        };
        if !jump && trim {
            records.push(Record::new(x, y, Command::Trim));
        }
        x += f64::from(dx);
        y += f64::from(dy);
        records.push(Record::new(
            x,
            y,
            if jump || trim {
                Command::Jump
            } else {
                Command::Stitch
            },
        ));
    }
    Ok((records, threads, colors))
}

pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if !sniff(data) {
        return Err(ReadError::BadSignature);
    }
    let mut r = ByteReader::new(data);
    r.seek(8);
    let (mut records, mut threads, _) = read_block(&mut r, &[])?;
    crate::transforms::interpolate_duplicate_color_as_stop(&mut records, &mut threads);
    Ok(MachineDesign {
        records,
        threads,
        ..MachineDesign::default()
    })
}

pub(crate) fn prepare(design: &MachineDesign) -> crate::encoder::Normalized {
    let mut n = crate::encoder::normalize(design, &crate::settings::PEC);
    crate::transforms::interpolate_stop_as_duplicate_color(&mut n.records, &mut n.threads);
    n
}

pub(crate) fn bounds(records: &[Record]) -> (f64, f64, f64, f64) {
    let (mut l, mut t, mut r, mut b) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for p in records {
        l = l.min(p.x);
        t = t.min(p.y);
        r = r.max(p.x);
        b = b.max(p.y);
    }
    (l, t, r, b)
}

fn value(w: &mut crate::binary::ByteWriter, v: f64, long: bool, flag: i32) {
    let v = crate::binary::to_int32(v);
    if !long && v > -64 && v < 63 {
        w.u8(i64::from(v & 0x7f));
    } else {
        let v = (v & 0xfff) | 0x8000 | (flag << 8);
        w.u8(i64::from(v >> 8));
        w.u8(i64::from(v));
    }
}

pub(crate) fn write_body(
    w: &mut crate::binary::ByteWriter,
    records: &[Record],
    threads: &[Thread],
    label: &str,
) {
    let label = String::from_utf16_lossy(&label.encode_utf16().take(8).collect::<Vec<_>>());
    w.utf8(&format!(
        "LA:{}{}\r",
        label,
        " ".repeat(16usize.saturating_sub(label.encode_utf16().count()))
    ));
    w.fill(0x20, 12);
    w.bytes(&[0xff, 0, 6, 38]);
    let mut available = crate::charts::pec::PEC_THREADS;
    let mut chosen = [None; 65];
    let mut seen = Vec::new();
    for thread in threads {
        let rgb = thread.rgb & 0xffffff;
        if seen.contains(&rgb) {
            continue;
        }
        seen.push(rgb);
        if let Some(i) = crate::color::find_nearest_color_index(thread.rgb, &available) {
            available[i] = None;
            chosen[i] = Some(crate::charts::ChartThread {
                rgb: thread.rgb,
                description: "",
                catalog: "",
            });
        } else {
            break;
        }
    }
    if threads.is_empty() {
        w.bytes(&[
            0x20, 0x20, 0x20, 0x20, 0x64, 0x20, 0, 0x20, 0, 0x20, 0x20, 0x20, 0xff,
        ]);
    } else {
        w.fill(0x20, 12);
        w.u8(threads.len().saturating_sub(1) as i64);
        for thread in threads {
            w.u8(crate::color::find_nearest_color_index(thread.rgb, &chosen)
                .map_or(-1, |i| i as i64));
        }
    }
    w.fill(0x20, 463usize.saturating_sub(threads.len()));
    let (l, t, r, b) = bounds(records);
    let start = w.len();
    w.bytes(&[0, 0]);
    w.u24le(0);
    w.bytes(&[0x31, 0xff, 0xf0]);
    w.u16le(crate::binary::to_int32(crate::binary::pyround(r - l)) as i64);
    w.u16le(crate::binary::to_int32(crate::binary::pyround(b - t)) as i64);
    w.u16le(0x1e0);
    w.u16le(0x1b0);
    let (mut x, mut y) = (0.0, 0.0);
    let (mut jumping, mut init, mut color_two) = (true, true, true);
    for p in records {
        let dx = crate::binary::pyround(p.x - x);
        let dy = crate::binary::pyround(p.y - y);
        x += dx;
        y += dy;
        match p.command {
            Command::Stitch => {
                if jumping {
                    if dx != 0.0 && dy != 0.0 {
                        value(w, 0.0, false, 0);
                        value(w, 0.0, false, 0);
                    }
                    jumping = false;
                }
                value(w, dx, false, 0);
                value(w, dy, false, 0);
            }
            Command::Jump => {
                jumping = true;
                let flag = if init { 0x10 } else { 0x20 };
                value(w, dx, true, flag);
                value(w, dy, true, flag);
            }
            Command::ColorChange => {
                if jumping {
                    value(w, 0.0, false, 0);
                    value(w, 0.0, false, 0);
                    jumping = false;
                }
                w.bytes(&[0xfe, 0xb0, if color_two { 2 } else { 1 }]);
                color_two = !color_two;
            }
            Command::End => {
                w.u8(0xff);
                break;
            }
            _ => {}
        }
        init = false;
    }
    w.patch_u24le(start + 2, (w.len() - start) as i64);
    let bounds = (l, t, r, b);
    let mut overall = crate::charts::pec_blank::PEC_BLANK;
    for block in records
        .split(|p| p.command != Command::Stitch)
        .filter(|b| !b.is_empty())
    {
        crate::pec_graphics::draw(bounds, block, &mut overall, 4.0);
    }
    w.bytes(&overall);
    for block in records.split_inclusive(|p| p.command == Command::ColorChange) {
        let mut graphic = crate::charts::pec_blank::PEC_BLANK;
        let stitches: Vec<_> = block
            .iter()
            .copied()
            .filter(|p| p.command == Command::Stitch)
            .collect();
        crate::pec_graphics::draw(bounds, &stitches, &mut graphic, 5.0);
        w.bytes(&graphic);
    }
    if records.is_empty()
        || records
            .last()
            .is_some_and(|p| p.command == Command::ColorChange)
    {
        w.bytes(&crate::charts::pec_blank::PEC_BLANK);
    }
}

pub(crate) fn write(design: &MachineDesign, options: &WriteOptions) -> Result<Written, WriteError> {
    let n = prepare(design);
    let mut w = crate::binary::ByteWriter::new();
    w.utf8("#PEC0001");
    write_body(
        &mut w,
        &n.records,
        &n.threads,
        options.label.as_deref().unwrap_or("Untitled"),
    );
    Ok(Written {
        bytes: w.into_bytes(),
        warnings: n.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_round_trip_and_bad_header() {
        let d = MachineDesign {
            records: vec![
                Record::new(0.0, 0.0, Command::Stitch),
                Record::new(12.0, -8.0, Command::Stitch),
            ],
            threads: vec![Thread::rgb(0x123456)],
            ..MachineDesign::default()
        };
        let bytes = write(&d, &WriteOptions::default()).unwrap().bytes;
        assert_eq!(read(&bytes).unwrap().records, d.records);
        assert_eq!(read(b"#PEC0001"), Err(ReadError::Truncated));
        assert!(!sniff(b"#PES0001"));
    }
}
