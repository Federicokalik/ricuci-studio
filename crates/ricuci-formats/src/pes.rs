// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/pes.ts and
// packages/core/src/writers/pes.ts (MIT, same author), in turn a port of
// pyembroidery PesReader.py and PesWriter.py (MIT, see NOTICE).

//! PES (Brother), up to v10; v11 threads come from `pes_v11`.
use crate::binary::ByteReader;
use crate::{Hoop, MachineDesign, ReadError, Thread, WriteError, WriteOptions, Written};

pub(crate) fn sniff(data: &[u8]) -> bool {
    data.starts_with(b"#PES") || data.starts_with(b"#PEC0001")
}
fn string(r: &mut ByteReader<'_>) -> Result<Option<String>, ReadError> {
    let n = usize::from(r.u8().ok_or(ReadError::Truncated)?);
    if n == 0 {
        return Ok(None);
    }
    if r.remaining() < n {
        return Err(ReadError::Truncated);
    }
    Ok(Some(r.utf8(n)))
}
fn header(
    r: &mut ByteReader<'_>,
    pre: usize,
    post: usize,
    hoop_skip: Option<usize>,
) -> Result<(Vec<Thread>, Option<String>), ReadError> {
    r.skip(4);
    for _ in 0..5 {
        string(r)?;
    }
    let hoop = if let Some(n) = hoop_skip {
        r.skip(n);
        string(r)?
    } else {
        None
    };
    r.skip(pre);
    string(r)?;
    r.skip(post);
    for _ in 0..3 {
        if r.u16le().ok_or(ReadError::Truncated)? != 0 {
            return Ok((Vec::new(), hoop));
        }
    }
    let count = usize::from(r.u16le().ok_or(ReadError::Truncated)?);
    if count > r.remaining() / 12 {
        return Err(ReadError::Truncated);
    }
    let mut threads = Vec::new();
    for _ in 0..count {
        let catalog = string(r)?;
        let rgb = r.u24be().ok_or(ReadError::Truncated)?;
        r.skip(5);
        let description = string(r)?;
        let _brand = string(r)?;
        let chart = string(r)?;
        threads.push(Thread {
            rgb,
            catalog,
            description,
            brand: None,
            chart,
        });
    }
    Ok((threads, hoop))
}
/// Hoop from a v9/v10 hoop name, like the converter's regular expression
/// `/(\d{2,3})\s*(?:mm)?\s*[xX×]\s*(\d{2,3})/`: the leftmost match, with a
/// three-digit width tried before a two-digit one.
fn parse_hoop(name: String) -> Option<Hoop> {
    let chars: Vec<char> = name.chars().collect();
    let (width, height) =
        (0..chars.len()).find_map(|i| hoop_at(&chars, i, 3).or_else(|| hoop_at(&chars, i, 2)))?;
    Some(Hoop {
        width: width * 10,
        height: height * 10,
        name: Some(name),
    })
}

/// The match of [`parse_hoop`] starting at `start` with a width of `digits`.
fn hoop_at(chars: &[char], start: usize, digits: usize) -> Option<(u32, u32)> {
    let is_space = |c: char| c.is_whitespace() || c == '\u{feff}';
    let number = |from: usize, len: usize| -> Option<u32> {
        let run = chars.get(from..from + len)?;
        if !run.iter().all(char::is_ascii_digit) {
            return None;
        }
        run.iter().collect::<String>().parse().ok()
    };
    let width = number(start, digits)?;
    let mut j = start + digits;
    let skip_spaces = |mut j: usize| {
        while chars.get(j).is_some_and(|&c| is_space(c)) {
            j += 1;
        }
        j
    };
    j = skip_spaces(j);
    if chars.get(j..j + 2) == Some(&['m', 'm']) {
        j += 2;
    }
    j = skip_spaces(j);
    if !matches!(chars.get(j), Some('x' | 'X' | '×')) {
        return None;
    }
    j = skip_spaces(j + 1);
    let height = number(j, 3).or_else(|| number(j, 2))?;
    Some((width, height))
}

#[cfg(test)]
mod hoop_tests {
    use super::parse_hoop;

    fn size(name: &str) -> Option<(u32, u32)> {
        parse_hoop(name.to_owned()).map(|h| (h.width, h.height))
    }

    #[test]
    fn hoop_names_match_the_converter_regex() {
        assert_eq!(size("130x180"), Some((1300, 1800)));
        assert_eq!(size("130mm x 180mm"), Some((1300, 1800)));
        assert_eq!(size("SQ (200 x 200)"), Some((2000, 2000)));
        assert_eq!(size("100×100"), Some((1000, 1000)));
        // The regex starts inside a longer number: 1300x180 → 300 x 180.
        assert_eq!(size("1300x180"), Some((3000, 1800)));
        assert_eq!(size("130x1800"), Some((1300, 1800)));
        assert_eq!(size("5x5"), None);
        assert_eq!(size(""), None);
    }
}

pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if !sniff(data) {
        return Err(ReadError::BadSignature);
    }
    let sig = data.get(..8).ok_or(ReadError::Truncated)?;
    let mut r = ByteReader::new(data);
    r.seek(8);
    let mut threads = Vec::new();
    let mut hoop = None;
    let v11 = if sig == b"#PES0110" {
        crate::pes_v11::header(data).ok()
    } else {
        None
    };
    if sig != b"#PEC0001" {
        let offset = r.u32le().ok_or(ReadError::Truncated)? as usize;
        if offset >= data.len() {
            return Err(ReadError::Corrupt {
                what: "PES PEC block pointer",
            });
        }
        if sig == b"#PES0001" {
            r.skip(2);
            match r.u16le().ok_or(ReadError::Truncated)? {
                0 => {
                    hoop = Some(Hoop {
                        width: 1000,
                        height: 1000,
                        name: Some("100x100".into()),
                    })
                }
                1 => {
                    hoop = Some(Hoop {
                        width: 1300,
                        height: 1800,
                        name: Some("130x180".into()),
                    })
                }
                _ => {}
            }
        } else {
            let shape = match sig {
                b"#PES0100" => Some((38, 34, Some(14))),
                b"#PES0090" => Some((30, 34, Some(14))),
                b"#PES0080" => Some((38, 26, None)),
                b"#PES0070" | b"#PES0060" => Some((36, 24, None)),
                b"#PES0050" | b"#PES0055" | b"#PES0056" => Some((24, 24, None)),
                _ => None,
            };
            if let Some((pre, post, skip)) = shape {
                let (t, h) = header(&mut r, pre, post, skip)?;
                threads = t;
                hoop = h.and_then(parse_hoop);
            }
        }
        r.seek(offset);
    }
    let (mut records, mut threads, colors) = crate::pec::read_block(&mut r, &threads)?;
    let mut info = crate::DesignInfo::default();
    if let Some(h) = v11 {
        if let Some(t) = crate::pes_v11::assign(&h, &colors) {
            threads = t;
        }
        info = h.info;
    }
    crate::transforms::interpolate_duplicate_color_as_stop(&mut records, &mut threads);
    Ok(MachineDesign {
        records,
        threads,
        hoop,
        info,
    })
}

fn u16(w: &mut crate::binary::ByteWriter, v: f64) {
    w.u16le(i64::from(crate::binary::to_int32(v)));
}

pub(crate) fn write(design: &MachineDesign, options: &WriteOptions) -> Result<Written, WriteError> {
    use crate::{Command, Warning, WarningCode};
    let mut n = crate::pec::prepare(design)?;
    let records = &n.records;
    let threads = &n.threads;
    let (min_x, min_y, max_x, max_y) = crate::pec::bounds(records);
    let cx = (max_x + min_x) / 2.0;
    let cy = (max_y + min_y) / 2.0;
    let (hw, hh) = options.hoop.as_ref().map_or((1300.0, 1800.0), |h| {
        (f64::from(h.width), f64::from(h.height))
    });
    if let Some(h) = &options.hoop
        && !records.is_empty()
        && (max_x - min_x > hw || max_y - min_y > hh)
    {
        n.warnings.push(Warning {
            code: WarningCode::HoopFitExceeded,
            message: format!(
                "Design {}x{} mm exceeds the {}x{} mm hoop.",
                (max_x - min_x) / 10.0,
                (max_y - min_y) / 10.0,
                f64::from(h.width) / 10.0,
                f64::from(h.height) / 10.0
            ),
        });
    }
    let mut w = crate::binary::ByteWriter::new();
    w.utf8("#PES0001");
    let pointer = w.len();
    w.u32le(0);
    if records.is_empty() {
        for v in [1, 1, 0, 0, 0] {
            w.u16le(v);
        }
    } else {
        let flag = if hw == 1000.0 && hh == 1000.0 && options.hoop.is_some() {
            0
        } else {
            1
        };
        for v in [1, flag, 1, 0xffff, 0] {
            w.u16le(v);
        }
        w.u16le(7);
        w.utf8("CEmbOne");
        let width = max_x - min_x;
        let height = max_y - min_y;
        w.fill(0, 16);
        let mut tx = 0.0;
        let mut ty = 0.0;
        tx += 350.0;
        ty += 100.0 + height;
        tx += hw / 2.0;
        ty += hh / 2.0;
        tx += -width / 2.0;
        ty += -height / 2.0;
        for v in [1.0, 0.0, 0.0, 1.0, tx, ty] {
            w.f32le(v);
        }
        for v in [1, 0, 0] {
            w.u16le(v);
        }
        u16(&mut w, width);
        u16(&mut w, height);
        w.fill(0, 8);
        let section_pos = w.len();
        w.u16le(0);
        w.u16le(0xffff);
        w.u16le(0);
        w.u16le(7);
        w.utf8("CSewSeg");
        let mut section = 0;
        let mut colorlog = Vec::new();
        let mut previous = None;
        let mut has_section = false;
        let mut color_index = 0usize;
        let chart = &crate::charts::pec::PEC_THREADS;
        let color_of = |i: usize| {
            crate::color::find_nearest_color_index(threads.get(i).map_or(0, |t| t.rgb), chart)
                .map_or(-1, |x| x as i64)
        };
        let mut color = color_of(color_index);
        color_index += 1;
        let (mut sx, mut sy) = (0.0, 0.0);
        let adjust_x = (min_x - cx) + cx;
        let adjust_y = (max_y - cy) + cy;
        let mut start = 0;
        while start < records.len() {
            let command = records[start].command;
            let mut end = start + 1;
            while end < records.len() && records[end].command == command {
                end += 1;
            }
            let block = &records[start..end];
            start = end;
            if command == Command::ColorChange {
                color = color_of(color_index);
                color_index += 1;
                continue;
            }
            let mut segments = Vec::new();
            let flag;
            if command == Command::Jump {
                flag = 1;
                segments.push((sx - adjust_x, sy - adjust_y));
                if let Some(last) = block.last() {
                    segments.push((last.x - adjust_x, last.y - adjust_y));
                }
            } else if command == Command::Stitch {
                flag = 0;
                for p in block {
                    sx = p.x;
                    sy = p.y;
                    segments.push((sx - adjust_x, sy - adjust_y));
                }
            } else {
                continue;
            }
            if has_section {
                w.u16le(0x8003);
            }
            has_section = true;
            if previous != Some(color) {
                colorlog.push((section, color));
                previous = Some(color);
            }
            w.u16le(flag);
            w.u16le(color);
            w.u16le(segments.len() as i64);
            for (x, y) in segments {
                u16(&mut w, x);
                u16(&mut w, y);
            }
            section += 1;
        }
        w.u16le(colorlog.len() as i64);
        for (s, c) in colorlog {
            w.u16le(s);
            w.u16le(c);
        }
        w.patch_u16le(section_pos, section);
        w.u16le(0);
        w.u16le(0);
    }
    w.patch_u32le(pointer, w.len() as i64);
    crate::pec::write_body(
        &mut w,
        records,
        threads,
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
    fn synthetic_round_trip_and_invalid_pointer() {
        let d = MachineDesign {
            records: vec![
                crate::Record::new(0.0, 0.0, crate::Command::Stitch),
                crate::Record::new(20.0, 10.0, crate::Command::Stitch),
            ],
            threads: vec![Thread::rgb(0x123456)],
            ..MachineDesign::default()
        };
        let data = write(&d, &WriteOptions::default()).unwrap().bytes;
        let decoded = read(&data).unwrap();
        assert_eq!(decoded.records, d.records);
        assert_eq!(decoded.hoop.unwrap().width, 1300);
        assert!(read(b"#PES0001\xff\xff\xff\xff").is_err());
    }
}
