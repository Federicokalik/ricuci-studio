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
//!
//! # Work of the boolean operations (second round of the P6 review)
//!
//! - The boolean operations of the export, of the check and of «Correggi
//!   tutto» run as **tasks**: a cover, a cover shrunk by the overlap, an
//!   intersection or a contact test of two covers, the difference of a
//!   fill. A task gets at most [`TASK_UNITS`] units of `ricuci-geom` work,
//!   and never more than its caller has left.
//! - The caller has one budget for all its tasks (export:
//!   [`DOC_WORK_UNITS`]; check: [`crate::check::CHECK_WORK_UNITS`]). A task
//!   done charges the units it spent; a task that ran out charges what it
//!   was given. A task found in the cache charges **the units it cost when
//!   it was done**; one that ran out with as many units or more stops again
//!   without being computed. So the budget, and what fits in it, depends on
//!   the document only, never on the state of the cache.
//! - A task that stops while units are left is too complex on its own
//!   ([`BooleanError::TooComplex`]); one that empties the budget stops its
//!   caller.
//! - Kept: covers and shrunk covers per object (key: the geometry and
//!   `overlap_mm`), intersections and contact tests of two covers (key: the
//!   keys of both), with their cost. [`StitchCache::retain`] drops what
//!   reads objects that are gone or changed. The areas kept have at most
//!   [`MAX_CACHED_VERTICES`] vertices; past it new ones are not kept. The
//!   stitches are bounded by the limits of the document.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ricuci_geom::{Area, BooleanError, Vec2, Work};
use ricuci_stitch::{FillParams, RunningParams, SatinParams, StitchError, StitchPoint};

use crate::area::{TASK_UNITS, cover_box, reaches, sewn_within, shrunk_within};
use crate::document::Document;
use crate::export::DOC_WORK_UNITS;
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
/// (`None` when empty), its number of vertices (the measure of the work on
/// it), its key and the keys of the object covers it was made from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cover {
    pub(crate) area: Area,
    pub(crate) bounds: Option<(Vec2, Vec2)>,
    pub(crate) vertices: usize,
    /// The geometry key of the object, or of the operation that made it.
    pub(crate) key: Fingerprint,
    /// Keys of the object covers it comes from, sorted, each once.
    pub(crate) bases: Vec<Fingerprint>,
}

impl Cover {
    /// The cover of an object whose geometry key is `key`.
    pub(crate) fn new(area: Area, key: Fingerprint) -> Self {
        Self {
            bounds: area.bounds(),
            vertices: area.vertex_count(),
            area,
            key,
            bases: vec![key],
        }
    }

    /// The intersection of the covers `a` and `b`.
    fn common(area: Area, a: &Self, b: &Self) -> Self {
        let mut bases: Vec<Fingerprint> = a.bases.iter().chain(&b.bases).copied().collect();
        bases.sort_unstable_by_key(|k| k.0);
        bases.dedup();
        Self {
            bounds: area.bounds(),
            vertices: area.vertex_count(),
            area,
            key: common_key(a.key, b.key),
            bases,
        }
    }
}

/// The key of the intersection of the covers of keys `a` and `b`.
fn common_key(a: Fingerprint, b: Fingerprint) -> Fingerprint {
    let mut h = mix_u64(FNV_OFFSET, 0x636f_6d6d_6f6e);
    h = mix_u64(h, a.0);
    Fingerprint(mix_u64(h, b.0))
}

/// The cover of an object, `None` for an object that covers nothing, or the
/// error of the geometry.
pub(crate) type Covered = Result<Option<Arc<Cover>>, BooleanError>;

/// The shared budget ran out before a task was done: the caller stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spent;

/// A boolean task kept in the cache with what it cost (module contract).
#[derive(Clone, Debug)]
pub(crate) enum Costed<T> {
    /// Done: the result, an error of the geometry included, and the units
    /// it charged.
    Done(Result<T, BooleanError>, u64),
    /// Stopped once it had spent the units it was given.
    OutOfWork(u64),
}

/// A budget of boolean work shared by many tasks (module contract).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Budget {
    left: u64,
}

impl Budget {
    /// A budget of `units`.
    pub(crate) const fn new(units: u64) -> Self {
        Self { left: units }
    }

    /// Units still available.
    pub(crate) const fn left(self) -> u64 {
        self.left
    }

    /// Takes `units` of estimated work (a test without boolean
    /// operations), or ends the budget.
    pub(crate) fn spend(&mut self, units: u64) -> Result<(), Spent> {
        if let Some(left) = self.left.checked_sub(units) {
            self.left = left;
            Ok(())
        } else {
            self.left = 0;
            Err(Spent)
        }
    }

    /// Runs the boolean task `compute`, or takes its result from `slot`
    /// with the units it cost then (module contract); `slot` keeps what to
    /// reuse. [`Spent`] when the task stopped and the budget is over.
    pub(crate) fn task<T: Clone>(
        &mut self,
        slot: &mut Option<Costed<T>>,
        compute: impl FnOnce(&mut Work) -> Result<T, BooleanError>,
    ) -> Result<Result<T, BooleanError>, Spent> {
        let available = self.left.min(TASK_UNITS);
        match slot {
            Some(Costed::Done(result, cost)) if *cost <= available => {
                self.left -= *cost;
                return Ok(result.clone());
            }
            Some(Costed::Done(..)) => return self.stop(available),
            Some(Costed::OutOfWork(given)) if available <= *given => {
                return self.stop(available);
            }
            _ => {}
        }
        let mut work = Work::new(available);
        match compute(&mut work) {
            Err(BooleanError::TooComplex) => {
                *slot = Some(Costed::OutOfWork(available));
                self.stop(available)
            }
            result => {
                let cost = work.spent().min(available);
                self.left -= cost;
                *slot = Some(Costed::Done(result.clone(), cost));
                Ok(result)
            }
        }
    }

    /// A task stopped after `available` units: an error of the geometry
    /// while units are left (the task alone is too complex), [`Spent`]
    /// otherwise.
    fn stop<T>(&mut self, available: u64) -> Result<Result<T, BooleanError>, Spent> {
        self.left -= available;
        if self.left == 0 {
            Err(Spent)
        } else {
            Ok(Err(BooleanError::TooComplex))
        }
    }
}

/// Most vertices of the areas the cache keeps (covers, shrunk covers and
/// intersections); past it a new area is computed but not kept.
pub const MAX_CACHED_VERTICES: usize = 4_000_000;

/// Vertices of a kept area task.
fn costed_vertices<T>(slot: Option<&Costed<T>>, vertices: impl Fn(&T) -> usize) -> usize {
    match slot {
        Some(Costed::Done(Ok(value), _)) => vertices(value),
        _ => 0,
    }
}

fn cover_vertices(cover: &Option<Arc<Cover>>) -> usize {
    cover.as_ref().map_or(0, |c| c.vertices)
}

/// The cover and the shrunk cover of one object.
#[derive(Clone, Debug)]
struct CoverEntry {
    /// The geometry key ([`Fingerprint::of_geometry`]).
    key: Fingerprint,
    cover: Option<Costed<Option<Arc<Cover>>>>,
    /// The bits of `overlap_mm`, and the cover shrunk by it.
    shrunk: Option<(u64, Costed<Arc<Area>>)>,
}

impl CoverEntry {
    fn vertices(&self) -> usize {
        costed_vertices(self.cover.as_ref(), cover_vertices)
            .saturating_add(costed_vertices(self.shrunk.as_ref().map(|s| &s.1), |a| {
                a.vertex_count()
            }))
    }
}

/// The stitches of one object.
#[derive(Clone, Debug)]
enum Entry {
    /// A shape without boolean operations.
    Plain(Stitched),
    /// A fill with contours or knockouts: its last boolean task (the
    /// difference) and the stitches of the result.
    Sewn(Costed<Stitched>),
}

/// An intersection of two covers in the cache: the keys of the object
/// covers it reads, and the task.
type KeptCommon = (Vec<Fingerprint>, Costed<Arc<Cover>>);

/// Cache of the stitches and of the covers of the shapes of one document.
#[derive(Clone, Debug, Default)]
pub struct StitchCache {
    entries: HashMap<ObjectId, (Fingerprint, Entry)>,
    covers: HashMap<ObjectId, CoverEntry>,
    bounds: HashMap<ObjectId, (Fingerprint, Option<Bounds>)>,
    /// Intersections of two covers, by their keys, with the keys of the
    /// object covers they read.
    commons: HashMap<(Fingerprint, Fingerprint), KeptCommon>,
    /// Contact tests of two object covers, by their keys.
    touches: HashMap<(Fingerprint, Fingerprint), Costed<bool>>,
    /// Vertices of the areas in `covers` and `commons`.
    held: usize,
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
    ///   with the area in the key (slice D of the P6), within a budget of
    ///   [`DOC_WORK_UNITS`];
    /// - a stitch block has no generated stitches: [`StitchError::EmptyGeometry`].
    ///
    /// [`Document::sewn_area`]: crate::Document::sewn_area
    pub fn stitches(&mut self, doc: &Document, object: &Object) -> Stitched {
        self.stitches_at(
            doc,
            object,
            |id| doc.index_of(id),
            &mut Budget::new(DOC_WORK_UNITS),
        )
    }

    /// As [`Self::stitches`]; `position` gives the place of an object in the
    /// sewing order, from one map built for the whole export; the boolean
    /// tasks charge `budget` (module contract).
    pub(crate) fn stitches_at(
        &mut self,
        doc: &Document,
        object: &Object,
        position: impl Fn(ObjectId) -> Option<usize>,
        budget: &mut Budget,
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
                let Some(index) = position(object.id) else {
                    return Err(StitchError::EmptyGeometry);
                };
                // Knockouts that exist, are sewn after the object and whose
                // box can reach the box of the object: one that cannot
                // changes nothing and costs nothing, and moving it far away
                // keeps the stitches of the object in the cache (dragging a
                // shape over many fills that it knocks out).
                let own = self.bounds(object);
                let mut live = Vec::new();
                for id in knockouts {
                    let Some(above) = position(*id).filter(|&i| i > index) else {
                        continue;
                    };
                    let knockout = &doc.objects[above];
                    if let ObjectBody::Shape {
                        shape,
                        stitch,
                        contours,
                        ..
                    } = &knockout.body
                        && reaches(own, cover_box(knockout, self.bounds(knockout)))
                    {
                        live.push(above);
                        hash = mix_u64(hash, id.0);
                        hash = mix_u64(hash, Fingerprint::of(shape, stitch).0);
                        hash = mix_u64(hash, contours.len() as u64);
                        for contour in contours {
                            hash = mix_u64(hash, contour.role as u64);
                            hash = mix_u64(hash, Fingerprint::of(&contour.shape, stitch).0);
                        }
                    }
                }
                let fingerprint = Fingerprint(hash);
                let refused = |error: BooleanError| match error {
                    BooleanError::TooManyVertices | BooleanError::TooComplex => {
                        StitchError::TooLarge
                    }
                    _ => StitchError::NonFinite,
                };
                // The tasks in a fixed order: the cover, the cover and the
                // shrunk cover of every live knockout, the difference.
                let cover = match self.cover(object, budget) {
                    Ok(Ok(Some(cover))) => cover,
                    Ok(Ok(None)) => return Err(StitchError::EmptyGeometry),
                    Ok(Err(error)) => return Err(refused(error)),
                    Err(Spent) => return Err(StitchError::TooLarge),
                };
                let mut cuts = Vec::with_capacity(live.len());
                for above in live {
                    match self.shrunk(&doc.objects[above], doc.settings.overlap_mm, budget) {
                        Ok(Ok(Some(area))) => cuts.push(area),
                        Ok(Ok(None)) => {}
                        Ok(Err(error)) => return Err(refused(error)),
                        Err(Spent) => return Err(StitchError::TooLarge),
                    }
                }
                let mut slot = match self.entries.remove(&object.id) {
                    Some((key, Entry::Sewn(costed))) if key == fingerprint => Some(costed),
                    _ => None,
                };
                let result = budget.task(&mut slot, |work| {
                    let cuts: Vec<&Area> = cuts.iter().map(|c| c.as_ref()).collect();
                    let area = sewn_within(&cover.area, &cuts, work)?;
                    Ok(fill_pieces(doc, &area, params))
                });
                if let Some(slot) = slot {
                    self.entries
                        .insert(object.id, (fingerprint, Entry::Sewn(slot)));
                }
                match result {
                    Ok(Ok(stitched)) => stitched,
                    Ok(Err(error)) => Err(refused(error)),
                    Err(Spent) => Err(StitchError::TooLarge),
                }
            }
            ObjectBody::Shape { shape, stitch, .. } => {
                self.shape_stitches(object.id, shape, stitch)
            }
            ObjectBody::StitchBlock { .. } => Err(StitchError::EmptyGeometry),
        }
    }

    /// The cover entry of `id` for the geometry key `key`, emptied when the
    /// key changed.
    fn cover_entry(&mut self, id: ObjectId, key: Fingerprint) -> &mut CoverEntry {
        let entry = self.covers.entry(id).or_insert(CoverEntry {
            key,
            cover: None,
            shrunk: None,
        });
        if entry.key != key {
            self.held = self.held.saturating_sub(entry.vertices());
            *entry = CoverEntry {
                key,
                cover: None,
                shrunk: None,
            };
        }
        entry
    }

    /// Whether `vertices` more fit in the cache; if so they are counted.
    fn room(&mut self, vertices: usize) -> bool {
        let held = self.held.saturating_add(vertices);
        if held > MAX_CACHED_VERTICES {
            return false;
        }
        self.held = held;
        true
    }

    /// The cover of `object` ([`Object::coverage`]), a task of `budget`.
    pub(crate) fn cover(&mut self, object: &Object, budget: &mut Budget) -> Result<Covered, Spent> {
        let ObjectBody::Shape {
            shape,
            stitch,
            contours,
            ..
        } = &object.body
        else {
            return Ok(Ok(None));
        };
        if matches!(stitch, StitchSpec::Running(_)) {
            return Ok(Ok(None));
        }
        let key = Fingerprint::of_geometry(shape, stitch, contours);
        let entry = self.cover_entry(object.id, key);
        let mut slot = entry.cover.take();
        let before = costed_vertices(slot.as_ref(), cover_vertices);
        self.held = self.held.saturating_sub(before);
        let result = budget.task(&mut slot, |work| {
            object
                .coverage_within(work)
                .map(|area| area.map(|area| Arc::new(Cover::new(area, key))))
        });
        if self.room(costed_vertices(slot.as_ref(), cover_vertices))
            && let Some(entry) = self.covers.get_mut(&object.id)
        {
            entry.cover = slot;
        }
        result
    }

    /// The cover of `object` shrunk by `overlap_mm`, after its cover: two
    /// tasks of `budget`.
    pub(crate) fn shrunk(
        &mut self,
        object: &Object,
        overlap_mm: f64,
        budget: &mut Budget,
    ) -> Result<Result<Option<Arc<Area>>, BooleanError>, Spent> {
        let cover = match self.cover(object, budget)? {
            Ok(Some(cover)) => cover,
            Ok(None) => return Ok(Ok(None)),
            Err(error) => return Ok(Err(error)),
        };
        let bits = overlap_mm.to_bits();
        let entry = self.cover_entry(object.id, cover.key);
        let old = entry.shrunk.take();
        let vertices = |a: &Arc<Area>| a.vertex_count();
        self.held = self
            .held
            .saturating_sub(costed_vertices(old.as_ref().map(|s| &s.1), vertices));
        let mut slot = old.filter(|(b, _)| *b == bits).map(|(_, costed)| costed);
        let result = budget.task(&mut slot, |work| {
            shrunk_within(&cover.area, overlap_mm, work).map(Arc::new)
        })?;
        if let Some(costed) = slot
            && self.room(costed_vertices(Some(&costed), vertices))
            && let Some(entry) = self.covers.get_mut(&object.id)
        {
            entry.shrunk = Some((bits, costed));
        }
        Ok(result.map(|area| (!area.is_empty()).then_some(area)))
    }

    /// The intersection of the covers `a` and `b`, a task of `budget`.
    pub(crate) fn common(
        &mut self,
        a: &Cover,
        b: &Cover,
        budget: &mut Budget,
    ) -> Result<Result<Arc<Cover>, BooleanError>, Spent> {
        let key = (a.key, b.key);
        let mut slot = self.commons.remove(&key).map(|(_, costed)| {
            self.held = self
                .held
                .saturating_sub(costed_vertices(Some(&costed), |c| c.vertices));
            costed
        });
        let result = budget.task(&mut slot, |work| {
            a.area
                .intersection_within(&b.area, work)
                .map(|area| Arc::new(Cover::common(area, a, b)))
        });
        if let Some(costed) = slot
            && self.room(costed_vertices(Some(&costed), |c| c.vertices))
        {
            let mut bases: Vec<Fingerprint> = a.bases.iter().chain(&b.bases).copied().collect();
            bases.sort_unstable_by_key(|k| k.0);
            bases.dedup();
            self.commons.insert(key, (bases, costed));
        }
        result
    }

    /// Whether the covers `a` and `b` share a point
    /// (`Area::touches_or_overlaps`), a task of `budget`.
    pub(crate) fn touch(
        &mut self,
        a: &Cover,
        b: &Cover,
        budget: &mut Budget,
    ) -> Result<Result<bool, BooleanError>, Spent> {
        let key = (a.key, b.key);
        let mut slot = self.touches.remove(&key);
        let result = budget.task(&mut slot, |work| {
            a.area.touches_or_overlaps_within(&b.area, work)
        });
        if let Some(costed) = slot {
            self.touches.insert(key, costed);
        }
        result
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
        if let Some((old, Entry::Plain(result))) = self.entries.get(&id)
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
        self.entries
            .insert(id, (fingerprint, Entry::Plain(result.clone())));
        result
    }

    /// Drops the entries of the objects that are no longer in `doc`, the
    /// covers of shapes that changed and the tests that read them.
    pub fn retain(&mut self, doc: &Document) {
        let ids: HashSet<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
        let keys: HashSet<Fingerprint> = doc
            .objects
            .iter()
            .filter_map(|o| match &o.body {
                ObjectBody::Shape {
                    shape,
                    stitch,
                    contours,
                    ..
                } => Some(Fingerprint::of_geometry(shape, stitch, contours)),
                ObjectBody::StitchBlock { .. } => None,
            })
            .collect();
        let held = &mut self.held;
        self.entries.retain(|id, _| ids.contains(id));
        self.covers.retain(|id, entry| {
            let keep = ids.contains(id) && keys.contains(&entry.key);
            if !keep {
                *held = held.saturating_sub(entry.vertices());
            }
            keep
        });
        self.bounds.retain(|id, _| ids.contains(id));
        self.commons.retain(|_, (bases, costed)| {
            let keep = bases.iter().all(|k| keys.contains(k));
            if !keep {
                *held = held.saturating_sub(costed_vertices(Some(&*costed), |c| c.vertices));
            }
            keep
        });
        self.touches
            .retain(|(a, b), _| keys.contains(a) && keys.contains(b));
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

    fn square_area(work: &mut Work) -> Result<Area, BooleanError> {
        let ring = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        Area::from_rings_within(&[ring], ricuci_geom::FillRule::NonZero, work)
    }

    fn not_computed(_: &mut Work) -> Result<Area, BooleanError> {
        panic!("the task was computed")
    }

    /// The units a task charges depend on the task, not on the cache.
    #[test]
    fn a_task_charges_what_it_cost() {
        const PLENTY: u64 = 1_000_000;
        let mut slot = None;
        let mut budget = Budget::new(PLENTY);
        let area = budget.task(&mut slot, square_area).unwrap().unwrap();
        let cost = PLENTY - budget.left();
        assert!(cost > 0);
        // Reused: the same units, nothing computed.
        let mut again = Budget::new(PLENTY);
        assert_eq!(again.task(&mut slot, not_computed), Ok(Ok(area.clone())));
        assert_eq!(again.left(), PLENTY - cost);
        // One unit short: stopped, and the budget is over, cold or warm.
        let mut cold = None;
        for slot in [&mut slot, &mut cold] {
            let mut short = Budget::new(cost - 1);
            assert_eq!(short.task(slot, square_area), Err(Spent));
            assert_eq!(short.left(), 0);
        }
        assert!(matches!(cold, Some(Costed::OutOfWork(given)) if given == cost - 1));
        // Kept as stopped: as many units stop again without computing, more
        // compute it.
        let mut same = Budget::new(cost - 1);
        assert_eq!(same.task(&mut cold, not_computed), Err(Spent));
        let mut enough = Budget::new(cost);
        assert_eq!(enough.task(&mut cold, square_area), Ok(Ok(area)));
        assert_eq!(enough.left(), 0);
        // A task that stops with units left is too complex on its own.
        let mut alone = Some(Costed::OutOfWork(TASK_UNITS));
        let mut large = Budget::new(3 * TASK_UNITS);
        assert_eq!(
            large.task(&mut alone, not_computed),
            Ok(Err(BooleanError::TooComplex))
        );
        assert_eq!(large.left(), 2 * TASK_UNITS);
        // Estimated work.
        let mut quick = Budget::new(10);
        assert_eq!(quick.spend(10), Ok(()));
        assert_eq!(quick.spend(1), Err(Spent));
    }

    /// `retain` drops the covers and the tests of objects that changed or
    /// are gone, and the count of kept vertices with them.
    #[test]
    fn retain_drops_what_changed() {
        let fill = |id: u64, x: f64| Object {
            id: ObjectId(id),
            name: String::new(),
            thread: None,
            body: ObjectBody::shape(
                Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
                StitchSpec::Fill(FillParams::default()),
            ),
        };
        let mut doc = Document::new();
        doc.objects = vec![fill(0, 0.0), fill(1, 5.0)];
        let mut cache = StitchCache::new();
        let mut budget = Budget::new(TASK_UNITS);
        let covers: Vec<Arc<Cover>> = doc
            .objects
            .iter()
            .map(|o| cache.cover(o, &mut budget).unwrap().unwrap().unwrap())
            .collect();
        let common = cache.common(&covers[0], &covers[1], &mut budget);
        assert!(matches!(common, Ok(Ok(c)) if c.area.area() == 50.0));
        assert!(cache.touch(&covers[0], &covers[1], &mut budget) == Ok(Ok(true)));
        assert_eq!(cache.held, 4 + 4 + 4);
        cache.retain(&doc);
        assert_eq!((cache.covers.len(), cache.commons.len()), (2, 1));
        doc.objects[1] = fill(1, 6.0);
        cache.retain(&doc);
        assert_eq!(cache.covers.len(), 1);
        assert!(cache.commons.is_empty() && cache.touches.is_empty());
        assert_eq!(cache.held, 4);
        cache.retain(&Document::new());
        assert!(cache.covers.is_empty());
        assert_eq!(cache.held, 0);
    }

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
