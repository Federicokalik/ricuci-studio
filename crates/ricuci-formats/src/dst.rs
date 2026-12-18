// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/readers/dst.ts and
// packages/core/src/writers/dst.ts (MIT, same author), in turn a port of
// pyembroidery DstReader.py and DstWriter.py (MIT, see NOTICE).

//! DST (Tajima).

use crate::{
    Command, MachineDesign, ReadError, Record, Thread, UnsupportedReason, WriteError, WriteOptions,
    Written,
};

pub(crate) fn read(data: &[u8]) -> Result<MachineDesign, ReadError> {
    if data.len() < 512 {
        return Err(ReadError::Truncated);
    }
    let mut design = MachineDesign::default();
    let mut start = 0;
    for i in 0..512 {
        if data[i] == 13 || data[i] == 10 {
            if let Ok(line) = std::str::from_utf8(&data[start..i]) {
                let line = line.trim();
                if line.len() > 3 && line.starts_with("TC") && line.is_char_boundary(3) {
                    let mut fields = line[3..].split(',').map(str::trim);
                    let hex = fields.next().unwrap_or("").trim_start_matches('#');
                    let prefix: String =
                        hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                    let rgb = u32::from_str_radix(&prefix, 16).unwrap_or(0) & 0xffffff;
                    design.threads.push(Thread {
                        rgb,
                        description: Some(fields.next().unwrap_or("").into()),
                        catalog: Some(fields.next().unwrap_or("").into()),
                        ..Thread::default()
                    });
                }
            }
            start = i;
        }
    }
    let (mut x, mut y) = (0.0, 0.0);
    for b in data[512..].as_chunks::<3>().0 {
        let bit = |byte: usize, n: u8| i32::from((b[byte] >> n) & 1);
        let dx = (bit(2, 2) - bit(2, 3)) * 81
            + (bit(1, 2) - bit(1, 3)) * 27
            + (bit(0, 2) - bit(0, 3)) * 9
            + (bit(1, 0) - bit(1, 1)) * 3
            + bit(0, 0)
            - bit(0, 1);
        let dy = -((bit(2, 5) - bit(2, 4)) * 81
            + (bit(1, 5) - bit(1, 4)) * 27
            + (bit(0, 5) - bit(0, 4)) * 9
            + (bit(1, 7) - bit(1, 6)) * 3
            + bit(0, 7)
            - bit(0, 6));
        let command = if b[2] & 0xf3 == 0xf3 {
            break;
        } else if b[2] & 0xc3 == 0xc3 {
            Command::ColorChange
        } else if b[2] & 0x43 == 0x43 {
            return Err(ReadError::Corrupt {
                what: "unsupported DST sequins",
            });
        } else if b[2] & 0x83 == 0x83 {
            Command::Jump
        } else {
            Command::Stitch
        };
        x += f64::from(dx);
        y += f64::from(dy);
        design.records.push(Record::new(x, y, command));
    }
    crate::transforms::interpolate_trims(&mut design.records, Some(3), None, true);
    Ok(design)
}

fn encode(mut x: i32, mut y: i32, command: Command) -> Result<[u8; 3], WriteError> {
    let mut b = [0u8, 0, 0];
    if command == Command::ColorChange || command == Command::Stop {
        return Ok([0, 0, 0xc3]);
    }
    if command == Command::End {
        return Ok([0, 0, 0xf3]);
    }
    b[2] = if command == Command::Jump { 0x83 } else { 3 };
    y = y
        .checked_neg()
        .ok_or(WriteError::Unsupported(UnsupportedReason::DeltaRange))?;
    for (weight, threshold, byte, pos, neg) in [
        (81, 40, 2, 2, 3),
        (27, 13, 1, 2, 3),
        (9, 4, 0, 2, 3),
        (3, 1, 1, 0, 1),
        (1, 0, 0, 0, 1),
    ] {
        if x > threshold {
            b[byte] |= 1 << pos;
            x -= weight;
        }
        if x < -threshold {
            b[byte] |= 1 << neg;
            x += weight;
        }
    }
    for (weight, threshold, byte, pos, neg) in [
        (81, 40, 2, 5, 4),
        (27, 13, 1, 5, 4),
        (9, 4, 0, 5, 4),
        (3, 1, 1, 7, 6),
        (1, 0, 0, 7, 6),
    ] {
        if y > threshold {
            b[byte] |= 1 << pos;
            y -= weight;
        }
        if y < -threshold {
            b[byte] |= 1 << neg;
            y += weight;
        }
    }
    if x != 0 || y != 0 {
        return Err(WriteError::Unsupported(UnsupportedReason::DeltaRange));
    }
    Ok(b)
}

pub(crate) fn write(design: &MachineDesign, options: &WriteOptions) -> Result<Written, WriteError> {
    let n = crate::encoder::normalize(design, &crate::settings::DST)?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let mut colors = 0;
    for r in &n.records {
        min_x = min_x.min(r.x);
        min_y = min_y.min(r.y);
        max_x = max_x.max(r.x);
        max_y = max_y.max(r.y);
        if r.command == Command::ColorChange {
            colors += 1;
        }
    }
    // ASCII only and at most 16 characters: the header is 512 bytes and its
    // fields have fixed widths.
    let label: String = crate::binary::ascii_text(options.label.as_deref().unwrap_or("Untitled"))
        .chars()
        .take(16)
        .collect();
    let padded = format!("{label:<16}");
    let last = n
        .records
        .last()
        .copied()
        .unwrap_or(Record::new(0.0, 0.0, Command::End));
    let ax = last.x.trunc();
    let ay = -last.y.trunc();
    let header = format!(
        concat!(
            "LA:{}\rST:{:>7}\rCO:{:>3}\r+X:{:>5}\r-X:{:>5}\r+Y:{:>5}\r",
            "-Y:{:>5}\rAX:{}{:>5}\rAY:{}{:>5}\rMX:+{:>5}\rMY:+{:>5}\rPD:******\r",
        ),
        padded,
        n.records.len(),
        colors,
        max_x.abs().trunc(),
        min_x.abs().trunc(),
        max_y.abs().trunc(),
        min_y.abs().trunc(),
        if ax >= 0.0 { '+' } else { '-' },
        ax.abs(),
        if ay >= 0.0 { '+' } else { '-' },
        ay.abs(),
        0,
        0
    );
    let mut bytes = header.into_bytes();
    bytes.push(0x1a);
    if bytes.len() < 512 {
        bytes.resize(512, 0x20);
    }
    let (mut x, mut y) = (0.0, 0.0);
    for r in n.records {
        let dx = crate::binary::pyround(r.x - x);
        let dy = crate::binary::pyround(r.y - y);
        x += dx;
        y += dy;
        if r.command == Command::Trim {
            for (dx, dy) in [(2, 2), (-4, -4), (2, 2)] {
                bytes.extend_from_slice(&encode(dx, dy, Command::Jump)?);
            }
        } else {
            bytes.extend_from_slice(&encode(dx as i32, dy as i32, r.command)?);
        }
    }
    Ok(Written {
        bytes,
        warnings: n.warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ternary_roundtrip() {
        for x in -121..=121 {
            for y in [-121, -1, 0, 1, 121] {
                let mut data = vec![0; 512];
                data.extend_from_slice(&encode(x, y, Command::Stitch).unwrap());
                let d = read(&data).unwrap();
                assert_eq!(
                    (d.records[0].x, d.records[0].y),
                    (f64::from(x), f64::from(y))
                );
            }
        }
    }
}
