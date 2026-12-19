// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stitches of each shape, generated once and kept (ADR 0013, point 8),
//! and the covers of the objects for the check (ADR 0017, point 7).
//!
//! # Contract
//!
//! - The key of an entry is the object id plus the [`Fingerprint`] of its
//!   shape and stitch parameters. A changed fingerprint regenerates; one
//!   entry per object.
//! - Generation calls `ricuci_stitch::{running, satin_line, fill}` on
//!   `Shape::to_path()` (a fill on `Region::new(path)`).
//! - A shape that cannot be stitched keeps its error: the app shows it and the
//!   export skips the object.
//! - The cover ([`Object::coverage`]) and the bounding box
//!   ([`Object::bounds`]) of a shape are kept too, with the key of what they
//!   read: shape, contours, stitch type and satin width. An error of the
//!   geometry is kept like a result.
//! - Deterministic: the same shape and parameters give the same stitches.

use std::borrow::Cow;
use std::{collections::HashMap, sync::Arc};

use ricuci_geom::{Area, BooleanError, Vec2};
use ricuci_stitch::{FillParams, RunningParams, SatinParams, StitchError, StitchPoint};

use crate::document::Document;
use crate::object::{Bounds, Contour, NodeKind, Object, ObjectBody, ObjectId, Shape, StitchSpec};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// FNV-1a step over `bytes`.
fn mix(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, byte| (h ^ u64::from(*byte)).wrapping_mul(FNV_PRIME))
}

fn mix_u64(h: u64, value: u64) -> u64 {
    mix(h, &value.to_le_bytes())
}

/// The shape in the hash: closed flag, node count, then every node.
fn mix_shape(mut h: u64, shape: &Shape) -> u64 {
    h = mix(h, &[u8::from(shape.closed)]);
    h = mix_u64(h, shape.nodes.len() as u64);
    for node in &shape.nodes {
        h = mix_u64(h, node.pos.x.to_bits());
        h = mix_u64(h, node.pos.y.to_bits());
        match node.kind {
            NodeKind::Auto => h = mix(h, &[0]),
            NodeKind::Curve {
                handle_in,
                handle_out,
            } => {
                h = mix(h, &[1]);
                for v in [handle_in.x, handle_in.y, handle_out.x, handle_out.y] {
                    h = mix_u64(h, v.to_bits());
                }
            }
            NodeKind::Corner => h = mix(h, &[2]),
        }
    }
    h
}

/// FNV-1a 64-bit fingerprint of a shape and its stitch parameters: every
/// `f64` by its bits, every enum by its index, in field order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub u64);

impl Fingerprint {
    /// The fingerprint of `shape` sewn with `stitch`.
    #[must_use]
    pub fn of(shape: &Shape, stitch: &StitchSpec) -> Self {
        let mut h = mix_shape(FNV_OFFSET, shape);
        match *stitch {
            StitchSpec::Running(RunningParams {
                pitch,
                passes,
                curve_tolerance,
                long_tie,
            }) => {
                h = mix(h, &[0]);
                h = mix_u64(h, pitch.to_bits());
                h = mix(h, &[passes]);
                h = mix_u64(h, curve_tolerance.to_bits());
                h = mix(h, &[u8::from(long_tie)]);
            }
            StitchSpec::Satin(SatinParams {
                width,
                density,
                underlay,
                half_stitch,
                split_mm,
            }) => {
                h = mix(h, &[1]);
                h = mix_u64(h, width.to_bits());
                h = mix_u64(h, density.to_bits());
                h = mix(h, &[u8::from(underlay), u8::from(half_stitch)]);
                // Nothing for `None`: the fingerprints of the P5 stay.
                if let Some(split) = split_mm {
                    h = mix(h, &[1]);
                    h = mix_u64(h, split.to_bits());
                }
            }
            StitchSpec::Fill(FillParams {
                density,
                angle_deg,
                pitch,
                frequency,
                pull_comp,
                underlay,
                underlay_spacing,
                underlay_inset,
            }) => {
                h = mix(h, &[2]);
                for v in [density, angle_deg, pitch, frequency, pull_comp] {
                    h = mix_u64(h, v.to_bits());
                }
                h = mix(h, &[u8::from(underlay)]);
                for v in [underlay_spacing, underlay_inset] {
                    h = mix_u64(h, v.to_bits());
                }
            }
        }
        Self(h)
    }

    /// The key of what the cover ([`Object::coverage`]) and the bounding box
    /// ([`Object::bounds`]) of a shape read: shape, contours, stitch type and
    /// satin width.
    fn of_geometry(shape: &Shape, stitch: &StitchSpec, contours: &[Contour]) -> Self {
        let mut h = mix_shape(FNV_OFFSET, shape);
        match stitch {
            StitchSpec::Running(_) => h = mix(h, &[0]),
            StitchSpec::Satin(p) => {
                h = mix(h, &[1]);
                h = mix_u64(h, p.width.to_bits());
            }
            StitchSpec::Fill(_) => h = mix(h, &[2]),
        }
        h = mix_u64(h, contours.len() as u64);
        for contour in contours {
            h = mix_u64(h, contour.role as u64);
            h = mix_shape(h, &contour.shape);
        }
        Self(h)
    }
}

/// The stitches of one shape, or why it has none.
pub type Stitched = Result<Arc<[StitchPoint]>, StitchError>;

/// The cover of an object as the check uses it: the area, its bounding box
/// (`None` when empty) and its number of vertices, the measure of the work
/// on it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cover {
    pub(crate) area: Area,
    pub(crate) bounds: Option<(Vec2, Vec2)>,
    pub(crate) vertices: usize,
}

impl Cover {
    pub(crate) fn new(area: Area) -> Self {
        Self {
            bounds: area.bounds(),
            vertices: area.vertex_count(),
            area,
        }
    }
}

/// The cover of an object, `None` for an object that covers nothing, or the
/// error of the geometry.
pub(crate) type Covered = Result<Option<Arc<Cover>>, BooleanError>;

/// Whether the cover `knockout` can reach an object inside `bounds`: their
/// boxes meet. A cover in error counts as reaching (the sewn area then
/// reports the error).
fn reaches(bounds: Option<Bounds>, knockout: &Covered) -> bool {
    match (bounds, knockout) {
        (Some(b), Ok(Some(cover))) => cover.bounds.is_some_and(|(min, max)| {
            b.min.x <= max.x && min.x <= b.max.x && b.min.y <= max.y && min.y <= b.max.y
        }),
        (_, Ok(None)) => false,
        _ => true,
    }
}

/// Cache of the stitches and of the covers of the shapes of one document.
#[derive(Clone, Debug, Default)]
pub struct StitchCache {
    entries: HashMap<ObjectId, (Fingerprint, Stitched)>,
    covers: HashMap<ObjectId, (Fingerprint, Covered)>,
    bounds: HashMap<ObjectId, (Fingerprint, Option<Bounds>)>,
}

impl StitchCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The stitches of the shape `object` of `doc` (ADR 0017, point 4):
    ///
    /// - without more contours and knockouts, [`Self::shape_stitches`]: the
    ///   path of the P5, with its curves;
    /// - otherwise the sewn area ([`Document::sewn_area`]), piece by piece,
    ///   with the area in the key (slice D of the P6);
    /// - a stitch block has no generated stitches: [`StitchError::EmptyGeometry`].
    ///
    /// [`Document::sewn_area`]: crate::Document::sewn_area
    pub fn stitches(&mut self, doc: &Document, object: &Object) -> Stitched {
        self.stitches_at(doc, object, |id| doc.index_of(id))
    }

    /// As [`Self::stitches`]; `position` gives the place of an object in the
    /// sewing order, from one map built for the whole export.
    pub(crate) fn stitches_at(
        &mut self,
        doc: &Document,
        object: &Object,
        position: impl Fn(ObjectId) -> Option<usize>,
    ) -> Stitched {
        match &object.body {
            ObjectBody::Shape {
                shape,
                stitch,
                contours,
                knockouts,
            } if contours.is_empty() && knockouts.is_empty() => {
                self.shape_stitches(object.id, shape, stitch)
            }
            ObjectBody::Shape {
                shape,
                stitch: StitchSpec::Fill(params),
                contours,
                knockouts,
            } => {
                let mut hash = Fingerprint::of(shape, &StitchSpec::Fill(*params)).0;
                hash = mix_u64(hash, 0x7069_6563_6573);
                hash = mix_u64(hash, doc.settings.overlap_mm.to_bits());
                hash = mix_u64(hash, doc.settings.trim_jump_mm.to_bits());
                hash = mix_u64(hash, contours.len() as u64);
                for contour in contours {
                    hash = mix_u64(hash, contour.role as u64);
                    hash = mix_u64(
                        hash,
                        Fingerprint::of(&contour.shape, &StitchSpec::Fill(*params)).0,
                    );
                }
                let index = position(object.id);
                // Knockouts that exist, are sewn after the object and whose
                // box meets the box of the object: one that cannot reach the
                // cover changes nothing, and moving it far away keeps the
                // stitches of the object in the cache (dragging a shape over
                // many fills that it knocks out).
                let mut live = false;
                let own_bounds = self.bounds(object);
                if let Some(index) = index {
                    for id in knockouts {
                        if let Some(above) = position(*id).filter(|&i| i > index)
                            && reaches(own_bounds, &self.coverage(&doc.objects[above]))
                            && let ObjectBody::Shape {
                                shape,
                                stitch,
                                contours,
                                ..
                            } = &doc.objects[above].body
                        {
                            live = true;
                            hash = mix_u64(hash, id.0);
                            hash = mix_u64(hash, Fingerprint::of(shape, stitch).0);
                            hash = mix_u64(hash, contours.len() as u64);
                            for contour in contours {
                                hash = mix_u64(hash, contour.role as u64);
                                hash = mix_u64(hash, Fingerprint::of(&contour.shape, stitch).0);
                            }
                        }
                    }
                }
                let fingerprint = Fingerprint(hash);
                if let Some((old, result)) = self.entries.get(&object.id)
                    && *old == fingerprint
                {
                    return result.clone();
                }
                // Without a live knockout the sewn area is the cover
                // (`Document::sewn_area`), already in the cache.
                let cover;
                let sewn = if index.is_some() && !live {
                    cover = self.coverage(object);
                    match &cover {
                        Ok(Some(c)) => Ok(Some(Cow::Borrowed(&c.area))),
                        Ok(None) => Ok(None),
                        Err(error) => Err(error.clone()),
                    }
                } else {
                    doc.sewn_area(object.id).map(|area| area.map(Cow::Owned))
                };
                let result = sewn
                    .map_err(|error| match error {
                        BooleanError::TooManyVertices | BooleanError::TooComplex => {
                            StitchError::TooLarge
                        }
                        _ => StitchError::NonFinite,
                    })
                    .and_then(|area| {
                        let area = area.ok_or(StitchError::EmptyGeometry)?;
                        fill_pieces(doc, &area, params)
                    });
                self.entries
                    .insert(object.id, (fingerprint, result.clone()));
                result
            }
            ObjectBody::Shape { shape, stitch, .. } => {
                self.shape_stitches(object.id, shape, stitch)
            }
            ObjectBody::StitchBlock { .. } => Err(StitchError::EmptyGeometry),
        }
    }

    /// The cover of `object` ([`Object::coverage`]), computed when its key
    /// changed.
    pub(crate) fn coverage(&mut self, object: &Object) -> Covered {
        let ObjectBody::Shape {
            shape,
            stitch,
            contours,
            ..
        } = &object.body
        else {
            return Ok(None);
        };
        if matches!(stitch, StitchSpec::Running(_)) {
            return Ok(None);
        }
        let key = Fingerprint::of_geometry(shape, stitch, contours);
        if let Some((old, cover)) = self.covers.get(&object.id)
            && *old == key
        {
            return cover.clone();
        }
        let cover = object
            .coverage()
            .map(|area| area.map(|area| Arc::new(Cover::new(area))));
        self.covers.insert(object.id, (key, cover.clone()));
        cover
    }

    /// The bounding box of `object` ([`Object::bounds`]), computed when its
    /// key changed; a stitch block's is not kept.
    pub(crate) fn bounds(&mut self, object: &Object) -> Option<Bounds> {
        let ObjectBody::Shape {
            shape,
            stitch,
            contours,
            ..
        } = &object.body
        else {
            return object.bounds();
        };
        let key = Fingerprint::of_geometry(shape, stitch, contours);
        if let Some((old, bounds)) = self.bounds.get(&object.id)
            && *old == key
        {
            return *bounds;
        }
        let bounds = object.bounds();
        self.bounds.insert(object.id, (key, bounds));
        bounds
    }

    /// The stitches of the plain shape object `id` (its main contour only),
    /// generated if its fingerprint changed.
    pub fn shape_stitches(&mut self, id: ObjectId, shape: &Shape, stitch: &StitchSpec) -> Stitched {
        let fingerprint = Fingerprint::of(shape, stitch);
        if let Some((old, result)) = self.entries.get(&id)
            && *old == fingerprint
        {
            return result.clone();
        }
        let result = shape
            .to_path()
            .ok_or(StitchError::EmptyGeometry)
            .and_then(|path| match stitch {
                StitchSpec::Running(p) => ricuci_stitch::running(&path, p),
                StitchSpec::Satin(p) => ricuci_stitch::satin_line(&path, p),
                StitchSpec::Fill(p) => ricuci_stitch::fill(&ricuci_stitch::Region::new(path), p),
            })
            .map(Arc::from);
        self.entries.insert(id, (fingerprint, result.clone()));
        result
    }

    /// Drops the entries of the objects that are no longer in `doc`.
    pub fn retain(&mut self, doc: &Document) {
        let ids: std::collections::HashSet<_> = doc.objects.iter().map(|o| o.id).collect();
        self.entries.retain(|id, _| ids.contains(id));
        self.covers.retain(|id, _| ids.contains(id));
        self.bounds.retain(|id, _| ids.contains(id));
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The cache has no entry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The stitches of the sewn `area` of a fill: piece by piece in a fixed
/// order, the nearest piece next, a trim before a jump longer than
/// `trim_jump_mm` (ADR 0017, point 4).
fn fill_pieces(
    doc: &Document,
    area: &Area,
    params: &FillParams,
) -> Result<Arc<[StitchPoint]>, StitchError> {
    let mut pieces = Vec::new();
    let mut count = 0usize;
    for piece in &area.pieces {
        let stitches = ricuci_stitch::fill(&piece.to_region(), params)?;
        count = count.saturating_add(stitches.len());
        if count > ricuci_stitch::MAX_STITCHES as usize {
            return Err(StitchError::TooLarge);
        }
        pieces.push(stitches);
    }
    let mut points: Vec<StitchPoint> = Vec::new();
    while !pieces.is_empty() {
        let chosen = if let Some(last) = points.last() {
            pieces
                .iter()
                .enumerate()
                .min_by_key(|(_, piece)| {
                    piece.first().map_or(i128::MAX, |p| {
                        let dx = i128::from(p.x) - i128::from(last.x);
                        let dy = i128::from(p.y) - i128::from(last.y);
                        dx * dx + dy * dy
                    })
                })
                .map_or(0, |(i, _)| i)
        } else {
            0
        };
        let piece = pieces.remove(chosen);
        if let (Some(last), Some(first)) = (points.last().copied(), piece.first()) {
            let dx = f64::from(first.x) - f64::from(last.x);
            let dy = f64::from(first.y) - f64::from(last.y);
            let limit = doc.settings.trim_jump_mm * 10.0;
            if dx * dx + dy * dy > limit * limit {
                points.push(StitchPoint {
                    kind: ricuci_stitch::Kind::Trim,
                    ..last
                });
            }
        }
        if points.len().saturating_add(piece.len()) > ricuci_stitch::MAX_STITCHES as usize {
            return Err(StitchError::TooLarge);
        }
        points.extend(piece);
    }
    Ok(Arc::from(points))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_stitch::{FillParams, RunningParams, Vec2};

    #[test]
    fn cache_reuses_and_replaces_results() {
        let mut cache = StitchCache::new();
        let mut shape = Shape::rect(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
        let stitch = StitchSpec::Running(RunningParams::default());
        let a = cache.shape_stitches(ObjectId(1), &shape, &stitch).unwrap();
        let b = cache.shape_stitches(ObjectId(1), &shape, &stitch).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        shape.nodes[0].pos.x += 1.0;
        let c = cache.shape_stitches(ObjectId(1), &shape, &stitch).unwrap();
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(cache.len(), 1);
        cache.retain(&Document::new());
        assert!(cache.is_empty());
    }

    #[test]
    fn fingerprint_depends_on_geometry_and_parameters() {
        let shape = Shape::rect(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
        let p = RunningParams::default();
        let spec = StitchSpec::Running(p);
        let hash = Fingerprint::of(&shape, &spec);
        assert_eq!(hash, Fingerprint::of(&shape, &spec));
        for changed in [
            RunningParams { pitch: 3.0, ..p },
            RunningParams { passes: 3, ..p },
            RunningParams {
                curve_tolerance: 0.2,
                ..p
            },
            RunningParams {
                long_tie: true,
                ..p
            },
        ] {
            assert_ne!(hash, Fingerprint::of(&shape, &StitchSpec::Running(changed)));
        }
        assert_ne!(
            hash,
            Fingerprint::of(&shape, &StitchSpec::Fill(FillParams::default()))
        );
        let mut changed = shape.clone();
        changed.closed = false;
        assert_ne!(hash, Fingerprint::of(&changed, &spec));
    }

    #[test]
    fn a_stitch_error_is_cached() {
        use crate::object::{Node, NodeKind};
        // A fill on an open shape: the engine refuses it. (A concave shape
        // was the example of the P5; the P6 fills it.)
        let shape = Shape {
            nodes: [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]
                .into_iter()
                .map(|(x, y)| Node::new(Vec2::new(x, y), NodeKind::Corner))
                .collect(),
            closed: false,
        };
        let stitch = StitchSpec::Fill(FillParams::default());
        let mut cache = StitchCache::new();
        let first = cache.shape_stitches(ObjectId(2), &shape, &stitch);
        assert!(first.is_err());
        assert_eq!(cache.shape_stitches(ObjectId(2), &shape, &stitch), first);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn fingerprint_covers_satin_and_fill_fields() {
        let shape = Shape::rect(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
        let satin = SatinParams::default();
        let baseline = Fingerprint::of(&shape, &StitchSpec::Satin(satin));
        for value in [
            SatinParams {
                width: 3.0,
                ..satin
            },
            SatinParams {
                density: 3.0,
                ..satin
            },
            SatinParams {
                underlay: false,
                ..satin
            },
            SatinParams {
                half_stitch: false,
                ..satin
            },
        ] {
            assert_ne!(baseline, Fingerprint::of(&shape, &StitchSpec::Satin(value)));
        }
        let fill = FillParams::default();
        let baseline = Fingerprint::of(&shape, &StitchSpec::Fill(fill));
        for value in [
            FillParams {
                density: 3.0,
                ..fill
            },
            FillParams {
                angle_deg: 30.0,
                ..fill
            },
            FillParams { pitch: 3.0, ..fill },
            FillParams {
                frequency: 0.5,
                ..fill
            },
            FillParams {
                pull_comp: 0.5,
                ..fill
            },
            FillParams {
                underlay: false,
                ..fill
            },
            FillParams {
                underlay_spacing: 3.0,
                ..fill
            },
            FillParams {
                underlay_inset: 0.5,
                ..fill
            },
        ] {
            assert_ne!(baseline, Fingerprint::of(&shape, &StitchSpec::Fill(value)));
        }
    }
}
