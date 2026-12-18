// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/jef.ts and
// packages/core/src/writers/jef.ts (MIT, same author), in turn a port of
// pyembroidery JefReader.py and JefWriter.py (MIT, see NOTICE).

//! JEF (Janome).
//!
//! Skeleton of the P3 contract: slice B3 ports the converter here.

use crate::binary::ByteReader;
use crate::{Command, MachineDesign, ReadError, Record, WriteError, WriteOptions, Written};

/// Reads a JEF file.
/// Most thread slots a JEF header may declare (real files have a few dozen).
const MAX_THREADS: usize = 65_535;

pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if data.len() < 116 {
        return Err(ReadError::Truncated);
    }
    let mut r = ByteReader::new(data);
    let offset = r.u32le().ok_or(ReadError::Truncated)? as usize;
    r.skip(20);
    let count = r.u32le().ok_or(ReadError::Truncated)? as usize;
    r.skip(4);
    let hoop = r.u32le().ok_or(ReadError::Truncated)? as usize;
    r.skip(80);
    if offset > data.len() || count > r.remaining() / 4 || count > MAX_THREADS {
        return Err(ReadError::Corrupt { what: "JEF header" });
    }
    let mut threads = Vec::new();
    for _ in 0..count {
        let index = r.i32le().ok_or(ReadError::Truncated)?.unsigned_abs() as usize;
        threads.push(
            crate::charts::jef::JEF_THREADS[index % crate::charts::jef::JEF_THREADS.len()]
                .map(|t| t.to_thread()),
        );
    }
    r.seek(offset);
    let mut design = MachineDesign {
        hoop: crate::hoops::JEF_HOOPS.get(hoop).map(|h| h.to_hoop()),
        ..MachineDesign::default()
    };
    // The converter removes a slot with no thread at the current colour and
    // writes a stop. `threads[next]` is the slot at the current colour; the
    // slots before it are final in `kept`, so nothing shifts in the loop.
    let mut kept: Vec<Option<crate::Thread>> = threads.first().cloned().into_iter().collect();
    let mut next = 1;
    let (mut x, mut y) = (0.0, 0.0);
    while let Some(b0) = r.u8() {
        let Some(b1) = r.u8() else {
            break;
        };
        if b0 != 0x80 {
            x += f64::from(b0 as i8);
            y -= f64::from(b1 as i8);
            design.records.push(Record::new(x, y, Command::Stitch));
            continue;
        }
        let (Some(c0), Some(c1)) = (r.u8(), r.u8()) else {
            break;
        };
        match b1 {
            2 => {
                x += f64::from(c0 as i8);
                y -= f64::from(c1 as i8);
                design.records.push(Record::new(x, y, Command::Jump));
            }
            1 => {
                let command = if matches!(threads.get(next), Some(None)) {
                    Command::Stop
                } else {
                    if let Some(t) = threads.get(next) {
                        kept.push(t.clone());
                    }
                    Command::ColorChange
                };
                next += 1;
                design.records.push(Record::new(x, y, command));
            }
            _ => break,
        }
    }
    crate::transforms::interpolate_trims(&mut design.records, None, Some(30.0), true);
    kept.extend(threads.into_iter().skip(next));
    design.threads = kept.into_iter().flatten().collect();
    Ok(design)
}

/// Writes a JEF file using a caller-supplied or deterministic date.
pub(crate) fn write(design: &MachineDesign, options: &WriteOptions) -> Result<Written, WriteError> {
    use crate::binary::{ByteWriter, pyround};
    use crate::{Extents, Warning, WarningCode};
    let n = crate::encoder::normalize(design, &crate::settings::JEF)?;
    let mut warnings = n.warnings;
    if n.records.iter().any(|r| r.command == Command::Trim) {
        warnings.push(Warning {
            code: WarningCode::TrimDropped,
            message: "The JEF format cannot encode trims; TRIMs were dropped.".into(),
        });
    }
    let mut chart = crate::charts::jef::JEF_THREADS;
    let mut palette = Vec::new();
    let (mut last_index, mut last_rgb, mut toggled, mut thread_index) = (None, None, false, 0usize);
    for r in &n.records {
        if r.command == Command::ColorChange || thread_index == 0 {
            let rgb = n.threads.get(thread_index).map_or(0, |t| t.rgb);
            thread_index += 1;
            let mut index = crate::color::find_nearest_color_index(rgb, &chart).unwrap_or(0);
            if last_index == Some(index)
                && last_rgb.is_some_and(|last: u32| (last & 0xffffff) != (rgb & 0xffffff))
            {
                let saved = chart[index];
                chart[index] = None;
                index = crate::color::find_nearest_color_index(rgb, &chart).unwrap_or(0);
                if let Some(previous) = last_index {
                    chart[previous] = saved;
                }
            }
            palette.push(index);
            last_index = Some(index);
            last_rgb = Some(rgb);
            toggled = false;
        }
        if r.command == Command::Stop {
            toggled = !toggled;
            palette.push(if toggled { 0 } else { last_index.unwrap_or(0) });
        }
    }
    let count = palette.len();
    let mut w = ByteWriter::new();
    w.u32le((0x74 + count * 8) as i64);
    w.u32le(0x14);
    w.utf8(options.date.as_deref().unwrap_or(crate::DEFAULT_DATE));
    w.u8(0);
    w.u8(0);
    w.u32le(count as i64);
    let mut points = 1;
    for r in &n.records {
        match r.command {
            Command::Stitch => points += 1,
            Command::Jump | Command::ColorChange | Command::Stop => points += 2,
            Command::End => break,
            Command::Trim => {}
        }
    }
    w.u32le(points);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for r in &n.records {
        min_x = min_x.min(r.x);
        min_y = min_y.min(r.y);
        max_x = max_x.max(r.x);
        max_y = max_y.max(r.y);
    }
    let (width, height) = (pyround(max_x - min_x), pyround(max_y - min_y));
    let mut code = if width < 500.0 && height < 500.0 {
        1
    } else if width < 1260.0 && height < 1100.0 {
        3
    } else if width < 1400.0 && height < 2000.0 {
        2
    } else if width < 2000.0 && height < 2000.0 {
        4
    } else {
        0
    };
    if let Some(hoop) = &options.hoop {
        if width > f64::from(hoop.width) || height > f64::from(hoop.height) {
            warnings.push(Warning {
                code: WarningCode::HoopFitExceeded,
                message: format!(
                    "Design {}x{} mm exceeds the {}x{} mm hoop.",
                    width / 10.0,
                    height / 10.0,
                    f64::from(hoop.width) / 10.0,
                    f64::from(hoop.height) / 10.0
                ),
            });
        }
        let extents = Extents {
            min_x: 0.0,
            min_y: 0.0,
            max_x: f64::from(hoop.width),
            max_y: f64::from(hoop.height),
        };
        let selected = crate::hoops::jef_hoop_code(hoop).or_else(|| {
            crate::hoops::select_smallest_hoop(&extents, &crate::hoops::JEF_HOOPS)
                .and_then(|h| crate::hoops::jef_hoop_code(&h.to_hoop()))
        });
        if let Some(found) = selected {
            code = found;
        } else {
            warnings.push(Warning {
                code: WarningCode::HoopUnsupported,
                message: format!(
                    "JEF cannot declare a {}x{} mm hoop (stock Janome hoops only); \
                        keeping the size-based default.",
                    f64::from(hoop.width) / 10.0,
                    f64::from(hoop.height) / 10.0
                ),
            });
        }
    }
    w.u32le(i64::from(code));
    let (hw, hh) = (pyround(width / 2.0) as i64, pyround(height / 2.0) as i64);
    for v in [hw, hh, hw, hh] {
        w.u32le(v);
    }
    for (a, b) in [(550, 550), (250, 250), (700, 1000), (700, 1000)] {
        let (x, y) = (a - hw, b - hh);
        for v in if x.min(y) >= 0 { [x, y, x, y] } else { [-1; 4] } {
            w.u32le(v);
        }
    }
    for index in palette {
        w.u32le(index as i64);
    }
    for _ in 0..count {
        w.u32le(13);
    }
    let (mut x, mut y) = (0.0, 0.0);
    for r in &n.records {
        let dx = pyround(r.x - x);
        let dy = pyround(r.y - y);
        x += dx;
        y += dy;
        match r.command {
            Command::Stitch => {
                w.u8(dx as i64);
                w.u8(-dy as i64);
            }
            Command::ColorChange | Command::Stop | Command::Jump => {
                w.u8(0x80);
                w.u8(if r.command == Command::Jump { 2 } else { 1 });
                w.u8(dx as i64);
                w.u8(-dy as i64);
            }
            Command::End => break,
            Command::Trim => {}
        }
    }
    w.bytes(&[0x80, 0x10]);
    Ok(Written {
        bytes: w.into_bytes(),
        warnings,
    })
}
