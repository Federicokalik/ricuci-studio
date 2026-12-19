// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stitches of each shape, generated once and kept (ADR 0013, point 8).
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
//! - Deterministic: the same shape and parameters give the same stitches.

use std::{collections::HashMap, sync::Arc};

use ricuci_stitch::{FillParams, RunningParams, SatinParams, StitchError, StitchPoint};

use crate::document::Document;
use crate::object::{NodeKind, Object, ObjectBody, ObjectId, Shape, StitchSpec};

/// FNV-1a 64-bit fingerprint of a shape and its stitch parameters: every
/// `f64` by its bits, every enum by its index, in field order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub u64);

impl Fingerprint {
    /// The fingerprint of `shape` sewn with `stitch`.
    #[must_use]
    pub fn of(shape: &Shape, stitch: &StitchSpec) -> Self {
        let mut h = 0xcbf29ce484222325_u64;
        let mut add = |bytes: &[u8]| {
            for byte in bytes {
                h = (h ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
            }
        };
        add(&[u8::from(shape.closed)]);
        add(&(shape.nodes.len() as u64).to_le_bytes());
        for node in &shape.nodes {
            add(&node.pos.x.to_bits().to_le_bytes());
            add(&node.pos.y.to_bits().to_le_bytes());
            match node.kind {
                NodeKind::Auto => add(&[0]),
                NodeKind::Curve {
                    handle_in,
                    handle_out,
                } => {
                    add(&[1]);
                    for v in [handle_in.x, handle_in.y, handle_out.x, handle_out.y] {
                        add(&v.to_bits().to_le_bytes());
                    }
                }
                NodeKind::Corner => add(&[2]),
            }
        }
        match *stitch {
            StitchSpec::Running(RunningParams {
                pitch,
                passes,
                curve_tolerance,
                long_tie,
            }) => {
                add(&[0]);
                add(&pitch.to_bits().to_le_bytes());
                add(&[passes]);
                add(&curve_tolerance.to_bits().to_le_bytes());
                add(&[u8::from(long_tie)]);
            }
            StitchSpec::Satin(SatinParams {
                width,
                density,
                underlay,
                half_stitch,
                split_mm,
            }) => {
                add(&[1]);
                add(&width.to_bits().to_le_bytes());
                add(&density.to_bits().to_le_bytes());
                add(&[u8::from(underlay), u8::from(half_stitch)]);
                // Nothing for `None`: the fingerprints of the P5 stay.
                if let Some(split) = split_mm {
                    add(&[1]);
                    add(&split.to_bits().to_le_bytes());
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
                add(&[2]);
                for v in [density, angle_deg, pitch, frequency, pull_comp] {
                    add(&v.to_bits().to_le_bytes());
                }
                add(&[u8::from(underlay)]);
                for v in [underlay_spacing, underlay_inset] {
                    add(&v.to_bits().to_le_bytes());
                }
            }
        }
        Self(h)
    }
}

/// The stitches of one shape, or why it has none.
pub type Stitched = Result<Arc<[StitchPoint]>, StitchError>;

/// Cache of the stitches of the shapes of one document.
#[derive(Clone, Debug, Default)]
pub struct StitchCache {
    entries: HashMap<ObjectId, (Fingerprint, Stitched)>,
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
                let mut add = |value: u64| {
                    for byte in value.to_le_bytes() {
                        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                    }
                };
                add(0x706965636573);
                add(doc.settings.overlap_mm.to_bits());
                add(doc.settings.trim_jump_mm.to_bits());
                add(contours.len() as u64);
                for contour in contours {
                    add(contour.role as u64);
                    add(Fingerprint::of(&contour.shape, &StitchSpec::Fill(*params)).0);
                }
                if let Some(index) = doc.index_of(object.id) {
                    for id in knockouts {
                        if let Some(above) = doc.index_of(*id).filter(|&i| i > index)
                            && let ObjectBody::Shape {
                                shape,
                                stitch,
                                contours,
                                ..
                            } = &doc.objects[above].body
                        {
                            add(id.0);
                            add(Fingerprint::of(shape, stitch).0);
                            add(contours.len() as u64);
                            for contour in contours {
                                add(contour.role as u64);
                                add(Fingerprint::of(&contour.shape, stitch).0);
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
                let result = doc
                    .sewn_area(object.id)
                    .map_err(|error| match error {
                        ricuci_geom::BooleanError::TooManyVertices
                        | ricuci_geom::BooleanError::TooComplex => StitchError::TooLarge,
                        _ => StitchError::NonFinite,
                    })
                    .and_then(|area| {
                        let area = area.ok_or(StitchError::EmptyGeometry)?;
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
                            if let (Some(last), Some(first)) =
                                (points.last().copied(), piece.first())
                            {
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
                            if points.len().saturating_add(piece.len())
                                > ricuci_stitch::MAX_STITCHES as usize
                            {
                                return Err(StitchError::TooLarge);
                            }
                            points.extend(piece);
                        }
                        Ok(Arc::from(points))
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
