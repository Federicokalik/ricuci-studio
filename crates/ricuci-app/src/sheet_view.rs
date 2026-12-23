// SPDX-License-Identifier: AGPL-3.0-or-later

//! Preview of a [`ricuci_print::Sheet`] page in egui (ADR 0024): the same
//! items the PDF holds, drawn on a paper card. The work sheet and the
//! placement print pages show it beside their options.
//!
//! - `rect` is the screen area of the page; the page keeps its proportions
//!   and is centred in it, white, with a light shadow.
//! - Paths, polylines and texts map from page mm to screen points with one
//!   scale; texts use the app's fonts by [`ricuci_print::FontRole`], their
//!   anchor on the baseline as in the PDF.
//! - The polylines (the stitches of a design) draw in one mesh per colour,
//!   without a shape per stitch; past [`MAX_PREVIEW_POINTS`] they are
//!   thinned, which a preview does not show at its size.
//! - Fills are drawn as convex polygons: the sheets fill only rectangles,
//!   swatches and the arrow; outlines are strokes.

use std::collections::BTreeMap;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Mesh, Painter, Pos2, Rect, Shadow,
    Shape, Stroke, Vec2,
};
use ricuci_print::{Align, FontRole, Item, PathEl, Rgb, SheetPage};

use crate::fonts;
use crate::theme::Palette;

/// Most polyline points drawn on one page; more are thinned.
pub const MAX_PREVIEW_POINTS: usize = 60_000;
/// Segments of a cubic curve in the preview.
const CUBIC_STEPS: usize = 8;
/// Thinnest line drawn, points: thinner lines vanish on screen.
const MIN_STROKE_PT: f32 = 0.35;
/// Smallest text drawn, points: smaller texts are unreadable dots.
const MIN_TEXT_PT: f32 = 2.0;
/// Descent of the app's fonts as a share of the size: the anchor of a text
/// is its baseline, egui places the bottom of the line.
const DESCENT: f32 = 0.24;

/// The screen rectangle of a page of `size_mm` centred in `rect`, and its
/// scale in points per mm.
#[must_use]
pub fn page_rect(rect: Rect, size_mm: [f64; 2]) -> (Rect, f32) {
    let [w, h] = size_mm.map(|v| v.max(1.0) as f32);
    let scale = (rect.width() / w).min(rect.height() / h).max(0.0);
    let page = Rect::from_center_size(rect.center(), Vec2::new(w * scale, h * scale));
    (page, scale)
}

fn color(rgb: Rgb) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// Maps page mm to screen points.
#[derive(Clone, Copy)]
struct Map {
    origin: Pos2,
    scale: f32,
}

impl Map {
    fn pos(self, p: [f64; 2]) -> Pos2 {
        self.origin + Vec2::new(p[0] as f32, p[1] as f32) * self.scale
    }

    fn len(self, mm: f64) -> f32 {
        mm as f32 * self.scale
    }
}

/// The subpaths of `path`, flattened, with whether each is closed.
fn subpaths(path: &[PathEl], map: Map) -> Vec<(Vec<Pos2>, bool)> {
    let mut out: Vec<(Vec<Pos2>, bool)> = Vec::new();
    let mut current: Vec<Pos2> = Vec::new();
    let mut last = [0.0, 0.0];
    let flush = |current: &mut Vec<Pos2>, out: &mut Vec<(Vec<Pos2>, bool)>, closed: bool| {
        if current.len() >= 2 {
            out.push((std::mem::take(current), closed));
        } else {
            current.clear();
        }
    };
    for el in path {
        match *el {
            PathEl::MoveTo(p) => {
                flush(&mut current, &mut out, false);
                current.push(map.pos(p));
                last = p;
            }
            PathEl::LineTo(p) => {
                current.push(map.pos(p));
                last = p;
            }
            PathEl::CubicTo(a, b, c) => {
                for i in 1..=CUBIC_STEPS {
                    let t = i as f64 / CUBIC_STEPS as f64;
                    let u = 1.0 - t;
                    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    let x = w[0] * last[0] + w[1] * a[0] + w[2] * b[0] + w[3] * c[0];
                    let y = w[0] * last[1] + w[1] * a[1] + w[2] * b[1] + w[3] * c[1];
                    current.push(map.pos([x, y]));
                }
                last = c;
            }
            PathEl::Close => flush(&mut current, &mut out, true),
        }
    }
    flush(&mut current, &mut out, false);
    out
}

fn stroke_of(s: &ricuci_print::Stroke, map: Map) -> Stroke {
    Stroke::new(map.len(s.width_mm).max(MIN_STROKE_PT), color(s.rgb))
}

fn paint_line(
    painter: &Painter,
    points: &[Pos2],
    closed: bool,
    s: &ricuci_print::Stroke,
    map: Map,
) {
    let stroke = stroke_of(s, map);
    let mut points = points.to_vec();
    if closed && let Some(&first) = points.first() {
        points.push(first);
    }
    match s.dash_mm {
        Some([dash, gap]) => painter.extend(Shape::dashed_line(
            &points,
            stroke,
            map.len(dash).max(1.0),
            map.len(gap).max(1.0),
        )),
        None => {
            painter.add(Shape::line(points, stroke));
        }
    }
}

/// Adds the segment `a`–`b` of `width` points to `mesh` as a quad.
fn add_segment(mesh: &mut Mesh, a: Pos2, b: Pos2, width: f32, color: Color32) {
    let d = b - a;
    let length = d.length();
    if length <= f32::EPSILON {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / length * (width / 2.0);
    let base = mesh.vertices.len() as u32;
    for p in [a + n, a - n, b - n, b + n] {
        mesh.colored_vertex(p, color);
    }
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

fn font_id(role: FontRole, size: f32) -> FontId {
    match role {
        FontRole::Body => FontId::new(size, FontFamily::Proportional),
        FontRole::Title => fonts::serif(size),
        FontRole::Mono => FontId::new(size, FontFamily::Monospace),
    }
}

/// Paints `page` into `rect`.
pub fn paint_page(painter: &Painter, rect: Rect, page: &SheetPage, palette: &Palette) {
    let (paper, scale) = page_rect(rect, page.size_mm);
    if scale <= 0.0 || !scale.is_finite() {
        return;
    }
    painter.add(
        Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(36),
        }
        .as_shape(paper, CornerRadius::same(2)),
    );
    painter.rect_filled(paper, CornerRadius::same(2), Color32::WHITE);
    painter.rect_stroke(
        paper,
        CornerRadius::same(2),
        Stroke::new(1.0, palette.line),
        egui::StrokeKind::Outside,
    );
    let painter = painter.with_clip_rect(paper.intersect(painter.clip_rect()));
    let map = Map {
        origin: paper.min,
        scale,
    };

    let total: usize = page
        .items
        .iter()
        .map(|item| match item {
            Item::Polyline { points, .. } => points.len(),
            _ => 0,
        })
        .sum();
    let stride = total.div_ceil(MAX_PREVIEW_POINTS).max(1);
    // One mesh per colour and width, in the order of their first item.
    let mut meshes: BTreeMap<(usize, u32), (Mesh, Color32, f32)> = BTreeMap::new();
    let mut order: Vec<(u32, u32)> = Vec::new();

    for item in &page.items {
        match item {
            Item::Path { path, fill, stroke } => {
                for (points, closed) in subpaths(path, map) {
                    if let Some(rgb) = fill
                        && closed
                    {
                        painter.add(Shape::convex_polygon(
                            points.clone(),
                            color(*rgb),
                            Stroke::NONE,
                        ));
                    }
                    if let Some(s) = stroke {
                        paint_line(&painter, &points, closed, s, map);
                    }
                }
            }
            Item::Polyline { points, stroke } => {
                let width = map.len(stroke.width_mm).max(MIN_STROKE_PT);
                let key = (stroke.rgb, width.to_bits());
                let index = order.iter().position(|k| *k == key).unwrap_or_else(|| {
                    order.push(key);
                    order.len() - 1
                });
                let entry = meshes
                    .entry((index, key.1))
                    .or_insert_with(|| (Mesh::default(), color(stroke.rgb), width));
                let mut kept = points.iter().step_by(stride).copied().collect::<Vec<_>>();
                if let Some(&last) = points.last()
                    && kept.last() != Some(&last)
                {
                    kept.push(last);
                }
                for pair in kept.windows(2) {
                    add_segment(
                        &mut entry.0,
                        map.pos(pair[0]),
                        map.pos(pair[1]),
                        entry.2,
                        entry.1,
                    );
                }
            }
            Item::Text {
                at,
                size_pt,
                font,
                rgb,
                align,
                text,
            } => {
                let size = map.len(size_pt * 25.4 / 72.0);
                if size < MIN_TEXT_PT || text.is_empty() {
                    continue;
                }
                let mut anchor = map.pos(*at);
                anchor.y += size * DESCENT;
                let align = match align {
                    Align::Left => Align2::LEFT_BOTTOM,
                    Align::Center => Align2::CENTER_BOTTOM,
                    Align::Right => Align2::RIGHT_BOTTOM,
                };
                painter.text(anchor, align, text, font_id(*font, size), color(*rgb));
            }
        }
    }
    for (_, (mesh, _, _)) in meshes {
        if !mesh.is_empty() {
            painter.add(Shape::mesh(mesh));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_keeps_its_proportions_and_is_centred() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(400.0, 300.0));
        let (page, scale) = page_rect(rect, [210.0, 297.0]);
        assert!((page.height() - 300.0).abs() < 1e-3);
        assert!((page.width() / page.height() - 210.0 / 297.0).abs() < 1e-4);
        assert!((page.center() - rect.center()).length() < 1e-3);
        assert!((scale - 300.0 / 297.0).abs() < 1e-5);
    }

    #[test]
    fn curves_and_closed_paths_flatten() {
        let map = Map {
            origin: Pos2::ZERO,
            scale: 2.0,
        };
        let paths = subpaths(
            &[
                PathEl::MoveTo([0.0, 0.0]),
                PathEl::CubicTo([0.0, 10.0], [10.0, 10.0], [10.0, 0.0]),
                PathEl::Close,
                PathEl::MoveTo([5.0, 5.0]),
                PathEl::LineTo([6.0, 5.0]),
            ],
            map,
        );
        assert_eq!(paths.len(), 2);
        assert!(paths[0].1);
        assert_eq!(paths[0].0.len(), 1 + CUBIC_STEPS);
        assert_eq!(paths[0].0.last(), Some(&Pos2::new(20.0, 0.0)));
        assert!(!paths[1].1);
    }

    #[test]
    fn a_segment_is_a_quad_of_its_width() {
        let mut mesh = Mesh::default();
        add_segment(
            &mut mesh,
            Pos2::ZERO,
            Pos2::new(10.0, 0.0),
            2.0,
            Color32::RED,
        );
        assert_eq!(mesh.vertices.len(), 4);
        assert_eq!(mesh.indices.len(), 6);
        let ys: Vec<f32> = mesh.vertices.iter().map(|v| v.pos.y).collect();
        assert!(ys.iter().all(|y| (y.abs() - 1.0).abs() < 1e-6));
        add_segment(&mut mesh, Pos2::ZERO, Pos2::ZERO, 2.0, Color32::RED);
        assert_eq!(mesh.vertices.len(), 4, "an empty segment adds nothing");
    }
}
