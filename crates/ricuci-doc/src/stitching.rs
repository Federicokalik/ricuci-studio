// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stitches of each shape, generated once and kept (ADR 0013, point 8),
//! and the covers of the objects for the check (ADR 0017, point 7).
//!
//! # Contract
//!
//! - One entry per object id, with **the inputs that define it** (third
//!   round of the P6 review, R4): the bytes of its shapes and parameters
//!   (every `f64` by its bits, every enum by its index, every length before
//!   its items) and, for a result made from other results, those results by
//!   reference (`Arc`). An entry is used only when its inputs are equal to
//!   those of now; otherwise it is computed again. The [`Fingerprint`] of
//!   the bytes (FNV-1a, 64 bits) is only the index of the tests of two
//!   covers, which keep the two covers they read: a collision costs a
//!   computation, never a wrong result.
//! - Generation calls `ricuci_stitch::{running, satin_line, fill}` on
//!   `Shape::to_path()` (a fill on `Region::new(path)`).
//! - A shape that cannot be stitched keeps its error: the app shows it and the
//!   export skips the object.
//! - The cover ([`Object::coverage`]) and the bounding box
//!   ([`Object::bounds`]) of a shape are kept too, with what they read:
//!   shape, contours, stitch type and satin width. An error of the geometry
//!   is kept like a result.
//! - **Texts** ([`crate::text`]): what a text reads is its text, layout,
//!   placement and the digest of its font (or that it is missing: a text
//!   that waited for a font is computed again once [`StitchCache::add_font`]
//!   has it). Its outline is kept with its cover; its groups of letters are
//!   the cover task, charged like the cover of a fill, also for a running
//!   stitch, which has groups but covers nothing.
//! - **Work of the texts** (P7 security review): [`StitchCache::lay_out`]
//!   lays out the texts of a document in the sewing order, within
//!   [`TEXT_WORK_UNITS`] for all of them; each charges the units its outline
//!   cost when it was made. The first text that does not fit ends the
//!   budget: it and the texts after it have no outline, no cover and no
//!   stitches ([`StitchError::TooLarge`]). The export, the check, the
//!   optimal order and an addition start with it, so they agree whatever
//!   the cache holds. The outlines it allows are always kept, apart from
//!   [`MAX_CACHED_VERTICES`]: their number is bounded by the budget.
//! - The pointer, the selection and the drawing read the outlines kept
//!   ([`StitchCache::text_rings`]) and never lay out a text.
//! - **Appliqués**: their stitches are a task of the budget of the export,
//!   with its cost, as the boolean operations below.
//! - Deterministic: the same shape and parameters give the same stitches.
//!
//! # Work of the boolean operations (second and third round of the review)
//!
//! - The boolean operations of the export, of the check, of «Correggi
//!   tutto» and of an addition run as **tasks**: a cover, a cover shrunk by
//!   the overlap, an intersection or a contact test of two covers, a step of
//!   the difference of a fill. A task gets at most [`TASK_UNITS`] units of
//!   `ricuci-geom` work, and never more than its caller has left.
//! - The caller has one budget for all its tasks (export:
//!   [`DOC_WORK_UNITS`]; check: [`crate::check::CHECK_WORK_UNITS`];
//!   addition: [`crate::auto::AUTO_WORK_UNITS`]). A task done charges the
//!   units it spent; a task that ran out charges what it was given. A task
//!   found in the cache charges **the units it cost when it was done**; one
//!   that ran out with as many units or more stops again without being
//!   computed. So the budget, and what fits in it, depends on the document
//!   only, never on the state of the cache.
//! - **Once per caller** (third round, R3): within one export, one check or
//!   one addition, a distinct task (the cover or the shrunk cover of one
//!   object, the test of one pair of covers) is charged the first time it is
//!   used, and then gives the same outcome for free. Which tasks are
//!   distinct depends on the document only.
//! - A task that stops while units are left is too complex on its own
//!   ([`BooleanError::TooComplex`]); one that empties the budget stops its
//!   caller.
//! - **Difference in steps** (R3): a fill with knockouts sews its cover
//!   minus their shrunk covers, a group of knockouts at a time
//!   ([`crate::area::STEP_VERTICES`]); every step is a task.
//! - Kept: covers and shrunk covers per object (with `overlap_mm`), the
//!   steps of the difference of each fill, intersections and contact tests
//!   of two covers, with their cost. [`StitchCache::retain`] drops what
//!   reads objects that are gone or changed. The covers, shrunk covers and
//!   intersections kept have at most [`MAX_CACHED_VERTICES`] vertices; past
//!   it new ones are not kept. The area of a step before the last is
//!   dropped once the last step is done. The stitches are bounded by the
//!   limits of the document.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use ricuci_geom::{Area, BooleanError, Vec2, Work};
use ricuci_stitch::{
    AppliqueParams, FillParams, RunningParams, SatinFillParams, SatinParams, StitchError,
    StitchPoint,
};
use ricuci_text::{FontDigest, TextLayout};

use crate::area::{TASK_UNITS, cover_box, cut_within, reaches, shrunk_within, steps};
use crate::document::Document;
use crate::export::DOC_WORK_UNITS;
use crate::fonts::FontLibrary;
use crate::object::{
    Bounds, Contour, NodeKind, Object, ObjectBody, ObjectId, Shape, StitchSpec, TextObject,
    TextStitch,
};
use crate::text::{Group, MISSING_FONT, Outline};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// FNV-1a step over `bytes`.
fn mix(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, byte| (h ^ u64::from(*byte)).wrapping_mul(FNV_PRIME))
}

/// Receives the bytes of the inputs of an entry, in a fixed order.
trait Sink {
    fn put(&mut self, bytes: &[u8]);
}

fn put_u64(sink: &mut dyn Sink, value: u64) {
    sink.put(&value.to_le_bytes());
}

fn put_f64(sink: &mut dyn Sink, value: f64) {
    put_u64(sink, value.to_bits());
}

/// The FNV-1a hash of the bytes.
struct Fnv(u64);

impl Sink for Fnv {
    fn put(&mut self, bytes: &[u8]) {
        self.0 = mix(self.0, bytes);
    }
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// Compares the bytes with kept ones, without keeping them.
struct Same<'a> {
    rest: &'a [u8],
    same: bool,
}

impl Sink for Same<'_> {
    fn put(&mut self, bytes: &[u8]) {
        if self.same {
            match self.rest.strip_prefix(bytes) {
                Some(rest) => self.rest = rest,
                None => self.same = false,
            }
        }
    }
}

/// The shape: closed flag, node count, then every node.
fn put_shape(sink: &mut dyn Sink, shape: &Shape) {
    sink.put(&[u8::from(shape.closed)]);
    put_u64(sink, shape.nodes.len() as u64);
    for node in &shape.nodes {
        put_f64(sink, node.pos.x);
        put_f64(sink, node.pos.y);
        match node.kind {
            NodeKind::Auto => sink.put(&[0]),
            NodeKind::Curve {
                handle_in,
                handle_out,
            } => {
                sink.put(&[1]);
                for v in [handle_in.x, handle_in.y, handle_out.x, handle_out.y] {
                    put_f64(sink, v);
                }
            }
            NodeKind::Corner => sink.put(&[2]),
        }
    }
}

/// The parameters of a fill, in field order.
fn put_fill(sink: &mut dyn Sink, params: &FillParams) {
    let FillParams {
        density,
        angle_deg,
        pitch,
        frequency,
        pull_comp,
        underlay,
        underlay_spacing,
        underlay_inset,
    } = *params;
    for v in [density, angle_deg, pitch, frequency, pull_comp] {
        put_f64(sink, v);
    }
    sink.put(&[u8::from(underlay)]);
    for v in [underlay_spacing, underlay_inset] {
        put_f64(sink, v);
    }
}

/// The stitch type and its parameters. Last in what it is part of: a satin
/// without `split_mm` adds nothing for it, so the fingerprints of the P5
/// stay.
fn put_stitch(sink: &mut dyn Sink, stitch: &StitchSpec) {
    match *stitch {
        StitchSpec::Running(RunningParams {
            pitch,
            passes,
            curve_tolerance,
            long_tie,
        }) => {
            sink.put(&[0]);
            put_f64(sink, pitch);
            sink.put(&[passes]);
            put_f64(sink, curve_tolerance);
            sink.put(&[u8::from(long_tie)]);
        }
        StitchSpec::Satin(SatinParams {
            width,
            density,
            underlay,
            half_stitch,
            split_mm,
        }) => {
            sink.put(&[1]);
            put_f64(sink, width);
            put_f64(sink, density);
            sink.put(&[u8::from(underlay), u8::from(half_stitch)]);
            if let Some(split) = split_mm {
                sink.put(&[1]);
                put_f64(sink, split);
            }
        }
        StitchSpec::Fill(params) => {
            sink.put(&[2]);
            put_fill(sink, &params);
        }
        StitchSpec::Applique(AppliqueParams {
            method,
            border,
            border_width,
            density,
            auto_stops,
        }) => {
            sink.put(&[3, method as u8, border as u8, u8::from(auto_stops)]);
            put_f64(sink, border_width);
            put_f64(sink, density);
        }
    }
}

/// What the cover ([`Object::coverage`]) and the bounding box
/// ([`Object::bounds`]) of a shape read: shape, stitch type and satin
/// width, contours.
fn put_geometry(sink: &mut dyn Sink, shape: &Shape, stitch: &StitchSpec, contours: &[Contour]) {
    put_shape(sink, shape);
    match stitch {
        StitchSpec::Running(_) => sink.put(&[0]),
        StitchSpec::Satin(p) => {
            sink.put(&[1]);
            put_f64(sink, p.width);
        }
        StitchSpec::Fill(_) => sink.put(&[2]),
        StitchSpec::Applique(p) => {
            sink.put(&[3]);
            put_f64(sink, p.border_width);
        }
    }
    put_u64(sink, contours.len() as u64);
    for contour in contours {
        put_u64(sink, contour.role as u64);
        put_shape(sink, &contour.shape);
    }
}

/// What the outline and the groups of a text read, with the digest of its
/// font (`None` when it is missing). The first byte is none of [`put_shape`].
fn put_text(sink: &mut dyn Sink, text: &TextObject, font: Option<FontDigest>) {
    sink.put(&[9]);
    match font {
        Some(digest) => {
            sink.put(&[1]);
            sink.put(&digest.0);
        }
        None => sink.put(&[0]),
    }
    let spec = &text.spec;
    put_u64(sink, spec.text.len() as u64);
    sink.put(spec.text.as_bytes());
    put_f64(sink, spec.height_mm);
    put_f64(sink, spec.spacing_mm);
    sink.put(&[u8::from(spec.kerning)]);
    match spec.layout {
        TextLayout::Line { curvature } => {
            sink.put(&[0]);
            put_f64(sink, curvature);
        }
        TextLayout::Monogram => sink.put(&[1]),
    }
    let placement = &text.placement;
    for v in [placement.origin.x, placement.origin.y, placement.angle_deg] {
        put_f64(sink, v);
    }
}

/// How the letters of a text are sewn.
fn put_text_stitch(sink: &mut dyn Sink, stitch: &TextStitch) {
    match *stitch {
        TextStitch::Satin(SatinFillParams {
            density,
            underlay,
            pull_comp,
            split_mm,
            angle_deg,
        }) => {
            sink.put(&[9, u8::from(underlay), u8::from(split_mm.is_some())]);
            for v in [density, pull_comp, split_mm.unwrap_or(0.0), angle_deg] {
                put_f64(sink, v);
            }
        }
        TextStitch::Fill(params) => put_stitch(sink, &StitchSpec::Fill(params)),
        TextStitch::Running(params) => put_stitch(sink, &StitchSpec::Running(params)),
    }
}

/// What the geometry of `object` reads ([`put_geometry`], [`put_text`]);
/// nothing for a stitch block.
fn put_object(sink: &mut dyn Sink, object: &Object, font: Option<FontDigest>) {
    match &object.body {
        ObjectBody::Shape {
            shape,
            stitch,
            contours,
            ..
        } => put_geometry(sink, shape, stitch, contours),
        ObjectBody::Text(text) => put_text(sink, text, font),
        ObjectBody::StitchBlock { .. } => {}
    }
}

/// The digest of the font of a text, when `fonts` has it.
fn digest_of(fonts: &FontLibrary, object: &Object) -> Option<FontDigest> {
    match &object.body {
        ObjectBody::Text(text) => fonts.get(&text.spec.font).map(ricuci_text::Font::digest),
        _ => None,
    }
}

/// A text sewn with a running stitch, or a running shape: no cover.
fn covers_nothing(object: &Object) -> bool {
    match &object.body {
        ObjectBody::Shape { stitch, .. } => matches!(stitch, StitchSpec::Running(_)),
        ObjectBody::Text(text) => matches!(text.stitch, TextStitch::Running(_)),
        ObjectBody::StitchBlock { .. } => true,
    }
}

/// The inputs of an entry as bytes (module contract).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Inputs(Box<[u8]>);

impl Inputs {
    fn of(encode: impl Fn(&mut dyn Sink)) -> Self {
        let mut bytes = Vec::new();
        encode(&mut bytes);
        Self(bytes.into_boxed_slice())
    }

    /// The inputs that `encode` writes are these.
    fn matches(&self, encode: impl Fn(&mut dyn Sink)) -> bool {
        let mut same = Same {
            rest: &self.0,
            same: true,
        };
        encode(&mut same);
        same.same && same.rest.is_empty()
    }

    fn fingerprint(&self) -> Fingerprint {
        Fingerprint(mix(FNV_OFFSET, &self.0))
    }
}

/// FNV-1a 64-bit fingerprint of a shape and its stitch parameters: every
/// `f64` by its bits, every enum by its index, in field order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub u64);

impl Fingerprint {
    /// The fingerprint of `shape` sewn with `stitch`.
    #[must_use]
    pub fn of(shape: &Shape, stitch: &StitchSpec) -> Self {
        let mut fnv = Fnv(FNV_OFFSET);
        put_shape(&mut fnv, shape);
        put_stitch(&mut fnv, stitch);
        Self(fnv.0)
    }
}

/// Whether `a` and `b` are the same stitch type with the same parameters,
/// bit for bit.
pub(crate) fn same_stitch(a: &StitchSpec, b: &StitchSpec) -> bool {
    Inputs::of(|sink| put_stitch(sink, a)).matches(|sink| put_stitch(sink, b))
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
    /// The fingerprint of the geometry of the object, or of the operation
    /// that made it: the index of the tests of two covers in the cache.
    pub(crate) key: Fingerprint,
    /// Keys of the object covers it comes from, sorted, each once.
    pub(crate) bases: Vec<Fingerprint>,
    /// The groups of letters of a text, whose pieces are those of `area`.
    pub(crate) groups: Vec<Group>,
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
            groups: Vec::new(),
        }
    }

    /// The cover of a text, with its groups of letters.
    fn of_text((area, groups): (Area, Vec<Group>), key: Fingerprint) -> Self {
        Self {
            groups,
            ..Self::new(area, key)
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
            groups: Vec::new(),
        }
    }
}

/// The key of the intersection of the covers of keys `a` and `b`.
fn common_key(a: Fingerprint, b: Fingerprint) -> Fingerprint {
    let mut h = mix(FNV_OFFSET, &0x636f_6d6d_6f6e_u64.to_le_bytes());
    h = mix(h, &a.0.to_le_bytes());
    Fingerprint(mix(h, &b.0.to_le_bytes()))
}

/// The cover of an object, `None` for an object that covers nothing, or the
/// error of the geometry.
pub(crate) type Covered = Result<Option<Arc<Cover>>, BooleanError>;

/// The shared budget ran out before a task was done: the caller stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spent;

/// What a task gives its caller: its result, an error of the geometry
/// included, or [`Spent`].
pub(crate) type Outcome<T> = Result<Result<T, BooleanError>, Spent>;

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
    ) -> Outcome<T> {
        self.charged(slot, |available| {
            let mut work = Work::new(available);
            let result = compute(&mut work);
            (result, work.spent())
        })
    }

    /// As [`Self::task`], for a task that counts its own units: `compute`
    /// gets the units available and returns its result with those it spent;
    /// [`BooleanError::TooComplex`] when it stopped for lack of units.
    fn charged<T: Clone>(
        &mut self,
        slot: &mut Option<Costed<T>>,
        compute: impl FnOnce(u64) -> (Result<T, BooleanError>, u64),
    ) -> Outcome<T> {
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
        match compute(available) {
            (Err(BooleanError::TooComplex), _) => {
                *slot = Some(Costed::OutOfWork(available));
                self.stop(available)
            }
            (result, spent) => {
                let cost = spent.min(available);
                self.left -= cost;
                *slot = Some(Costed::Done(result.clone(), cost));
                Ok(result)
            }
        }
    }

    /// A task stopped after `available` units: an error of the geometry
    /// while units are left (the task alone is too complex), [`Spent`]
    /// otherwise.
    fn stop<T>(&mut self, available: u64) -> Outcome<T> {
        self.left -= available;
        if self.left == 0 {
            Err(Spent)
        } else {
            Ok(Err(BooleanError::TooComplex))
        }
    }
}

/// The covers and shrunk covers that one export reads, each charged to its
/// budget the first time (module contract), by place in the sewing order.
pub(crate) struct Tasks<'b> {
    pub(crate) budget: &'b mut Budget,
    covers: HashMap<usize, Outcome<Option<Arc<Cover>>>>,
    shrunk: HashMap<usize, Outcome<Option<Arc<Area>>>>,
    /// Units left to the texts, a part of `budget`.
    texts: u64,
}

impl<'b> Tasks<'b> {
    /// The tasks of one export, on `budget`.
    pub(crate) fn new(budget: &'b mut Budget) -> Self {
        Self {
            budget,
            covers: HashMap::new(),
            shrunk: HashMap::new(),
            texts: TEXT_STITCH_UNITS,
        }
    }

    /// Runs `sew`, the tasks of a text, on what is left to the texts.
    fn on_texts<T>(&mut self, sew: impl FnOnce(&mut Self) -> T) -> T {
        let whole = self.budget.left();
        let given = whole.min(self.texts);
        *self.budget = Budget::new(given);
        let result = sew(self);
        let used = given - self.budget.left();
        self.texts -= used;
        *self.budget = Budget::new(whole - used);
        result
    }

    /// The cover of `object`, at `index` of the sewing order.
    pub(crate) fn cover(
        &mut self,
        cache: &mut StitchCache,
        index: usize,
        object: &Object,
    ) -> Outcome<Option<Arc<Cover>>> {
        if let Some(outcome) = self.covers.get(&index) {
            return outcome.clone();
        }
        let outcome = cache.cover(object, self.budget);
        self.covers.insert(index, outcome.clone());
        outcome
    }

    /// The cover of `object`, at `index` of the sewing order, shrunk by
    /// `overlap_mm`; `None` when it is empty.
    pub(crate) fn shrunk(
        &mut self,
        cache: &mut StitchCache,
        index: usize,
        object: &Object,
        overlap_mm: f64,
    ) -> Outcome<Option<Arc<Area>>> {
        if let Some(outcome) = self.shrunk.get(&index) {
            return outcome.clone();
        }
        let outcome = match self.cover(cache, index, object) {
            Ok(Ok(Some(cover))) => cache.shrunk(object, &cover, overlap_mm, self.budget),
            Ok(Ok(None)) => Ok(Ok(None)),
            Ok(Err(error)) => Ok(Err(error)),
            Err(Spent) => Err(Spent),
        };
        self.shrunk.insert(index, outcome.clone());
        outcome
    }
}

/// Most vertices of the areas the cache keeps (covers, shrunk covers and
/// intersections); past it a new area is computed but not kept.
pub const MAX_CACHED_VERTICES: usize = 4_000_000;

/// Work of the outlines of the texts of a document, all together (module
/// contract), in the units of `ricuci_text::layout_with_work`: a few
/// nanoseconds each. A text of 200 letters of a built-in font takes from
/// 0.2 to 0.6 million.
pub const TEXT_WORK_UNITS: u64 = 60_000_000;

/// Most units of the budget of an export that the letters of the texts take,
/// all together: the shapes keep the rest.
pub const TEXT_STITCH_UNITS: u64 = DOC_WORK_UNITS / 2;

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

/// The geometry of one shape or text object: its bounding box, its cover and
/// its shrunk cover; the outline of a text.
#[derive(Clone, Debug)]
struct CoverEntry {
    /// What they read ([`put_object`]).
    inputs: Inputs,
    /// The fingerprint of `inputs`: the key of the cover.
    key: Fingerprint,
    bounds: Option<Option<Bounds>>,
    /// The outline of a text.
    outline: Option<Laid>,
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

/// The outline of a text, or why it has none.
pub(crate) type Outlined = Result<Arc<Outline>, StitchError>;

/// The outline of a text in the cache, with the units it cost.
#[derive(Clone, Debug)]
enum Laid {
    /// Made.
    Done(Outlined, u64),
    /// Past [`TEXT_WORK_UNITS`]: not kept, or not made (no cost yet).
    Past(Option<u64>),
}

impl Laid {
    fn outlined(&self) -> Outlined {
        match self {
            Self::Done(outlined, _) => outlined.clone(),
            Self::Past(_) => Err(StitchError::TooLarge),
        }
    }
}

/// The stitches of one object.
#[derive(Clone, Debug)]
enum Entry {
    /// A shape without boolean operations: its shape and stitch
    /// parameters ([`put_shape`], [`put_stitch`]), and its stitches.
    Plain(Inputs, Stitched),
    /// A fill with contours or knockouts.
    Sewn(Box<SewnEntry>),
    /// A text: its stitch, `tie_letters` and `trim_jump_mm`, the cover it was
    /// made from, and the task that makes its stitches.
    Text(Inputs, Arc<Cover>, Costed<Stitched>),
    /// An appliqué: its shape, contours and parameters, and the task that
    /// makes its stitches.
    Applique(Inputs, Costed<Stitched>),
}

/// The difference of a fill and its stitches.
#[derive(Clone, Debug)]
struct SewnEntry {
    /// The fill parameters and `trim_jump_mm`.
    inputs: Inputs,
    /// The cover of the fill.
    cover: Arc<Cover>,
    /// The shrunk covers of its live knockouts, in their order.
    cuts: Vec<Arc<Area>>,
    /// The steps before the last ([`steps`]): the area after each, `None`
    /// once the last step is done.
    steps: Vec<Option<Costed<Option<Arc<Area>>>>>,
    /// The last step and the stitches of its area.
    last: Option<Costed<Stitched>>,
}

/// Where a step of the difference starts from.
enum Base {
    /// The cover of the fill.
    Cover,
    /// The area of the step before.
    Area(Arc<Area>),
    /// The area of the step before was dropped: the last step is done.
    Dropped,
}

impl SewnEntry {
    /// Whether the entry was made from these inputs.
    fn reads(
        &self,
        encode: impl Fn(&mut dyn Sink),
        cover: &Arc<Cover>,
        cuts: &[Arc<Area>],
    ) -> bool {
        self.inputs.matches(encode)
            && Arc::ptr_eq(&self.cover, cover)
            && self.cuts.len() == cuts.len()
            && self.cuts.iter().zip(cuts).all(|(a, b)| Arc::ptr_eq(a, b))
    }

    /// The steps of the difference, each a task of `budget`, then the
    /// stitches of the area; `groups` are the steps of `self.cuts`.
    fn run(
        &mut self,
        groups: &[Range<usize>],
        doc: &Document,
        params: &FillParams,
        budget: &mut Budget,
    ) -> Outcome<Stitched> {
        let Self {
            cover,
            cuts,
            steps,
            last,
            ..
        } = self;
        let Some((final_step, before)) = groups.split_last() else {
            // No knockout left: the cover is the sewn area.
            return budget.task(last, |_| Ok(fill_pieces(doc, &cover.area, params)));
        };
        let mut base = Base::Cover;
        for (range, slot) in before.iter().zip(steps.iter_mut()) {
            let from = match &base {
                Base::Cover => Some(&cover.area),
                Base::Area(area) => Some(area.as_ref()),
                Base::Dropped => None,
            };
            let step = budget.task(slot, |work| match from {
                Some(from) => {
                    cut_within(from, &cuts[range.clone()], work).map(|a| Some(Arc::new(a)))
                }
                // Steps are dropped once the last is done, and a step done
                // is never computed again.
                None => Err(BooleanError::TooComplex),
            })?;
            base = match step {
                Ok(Some(area)) => Base::Area(area),
                Ok(None) => Base::Dropped,
                Err(error) => return Ok(Err(error)),
            };
        }
        let from = match &base {
            Base::Cover => Some(&cover.area),
            Base::Area(area) => Some(area.as_ref()),
            Base::Dropped => None,
        };
        let outcome = budget.task(last, |work| match from {
            Some(from) => {
                let area = cut_within(from, &cuts[final_step.clone()], work)?;
                Ok(fill_pieces(doc, &area, params))
            }
            None => Err(BooleanError::TooComplex),
        });
        if matches!(last, Some(Costed::Done(..))) {
            for slot in steps.iter_mut() {
                if let Some(Costed::Done(Ok(area), _)) = slot {
                    *area = None;
                }
            }
        }
        outcome
    }
}

/// A test of two covers in the cache: the covers it read, and the task.
#[derive(Clone, Debug)]
struct KeptPair<T> {
    a: Arc<Cover>,
    b: Arc<Cover>,
    costed: Costed<T>,
}

impl<T> KeptPair<T> {
    /// Whether the test read the covers `a` and `b`.
    fn reads(&self, a: &Arc<Cover>, b: &Arc<Cover>) -> bool {
        Arc::ptr_eq(&self.a, a) && Arc::ptr_eq(&self.b, b)
    }

    /// Whether both covers are covers of objects of now (`keys`).
    fn current(&self, keys: &HashSet<Fingerprint>) -> bool {
        self.a
            .bases
            .iter()
            .chain(&self.b.bases)
            .all(|k| keys.contains(k))
    }
}

/// Cache of the stitches and of the covers of the shapes of one document.
#[derive(Clone, Debug, Default)]
pub struct StitchCache {
    entries: HashMap<ObjectId, Entry>,
    covers: HashMap<ObjectId, CoverEntry>,
    /// Intersections of two covers, by their keys.
    commons: HashMap<(Fingerprint, Fingerprint), KeptPair<Arc<Cover>>>,
    /// Contact tests of two covers, by their keys.
    touches: HashMap<(Fingerprint, Fingerprint), KeptPair<bool>>,
    /// Vertices of the areas in `covers` and `commons`.
    held: usize,
    /// The fonts the texts can use (ADR 0019, point 10).
    fonts: FontLibrary,
}

/// The error of a fill whose boolean operations failed.
fn refused(error: BooleanError) -> StitchError {
    match error {
        BooleanError::TooManyVertices | BooleanError::TooComplex => StitchError::TooLarge,
        _ => StitchError::NonFinite,
    }
}

/// The stitches of a task, or why there are none.
fn sewn_or_refused(outcome: Outcome<Stitched>) -> Stitched {
    match outcome {
        Ok(Ok(stitched)) => stitched,
        Ok(Err(error)) => Err(refused(error)),
        Err(Spent) => Err(StitchError::TooLarge),
    }
}

impl StitchCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty cache whose texts can use `fonts`.
    #[must_use]
    pub fn with_fonts(fonts: FontLibrary) -> Self {
        Self {
            fonts,
            ..Self::default()
        }
    }

    /// The stitches of the object `object` of `doc` (ADR 0017, point 4):
    ///
    /// - without more contours and knockouts, [`Self::shape_stitches`]: the
    ///   path of the P5, with its curves;
    /// - otherwise the sewn area ([`Document::sewn_area`]), piece by piece,
    ///   within a budget of [`DOC_WORK_UNITS`];
    /// - a text, group of letters by group ([`crate::text`]), when it fits
    ///   the budget of the texts of `doc`;
    /// - a stitch block has no generated stitches: [`StitchError::EmptyGeometry`].
    ///
    /// [`Document::sewn_area`]: crate::Document::sewn_area
    pub fn stitches(&mut self, doc: &Document, object: &Object) -> Stitched {
        let mut budget = Budget::new(DOC_WORK_UNITS);
        let _ = budget.spend(self.lay_out(doc));
        self.stitches_at(
            doc,
            object,
            |id| doc.index_of(id),
            &mut Tasks::new(&mut budget),
        )
    }

    /// As [`Self::stitches`]; `position` gives the place of an object in the
    /// sewing order, from one map built for the whole export; the boolean
    /// tasks are those of the export, `tasks` (module contract).
    pub(crate) fn stitches_at(
        &mut self,
        doc: &Document,
        object: &Object,
        position: impl Fn(ObjectId) -> Option<usize>,
        tasks: &mut Tasks<'_>,
    ) -> Stitched {
        match &object.body {
            ObjectBody::Shape {
                shape,
                stitch: StitchSpec::Applique(params),
                contours,
                ..
            } => self.applique_stitches(object.id, shape, contours, params, tasks.budget),
            ObjectBody::Shape {
                shape,
                stitch,
                contours,
                knockouts,
            } if contours.is_empty() && knockouts.is_empty() => {
                self.shape_stitches(object.id, shape, stitch)
            }
            ObjectBody::Shape {
                stitch: StitchSpec::Fill(params),
                knockouts,
                ..
            } => {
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
                    if !matches!(knockout.body, ObjectBody::StitchBlock { .. })
                        && reaches(own, cover_box(knockout, self.bounds(knockout)))
                    {
                        live.push(above);
                    }
                }
                // The tasks in a fixed order: the cover, the cover and the
                // shrunk cover of every live knockout, the steps of the
                // difference.
                let cover = match tasks.cover(self, index, object) {
                    Ok(Ok(Some(cover))) => cover,
                    Ok(Ok(None)) => return Err(StitchError::EmptyGeometry),
                    Ok(Err(error)) => return Err(refused(error)),
                    Err(Spent) => return Err(StitchError::TooLarge),
                };
                let mut cuts = Vec::with_capacity(live.len());
                for above in live {
                    match tasks.shrunk(self, above, &doc.objects[above], doc.settings.overlap_mm) {
                        Ok(Ok(Some(area))) => cuts.push(area),
                        Ok(Ok(None)) => {}
                        Ok(Err(error)) => return Err(refused(error)),
                        Err(Spent) => return Err(StitchError::TooLarge),
                    }
                }
                match self.sewn(doc, object.id, params, &cover, cuts, tasks.budget) {
                    Ok(Ok(stitched)) => stitched,
                    Ok(Err(error)) => Err(refused(error)),
                    Err(Spent) => Err(StitchError::TooLarge),
                }
            }
            ObjectBody::Shape { shape, stitch, .. } => {
                self.shape_stitches(object.id, shape, stitch)
            }
            ObjectBody::StitchBlock { .. } => Err(StitchError::EmptyGeometry),
            ObjectBody::Text(text) => {
                let outline = self.outline(object).unwrap_or(Err(MISSING_FONT))?;
                let index = position(object.id).filter(|_| !covers_nothing(object));
                let outcome = tasks.on_texts(|tasks| {
                    let letters = match index {
                        Some(index) => tasks.cover(self, index, object),
                        // Read once in an export: the stitches of a running
                        // text.
                        None => self.letters(object, tasks.budget),
                    };
                    match letters? {
                        Ok(Some(cover)) => {
                            self.text_stitches(doc, object, text, &outline, &cover, tasks.budget)
                        }
                        Ok(None) => Ok(Ok(Err(StitchError::EmptyGeometry))),
                        Err(error) => Ok(Err(error)),
                    }
                });
                sewn_or_refused(outcome)
            }
        }
    }

    /// The stitches of the fill `id` of `params`: `cover` minus `cuts`, in
    /// steps, then piece by piece (module contract).
    fn sewn(
        &mut self,
        doc: &Document,
        id: ObjectId,
        params: &FillParams,
        cover: &Arc<Cover>,
        cuts: Vec<Arc<Area>>,
        budget: &mut Budget,
    ) -> Outcome<Stitched> {
        let trim_jump_mm = doc.settings.trim_jump_mm;
        let encode = |sink: &mut dyn Sink| {
            put_fill(sink, params);
            put_f64(sink, trim_jump_mm);
        };
        let groups = steps(cuts.iter().map(|cut| cut.vertex_count()));
        let mut entry = match self.entries.remove(&id) {
            Some(Entry::Sewn(entry)) if entry.reads(encode, cover, &cuts) => entry,
            _ => Box::new(SewnEntry {
                inputs: Inputs::of(encode),
                cover: Arc::clone(cover),
                cuts,
                steps: vec![None; groups.len().saturating_sub(1)],
                last: None,
            }),
        };
        let outcome = entry.run(&groups, doc, params, budget);
        self.entries.insert(id, Entry::Sewn(entry));
        outcome
    }

    /// The stitches of the text `object`, from its outline and its cover: a
    /// task of `budget`.
    fn text_stitches(
        &mut self,
        doc: &Document,
        object: &Object,
        text: &TextObject,
        outline: &Outline,
        cover: &Arc<Cover>,
        budget: &mut Budget,
    ) -> Outcome<Stitched> {
        let trim_jump_mm = doc.settings.trim_jump_mm;
        let encode = |sink: &mut dyn Sink| {
            put_text_stitch(sink, &text.stitch);
            sink.put(&[u8::from(text.spec.tie_letters)]);
            put_f64(sink, trim_jump_mm);
        };
        let (inputs, mut slot) = match self.entries.remove(&object.id) {
            Some(Entry::Text(inputs, from, costed))
                if Arc::ptr_eq(&from, cover) && inputs.matches(encode) =>
            {
                (inputs, Some(costed))
            }
            _ => (Inputs::of(encode), None),
        };
        let outcome = budget.charged(&mut slot, |units| {
            crate::text::stitches(text, outline, cover, trim_jump_mm, units)
        });
        if let Some(costed) = slot {
            let entry = Entry::Text(inputs, Arc::clone(cover), costed);
            self.entries.insert(object.id, entry);
        }
        outcome
    }

    /// Lays out the texts of `doc` in the sewing order, within
    /// [`TEXT_WORK_UNITS`] (module contract), and returns the units of the
    /// outlines kept.
    pub(crate) fn lay_out(&mut self, doc: &Document) -> u64 {
        self.lay_out_within(doc, TEXT_WORK_UNITS)
    }

    /// As [`Self::lay_out`], with `units` of work.
    fn lay_out_within(&mut self, doc: &Document, units: u64) -> u64 {
        let mut used = 0;
        let mut left = Some(units);
        for object in &doc.objects {
            let ObjectBody::Text(text) = &object.body else {
                continue;
            };
            let Some(font) = self.fonts.get(&text.spec.font).cloned() else {
                continue;
            };
            let Some(entry) = self.geometry(object) else {
                continue;
            };
            let known = match &entry.outline {
                Some(Laid::Done(_, cost)) => Some(*cost),
                Some(Laid::Past(cost)) => *cost,
                None => None,
            };
            let Some(available) = left else {
                entry.outline = Some(Laid::Past(known));
                continue;
            };
            if known.is_none_or(|cost| cost <= available)
                && !matches!(entry.outline, Some(Laid::Done(..)))
            {
                let (outline, cost) = crate::text::outline(&font, text);
                entry.outline = Some(Laid::Done(outline.map(Arc::new), cost));
            }
            let cost = match &entry.outline {
                Some(Laid::Done(_, cost)) => *cost,
                _ => u64::MAX,
            };
            left = available.checked_sub(cost);
            if left.is_some() {
                used += cost;
            } else {
                entry.outline = Some(Laid::Past(known.or(Some(cost))));
            }
        }
        used
    }

    /// Whether a text of `doc` has no outline and so no known box: its font
    /// is missing, or it is past the budget of [`Self::lay_out`].
    pub(crate) fn has_unknown_text(&self, doc: &Document) -> bool {
        doc.objects.iter().any(|object| {
            let ObjectBody::Text(text) = &object.body else {
                return false;
            };
            self.fonts.get(&text.spec.font).is_none()
                || self
                    .covers
                    .get(&object.id)
                    .is_some_and(|entry| matches!(entry.outline, Some(Laid::Past(_))))
        })
    }

    /// The outline of the text `object`; `None` when its font is missing, or
    /// for an object that is not a text. A text that [`Self::lay_out`] did
    /// not see (one about to be added) is laid out alone.
    pub(crate) fn outline(&mut self, object: &Object) -> Option<Outlined> {
        let ObjectBody::Text(text) = &object.body else {
            return None;
        };
        let font = self.fonts.get(&text.spec.font)?.clone();
        let entry = self.geometry(object)?;
        let laid = entry.outline.get_or_insert_with(|| {
            let (outline, cost) = crate::text::outline(&font, text);
            Laid::Done(outline.map(Arc::new), cost)
        });
        Some(laid.outlined())
    }

    /// As [`Self::outline`], also for a text past the budget of the
    /// document: made again, and not kept.
    pub(crate) fn outline_alone(&mut self, object: &Object) -> Option<Outlined> {
        let outline = self.outline(object)?;
        if let ObjectBody::Text(text) = &object.body
            && let Some(CoverEntry {
                outline: Some(Laid::Past(_)),
                ..
            }) = self.covers.get(&object.id)
        {
            let font = self.fonts.get(&text.spec.font)?;
            return Some(crate::text::outline(font, text).0.map(Arc::new));
        }
        Some(outline)
    }

    /// The outline kept for the text `object` as it is now, without changing
    /// the cache; `None` also when there is none (module contract). For the
    /// pointer, the selection and the drawing.
    pub(crate) fn peek_outline(&self, object: &Object) -> Option<Outlined> {
        let ObjectBody::Text(text) = &object.body else {
            return None;
        };
        let font = self.fonts.get(&text.spec.font)?;
        let entry = self.covers.get(&object.id)?;
        let laid = entry.outline.as_ref()?;
        entry
            .inputs
            .matches(|sink| put_text(sink, text, Some(font.digest())))
            .then(|| laid.outlined())
    }

    /// The flattened outlines of the letters of the text `object`, in the
    /// design (mm, y up), without changing the cache: what the editor draws
    /// for a text. Empty when the object is not a text, and for a text
    /// without an outline in the cache: a missing font, a text past the
    /// budget of the document, or one changed since the last export. Never
    /// lays out a text, so it can be read at every frame.
    #[must_use]
    pub fn text_rings(&self, object: &Object) -> Vec<Vec<Vec2>> {
        match self.peek_outline(object) {
            Some(Ok(outline)) => outline.rings().cloned().collect(),
            _ => Vec::new(),
        }
    }

    /// The bounding box of `object` ([`Object::bounds`]; the outlines of the
    /// letters kept for a text), without changing the cache.
    pub(crate) fn peek_bounds(&self, object: &Object) -> Option<Bounds> {
        match &object.body {
            ObjectBody::Text(_) => self.peek_outline(object)?.ok()?.bounds,
            _ => object.bounds(),
        }
    }

    /// The geometry entry of the shape or text `object`, emptied when what it
    /// reads changed; `None` for a stitch block.
    fn geometry(&mut self, object: &Object) -> Option<&mut CoverEntry> {
        if matches!(object.body, ObjectBody::StitchBlock { .. }) {
            return None;
        }
        let font = digest_of(&self.fonts, object);
        let encode = |sink: &mut dyn Sink| put_object(sink, object, font);
        let current = self
            .covers
            .get(&object.id)
            .is_some_and(|entry| entry.inputs.matches(encode));
        if !current {
            let inputs = Inputs::of(encode);
            let entry = CoverEntry {
                key: inputs.fingerprint(),
                inputs,
                bounds: None,
                outline: None,
                cover: None,
                shrunk: None,
            };
            if let Some(old) = self.covers.insert(object.id, entry) {
                self.held = self.held.saturating_sub(old.vertices());
            }
        }
        self.covers.get_mut(&object.id)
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

    /// The cover of `object` ([`Object::coverage`]; the letters of a text), a
    /// task of `budget`.
    pub(crate) fn cover(
        &mut self,
        object: &Object,
        budget: &mut Budget,
    ) -> Outcome<Option<Arc<Cover>>> {
        if covers_nothing(object) {
            return Ok(Ok(None));
        }
        self.letters(object, budget)
    }

    /// As [`Self::cover`], also for a text sewn with a running stitch: its
    /// groups of letters. `None` for a text without an outline.
    pub(crate) fn letters(
        &mut self,
        object: &Object,
        budget: &mut Budget,
    ) -> Outcome<Option<Arc<Cover>>> {
        match (&object.body, self.outline(object)) {
            (ObjectBody::Text(_), Some(Ok(outline))) => {
                self.letters_of(object, Some(&outline), budget)
            }
            (ObjectBody::Text(_), _) => Ok(Ok(None)),
            _ => self.letters_of(object, None, budget),
        }
    }

    /// As [`Self::letters`], with the outline of the text `object`.
    pub(crate) fn letters_of(
        &mut self,
        object: &Object,
        outline: Option<&Outline>,
        budget: &mut Budget,
    ) -> Outcome<Option<Arc<Cover>>> {
        let Some(entry) = self.geometry(object) else {
            return Ok(Ok(None));
        };
        let key = entry.key;
        let mut slot = entry.cover.take();
        let before = costed_vertices(slot.as_ref(), cover_vertices);
        self.held = self.held.saturating_sub(before);
        let result = budget.task(&mut slot, |work| match outline {
            Some(outline) => outline
                .groups_within(work)
                .map(|letters| Some(Arc::new(Cover::of_text(letters, key)))),
            None => object
                .coverage_within(work)
                .map(|area| area.map(|area| Arc::new(Cover::new(area, key)))),
        });
        if self.room(costed_vertices(slot.as_ref(), cover_vertices))
            && let Some(entry) = self.covers.get_mut(&object.id)
        {
            entry.cover = slot;
        }
        result
    }

    /// `cover`, the cover of `object`, shrunk by `overlap_mm`: a task of
    /// `budget`; `None` when it is empty.
    pub(crate) fn shrunk(
        &mut self,
        object: &Object,
        cover: &Cover,
        overlap_mm: f64,
        budget: &mut Budget,
    ) -> Outcome<Option<Arc<Area>>> {
        let bits = overlap_mm.to_bits();
        let Some(entry) = self.geometry(object) else {
            return Ok(Ok(None));
        };
        let old = entry.shrunk.take();
        let vertices = |a: &Arc<Area>| a.vertex_count();
        self.held = self
            .held
            .saturating_sub(costed_vertices(old.as_ref().map(|s| &s.1), vertices));
        let mut slot = old.filter(|(b, _)| *b == bits).map(|(_, costed)| costed);
        let result = budget.task(&mut slot, |work| {
            shrunk_within(&cover.area, overlap_mm, work).map(Arc::new)
        });
        if let Some(costed) = slot
            && self.room(costed_vertices(Some(&costed), vertices))
            && let Some(entry) = self.covers.get_mut(&object.id)
        {
            entry.shrunk = Some((bits, costed));
        }
        Ok(result?.map(|area| (!area.is_empty()).then_some(area)))
    }

    /// The intersection of the covers `a` and `b`, a task of `budget`.
    pub(crate) fn common(
        &mut self,
        a: &Arc<Cover>,
        b: &Arc<Cover>,
        budget: &mut Budget,
    ) -> Outcome<Arc<Cover>> {
        let key = (a.key, b.key);
        let mut slot = self.commons.remove(&key).and_then(|kept| {
            self.held = self
                .held
                .saturating_sub(costed_vertices(Some(&kept.costed), |c| c.vertices));
            kept.reads(a, b).then_some(kept.costed)
        });
        let result = budget.task(&mut slot, |work| {
            a.area
                .intersection_within(&b.area, work)
                .map(|area| Arc::new(Cover::common(area, a, b)))
        });
        if let Some(costed) = slot
            && self.room(costed_vertices(Some(&costed), |c| c.vertices))
        {
            let kept = KeptPair {
                a: Arc::clone(a),
                b: Arc::clone(b),
                costed,
            };
            self.commons.insert(key, kept);
        }
        result
    }

    /// Whether the covers `a` and `b` share a point
    /// (`Area::touches_or_overlaps`), a task of `budget`.
    pub(crate) fn touch(
        &mut self,
        a: &Arc<Cover>,
        b: &Arc<Cover>,
        budget: &mut Budget,
    ) -> Outcome<bool> {
        let key = (a.key, b.key);
        let mut slot = self
            .touches
            .remove(&key)
            .and_then(|kept| kept.reads(a, b).then_some(kept.costed));
        let result = budget.task(&mut slot, |work| {
            a.area.touches_or_overlaps_within(&b.area, work)
        });
        if let Some(costed) = slot {
            let kept = KeptPair {
                a: Arc::clone(a),
                b: Arc::clone(b),
                costed,
            };
            self.touches.insert(key, kept);
        }
        result
    }

    /// The bounding box of `object` ([`Object::bounds`]), computed when
    /// what it reads changed; a stitch block's is not kept.
    pub(crate) fn bounds(&mut self, object: &Object) -> Option<Bounds> {
        if matches!(object.body, ObjectBody::Text(_)) {
            return self.outline(object)?.ok()?.bounds;
        }
        let Some(entry) = self.geometry(object) else {
            return object.bounds();
        };
        if let Some(bounds) = entry.bounds {
            return bounds;
        }
        let bounds = object.bounds();
        entry.bounds = Some(bounds);
        bounds
    }

    /// The stitches of the plain shape object `id` (its main contour only),
    /// generated if its shape or parameters changed.
    pub fn shape_stitches(&mut self, id: ObjectId, shape: &Shape, stitch: &StitchSpec) -> Stitched {
        if let StitchSpec::Applique(params) = stitch {
            return self.applique_stitches(id, shape, &[], params, &mut Budget::new(TASK_UNITS));
        }
        let encode = |sink: &mut dyn Sink| {
            put_shape(sink, shape);
            put_stitch(sink, stitch);
        };
        if let Some(Entry::Plain(inputs, result)) = self.entries.get(&id)
            && inputs.matches(encode)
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
                // Above, as a task with its cost.
                StitchSpec::Applique(_) => Err(StitchError::EmptyGeometry),
            })
            .map(Arc::from);
        self.entries
            .insert(id, Entry::Plain(Inputs::of(encode), result.clone()));
        result
    }

    /// The fonts available to the texts.
    #[must_use]
    pub const fn fonts(&self) -> &FontLibrary {
        &self.fonts
    }

    /// Adds a downloaded or local font (ADR 0021, point 6) and returns its
    /// digest. The texts that were waiting for it get their stitches at the
    /// next request: the digest of the font is among what they read.
    pub fn add_font(&mut self, font: ricuci_text::Font) -> ricuci_text::FontDigest {
        self.fonts.add(font)
    }

    /// The stitches of an appliqué, a task of `budget`: its shape is the
    /// outer ring, its cut contours are the holes (a letter with holes, ADR
    /// 0020, point 1).
    fn applique_stitches(
        &mut self,
        id: ObjectId,
        shape: &Shape,
        contours: &[Contour],
        params: &AppliqueParams,
        budget: &mut Budget,
    ) -> Stitched {
        let stitch = StitchSpec::Applique(*params);
        let encode = |sink: &mut dyn Sink| {
            put_shape(sink, shape);
            put_u64(sink, contours.len() as u64);
            for contour in contours {
                put_u64(sink, contour.role as u64);
                put_shape(sink, &contour.shape);
            }
            put_stitch(sink, &stitch);
        };
        let (inputs, mut slot) = match self.entries.remove(&id) {
            Some(Entry::Applique(inputs, costed)) if inputs.matches(encode) => {
                (inputs, Some(costed))
            }
            _ => (Inputs::of(encode), None),
        };
        let region = || {
            shape
                .to_path()
                .ok_or(StitchError::EmptyGeometry)
                .and_then(|outer| {
                    let holes = contours
                        .iter()
                        .map(|c| c.shape.to_path().ok_or(StitchError::OpenRegion))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(ricuci_stitch::Region { outer, holes })
                })
        };
        let outcome = budget.charged(&mut slot, |available| match region() {
            Err(error) => (Ok(Err(error)), 0),
            Ok(region) => {
                let (result, spent) = ricuci_stitch::applique_within(&region, params, available);
                if result == Err(StitchError::TooLarge) && spent == available {
                    (Err(BooleanError::TooComplex), spent)
                } else {
                    (Ok(result.map(Arc::from)), spent)
                }
            }
        });
        if let Some(costed) = slot {
            self.entries.insert(id, Entry::Applique(inputs, costed));
        }
        sewn_or_refused(outcome)
    }

    /// Drops the entries of the objects that are no longer in `doc`, the
    /// covers of shapes that changed and the tests that read them.
    pub fn retain(&mut self, doc: &Document) {
        let objects: HashMap<ObjectId, &Object> = doc.objects.iter().map(|o| (o.id, o)).collect();
        self.entries.retain(|id, _| objects.contains_key(id));
        let (held, fonts) = (&mut self.held, &self.fonts);
        self.covers.retain(|id, entry| {
            let keep = objects.get(id).is_some_and(|object| {
                let font = digest_of(fonts, object);
                !matches!(object.body, ObjectBody::StitchBlock { .. })
                    && entry.inputs.matches(|sink| put_object(sink, object, font))
            });
            if !keep {
                *held = held.saturating_sub(entry.vertices());
            }
            keep
        });
        let keys: HashSet<Fingerprint> = self.covers.values().map(|entry| entry.key).collect();
        self.commons.retain(|_, kept| {
            let keep = kept.current(&keys);
            if !keep {
                *held = held.saturating_sub(costed_vertices(Some(&kept.costed), |c| c.vertices));
            }
            keep
        });
        self.touches.retain(|_, kept| kept.current(&keys));
    }

    /// Whether the cover of `id` is kept (a test of what is computed).
    #[cfg(test)]
    pub(crate) fn has_cover(&self, id: ObjectId) -> bool {
        self.covers
            .get(&id)
            .is_some_and(|entry| entry.cover.is_some())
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
    chain_pieces(&mut points, pieces, Some(doc.settings.trim_jump_mm))?;
    Ok(Arc::from(points))
}

/// Adds `pieces`, each with its first jump, after `points`: the nearest to
/// the last point next, the first one first when there is none. With
/// `trim_jump_mm`, a trim before a jump longer than it.
pub(crate) fn chain_pieces(
    points: &mut Vec<StitchPoint>,
    mut pieces: Vec<Vec<StitchPoint>>,
    trim_jump_mm: Option<f64>,
) -> Result<(), StitchError> {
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
        if let (Some(trim), Some(last), Some(first)) =
            (trim_jump_mm, points.last().copied(), piece.first())
        {
            let dx = f64::from(first.x) - f64::from(last.x);
            let dy = f64::from(first.y) - f64::from(last.y);
            let limit = trim * 10.0;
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
    Ok(())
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

    fn lines(count: u64) -> Document {
        let mut doc = Document::new();
        for id in 0..count {
            doc.objects.push(Object {
                id: ObjectId(id),
                name: String::new(),
                thread: None,
                body: ObjectBody::Text(TextObject {
                    spec: crate::object::TextSpec {
                        text: "Ricami".into(),
                        font: crate::object::FontRef::Builtin(ricuci_text::BuiltinFont::Pacifico),
                        height_mm: 10.0,
                        spacing_mm: 0.0,
                        kerning: true,
                        layout: TextLayout::Line { curvature: 0.0 },
                        tie_letters: true,
                    },
                    stitch: TextStitch::Satin(SatinFillParams::default()),
                    placement: crate::object::Placement {
                        origin: Vec2::new(0.0, id as f64 * 20.0),
                        angle_deg: 0.0,
                    },
                }),
            });
        }
        doc.next_id = count;
        doc
    }

    /// Which texts fit depends on the document, not on what the cache holds;
    /// a text past the budget comes back once there is room.
    #[test]
    fn the_texts_share_a_budget() {
        let laid = |cache: &StitchCache, doc: &Document| -> Vec<bool> {
            doc.objects
                .iter()
                .map(|o| cache.peek_bounds(o).is_some())
                .collect()
        };
        let mut doc = lines(4);
        let mut cache = StitchCache::new();
        let all = cache.lay_out(&doc);
        assert_eq!(laid(&cache, &doc), [true; 4]);
        assert!(!cache.has_unknown_text(&doc));
        // The same text four times: a quarter each. One unit less than three.
        let units = all / 4 * 3 - 1;
        let mut cold = StitchCache::new();
        for cache in [&mut cache, &mut cold] {
            for _ in 0..2 {
                assert_eq!(cache.lay_out_within(&doc, units), all / 4 * 2);
                assert_eq!(laid(cache, &doc), [true, true, false, false]);
                assert!(cache.has_unknown_text(&doc));
                let past = &doc.objects[2];
                assert_eq!(
                    cache.outline(past).map(|o| o.map(|_| ())),
                    Some(Err(StitchError::TooLarge))
                );
                // On its own it can still become shapes.
                assert!(matches!(cache.outline_alone(past), Some(Ok(_))));
            }
        }
        doc.objects.remove(0);
        for cache in [&mut cache, &mut cold, &mut StitchCache::new()] {
            assert_eq!(cache.lay_out_within(&doc, units), all / 4 * 2);
            assert_eq!(laid(cache, &doc), [true, true, false]);
        }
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

    fn rect_area(x0: f64, y0: f64, x1: f64, y1: f64) -> Area {
        let ring = vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ];
        Area::from_rings(&[ring], ricuci_geom::FillRule::NonZero).unwrap()
    }

    fn rect_cover(x0: f64, y0: f64, x1: f64, y1: f64, key: u64) -> Arc<Cover> {
        Arc::new(Cover::new(rect_area(x0, y0, x1, y1), Fingerprint(key)))
    }

    fn rect_fill(id: u64, x: f64) -> Object {
        Object {
            id: ObjectId(id),
            name: String::new(),
            thread: None,
            body: ObjectBody::shape(
                Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0)),
                StitchSpec::Fill(FillParams::default()),
            ),
        }
    }

    /// Within one export a cover and a shrunk cover are charged once; the
    /// next export charges them again, from the cache, with the same units.
    #[test]
    fn a_task_is_charged_once_per_export() {
        const PLENTY: u64 = 1_000_000_000;
        let object = rect_fill(0, 0.0);
        let mut cache = StitchCache::new();
        let mut budget = Budget::new(PLENTY);
        let mut tasks = Tasks::new(&mut budget);
        let shrunk = tasks.shrunk(&mut cache, 0, &object, 0.4);
        assert!(matches!(&shrunk, Ok(Ok(Some(area))) if area.area() > 0.0));
        let left = tasks.budget.left();
        assert!(matches!(
            tasks.cover(&mut cache, 0, &object),
            Ok(Ok(Some(_)))
        ));
        assert_eq!(tasks.shrunk(&mut cache, 0, &object, 0.4), shrunk);
        assert_eq!(tasks.budget.left(), left);
        let mut again = Budget::new(PLENTY);
        let mut tasks = Tasks::new(&mut again);
        assert_eq!(tasks.shrunk(&mut cache, 0, &object, 0.4), shrunk);
        assert_eq!(again.left(), left);
    }

    /// The steps of a difference give the same outcome and charge the same
    /// units on every budget, whether the entry is new, done, or stopped in
    /// the middle before.
    #[test]
    fn the_steps_of_a_difference_do_not_depend_on_the_cache() {
        const PLENTY: u64 = 1_000_000_000;
        let doc = Document::new();
        let params = FillParams::default();
        let cover = rect_cover(0.0, 0.0, 30.0, 30.0, 1);
        let cuts: Vec<Arc<Area>> = (0..3)
            .map(|k| {
                let x = 3.0 + 9.0 * f64::from(k);
                Arc::new(rect_area(x, 3.0, x + 5.0, 8.0))
            })
            .collect();
        let groups = [0..1, 1..2, 2..3];
        let entry = || SewnEntry {
            inputs: Inputs::of(|_| {}),
            cover: Arc::clone(&cover),
            cuts: cuts.clone(),
            steps: vec![None; 2],
            last: None,
        };
        let mut done = entry();
        let mut budget = Budget::new(PLENTY);
        let full = done.run(&groups, &doc, &params, &mut budget);
        let cost = PLENTY - budget.left();
        assert!(matches!(&full, Ok(Ok(Ok(points))) if !points.is_empty()));
        // Done: the areas before the last step are dropped.
        assert!(
            done.steps
                .iter()
                .all(|s| matches!(s, Some(Costed::Done(Ok(None), _))))
        );
        let mut stopped = entry();
        let _ = stopped.run(&groups, &doc, &params, &mut Budget::new(cost / 2));
        for units in [0, 1, cost / 3, cost / 2, cost - 1, cost, cost + 1, PLENTY] {
            let mut outcomes = Vec::new();
            for mut kept in [entry(), done.clone(), stopped.clone()] {
                let mut budget = Budget::new(units);
                let outcome = kept.run(&groups, &doc, &params, &mut budget);
                outcomes.push((outcome, budget.left()));
            }
            assert_eq!(outcomes[0], outcomes[1], "{units} units");
            assert_eq!(outcomes[0], outcomes[2], "{units} units");
            assert_eq!(outcomes[0].0.is_ok(), units >= cost, "{units} units");
        }
    }

    /// Two different covers with the same key, as two shapes whose
    /// fingerprints collide (third round of the review, R4): the tests of
    /// two covers are computed again, never shared.
    #[test]
    fn colliding_keys_compute_again() {
        let mut cache = StitchCache::new();
        let x = rect_cover(0.0, 0.0, 10.0, 10.0, 1);
        let near = rect_cover(5.0, 5.0, 15.0, 15.0, 2);
        let far = rect_cover(50.0, 50.0, 60.0, 60.0, 2);
        let mut common = |b: &Arc<Cover>| {
            let mut budget = Budget::new(TASK_UNITS);
            cache
                .common(&x, b, &mut budget)
                .unwrap()
                .unwrap()
                .area
                .area()
        };
        assert_eq!(common(&near), 25.0);
        assert_eq!(common(&far), 0.0);
        assert_eq!(common(&near), 25.0);
        let mut touch = |b: &Arc<Cover>| {
            let mut budget = Budget::new(TASK_UNITS);
            cache.touch(&x, b, &mut budget).unwrap().unwrap()
        };
        assert!(touch(&near));
        assert!(!touch(&far));
        assert!(touch(&near));
    }

    /// An entry is used only for the inputs it was made from: after a
    /// change of the nodes, a warm cache gives what a cold one gives.
    #[test]
    fn entries_compare_their_inputs() {
        let mut doc = Document::new();
        let mut fill = rect_fill(0, 0.0);
        if let ObjectBody::Shape { knockouts, .. } = &mut fill.body {
            knockouts.push(ObjectId(1));
        }
        doc.objects = vec![fill, rect_fill(1, 5.0)];
        doc.next_id = 2;
        let mut warm = StitchCache::new();
        let _ = doc.to_machine(&mut warm);
        for (id, x) in [(1usize, 6.0), (0, 1.0), (1, 5.0)] {
            if let ObjectBody::Shape { shape, .. } = &mut doc.objects[id].body {
                *shape = Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 10.0, 10.0));
            }
            assert_eq!(
                doc.to_machine(&mut warm),
                doc.to_machine(&mut StitchCache::new())
            );
        }
        let shape = Shape::rect(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
        let stitch = StitchSpec::Running(RunningParams::default());
        let mut cache = StitchCache::new();
        let a = cache.shape_stitches(ObjectId(7), &shape, &stitch).unwrap();
        // The entry of `shape` read for another shape: computed again.
        let other = Shape::rect(Vec2::new(0.0, 0.0), Vec2::new(10.0, 12.0));
        let b = cache.shape_stitches(ObjectId(7), &other, &stitch).unwrap();
        let cold = StitchCache::new().shape_stitches(ObjectId(7), &other, &stitch);
        assert_eq!(Ok(b), cold);
        assert_ne!(a, cold.unwrap());
    }
}
