// SPDX-License-Identifier: AGPL-3.0-or-later

//! Text objects in the document (ADR 0019): the outlines of the letters in
//! the design, their groups, their stitches, and the shapes the editor can
//! change.
//!
//! # Contract
//!
//! - **Outline** ([`Outline`]): the glyphs of `ricuci_text::layout`, turned
//!   by the angle of the [`Placement`](crate::Placement) and moved to its
//!   origin, with their curves and flattened within [`AREA_TOLERANCE_MM`].
//!   It has at most [`crate::validate::MAX_FLATTENED_VERTICES`] vertices,
//!   counted before they are made, and no point beyond
//!   [`ricuci_stitch::MAX_COORDINATE_MM`]: past either,
//!   [`StitchError::TooLarge`].
//! - **Groups** ([`Group`]): the letters that touch or overlap (a script)
//!   are united, each letter read with the non-zero rule; the groups are in
//!   writing order, by their first letter. One boolean task of the budget of
//!   the caller ([`crate::stitching`]).
//! - **Cover** of a text: the pieces of its groups, one group after the
//!   other; none for [`TextStitch::Running`].
//! - **Stitches**: group by group. Satin: `satin_fill` on each piece, at the
//!   angle of the first letter of the group plus the angle of the text.
//!   Fill: `fill` on each piece, its angle plus the angle of the text.
//!   Running: `running` on each ring. Every run starts with a jump and has
//!   its ties; with `tie_letters`, a trim goes before a jump longer than
//!   [`DocSettings::trim_jump_mm`](crate::DocSettings::trim_jump_mm).
//! - A group of one letter whose rings do not cross keeps the curves of the
//!   font where rings are used (running stitch, conversion into shapes); the
//!   rings of a union are polygons, reduced within a tolerance.
//! - A text whose font is not in the [`FontLibrary`](crate::FontLibrary) has
//!   no outline and no cover, and its stitches are [`MISSING_FONT`].

use std::ops::Range;
use std::sync::Arc;

use ricuci_geom::{
    Area, BooleanError, FillRule, Path, Ring, Seg, Vec2, Vertex, Work, flatten, reduce_vertices,
    ring_from_path, signed_area, sin_cos_deg,
};
use ricuci_stitch::{FillParams, SatinFillParams, StitchError};
use ricuci_text::{Font, LayoutSpec, TextError, TextLayout, layout, layout_with_work};

use crate::area::{AREA_TOLERANCE_MM, TASK_UNITS};
use crate::command::Command;
use crate::document::{Document, MAX_KNOCKOUTS};
use crate::object::{
    Bounds, Contour, ContourRole, Node, NodeKind, Object, ObjectBody, ObjectId, Shape, StitchSpec,
    TextObject, TextStitch,
};
use crate::pick::segment_distance_squared;
use crate::stitching::{Budget, Cover, StitchCache, Stitched, chain_pieces};

/// Why a text has no stitches when its font is not in the library: the
/// check reads it (`Rule::MissingFont`).
pub const MISSING_FONT: StitchError = StitchError::InvalidParameter { name: "font" };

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
        let last = nodes.last_mut()?;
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
    pieces_of(measured(placed.glyphs.into_iter().flat_map(|g| g.rings)))
}

/// Each path with its polygon and signed area; those without area are left
/// out.
fn measured(paths: impl Iterator<Item = Path>) -> Vec<(Path, Vec<Vec2>, f64)> {
    paths
        .filter_map(|path| {
            let points: Vec<Vec2> = flatten(&path, RING_TOLERANCE_MM)?
                .into_iter()
                .map(|v| v.point)
                .collect();
            let area = signed_area(&points);
            (area != 0.0).then_some((path, points, area))
        })
        .collect()
}

/// The outer rings among `rings` (path, polygon, signed area) as shapes with
/// their holes as cut contours, the largest first.
fn pieces_of(rings: Vec<(Path, Vec<Vec2>, f64)>) -> Vec<(Shape, Vec<Contour>)> {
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

/// One letter of a text in the design.
#[derive(Clone, Debug)]
pub(crate) struct Letter {
    /// The closed outlines, with their curves.
    paths: Vec<Path>,
    /// The same outlines, flattened.
    rings: Vec<Ring>,
    pub(crate) bounds: Bounds,
    /// Rotation in the layout frame, degrees.
    angle_deg: f64,
}

/// The letters of a text in the design (module contract).
#[derive(Clone, Debug)]
pub(crate) struct Outline {
    pub(crate) letters: Vec<Letter>,
    /// Box of every letter; `None` without letters.
    pub(crate) bounds: Option<Bounds>,
    /// Characters the font does not have, in order.
    pub(crate) missing: Vec<char>,
    /// Vertices of the flattened outlines.
    pub(crate) vertices: usize,
}

/// Letters sewn together (module contract).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    /// Its pieces in the cover of the text.
    pub(crate) pieces: Range<usize>,
    /// The first letter, by place in the outline.
    first: usize,
    /// It is one letter, and the curves of the font bound its pieces.
    whole: bool,
}

/// Work of a vertex of a flattened outline, in the units of
/// [`ricuci_text::layout_with_work`].
const VERTEX_WORK: u64 = 16;

/// The outline of `text` written with `font`, and the work it took, an error
/// included: it depends on the text and the font only (ADR 0018).
pub(crate) fn outline(font: &Font, text: &TextObject) -> (Result<Outline, StitchError>, u64) {
    let spec = LayoutSpec {
        text: text.spec.text.clone(),
        height_mm: text.spec.height_mm,
        spacing_mm: text.spec.spacing_mm,
        kerning: text.spec.kerning,
        layout: text.spec.layout,
    };
    let (placed, work) = layout_with_work(font, &spec);
    let mut count = 0;
    let outline = placed
        .map_err(|error| match error {
            TextError::TooLarge => StitchError::TooLarge,
            TextError::InvalidParameter { name } => StitchError::InvalidParameter { name },
            _ => StitchError::EmptyGeometry,
        })
        .and_then(|placed| flattened(placed, text, &mut count));
    (outline, work + VERTEX_WORK * count as u64)
}

/// The outline of the letters `placed` of `text`; `count` gets its vertices,
/// counted before they are made.
fn flattened(
    placed: ricuci_text::Layout,
    text: &TextObject,
    count: &mut usize,
) -> Result<Outline, StitchError> {
    let (sin, cos) = sin_cos_deg(text.placement.angle_deg);
    let origin = text.placement.origin;
    let mut out = Outline {
        letters: Vec::with_capacity(placed.glyphs.len()),
        bounds: None,
        missing: placed.missing,
        vertices: 0,
    };
    for glyph in placed.glyphs {
        let mut paths = Vec::with_capacity(glyph.rings.len());
        let mut rings: Vec<Ring> = Vec::with_capacity(glyph.rings.len());
        for path in glyph.rings {
            let path = path.map(|p| p.rotated(sin, cos) + origin);
            if !within_range(&path) {
                return Err(StitchError::TooLarge);
            }
            crate::validate::count_path(&path, count).map_err(|_| StitchError::TooLarge)?;
            if let Some(ring) = ring_from_path(&path, AREA_TOLERANCE_MM) {
                out.vertices += ring.len();
                paths.push(path);
                rings.push(ring);
            }
        }
        let Some(bounds) = rings
            .iter()
            .flatten()
            .map(|&p| Bounds::point(p))
            .reduce(Bounds::union)
        else {
            continue;
        };
        out.bounds = Some(out.bounds.map_or(bounds, |b| b.union(bounds)));
        out.letters.push(Letter {
            paths,
            rings,
            bounds,
            angle_deg: glyph.angle_deg,
        });
    }
    Ok(out)
}

/// Every point of `path`, handles included, is in the range of the engine.
fn within_range(path: &Path) -> bool {
    let near = |p: Vec2| {
        p.x.abs() <= ricuci_stitch::MAX_COORDINATE_MM
            && p.y.abs() <= ricuci_stitch::MAX_COORDINATE_MM
    };
    near(path.start)
        && path.segs.iter().all(|seg| match *seg {
            Seg::Line(p) => near(p),
            Seg::Cubic(a, b, c) => near(a) && near(b) && near(c),
        })
}

impl Outline {
    /// The flattened closed outlines of every letter, in the design (mm,
    /// y up), letter by letter: what the editor draws as the outline.
    pub(crate) fn rings(&self) -> impl Iterator<Item = &Ring> {
        self.letters.iter().flat_map(|letter| letter.rings.iter())
    }

    /// The cover of the letters and their groups (module contract), charging
    /// `work`.
    pub(crate) fn groups_within(
        &self,
        work: &mut Work,
    ) -> Result<(Area, Vec<Group>), BooleanError> {
        let areas = self
            .letters
            .iter()
            .map(|letter| Area::from_rings_within(&letter.rings, FillRule::NonZero, work))
            .collect::<Result<Vec<_>, _>>()?;
        // The first letter of the group of each letter.
        let mut root: Vec<usize> = (0..areas.len()).collect();
        for b in 1..areas.len() {
            for a in 0..b {
                if root[a] == root[b]
                    || areas[a].is_empty()
                    || areas[b].is_empty()
                    || !boxes_touch(&self.letters[a].bounds, &self.letters[b].bounds)
                    || !areas[a].touches_or_overlaps_within(&areas[b], work)?
                {
                    continue;
                }
                let (low, high) = (root[a].min(root[b]), root[a].max(root[b]));
                for r in root.iter_mut().filter(|r| **r == high) {
                    *r = low;
                }
            }
        }
        let mut cover = Area::empty();
        let mut groups = Vec::new();
        for first in 0..areas.len() {
            if root[first] != first || areas[first].is_empty() {
                continue;
            }
            let members: Vec<Area> = (first..areas.len())
                .filter(|&i| root[i] == first)
                .map(|i| areas[i].clone())
                .collect();
            let (area, whole) = match members.as_slice() {
                [one] => (one.clone(), self.letters[first].bounds_simply(one)),
                _ => (Area::union_all_within(&members, work)?, false),
            };
            let start = cover.pieces.len();
            cover.pieces.extend(area.pieces);
            groups.push(Group {
                pieces: start..cover.pieces.len(),
                first,
                whole,
            });
        }
        Ok((cover, groups))
    }

    /// `point` is on a letter: within `tolerance` of an outline or, when
    /// `inside`, in a letter (non-zero rule).
    pub(crate) fn hit(&self, point: Vec2, tolerance: f64, inside: bool) -> bool {
        let margin = Vec2::new(tolerance, tolerance);
        self.letters.iter().any(|letter| {
            let near = Bounds {
                min: letter.bounds.min - margin,
                max: letter.bounds.max + margin,
            };
            if !near.contains(point) {
                return false;
            }
            let mut winding = 0i32;
            for ring in &letter.rings {
                for (i, &b) in ring.iter().enumerate() {
                    let a = ring[if i == 0 { ring.len() - 1 } else { i - 1 }];
                    if segment_distance_squared(point, a, b) <= tolerance * tolerance {
                        return true;
                    }
                    if (a.y > point.y) != (b.y > point.y)
                        && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
                    {
                        winding += if b.y > a.y { 1 } else { -1 };
                    }
                }
            }
            inside && winding != 0
        })
    }

    /// The rings of `group` as paths, those of a union reduced within
    /// `tolerance`.
    fn paths(&self, cover: &Area, group: &Group, tolerance: f64) -> Vec<Path> {
        if group.whole {
            return self.letters[group.first].paths.clone();
        }
        cover.pieces[group.pieces.clone()]
            .iter()
            .flat_map(|piece| std::iter::once(&piece.outer).chain(&piece.holes))
            .map(|ring| reduced(ring, tolerance))
            .collect()
    }
}

impl Letter {
    /// The rings of the letter are the boundary of `area`, its area: none
    /// crosses or covers another, so the curves can stand for it.
    fn bounds_simply(&self, area: &Area) -> bool {
        // The union of rings that cross is smaller or larger than the sum
        // of their signed areas.
        let sum: f64 = self.rings.iter().map(|r| signed_area(r)).sum();
        area.rings().count() == self.rings.len()
            && (sum.abs() - area.area()).abs() <= 1e-3 * area.area()
    }
}

fn boxes_touch(a: &Bounds, b: &Bounds) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// The polygon `ring` with fewer vertices: chords within `tolerance`.
fn reduced(ring: &Ring, tolerance: f64) -> Path {
    let mut vertices: Vec<Vertex> = ring
        .iter()
        .chain(ring.first())
        .map(|&point| Vertex { point, node: false })
        .collect();
    reduce_vertices(&mut vertices, tolerance);
    let mut points: Vec<Vec2> = ring.first().copied().into_iter().collect();
    points.extend(vertices.iter().skip(1).filter(|v| v.node).map(|v| v.point));
    // The last kept vertex is the first point again.
    points.pop();
    if points.len() < Shape::MIN_CLOSED_NODES {
        Path::polygon(ring)
    } else {
        Path::polygon(&points)
    }
}

/// Units of a stitch of a running text: made without a budget of its own.
const RUNNING_WORK: u64 = 40;

/// The stitches of `text`, from its outline and its cover (module
/// contract), within `units` of work, with the units they took:
/// [`BooleanError::TooComplex`] when they ran out.
pub(crate) fn stitches(
    text: &TextObject,
    outline: &Outline,
    cover: &Cover,
    trim_jump_mm: f64,
    units: u64,
) -> (Result<Stitched, BooleanError>, u64) {
    let mut left = units;
    let result = sewn(text, outline, cover, trim_jump_mm, &mut left);
    if left == 0 && result == Err(StitchError::TooLarge) {
        (Err(BooleanError::TooComplex), units)
    } else {
        (Ok(result), units - left)
    }
}

/// Takes `spent` from `left`; past it nothing is left.
fn charge(left: &mut u64, spent: u64) -> Result<(), StitchError> {
    let rest = left.checked_sub(spent);
    *left = rest.unwrap_or(0);
    rest.map(|_| ()).ok_or(StitchError::TooLarge)
}

fn sewn(
    text: &TextObject,
    outline: &Outline,
    cover: &Cover,
    trim_jump_mm: f64,
    left: &mut u64,
) -> Stitched {
    let turn = text.placement.angle_deg;
    let trim = text.spec.tie_letters.then_some(trim_jump_mm);
    let mut points = Vec::new();
    for group in &cover.groups {
        let pieces = &cover.area.pieces[group.pieces.clone()];
        let runs = match &text.stitch {
            TextStitch::Satin(p) => {
                let params = SatinFillParams {
                    angle_deg: p.angle_deg + outline.letters[group.first].angle_deg + turn,
                    ..*p
                };
                pieces
                    .iter()
                    .map(|piece| {
                        let (run, spent) =
                            ricuci_stitch::satin_fill_within(&piece.to_region(), &params, *left);
                        charge(left, spent)?;
                        run
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
            TextStitch::Fill(p) => {
                let params = turned_fill(p, turn);
                pieces
                    .iter()
                    .map(|piece| {
                        let (run, spent) =
                            ricuci_stitch::fill_within(&piece.to_region(), &params, *left);
                        charge(left, spent)?;
                        run
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
            TextStitch::Running(p) => outline
                .paths(&cover.area, group, p.curve_tolerance)
                .iter()
                .map(|path| {
                    let run = ricuci_stitch::running(path, p)?;
                    charge(left, RUNNING_WORK * run.len() as u64)?;
                    Ok(run)
                })
                .collect::<Result<Vec<_>, _>>()?,
        };
        // The nearest piece next: every piece is compared with the others.
        charge(left, (runs.len() as u64).saturating_pow(2))?;
        chain_pieces(&mut points, runs, trim)?;
    }
    if points.is_empty() {
        return Err(StitchError::EmptyGeometry);
    }
    Ok(Arc::from(points))
}

/// A fill turned with its text: the angle stays in [0, 180).
fn turned_fill(params: &FillParams, turn_deg: f64) -> FillParams {
    if turn_deg == 0.0 {
        return *params;
    }
    // A sum a hair below zero may round up to 180.
    let angle = (params.angle_deg + turn_deg.rem_euclid(180.0)).rem_euclid(180.0);
    FillParams {
        angle_deg: if angle < 180.0 { angle } else { 0.0 },
        ..*params
    }
}

/// «Converti in forme» (ADR 0019, point 9): the command that takes the text
/// `id` out and puts shapes in its place in the sewing order, with its
/// thread and its name followed by a number:
///
/// - satin and fill: a fill for each group of letters, with the density, the
///   underlay and the pull compensation of the text. The largest piece is
///   the shape, the others (the dot of an «i») are `Add` contours, the holes
///   `Cut` contours. A piece inside a hole of the group (the «c» of «©») is
///   a fill of its own: a cut would take it away;
/// - running stitch: a closed line for each ring.
///
/// The fills that the text knocked out are knocked out by its fills instead
/// (up to [`MAX_KNOCKOUTS`]). `None` when `id` is not a text or has no
/// letters to convert (font missing, spaces only, limits of the geometry).
#[must_use]
pub fn to_shapes(cache: &mut StitchCache, doc: &Document, id: ObjectId) -> Option<Command> {
    let index = doc.index_of(id)?;
    let object = &doc.objects[index];
    let ObjectBody::Text(text) = &object.body else {
        return None;
    };
    // Alone, whatever the budget of the texts of the document says.
    let outline = cache.outline_alone(object)?.ok()?;
    let cover = cache
        .letters_of(object, Some(&outline), &mut Budget::new(TASK_UNITS))
        .ok()?
        .ok()??;
    let mut bodies: Vec<ObjectBody> = Vec::new();
    for group in &cover.groups {
        let paths = outline.paths(&cover.area, group, RING_TOLERANCE_MM);
        let fill = match &text.stitch {
            TextStitch::Running(p) => {
                bodies.extend(
                    paths
                        .iter()
                        .filter_map(path_to_shape)
                        .map(|shape| ObjectBody::shape(shape, StitchSpec::Running(*p))),
                );
                continue;
            }
            TextStitch::Fill(p) => turned_fill(p, text.placement.angle_deg),
            TextStitch::Satin(p) => FillParams {
                density: p.density,
                underlay: p.underlay,
                pull_comp: p.pull_comp,
                ..FillParams::default()
            },
        };
        for (shape, contours) in joined(pieces_of(measured(paths.into_iter()))) {
            bodies.push(ObjectBody::Shape {
                shape,
                stitch: StitchSpec::Fill(fill),
                contours,
                knockouts: Vec::new(),
            });
        }
    }
    let ids = doc.new_ids(bodies.len());
    if bodies.is_empty() || ids.len() != bodies.len() {
        return None;
    }
    let objects = bodies
        .into_iter()
        .zip(&ids)
        .enumerate()
        .map(|(i, (body, &id))| Object {
            id,
            name: format!("{} {}", object.name, i + 1),
            thread: object.thread.clone(),
            body,
        })
        .collect();
    let mut commands = vec![
        Command::RemoveObjects { ids: vec![id] },
        Command::AddObjects { index, objects },
    ];
    let covers = !matches!(text.stitch, TextStitch::Running(_));
    for fill in &doc.objects {
        let ObjectBody::Shape { knockouts, .. } = &fill.body else {
            continue;
        };
        if !knockouts.contains(&id) {
            continue;
        }
        let mut next: Vec<ObjectId> = knockouts.iter().copied().filter(|k| *k != id).collect();
        if covers {
            let room = MAX_KNOCKOUTS.saturating_sub(next.len());
            next.extend(ids.iter().take(room));
        }
        commands.push(Command::SetKnockouts {
            id: fill.id,
            knockouts: next,
        });
    }
    Some(Command::Batch(commands))
}

/// The pieces of one group (the largest first) in as few fills as their cuts
/// allow: a piece joins a fill as an `Add` contour unless one of them is in a
/// hole of the other.
fn joined(pieces: Vec<(Shape, Vec<Contour>)>) -> Vec<(Shape, Vec<Contour>)> {
    /// A fill with the polygons of its added pieces and of its holes.
    struct Fill {
        shape: Shape,
        contours: Vec<Contour>,
        added: Vec<Vec<Vec2>>,
        holes: Vec<Vec<Vec2>>,
    }
    let polygon = |shape: &Shape| -> Vec<Vec2> {
        shape
            .to_path()
            .and_then(|path| flatten(&path, RING_TOLERANCE_MM))
            .map(|vertices| vertices.into_iter().map(|v| v.point).collect())
            .unwrap_or_default()
    };
    let in_any = |ring: &[Vec2], holes: &[Vec<Vec2>]| {
        ring.first()
            .is_some_and(|&p| holes.iter().any(|hole| inside(p, hole)))
    };
    let mut fills: Vec<Fill> = Vec::new();
    for (shape, contours) in pieces {
        let outer = polygon(&shape);
        let holes: Vec<Vec<Vec2>> = contours.iter().map(|c| polygon(&c.shape)).collect();
        let place = fills.iter_mut().find(|fill| {
            !in_any(&outer, &fill.holes) && !fill.added.iter().any(|a| in_any(a, &holes))
        });
        if let Some(fill) = place {
            fill.contours.push(Contour {
                shape,
                role: ContourRole::Add,
            });
            fill.contours.extend(contours);
            fill.added.push(outer);
            fill.holes.extend(holes);
        } else {
            fills.push(Fill {
                shape,
                contours,
                added: vec![outer],
                holes,
            });
        }
    }
    fills.into_iter().map(|f| (f.shape, f.contours)).collect()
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
