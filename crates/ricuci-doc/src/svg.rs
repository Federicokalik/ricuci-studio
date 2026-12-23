// SPDX-License-Identifier: AGPL-3.0-or-later

//! Import of SVG files (ADR 0030).
//!
//! [`import`] reads the bytes of an SVG file with `usvg` (without text, fonts
//! or external files) and gives document objects:
//! - filled shapes become fills, with their holes;
//! - strokes become running stitch below [`SvgOptions::satin_from_mm`] of
//!   width, satin columns from it;
//! - colours become the nearest of [`SvgOptions::palette`] (owned threads
//!   first, then the library), or stay as they are when it is empty;
//! - units become millimetres (96 dpi for `px`), y up (ADR 0006), the design
//!   centred on the origin;
//! - texts and images are skipped with a [`SvgWarning`];
//! - markers, masks, filters and clip paths are ignored: they are removed
//!   before `usvg` can expand them (module `clean`).
//!
//! Rules: no I/O (no file or network access for `href`s), limits on bytes,
//! elements and vertices, the work budget (ADR 0018); deterministic.

mod clean;

use crate::object::Object;
use std::collections::HashMap;
use std::fmt;

/// Largest SVG file, bytes.
pub const MAX_SVG_BYTES: usize = 16 * 1024 * 1024;
/// Most elements kept from a file.
pub const MAX_ELEMENTS: usize = 20_000;
/// Most vertices of one imported shape after flattening.
pub const MAX_SHAPE_VERTICES: usize = 100_000;

/// How to import.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgOptions {
    /// Threads to choose from, `0xRRGGBB`, in order of preference; empty
    /// keeps the colours of the file.
    pub palette: Vec<u32>,
    /// Stroke width from which a stroke becomes a satin column, mm.
    pub satin_from_mm: f64,
    /// Largest distance of the flattened curves from the real ones, mm.
    pub tolerance_mm: f64,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            palette: Vec::new(),
            satin_from_mm: 1.0,
            tolerance_mm: 0.05,
        }
    }
}

/// Something of the file that was not imported as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgWarning {
    /// Texts skipped (convert them to paths in the program of origin).
    TextSkipped(usize),
    /// Raster images skipped.
    ImageSkipped(usize),
    /// Elements beyond [`MAX_ELEMENTS`] skipped.
    TooManyElements(usize),
    /// Shapes skipped because they have more than [`MAX_SHAPE_VERTICES`]
    /// vertices or no area.
    ShapeSkipped(usize),
    /// Gradients and patterns sewn with one colour.
    PaintSimplified(usize),
    /// Elements that lost their markers, for example the tips of arrows.
    MarkersSkipped(usize),
    /// Shapes with more nodes than an object holds
    /// ([`crate::MAX_OBJECT_NODES`]), simplified within a small tolerance.
    ShapeSimplified(usize),
}

/// The result of an import.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgImport {
    /// The objects, in drawing order, with ids from 1: the caller renumbers
    /// them from `Document::next_id` before adding them.
    pub objects: Vec<Object>,
    /// Width and height of the design, mm.
    pub size_mm: (f64, f64),
    /// What was not imported as it is.
    pub warnings: Vec<SvgWarning>,
}

/// Why an SVG file cannot be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SvgError {
    /// Larger than [`MAX_SVG_BYTES`].
    TooLarge,
    /// Not an SVG file, or malformed: the parser's message, in English.
    Parse(String),
    /// Nothing to sew.
    Empty,
    /// The import needs more work than the budget (ADR 0018).
    TooMuchWork,
    /// Placeholder of the P9 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the SVG file is too large"),
            Self::Parse(m) => write!(f, "the SVG file cannot be read: {m}"),
            Self::Empty => f.write_str("the SVG file has nothing to sew"),
            Self::TooMuchWork => f.write_str("the SVG file needs too much work"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for SvgError {}

/// The objects of the SVG file `bytes`.
///
/// # Errors
///
/// [`SvgError`] for a file too large, unreadable, empty or too heavy.
pub fn import(bytes: &[u8], options: &SvgOptions) -> Result<SvgImport, SvgError> {
    if bytes.len() > MAX_SVG_BYTES {
        return Err(SvgError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|e| SvgError::Parse(e.to_string()))?;
    let xml = usvg::roxmltree::Document::parse(text).map_err(|e| SvgError::Parse(e.to_string()))?;
    clean::check_references(&xml)?;
    let texts = xml.descendants().filter(|n| n.has_tag_name("text")).count();
    let images = xml
        .descendants()
        .filter(|n| n.has_tag_name("image"))
        .count();
    let markers = clean::count_markers(&xml);
    let cleaned = clean::Cleaned::new(text, &xml);
    let tree = if cleaned.is_unchanged() {
        convert(&xml)?
    } else {
        let colours = if cleaned.has_patterns() {
            pattern_colours(&cleaned)?
        } else {
            Vec::new()
        };
        drop(xml);
        parse(&cleaned.document(&colours))?
    };
    let origin = tree.root().abs_bounding_box().map_or(Vec2::ZERO, |b| {
        Vec2::new(
            (f64::from(b.x()) + f64::from(b.width()) / 2.0) * MM_PER_PX,
            -(f64::from(b.y()) + f64::from(b.height()) / 2.0) * MM_PER_PX,
        )
    });
    let mut state = Importer::new(options, origin);
    state.walk(tree.root())?;
    if state.objects.is_empty() {
        return Err(SvgError::Empty);
    }
    if texts > 0 {
        state.warnings.push(SvgWarning::TextSkipped(texts));
    }
    if images > 0 {
        state.warnings.push(SvgWarning::ImageSkipped(images));
    }
    if markers > 0 {
        state.warnings.push(SvgWarning::MarkersSkipped(markers));
    }
    state.finish()
}

use crate::machine::Thread;
use crate::object::{
    Contour, ContourRole, Node, NodeKind, ObjectBody, ObjectId, Shape, StitchSpec,
};
use ricuci_geom::Vec2;
use ricuci_stitch::{FillParams, RunningParams, SatinParams};
use usvg::tiny_skia_path::{PathSegment, Point};

const MM_PER_PX: f64 = 25.4 / 96.0;
const IMPORT_WORK: usize = 10_000_000;

fn convert(xml: &usvg::roxmltree::Document<'_>) -> Result<usvg::Tree, SvgError> {
    let resolver = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let options = usvg::Options {
        max_depth: 64,
        ..usvg::Options::default()
    };
    usvg::Tree::from_xmltree(xml, &options, &resolver).map_err(|e| SvgError::Parse(e.to_string()))
}

fn parse(text: &str) -> Result<usvg::Tree, SvgError> {
    let xml = usvg::roxmltree::Document::parse(text).map_err(|e| SvgError::Parse(e.to_string()))?;
    convert(&xml)
}

/// The colour of each pattern of `cleaned`, `0xRRGGBB`; `None` for a pattern
/// that paints nothing.
fn pattern_colours(cleaned: &clean::Cleaned<'_>) -> Result<Vec<Option<u32>>, SvgError> {
    let tree = parse(&cleaned.probe())?;
    let mut colours = Vec::new();
    for node in Nodes::new(tree.root()) {
        if let usvg::Node::Path(path) = node
            && let Some(number) = cleaned.probe_number(path.id())
        {
            if colours.len() <= number {
                colours.resize(number + 1, None);
            }
            if let Some(usvg::Paint::Pattern(p)) = path.fill().map(usvg::Fill::paint) {
                let colour = first_pattern_color(p.root()).unwrap_or_else(usvg::Color::black);
                colours[number] = Some(rgb(colour));
            }
        }
    }
    Ok(colours)
}

/// The nodes under a group in drawing order, each group before its content;
/// no recursion, whatever the depth.
struct Nodes<'a> {
    stack: Vec<std::slice::Iter<'a, usvg::Node>>,
}

impl<'a> Nodes<'a> {
    fn new(group: &'a usvg::Group) -> Self {
        Self {
            stack: vec![group.children().iter()],
        }
    }
}

impl<'a> Iterator for Nodes<'a> {
    type Item = &'a usvg::Node;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            match self.stack.last_mut()?.next() {
                Some(node) => {
                    if let usvg::Node::Group(group) = node {
                        self.stack.push(group.children().iter());
                    }
                    return Some(node);
                }
                None => {
                    self.stack.pop();
                }
            }
        }
    }
}

fn rgb(color: usvg::Color) -> u32 {
    (u32::from(color.red) << 16) | (u32::from(color.green) << 8) | u32::from(color.blue)
}

struct Importer<'a> {
    options: &'a SvgOptions,
    /// The palette in CIELAB, and the thread of each colour already seen.
    palette: Vec<ricuci_threads::Lab>,
    threads: HashMap<u32, u32>,
    objects: Vec<Object>,
    warnings: Vec<SvgWarning>,
    work: usize,
    skipped: usize,
    extra: usize,
    simplified: usize,
    fitted: usize,
    origin: Vec2,
}

impl<'a> Importer<'a> {
    fn new(options: &'a SvgOptions, origin: Vec2) -> Self {
        Self {
            options,
            palette: options
                .palette
                .iter()
                .map(|c| ricuci_threads::lab(*c))
                .collect(),
            threads: HashMap::new(),
            objects: Vec::new(),
            warnings: Vec::new(),
            work: IMPORT_WORK,
            skipped: 0,
            fitted: 0,
            extra: 0,
            simplified: 0,
            origin,
        }
    }
    fn charge(&mut self, n: usize) -> Result<(), SvgError> {
        self.work = self.work.checked_sub(n).ok_or(SvgError::TooMuchWork)?;
        Ok(())
    }
    fn walk(&mut self, group: &usvg::Group) -> Result<(), SvgError> {
        for node in Nodes::new(group) {
            self.charge(1)?;
            if let usvg::Node::Path(path) = node {
                self.path(path)?;
            }
        }
        Ok(())
    }
    fn path(&mut self, path: &usvg::Path) -> Result<(), SvgError> {
        let transform = path.abs_transform();
        let origin = self.origin;
        let point = |p: Point| {
            Vec2::new(
                (f64::from(transform.sx) * f64::from(p.x)
                    + f64::from(transform.kx) * f64::from(p.y)
                    + f64::from(transform.tx))
                    * MM_PER_PX,
                -(f64::from(transform.ky) * f64::from(p.x)
                    + f64::from(transform.sy) * f64::from(p.y)
                    + f64::from(transform.ty))
                    * MM_PER_PX,
            ) - origin
        };
        let mut shapes = Vec::new();
        let mut shape = Shape::default();
        for segment in path.data().segments() {
            self.charge(1)?;
            match segment {
                PathSegment::MoveTo(p) => {
                    if !shape.nodes.is_empty() {
                        shapes.push(std::mem::take(&mut shape));
                    }
                    shape.nodes.push(Node::new(point(p), NodeKind::Corner));
                }
                PathSegment::LineTo(p) => shape.nodes.push(Node::new(point(p), NodeKind::Corner)),
                PathSegment::QuadTo(c, p) => {
                    if let Some(last) = shape.nodes.last() {
                        let a = last.pos;
                        let b = point(c);
                        let end = point(p);
                        add_curve(
                            &mut shape,
                            a + (b - a) * (2.0 / 3.0),
                            end + (b - end) * (2.0 / 3.0),
                            end,
                        );
                    }
                }
                PathSegment::CubicTo(a, b, p) => {
                    add_curve(&mut shape, point(a), point(b), point(p))
                }
                PathSegment::Close => {
                    shape.closed = true;
                    if shape.nodes.len() > 1
                        && shape.nodes.first().map(|n| n.pos) == shape.nodes.last().map(|n| n.pos)
                        && let Some(last) = shape.nodes.pop()
                        && let Some(first) = shape.nodes.first_mut()
                    {
                        set_in(first, handle_in(last));
                    }
                    split_short_closed(&mut shape);
                    shapes.push(std::mem::take(&mut shape));
                }
            }
        }
        if !shape.nodes.is_empty() {
            shapes.push(shape);
        }
        if let Some(fill) = path.fill() {
            let mut rings = Vec::new();
            let mut needs_fallback = false;
            for shape in shapes.iter().filter(|s| s.closed) {
                match self.outline(shape)? {
                    Some(mut points) if points.len() >= 3 => {
                        needs_fallback |= crate::validate::shape(shape).is_err();
                        points.dedup();
                        if points.first() == points.last() {
                            points.pop();
                        }
                        rings.push((shape.clone(), points));
                    }
                    _ => self.skipped += 1,
                }
            }
            needs_fallback |= rings.len() > crate::MAX_CONTOURS + 1
                || rings.iter().map(|(_, p)| p.len()).sum::<usize>()
                    > crate::validate::MAX_FLATTENED_VERTICES;
            if needs_fallback || self.intersecting_rings(&rings)? {
                self.intersecting_fill(path.id(), fill, &rings)?;
            } else {
                rings.retain(|(_, points)| {
                    let valid = points.len() >= 3 && ricuci_geom::signed_area(points) != 0.0;
                    if !valid {
                        self.skipped += 1;
                    }
                    valid
                });
                if !rings.is_empty() {
                    rings.sort_by(|a, b| {
                        ricuci_geom::signed_area(&b.1)
                            .abs()
                            .total_cmp(&ricuci_geom::signed_area(&a.1).abs())
                    });
                    let mut roles = Vec::with_capacity(rings.len());
                    let mut parents = Vec::with_capacity(rings.len());
                    for i in 0..rings.len() {
                        let mut winding = 0i32;
                        let mut depth = 0usize;
                        let mut parent = None;
                        for j in 0..i {
                            self.charge(rings[j].1.len())?;
                            if contains(&rings[j].1, rings[i].1[0]) {
                                parent = Some(j);
                                depth += 1;
                                winding += if ricuci_geom::signed_area(&rings[j].1) > 0.0 {
                                    1
                                } else {
                                    -1
                                };
                            }
                        }
                        let sign = if ricuci_geom::signed_area(&rings[i].1) > 0.0 {
                            1
                        } else {
                            -1
                        };
                        let (before, after) = if fill.rule() == usvg::FillRule::EvenOdd {
                            (!depth.is_multiple_of(2), depth.is_multiple_of(2))
                        } else {
                            (winding != 0, winding + sign != 0)
                        };
                        roles.push(match (before, after) {
                            (false, true) => Some(ContourRole::Add),
                            (true, false) => Some(ContourRole::Cut),
                            _ => None,
                        });
                        parents.push(parent);
                    }
                    // Add contours are united before cuts in the document model.
                    // An island inside a cut therefore needs its own fill object.
                    let mut groups: Vec<(Shape, Vec<Contour>)> = Vec::new();
                    let mut owners: Vec<usize> = Vec::with_capacity(rings.len());
                    for (i, ((shape, _), role)) in rings.into_iter().zip(roles).enumerate() {
                        let parent = parents[i];
                        let owner = parent.map_or(0, |p| owners[p]);
                        let owner = match role {
                            Some(ContourRole::Add) if groups.is_empty() || parent.is_some() => {
                                groups.push((shape, Vec::new()));
                                groups.len() - 1
                            }
                            Some(role) => {
                                groups[owner].1.push(Contour { shape, role });
                                owner
                            }
                            None => owner,
                        };
                        owners.push(owner);
                    }
                    let rgb = self.paint(fill.paint())?;
                    for (main, contours) in groups {
                        self.push(
                            path.id(),
                            main,
                            StitchSpec::Fill(FillParams::default()),
                            contours,
                            rgb,
                            true,
                        );
                    }
                }
            }
        }
        if let Some(stroke) = path.stroke() {
            let sx = f64::from(transform.sx);
            let sy = f64::from(transform.ky);
            let width = f64::from(stroke.width().get()) * (sx * sx + sy * sy).sqrt() * MM_PER_PX;
            let stitch = if width < self.options.satin_from_mm {
                StitchSpec::Running(RunningParams::default())
            } else {
                StitchSpec::Satin(SatinParams {
                    width: width.min(crate::validate::MAX_SATIN_WIDTH_MM),
                    ..SatinParams::default()
                })
            };
            let rgb = self.paint(stroke.paint())?;
            for shape in shapes {
                if self.outline(&shape)?.is_none() {
                    self.skipped += 1;
                    continue;
                }
                self.push(path.id(), shape, stitch, Vec::new(), rgb, false);
            }
        }
        Ok(())
    }
    fn intersecting_rings(&mut self, rings: &[(Shape, Vec<Vec2>)]) -> Result<bool, SvgError> {
        let mut edges = Vec::new();
        for (ring, (_, points)) in rings.iter().enumerate() {
            for i in 0..points.len() {
                let a = points[i];
                let b = points[(i + 1) % points.len()];
                if a != b {
                    edges.push(Edge {
                        a,
                        b,
                        ring,
                        index: i,
                        count: points.len(),
                    });
                }
            }
        }
        let sorting = edges
            .len()
            .saturating_mul(edges.len().max(1).ilog2() as usize + 1);
        self.charge(sorting)?;
        edges.sort_by(|a, b| {
            a.a.x
                .min(a.b.x)
                .total_cmp(&b.a.x.min(b.b.x))
                .then_with(|| a.ring.cmp(&b.ring))
                .then_with(|| a.index.cmp(&b.index))
        });
        let mut active: Vec<Edge> = Vec::new();
        for edge in edges {
            self.charge(active.len())?;
            active.retain(|other| other.a.x.max(other.b.x) >= edge.a.x.min(edge.b.x));
            for other in &active {
                self.charge(1)?;
                if edge.ring == other.ring
                    && (edge.index + 1 == other.index
                        || other.index + 1 == edge.index
                        || (edge.index == 0 && other.index + 1 == edge.count)
                        || (other.index == 0 && edge.index + 1 == edge.count))
                {
                    if segments_overlap(edge.a, edge.b, other.a, other.b) {
                        return Ok(true);
                    }
                    continue;
                }
                if segments_meet(edge.a, edge.b, other.a, other.b) {
                    return Ok(true);
                }
            }
            active.push(edge);
        }
        Ok(false)
    }
    fn intersecting_fill(
        &mut self,
        name: &str,
        fill: &usvg::Fill,
        rings: &[(Shape, Vec<Vec2>)],
    ) -> Result<(), SvgError> {
        let input: Vec<_> = rings.iter().map(|(_, points)| points.clone()).collect();
        let rule = if fill.rule() == usvg::FillRule::EvenOdd {
            ricuci_geom::FillRule::EvenOdd
        } else {
            ricuci_geom::FillRule::NonZero
        };
        let mut work = ricuci_geom::Work::new(self.work as u64);
        let area = ricuci_geom::Area::from_rings_within(&input, rule, &mut work);
        self.charge(usize::try_from(work.spent()).unwrap_or(usize::MAX))?;
        let area = match area {
            Ok(area) => area,
            Err(ricuci_geom::BooleanError::TooComplex) => return Err(SvgError::TooMuchWork),
            Err(_) => {
                self.skipped += 1;
                return Ok(());
            }
        };
        if area.pieces.is_empty() {
            self.skipped += 1;
            return Ok(());
        }
        let rgb = self.paint(fill.paint())?;
        for piece in area.pieces {
            let shape = polygon_shape(piece.outer);
            let contours = piece
                .holes
                .into_iter()
                .map(|ring| Contour {
                    shape: polygon_shape(ring),
                    role: ContourRole::Cut,
                })
                .collect();
            self.push(
                name,
                shape,
                StitchSpec::Fill(FillParams::default()),
                contours,
                rgb,
                true,
            );
        }
        Ok(())
    }
    fn outline(&mut self, shape: &Shape) -> Result<Option<Vec<Vec2>>, SvgError> {
        match crate::validate::shape(shape) {
            Ok(()) => {}
            Err(crate::CommandError::TooManyNodes) if shape.nodes.iter().all(node_in_range) => {}
            Err(_) => return Ok(None),
        }
        let Some(path) = shape.to_path() else {
            return Ok(None);
        };
        let mut total = 0;
        if crate::validate::count_path(&path, &mut total).is_err() {
            self.charge(crate::validate::MAX_FLATTENED_VERTICES)?;
            return Ok(None);
        }
        self.charge(total)?;
        let tolerance = self.options.tolerance_mm;
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Ok(None);
        }
        let Some(count) = count_outline(&path, tolerance, &mut self.work)? else {
            return Ok(None);
        };
        self.charge(count)?;
        let points = shape.outline(tolerance);
        Ok(points.filter(|p| p.len() <= MAX_SHAPE_VERTICES))
    }
    fn paint(&mut self, paint: &usvg::Paint) -> Result<u32, SvgError> {
        let color = match paint {
            usvg::Paint::Color(c) => *c,
            usvg::Paint::LinearGradient(g) => {
                self.simplified += 1;
                g.stops()
                    .first()
                    .map_or(usvg::Color::black(), |s| s.color())
            }
            usvg::Paint::RadialGradient(g) => {
                self.simplified += 1;
                g.stops()
                    .first()
                    .map_or(usvg::Color::black(), |s| s.color())
            }
            usvg::Paint::Pattern(p) => {
                self.simplified += 1;
                first_pattern_color(p.root()).unwrap_or_else(usvg::Color::black)
            }
        };
        let rgb = rgb(color);
        // Beyond the limit `push` drops the shape: no thread to look for.
        if self.palette.is_empty() || self.objects.len() >= MAX_ELEMENTS {
            return Ok(rgb);
        }
        if let Some(thread) = self.threads.get(&rgb) {
            return Ok(*thread);
        }
        self.charge(self.palette.len())?;
        let thread = ricuci_threads::nearest_lab(ricuci_threads::lab(rgb), &self.palette)
            .and_then(|(i, _)| self.options.palette.get(i).copied())
            .unwrap_or(rgb);
        self.threads.insert(rgb, thread);
        Ok(thread)
    }
    fn push(
        &mut self,
        name: &str,
        shape: Shape,
        stitch: StitchSpec,
        contours: Vec<Contour>,
        rgb: u32,
        fill: bool,
    ) {
        if self.objects.len() >= MAX_ELEMENTS {
            self.extra += 1;
            return;
        }
        // An object holds at most MAX_OBJECT_NODES nodes per shape: larger
        // shapes are simplified within a growing tolerance (review of P9).
        let tolerance = self.options.tolerance_mm;
        let mut simplified = false;
        let mut fit = |shape: Shape| -> Option<Shape> {
            let (shape, changed) = fit_nodes(shape, tolerance)?;
            simplified |= changed;
            Some(shape)
        };
        let Some(shape) = fit(shape) else {
            self.skipped += 1;
            return;
        };
        let mut fitted = Vec::with_capacity(contours.len());
        for contour in contours {
            let Some(shape) = fit(contour.shape) else {
                self.skipped += 1;
                return;
            };
            fitted.push(Contour {
                shape,
                role: contour.role,
            });
        }
        let contours = fitted;
        if simplified {
            self.fitted += 1;
        }
        let id = self.objects.len() as u64 + 1;
        let object = Object {
            id: ObjectId(id),
            name: if name.is_empty() {
                format!("{} {id}", if fill { "Riempimento" } else { "Linea" })
            } else {
                name.to_owned()
            },
            thread: Some(Thread::rgb(rgb)),
            body: ObjectBody::Shape {
                shape,
                stitch,
                contours,
                knockouts: Vec::new(),
            },
        };
        if crate::validate::object(&object).is_ok() {
            self.objects.push(object);
        } else {
            self.skipped += 1;
        }
    }
    fn finish(mut self) -> Result<SvgImport, SvgError> {
        let mut min = Vec2::new(f64::INFINITY, f64::INFINITY);
        let mut max = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for object in &self.objects {
            if let ObjectBody::Shape {
                shape, contours, ..
            } = &object.body
            {
                for shape in std::iter::once(shape).chain(contours.iter().map(|c| &c.shape)) {
                    if let Some(points) = shape.outline(self.options.tolerance_mm) {
                        for p in points {
                            min.x = min.x.min(p.x);
                            min.y = min.y.min(p.y);
                            max.x = max.x.max(p.x);
                            max.y = max.y.max(p.y);
                        }
                    }
                }
            }
        }
        let center = (min + max) / 2.0;
        for object in &mut self.objects {
            if let ObjectBody::Shape {
                shape, contours, ..
            } = &mut object.body
            {
                for shape in std::iter::once(shape).chain(contours.iter_mut().map(|c| &mut c.shape))
                {
                    for node in &mut shape.nodes {
                        node.pos -= center;
                    }
                }
            }
        }
        self.objects.retain(|object| {
            if crate::validate::object(object).is_ok() {
                true
            } else {
                self.skipped += 1;
                false
            }
        });
        if self.objects.is_empty() {
            return Err(SvgError::Empty);
        }
        for (index, object) in self.objects.iter_mut().enumerate() {
            object.id = ObjectId(index as u64 + 1);
        }
        if self.skipped > 0 {
            self.warnings.push(SvgWarning::ShapeSkipped(self.skipped));
        }
        if self.fitted > 0 {
            self.warnings.push(SvgWarning::ShapeSimplified(self.fitted));
        }
        if self.extra > 0 {
            self.warnings.push(SvgWarning::TooManyElements(self.extra));
        }
        if self.simplified > 0 {
            self.warnings
                .push(SvgWarning::PaintSimplified(self.simplified));
        }
        Ok(SvgImport {
            objects: self.objects,
            size_mm: (max.x - min.x, max.y - min.y),
            warnings: self.warnings,
        })
    }
}

fn handle_in(node: Node) -> Vec2 {
    match node.kind {
        NodeKind::Curve { handle_in, .. } => handle_in,
        _ => Vec2::ZERO,
    }
}
fn node_in_range(node: &Node) -> bool {
    let within = |point: Vec2| {
        point.x.is_finite()
            && point.y.is_finite()
            && point.x.abs() <= ricuci_stitch::MAX_COORDINATE_MM
            && point.y.abs() <= ricuci_stitch::MAX_COORDINATE_MM
    };
    within(node.pos) && within(node.pos + handle_in(*node)) && within(node.pos + handle_out(*node))
}
fn set_in(node: &mut Node, incoming: Vec2) {
    let outgoing = match node.kind {
        NodeKind::Curve { handle_out, .. } => handle_out,
        _ => Vec2::ZERO,
    };
    node.kind = NodeKind::Curve {
        handle_in: incoming,
        handle_out: outgoing,
    };
}
fn set_out(node: &mut Node, outgoing: Vec2) {
    let incoming = handle_in(*node);
    node.kind = NodeKind::Curve {
        handle_in: incoming,
        handle_out: outgoing,
    };
}
fn handle_out(node: Node) -> Vec2 {
    match node.kind {
        NodeKind::Curve { handle_out, .. } => handle_out,
        _ => Vec2::ZERO,
    }
}

// Subdivide a short closed path without changing its cubic segments.
fn split_short_closed(shape: &mut Shape) {
    while !shape.nodes.is_empty() && shape.nodes.len() < Shape::MIN_CLOSED_NODES {
        let n = shape.nodes.len();
        let Some(i) = (0..n).find(|&i| {
            let j = (i + 1) % n;
            handle_out(shape.nodes[i]) != Vec2::ZERO || handle_in(shape.nodes[j]) != Vec2::ZERO
        }) else {
            break;
        };
        let j = (i + 1) % n;
        let a = shape.nodes[i].pos;
        let b = a + handle_out(shape.nodes[i]);
        let d = shape.nodes[j].pos;
        let c = d + handle_in(shape.nodes[j]);
        let ab = (a + b) * 0.5;
        let bc = (b + c) * 0.5;
        let cd = (c + d) * 0.5;
        let abc = (ab + bc) * 0.5;
        let bcd = (bc + cd) * 0.5;
        let mid = (abc + bcd) * 0.5;
        set_out(&mut shape.nodes[i], ab - a);
        set_in(&mut shape.nodes[j], cd - d);
        shape.nodes.insert(
            i + 1,
            Node::new(
                mid,
                NodeKind::Curve {
                    handle_in: abc - mid,
                    handle_out: bcd - mid,
                },
            ),
        );
    }
}

#[derive(Clone, Copy)]
struct Edge {
    a: Vec2,
    b: Vec2,
    ring: usize,
    index: usize,
    count: usize,
}

fn segments_meet(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    if a.x.min(b.x) > c.x.max(d.x)
        || c.x.min(d.x) > a.x.max(b.x)
        || a.y.min(b.y) > c.y.max(d.y)
        || c.y.min(d.y) > a.y.max(b.y)
    {
        return false;
    }
    let ab_c = (b - a).cross(c - a);
    let ab_d = (b - a).cross(d - a);
    let cd_a = (d - c).cross(a - c);
    let cd_b = (d - c).cross(b - c);
    ((ab_c <= 0.0 && ab_d >= 0.0) || (ab_c >= 0.0 && ab_d <= 0.0))
        && ((cd_a <= 0.0 && cd_b >= 0.0) || (cd_a >= 0.0 && cd_b <= 0.0))
}

fn segments_overlap(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    if (b - a).cross(c - a) != 0.0 || (b - a).cross(d - a) != 0.0 {
        return false;
    }
    if a.x != b.x {
        a.x.min(b.x).max(c.x.min(d.x)) < a.x.max(b.x).min(c.x.max(d.x))
    } else {
        a.y.min(b.y).max(c.y.min(d.y)) < a.y.max(b.y).min(c.y.max(d.y))
    }
}

fn polygon_shape(points: Vec<Vec2>) -> Shape {
    Shape {
        nodes: points
            .into_iter()
            .map(|pos| Node::new(pos, NodeKind::Corner))
            .collect(),
        closed: true,
    }
}

fn add_curve(shape: &mut Shape, a: Vec2, b: Vec2, end: Vec2) {
    if let Some(last) = shape.nodes.last_mut() {
        let incoming = handle_in(*last);
        last.kind = NodeKind::Curve {
            handle_in: incoming,
            handle_out: a - last.pos,
        };
        shape.nodes.push(Node::new(
            end,
            NodeKind::Curve {
                handle_in: b - end,
                handle_out: Vec2::ZERO,
            },
        ));
    }
}
fn contains(points: &[Vec2], p: Vec2) -> bool {
    let mut inside = false;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

fn first_pattern_color(group: &usvg::Group) -> Option<usvg::Color> {
    let gradient = |stops: &[usvg::Stop]| stops.first().map(|s| s.color());
    for node in Nodes::new(group) {
        let usvg::Node::Path(path) = node else {
            continue;
        };
        let paint = path
            .fill()
            .map(usvg::Fill::paint)
            .or_else(|| path.stroke().map(usvg::Stroke::paint));
        match paint {
            Some(usvg::Paint::Color(c)) => return Some(*c),
            // Another pattern: the next shape decides.
            Some(usvg::Paint::LinearGradient(g)) if g.stops().len() >= clean::PLACEHOLDER_STOPS => {
            }
            Some(usvg::Paint::LinearGradient(g)) => return gradient(g.stops()),
            Some(usvg::Paint::RadialGradient(g)) => return gradient(g.stops()),
            _ => {}
        }
    }
    None
}

fn count_outline(
    path: &ricuci_geom::Path,
    tolerance: f64,
    work: &mut usize,
) -> Result<Option<usize>, SvgError> {
    fn near(p: Vec2, a: Vec2, b: Vec2, tolerance: f64) -> bool {
        let d = b - a;
        let length = d.length_squared();
        let nearest = if length == 0.0 {
            a
        } else {
            a + d * ((p - a).dot(d) / length).clamp(0.0, 1.0)
        };
        p.distance(nearest) <= tolerance
    }
    fn cubic(
        [a, b, c, d]: [Vec2; 4],
        tolerance: f64,
        count: &mut usize,
        work: &mut usize,
        depth: u8,
    ) -> Result<(), SvgError> {
        *work = work.checked_sub(1).ok_or(SvgError::TooMuchWork)?;
        if *count > MAX_SHAPE_VERTICES {
            return Ok(());
        }
        if depth >= 32 || (near(b, a, d, tolerance) && near(c, a, d, tolerance)) {
            *count += 1;
            return Ok(());
        }
        let ab = a.lerp(b, 0.5);
        let bc = b.lerp(c, 0.5);
        let cd = c.lerp(d, 0.5);
        let abc = ab.lerp(bc, 0.5);
        let bcd = bc.lerp(cd, 0.5);
        let mid = abc.lerp(bcd, 0.5);
        cubic([a, ab, abc, mid], tolerance, count, work, depth + 1)?;
        cubic([mid, bcd, cd, d], tolerance, count, work, depth + 1)
    }
    let mut count = 1;
    let mut a = path.start;
    for seg in &path.segs {
        match *seg {
            ricuci_geom::Seg::Line(_) => count += 1,
            ricuci_geom::Seg::Cubic(b, c, d) => {
                cubic([a, b, c, d], tolerance, &mut count, work, 0)?
            }
        }
        if count > MAX_SHAPE_VERTICES {
            return Ok(None);
        }
        a = seg.end();
    }
    if path.closed && a != path.start {
        count += 1;
    }
    Ok((count <= MAX_SHAPE_VERTICES).then_some(count))
}

/// `shape` with at most [`crate::MAX_OBJECT_NODES`] nodes, and whether it
/// changed: its outline simplified with Ramer–Douglas–Peucker (squared
/// distances only, exact arithmetic) within a tolerance that starts at
/// `tolerance` and doubles, up to eight times. `None` when it does not fit.
fn fit_nodes(shape: Shape, tolerance: f64) -> Option<(Shape, bool)> {
    if shape.nodes.len() <= crate::MAX_OBJECT_NODES {
        return Some((shape, false));
    }
    let mut points = shape.outline(tolerance)?;
    if shape.closed && points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    let min = if shape.closed {
        Shape::MIN_CLOSED_NODES
    } else {
        Shape::MIN_OPEN_NODES
    };
    let mut tol = tolerance.max(0.01);
    for _ in 0..8 {
        let kept = simplify(&points, shape.closed, tol);
        if kept.len() <= crate::MAX_OBJECT_NODES && kept.len() >= min {
            let nodes = kept
                .into_iter()
                .map(|p| Node::new(p, NodeKind::Corner))
                .collect();
            return Some((
                Shape {
                    nodes,
                    closed: shape.closed,
                },
                true,
            ));
        }
        tol *= 2.0;
    }
    None
}

/// Ramer–Douglas–Peucker on `points` (a ring when `closed`), iterative.
fn simplify(points: &[Vec2], closed: bool, tolerance: f64) -> Vec<Vec2> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let limit = tolerance * tolerance;
    let mut keep = vec![false; n];
    keep[0] = true;
    // A ring splits at the point farthest from the first one.
    if closed {
        let far = (1..n)
            .max_by(|&a, &b| {
                (points[a] - points[0])
                    .length_squared()
                    .total_cmp(&(points[b] - points[0]).length_squared())
            })
            .unwrap_or(n - 1);
        keep[far] = true;
        let mut stack = vec![(0, far), (far, n)];
        while let Some((a, b)) = stack.pop() {
            split(points, a, b, limit, &mut keep, &mut stack);
        }
    } else {
        keep[n - 1] = true;
        let mut stack = vec![(0, n - 1)];
        while let Some((a, b)) = stack.pop() {
            split(points, a, b, limit, &mut keep, &mut stack);
        }
    }
    points
        .iter()
        .zip(&keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

/// One step of [`simplify`] between `a` and `b` (`b == len` closes the
/// ring on the first point).
fn split(
    points: &[Vec2],
    a: usize,
    b: usize,
    limit: f64,
    keep: &mut [bool],
    stack: &mut Vec<(usize, usize)>,
) {
    if b <= a + 1 {
        return;
    }
    let start = points[a];
    let end = points[b % points.len()];
    let d = end - start;
    let len2 = d.length_squared();
    let mut best = (0.0, a);
    for (i, p) in points.iter().enumerate().take(b).skip(a + 1) {
        let v = *p - start;
        // Squared distance from the segment line, times len2.
        let dist = if len2 > 0.0 {
            let cross = d.x * v.y - d.y * v.x;
            cross * cross
        } else {
            v.length_squared()
        };
        if dist > best.0 {
            best = (dist, i);
        }
    }
    let threshold = if len2 > 0.0 { limit * len2 } else { limit };
    if best.0 > threshold {
        keep[best.1] = true;
        stack.push((a, best.1));
        stack.push((best.1, b));
    }
}

#[cfg(test)]
mod subdivision_tests {
    use super::*;

    fn cubic(a: Vec2, b: Vec2, c: Vec2, d: Vec2, t: f64) -> Vec2 {
        let ab = a.lerp(b, t);
        let bc = b.lerp(c, t);
        let cd = c.lerp(d, t);
        ab.lerp(bc, t).lerp(bc.lerp(cd, t), t)
    }

    #[test]
    fn short_closed_curve_keeps_the_same_points() {
        let a = Vec2::new(0.0, 0.0);
        let b = Vec2::new(8.0, 0.0);
        let mut shape = Shape {
            closed: true,
            nodes: vec![
                Node::new(
                    a,
                    NodeKind::Curve {
                        handle_in: Vec2::new(0.0, -8.0),
                        handle_out: Vec2::new(0.0, 8.0),
                    },
                ),
                Node::new(
                    b,
                    NodeKind::Curve {
                        handle_in: Vec2::new(0.0, 8.0),
                        handle_out: Vec2::new(0.0, -8.0),
                    },
                ),
            ],
        };
        split_short_closed(&mut shape);
        assert_eq!(shape.nodes.len(), 3);
        for t in [0.0, 0.125, 0.25, 0.5, 0.75, 0.875, 1.0] {
            let expected = cubic(a, a + Vec2::new(0.0, 8.0), b + Vec2::new(0.0, 8.0), b, t);
            let (i, local) = if t <= 0.5 {
                (0, t * 2.0)
            } else {
                (1, (t - 0.5) * 2.0)
            };
            let start = shape.nodes[i];
            let end = shape.nodes[i + 1];
            let actual = cubic(
                start.pos,
                start.pos + handle_out(start),
                end.pos + handle_in(end),
                end.pos,
                local,
            );
            assert!((actual - expected).length_squared() < 1e-20);
        }
    }
}

#[cfg(test)]
mod paint_tests {
    use super::*;

    #[test]
    fn each_new_colour_costs_the_palette_once() {
        let options = SvgOptions {
            palette: vec![0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0],
            ..SvgOptions::default()
        };
        let mut importer = Importer::new(&options, Vec2::ZERO);
        importer.work = 10;
        let colour = |red, blue| usvg::Paint::Color(usvg::Color::new_rgb(red, 0, blue));
        for _ in 0..5 {
            assert_eq!(importer.paint(&colour(250, 0)), Ok(0x00FF_0000));
        }
        assert_eq!(importer.work, 6);
        assert_eq!(importer.paint(&colour(0, 250)), Ok(0x0000_00FF));
        assert_eq!(importer.work, 2);
        assert_eq!(importer.paint(&colour(1, 1)), Err(SvgError::TooMuchWork));
    }
}
