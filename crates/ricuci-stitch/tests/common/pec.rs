// SPDX-License-Identifier: AGPL-3.0-or-later

//! Minimal reader of the public PEC stitch block (`spec/DIRETTIVE-MOTORE.md`
//! §8.1). Tests only: it reads the stitch records and nothing else of the
//! file.

use std::path::{Path, PathBuf};

use ricuci_stitch::{Kind, StitchPoint};

/// The stitch block of a sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Design {
    /// Absolute records from the block origin, 0.1 mm, y down.
    pub points: Vec<StitchPoint>,
    /// `0xFE 0xB0` markers.
    pub color_changes: usize,
}

/// `samples/pe11/` from the crate directory.
pub fn samples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pe11")
}

/// Whether the private samples are here. They are not in the public
/// repository (ADR 0031, point 9): the tests that need them skip, with a note.
pub fn private_samples() -> bool {
    let here = samples_dir().is_dir();
    if !here {
        eprintln!("samples/pe11 is missing (private, ADR 0031): this check is skipped");
    }
    here
}

/// Reads `samples/pe11/<name>`; panics with the file name on error.
pub fn read_sample(name: &str) -> Design {
    let path = samples_dir().join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Parses the stitch block of a PES file.
pub fn parse(bytes: &[u8]) -> Result<Design, String> {
    let offset: [u8; 4] = bytes
        .get(8..12)
        .and_then(|b| b.try_into().ok())
        .ok_or("file too short for the PEC offset")?;
    let mut i = u32::from_le_bytes(offset) as usize + 0x210;
    let byte = |i: usize| bytes.get(i).copied().ok_or("stitch block not terminated");

    let mut points = Vec::new();
    let mut color_changes = 0;
    let (mut x, mut y) = (0_i32, 0_i32);
    loop {
        let (b0, b1) = (byte(i)?, byte(i + 1)?);
        if b0 == 0xFF && b1 == 0x00 {
            break;
        }
        if b0 == 0xFE && b1 == 0xB0 {
            color_changes += 1;
            i += 3;
            continue;
        }
        let (dx, fx, n) = coordinate(byte(i)?, byte(i + 1).unwrap_or(0));
        i += n;
        let (dy, fy, n) = coordinate(byte(i)?, byte(i + 1).unwrap_or(0));
        i += n;
        x += dx;
        y += dy;
        let flags = fx | fy;
        let kind = if flags & 0x10 != 0 {
            Kind::Jump
        } else if flags & 0x20 != 0 {
            Kind::Trim
        } else {
            Kind::Stitch
        };
        points.push(StitchPoint { x, y, kind });
    }
    Ok(Design {
        points,
        color_changes,
    })
}

/// One coordinate: value, flag bits (0x10 jump, 0x20 trim), bytes used.
fn coordinate(b: u8, next: u8) -> (i32, u8, usize) {
    if b & 0x80 != 0 {
        let mut v = (i32::from(b & 0x0F) << 8) | i32::from(next);
        if v & 0x800 != 0 {
            v -= 0x1000;
        }
        (v, b & 0x30, 2)
    } else {
        let v = if b > 0x3F {
            i32::from(b) - 0x80
        } else {
            i32::from(b)
        };
        (v, 0, 1)
    }
}
