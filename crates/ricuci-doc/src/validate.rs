// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a valid object and a valid document are (ADR 0013, point 11;
//! ADR 0014). Commands check the objects they bring in; the native file checks
//! the whole document it reads.
//!
//! # Rules
//!
//! - Every coordinate finite and within [`MAX_COORDINATE_MM`], handles
//!   included (node + handle).
//! - A shape has at least [`Shape::MIN_OPEN_NODES`] nodes, or
//!   [`Shape::MIN_CLOSED_NODES`] if closed; its stitch type suits it.
//! - A shape object, with its contours and its curves flattened at
//!   [`AREA_TOLERANCE_MM`], has at most [`MAX_FLATTENED_VERTICES`] vertices
//!   ([`CommandError::TooManyNodes`]).
//! - More contours and knockouts only on a fill (ADR 0017): at most
//!   [`MAX_CONTOURS`] closed contours and [`MAX_KNOCKOUTS`] knockouts, each
//!   once, never the object itself.
//! - Stitch parameters in the ranges below ([`stitch`]).
//! - Texts (names, thread fields, design info) at most [`MAX_TEXT_BYTES`].
//! - A document has unique ids, `next_id` above every id, at most
//!   [`MAX_OBJECTS`] objects, [`MAX_NODES`] nodes and [`MAX_BLOCK_POINTS`]
//!   block records, a hoop with finite sides in (0, 2 ·
//!   [`MAX_COORDINATE_MM`]], a trim distance in [0, 1000] mm and an overlap
//!   in [0, [`DocSettings::MAX_OVERLAP_MM`]] mm.

use std::collections::HashSet;

use ricuci_geom::{Path, Seg, Vec2};
use ricuci_stitch::{MAX_COORDINATE_MM, MIN_STEP_MM, MIN_TOLERANCE_MM};

use crate::area::AREA_TOLERANCE_MM;

use crate::command::CommandError;
use crate::document::{
    DocSettings, Document, MAX_BLOCK_POINTS, MAX_CONTOURS, MAX_KNOCKOUTS, MAX_NEXT_ID, MAX_NODES,
    MAX_OBJECT_NODES, MAX_OBJECTS, MAX_TEXT_CHARACTERS, MAX_TEXTS,
};
use crate::machine::{DesignInfo, Thread};
use crate::object::{
    ContourRole, FontRef, NodeKind, Object, ObjectBody, Shape, StitchSpec, TextObject, TextStitch,
};

/// Most vertices of a shape object, its contours included, with the curves
/// flattened at [`AREA_TOLERANCE_MM`] (P6 security review): the covers and
/// the boolean operations of the check stay bounded.
pub const MAX_FLATTENED_VERTICES: usize = 50_000;

/// Longest text of a name or a thread field, bytes.
pub const MAX_TEXT_BYTES: usize = 1024;

/// Widest satin column, mm.
pub const MAX_SATIN_WIDTH_MM: f64 = 50.0;

/// Shortest split length of a satin stitch, mm.
pub const MIN_SPLIT_MM: f64 = 1.0;

/// Largest pull compensation and underlay inset, mm.
pub const MAX_OFFSET_MM: f64 = 10.0;

/// Largest running stitch length and fill pitch, mm.
pub const MAX_PITCH_MM: f64 = 50.0;

/// Smallest capital height of a text, mm (ADR 0019).
pub const MIN_TEXT_HEIGHT_MM: f64 = 0.5;

/// Largest capital height of a text, mm.
pub const MAX_TEXT_HEIGHT_MM: f64 = 500.0;

/// Largest spacing between letters, in either direction, mm.
pub const MAX_TEXT_SPACING_MM: f64 = 100.0;

fn point(p: Vec2) -> Result<(), CommandError> {
    if p.x.is_finite()
        && p.y.is_finite()
        && p.x.abs() <= MAX_COORDINATE_MM
        && p.y.abs() <= MAX_COORDINATE_MM
    {
        Ok(())
    } else {
        Err(CommandError::OutOfRange)
    }
}

fn text(s: &str) -> Result<(), CommandError> {
    if s.len() <= MAX_TEXT_BYTES {
        Ok(())
    } else {
        Err(CommandError::InvalidParameter("text"))
    }
}

fn optional_text(s: Option<&String>) -> Result<(), CommandError> {
    s.map_or(Ok(()), |s| text(s))
}

/// `min ≤ value ≤ max`, finite.
fn within(name: &'static str, value: f64, min: f64, max: f64) -> Result<(), CommandError> {
    if value.is_finite() && value >= min && value <= max {
        Ok(())
    } else {
        Err(CommandError::InvalidParameter(name))
    }
}

/// A thread: texts within [`MAX_TEXT_BYTES`], colour within 24 bits.
///
/// # Errors
///
/// [`CommandError::InvalidParameter`] naming the field.
pub fn thread(t: &Thread) -> Result<(), CommandError> {
    if t.rgb > 0x00FF_FFFF {
        return Err(CommandError::InvalidParameter("rgb"));
    }
    optional_text(t.catalog.as_ref())?;
    optional_text(t.description.as_ref())?;
    optional_text(t.brand.as_ref())?;
    optional_text(t.chart.as_ref())
}

/// Stitch parameters within their ranges:
///
/// - running: `pitch` in [[`MIN_STEP_MM`], [`MAX_PITCH_MM`]], `passes` 1 or
///   3, `curve_tolerance` in [[`MIN_TOLERANCE_MM`], 1];
/// - satin: `width` in [[`MIN_STEP_MM`], [`MAX_SATIN_WIDTH_MM`]], `density`
///   in (0, 1 / [`MIN_STEP_MM`]], `split_mm` absent or in
///   [[`MIN_SPLIT_MM`], [`MAX_SATIN_WIDTH_MM`]];
/// - fill: `density` as satin, `angle_deg` in [0, 180), `pitch` in
///   [[`MIN_STEP_MM`], [`MAX_PITCH_MM`]], `frequency` in [0, 1),
///   `pull_comp` and `underlay_inset` in [0, [`MAX_OFFSET_MM`]],
///   `underlay_spacing` in [[`MIN_STEP_MM`], [`MAX_PITCH_MM`]].
///
/// # Errors
///
/// [`CommandError::InvalidParameter`] naming the field.
pub fn stitch(spec: &StitchSpec) -> Result<(), CommandError> {
    let max_density = 1.0 / MIN_STEP_MM;
    match spec {
        StitchSpec::Running(p) => {
            within("pitch", p.pitch, MIN_STEP_MM, MAX_PITCH_MM)?;
            if p.passes != 1 && p.passes != 3 {
                return Err(CommandError::InvalidParameter("passes"));
            }
            within("curve_tolerance", p.curve_tolerance, MIN_TOLERANCE_MM, 1.0)
        }
        StitchSpec::Satin(p) => {
            within("width", p.width, MIN_STEP_MM, MAX_SATIN_WIDTH_MM)?;
            if let Some(split) = p.split_mm {
                within("split_mm", split, MIN_SPLIT_MM, MAX_SATIN_WIDTH_MM)?;
            }
            positive_at_most("density", p.density, max_density)
        }
        StitchSpec::Applique(p) => {
            within(
                "border_width",
                p.border_width,
                MIN_STEP_MM,
                MAX_SATIN_WIDTH_MM,
            )?;
            positive_at_most("density", p.density, max_density)
        }
        StitchSpec::Fill(p) => {
            positive_at_most("density", p.density, max_density)?;
            if !(p.angle_deg.is_finite() && p.angle_deg >= 0.0 && p.angle_deg < 180.0) {
                return Err(CommandError::InvalidParameter("angle_deg"));
            }
            within("pitch", p.pitch, MIN_STEP_MM, MAX_PITCH_MM)?;
            if !(p.frequency.is_finite() && p.frequency >= 0.0 && p.frequency < 1.0) {
                return Err(CommandError::InvalidParameter("frequency"));
            }
            within("pull_comp", p.pull_comp, 0.0, MAX_OFFSET_MM)?;
            within(
                "underlay_spacing",
                p.underlay_spacing,
                MIN_STEP_MM,
                MAX_PITCH_MM,
            )?;
            within("underlay_inset", p.underlay_inset, 0.0, MAX_OFFSET_MM)
        }
    }
}

fn positive_at_most(name: &'static str, value: f64, max: f64) -> Result<(), CommandError> {
    if value.is_finite() && value > 0.0 && value <= max {
        Ok(())
    } else {
        Err(CommandError::InvalidParameter(name))
    }
}

/// A shape: enough nodes, every point and handle in range.
///
/// # Errors
///
/// [`CommandError::TooFewNodes`], [`CommandError::OutOfRange`].
pub fn shape(s: &Shape) -> Result<(), CommandError> {
    if s.nodes.len() > MAX_OBJECT_NODES {
        return Err(CommandError::TooManyNodes);
    }
    let min = if s.closed {
        Shape::MIN_CLOSED_NODES
    } else {
        Shape::MIN_OPEN_NODES
    };
    if s.nodes.len() < min {
        return Err(CommandError::TooFewNodes);
    }
    for node in &s.nodes {
        point(node.pos)?;
        if let NodeKind::Curve {
            handle_in,
            handle_out,
        } = node.kind
        {
            point(node.pos + handle_in)?;
            point(node.pos + handle_out)?;
        }
    }
    Ok(())
}

/// Adds to `total` the vertices of `shape` flattened at
/// [`AREA_TOLERANCE_MM`]: the subdivision of `ricuci_geom::flatten`, counted
/// without allocating.
///
/// # Errors
///
/// [`CommandError::TooManyNodes`] past [`MAX_FLATTENED_VERTICES`].
fn count_flattened(shape: &Shape, total: &mut usize) -> Result<(), CommandError> {
    shape
        .to_path()
        .map_or(Ok(()), |path| count_path(&path, total))
}

/// As [`count_flattened`], for a path.
pub(crate) fn count_path(path: &Path, total: &mut usize) -> Result<(), CommandError> {
    fn add(total: &mut usize) -> Result<(), CommandError> {
        *total += 1;
        if *total > MAX_FLATTENED_VERTICES {
            Err(CommandError::TooManyNodes)
        } else {
            Ok(())
        }
    }
    /// `p` is within the tolerance of the segment `a`–`b`, as in `flatten`.
    fn near(p: Vec2, a: Vec2, b: Vec2) -> bool {
        let d = b - a;
        let length = d.length_squared();
        let distance = if length == 0.0 {
            p.distance(a)
        } else {
            p.distance(a + d * ((p - a).dot(d) / length).clamp(0.0, 1.0))
        };
        distance <= AREA_TOLERANCE_MM
    }
    fn cubic(
        a: Vec2,
        b: Vec2,
        c: Vec2,
        d: Vec2,
        depth: u8,
        total: &mut usize,
    ) -> Result<(), CommandError> {
        if depth >= 32 || (near(b, a, d) && near(c, a, d)) {
            return add(total);
        }
        let ab = a.lerp(b, 0.5);
        let bc = b.lerp(c, 0.5);
        let cd = c.lerp(d, 0.5);
        let abc = ab.lerp(bc, 0.5);
        let bcd = bc.lerp(cd, 0.5);
        let mid = abc.lerp(bcd, 0.5);
        cubic(a, ab, abc, mid, depth + 1, total)?;
        cubic(mid, bcd, cd, d, depth + 1, total)
    }
    add(total)?;
    let mut start = path.start;
    for seg in &path.segs {
        match *seg {
            Seg::Line(_) => add(total)?,
            Seg::Cubic(b, c, d) => cubic(start, b, c, d, 0, total)?,
        }
        start = seg.end();
    }
    if path.closed && start != path.start {
        add(total)?;
    }
    Ok(())
}

/// One object on its own (no limits that need the whole document).
///
/// # Errors
///
/// The first rule the object breaks.
pub fn object(o: &Object) -> Result<(), CommandError> {
    text(&o.name)?;
    if let Some(t) = &o.thread {
        thread(t)?;
    }
    match &o.body {
        ObjectBody::Shape {
            shape: s,
            stitch: spec,
            contours,
            knockouts,
        } => {
            shape(s)?;
            if !spec.allowed_on(s.closed) {
                return Err(CommandError::StitchNotAllowed(o.id));
            }
            // Contours on a fill and an appliqué (ADR 0020, point 1);
            // knockouts on a fill only.
            let fill = matches!(spec, StitchSpec::Fill(_));
            let applique = matches!(spec, StitchSpec::Applique(_));
            if (!fill && !applique && !contours.is_empty()) || (!fill && !knockouts.is_empty()) {
                return Err(CommandError::StitchNotAllowed(o.id));
            }
            if applique && contours.iter().any(|c| c.role == ContourRole::Add) {
                return Err(CommandError::StitchNotAllowed(o.id));
            }
            if contours.len() > MAX_CONTOURS {
                return Err(CommandError::InvalidParameter("contours"));
            }
            for contour in contours {
                if !contour.shape.closed {
                    return Err(CommandError::InvalidParameter("contours"));
                }
                shape(&contour.shape)?;
            }
            let mut flattened = 0;
            for each in std::iter::once(s).chain(contours.iter().map(|c| &c.shape)) {
                count_flattened(each, &mut flattened)?;
            }
            if knockouts.len() > MAX_KNOCKOUTS {
                return Err(CommandError::InvalidParameter("knockouts"));
            }
            let mut seen = HashSet::with_capacity(knockouts.len());
            for id in knockouts {
                if *id == o.id || !seen.insert(*id) {
                    return Err(CommandError::InvalidParameter("knockouts"));
                }
            }
            stitch(spec)
        }
        ObjectBody::StitchBlock {
            points,
            color_change_at,
        } => {
            if points.len() > MAX_BLOCK_POINTS {
                return Err(CommandError::InvalidParameter("too many block points"));
            }
            for p in points {
                point(p.pos)?;
            }
            color_change_at.map_or(Ok(()), point)
        }
        ObjectBody::Text(t) => text_object(t),
    }
}

/// A text object (ADR 0019): at most [`ricuci_text::MAX_TEXT_CHARS`]
/// characters, height in [[`MIN_TEXT_HEIGHT_MM`], [`MAX_TEXT_HEIGHT_MM`]],
/// spacing within ±[`MAX_TEXT_SPACING_MM`], curvature in [−1, 1], origin in
/// range, finite angle, font texts within [`MAX_TEXT_BYTES`], stitch
/// parameters as [`stitch`].
///
/// # Errors
///
/// [`CommandError::InvalidParameter`] naming the field,
/// [`CommandError::OutOfRange`] for the origin.
pub fn text_object(t: &TextObject) -> Result<(), CommandError> {
    let spec = &t.spec;
    if spec.text.chars().count() > ricuci_text::MAX_TEXT_CHARS {
        return Err(CommandError::InvalidParameter("text"));
    }
    within(
        "height_mm",
        spec.height_mm,
        MIN_TEXT_HEIGHT_MM,
        MAX_TEXT_HEIGHT_MM,
    )?;
    within(
        "spacing_mm",
        spec.spacing_mm,
        -MAX_TEXT_SPACING_MM,
        MAX_TEXT_SPACING_MM,
    )?;
    if let ricuci_text::TextLayout::Line { curvature } = spec.layout {
        within("curvature", curvature, -1.0, 1.0)?;
    }
    match &spec.font {
        FontRef::Builtin(_) => {}
        FontRef::Library {
            key, family, url, ..
        } => {
            text(key)?;
            text(family)?;
            text(url)?;
        }
        FontRef::Local { family, .. } => text(family)?,
    }
    point(t.placement.origin)?;
    if !t.placement.angle_deg.is_finite() {
        return Err(CommandError::InvalidParameter("angle_deg"));
    }
    match t.stitch {
        TextStitch::Satin(p) => {
            positive_at_most("density", p.density, 1.0 / MIN_STEP_MM)?;
            within("pull_comp", p.pull_comp, 0.0, MAX_OFFSET_MM)?;
            if let Some(split) = p.split_mm {
                within("split_mm", split, MIN_SPLIT_MM, MAX_SATIN_WIDTH_MM)?;
            }
            if !p.angle_deg.is_finite() {
                return Err(CommandError::InvalidParameter("angle_deg"));
            }
            Ok(())
        }
        TextStitch::Fill(p) => stitch(&StitchSpec::Fill(p)),
        TextStitch::Running(p) => stitch(&StitchSpec::Running(p)),
    }
}

/// The texts among `objects`, those of a document, within [`MAX_TEXTS`] and
/// [`MAX_TEXT_CHARACTERS`].
pub(crate) fn texts<'a>(objects: impl Iterator<Item = &'a Object>) -> Result<(), CommandError> {
    let (mut count, mut characters) = (0usize, 0usize);
    for object in objects {
        if let ObjectBody::Text(text) = &object.body {
            count += 1;
            characters = characters.saturating_add(text.spec.text.chars().count());
        }
        if count > MAX_TEXTS || characters > MAX_TEXT_CHARACTERS {
            return Err(CommandError::InvalidParameter("too many texts"));
        }
    }
    Ok(())
}

/// Document settings: a trim distance in [0, 1000] mm and an overlap in
/// [0, [`DocSettings::MAX_OVERLAP_MM`]] mm.
///
/// # Errors
///
/// [`CommandError::InvalidParameter`] naming the field.
pub fn settings(s: &DocSettings) -> Result<(), CommandError> {
    within("trim_jump_mm", s.trim_jump_mm, 0.0, 1000.0)?;
    within("overlap_mm", s.overlap_mm, 0.0, DocSettings::MAX_OVERLAP_MM)
}

/// Production data: texts within their limits (ADR 0023, point 6).
///
/// # Errors
///
/// [`CommandError::InvalidParameter`] naming the field that is too long.
pub fn production(p: &crate::production::Production) -> Result<(), CommandError> {
    use crate::production::{MAX_FIELD_BYTES, MAX_NOTES_BYTES};
    for (name, text) in [
        ("stabilizer", &p.stabilizer),
        ("needle", &p.needle),
        ("bobbin", &p.bobbin),
    ] {
        if text.len() > MAX_FIELD_BYTES {
            return Err(CommandError::InvalidParameter(name));
        }
    }
    if p.notes.len() > MAX_NOTES_BYTES {
        return Err(CommandError::InvalidParameter("notes"));
    }
    Ok(())
}

fn info(i: &DesignInfo) -> Result<(), CommandError> {
    optional_text(i.name.as_ref())?;
    optional_text(i.category.as_ref())?;
    optional_text(i.author.as_ref())?;
    optional_text(i.keywords.as_ref())?;
    optional_text(i.comments.as_ref())
}

/// The whole document (see the module rules).
///
/// # Errors
///
/// The first rule the document breaks.
pub fn document(doc: &Document) -> Result<(), CommandError> {
    if doc.objects.len() > MAX_OBJECTS {
        return Err(CommandError::TooManyObjects);
    }
    if doc.node_count() > MAX_NODES {
        return Err(CommandError::TooManyNodes);
    }
    if doc.block_point_count() > MAX_BLOCK_POINTS {
        return Err(CommandError::InvalidParameter("too many block points"));
    }
    texts(doc.objects.iter())?;
    if doc.next_id > MAX_NEXT_ID {
        return Err(CommandError::InvalidParameter("next_id"));
    }
    let mut ids = HashSet::with_capacity(doc.objects.len());
    for o in &doc.objects {
        if !ids.insert(o.id) {
            return Err(CommandError::DuplicateId(o.id));
        }
        if o.id.0 >= doc.next_id {
            return Err(CommandError::InvalidParameter("next_id"));
        }
        object(o)?;
    }
    within(
        "hoop",
        doc.hoop.width_mm,
        f64::MIN_POSITIVE,
        2.0 * MAX_COORDINATE_MM,
    )?;
    within(
        "hoop",
        doc.hoop.height_mm,
        f64::MIN_POSITIVE,
        2.0 * MAX_COORDINATE_MM,
    )?;
    optional_text(doc.hoop.name.as_ref())?;
    production(&doc.production)?;
    settings(&doc.settings)?;
    info(&doc.info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{Node, ObjectId, StitchKind};
    use ricuci_stitch::FillParams;

    fn square(id: u64) -> Object {
        let corner = |x, y| Node::new(Vec2::new(x, y), NodeKind::Corner);
        Object {
            id: ObjectId(id),
            name: "q".into(),
            thread: Some(Thread::rgb(0x0012_3456)),
            body: ObjectBody::shape(
                Shape {
                    nodes: vec![
                        corner(0.0, 0.0),
                        corner(0.0, 1.0),
                        corner(1.0, 1.0),
                        corner(1.0, 0.0),
                    ],
                    closed: true,
                },
                StitchSpec::default_for(StitchKind::Fill),
            ),
        }
    }

    #[test]
    fn a_valid_document_passes() {
        let mut doc = Document::new();
        doc.objects = vec![square(0), square(3)];
        doc.next_id = 4;
        assert_eq!(document(&doc), Ok(()));
        for kind in StitchKind::ALL {
            assert_eq!(stitch(&StitchSpec::default_for(kind)), Ok(()), "{kind:?}");
        }
    }

    #[test]
    fn broken_rules_are_named() {
        let mut doc = Document::new();
        doc.objects = vec![square(0), square(0)];
        doc.next_id = 1;
        assert_eq!(document(&doc), Err(CommandError::DuplicateId(ObjectId(0))));
        doc.objects.pop();
        doc.next_id = 0;
        assert_eq!(
            document(&doc),
            Err(CommandError::InvalidParameter("next_id"))
        );

        let mut far = square(0);
        if let ObjectBody::Shape { shape, .. } = &mut far.body {
            shape.nodes[0].pos.x = 1e9;
        }
        assert_eq!(object(&far), Err(CommandError::OutOfRange));

        let mut open_fill = square(0);
        if let ObjectBody::Shape { shape, .. } = &mut open_fill.body {
            shape.closed = false;
        }
        assert_eq!(
            object(&open_fill),
            Err(CommandError::StitchNotAllowed(ObjectId(0)))
        );

        let angle = StitchSpec::Fill(FillParams {
            angle_deg: 180.0,
            ..FillParams::default()
        });
        assert_eq!(
            stitch(&angle),
            Err(CommandError::InvalidParameter("angle_deg"))
        );
        let nan = StitchSpec::Fill(FillParams {
            density: f64::NAN,
            ..FillParams::default()
        });
        assert_eq!(stitch(&nan), Err(CommandError::InvalidParameter("density")));
    }
}
