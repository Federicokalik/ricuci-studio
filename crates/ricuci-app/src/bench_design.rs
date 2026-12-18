// SPDX-License-Identifier: AGPL-3.0-or-later

//! A synthetic design for the frame-rate measurement (ADR 0012, point 7).
//!
//! No public sample reaches 50 000 stitches, so the measurement draws this one.
//! It is deterministic and uses only exact arithmetic: the same design, to the
//! bit, on the desktop and in the browser.
//!
//! - 8 colour blocks in a 4 × 2 grid inside the 100 × 100 mm hoop; each block
//!   covers 20 × 40 mm.
//! - Each block is a run of satin columns 5 mm wide, with a needle point every
//!   0.4 mm along the column. When the block is full, the next layer starts
//!   0.2 mm lower, so stitches overlap as in a dense design.
//! - Between blocks: trim, jump to the next start, colour change.

use ricuci_doc::machine::{Command, MachineDesign, Record, Thread};

/// Stitches of the standard measurement (DoD of P4).
pub const STITCHES: usize = 50_000;

/// Our own colours of the 8 blocks, `0xRRGGBB`.
pub const COLORS: [u32; 8] = [
    0xE5_48_2D, 0x1F_4E_79, 0xF2_C1_4E, 0x1A_7A_50, 0x6C_3B_8E, 0x2E_86_AB, 0x8E_44_2D, 0x17_15_0F,
];

/// Width of a block, in machine units (0.1 mm).
const BLOCK_W: i32 = 200;
/// Height of a block, in machine units.
const BLOCK_H: i32 = 400;
/// Width of a satin column, in machine units.
const COLUMN_W: i32 = 50;
/// Step along a column, in machine units.
const STEP: i32 = 4;
/// Shift of each new layer, in machine units.
const LAYER_SHIFT: i32 = 2;

/// A design with exactly `stitches` `Stitch` records in [`COLORS`].
#[must_use]
pub fn synthetic(stitches: usize) -> MachineDesign {
    let mut records: Vec<Record> = Vec::with_capacity(stitches + 4 * COLORS.len());
    let blocks = COLORS.len();
    for b in 0..blocks {
        let count = stitches / blocks + usize::from(b < stitches % blocks);
        let col = (b % 4) as i32;
        let row = (b / 4) as i32;
        let x0 = -400 + col * BLOCK_W;
        let y0 = -400 + row * BLOCK_H;
        let start = position(x0, y0, 0);
        if b > 0 {
            if let Some(last) = records.last().copied() {
                records.push(Record::new(last.x, last.y, Command::Trim));
            }
            records.push(Record::new(start.0, start.1, Command::Jump));
            records.push(Record::new(start.0, start.1, Command::ColorChange));
        }
        for i in 0..count {
            let p = position(x0, y0, i);
            records.push(Record::new(p.0, p.1, Command::Stitch));
        }
    }
    MachineDesign {
        records,
        threads: COLORS.iter().map(|&rgb| Thread::rgb(rgb)).collect(),
        ..MachineDesign::default()
    }
}

/// The `i`-th needle point of the block whose top-left corner is `(x0, y0)`.
fn position(x0: i32, y0: i32, i: usize) -> (f64, f64) {
    let per_column = (BLOCK_H / STEP) as usize;
    let columns = (BLOCK_W / COLUMN_W) as usize;
    let per_layer = per_column * columns;
    let layer = (i / per_layer) as i32;
    let in_layer = i % per_layer;
    let column = (in_layer / per_column) as i32;
    let k = (in_layer % per_column) as i32;
    // Zigzag: even points on the left edge of the column, odd on the right.
    let x = x0 + column * COLUMN_W + if k % 2 == 0 { 0 } else { COLUMN_W };
    let y = y0 + k * STEP + (layer * LAYER_SHIFT) % STEP;
    (f64::from(x), f64::from(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_the_requested_stitches_and_colours() {
        let design = synthetic(STITCHES);
        let stitches = design
            .records
            .iter()
            .filter(|r| r.command == Command::Stitch)
            .count();
        let changes = design
            .records
            .iter()
            .filter(|r| r.command == Command::ColorChange)
            .count();
        assert_eq!(stitches, STITCHES);
        assert_eq!(changes, COLORS.len() - 1);
        assert_eq!(design.threads.len(), COLORS.len());
    }

    #[test]
    fn it_stays_inside_the_hoop() {
        let e = synthetic(STITCHES).extents();
        assert!(e.min_x >= -450.0 && e.max_x <= 450.0, "{e:?}");
        assert!(e.min_y >= -450.0 && e.max_y <= 450.0, "{e:?}");
    }

    #[test]
    fn it_is_deterministic() {
        let a = synthetic(1234);
        let b = synthetic(1234);
        assert_eq!(a, b);
    }
}
