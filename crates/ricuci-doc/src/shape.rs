// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shapes: from nodes to paths, and the shapes of the Shapes tool
//! (ADR 0013, point 3).
//!
//! # Rules
//!
//! - **Tangent of an Auto node**: `(next − previous) / 6`. On an open shape
//!   the first and last node use themselves in place of the missing
//!   neighbour. The handle out is `+tangent`, the handle in `−tangent`.
//! - **Corner**: no handle of its own (zero).
//! - **Curve**: the user's handles, relative to the node.
//! - A segment whose two facing handles are both zero is a straight
//!   [`Seg::Line`]; otherwise a [`Seg::Cubic`] with control points
//!   `a + handle_out(a)` and `b + handle_in(b)`.
//! - Only `+ − × ÷` (ADR 0010): the same shape gives the same path on every
//!   platform.
//!
//! [`Seg::Line`]: ricuci_geom::Seg::Line
//! [`Seg::Cubic`]: ricuci_geom::Seg::Cubic

use ricuci_geom::{KAPPA, Path, Seg, Vec2, sin_cos_deg};

use crate::object::{Node, NodeKind, Shape};

impl Shape {
    /// Smallest number of nodes of an open shape.
    pub const MIN_OPEN_NODES: usize = 2;
    /// Smallest number of nodes of a closed shape.
    pub const MIN_CLOSED_NODES: usize = 3;
    /// Fewest corners of [`Self::polygon`].
    pub const MIN_POLYGON_SIDES: u8 = 3;
    /// Most corners of [`Self::polygon`].
    pub const MAX_POLYGON_SIDES: u8 = 12;

    /// The path of the shape; `None` with too few nodes
    /// ([`Self::MIN_OPEN_NODES`], [`Self::MIN_CLOSED_NODES`]).
    #[must_use]
    pub fn to_path(&self) -> Option<Path> {
        let n = self.nodes.len();
        let min = if self.closed {
            Self::MIN_CLOSED_NODES
        } else {
            Self::MIN_OPEN_NODES
        };
        if n < min {
            return None;
        }
        let handles: Vec<(Vec2, Vec2)> = (0..n).filter_map(|i| self.handles(i)).collect();
        let segments = if self.closed { n } else { n - 1 };
        let mut segs = Vec::with_capacity(segments);
        for i in 0..segments {
            let j = (i + 1) % n;
            let (a, b) = (self.nodes[i].pos, self.nodes[j].pos);
            let (out, inn) = (handles[i].1, handles[j].0);
            let straight = out == Vec2::ZERO && inn == Vec2::ZERO;
            // The closing segment of a closed path is implicit when straight.
            if straight && self.closed && j == 0 {
                continue;
            }
            segs.push(if straight {
                Seg::Line(b)
            } else {
                Seg::Cubic(a + out, b + inn, b)
            });
        }
        Some(Path {
            start: self.nodes[0].pos,
            segs,
            closed: self.closed,
        })
    }

    /// The curve of the shape as a polyline within `tolerance` mm (closed
    /// shapes end on their first point): what the editor draws as the outline.
    /// `None` with too few nodes, a non-finite node or a tolerance that is not
    /// greater than zero.
    #[must_use]
    pub fn outline(&self, tolerance: f64) -> Option<Vec<Vec2>> {
        let path = self.to_path()?;
        let vertices = ricuci_geom::flatten(&path, tolerance)?;
        Some(vertices.into_iter().map(|v| v.point).collect())
    }

    /// The handles (towards the previous node, towards the next node) that
    /// [`Self::to_path`] uses at node `index`, relative to the node: the
    /// computed tangent of an Auto node, zero for a Corner, the user's for a
    /// Curve. `None` for an index out of range.
    #[must_use]
    pub fn handles(&self, index: usize) -> Option<(Vec2, Vec2)> {
        let node = self.nodes.get(index)?;
        Some(match node.kind {
            NodeKind::Corner => (Vec2::ZERO, Vec2::ZERO),
            NodeKind::Curve {
                handle_in,
                handle_out,
            } => (handle_in, handle_out),
            NodeKind::Auto => {
                let n = self.nodes.len();
                let (previous, next) = if self.closed {
                    (
                        self.nodes[(index + n - 1) % n].pos,
                        self.nodes[(index + 1) % n].pos,
                    )
                } else {
                    (
                        index.checked_sub(1).map_or(node.pos, |i| self.nodes[i].pos),
                        self.nodes.get(index + 1).map_or(node.pos, |next| next.pos),
                    )
                };
                let t = (next - previous) / 6.0;
                (-t, t)
            }
        })
    }

    /// Axis-aligned rectangle from `min` to `max`: four Corner nodes, closed,
    /// in the order of [`Path::rect`] (bottom-left, top-left, top-right,
    /// bottom-right), so that `to_path` equals `Path::rect(min, max)`.
    #[must_use]
    pub fn rect(min: Vec2, max: Vec2) -> Self {
        let corner = |p| Node::new(p, NodeKind::Corner);
        Self {
            nodes: vec![
                corner(min),
                corner(Vec2::new(min.x, max.y)),
                corner(max),
                corner(Vec2::new(max.x, min.y)),
            ],
            closed: true,
        }
    }

    /// Ellipse with axes parallel to x and y: four Curve nodes with the
    /// handles of [`ricuci_geom::KAPPA`], closed, in the order of
    /// [`Path::ellipse`] (left, top, right, bottom), so that `to_path` equals
    /// `Path::ellipse(center, rx, ry)`.
    #[must_use]
    pub fn ellipse(center: Vec2, rx: f64, ry: f64) -> Self {
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        let curve = |pos, handle_in, handle_out| {
            Node::new(
                pos,
                NodeKind::Curve {
                    handle_in,
                    handle_out,
                },
            )
        };
        let c = center;
        Self {
            nodes: vec![
                curve(
                    Vec2::new(c.x - rx, c.y),
                    Vec2::new(0.0, -ky),
                    Vec2::new(0.0, ky),
                ),
                curve(
                    Vec2::new(c.x, c.y + ry),
                    Vec2::new(-kx, 0.0),
                    Vec2::new(kx, 0.0),
                ),
                curve(
                    Vec2::new(c.x + rx, c.y),
                    Vec2::new(0.0, ky),
                    Vec2::new(0.0, -ky),
                ),
                curve(
                    Vec2::new(c.x, c.y - ry),
                    Vec2::new(kx, 0.0),
                    Vec2::new(-kx, 0.0),
                ),
            ],
            closed: true,
        }
    }

    /// Regular convex polygon with `sides` corners (clamped to 3–12) inscribed
    /// in the ellipse of radii `rx`, `ry`, the first corner at the top,
    /// clockwise in the user view; angles with
    /// [`ricuci_geom::sin_cos_deg`].
    #[must_use]
    pub fn polygon(center: Vec2, rx: f64, ry: f64, sides: u8) -> Self {
        let sides = sides.clamp(Self::MIN_POLYGON_SIDES, Self::MAX_POLYGON_SIDES);
        let step = 360.0 / f64::from(sides);
        let nodes = (0..sides)
            .map(|i| {
                let (sin, cos) = sin_cos_deg(90.0 - step * f64::from(i));
                Node::new(
                    Vec2::new(center.x + rx * cos, center.y + ry * sin),
                    NodeKind::Corner,
                )
            })
            .collect();
        Self {
            nodes,
            closed: true,
        }
    }

    /// Fewest points of [`Self::star`].
    pub const MIN_STAR_POINTS: u8 = 3;
    /// Most points of [`Self::star`].
    pub const MAX_STAR_POINTS: u8 = 12;

    /// Heart inscribed in the box of half-sides `rx`, `ry` around `center`:
    /// six Curve nodes, closed, from the bottom tip, clockwise in the user
    /// view, with a notch at the top. Our own drawing (ADR 0002).
    #[must_use]
    pub fn heart(center: Vec2, rx: f64, ry: f64) -> Self {
        // The drawing spans 50 × 45 units around the origin.
        let (sx, sy) = (rx / 25.0, ry / 22.5);
        let at = |x: f64, y: f64| Vec2::new(center.x + x * sx, center.y + y * sy);
        let rel = |x: f64, y: f64| Vec2::new(x * sx, y * sy);
        let curve = |pos, handle_in, handle_out| {
            Node::new(
                pos,
                NodeKind::Curve {
                    handle_in,
                    handle_out,
                },
            )
        };
        Self {
            nodes: vec![
                curve(at(0.0, -22.0), rel(10.0, 10.0), rel(-10.0, 10.0)),
                curve(at(-25.0, 10.0), rel(0.0, -12.0), rel(0.0, 10.0)),
                curve(at(-8.0, 22.0), rel(-7.0, 2.0), rel(5.0, -1.0)),
                curve(at(0.0, 14.0), rel(0.0, 3.0), rel(0.0, 3.0)),
                curve(at(8.0, 22.0), rel(-5.0, -1.0), rel(7.0, 2.0)),
                curve(at(25.0, 10.0), rel(0.0, 10.0), rel(0.0, -12.0)),
            ],
            closed: true,
        }
    }

    /// Shield inscribed in the box of half-sides `rx`, `ry` around `center`,
    /// for the frame of a monogram (ADR 0019): flat top, straight sides
    /// that curve into a point at the bottom. Five nodes, closed, clockwise
    /// in the user view, from the top-left corner. Our own drawing
    /// (ADR 0002).
    #[must_use]
    pub fn shield(center: Vec2, rx: f64, ry: f64) -> Self {
        // The drawing spans 50 × 60 units around the origin.
        let (sx, sy) = (rx / 25.0, ry / 30.0);
        let at = |x: f64, y: f64| Vec2::new(center.x + x * sx, center.y + y * sy);
        let rel = |x: f64, y: f64| Vec2::new(x * sx, y * sy);
        let curve = |pos, handle_in, handle_out| {
            Node::new(
                pos,
                NodeKind::Curve {
                    handle_in,
                    handle_out,
                },
            )
        };
        Self {
            nodes: vec![
                Node::new(at(-25.0, 30.0), NodeKind::Corner),
                Node::new(at(25.0, 30.0), NodeKind::Corner),
                curve(at(25.0, 5.0), rel(0.0, 10.0), rel(0.0, -14.0)),
                Node::new(at(0.0, -30.0), NodeKind::Corner),
                curve(at(-25.0, 5.0), rel(0.0, -14.0), rel(0.0, 10.0)),
            ],
            closed: true,
        }
    }

    /// Two laurel branches around the box of half-sides `rx`, `ry` (frame
    /// «Foglie» of a monogram, ADR 0019): first the two branches (open, Auto
    /// nodes on the ellipse of radii `rx`, `ry`, left then right), then five
    /// almond leaves on each branch (closed: base and tip Corner, two Auto
    /// sides), left then right, from the bottom. Angles with [`ricuci_geom::sin_cos_deg`]. Our
    /// own drawing (ADR 0002).
    #[must_use]
    pub fn laurel(center: Vec2, rx: f64, ry: f64) -> Vec<Self> {
        const BRANCH_DEG: [f64; 3] = [-75.0, -10.0, 55.0];
        const LEAF_DEG: [f64; 5] = [-62.0, -36.0, -10.0, 16.0, 42.0];
        let on = |side: f64, deg: f64| {
            let (sin, cos) = sin_cos_deg(deg);
            Vec2::new(center.x + side * rx * cos, center.y + ry * sin)
        };
        let mut out = Vec::with_capacity(12);
        for side in [-1.0, 1.0] {
            out.push(Self {
                nodes: BRANCH_DEG
                    .iter()
                    .map(|&deg| Node::new(on(side, deg), NodeKind::Auto))
                    .collect(),
                closed: false,
            });
        }
        let length = 0.3 * ry.abs().max(rx.abs());
        for side in [-1.0, 1.0] {
            for deg in LEAF_DEG {
                let (sin, cos) = sin_cos_deg(deg);
                let base = on(side, deg);
                // Up along the branch, and away from the centre.
                let tangent = Vec2::new(-side * rx * sin, ry * cos);
                let normal = Vec2::new(side * ry * cos, rx * sin);
                let (Some(t), Some(n)) = (tangent.normalized(), normal.normalized()) else {
                    continue;
                };
                let Some(dir) = (t + n).normalized() else {
                    continue;
                };
                let across = dir.perp() * (0.18 * length);
                let middle = base + dir * (0.5 * length);
                out.push(Self {
                    nodes: vec![
                        Node::new(base, NodeKind::Corner),
                        Node::new(middle + across, NodeKind::Auto),
                        Node::new(base + dir * length, NodeKind::Corner),
                        Node::new(middle - across, NodeKind::Auto),
                    ],
                    closed: true,
                });
            }
        }
        out
    }

    /// Star with `points` tips (clamped to 3–12) inscribed in the ellipse of
    /// radii `rx`, `ry`; the inner corners at `inner` (clamped to 0.1–0.95)
    /// of the radii. Corner nodes, the first tip at the top, clockwise in the
    /// user view; angles with [`ricuci_geom::sin_cos_deg`].
    #[must_use]
    pub fn star(center: Vec2, rx: f64, ry: f64, points: u8, inner: f64) -> Self {
        let points = points.clamp(Self::MIN_STAR_POINTS, Self::MAX_STAR_POINTS);
        let inner = if inner.is_finite() {
            inner.clamp(0.1, 0.95)
        } else {
            0.4
        };
        let step = 180.0 / f64::from(points);
        let nodes = (0..2 * points)
            .map(|i| {
                let (sin, cos) = sin_cos_deg(90.0 - step * f64::from(i));
                let k = if i % 2 == 0 { 1.0 } else { inner };
                Node::new(
                    Vec2::new(center.x + rx * k * cos, center.y + ry * k * sin),
                    NodeKind::Corner,
                )
            })
            .collect();
        Self {
            nodes,
            closed: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heart_and_star_are_closed_and_fit_their_box() {
        let heart = Shape::heart(Vec2::new(10.0, 0.0), 25.0, 22.5);
        assert!(heart.closed);
        assert_eq!(heart.nodes.len(), 6);
        assert_eq!(heart.nodes[0].pos, Vec2::new(10.0, -22.0));
        let outline = heart.outline(0.01).unwrap();
        for p in &outline {
            assert!((p.x - 10.0).abs() <= 25.0 + 1e-9, "{p:?}");
            assert!(p.y.abs() <= 22.5 + 1e-9, "{p:?}");
        }
        let star = Shape::star(Vec2::ZERO, 20.0, 20.0, 5, 0.4);
        assert_eq!(star.nodes.len(), 10);
        assert_eq!(star.nodes[0].pos, Vec2::new(0.0, 20.0));
        assert!((star.nodes[1].pos.length() - 8.0).abs() < 1e-12);
        assert_eq!(Shape::star(Vec2::ZERO, 1.0, 1.0, 40, 0.5).nodes.len(), 24);
    }

    #[test]
    fn rect_and_ellipse_give_the_paths_of_the_geometry() {
        let (min, max) = (Vec2::new(-35.0, 5.0), Vec2::new(-5.0, 25.0));
        assert_eq!(Shape::rect(min, max).to_path(), Some(Path::rect(min, max)));
        let c = Vec2::new(20.0, 15.0);
        assert_eq!(
            Shape::ellipse(c, 15.0, 10.0).to_path(),
            Some(Path::ellipse(c, 15.0, 10.0))
        );
    }

    #[test]
    fn auto_nodes_get_a_sixth_of_their_neighbours() {
        let auto = |x, y| Node::new(Vec2::new(x, y), NodeKind::Auto);
        let open = Shape {
            nodes: vec![auto(0.0, 0.0), auto(6.0, 6.0), auto(12.0, 0.0)],
            closed: false,
        };
        // First node: (next − itself) / 6.
        assert_eq!(
            open.handles(0),
            Some((Vec2::new(-1.0, -1.0), Vec2::new(1.0, 1.0)))
        );
        // Middle node: (next − previous) / 6.
        assert_eq!(
            open.handles(1),
            Some((Vec2::new(-2.0, 0.0), Vec2::new(2.0, 0.0)))
        );
        assert_eq!(open.handles(3), None);
        let path = open.to_path().unwrap();
        assert_eq!(path.segs.len(), 2);
        assert_eq!(
            path.segs[0],
            Seg::Cubic(
                Vec2::new(1.0, 1.0),
                Vec2::new(4.0, 6.0),
                Vec2::new(6.0, 6.0)
            )
        );

        let closed = Shape {
            closed: true,
            ..open
        };
        // The closing segment is curved: it is written.
        assert_eq!(closed.to_path().unwrap().segs.len(), 3);
        // First node of a closed shape: (second − last) / 6.
        assert_eq!(
            closed.handles(0),
            Some((Vec2::new(1.0, -1.0), Vec2::new(-1.0, 1.0)))
        );
    }

    #[test]
    fn the_outline_of_a_rectangle_is_closed() {
        let outline = Shape::rect(Vec2::ZERO, Vec2::new(4.0, 2.0))
            .outline(0.1)
            .unwrap();
        assert_eq!(outline.len(), 5);
        assert_eq!(outline.first(), outline.last());
        assert_eq!(Shape::default().outline(0.1), None);
        assert_eq!(
            Shape::rect(Vec2::ZERO, Vec2::new(4.0, 2.0)).outline(0.0),
            None
        );
    }

    #[test]
    fn too_few_nodes_give_no_path() {
        let corner = |x| Node::new(Vec2::new(x, 0.0), NodeKind::Corner);
        let one = Shape {
            nodes: vec![corner(0.0)],
            closed: false,
        };
        assert_eq!(one.to_path(), None);
        let two = Shape {
            nodes: vec![corner(0.0), corner(1.0)],
            closed: true,
        };
        assert_eq!(two.to_path(), None);
        assert!(
            Shape {
                closed: false,
                ..two
            }
            .to_path()
            .is_some()
        );
    }

    #[test]
    fn polygons_start_at_the_top_and_clamp_their_sides() {
        let square = Shape::polygon(Vec2::ZERO, 10.0, 10.0, 4);
        let points: Vec<Vec2> = square.nodes.iter().map(|n| n.pos).collect();
        assert_eq!(
            points,
            [
                Vec2::new(0.0, 10.0),
                Vec2::new(10.0, 0.0),
                Vec2::new(0.0, -10.0),
                Vec2::new(-10.0, 0.0)
            ]
        );
        assert_eq!(Shape::polygon(Vec2::ZERO, 1.0, 1.0, 1).nodes.len(), 3);
        assert_eq!(Shape::polygon(Vec2::ZERO, 1.0, 1.0, 40).nodes.len(), 12);
    }

    #[test]
    fn monogram_frames_are_valid_and_symmetric() {
        let c = Vec2::new(3.0, -2.0);
        let shield = Shape::shield(c, 25.0, 30.0);
        assert!(shield.closed && shield.nodes.len() == 5);
        assert!(shield.to_path().is_some());
        let laurel = Shape::laurel(c, 40.0, 30.0);
        assert_eq!(laurel.len(), 12);
        assert!(!laurel[0].closed && !laurel[1].closed);
        for leaf in &laurel[2..] {
            assert!(leaf.closed && leaf.to_path().is_some());
        }
        // Left leaf k mirrors right leaf k around the centre.
        for k in 0..5 {
            let left = laurel[2 + k].nodes[2].pos;
            let right = laurel[7 + k].nodes[2].pos;
            assert!(((left.x - c.x) + (right.x - c.x)).abs() < 1e-9);
            assert!((left.y - right.y).abs() < 1e-9);
        }
    }
}
