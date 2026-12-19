// SPDX-License-Identifier: AGPL-3.0-or-later

//! The density map (ADR 0017, point 8): needle penetrations per cell of the
//! hoop.
//!
//! # Contract
//!
//! - [`density_grid`] counts the `Stitch` records of the design in square
//!   cells of `cell_mm` (at least [`DENSITY_CELL_MM`]), aligned on the
//!   multiples of `cell_mm` in model coordinates (mm, y up).
//! - The grid covers the extents of the stitches; empty without stitches.
//! - At most [`MAX_DENSITY_CELLS`] cells: a larger design gets larger cells,
//!   doubling `cell_mm` until it fits.
//! - Levels per mm² ([`DensityGrid::level`]): below [`DENSE_PER_MM2`] normal,
//!   below [`TOO_DENSE_PER_MM2`] dense, then too dense. Our values, to be
//!   checked with S1.

use ricuci_geom::Vec2;

use crate::machine::MachineDesign;

/// Smallest cell of the density map, mm.
pub const DENSITY_CELL_MM: f64 = 1.0;

/// Most cells of a density map.
pub const MAX_DENSITY_CELLS: usize = 1 << 20;

/// Penetrations per mm² from which a cell is dense.
pub const DENSE_PER_MM2: f64 = 5.0;

/// Penetrations per mm² from which a cell is too dense.
pub const TOO_DENSE_PER_MM2: f64 = 9.0;

/// How dense a cell is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DensityLevel {
    /// No stitches.
    Empty,
    /// Below [`DENSE_PER_MM2`].
    Normal,
    /// Below [`TOO_DENSE_PER_MM2`].
    Dense,
    /// From [`TOO_DENSE_PER_MM2`].
    TooDense,
}

/// Penetrations per cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DensityGrid {
    /// Bottom-left corner of the first cell, mm, y up.
    pub origin: Vec2,
    /// Side of a cell, mm.
    pub cell_mm: f64,
    /// Cells per row.
    pub columns: usize,
    /// Rows, from the bottom.
    pub rows: usize,
    /// Penetrations, row by row from the bottom, `columns × rows`.
    pub counts: Vec<u32>,
}

impl DensityGrid {
    /// Penetrations of the cell, 0 outside the grid.
    #[must_use]
    pub fn count(&self, column: usize, row: usize) -> u32 {
        if column >= self.columns || row >= self.rows {
            return 0;
        }
        self.counts
            .get(row * self.columns + column)
            .copied()
            .unwrap_or(0)
    }

    /// The level of the cell (see the module contract).
    #[must_use]
    pub fn level(&self, column: usize, row: usize) -> DensityLevel {
        let count = self.count(column, row);
        if count == 0 || self.cell_mm <= 0.0 {
            return DensityLevel::Empty;
        }
        let per_mm2 = f64::from(count) / (self.cell_mm * self.cell_mm);
        if per_mm2 >= TOO_DENSE_PER_MM2 {
            DensityLevel::TooDense
        } else if per_mm2 >= DENSE_PER_MM2 {
            DensityLevel::Dense
        } else {
            DensityLevel::Normal
        }
    }
}

/// The density map of `design` (see the module contract).
#[must_use]
pub fn density_grid(design: &MachineDesign, cell_mm: f64) -> DensityGrid {
    let points = || {
        design
            .records
            .iter()
            .filter(|r| {
                r.command == crate::machine::Command::Stitch && r.x.is_finite() && r.y.is_finite()
            })
            .map(|r| (r.x / 10.0, -r.y / 10.0))
    };
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for (x, y) in points() {
        bounds = Some(match bounds {
            None => (x, y, x, y),
            Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x), d.max(y)),
        });
    }
    let Some((min_x, min_y, max_x, max_y)) = bounds else {
        return DensityGrid::default();
    };
    let mut cell = if cell_mm.is_finite() {
        cell_mm.max(DENSITY_CELL_MM)
    } else {
        DENSITY_CELL_MM
    };
    loop {
        let x0 = (min_x / cell).floor();
        let y0 = (min_y / cell).floor();
        let cols = (max_x / cell).floor() - x0 + 1.0;
        let rows = (max_y / cell).floor() - y0 + 1.0;
        if cols.is_finite()
            && rows.is_finite()
            && cols >= 1.0
            && rows >= 1.0
            && cols * rows <= MAX_DENSITY_CELLS as f64
        {
            let columns = cols as usize;
            let rows = rows as usize;
            let mut grid = DensityGrid {
                origin: Vec2::new(x0 * cell, y0 * cell),
                cell_mm: cell,
                columns,
                rows,
                counts: vec![0; columns * rows],
            };
            for (x, y) in points() {
                let c = ((x / cell).floor() - x0) as usize;
                let r = ((y / cell).floor() - y0) as usize;
                if c < columns && r < rows {
                    let count = &mut grid.counts[r * columns + c];
                    *count = count.saturating_add(1);
                }
            }
            return grid;
        }
        cell *= 2.0;
        if !cell.is_finite() {
            return DensityGrid::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::{Command, Record};

    #[test]
    fn counts_stitches_in_aligned_cells_and_limits_allocation() {
        let design = MachineDesign {
            records: vec![
                Record::new(-1.0, 1.0, Command::Stitch),
                Record::new(-1.0, 1.0, Command::Stitch),
                Record::new(0.0, 0.0, Command::Jump),
                Record::new(100_000.0, 0.0, Command::Stitch),
            ],
            ..MachineDesign::default()
        };
        let grid = density_grid(&design, 1.0);
        assert!(grid.counts.len() <= MAX_DENSITY_CELLS);
        assert_eq!(grid.counts.iter().sum::<u32>(), 3);
        assert!(grid.cell_mm >= 1.0);
        assert_eq!((grid.origin.x / grid.cell_mm).fract(), 0.0);
        assert_eq!(density_grid(&MachineDesign::default(), 1.0).counts.len(), 0);
    }
}
