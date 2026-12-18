// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/geometry.ts (MIT,
// same author).

//! Moves of a whole machine design.

use crate::MachineDesign;
use crate::binary::js_round;

/// A copy of `design` moved by `(dx, dy)`, in 0.1 mm.
#[must_use]
pub fn translate(design: &MachineDesign, dx: f64, dy: f64) -> MachineDesign {
    let mut moved = design.clone();
    for r in &mut moved.records {
        r.x += dx;
        r.y += dy;
    }
    moved
}

/// A copy of `design` with its bounding box centred on the origin, as JEF
/// and ZHS headers and a centred hoop expect. The shift is rounded to whole
/// 0.1 mm units, so integer coordinates stay integer.
#[must_use]
pub fn center(design: &MachineDesign) -> MachineDesign {
    let e = design.extents();
    let dx = -js_round((e.min_x + e.max_x) / 2.0);
    let dy = -js_round((e.min_y + e.max_y) / 2.0);
    if dx == 0.0 && dy == 0.0 {
        return design.clone();
    }
    translate(design, dx, dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Record};

    #[test]
    fn center_rounds_half_up_like_javascript() {
        let design = MachineDesign {
            records: vec![
                Record::new(1.0, -3.0, Command::Stitch),
                Record::new(4.0, 2.0, Command::Stitch),
            ],
            ..MachineDesign::default()
        };
        // Centre (2.5, -0.5): JavaScript rounds to 3 and -0, so dx = -3, dy = 0.
        let c = center(&design);
        assert_eq!(c.records[0], Record::new(-2.0, -3.0, Command::Stitch));
        assert_eq!(c.records[1], Record::new(1.0, 2.0, Command::Stitch));
        assert_eq!(center(&c), c);
    }
}
