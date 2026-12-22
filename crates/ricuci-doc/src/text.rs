// SPDX-License-Identifier: AGPL-3.0-or-later

//! Text objects in the document (ADR 0019): from glyph outlines to shapes
//! the editor can change. P7 slice D adds the stitches, the cover and the
//! picking of a text here.

use ricuci_geom::{Path, Seg, Vec2, flatten, signed_area};
use ricuci_text::{Font, LayoutSpec, TextLayout, layout};

use crate::object::{Contour, ContourRole, Node, NodeKind, Shape};

/// Tolerance of the flattening that decides which ring is a hole, mm.
const RING_TOLERANCE_MM: f64 = 0.05;

/// The shape of a closed path: a node at every segment end, Corner where
/// both handles are zero, Curve otherwise (the handles of the cubics,
/// relative to the node). Zero-length straight segments are dropped.
/// `None` for an open path or one with fewer than three nodes.
#[must_use]
pub fn path_to_shape(path: &Path) -> Option<Shape> {
    if !path.closed {
        return None;
    }
    // (position, handle in, handle out)
    let mut nodes: Vec<(Vec2, Vec2, Vec2)> = vec![(path.start, Vec2::ZERO, Vec2::ZERO)];
    for seg in &path.segs {
        let Some(last) = nodes.last_mut() else {
            return None;
        };
        match *seg {
            Seg::Line(end) => {
                if end != last.0 {
                    nodes.push((end, Vec2::ZERO, Vec2::ZERO));
                }
            }
            Seg::Cubic(c1, c2, end) => {
                last.2 = c1 - last.0;
                nodes.push((end, c2 - end, Vec2::ZERO));
            }
        }
    }
    // The last segment may come back to the start: one node there.
    if nodes.len() > 1
        && let (Some(&(end, handle_in, _)), Some(first)) = (nodes.last(), nodes.first())
        && end == first.0
    {
        nodes[0].1 = handle_in;
        nodes.pop();
    }
    if nodes.len() < Shape::MIN_CLOSED_NODES {
        return None;
    }
    Some(Shape {
        nodes: nodes
            .into_iter()
            .map(|(pos, handle_in, handle_out)| {
                let kind = if handle_in == Vec2::ZERO && handle_out == Vec2::ZERO {
                    NodeKind::Corner
                } else {
                    NodeKind::Curve {
                        handle_in,
                        handle_out,
                    }
                };
                Node::new(pos, kind)
            })
            .collect(),
        closed: true,
    })
}

/// The pieces of the glyph of `ch` at a capital height of `height_mm`, the
/// middle of its baseline at the origin: each outer ring as a shape with its
/// holes as cut contours, the largest piece first. Empty when the font has
/// no glyph for `ch` or the glyph has no outline (a space).
#[must_use]
pub fn glyph_shapes(font: &Font, ch: char, height_mm: f64) -> Vec<(Shape, Vec<Contour>)> {
    let spec = LayoutSpec {
        text: ch.to_string(),
        height_mm,
        spacing_mm: 0.0,
        kerning: false,
        layout: TextLayout::Line { curvature: 0.0 },
    };
    let Ok(placed) = layout(font, &spec) else {
        return Vec::new();
    };
    let rings: Vec<(Path, Vec<Vec2>, f64)> = placed
        .glyphs
        .into_iter()
        .flat_map(|g| g.rings)
        .filter_map(|ring| {
            let points: Vec<Vec2> = flatten(&ring, RING_TOLERANCE_MM)?
                .into_iter()
                .map(|v| v.point)
                .collect();
            let area = signed_area(&points);
            (area != 0.0).then_some((ring, points, area))
        })
        .collect();
    // The orientation of the largest ring is the one of the outer rings.
    let Some(sign) = rings
        .iter()
        .max_by(|a, b| a.2.abs().total_cmp(&b.2.abs()))
        .map(|r| r.2.signum())
    else {
        return Vec::new();
    };
    let (outers, holes): (Vec<_>, Vec<_>) = rings.into_iter().partition(|r| r.2.signum() == sign);
    let mut pieces: Vec<(f64, Shape, Vec<Contour>)> = outers
        .iter()
        .filter_map(|(path, _, area)| Some((area.abs(), path_to_shape(path)?, Vec::new())))
        .collect();
    for (path, points, _) in &holes {
        let Some(probe) = points.first() else {
            continue;
        };
        // The smallest outer ring around the hole.
        let owner = outers
            .iter()
            .enumerate()
            .filter(|(_, (_, outer, _))| inside(*probe, outer))
            .min_by(|a, b| a.1.2.abs().total_cmp(&b.1.2.abs()))
            .map(|(i, _)| i);
        if let (Some(i), Some(shape)) = (owner, path_to_shape(path))
            && let Some(piece) = pieces.get_mut(i)
        {
            piece.2.push(Contour {
                shape,
                role: ContourRole::Cut,
            });
        }
    }
    pieces.sort_by(|a, b| b.0.total_cmp(&a.0));
    pieces.into_iter().map(|(_, s, c)| (s, c)).collect()
}

/// Even-odd test of `p` against the polygon `ring`.
fn inside(p: Vec2, ring: &[Vec2]) -> bool {
    let mut odd = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if p.x < x {
                odd = !odd;
            }
        }
    }
    odd
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_text::BuiltinFont;

    #[test]
    fn a_path_becomes_the_same_shape_again() {
        let ellipse = Shape::ellipse(Vec2::new(1.0, 2.0), 5.0, 3.0);
        let path = ellipse.to_path().unwrap();
        let back = path_to_shape(&path).unwrap();
        assert_eq!(back.to_path().unwrap(), path);
        let square = Path::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(0.0, 4.0),
        ]);
        let shape = path_to_shape(&square).unwrap();
        assert_eq!(shape.nodes.len(), 4);
        assert!(shape.nodes.iter().all(|n| n.kind == NodeKind::Corner));
        assert!(path_to_shape(&Path::polygon(&[Vec2::ZERO, Vec2::new(1.0, 0.0)])).is_none());
    }

    #[test]
    fn letters_with_holes_have_cut_contours() {
        let font = Font::builtin(BuiltinFont::BebasNeue).unwrap();
        let a = glyph_shapes(&font, 'A', 40.0);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].1.len(), 1, "the counter of A");
        let b = glyph_shapes(&font, 'B', 40.0);
        assert_eq!(b[0].1.len(), 2, "the two counters of B");
        let i = glyph_shapes(&font, 'L', 40.0);
        assert!(i[0].1.is_empty());
        assert!(glyph_shapes(&font, ' ', 40.0).is_empty());
        for (shape, contours) in a.iter().chain(&b) {
            assert!(shape.to_path().is_some());
            assert!(contours.iter().all(|c| c.shape.closed));
        }
    }
}
