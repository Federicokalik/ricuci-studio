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
    // Slice K of the P6.
    let _ = (design, cell_mm);
    DensityGrid::default()
}
