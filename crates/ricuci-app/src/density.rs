// SPDX-License-Identifier: AGPL-3.0-or-later

//! The density map in the interface (ADR 0017, point 8): the chip «Densità»
//! next to the view switch, its legend and the coloured cells over the hoop.
//!
//! - [`map_cells`] is pure: it turns a [`DensityGrid`] into the geometry of
//!   the cells to draw ([`MapCell`]); normal cells are not drawn, empty cells
//!   neither.
//! - [`MapCache`] rebuilds the geometry once per generation of the editor.
//! - [`paint_cells`] draws the cells over the hoop, transparent under the
//!   issue markers.
//! - [`chip`] and [`legend`] are the controls of the canvas.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Painter, Rect, RichText,
    Stroke, Ui,
};
use ricuci_doc::density::{DENSE_PER_MM2, DensityGrid, DensityLevel, TOO_DENSE_PER_MM2};

use crate::camera::Camera;
use crate::editor::Editor;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::theme::{self, Palette};

/// Opacity of a dense cell (amber).
const DENSE_ALPHA: u8 = 64;
/// Opacity of a too dense cell (red).
const TOO_DENSE_ALPHA: u8 = 96;

/// Geometry of one cell of the density map, in model millimetres (y up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapCell {
    /// Column in the grid.
    pub column: usize,
    /// Row in the grid, from the bottom.
    pub row: usize,
    /// Level of the cell: [`DensityLevel::Dense`] or
    /// [`DensityLevel::TooDense`].
    pub level: DensityLevel,
    /// Bottom-left corner, mm.
    pub min: [f64; 2],
    /// Top-right corner, mm.
    pub max: [f64; 2],
}

/// The cells of `grid` to draw: every dense and too dense cell, in row order
/// from the bottom. Normal and empty cells give nothing.
#[must_use]
pub fn map_cells(grid: &DensityGrid) -> Vec<MapCell> {
    if grid.cell_mm <= 0.0 || !grid.cell_mm.is_finite() {
        return Vec::new();
    }
    let mut cells = Vec::new();
    for row in 0..grid.rows {
        for column in 0..grid.columns {
            let level = grid.level(column, row);
            if !matches!(level, DensityLevel::Dense | DensityLevel::TooDense) {
                continue;
            }
            let x = grid.origin.x + column as f64 * grid.cell_mm;
            let y = grid.origin.y + row as f64 * grid.cell_mm;
            cells.push(MapCell {
                column,
                row,
                level,
                min: [x, y],
                max: [x + grid.cell_mm, y + grid.cell_mm],
            });
        }
    }
    cells
}

/// Geometry of the density map, kept for one generation of the editor.
#[derive(Debug, Default)]
pub struct MapCache {
    generation: Option<u64>,
    cells: Vec<MapCell>,
}

impl MapCache {
    /// Rebuilds the cells when the editor moved to a new generation.
    pub fn sync(&mut self, editor: &mut Editor) {
        let generation = editor.generation();
        if self.generation == Some(generation) {
            return;
        }
        let grid = editor.density();
        self.cells = map_cells(&grid);
        self.generation = Some(generation);
    }

    /// The cells of the current generation.
    #[must_use]
    pub fn cells(&self) -> &[MapCell] {
        &self.cells
    }
}

/// Colour of a cell of `level`, transparent over the hoop.
#[must_use]
pub fn cell_color(level: DensityLevel, p: &Palette) -> Option<Color32> {
    match level {
        DensityLevel::TooDense => Some(Color32::from_rgba_unmultiplied(
            p.err.r(),
            p.err.g(),
            p.err.b(),
            TOO_DENSE_ALPHA,
        )),
        DensityLevel::Dense => Some(Color32::from_rgba_unmultiplied(
            p.warn.r(),
            p.warn.g(),
            p.warn.b(),
            DENSE_ALPHA,
        )),
        DensityLevel::Empty | DensityLevel::Normal => None,
    }
}

/// Draws the density cells over the hoop, clipped to `viewport`.
pub fn paint_cells(
    painter: &Painter,
    cells: &[MapCell],
    camera: &Camera,
    viewport: Rect,
    p: &Palette,
) {
    for cell in cells {
        let Some(color) = cell_color(cell.level, p) else {
            continue;
        };
        let a = camera.to_screen(egui::vec2(cell.min[0] as f32, cell.min[1] as f32), viewport);
        let b = camera.to_screen(egui::vec2(cell.max[0] as f32, cell.max[1] as f32), viewport);
        let rect = Rect::from_two_pos(a, b).intersect(viewport);
        if rect.width() > 0.0 && rect.height() > 0.0 {
            painter.rect_filled(rect, 0.0, color);
        }
    }
}

/// The «Densità» chip next to the view switch; `true` when clicked.
pub fn chip(ui: &mut Ui, active: bool) -> bool {
    let label = tr("density.chip");
    ui.add(theme::small_button(label).selected(active))
        .accessible_name(label)
        .clicked()
}

/// The small legend with the thresholds, in penetrations per mm².
pub fn legend(ui: &mut Ui, p: &Palette) {
    let dense = format::length(DENSE_PER_MM2);
    let too = format::length(TOO_DENSE_PER_MM2);
    let text = tr_args("density.legend", &[("dense", &dense), ("too", &too)]);
    Frame::NONE
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(15))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .font(FontId::new(11.0, FontFamily::Monospace))
                        .color(p.ink2),
                )
                .selectable(false),
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::Vec2;

    fn hand_grid() -> DensityGrid {
        // 3 columns × 2 rows, 1 mm cells, origin at (2, 3).
        // Row 0 (bottom): 0 (empty), 1 (normal), 5 (dense).
        // Row 1 (top): 9 (too dense), 2 (normal), 10 (too dense).
        DensityGrid {
            origin: Vec2::new(2.0, 3.0),
            cell_mm: 1.0,
            columns: 3,
            rows: 2,
            counts: vec![0, 1, 5, 9, 2, 10],
        }
    }

    #[test]
    fn the_geometry_has_only_the_dense_and_too_dense_cells() {
        let cells = map_cells(&hand_grid());
        assert_eq!(cells.len(), 3);
        assert_eq!(
            cells[0],
            MapCell {
                column: 2,
                row: 0,
                level: DensityLevel::Dense,
                min: [4.0, 3.0],
                max: [5.0, 4.0],
            }
        );
        assert_eq!(
            cells[1],
            MapCell {
                column: 0,
                row: 1,
                level: DensityLevel::TooDense,
                min: [2.0, 4.0],
                max: [3.0, 5.0],
            }
        );
        assert_eq!(
            cells[2],
            MapCell {
                column: 2,
                row: 1,
                level: DensityLevel::TooDense,
                min: [4.0, 4.0],
                max: [5.0, 5.0],
            }
        );
    }

    #[test]
    fn larger_cells_scale_the_thresholds() {
        // With 2 mm cells (4 mm²), 20 counts per cell is 5 per mm²: dense.
        let grid = DensityGrid {
            origin: Vec2::ZERO,
            cell_mm: 2.0,
            columns: 2,
            rows: 1,
            counts: vec![20, 36],
        };
        let cells = map_cells(&grid);
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].level, DensityLevel::Dense);
        assert_eq!(cells[1].level, DensityLevel::TooDense);
        assert_eq!(cells[1].max, [4.0, 2.0]);
    }

    #[test]
    fn an_empty_or_degenerate_grid_draws_nothing() {
        assert!(map_cells(&DensityGrid::default()).is_empty());
        let no_cell = DensityGrid {
            origin: Vec2::ZERO,
            cell_mm: 0.0,
            columns: 2,
            rows: 2,
            counts: vec![10, 10, 10, 10],
        };
        assert!(map_cells(&no_cell).is_empty());
    }

    #[test]
    fn the_legend_reports_both_thresholds() {
        let dense = format::length(DENSE_PER_MM2);
        let too = format::length(TOO_DENSE_PER_MM2);
        let text = tr_args("density.legend", &[("dense", &dense), ("too", &too)]);
        assert!(text.contains("5"), "{text}");
        assert!(text.contains("9"), "{text}");
        assert!(text.contains("mm²"), "{text}");
    }
}
