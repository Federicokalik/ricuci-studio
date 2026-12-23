// SPDX-License-Identifier: AGPL-3.0-or-later

//! Division of a design larger than the hoop into parts (ADR 0022).
//!
//! # Rules
//!
//! - **Grid** (point 1): from the box of the design's stitches; step = hoop
//!   field − overlap; fewest columns and rows; equal cells, centred on the
//!   box. [`Orientation::Auto`] takes the orientation with fewer parts, the
//!   horizontal one on a tie.
//! - **Part** (point 2): the hoop centre sits at the centre of the part's
//!   cell, on a multiple of 0.1 mm, so a stitch that is not cut comes back to
//!   its exact place. [`Part::document`] is centred on the hoop (the document
//!   convention) and holds stitch blocks only: the whole objects with their
//!   own stitches, the pieces of the cut ones, the marks and the basting.
//!   A whole object keeps its name and thread; the ids of a part are new,
//!   from 1 in sewing order, whatever [`Document::next_id`] of the design
//!   is; [`Part::sources`] says where each object comes from.
//!   [`Part::document`]`.to_machine` gives the file of the part.
//! - **Turned hoop**: when the layout turns the hoop by 90° against its
//!   catalogue size ([`SplitLayout::turned`]), each part is turned by 90°
//!   clockwise into the hoop as the machine holds it, with the catalogue
//!   size as its hoop: the fabric is hooped with the top of the design
//!   towards the right of the hoop. The turn swaps the coordinates and one
//!   sign, so it is exact; [`Part::to_design`] undoes it.
//! - **Smart cut** (point 3): an object goes whole to the part holding the
//!   centre of its box, if it fits the hoop field there, otherwise to a
//!   neighbour where it fits; a text that fits nowhere is divided by letters;
//!   only what fits no hoop is cut. Off: everything is cut on the grid lines.
//! - **Cut** (point 4): a fill is intersected with the cell grown by half of
//!   [`SEAM_MM`], with its rows on the grid of the whole object
//!   ([`ricuci_stitch::fill_anchored_within`]); a line or a column is cut on
//!   the line and its stitches made again; a stitch block gives each stitch
//!   to the part holding its start, with ties at the ends of each piece; an
//!   appliqué is never cut: it is a [`SplitProblem::TooLarge`].
//! - **Cut blocks**: a stitch that ends in the hoop field of the part of its
//!   start is not divided. A longer one is divided on the cut lines, one
//!   record for each cell it crosses: no hoop can sew more of it. In a
//!   continuous piece (no jump, trim or stop) a cell has one run: when the
//!   thread comes back, the run goes on, directly within 1 mm and with one
//!   linking stitch up to 12.1 mm. Farther away the run ends with its ties
//!   and a new one starts: a longer link would be a loose thread.
//! - **Marks** (point 5): running crosses in the overlap band, two per cut
//!   line, at the same absolute place in both parts; sewn first in each part,
//!   in their own colour block ([`MARK_THREAD`]), followed by a stop; the
//!   first stitch of a cross is its centre.
//!   A line with content on one side only has no marks. The arms are shorter
//!   where the band is narrower than a cross; a band under 2 mm has no marks.
//! - **Empty cells**: a cell that gets no object stays in
//!   [`SplitLayout::cells`] and gives no part. Every index of a cell
//!   ([`Assignment`], [`Mark::parts`], [`CutLine::between`]) is its
//!   [`Cell::index`], not a position in [`SplitPlan::parts`].
//! - **Hoop limits**: half of the seam is never more than half of the
//!   overlap, so with an overlap under [`SEAM_MM`] the pieces overlap less.
//!   Stitches of a cut piece that would pass the edge of the field (pull
//!   compensation, width of a column) stop at it.
//! - **Basting** (point 6): a long running rectangle around the content of
//!   the part, sewn before the marks.
//! - **Hooping order** (point 7): by rows, from the centre to the sides.
//! - [`layout`] is the light preview (point 8): boxes only, no stitches.
//!   [`object_boxes`] reads the document once and [`layout_with`] makes the
//!   preview of any options from them.
//! - Same document and options, same parts, bit for bit (point 9).
//! - **Budget** (ADR 0018): [`split`] has one budget of [`DOC_WORK_UNITS`]
//!   for the stitches of the design, the boolean work, the row anchors, the
//!   search of the cut lines and every record of the parts. Past it, or with
//!   a part over the limits of a document ([`MAX_BLOCK_POINTS`],
//!   [`MAX_DOCUMENT_STITCHES`], [`MAX_OBJECTS`]), it is
//!   [`SplitError::TooLarge`]: never a part with something missing.

use crate::area::{AREA_TOLERANCE_MM, KNOCKOUT_MITER_LIMIT, cover_box, cut_within, reaches, steps};
use crate::document::{Document, HoopSize, MAX_BLOCK_POINTS, MAX_DOCUMENT_STITCHES, MAX_OBJECTS};
use crate::export::{DOC_WORK_UNITS, MachineOutput};
use crate::machine::{Command as Machine, Record, Thread};
use crate::object::{
    BlockKind, BlockPoint, Object, ObjectBody, ObjectId, Shape, StitchSpec, TextObject, TextStitch,
};
use crate::pick::segment_distance_squared;
use crate::stitching::{Budget, Cover, Fingerprint, Outcome, StitchCache, Tasks, chain_pieces};
use crate::text::Outline;
use ricuci_geom::{Area, FillRule, Path, Region, Seg, Vec2, offset_within};
use ricuci_stitch::{
    FillParams, Kind, StitchError, StitchPoint, fill_anchored_within, fill_row_anchor_within,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Overlap between two hoopings, default, mm.
pub const DEFAULT_OVERLAP_MM: f64 = 10.0;
/// Largest overlap, mm.
pub const MAX_OVERLAP_MM: f64 = 30.0;
/// Seam of a cut object: the two pieces overlap by this much, half on each
/// side of the cut line, mm (our value, to check in the live run).
pub const SEAM_MM: f64 = 1.0;
/// Most parts of one division.
pub const MAX_PARTS: usize = 64;
/// Thread of the marks and of the basting: a contrasting colour the user
/// pulls out after sewing.
pub const MARK_THREAD: u32 = 0x00E5_482D;

/// How the hoop is turned over the design.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
    /// The one with fewer parts; horizontal on a tie.
    #[default]
    Auto,
    /// The hoop's longer side along x.
    Horizontal,
    /// The hoop's longer side along y.
    Vertical,
}

/// Options of a division.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitOptions {
    /// Sewing field of the hoop, width and height as the catalogue gives
    /// them, mm.
    pub hoop_mm: [f64; 2],
    /// Overlap between two hoopings, 0 to [`MAX_OVERLAP_MM`].
    pub overlap_mm: f64,
    /// How the hoop is turned.
    pub orientation: Orientation,
    /// Keep objects whole where they fit (point 3).
    pub smart: bool,
    /// Sew alignment marks (point 5).
    pub marks: bool,
    /// Sew a basting rectangle (point 6).
    pub basting: bool,
}

impl Default for SplitOptions {
    /// A 130 × 180 mm hoop, the defaults of the mockup.
    fn default() -> Self {
        Self {
            hoop_mm: [130.0, 180.0],
            overlap_mm: DEFAULT_OVERLAP_MM,
            orientation: Orientation::Auto,
            smart: true,
            marks: true,
            basting: false,
        }
    }
}

/// An axis-aligned rectangle of the design, mm, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectMm {
    /// Lower-left corner.
    pub min: Vec2,
    /// Upper-right corner.
    pub max: Vec2,
}

impl RectMm {
    /// Width, mm.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.max.x - self.min.x
    }

    /// Height, mm.
    #[must_use]
    pub fn height(&self) -> f64 {
        self.max.y - self.min.y
    }

    /// Centre.
    #[must_use]
    pub fn center(&self) -> Vec2 {
        Vec2::new(
            (self.min.x + self.max.x) / 2.0,
            (self.min.y + self.max.y) / 2.0,
        )
    }
}

/// One cell of the grid, in hooping order.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Position in the hooping order, from 0.
    pub index: usize,
    /// Column, from the left, from 0.
    pub column: usize,
    /// Row, from the top, from 0.
    pub row: usize,
    /// The cell, without overlap.
    pub rect: RectMm,
    /// Centre of the hoop for this part, design mm, on a multiple of 0.1 mm.
    pub hoop_center: Vec2,
}

/// A cut line between two neighbouring cells, design mm: a polyline from one
/// end of their common side to the other, inside the box of the design.
#[derive(Clone, Debug, PartialEq)]
pub struct CutLine {
    /// Between these two cells ([`Cell::index`]), ascending.
    pub between: [usize; 2],
    /// The line.
    pub points: Vec<Vec2>,
}

/// Where an object goes: the numbers are [`Cell::index`] values, not
/// positions in [`SplitPlan::parts`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Assignment {
    /// Whole, in this cell.
    Whole(usize),
    /// A text divided by letters: the cells that sew some, ascending.
    Letters(Vec<usize>),
    /// Cut: the cells its pieces go to, ascending. [`layout`] reads them from
    /// the boxes; [`split`] leaves out those that get no stitches.
    Cut(Vec<usize>),
    /// Left out: see the problems.
    Left,
}

/// An alignment mark: a running cross in the overlap band of a cut line with
/// content on both sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Letter of the cut line, `A` for the first line with marks (then
    /// `B`…`Z`, `a`…`z`, and again from `A`).
    pub label: char,
    /// Centre of the cross, design mm, on a multiple of 0.1 mm.
    pub center: Vec2,
    /// The two cells that sew it ([`Cell::index`]), ascending.
    pub parts: [usize; 2],
}

/// Something the division cannot do well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitProblem {
    /// An object that must not be cut and fits no hoop (an appliqué).
    TooLarge(ObjectId),
    /// An object without stitches: left out, as in the export.
    NotStitched(ObjectId),
}

/// The light preview of a division (point 8).
#[derive(Clone, Debug, PartialEq)]
pub struct SplitLayout {
    /// Sewing field as used: turned for the orientation, mm.
    pub field_mm: [f64; 2],
    /// The hoop is turned by 90° against the catalogue size.
    pub turned: bool,
    /// Columns of the grid.
    pub columns: usize,
    /// Rows of the grid.
    pub rows: usize,
    /// Box of the design's stitches.
    pub bounds: RectMm,
    /// The cells, in hooping order.
    pub cells: Vec<Cell>,
    /// The cut lines (straight, or around whole objects with the smart cut).
    pub cuts: Vec<CutLine>,
    /// Every object of the document, in sewing order, with where it goes.
    pub assignment: Vec<(ObjectId, Assignment)>,
    /// The marks, when on.
    pub marks: Vec<Mark>,
    /// What the division cannot do well.
    pub problems: Vec<SplitProblem>,
}

/// Where an object of a part comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// An object of the design, whole or a piece of it.
    Object(ObjectId),
    /// The alignment marks.
    Marks,
    /// The basting rectangle.
    Basting,
}

/// One part: a file to sew in one hooping. Only a cell with content gives a
/// part.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The cell of the part: `cell.index` says which one it is.
    pub cell: Cell,
    /// From design coordinates to the part's: subtract this, in 0.1 mm
    /// (`hoop_center × 10`, exact), then turn when [`Self::turned`].
    pub offset_01mm: [i64; 2],
    /// The part is turned by 90° clockwise into the hoop as the machine
    /// holds it (the layout turned the hoop).
    pub turned: bool,
    /// How far the hoop moves from the previous part of
    /// [`SplitPlan::parts`], mm (x right, y up);
    /// zero for the first.
    pub move_from_previous_mm: Vec2,
    /// The part, centred on its hoop, with the hoop of the options in its
    /// catalogue orientation.
    pub document: Document,
    /// The marks this part sews, in sewing order.
    pub marks: Vec<Mark>,
    /// For each object of [`Self::document`], in order: its id there and
    /// where it comes from.
    pub sources: Vec<(ObjectId, Source)>,
}

impl Part {
    /// A point of the part, mm (y up), back in design coordinates: exact.
    #[must_use]
    pub fn to_design(&self, p: Vec2) -> Vec2 {
        let p = if self.turned { unturn(p) } else { p };
        Vec2::new(
            p.x + self.offset_01mm[0] as f64 / 10.0,
            p.y + self.offset_01mm[1] as f64 / 10.0,
        )
    }
}

/// Turns a point of a part by 90° clockwise (y up): exact.
fn turn(p: Vec2) -> Vec2 {
    Vec2::new(p.y, -p.x)
}

/// Undoes [`turn`]: exact.
fn unturn(p: Vec2) -> Vec2 {
    Vec2::new(-p.y, p.x)
}

/// A division with its parts.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitPlan {
    /// The preview the parts follow, with the cells that the pieces of the
    /// cut objects really have.
    pub layout: SplitLayout,
    /// The parts, in hooping order: the cells with content only.
    pub parts: Vec<Part>,
}

/// Why a division failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SplitError {
    /// The document has no stitches.
    Empty,
    /// An option is out of range or not finite.
    InvalidOptions(&'static str),
    /// More than [`MAX_PARTS`] parts.
    TooManyParts,
    /// The division needs more work than the budget (ADR 0018), or a part
    /// passes the limits of a document.
    TooLarge,
    /// Placeholder of the P8 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl std::fmt::Display for SplitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("the design has no stitches"),
            Self::InvalidOptions(name) => write!(f, "invalid division option `{name}`"),
            Self::TooManyParts => write!(f, "the division needs more than {MAX_PARTS} parts"),
            Self::TooLarge => f.write_str("the division needs too much work"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for SplitError {}

/// The thread of the marks and of the basting.
#[must_use]
pub fn mark_thread() -> Thread {
    Thread::rgb(MARK_THREAD)
}

/// The light preview of the division of `doc` (point 8): grid, cut lines,
/// assignment and marks from the boxes of the objects, without stitches.
/// The boxes come from the stitches in `cache`; those that are missing are
/// generated, as in the export.
///
/// # Errors
///
/// [`SplitError`] for invalid options, an empty design or too many parts.
pub fn layout(
    doc: &Document,
    cache: &mut StitchCache,
    options: &SplitOptions,
) -> Result<SplitLayout, SplitError> {
    check(options)?;
    layout_with(&object_boxes(doc, cache), options)
}

/// As [`layout`], from the boxes of the objects: many options on the same
/// document read its stitches once.
///
/// # Errors
///
/// As [`layout`].
pub fn layout_with(boxes: &ObjectBoxes, options: &SplitOptions) -> Result<SplitLayout, SplitError> {
    Ok(plan(boxes, options)?.0)
}

/// The division of `doc` with the stitches of every part (module rules).
///
/// # Errors
///
/// As [`layout`], and [`SplitError::TooLarge`] when the cuts need more work
/// than the budget.
pub fn split(
    doc: &Document,
    cache: &mut StitchCache,
    options: &SplitOptions,
) -> Result<SplitPlan, SplitError> {
    check(options)?;
    let mut budget = Budget::new(DOC_WORK_UNITS);
    let output = doc.to_machine_within(cache, &mut budget);
    let boxes = boxes_of(doc, cache, &output);
    let (mut layout, grid) = plan(&boxes, options)?;
    let spans = records_by_object(&output);
    let positions: HashMap<ObjectId, usize> = doc
        .objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id, i))
        .collect();
    let mut cutter = Cutter {
        doc,
        grid: &grid,
        positions: &positions,
        tasks: Tasks::new(&mut budget),
        regions: vec![None; layout.cells.len()],
    };
    let mut builders: Vec<Builder<'_>> = layout
        .cells
        .iter()
        .map(|cell| Builder::new(doc, &layout, cell))
        .collect();
    for (index, object) in doc.objects.iter().enumerate() {
        let Some((_, assignment)) = layout.assignment.get_mut(index) else {
            continue;
        };
        match assignment {
            Assignment::Left => {}
            Assignment::Whole(cell) => {
                if let (Some(records), Some(builder)) =
                    (spans.get(&object.id), builders.get_mut(*cell))
                {
                    cutter.charge(records.len())?;
                    builder.whole(object, records)?;
                }
            }
            Assignment::Letters(cells) | Assignment::Cut(cells) => {
                let pieces = match (&object.body, boxes.objects.get(index).and_then(|b| b.rect)) {
                    (_, None) => Vec::new(),
                    (ObjectBody::Shape { shape, stitch, .. }, Some(bounds)) => match stitch {
                        StitchSpec::Fill(params) => {
                            cutter.fill(cache, index, object, shape, params, bounds)?
                        }
                        StitchSpec::Running(_) | StitchSpec::Satin(_) => {
                            cutter.line(shape, stitch)?
                        }
                        StitchSpec::Applique(_) => Vec::new(),
                    },
                    (ObjectBody::Text(text), Some(_)) => {
                        cutter.letters(cache, object, text, boxes.letters(index))?
                    }
                    (ObjectBody::StitchBlock { points, .. }, Some(_)) => cutter.block(points)?,
                };
                let mut sewn = Vec::new();
                for (cell, points) in pieces {
                    if let Some(builder) = builders.get_mut(cell)
                        && points.iter().any(|p| p.kind == BlockKind::Stitch)
                    {
                        cutter.charge(points.len())?;
                        builder.piece(object, &points)?;
                        sewn.push(cell);
                    }
                }
                if sewn.is_empty() {
                    layout.problems.push(SplitProblem::NotStitched(object.id));
                    *assignment = Assignment::Left;
                } else {
                    *cells = sewn;
                }
            }
        }
    }
    layout.marks = grid.marks(&layout.cuts, &layout.assignment, options);

    let mut parts: Vec<Part> = Vec::new();
    for builder in builders.into_iter().filter(|b| !b.objects.is_empty()) {
        let mut part = builder.finish(&layout, &grid, options)?;
        if let Some(previous) = parts.last() {
            let [ax, ay] = previous.offset_01mm;
            let [bx, by] = part.offset_01mm;
            part.move_from_previous_mm =
                Vec2::new((bx - ax) as f64 / 10.0, (by - ay) as f64 / 10.0);
        }
        parts.push(part);
    }
    Ok(SplitPlan { layout, parts })
}

/// Smallest step of the grid (hoop field minus overlap), mm.
const MIN_GRID_STEP_MM: f64 = 10.0;
/// Room between a cut line and the whole object it goes around, mm.
const DETOUR_ROOM_MM: f64 = 0.5;
/// How far the outer cells reach past the box of the design, mm.
const OUTSIDE_MM: f64 = 10.0;
/// Arm of a mark, mm.
const MARK_ARM_MM: f64 = 3.0;
/// Shortest arm of a mark, mm: a narrower band has no marks.
const MIN_MARK_ARM_MM: f64 = 1.0;
/// Distance of a mark from the end of its cut line, mm.
const MARK_INSET_MM: f64 = 8.0;
/// Distance between the basting and the content, 0.1 mm.
const BASTING_MARGIN: i64 = 50;
/// Longest stitch of the basting, 0.1 mm.
const BASTING_PITCH: i64 = 40;
/// Length of a stitch of the ties of a cut block, 0.1 mm.
const TIE: f64 = 5.0;
/// Room for rounding when a box is compared with a hoop field, mm: half a
/// machine unit, for a field that is not on the 0.1 mm grid.
const FIT_MM: f64 = 0.051;
/// Units of work of a stitch: made for a line, a column or a cut block, or
/// written in a part.
const STITCH_WORK: u64 = 40;
/// Records of a run of a cut block besides its stitches: the jump, the ties
/// and the trim.
const RUN_RECORDS: usize = 8;
/// Longest way back into a cell that needs no linking stitch, 0.1 mm.
const DIRECT_LINK: i64 = 10;
/// Longest linking stitch of a run, 0.1 mm: the longest stitch of the
/// machine formats.
const MAX_LINK: i64 = 121;

/// A point in design coordinates, 0.1 mm, y up.
type Tenths = [i64; 2];

fn tenths(p: Vec2) -> Tenths {
    [(p.x * 10.0).round() as i64, (p.y * 10.0).round() as i64]
}

fn millimetres(p: Tenths) -> Vec2 {
    Vec2::new(p[0] as f64 / 10.0, p[1] as f64 / 10.0)
}

/// Half of the hoop field on each axis, in whole 0.1 mm.
fn half_field(field_mm: [f64; 2]) -> [i64; 2] {
    field_mm.map(|side| (side * 5.0).floor() as i64)
}

/// `value` on the nearest multiple of 0.1 mm.
fn on_grid(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// A box around the stitches of an object, 0.1 mm, y up.
#[derive(Clone, Copy, Debug)]
struct Extent {
    min: Tenths,
    max: Tenths,
}

impl Extent {
    fn including(extent: Option<Self>, p: Tenths) -> Option<Self> {
        Some(extent.map_or(Self { min: p, max: p }, |e| Self {
            min: [e.min[0].min(p[0]), e.min[1].min(p[1])],
            max: [e.max[0].max(p[0]), e.max[1].max(p[1])],
        }))
    }

    fn rect(self) -> RectMm {
        RectMm {
            min: millimetres(self.min),
            max: millimetres(self.max),
        }
    }
}

/// What the division reads of one object.
#[derive(Clone, Debug)]
struct ObjectBox {
    id: ObjectId,
    /// The box of its records; `None` without stitches.
    rect: Option<RectMm>,
    cut: CutRule,
}

/// How an object that fits no hoop is divided.
#[derive(Clone, Debug)]
enum CutRule {
    /// On the cut lines.
    Lines,
    /// By letters: the box of each one.
    Letters(Vec<RectMm>),
    /// Not at all.
    Never,
}

/// The boxes of the objects of a document, in sewing order: all that the
/// preview needs ([`layout_with`]). They change only with the document.
#[derive(Clone, Debug)]
pub struct ObjectBoxes {
    objects: Vec<ObjectBox>,
    /// Box of the design's stitches.
    bounds: Option<RectMm>,
}

impl ObjectBoxes {
    /// The boxes of the letters of the object at `index`.
    fn letters(&self, index: usize) -> &[RectMm] {
        match self.objects.get(index) {
            Some(ObjectBox {
                cut: CutRule::Letters(letters),
                ..
            }) => letters,
            _ => &[],
        }
    }
}

/// The boxes of the objects of `doc`, from the stitches in `cache`; those
/// that are missing are generated, as in the export.
pub fn object_boxes(doc: &Document, cache: &mut StitchCache) -> ObjectBoxes {
    let output = doc.to_machine(cache);
    boxes_of(doc, cache, &output)
}

fn records_by_object(output: &MachineOutput) -> HashMap<ObjectId, &[Record]> {
    output
        .spans
        .iter()
        .filter_map(|s| Some((s.id, output.design.records.get(s.records.clone())?)))
        .collect()
}

/// The place of a record in design coordinates.
fn place(r: &Record) -> Tenths {
    [r.x.round() as i64, -(r.y.round() as i64)]
}

/// The boxes of the objects of `doc` from `output`, its machine design.
fn boxes_of(doc: &Document, cache: &mut StitchCache, output: &MachineOutput) -> ObjectBoxes {
    let spans = records_by_object(output);
    let mut whole = None;
    let objects = doc
        .objects
        .iter()
        .map(|object| {
            let records = spans.get(&object.id).copied().unwrap_or(&[]);
            let extent = records
                .iter()
                .fold(None, |extent, r| Extent::including(extent, place(r)))
                .filter(|_| records.iter().any(|r| r.command == Machine::Stitch));
            if let Some(extent) = extent {
                whole = Extent::including(whole, extent.min);
                whole = Extent::including(whole, extent.max);
            }
            ObjectBox {
                id: object.id,
                rect: extent.map(Extent::rect),
                cut: cut_rule(cache, object),
            }
        })
        .collect();
    ObjectBoxes {
        objects,
        bounds: whole.map(Extent::rect),
    }
}

fn cut_rule(cache: &mut StitchCache, object: &Object) -> CutRule {
    match &object.body {
        ObjectBody::Text(text) => match cache.outline(object) {
            Some(Ok(outline)) => CutRule::Letters(letter_boxes(text, &outline)),
            _ => CutRule::Never,
        },
        ObjectBody::Shape {
            stitch: StitchSpec::Applique(_),
            ..
        } => CutRule::Never,
        _ => CutRule::Lines,
    }
}

/// The cells of the grid along one axis.
#[derive(Clone, Debug)]
struct Axis {
    count: usize,
    /// Centre of the first cell, on a multiple of 0.1 mm.
    first: f64,
    step: f64,
}

impl Axis {
    /// The fewest cells whose hoop fields cover `min..max`, centred on it.
    fn new(min: f64, max: f64, field: f64, overlap: f64) -> Result<Self, SplitError> {
        let step = field - overlap;
        let count = ((max - min - overlap) / step - 1e-9).ceil().max(1.0);
        if count > MAX_PARTS as f64 {
            return Err(SplitError::TooManyParts);
        }
        Ok(Self {
            count: count as usize,
            first: on_grid((min + max) / 2.0 - (count - 1.0) / 2.0 * step),
            step,
        })
    }

    fn center(&self, cell: usize) -> f64 {
        self.first + cell as f64 * self.step
    }

    /// The line between `cell` and the next one.
    fn line(&self, cell: usize) -> f64 {
        self.first + (cell as f64 + 0.5) * self.step
    }

    /// The cell holding `value`; the outer cells have no outer side.
    fn cell(&self, value: f64) -> usize {
        let guess = ((value - self.first) / self.step + 0.5).max(0.0) as usize;
        let mut cell = guess.min(self.count - 1);
        // The lines decide, also where the division rounds.
        while cell > 0 && value < self.line(cell - 1) {
            cell -= 1;
        }
        while cell + 1 < self.count && value >= self.line(cell) {
            cell += 1;
        }
        cell
    }

    /// The cell holding the whole of `min..max`.
    fn holding(&self, min: f64, max: f64) -> Option<usize> {
        let cell = self.cell((min + max) / 2.0);
        ((cell == 0 || min >= self.line(cell - 1))
            && (cell + 1 == self.count || max <= self.line(cell)))
        .then_some(cell)
    }

    /// `cell` between `min` and `max`, the ends of the design.
    fn span(&self, cell: usize, min: f64, max: f64) -> (f64, f64) {
        (
            if cell == 0 { min } else { self.line(cell - 1) },
            if cell + 1 == self.count {
                max
            } else {
                self.line(cell)
            },
        )
    }
}

/// A cut line as a step function: its place across at each place along.
#[derive(Clone, Debug)]
struct Seam {
    /// Its place on the grid.
    base: f64,
    /// Ends along the line.
    from: f64,
    to: f64,
    /// `(along, across)`: across from there on; `base` before the first.
    steps: Vec<(f64, f64)>,
}

impl Seam {
    fn at(&self, along: f64) -> f64 {
        let after = self.steps.partition_point(|s| s.0 <= along);
        after
            .checked_sub(1)
            .and_then(|i| self.steps.get(i))
            .map_or(self.base, |s| s.1)
    }

    /// The line from `from` to `to`, as `(along, across)`.
    fn polyline(&self, from: f64, to: f64) -> Vec<(f64, f64)> {
        let mut across = self.at(from);
        let mut points = vec![(from, across)];
        for &(along, next) in self.steps.iter().filter(|s| s.0 > from && s.0 < to) {
            points.push((along, across));
            points.push((along, next));
            across = next;
        }
        points.push((to, across));
        points
    }

    /// Bends the line around the whole objects `sides` (along from, along
    /// to, side, before the line) by at most `reach`.
    ///
    /// A sweep along the line: the values of the open objects are kept in
    /// order, so the work is `n log n`.
    fn bend(&mut self, sides: &[(f64, f64, f64, bool)], reach: f64) {
        let key = |side: f64| (side * 10.0).round() as i64;
        let mut events: Vec<(f64, bool, i64, bool)> = Vec::with_capacity(2 * sides.len());
        for &(from, to, side, before) in sides {
            events.push((from, true, key(side), before));
            events.push((to, false, key(side), before));
        }
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Objects before the line push it on, those after it push it back.
        let mut open: [BTreeMap<i64, usize>; 2] = [BTreeMap::new(), BTreeMap::new()];
        let mut current = self.base;
        let mut i = 0;
        while let Some(&(along, ..)) = events.get(i) {
            while let Some(&(at, enters, side, before)) = events.get(i)
                && at == along
            {
                let held = &mut open[usize::from(before)];
                if enters {
                    *held.entry(side).or_default() += 1;
                } else if let Some(count) = held.get_mut(&side) {
                    *count -= 1;
                    if *count == 0 {
                        held.remove(&side);
                    }
                }
                i += 1;
            }
            let low = open[1].last_key_value().map(|(k, _)| *k as f64 / 10.0);
            let high = open[0].first_key_value().map(|(k, _)| *k as f64 / 10.0);
            let across = match (low, high) {
                (Some(low), None) => (low + DETOUR_ROOM_MM).min(self.base + reach),
                (None, Some(high)) => (high - DETOUR_ROOM_MM).max(self.base - reach),
                // Objects of both sides cross the line here: no way around.
                _ => self.base,
            };
            if across != current {
                self.steps.push((along, across));
                current = across;
            }
        }
    }
}

/// A cut line ready for the search of the crossings.
#[derive(Clone, Debug)]
struct Line {
    upright: bool,
    /// The range of its places across.
    low: f64,
    high: f64,
    /// `(along, across)`, a little longer than the line at both ends.
    points: Vec<(f64, f64)>,
}

/// The grid of a division with its cut lines. Rows are counted from the
/// bottom here, from the top in [`Cell::row`].
#[derive(Clone, Debug)]
struct Grid {
    field: [f64; 2],
    overlap: f64,
    bounds: RectMm,
    columns: Axis,
    rows: Axis,
    /// [`Cell::index`] of `row * columns + column`.
    order: Vec<usize>,
    /// Column and row of each [`Cell::index`].
    places: Vec<(usize, usize)>,
    /// Line on the right of each cell but the last column, by row.
    vertical: Vec<Vec<Seam>>,
    /// Line above each cell but the last row, by column.
    horizontal: Vec<Vec<Seam>>,
    /// All of them, made once the lines are bent ([`Grid::trace`]).
    lines: Vec<Line>,
}

/// Places from the centre to the sides, the first of a pair first.
fn from_the_centre(count: usize) -> Vec<usize> {
    let mut places: Vec<usize> = (0..count).collect();
    places.sort_by_key(|&i| ((2 * i + 1).abs_diff(count), i));
    places
}

impl Grid {
    fn new(bounds: RectMm, field: [f64; 2], overlap: f64) -> Result<Self, SplitError> {
        let columns = Axis::new(bounds.min.x, bounds.max.x, field[0], overlap)?;
        let rows = Axis::new(bounds.min.y, bounds.max.y, field[1], overlap)?;
        if columns.count * rows.count > MAX_PARTS {
            return Err(SplitError::TooManyParts);
        }
        let mut places = Vec::new();
        for from_top in from_the_centre(rows.count) {
            for column in from_the_centre(columns.count) {
                places.push((column, rows.count - 1 - from_top));
            }
        }
        let mut order = vec![0; places.len()];
        for (index, &(column, row)) in places.iter().enumerate() {
            order[row * columns.count + column] = index;
        }
        let seams = |across: &Axis, along: &Axis, min: f64, max: f64| -> Vec<Vec<Seam>> {
            (0..along.count)
                .map(|i| {
                    let (from, to) = along.span(i, min, max);
                    (1..across.count)
                        .map(|j| Seam {
                            base: across.line(j - 1),
                            from,
                            to,
                            steps: Vec::new(),
                        })
                        .collect()
                })
                .collect()
        };
        Ok(Self {
            vertical: seams(&columns, &rows, bounds.min.y, bounds.max.y),
            horizontal: seams(&rows, &columns, bounds.min.x, bounds.max.x),
            field,
            overlap,
            bounds,
            columns,
            rows,
            order,
            places,
            lines: Vec::new(),
        })
    }

    fn index(&self, column: usize, row: usize) -> usize {
        self.order
            .get(row * self.columns.count + column)
            .copied()
            .unwrap_or(0)
    }

    fn hoop_center(&self, column: usize, row: usize) -> Vec2 {
        Vec2::new(
            on_grid(self.columns.center(column)),
            on_grid(self.rows.center(row)),
        )
    }

    fn cells(&self) -> Vec<Cell> {
        let half = Vec2::new(self.columns.step / 2.0, self.rows.step / 2.0);
        self.places
            .iter()
            .enumerate()
            .map(|(index, &(column, row))| {
                let center = Vec2::new(self.columns.center(column), self.rows.center(row));
                Cell {
                    index,
                    column,
                    row: self.rows.count - 1 - row,
                    rect: RectMm {
                        min: center - half,
                        max: center + half,
                    },
                    hoop_center: self.hoop_center(column, row),
                }
            })
            .collect()
    }

    /// Half of the seam of the cut pieces: they stay in the hoop field.
    fn half_seam(&self) -> f64 {
        (SEAM_MM / 2.0).min(self.overlap / 2.0)
    }

    /// `rect` is in the hoop field of the cell `index`.
    fn fits(&self, index: usize, rect: &RectMm) -> bool {
        self.places.get(index).is_some_and(|&(column, row)| {
            let c = self.hoop_center(column, row);
            let (x, y) = (self.field[0] / 2.0 + FIT_MM, self.field[1] / 2.0 + FIT_MM);
            rect.min.x >= c.x - x
                && rect.max.x <= c.x + x
                && rect.min.y >= c.y - y
                && rect.max.y <= c.y + y
        })
    }

    /// The cell that takes `rect` whole: with `smart`, the one of its centre
    /// if it fits the hoop there, then the nearest where it fits; without,
    /// the cell that holds it.
    fn whole(&self, rect: &RectMm, smart: bool) -> Option<usize> {
        if !smart {
            let column = self.columns.holding(rect.min.x, rect.max.x)?;
            let row = self.rows.holding(rect.min.y, rect.max.y)?;
            return Some(self.index(column, row));
        }
        let center = rect.center();
        let own = self.index(self.columns.cell(center.x), self.rows.cell(center.y));
        if self.fits(own, rect) {
            return Some(own);
        }
        let distance = |index: usize| {
            self.places.get(index).map_or(f64::INFINITY, |&(c, r)| {
                (self.hoop_center(c, r) - center).length_squared()
            })
        };
        (0..self.places.len())
            .filter(|&i| self.fits(i, rect))
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)).then(a.cmp(&b)))
    }

    /// Bends the cut lines around the whole objects (point 3).
    fn bend(&mut self, whole: &[(RectMm, usize)]) {
        // Inside the band with the seam, and never as far as the next line.
        let step = self.columns.step.min(self.rows.step);
        let reach = (self.overlap / 2.0 - self.half_seam()).min(step / 2.0 - 1.0);
        if reach <= 0.0 {
            return;
        }
        // Where two lines meet they are straight: they meet on the grid.
        let guard = reach + 0.1;
        let bend = |seams: &mut Vec<Vec<Seam>>, upright: bool| {
            let last_along = seams.len().saturating_sub(1);
            for (i, line) in seams.iter_mut().enumerate() {
                for (j, seam) in line.iter_mut().enumerate() {
                    let from = seam.from + if i == 0 { 0.0 } else { guard };
                    let to = seam.to - if i == last_along { 0.0 } else { guard };
                    let mut sides = Vec::new();
                    for &(rect, cell) in whole {
                        let Some(&(column, row)) = self.places.get(cell) else {
                            continue;
                        };
                        let (place, low, high, start, end) = if upright {
                            (column, rect.min.x, rect.max.x, rect.min.y, rect.max.y)
                        } else {
                            (row, rect.min.y, rect.max.y, rect.min.x, rect.max.x)
                        };
                        let before = place <= j;
                        let side = if before { high } else { low };
                        let crosses = if before {
                            high > seam.base && low < seam.base + reach
                        } else {
                            low < seam.base && high > seam.base - reach
                        };
                        let (start, end) = (start.max(from), end.min(to));
                        if crosses && start < end {
                            sides.push((start, end, side, before));
                        }
                    }
                    seam.bend(&sides, reach);
                }
            }
        };
        let (mut vertical, mut horizontal) = (self.vertical.clone(), self.horizontal.clone());
        bend(&mut vertical, true);
        bend(&mut horizontal, false);
        self.vertical = vertical;
        self.horizontal = horizontal;
    }

    /// The cell that owns `p`: every point of the plane has one.
    fn owner(&self, p: Vec2) -> usize {
        let (column, row) = (self.columns.cell(p.x), self.rows.cell(p.y));
        // A line bends by less than half a step ([`Self::bend`]): only the
        // two around the cell can have the point on their other side.
        let moved = |cell: usize, before: Option<&Seam>, after: Option<&Seam>, along, across| {
            if before.is_some_and(|seam| across < seam.at(along)) {
                cell - 1
            } else if after.is_some_and(|seam| across >= seam.at(along)) {
                cell + 1
            } else {
                cell
            }
        };
        let upright = |j: usize| self.vertical.get(row).and_then(|line| line.get(j));
        let level = |i: usize| self.horizontal.get(column).and_then(|line| line.get(i));
        self.index(
            moved(
                column,
                column.checked_sub(1).and_then(upright),
                upright(column),
                p.y,
                p.x,
            ),
            moved(
                row,
                row.checked_sub(1).and_then(level),
                level(row),
                p.x,
                p.y,
            ),
        )
    }

    /// The four sides of a cell as polylines, counter-clockwise from the
    /// bottom left: the ring of the cell, open towards the outside of the
    /// design by [`OUTSIDE_MM`].
    fn ring(&self, column: usize, row: usize) -> Vec<Vec2> {
        let out = OUTSIDE_MM;
        let (x0, x1) = (self.bounds.min.x - out, self.bounds.max.x + out);
        let (y0, y1) = (self.bounds.min.y - out, self.bounds.max.y + out);
        let (left, right) = self.columns.span(column, x0, x1);
        let (bottom, top) = self.rows.span(row, y0, y1);
        let vertical = |j: Option<usize>| {
            j.and_then(|j| self.vertical.get(row)?.get(j))
                .map(|seam| seam.polyline(bottom, top))
        };
        let horizontal = |i: Option<usize>| {
            i.and_then(|i| self.horizontal.get(column)?.get(i))
                .map(|seam| seam.polyline(left, right))
        };
        let straight = |from: f64, to: f64, across: f64| vec![(from, across), (to, across)];
        let sides = [
            horizontal(row.checked_sub(1)).unwrap_or_else(|| straight(left, right, y0)),
            vertical(Some(column)).unwrap_or_else(|| straight(bottom, top, x1)),
            horizontal(Some(row)).unwrap_or_else(|| straight(left, right, y1)),
            vertical(column.checked_sub(1)).unwrap_or_else(|| straight(bottom, top, x0)),
        ];
        // The end of a bent line on the outside is not on the grid: the
        // corner takes each coordinate from the line across it.
        let end = |side: &[(f64, f64)], last: bool| {
            let point = if last { side.last() } else { side.first() };
            point.map_or(0.0, |p| p.1)
        };
        let corners = [
            Vec2::new(end(&sides[3], false), end(&sides[0], false)),
            Vec2::new(end(&sides[1], false), end(&sides[0], true)),
            Vec2::new(end(&sides[1], true), end(&sides[2], true)),
            Vec2::new(end(&sides[3], true), end(&sides[2], false)),
        ];
        let mut ring: Vec<Vec2> = Vec::new();
        for (k, side) in sides.iter().enumerate() {
            ring.push(corners[k]);
            let inner = side.get(1..side.len().saturating_sub(1)).unwrap_or(&[]);
            let point = |&(along, across): &(f64, f64)| {
                if k % 2 == 0 {
                    Vec2::new(along, across)
                } else {
                    Vec2::new(across, along)
                }
            };
            if k < 2 {
                ring.extend(inner.iter().map(point));
            } else {
                ring.extend(inner.iter().rev().map(point));
            }
        }
        ring
    }

    /// The cut lines, by row from the top, then by column: the upright ones
    /// first. Each with whether it is upright and its seam.
    fn seams(&self) -> Vec<([usize; 2], bool, &Seam)> {
        let mut seams = Vec::new();
        for row in (0..self.rows.count).rev() {
            for (column, seam) in self.vertical.get(row).into_iter().flatten().enumerate() {
                let (a, b) = (self.index(column, row), self.index(column + 1, row));
                seams.push(([a.min(b), a.max(b)], true, seam));
            }
        }
        for row in (1..self.rows.count).rev() {
            for (column, line) in self.horizontal.iter().enumerate() {
                if let Some(seam) = line.get(row - 1) {
                    let (a, b) = (self.index(column, row - 1), self.index(column, row));
                    seams.push(([a.min(b), a.max(b)], false, seam));
                }
            }
        }
        seams
    }

    fn cuts(&self) -> Vec<CutLine> {
        self.seams()
            .into_iter()
            .map(|(between, upright, seam)| CutLine {
                between,
                points: seam
                    .polyline(seam.from, seam.to)
                    .into_iter()
                    .map(|(along, across)| {
                        if upright {
                            Vec2::new(across, along)
                        } else {
                            Vec2::new(along, across)
                        }
                    })
                    .collect(),
            })
            .collect()
    }

    /// Arm of the marks, on a multiple of 0.1 mm; `None` when the band is
    /// too narrow for a cross.
    fn mark_arm(&self) -> Option<f64> {
        let room = ((self.overlap / 2.0 - 0.1) * 10.0 + 1e-6).floor() / 10.0;
        (room >= MIN_MARK_ARM_MM).then_some(room.min(MARK_ARM_MM))
    }

    /// The marks of the cut lines with content on both sides (point 5).
    fn marks(
        &self,
        cuts: &[CutLine],
        assignment: &[(ObjectId, Assignment)],
        options: &SplitOptions,
    ) -> Vec<Mark> {
        let Some(arm) = self.mark_arm().filter(|_| options.marks) else {
            return Vec::new();
        };
        let mut content = vec![false; self.places.len()];
        for (_, assignment) in assignment {
            let cells = match assignment {
                Assignment::Whole(cell) => std::slice::from_ref(cell),
                Assignment::Letters(cells) | Assignment::Cut(cells) => cells,
                Assignment::Left => &[],
            };
            for &cell in cells {
                if let Some(full) = content.get_mut(cell) {
                    *full = true;
                }
            }
        }
        let full = |cell: usize| content.get(cell).copied().unwrap_or(false);
        let mut labels = ('A'..='Z').chain('a'..='z').cycle();
        let mut marks = Vec::new();
        for (cut, (between, upright, seam)) in cuts.iter().zip(self.seams()) {
            debug_assert_eq!(cut.between, between);
            if !between.into_iter().all(full) {
                continue;
            }
            let Some(label) = labels.next() else {
                break;
            };
            let Some(&(column, row)) = self.places.get(between[0]) else {
                continue;
            };
            let hoop = self.hoop_center(column, row);
            let (hoop, field) = if upright {
                (hoop.y, self.field[1])
            } else {
                (hoop.x, self.field[0])
            };
            // On a short line the two crosses keep a millimetre between them.
            let middle = (seam.from + seam.to) / 2.0;
            let half = ((seam.to - seam.from) / 2.0 - MARK_INSET_MM).max(arm + 0.5);
            let limit = (field / 2.0 - arm - 0.1).max(0.0);
            let room = (self.overlap / 2.0 - arm - 0.1).max(0.0);
            for along in [middle - half, middle + half] {
                let along = along.clamp(hoop - limit, hoop + limit);
                let across = seam.at(along).clamp(seam.base - room, seam.base + room);
                let (along, across) = (on_grid(along), on_grid(across));
                marks.push(Mark {
                    label,
                    center: if upright {
                        Vec2::new(across, along)
                    } else {
                        Vec2::new(along, across)
                    },
                    parts: between,
                });
            }
        }
        marks
    }

    /// The cells that `rect` meets, ascending, cut lines included.
    fn meeting(&self, rect: &RectMm) -> Vec<usize> {
        // How far a line goes back or on from its place on the grid.
        let reach = |seam: Option<&Seam>, back: bool| {
            seam.map_or(0.0, |s| {
                s.steps
                    .iter()
                    .map(|&(_, across)| {
                        if back {
                            s.base - across
                        } else {
                            across - s.base
                        }
                    })
                    .fold(0.0, f64::max)
            })
        };
        let inside = |(column, row): (usize, usize)| {
            let left = column.checked_sub(1);
            let below = row.checked_sub(1);
            let upright = |j: usize| self.vertical.get(row).and_then(|l| l.get(j));
            let level = |i: usize| self.horizontal.get(column).and_then(|l| l.get(i));
            left.is_none_or(|j| rect.max.x > self.columns.line(j) - reach(upright(j), true))
                && (column + 1 == self.columns.count
                    || rect.min.x < self.columns.line(column) + reach(upright(column), false))
                && below.is_none_or(|i| rect.max.y > self.rows.line(i) - reach(level(i), true))
                && (row + 1 == self.rows.count
                    || rect.min.y < self.rows.line(row) + reach(level(row), false))
        };
        (0..self.places.len())
            .filter(|&i| self.places.get(i).is_some_and(|&place| inside(place)))
            .collect()
    }

    /// Makes the polylines of the cut lines, once they do not change any more.
    fn trace(&mut self) {
        self.lines = self
            .seams()
            .into_iter()
            .map(|(_, upright, seam)| {
                let (low, high) = seam
                    .steps
                    .iter()
                    .fold((seam.base, seam.base), |(l, h), s| (l.min(s.1), h.max(s.1)));
                Line {
                    upright,
                    low,
                    high,
                    points: seam.polyline(seam.from - OUTSIDE_MM, seam.to + OUTSIDE_MM),
                }
            })
            .collect();
    }

    /// Where the segment from `a` to `b` crosses the cut lines, as fractions
    /// of it, ascending, both ends included. The pieces of the lines it reads
    /// charge `budget`.
    fn crossings(&self, a: Vec2, b: Vec2, budget: &mut Budget) -> Result<Vec<f64>, SplitError> {
        let mut at = vec![0.0, 1.0];
        let mut read = self.lines.len();
        let d = b - a;
        for line in &self.lines {
            // In the frame of the line: along it and across it.
            let (p, q) = if line.upright {
                (Vec2::new(a.y, a.x), Vec2::new(d.y, d.x))
            } else {
                (a, d)
            };
            if p.y.max(p.y + q.y) < line.low || p.y.min(p.y + q.y) > line.high {
                continue;
            }
            // The pieces beside the segment, with room for the rounding.
            let from = p.x.min(p.x + q.x) - FIT_MM;
            let to = p.x.max(p.x + q.x) + FIT_MM;
            let first = line.points.partition_point(|v| v.0 < from);
            let last = line.points.partition_point(|v| v.0 <= to);
            let near = line
                .points
                .get(first.saturating_sub(1)..(last + 1).min(line.points.len()))
                .unwrap_or(&[]);
            read += near.len();
            for w in near.windows(2) {
                let (from, to) = (Vec2::new(w[0].0, w[0].1), Vec2::new(w[1].0, w[1].1));
                let side = to - from;
                let den = q.cross(side);
                if den == 0.0 {
                    continue;
                }
                let t = (from - p).cross(side) / den;
                let u = (from - p).cross(q) / den;
                if t > 0.0 && t < 1.0 && (0.0..=1.0).contains(&u) {
                    at.push(t);
                }
            }
        }
        spend(budget, read as u64)?;
        at.sort_by(f64::total_cmp);
        at.dedup();
        Ok(at)
    }

    /// The runs of the segment from `a` to `b` in one cell each, as the cell
    /// and the fractions where it starts and ends.
    fn runs(
        &self,
        a: Vec2,
        b: Vec2,
        budget: &mut Budget,
    ) -> Result<Vec<(usize, f64, f64)>, SplitError> {
        let mut runs: Vec<(usize, f64, f64)> = Vec::new();
        let crossings = self.crossings(a, b, budget)?;
        spend(budget, STITCH_WORK * crossings.len() as u64)?;
        for w in crossings.windows(2) {
            let owner = self.owner(a.lerp(b, (w[0] + w[1]) / 2.0));
            match runs.last_mut() {
                Some(run) if run.0 == owner => run.2 = w[1],
                _ => runs.push((owner, w[0], w[1])),
            }
        }
        Ok(runs)
    }
}

/// Takes `units` from the budget of the division.
fn spend(budget: &mut Budget, units: u64) -> Result<(), SplitError> {
    budget.spend(units).map_err(|_| SplitError::TooLarge)
}

/// The size of the hoop field for an orientation, and whether it is turned
/// against the catalogue.
fn turned(hoop: [f64; 2], upright: bool) -> ([f64; 2], bool) {
    let (short, long) = (hoop[0].min(hoop[1]), hoop[0].max(hoop[1]));
    let field = if upright {
        [short, long]
    } else {
        [long, short]
    };
    (field, field != hoop)
}

fn check(options: &SplitOptions) -> Result<(), SplitError> {
    let [w, h] = options.hoop_mm;
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(SplitError::InvalidOptions("hoop_mm"));
    }
    let overlap = options.overlap_mm;
    if !(0.0..=MAX_OVERLAP_MM).contains(&overlap) || w.min(h) - overlap < MIN_GRID_STEP_MM {
        return Err(SplitError::InvalidOptions("overlap_mm"));
    }
    Ok(())
}

/// The preview with the grid it is made on.
fn plan(boxes: &ObjectBoxes, options: &SplitOptions) -> Result<(SplitLayout, Grid), SplitError> {
    check(options)?;
    let bounds = boxes.bounds.ok_or(SplitError::Empty)?;
    let (level, upright) = (
        turned(options.hoop_mm, false),
        turned(options.hoop_mm, true),
    );
    let grid_of = |field: [f64; 2]| Grid::new(bounds, field, options.overlap_mm);
    let ((field_mm, turned), mut grid) = match options.orientation {
        Orientation::Horizontal => (level, grid_of(level.0)?),
        Orientation::Vertical => (upright, grid_of(upright.0)?),
        Orientation::Auto => match (grid_of(level.0), grid_of(upright.0)) {
            (Ok(a), Ok(b)) if b.places.len() < a.places.len() => (upright, b),
            (Ok(a), _) => (level, a),
            (Err(_), Ok(b)) => (upright, b),
            (Err(error), Err(_)) => return Err(error),
        },
    };

    let mut problems = Vec::new();
    let mut whole = Vec::new();
    let mut assignment: Vec<(ObjectId, Assignment)> = Vec::with_capacity(boxes.objects.len());
    for object in &boxes.objects {
        let place = match &object.rect {
            None => {
                problems.push(SplitProblem::NotStitched(object.id));
                Assignment::Left
            }
            Some(rect) => match grid.whole(rect, options.smart) {
                Some(cell) => Assignment::Whole(cell),
                None => divided(&grid, &object.cut, rect, options.smart),
            },
        };
        if let (Some(rect), Assignment::Whole(cell)) = (object.rect, &place) {
            whole.push((rect, *cell));
        }
        if object.rect.is_some() && place == Assignment::Left {
            problems.push(SplitProblem::TooLarge(object.id));
        }
        assignment.push((object.id, place));
    }
    if options.smart {
        grid.bend(&whole);
    }
    grid.trace();
    for ((_, place), object) in assignment.iter_mut().zip(&boxes.objects) {
        if let (Assignment::Cut(cells), Some(rect)) = (place, &object.rect) {
            *cells = grid.meeting(rect);
        }
    }
    let cuts = grid.cuts();
    let layout = SplitLayout {
        field_mm,
        turned,
        columns: grid.columns.count,
        rows: grid.rows.count,
        bounds,
        cells: grid.cells(),
        marks: grid.marks(&cuts, &assignment, options),
        cuts,
        assignment,
        problems,
    };
    Ok((layout, grid))
}

/// Where an object that goes whole in no cell goes; [`Assignment::Left`]
/// when it must not be cut. The cells of a cut object come later, with the
/// cut lines.
fn divided(grid: &Grid, cut: &CutRule, rect: &RectMm, smart: bool) -> Assignment {
    match cut {
        CutRule::Letters(letters) => {
            letter_cells(grid, letters).map_or(Assignment::Left, |cells| {
                let cells: BTreeSet<usize> = cells.into_iter().collect();
                Assignment::Letters(cells.into_iter().collect())
            })
        }
        // Never cut, also without the smart cut: whole where it fits.
        CutRule::Never => (!smart)
            .then(|| grid.whole(rect, true))
            .flatten()
            .map_or(Assignment::Left, Assignment::Whole),
        CutRule::Lines => Assignment::Cut(Vec::new()),
    }
}

/// The box of the stitches of each letter of a text.
fn letter_boxes(text: &TextObject, outline: &Outline) -> Vec<RectMm> {
    // The stitches go past the outline by the pull compensation.
    let room = match &text.stitch {
        TextStitch::Satin(p) => p.pull_comp,
        TextStitch::Fill(p) => p.pull_comp,
        TextStitch::Running(_) => 0.0,
    };
    let room = Vec2::new(room, room);
    outline
        .letters
        .iter()
        .map(|letter| RectMm {
            min: letter.bounds.min - room,
            max: letter.bounds.max + room,
        })
        .collect()
}

/// The cell of each letter of a text, whole; `None` when a letter fits no
/// hoop.
fn letter_cells(grid: &Grid, letters: &[RectMm]) -> Option<Vec<usize>> {
    letters.iter().map(|rect| grid.whole(rect, true)).collect()
}

/// The stitches of the pieces of an object: a cell and its records in design
/// coordinates, ascending by cell.
type Pieces = Vec<(usize, Vec<Sewn>)>;

/// A record in design coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sewn {
    at: Tenths,
    kind: BlockKind,
}

impl Sewn {
    const fn new(at: Tenths, kind: BlockKind) -> Self {
        Self { at, kind }
    }
}

impl From<&StitchPoint> for Sewn {
    fn from(p: &StitchPoint) -> Self {
        let kind = match p.kind {
            Kind::Stitch => BlockKind::Stitch,
            Kind::Jump => BlockKind::Jump,
            Kind::Trim => BlockKind::Trim,
            Kind::Stop => BlockKind::Stop,
        };
        Self::new([i64::from(p.x), -i64::from(p.y)], kind)
    }
}

/// A cell as an area, and grown by half of the seam.
#[derive(Clone, Debug)]
struct CellArea {
    own: Area,
    grown: Area,
}

/// Cuts objects, on one budget of boolean work (ADR 0018).
struct Cutter<'a, 'b> {
    doc: &'a Document,
    grid: &'a Grid,
    positions: &'a HashMap<ObjectId, usize>,
    tasks: Tasks<'b>,
    regions: Vec<Option<Arc<CellArea>>>,
}

/// The result of a boolean task whose failure stops the division.
fn done<T>(outcome: Outcome<T>) -> Result<T, SplitError> {
    match outcome {
        Ok(Ok(value)) => Ok(value),
        _ => Err(SplitError::TooLarge),
    }
}

/// The stitches of a piece; empty when the piece is too small for a stitch.
fn stitches_of<T: Default>(result: Result<T, StitchError>) -> Result<T, SplitError> {
    match result {
        Ok(points) => Ok(points),
        Err(StitchError::TooLarge) => Err(SplitError::TooLarge),
        Err(_) => Ok(T::default()),
    }
}

impl Cutter<'_, '_> {
    fn spend(&mut self, units: u64) -> Result<(), SplitError> {
        spend(self.tasks.budget, units)
    }

    /// Charges `count` records.
    fn charge(&mut self, count: usize) -> Result<(), SplitError> {
        self.spend(STITCH_WORK.saturating_mul(count as u64))
    }

    /// The row anchor of a region of a fill; `None` when it is too small for
    /// a row.
    fn anchor(&mut self, region: &Region, params: &FillParams) -> Result<Option<Vec2>, SplitError> {
        let (anchor, spent) = fill_row_anchor_within(region, params, self.tasks.budget.left());
        self.spend(spent)?;
        stitches_of(anchor.map(Some))
    }

    fn region(&mut self, cell: usize) -> Result<Arc<CellArea>, SplitError> {
        if let Some(Some(region)) = self.regions.get(cell) {
            return Ok(Arc::clone(region));
        }
        let (column, row) = self.grid.places.get(cell).copied().unwrap_or_default();
        let ring = self.grid.ring(column, row);
        let seam = self.grid.half_seam();
        let region = Arc::new(done(self.tasks.budget.task(&mut None, |work| {
            let own = Area::from_rings_within(&[ring], FillRule::NonZero, work)?;
            let grown = offset_within(&own, seam, KNOCKOUT_MITER_LIMIT, work)?;
            Ok(CellArea { own, grown })
        }))?);
        if let Some(slot) = self.regions.get_mut(cell) {
            *slot = Some(Arc::clone(&region));
        }
        Ok(region)
    }

    /// The connected areas a fill sews, each with the anchor of its rows:
    /// the regions that the export gives to the engine.
    fn sewn_areas(
        &mut self,
        cache: &mut StitchCache,
        index: usize,
        object: &Object,
        shape: &Shape,
        params: &FillParams,
    ) -> Result<Vec<(Area, Vec2)>, SplitError> {
        let ObjectBody::Shape {
            contours,
            knockouts,
            ..
        } = &object.body
        else {
            return Ok(Vec::new());
        };
        let Some(cover) = done(self.tasks.cover(cache, index, object))? else {
            return Ok(Vec::new());
        };
        if contours.is_empty() && knockouts.is_empty() {
            let Some(path) = shape.to_path() else {
                return Ok(Vec::new());
            };
            return Ok(self
                .anchor(&Region::new(path), params)?
                .map(|anchor| vec![(cover.area.clone(), anchor)])
                .unwrap_or_default());
        }
        // The live knockouts, as `StitchCache::stitches_at`.
        let own = cache.bounds(object);
        let mut cuts = Vec::new();
        for id in knockouts {
            let Some(above) = self.positions.get(id).copied().filter(|&i| i > index) else {
                continue;
            };
            let knockout = &self.doc.objects[above];
            if matches!(knockout.body, ObjectBody::StitchBlock { .. })
                || !reaches(own, cover_box(knockout, cache.bounds(knockout)))
            {
                continue;
            }
            let overlap = self.doc.settings.overlap_mm;
            if let Some(area) = done(self.tasks.shrunk(cache, above, knockout, overlap))? {
                cuts.push(area);
            }
        }
        let mut sewn = cover.area.clone();
        for step in steps(cuts.iter().map(|cut| cut.vertex_count())) {
            sewn = done(
                self.tasks
                    .budget
                    .task(&mut None, |work| cut_within(&sewn, &cuts[step], work)),
            )?;
        }
        let mut areas = Vec::with_capacity(sewn.pieces.len());
        for piece in sewn.pieces {
            if let Some(anchor) = self.anchor(&piece.to_region(), params)? {
                areas.push((
                    Area {
                        pieces: vec![piece],
                    },
                    anchor,
                ));
            }
        }
        Ok(areas)
    }

    /// The pieces of a fill (point 4).
    fn fill(
        &mut self,
        cache: &mut StitchCache,
        index: usize,
        object: &Object,
        shape: &Shape,
        params: &FillParams,
        bounds: RectMm,
    ) -> Result<Pieces, SplitError> {
        let areas = self.sewn_areas(cache, index, object, shape, params)?;
        let mut result = Vec::new();
        for cell in self.grid.meeting(&bounds) {
            let region = self.region(cell)?;
            let mut runs = Vec::new();
            for (area, anchor) in &areas {
                let cut = done(self.tasks.budget.task(&mut None, |work| {
                    area.intersection_within(&region.grown, work)
                }))?;
                for piece in cut.pieces {
                    // A piece only in the seam belongs to the neighbour.
                    let inside = piece.outer.iter().any(|&p| self.grid.owner(p) == cell);
                    let piece = Area {
                        pieces: vec![piece],
                    };
                    if !inside
                        && done(self.tasks.budget.task(&mut None, |work| {
                            piece.intersection_within(&region.own, work)
                        }))?
                        .is_empty()
                    {
                        continue;
                    }
                    for piece in &piece.pieces {
                        let left = self.tasks.budget.left();
                        let (points, spent) =
                            fill_anchored_within(&piece.to_region(), params, *anchor, left);
                        self.spend(spent)?;
                        let points = stitches_of(points)?;
                        if !points.is_empty() {
                            runs.push(points);
                        }
                    }
                }
            }
            result.push((cell, self.chained(cell, runs)?));
        }
        Ok(result)
    }

    /// The runs of one object in one cell, as the export joins them.
    ///
    /// The ends of the rows and the sides of a column can pass the cut by the
    /// pull compensation or by half a width: in a narrow overlap they stop at
    /// the edge of the hoop field.
    fn chained(
        &mut self,
        cell: usize,
        runs: Vec<Vec<StitchPoint>>,
    ) -> Result<Vec<Sewn>, SplitError> {
        // The search of the nearest run reads the others, for each run.
        self.spend((runs.len() as u64).pow(2) / 4)?;
        let mut points = Vec::new();
        chain_pieces(&mut points, runs, Some(self.doc.settings.trim_jump_mm))
            .map_err(|_| SplitError::TooLarge)?;
        let (column, row) = self.grid.places.get(cell).copied().unwrap_or_default();
        let center = tenths(self.grid.hoop_center(column, row));
        let half = half_field(self.grid.field);
        Ok(points
            .iter()
            .map(|p| {
                let Sewn { at, kind } = Sewn::from(p);
                let at = [0, 1].map(|i| at[i].clamp(center[i] - half[i], center[i] + half[i]));
                Sewn { at, kind }
            })
            .collect())
    }

    /// The pieces of a running stitch or of a satin column (point 4).
    fn line(&mut self, shape: &Shape, stitch: &StitchSpec) -> Result<Pieces, SplitError> {
        let Some(curve) = shape.to_path().and_then(Curve::new) else {
            return Ok(Vec::new());
        };
        let mut by_cell: BTreeMap<usize, Vec<Vec<StitchPoint>>> = BTreeMap::new();
        let pieces = curve.pieces(self.grid, self.grid.half_seam(), self.tasks.budget)?;
        for (cell, path) in pieces {
            let points = stitches_of(match stitch {
                StitchSpec::Running(p) => ricuci_stitch::running(&path, p),
                StitchSpec::Satin(p) => ricuci_stitch::satin_line(&path, p),
                StitchSpec::Fill(_) | StitchSpec::Applique(_) => Ok(Vec::new()),
            })?;
            self.charge(points.len())?;
            if !points.is_empty() {
                by_cell.entry(cell).or_default().push(points);
            }
        }
        by_cell
            .into_iter()
            .map(|(cell, runs)| Ok((cell, self.chained(cell, runs)?)))
            .collect()
    }

    /// The letters of a text, whole, in their cells: those of one cell are
    /// sewn as a text of their own, so letters that touch are still united.
    fn letters(
        &mut self,
        cache: &mut StitchCache,
        object: &Object,
        text: &TextObject,
        letters: &[RectMm],
    ) -> Result<Pieces, SplitError> {
        let Some(Ok(outline)) = cache.outline(object) else {
            return Ok(Vec::new());
        };
        let Some(cells) = letter_cells(self.grid, letters) else {
            return Ok(Vec::new());
        };
        let mut result = Vec::new();
        for cell in cells.iter().copied().collect::<BTreeSet<_>>() {
            let part = Outline {
                letters: outline
                    .letters
                    .iter()
                    .zip(&cells)
                    .filter(|(_, c)| **c == cell)
                    .map(|(letter, _)| letter.clone())
                    .collect(),
                bounds: outline.bounds,
                missing: Vec::new(),
                vertices: outline.vertices,
            };
            let (area, groups) = done(
                self.tasks
                    .budget
                    .task(&mut None, |work| part.groups_within(work)),
            )?;
            let cover = Cover {
                groups,
                ..Cover::new(area, Fingerprint(0))
            };
            let trim = self.doc.settings.trim_jump_mm;
            let left = self.tasks.budget.left();
            let (points, spent) = crate::text::stitches(text, &part, &cover, trim, left);
            self.spend(spent)?;
            let points = match points {
                Ok(Ok(points)) => points,
                Ok(Err(StitchError::TooLarge)) | Err(_) => return Err(SplitError::TooLarge),
                Ok(Err(_)) => continue,
            };
            result.push((cell, points.iter().map(Sewn::from).collect()));
        }
        Ok(result)
    }

    /// The pieces of a stitch block (point 4): every stitch goes to the cell
    /// that owns its start. One that would end outside the hoop field there
    /// is divided on the cut lines. The runs follow the module rules.
    fn block(&mut self, points: &[BlockPoint]) -> Result<Pieces, SplitError> {
        let mut runs = Runs::new(self.grid.places.len());
        let mut at: Option<Tenths> = None;
        for p in points {
            let to = tenths(p.pos);
            match p.kind {
                BlockKind::Stitch => {
                    let from = at.unwrap_or(to);
                    let (a, b) = (millimetres(from), millimetres(to));
                    let owner = self.grid.owner(a);
                    if self.grid.fits(owner, &RectMm { min: b, max: b }) {
                        self.charge(runs.stitch(owner, from, to))?;
                    } else {
                        let cut = |t: f64| {
                            if t >= 1.0 { to } else { tenths(a.lerp(b, t)) }
                        };
                        for (cell, t0, t1) in self.grid.runs(a, b, self.tasks.budget)? {
                            self.charge(runs.stitch(cell, cut(t0), cut(t1)))?;
                        }
                    }
                    at = Some(to);
                }
                BlockKind::Jump => {
                    self.charge(1)?;
                    runs.jump(self.grid.owner(millimetres(to)), to);
                    at = Some(to);
                }
                BlockKind::Trim | BlockKind::Stop => {
                    self.charge(1)?;
                    runs.command(p.kind);
                }
            }
        }
        let limit = self.doc.settings.trim_jump_mm * 10.0;
        let mut by_cell: BTreeMap<usize, Vec<Sewn>> = BTreeMap::new();
        for (cell, run) in runs.runs {
            let run = tied(run);
            let piece = by_cell.entry(cell).or_default();
            if let (Some(last), Some(first)) = (piece.last().copied(), run.first())
                && last.kind != BlockKind::Trim
                && !within(last.at, first.at, limit)
            {
                piece.push(Sewn::new(last.at, BlockKind::Trim));
            }
            if piece.is_empty() {
                *piece = run;
            } else {
                piece.extend(run);
            }
        }
        Ok(by_cell.into_iter().collect())
    }
}

/// `a` and `b` are at most `limit` apart, 0.1 mm.
fn within(a: Tenths, b: Tenths, limit: f64) -> bool {
    let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
    dx * dx + dy * dy <= limit * limit
}

/// The runs of a cut block (module rules), each a jump and what follows it.
struct Runs {
    runs: Vec<(usize, Vec<Sewn>)>,
    /// The run of the last record, while a jump can go on with it.
    current: Option<usize>,
    /// The run of the last stitch.
    recent: Option<usize>,
    /// For each cell, its run of the continuous piece being read.
    open: Vec<Option<usize>>,
}

impl Runs {
    fn new(cells: usize) -> Self {
        Self {
            runs: Vec::new(),
            current: None,
            recent: None,
            open: vec![None; cells],
        }
    }

    /// Ends the continuous piece: only the current run can go on.
    fn close(&mut self) {
        self.open.fill(None);
        if let Some(index) = self.current
            && let Some((cell, _)) = self.runs.get(index)
            && let Some(slot) = self.open.get_mut(*cell)
        {
            *slot = Some(index);
        }
    }

    /// Adds the stitch from `from` to `to` to `cell`; the most records it
    /// gives.
    fn stitch(&mut self, cell: usize, from: Tenths, to: Tenths) -> usize {
        let stitch = Sewn::new(to, BlockKind::Stitch);
        let known = self.open.get(cell).copied().flatten();
        if let Some(index) = known
            && let Some((_, run)) = self.runs.get_mut(index)
        {
            if self.current == known {
                run.push(stitch);
                return 1;
            }
            // Back in the cell: from the last stitch there.
            if let Some(last) = run.last().filter(|s| s.kind == BlockKind::Stitch)
                && within(last.at, from, MAX_LINK as f64)
            {
                (self.current, self.recent) = (known, known);
                if within(last.at, from, DIRECT_LINK as f64) {
                    run.push(stitch);
                    return 1;
                }
                // Beside `from`, which can be a stitch of the other part.
                run.push(tie(from, to).first().copied().unwrap_or(stitch));
                run.push(stitch);
                return 2;
            }
        }
        let index = self.runs.len();
        self.runs
            .push((cell, vec![Sewn::new(from, BlockKind::Jump), stitch]));
        (self.current, self.recent) = (Some(index), Some(index));
        if let Some(slot) = self.open.get_mut(cell) {
            *slot = Some(index);
        }
        RUN_RECORDS + 1
    }

    /// A jump to `to`, in `cell`.
    fn jump(&mut self, cell: usize, to: Tenths) {
        match self.current.and_then(|index| self.runs.get_mut(index)) {
            Some((own, run)) if *own == cell => run.push(Sewn::new(to, BlockKind::Jump)),
            _ => self.current = None,
        }
        self.close();
    }

    /// A trim or a stop: at the end of the last run, also when the needle
    /// has already moved to another cell.
    fn command(&mut self, kind: BlockKind) {
        if let Some((_, run)) = self.recent.and_then(|index| self.runs.get_mut(index))
            && let Some(last) = run.last().copied()
            && (kind == BlockKind::Stop || last.kind != BlockKind::Trim)
        {
            run.push(Sewn::new(last.at, kind));
        }
        self.close();
    }
}

/// The tie of a cut run at `p`: three stitches towards `next`, there and
/// back. None of them is on `p`, which can be a stitch of the other part.
fn tie(p: Tenths, next: Tenths) -> Vec<Sewn> {
    let d = Vec2::new((next[0] - p[0]) as f64, (next[1] - p[1]) as f64);
    let Some(unit) = d.normalized() else {
        return Vec::new();
    };
    // Shorter on a short stitch: the tie stays on it.
    let step = TIE.min(d.length() / 3.0).max(1.0);
    [1.0, 2.0, 1.0]
        .into_iter()
        .map(|k| {
            let v = unit * (step * k);
            Sewn::new(
                [p[0] + v.x.round() as i64, p[1] + v.y.round() as i64],
                BlockKind::Stitch,
            )
        })
        .collect()
}

/// `run`, a jump and what follows it, with a tie at both ends.
fn tied(run: Vec<Sewn>) -> Vec<Sewn> {
    let stitch = |s: &&Sewn| s.kind == BlockKind::Stitch;
    let (Some(start), Some(end)) = (
        run.first().map(|s| s.at),
        run.iter().rposition(|s| s.kind == BlockKind::Stitch),
    ) else {
        return run;
    };
    let last = run[end].at;
    let next = run.iter().filter(stitch).find(|s| s.at != start);
    let before = run[..end].iter().rev().find(|s| s.at != last);
    // After the jump, and after a stitch on the same point.
    let head = if run
        .get(1)
        .is_some_and(|s| s.at == start && s.kind == BlockKind::Stitch)
    {
        2
    } else {
        1
    };
    let mut out = run[..head].to_vec();
    out.extend(next.into_iter().flat_map(|next| tie(start, next.at)));
    let end = (end + 1).max(head);
    out.extend_from_slice(&run[head..end]);
    out.extend(before.into_iter().flat_map(|before| tie(last, before.at)));
    out.extend_from_slice(&run[end..]);
    out
}

/// A path that can be cut at a distance along it, with its curves and nodes.
struct Curve {
    /// The segments, each from its start; the closing one included.
    segments: Vec<(Vec2, Seg)>,
    closed: bool,
    /// The flattened path: position along the segments (segment number plus
    /// parameter), distance along the path, point.
    vertices: Vec<(f64, f64, Vec2)>,
}

/// Adds the flattened curve from `t0` to `t1`, without its start, with the
/// tolerance test of `ricuci_geom::flatten`.
fn flatten_curve(
    [a, b, c, d]: [Vec2; 4],
    (t0, t1): (f64, f64),
    depth: u8,
    out: &mut Vec<(f64, Vec2)>,
) {
    let near = |p: Vec2| segment_distance_squared(p, a, d) <= AREA_TOLERANCE_MM * AREA_TOLERANCE_MM;
    if depth >= 32 || (near(b) && near(c)) {
        out.push((t1, d));
        return;
    }
    let ([a1, b1, c1, m], [_, b2, c2, d2]) = divide([a, b, c, d], 0.5);
    let middle = (t0 + t1) / 2.0;
    flatten_curve([a1, b1, c1, m], (t0, middle), depth + 1, out);
    flatten_curve([m, b2, c2, d2], (middle, t1), depth + 1, out);
}

/// The two halves of a cubic at `t` (de Casteljau).
fn divide([a, b, c, d]: [Vec2; 4], t: f64) -> ([Vec2; 4], [Vec2; 4]) {
    let (ab, bc, cd) = (a.lerp(b, t), b.lerp(c, t), c.lerp(d, t));
    let (abc, bcd) = (ab.lerp(bc, t), bc.lerp(cd, t));
    let m = abc.lerp(bcd, t);
    ([a, ab, abc, m], [m, bcd, cd, d])
}

impl Curve {
    fn new(path: Path) -> Option<Self> {
        if !path.is_finite() {
            return None;
        }
        let mut segments = Vec::with_capacity(path.segs.len() + 1);
        let mut start = path.start;
        for seg in &path.segs {
            segments.push((start, *seg));
            start = seg.end();
        }
        if path.closed && start != path.start {
            segments.push((start, Seg::Line(path.start)));
        }
        let mut vertices = vec![(0.0, 0.0, path.start)];
        let (mut length, mut previous) = (0.0, path.start);
        for (i, &(start, seg)) in segments.iter().enumerate() {
            let mut flat = Vec::new();
            match seg {
                Seg::Line(end) => flat.push((1.0, end)),
                Seg::Cubic(b, c, d) => flatten_curve([start, b, c, d], (0.0, 1.0), 0, &mut flat),
            }
            for (t, point) in flat {
                length += previous.distance(point);
                previous = point;
                vertices.push((i as f64 + t, length, point));
            }
        }
        (length > 0.0).then_some(Self {
            segments,
            closed: path.closed,
            vertices,
        })
    }

    fn length(&self) -> f64 {
        self.vertices.last().map_or(0.0, |v| v.1)
    }

    /// Position along the segments at `distance`; on a closed path a
    /// distance outside goes around.
    fn position(&self, distance: f64) -> f64 {
        let length = self.length();
        let count = self.segments.len() as f64;
        let (distance, turn) = if self.closed && distance < 0.0 {
            (distance + length, -count)
        } else if self.closed && distance > length {
            (distance - length, count)
        } else {
            (distance.clamp(0.0, length), 0.0)
        };
        let after = self
            .vertices
            .partition_point(|v| v.1 < distance)
            .clamp(1, self.vertices.len().saturating_sub(1).max(1));
        let (Some(a), Some(b)) = (self.vertices.get(after - 1), self.vertices.get(after)) else {
            return turn;
        };
        let span = b.1 - a.1;
        let t = if span > 0.0 {
            ((distance - a.1) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        turn + a.0 + (b.0 - a.0) * t
    }

    /// The path between two distances, with the nodes in between.
    fn between(&self, from: f64, to: f64) -> Option<Path> {
        let (from, to) = (self.position(from), self.position(to));
        let count = self.segments.len() as i64;
        let mut path: Option<Path> = None;
        for k in from.floor() as i64..to.ceil() as i64 {
            let (t0, t1) = ((from - k as f64).max(0.0), (to - k as f64).min(1.0));
            if t1 - t0 < 1e-9 {
                continue;
            }
            let &(start, seg) = self.segments.get(k.rem_euclid(count) as usize)?;
            let (start, seg) = match seg {
                Seg::Line(end) => {
                    let last = if t1 >= 1.0 { end } else { start.lerp(end, t1) };
                    (start.lerp(end, t0), Seg::Line(last))
                }
                Seg::Cubic(b, c, d) => {
                    let mut curve = [start, b, c, d];
                    if t1 < 1.0 {
                        curve = divide(curve, t1).0;
                    }
                    if t0 > 0.0 {
                        curve = divide(curve, t0 / t1).1;
                    }
                    let [a, b, c, d] = curve;
                    (a, Seg::Cubic(b, c, d))
                }
            };
            path.get_or_insert_with(|| Path {
                start,
                segs: Vec::new(),
                closed: false,
            })
            .segs
            .push(seg);
        }
        path
    }

    /// The pieces of the path in the cells of `grid`, in the order of the
    /// path, each longer by `seam` at the ends where it is cut.
    fn pieces(
        &self,
        grid: &Grid,
        seam: f64,
        budget: &mut Budget,
    ) -> Result<Vec<(usize, Path)>, SplitError> {
        let mut runs: Vec<(usize, f64, f64)> = Vec::new();
        for w in self.vertices.windows(2) {
            let ((_, from, a), (_, to, b)) = (w[0], w[1]);
            if to <= from {
                continue;
            }
            for (cell, t0, t1) in grid.runs(a, b, budget)? {
                let (start, end) = (from + (to - from) * t0, from + (to - from) * t1);
                match runs.last_mut() {
                    Some(run) if run.0 == cell => run.2 = end,
                    _ => runs.push((cell, start, end)),
                }
            }
        }
        let length = self.length();
        if let [(cell, ..)] = runs[..] {
            let mut whole = self.between(0.0, length);
            if let Some(path) = &mut whole {
                path.closed = self.closed;
            }
            return Ok(whole.map(|path| (cell, path)).into_iter().collect());
        }
        // The run through the start of a closed path is one piece.
        if self.closed
            && let (Some(first), Some(last)) = (runs.first().copied(), runs.last().copied())
            && first.0 == last.0
        {
            runs[0].1 = last.1 - length;
            runs.pop();
        }
        Ok(runs
            .into_iter()
            .filter_map(|(cell, from, to)| Some((cell, self.between(from - seam, to + seam)?)))
            .collect())
    }
}

/// Makes the document of one part.
struct Builder<'a> {
    cell: &'a Cell,
    offset: Tenths,
    document: Document,
    /// The content, with where it comes from and whether it starts a colour
    /// also after a block with the same thread.
    objects: Vec<(Object, Source, bool)>,
    /// Records of the content, with one between two objects.
    records: usize,
}

/// `at` in the coordinates of a part.
fn moved(at: Tenths, offset: Tenths) -> Vec2 {
    millimetres([at[0] - offset[0], at[1] - offset[1]])
}

impl<'a> Builder<'a> {
    fn new(doc: &Document, layout: &SplitLayout, cell: &'a Cell) -> Self {
        let [width, height] = layout.field_mm;
        Self {
            cell,
            offset: tenths(cell.hoop_center),
            document: Document {
                objects: Vec::new(),
                hoop: HoopSize::new(width, height),
                info: doc.info.clone(),
                settings: doc.settings,
                production: doc.production.clone(),
                next_id: 1,
            },
            objects: Vec::new(),
            records: 0,
        }
    }

    /// Counts an object of `records` records, within the limits of a
    /// document.
    fn count(&mut self, records: usize) -> Result<(), SplitError> {
        self.records += records + usize::from(self.records > 0);
        if self.records > MAX_BLOCK_POINTS.min(MAX_DOCUMENT_STITCHES)
            || self.objects.len() >= MAX_OBJECTS
        {
            return Err(SplitError::TooLarge);
        }
        Ok(())
    }

    fn points(&self, records: &[Sewn]) -> Vec<BlockPoint> {
        records
            .iter()
            .map(|r| BlockPoint {
                pos: moved(r.at, self.offset),
                kind: r.kind,
            })
            .collect()
    }

    /// Adds an object; [`Self::finish`] gives the ids.
    fn push(&mut self, from: &Object, records: &[Sewn], change: bool) -> Result<(), SplitError> {
        self.count(records.len())?;
        let points = self.points(records);
        self.objects.push((
            Object {
                id: from.id,
                name: from.name.clone(),
                thread: from.thread.clone(),
                body: ObjectBody::StitchBlock {
                    points,
                    color_change_at: None,
                },
            },
            Source::Object(from.id),
            change,
        ));
        Ok(())
    }

    /// An object with its own records.
    fn whole(&mut self, object: &Object, records: &[Record]) -> Result<(), SplitError> {
        let mut change = starts_colour(object);
        // A stop written as a colour change to the same thread (ADR 0020,
        // point 4) starts another block.
        for run in records.split(|r| r.command == Machine::ColorChange) {
            let sewn: Vec<Sewn> = run
                .iter()
                .filter_map(|r| {
                    let kind = match r.command {
                        Machine::Stitch => BlockKind::Stitch,
                        Machine::Jump => BlockKind::Jump,
                        Machine::Trim => BlockKind::Trim,
                        Machine::Stop => BlockKind::Stop,
                        _ => return None,
                    };
                    Some(Sewn::new(place(r), kind))
                })
                .collect();
            if sewn.is_empty() {
                continue;
            }
            self.push(object, &sewn, change)?;
            change = true;
        }
        Ok(())
    }

    fn piece(&mut self, object: &Object, records: &[Sewn]) -> Result<(), SplitError> {
        self.push(object, records, starts_colour(object))
    }

    /// Adds the basting and the marks before the content, and the ids.
    fn finish(
        mut self,
        layout: &SplitLayout,
        grid: &Grid,
        options: &SplitOptions,
    ) -> Result<Part, SplitError> {
        let marks: Vec<Mark> = layout
            .marks
            .iter()
            .filter(|m| m.parts.contains(&self.cell.index))
            .cloned()
            .collect();
        let mut first = Vec::new();
        if options.basting {
            first.push((self.basting(layout.field_mm), Source::Basting));
        }
        if let Some(arm) = grid.mark_arm().filter(|_| !marks.is_empty()) {
            first.push((self.points(&crosses(&marks, arm)), Source::Marks));
        }
        let mut objects = Vec::new();
        for (points, source) in first {
            self.count(points.len())?;
            objects.push((
                Object {
                    id: ObjectId(0),
                    // The interface names it from its source.
                    name: String::new(),
                    thread: Some(mark_thread()),
                    body: ObjectBody::StitchBlock {
                        points,
                        color_change_at: None,
                    },
                },
                source,
                false,
            ));
        }
        if objects.len() + self.objects.len() > MAX_OBJECTS {
            return Err(SplitError::TooLarge);
        }
        objects.append(&mut self.objects);
        let mut sources = Vec::with_capacity(objects.len());
        // Where the thread is after the objects so far.
        let mut end = None;
        for (mut object, source, change) in objects {
            if let ObjectBody::StitchBlock {
                points,
                color_change_at,
            } = &mut object.body
            {
                if change {
                    *color_change_at = end;
                }
                end = points.last().map(|p| p.pos).or(end);
            }
            object.id = ObjectId(self.document.next_id);
            self.document.next_id += 1;
            sources.push((object.id, source));
            self.document.objects.push(object);
        }
        if layout.turned {
            let [width, height] = layout.field_mm;
            let mut hoop = HoopSize::new(height, width);
            hoop.name = self.document.hoop.name.take();
            self.document.hoop = hoop;
            for object in &mut self.document.objects {
                if let ObjectBody::StitchBlock {
                    points,
                    color_change_at,
                } = &mut object.body
                {
                    for p in points.iter_mut() {
                        p.pos = turn(p.pos);
                    }
                    *color_change_at = color_change_at.map(turn);
                }
            }
        }
        Ok(Part {
            cell: self.cell.clone(),
            offset_01mm: self.offset,
            turned: layout.turned,
            move_from_previous_mm: Vec2::ZERO,
            document: self.document,
            marks,
            sources,
        })
    }

    /// The basting rectangle, in the coordinates of the part.
    fn basting(&self, field_mm: [f64; 2]) -> Vec<BlockPoint> {
        let mut extent = None;
        for (object, ..) in &self.objects {
            if let ObjectBody::StitchBlock { points, .. } = &object.body {
                for p in points {
                    extent = Extent::including(extent, tenths(p.pos));
                }
            }
        }
        let Some(extent) = extent else {
            return Vec::new();
        };
        let half = half_field(field_mm);
        let low = |i: usize| (extent.min[i] - BASTING_MARGIN).max(-half[i]);
        let high = |i: usize| (extent.max[i] + BASTING_MARGIN).min(half[i]);
        let corners = [
            [low(0), low(1)],
            [high(0), low(1)],
            [high(0), high(1)],
            [low(0), high(1)],
            [low(0), low(1)],
        ];
        let mut records = vec![
            Sewn::new(corners[0], BlockKind::Jump),
            Sewn::new(corners[0], BlockKind::Stitch),
        ];
        for w in corners.windows(2) {
            run_to(&mut records, w[0], w[1], BASTING_PITCH);
        }
        records
            .iter()
            .map(|r| BlockPoint {
                pos: millimetres(r.at),
                kind: r.kind,
            })
            .collect()
    }
}

/// The object was read after a colour change.
fn starts_colour(object: &Object) -> bool {
    matches!(
        object.body,
        ObjectBody::StitchBlock {
            color_change_at: Some(_),
            ..
        }
    )
}

/// Running stitches along an axis from `a` to `b`, up to `pitch` long.
fn run_to(records: &mut Vec<Sewn>, a: Tenths, b: Tenths, pitch: i64) {
    let length = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
    let count = (length + pitch - 1) / pitch;
    for k in 1..=count {
        let at = [0, 1].map(|i| a[i] + (b[i] - a[i]) * k / count);
        records.push(Sewn::new(at, BlockKind::Stitch));
    }
}

/// The crosses of the marks of a part, then the stop: each starts and ends
/// on its centre.
fn crosses(marks: &[Mark], arm_mm: f64) -> Vec<Sewn> {
    let arm = (arm_mm * 10.0).round() as i64;
    let mut records: Vec<Sewn> = Vec::new();
    for mark in marks {
        let c = tenths(mark.center);
        if let Some(last) = records.last().copied() {
            records.push(Sewn::new(last.at, BlockKind::Trim));
        }
        records.push(Sewn::new(c, BlockKind::Jump));
        records.push(Sewn::new(c, BlockKind::Stitch));
        for [dx, dy] in [[arm, 0], [-arm, 0], [0, arm], [0, -arm]] {
            let end = [c[0] + dx, c[1] + dy];
            run_to(&mut records, c, end, 10);
            run_to(&mut records, end, c, 10);
        }
    }
    if let Some(last) = records.last().copied() {
        records.push(Sewn::new(last.at, BlockKind::Stop));
    }
    records
}
