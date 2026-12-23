// SPDX-License-Identifier: AGPL-3.0-or-later

//! Divide on more hoops (ADR 0022, mockup `MultiTelaio.dc.html`): hoop,
//! orientation, overlap, smart cut, alignment marks and basting; the preview
//! of the parts, cut lines and marks; the hooping order with its
//! instructions; «Scheda di lavoro» and «Invia N parti».
//!
//! # Work of a frame
//!
//! - The boxes of the objects ([`ricuci_doc::split::object_boxes`]) are read
//!   once per generation of the document; the light layout
//!   ([`ricuci_doc::split::layout_with`]) is made from them only when an
//!   option changes. The stitches of the parts (`split`) are never made here.
//! - The parts of the other hoops of the list are counted when the overlap
//!   slider is released, not at every step: until then they keep the last
//!   count. [`State`] is cloned at every frame: what is large is behind an
//!   [`Arc`].
//! - The preview lines come from the machine output of the editor, once per
//!   generation; they are thinned to the screen ([`thin_lines`]) at most
//!   20 000 segments, in the colours of the threads, and tessellated into one
//!   mesh only when the view or the generation changes.
//! - The view fits the design and the cells to the stage and eases with
//!   egui's `animation_time` when the grid changes.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Mesh,
    Pos2, Rect, Response, RichText, Role, Sense, Shape as EguiShape, Stroke, StrokeKind, Ui,
    Vec2 as ScreenVec2, WidgetInfo,
};
use ricuci_doc::machine::Command as MachineCommand;
use ricuci_doc::split::{
    Assignment, Cell, MAX_OVERLAP_MM, ObjectBoxes, Orientation, RectMm, SplitError, SplitLayout,
    SplitOptions, SplitProblem, layout_with, object_boxes,
};
use ricuci_doc::stats::{DesignStats, Rates, sew_time_s};
use ricuci_doc::{Document, FALLBACK_PALETTE, MachineOutput, ObjectId, StitchCache, Vec2};
use ricuci_formats::hoops::{BRANDS, catalog};

use crate::app::RicuciApp;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::pages::lettering::{PreviewMap, stroke_lines, thin_lines};
use crate::pages::{Page, page_header};
use crate::panels::widgets;
use crate::theme::{self, Palette};

const LEFT_WIDTH: f32 = 320.0;
const RIGHT_WIDTH: f32 = 340.0;
/// Overlap under which the marks do not fit the band, mm (ADR 0022, point 5).
const MIN_MARKS_OVERLAP_MM: f64 = 2.2;
/// Most segments of the preview of the design on the stage.
const MAX_PREVIEW_SEGMENTS: usize = 20_000;
const OVERLAP_STEP_MM: f64 = 0.5;
/// Colours of the parts in the preview and in the hooping order.
const PART_COLORS: [Color32; 6] = [
    Color32::from_rgb(0xE5, 0x48, 0x2D),
    Color32::from_rgb(0x2F, 0x55, 0xD4),
    Color32::from_rgb(0x1F, 0x8A, 0x5B),
    Color32::from_rgb(0xB7, 0x79, 0x1F),
    Color32::from_rgb(0x8E, 0x44, 0xAD),
    Color32::from_rgb(0x0E, 0x7C, 0x86),
];

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_multi_hoop_state")
}

/// A hoop the left column offers.
#[derive(Clone, Debug)]
struct HoopEntry {
    title: String,
    width_mm: f64,
    height_mm: f64,
}

fn size_title(width_mm: f64, height_mm: f64) -> String {
    tr_args(
        "multi_hoop.size_title",
        &[
            ("width", &format::length(width_mm)),
            ("height", &format::length(height_mm)),
        ],
    )
}

fn hoop_title(name: &str, width_mm: f64, height_mm: f64) -> String {
    let name = name.trim();
    if name.is_empty() {
        size_title(width_mm, height_mm)
    } else {
        name.to_owned()
    }
}

fn size_key(width_mm: f64, height_mm: f64) -> (i64, i64) {
    let a = (width_mm * 10.0).round() as i64;
    let b = (height_mm * 10.0).round() as i64;
    (a.min(b), a.max(b))
}

fn same_hoop(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

/// The hoops the page offers: the current machine's own hoops, or the
/// document hoop plus one hoop per size from the catalogue of every brand,
/// from the smallest.
fn hoop_entries(app: &RicuciApp) -> Vec<HoopEntry> {
    let mut out = Vec::new();
    if let Some(machine) = app.machines.current() {
        for hoop in &machine.hoops {
            out.push(HoopEntry {
                title: hoop_title(&hoop.name, hoop.width_mm, hoop.height_mm),
                width_mm: hoop.width_mm,
                height_mm: hoop.height_mm,
            });
        }
        return out;
    }
    let doc = app.editor().document();
    let (doc_w, doc_h) = (doc.hoop.width_mm, doc.hoop.height_mm);
    let mut seen = BTreeSet::new();
    seen.insert(size_key(doc_w, doc_h));
    out.push(HoopEntry {
        title: hoop_title(doc.hoop.name.as_deref().unwrap_or(""), doc_w, doc_h),
        width_mm: doc_w,
        height_mm: doc_h,
    });
    let mut from_catalog: Vec<(HoopEntry, (i64, i64))> = Vec::new();
    for brand in BRANDS {
        for preset in catalog(brand) {
            let width_mm = f64::from(preset.width) / 10.0;
            let height_mm = f64::from(preset.height) / 10.0;
            from_catalog.push((
                HoopEntry {
                    title: size_title(width_mm, height_mm),
                    width_mm,
                    height_mm,
                },
                size_key(width_mm, height_mm),
            ));
        }
    }
    from_catalog.sort_by(|(a, _), (b, _)| {
        let area = |h: &HoopEntry| h.width_mm * h.height_mm;
        let short = |h: &HoopEntry| h.width_mm.min(h.height_mm);
        let long = |h: &HoopEntry| h.width_mm.max(h.height_mm);
        area(a)
            .total_cmp(&area(b))
            .then(short(a).total_cmp(&short(b)))
            .then(long(a).total_cmp(&long(b)))
    });
    for (entry, key) in from_catalog {
        if seen.insert(key) {
            out.push(entry);
        }
    }
    out
}

/// A colour block of the preview: all its runs in the thread's colour.
#[derive(Clone, Debug)]
struct ThreadLines {
    rgb: u32,
    lines: Vec<Vec<Vec2>>,
}

/// What the page knows of one object of the machine output.
#[derive(Clone, Copy, Debug)]
struct ObjectInfo {
    stitches: usize,
    bounds: Option<RectMm>,
}

/// The preview lines and the object boxes of one generation of the document.
#[derive(Clone, Debug)]
struct DesignData {
    generation: u64,
    blocks: Vec<ThreadLines>,
    objects: HashMap<ObjectId, ObjectInfo>,
    bounds: Option<RectMm>,
}

impl DesignData {
    fn build(output: &MachineOutput, generation: u64) -> Self {
        let design = &output.design;
        let mut objects = HashMap::new();
        for span in &output.spans {
            let mut stitches = 0usize;
            let mut bounds: Option<RectMm> = None;
            if let Some(records) = design.records.get(span.records.clone()) {
                for record in records {
                    if record.command == MachineCommand::Stitch {
                        stitches += 1;
                    }
                    if record.command == MachineCommand::End {
                        continue;
                    }
                    let x = record.x / 10.0;
                    let y = -record.y / 10.0;
                    bounds = Some(match bounds {
                        None => RectMm {
                            min: Vec2::new(x, y),
                            max: Vec2::new(x, y),
                        },
                        Some(rect) => RectMm {
                            min: Vec2::new(rect.min.x.min(x), rect.min.y.min(y)),
                            max: Vec2::new(rect.max.x.max(x), rect.max.y.max(y)),
                        },
                    });
                }
            }
            objects.insert(span.id, ObjectInfo { stitches, bounds });
        }

        let mut blocks: Vec<ThreadLines> = Vec::new();
        let mut block = 0usize;
        let mut previous_stitch = false;
        for record in &design.records {
            match record.command {
                MachineCommand::ColorChange => {
                    block = block.saturating_add(1);
                    previous_stitch = false;
                }
                MachineCommand::Stitch => {
                    let point = Vec2::new(record.x / 10.0, -record.y / 10.0);
                    if blocks.len() <= block {
                        blocks.resize_with(block + 1, || ThreadLines {
                            rgb: FALLBACK_PALETTE[block % FALLBACK_PALETTE.len()],
                            lines: Vec::new(),
                        });
                    }
                    if let Some(entry) = blocks.get_mut(block) {
                        if previous_stitch {
                            if let Some(line) = entry.lines.last_mut() {
                                line.push(point);
                            } else {
                                entry.lines.push(vec![point]);
                            }
                        } else {
                            entry.lines.push(vec![point]);
                        }
                    }
                    previous_stitch = true;
                }
                MachineCommand::Jump
                | MachineCommand::Trim
                | MachineCommand::Stop
                | MachineCommand::End => {
                    previous_stitch = false;
                }
            }
        }
        for (index, entry) in blocks.iter_mut().enumerate() {
            if let Some(thread) = design.threads.get(index) {
                entry.rgb = thread.rgb & 0x00FF_FFFF;
            }
        }
        let bounds = objects
            .values()
            .filter_map(|info| info.bounds)
            .reduce(|a, b| RectMm {
                min: Vec2::new(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
                max: Vec2::new(a.max.x.max(b.max.x), a.max.y.max(b.max.y)),
            });
        Self {
            generation,
            blocks,
            objects,
            bounds,
        }
    }
}

/// Why the division could not be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    TooMany,
    TooLarge,
    Invalid,
}

impl Failure {
    fn of(error: &SplitError) -> Self {
        match error {
            SplitError::TooManyParts => Self::TooMany,
            SplitError::TooLarge => Self::TooLarge,
            SplitError::InvalidOptions(_) | _ => Self::Invalid,
        }
    }

    fn reason(self) -> String {
        match self {
            Self::TooMany => tr("multi_hoop.reason_too_many").to_owned(),
            Self::TooLarge => tr("multi_hoop.reason_too_large").to_owned(),
            Self::Invalid => tr("multi_hoop.reason_invalid").to_owned(),
        }
    }
}

/// One part in hooping order.
#[derive(Clone, Debug)]
struct PartRow {
    cell_index: usize,
    number: usize,
    color: Color32,
    title: String,
    meta: String,
    how: String,
    rect: RectMm,
    stitches: usize,
}

/// The division of the current layout, with the estimates of every part.
#[derive(Clone, Debug)]
struct DivisionData {
    layout: SplitLayout,
    parts: Vec<PartRow>,
    total_points: usize,
    /// Names of the objects that fit no hoop and must not be cut.
    blocking: Vec<String>,
}

impl DivisionData {
    fn can_send(&self) -> bool {
        !self.parts.is_empty() && self.blocking.is_empty()
    }
}

/// The outcome of the light layout.
#[derive(Clone, Debug)]
enum Division {
    Empty,
    Failed(Failure),
    Ready(Arc<DivisionData>),
}

impl Division {
    fn message(&self) -> Option<String> {
        match self {
            Self::Empty => Some(tr("multi_hoop.empty_message").to_owned()),
            Self::Failed(failure) => Some(failure.reason()),
            Self::Ready(_) => None,
        }
    }
}

/// Layout, parts and counts of the hoops, recomputed only on a change.
#[derive(Clone, Debug)]
struct Computed {
    generation: u64,
    options: SplitOptions,
    division: Division,
}

/// The parts of every hoop of the list, for one set of options.
#[derive(Clone, Debug)]
struct HoopCounts {
    generation: u64,
    /// The options they are for; the hoop does not matter.
    options: SplitOptions,
    counts: Vec<Option<usize>>,
}

impl HoopCounts {
    fn is_for(&self, generation: u64, options: &SplitOptions, hoops: usize) -> bool {
        self.generation == generation
            && self.counts.len() == hoops
            && self.options
                == SplitOptions {
                    hoop_mm: self.options.hoop_mm,
                    ..options.clone()
                }
    }
}

#[derive(Clone, Copy, Debug)]
struct ViewAnim {
    current: PreviewMap,
    from: PreviewMap,
    target: PreviewMap,
    start: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StitchKey {
    generation: u64,
    map: PreviewMap,
    pixels_per_point: f32,
}

#[derive(Clone, Debug)]
struct DrawnStitches {
    key: StitchKey,
    mesh: Arc<Mesh>,
}

/// Persistent state of the page between frames.
#[derive(Clone, Debug)]
struct State {
    last_frame: u64,
    options: SplitOptions,
    selected: Option<usize>,
    data: Option<Arc<DesignData>>,
    /// The boxes of the generation of `data`.
    boxes: Option<Arc<ObjectBoxes>>,
    computed: Option<Arc<Computed>>,
    hoop_counts: Option<Arc<HoopCounts>>,
    /// The overlap slider is held: the other hoops are counted later.
    dragging: bool,
    view: Option<ViewAnim>,
    stitches: Option<DrawnStitches>,
}

impl State {
    fn fresh(app: &RicuciApp) -> Self {
        let editor = app.editor();
        let doc = editor.document();
        let options = app.split.clone().unwrap_or_else(|| SplitOptions {
            hoop_mm: [doc.hoop.width_mm, doc.hoop.height_mm],
            ..SplitOptions::default()
        });
        Self {
            last_frame: 0,
            options,
            selected: None,
            data: None,
            boxes: None,
            computed: None,
            hoop_counts: None,
            dragging: false,
            view: None,
            stitches: None,
        }
    }

    fn sync(&mut self, app: &RicuciApp, entries: &[HoopEntry]) {
        let generation = app.editor().generation();
        let stale_data = self
            .data
            .as_ref()
            .is_none_or(|data| data.generation != generation);
        if stale_data {
            let data = DesignData::build(app.editor().output(), generation);
            self.data = Some(Arc::new(data));
            let mut cache = StitchCache::with_fonts(app.editor().fonts().clone());
            self.boxes = Some(Arc::new(object_boxes(app.editor().document(), &mut cache)));
            self.view = None;
            self.stitches = None;
        }
        let Some(boxes) = self.boxes.as_ref().map(Arc::clone) else {
            return;
        };
        let stale_layout = self.computed.as_ref().is_none_or(|computed| {
            computed.generation != generation || computed.options != self.options
        });
        if stale_layout {
            let Some(data) = self.data.as_ref().map(Arc::clone) else {
                return;
            };
            let doc = app.editor().document();
            let speed = app
                .machines
                .current()
                .map_or(crate::machines::DEFAULT_SPEED, |machine| {
                    machine.stitches_per_minute
                });
            let division = match layout_with(&boxes, &self.options) {
                Ok(layout) => Division::Ready(Arc::new(build_division_data(
                    layout,
                    &data,
                    doc,
                    speed,
                    &self.options,
                ))),
                Err(SplitError::Empty) => Division::Empty,
                Err(error) => Division::Failed(Failure::of(&error)),
            };
            self.computed = Some(Arc::new(Computed {
                generation,
                options: self.options.clone(),
                division,
            }));
        }
        let counted = self
            .hoop_counts
            .as_ref()
            .is_some_and(|counts| counts.is_for(generation, &self.options, entries.len()));
        if !counted && !self.dragging {
            let counts = entries
                .iter()
                .map(|entry| {
                    let options = SplitOptions {
                        hoop_mm: [entry.width_mm, entry.height_mm],
                        ..self.options.clone()
                    };
                    match layout_with(&boxes, &options) {
                        Ok(layout) => Some(content_cells(&layout).len()),
                        Err(SplitError::Empty) => Some(0),
                        Err(_) => None,
                    }
                })
                .collect();
            self.hoop_counts = Some(Arc::new(HoopCounts {
                generation,
                options: self.options.clone(),
                counts,
            }));
        }
        if let Some(computed) = &self.computed
            && let Division::Ready(division) = &computed.division
        {
            if division.parts.is_empty() {
                self.selected = None;
            } else if !self
                .selected
                .is_some_and(|index| division.parts.iter().any(|part| part.cell_index == index))
            {
                self.selected = Some(division.parts[0].cell_index);
            }
        } else {
            self.selected = None;
        }
    }

    fn computed(&self) -> Option<&Computed> {
        self.computed.as_deref()
    }

    fn division(&self) -> Option<&Division> {
        self.computed().map(|computed| &computed.division)
    }

    /// The parts of the hoop at `index` of the list: those of the preview for
    /// the selected one, the last count for the others.
    fn hoop_parts(&self, index: usize, selected: bool) -> Option<usize> {
        if selected {
            return match self.division()? {
                Division::Ready(data) => Some(data.parts.len()),
                Division::Empty => Some(0),
                Division::Failed(_) => None,
            };
        }
        self.hoop_counts.as_ref()?.counts.get(index).copied()?
    }

    fn part_count(&self) -> usize {
        match self.division() {
            Some(Division::Ready(data)) => data.parts.len(),
            _ => 0,
        }
    }

    fn can_send(&self) -> bool {
        matches!(self.division(), Some(Division::Ready(data)) if data.can_send())
    }

    fn disabled_reason(&self) -> Option<String> {
        match self.division() {
            None => Some(tr("multi_hoop.reason_empty").to_owned()),
            Some(Division::Empty) => Some(tr("multi_hoop.reason_empty").to_owned()),
            Some(Division::Failed(failure)) => Some(failure.reason()),
            Some(Division::Ready(data)) => {
                if !data.blocking.is_empty() {
                    Some(tr("multi_hoop.reason_blocked").to_owned())
                } else if data.parts.is_empty() {
                    Some(tr("multi_hoop.reason_no_parts").to_owned())
                } else {
                    None
                }
            }
        }
    }

    /// The size of the design and whether it fits the selected hoop.
    fn header_fit(&self) -> (Option<RectMm>, bool) {
        match self.division() {
            Some(Division::Ready(data)) => (
                Some(data.layout.bounds),
                data.layout.columns == 1 && data.layout.rows == 1,
            ),
            _ => {
                let bounds = self.data.as_ref().and_then(|data| data.bounds);
                (bounds, false)
            }
        }
    }
}

/// The cells with content, in hooping order, from the light layout.
fn content_cells(layout: &SplitLayout) -> BTreeSet<usize> {
    let mut cells = BTreeSet::new();
    for (_, assignment) in &layout.assignment {
        match assignment {
            Assignment::Whole(cell) => {
                cells.insert(*cell);
            }
            Assignment::Letters(list) | Assignment::Cut(list) => {
                cells.extend(list.iter().copied());
            }
            Assignment::Left => {}
        }
    }
    cells.retain(|index| *index < layout.cells.len());
    cells
}

fn overlap_area(a: RectMm, b: RectMm) -> f64 {
    let width = (a.max.x.min(b.max.x) - a.min.x.max(b.min.x)).max(0.0);
    let height = (a.max.y.min(b.max.y) - a.min.y.max(b.min.y)).max(0.0);
    width * height
}

fn position_text(cell: &Cell, columns: usize, rows: usize) -> String {
    if columns == 1 && rows == 1 {
        return tr("multi_hoop.pos_whole").to_owned();
    }
    let mut parts: Vec<&'static str> = Vec::new();
    if rows > 1 {
        if cell.row == 0 {
            parts.push(tr("multi_hoop.pos_top"));
        } else if cell.row + 1 == rows {
            parts.push(tr("multi_hoop.pos_bottom"));
        } else {
            parts.push(tr("multi_hoop.pos_middle_row"));
        }
    }
    if columns > 1 {
        if cell.column == 0 {
            parts.push(tr("multi_hoop.pos_left"));
        } else if cell.column + 1 == columns {
            parts.push(tr("multi_hoop.pos_right"));
        } else {
            parts.push(tr("multi_hoop.pos_middle_col"));
        }
    }
    parts.join(" ")
}

fn move_phrase(dx: f64, dy: f64) -> String {
    let mut clauses: Vec<String> = Vec::new();
    if dx.abs() > 1e-6 {
        let dir = if dx > 0.0 {
            tr("multi_hoop.dir_right")
        } else {
            tr("multi_hoop.dir_left")
        };
        clauses.push(tr_args(
            "multi_hoop.move_one",
            &[("n", &format::length(dx.abs())), ("dir", dir)],
        ));
    }
    if dy.abs() > 1e-6 {
        let dir = if dy > 0.0 {
            tr("multi_hoop.dir_up")
        } else {
            tr("multi_hoop.dir_down")
        };
        clauses.push(tr_args(
            "multi_hoop.move_one",
            &[("n", &format::length(dy.abs())), ("dir", dir)],
        ));
    }
    match (clauses.first(), clauses.get(1)) {
        (Some(first), Some(second)) => tr_args(
            "multi_hoop.move_and",
            &[("first", first), ("second", second)],
        ),
        (Some(only), None) => only.clone(),
        _ => String::new(),
    }
}

fn estimated_minutes(stitches: usize, speed: f64) -> usize {
    if stitches == 0 {
        return 0;
    }
    let stats = DesignStats {
        stitches,
        ..DesignStats::default()
    };
    let rates = Rates {
        stitches_per_minute: speed,
        ..Rates::default()
    };
    let minutes = (sew_time_s(&stats, &rates) / 60.0).round();
    if minutes.is_finite() && minutes >= 1.0 {
        minutes as usize
    } else {
        1
    }
}

fn build_division_data(
    layout: SplitLayout,
    data: &DesignData,
    doc: &Document,
    speed: f64,
    options: &SplitOptions,
) -> DivisionData {
    let content = content_cells(&layout);
    let part_cells: Vec<&Cell> = layout
        .cells
        .iter()
        .filter(|cell| content.contains(&cell.index))
        .collect();
    let part_number: HashMap<usize, usize> = part_cells
        .iter()
        .enumerate()
        .map(|(index, cell)| (cell.index, index + 1))
        .collect();

    let mut estimates: HashMap<usize, f64> = content.iter().map(|&cell| (cell, 0.0)).collect();
    for (id, assignment) in &layout.assignment {
        let stitches = data.objects.get(id).map_or(0, |info| info.stitches) as f64;
        let bounds = data.objects.get(id).and_then(|info| info.bounds);
        match assignment {
            Assignment::Whole(cell) => {
                if let Some(total) = estimates.get_mut(cell) {
                    *total += stitches;
                }
            }
            Assignment::Letters(cells) | Assignment::Cut(cells) => {
                let mut weights: Vec<(usize, f64)> = Vec::new();
                for &cell_index in cells {
                    let Some(cell) = layout.cells.get(cell_index) else {
                        continue;
                    };
                    let weight = bounds.map_or(0.0, |rect| overlap_area(rect, cell.rect));
                    weights.push((cell_index, weight));
                }
                let sum: f64 = weights.iter().map(|(_, weight)| *weight).sum();
                if sum > 0.0 {
                    for (cell_index, weight) in weights {
                        if let Some(total) = estimates.get_mut(&cell_index) {
                            *total += stitches * weight / sum;
                        }
                    }
                } else if !cells.is_empty() {
                    let share = stitches / cells.len() as f64;
                    for &cell_index in cells {
                        if let Some(total) = estimates.get_mut(&cell_index) {
                            *total += share;
                        }
                    }
                }
            }
            Assignment::Left => {}
        }
    }

    let marks_sewn = options.marks && !layout.marks.is_empty();
    let mut parts: Vec<PartRow> = Vec::with_capacity(part_cells.len());
    for (index, cell) in part_cells.iter().enumerate() {
        let number = index + 1;
        let stitches = estimates
            .get(&cell.index)
            .copied()
            .unwrap_or(0.0)
            .max(0.0)
            .round() as usize;
        let minutes = estimated_minutes(stitches, speed);
        let position = position_text(cell, layout.columns, layout.rows);
        let title = tr_args(
            "multi_hoop.part_title",
            &[("n", &number.to_string()), ("position", &position)],
        );
        let meta = tr_args(
            "multi_hoop.part_meta",
            &[
                ("width", &format::length(cell.rect.width())),
                ("height", &format::length(cell.rect.height())),
                ("points", &format::count(stitches)),
                ("minutes", &minutes.to_string()),
            ],
        );
        let how = if number == 1 {
            let first = match (options.basting, options.marks) {
                (true, true) => tr("multi_hoop.how_first_basting_marks"),
                (true, false) => tr("multi_hoop.how_first_basting"),
                (false, true) => tr("multi_hoop.how_first_marks"),
                (false, false) => tr("multi_hoop.how_first_plain"),
            };
            with_turn_note(first, layout.turned)
        } else {
            let previous = part_cells[index - 1];
            let dx = cell.hoop_center.x - previous.hoop_center.x;
            let dy = cell.hoop_center.y - previous.hoop_center.y;
            let moves = move_phrase(dx, dy);
            let align = if marks_sewn {
                layout
                    .marks
                    .iter()
                    .filter_map(|mark| {
                        if !mark.parts.contains(&cell.index) {
                            return None;
                        }
                        let other = if mark.parts[0] == cell.index {
                            mark.parts[1]
                        } else {
                            mark.parts[0]
                        };
                        let other_part = *part_number.get(&other)?;
                        (other_part < number).then_some((mark.label, other_part))
                    })
                    .max_by_key(|(_, other_part)| *other_part)
            } else {
                None
            };
            if let Some((label, other_part)) = align {
                tr_args(
                    "multi_hoop.how_move_mark",
                    &[
                        ("moves", &moves),
                        ("mark", &label.to_string()),
                        ("part", &other_part.to_string()),
                    ],
                )
            } else {
                tr_args(
                    "multi_hoop.how_move_plain",
                    &[("moves", &moves), ("part", &number.to_string())],
                )
            }
        };
        parts.push(PartRow {
            cell_index: cell.index,
            number,
            color: PART_COLORS[index % PART_COLORS.len()],
            title,
            meta,
            how,
            rect: cell.rect,
            stitches,
        });
    }

    let blocking = layout
        .problems
        .iter()
        .filter_map(|problem| match problem {
            SplitProblem::TooLarge(id) => doc.object(*id).map(|object| object.name.clone()),
            SplitProblem::NotStitched(_) => None,
        })
        .collect();
    let total_points = parts.iter().map(|part| part.stitches).sum();
    DivisionData {
        layout,
        parts,
        total_points,
        blocking,
    }
}

/// Paints the page.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    app.editor_mut().refresh();
    app.machines.ensure_loaded();
    let id = state_id();
    let mut state = match ctx.data(|data| data.get_temp::<State>(id)) {
        Some(state) => state,
        None => State::fresh(app),
    };
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        state = State::fresh(app);
    }
    state.last_frame = frame;
    let entries = hoop_entries(app);
    state.sync(app, &entries);

    let mut action: Option<PageAction> = None;
    let leave = page_header(
        ui,
        app,
        palette,
        "multi_hoop_header",
        tr("page.multi_hoop"),
        |ui| header_contents(ui, &state, palette, &mut action),
    );

    egui::Panel::left("multi_hoop_left")
        .exact_size(LEFT_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(20, 16)),
        )
        .show(ui, |ui| {
            ui.set_width((LEFT_WIDTH - 40.0).max(40.0));
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| left_contents(ui, &mut state, palette, &entries));
        });
    state.sync(app, &entries);

    egui::Panel::right("multi_hoop_right")
        .exact_size(RIGHT_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(20, 16)),
        )
        .show(ui, |ui| {
            ui.set_width((RIGHT_WIDTH - 40.0).max(40.0));
            right_contents(ui, &mut state, palette, &mut action);
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.stage))
        .show(ui, |ui| {
            center_contents(ui, app, &mut state, palette, &entries, &mut action);
        });

    if leave || action == Some(PageAction::Back) {
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }
    match action {
        Some(PageAction::WorkSheet) => {
            app.split = Some(state.options.clone());
            ctx.data_mut(|data| data.remove::<State>(id));
            app.page = Page::Production;
        }
        Some(PageAction::Send) => {
            app.split = Some(state.options.clone());
            ctx.data_mut(|data| data.remove::<State>(id));
            app.page = Page::Send;
        }
        Some(PageAction::Back) | None => {
            ctx.data_mut(|data| data.insert_temp(id, state));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageAction {
    WorkSheet,
    Send,
    Back,
}

fn primary_button(palette: &Palette, text: &str, width: f32) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text.to_owned())
            .font(fonts::sans_medium(13.0))
            .color(palette.panel),
    )
    .fill(palette.ink)
    .min_size(ScreenVec2::new(width, theme::BUTTON_HEIGHT))
    .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
}

fn send_label(part_count: usize) -> String {
    if part_count == 1 {
        tr("multi_hoop.send_one").to_owned()
    } else {
        tr_args("multi_hoop.send_many", &[("n", &format::count(part_count))])
    }
}

fn footer_send_label(part_count: usize) -> String {
    if part_count == 1 {
        tr("multi_hoop.footer_send_one").to_owned()
    } else {
        tr_args(
            "multi_hoop.footer_send_many",
            &[("n", &format::count(part_count))],
        )
    }
}

fn header_contents(ui: &mut Ui, state: &State, palette: &Palette, action: &mut Option<PageAction>) {
    let part_count = state.part_count();
    let can_send = state.can_send();
    let reason = state.disabled_reason();
    let send_text = send_label(part_count);
    let sheet_text = tr("multi_hoop.work_sheet");
    let (bounds, fits) = state.header_fit();
    let badge = match bounds {
        Some(bounds) => {
            let fit = if fits {
                tr("multi_hoop.header_fits")
            } else {
                tr("multi_hoop.header_larger")
            };
            let text = tr_args(
                "multi_hoop.header_size",
                &[
                    ("width", &format::length(bounds.width())),
                    ("height", &format::length(bounds.height())),
                    ("fit", fit),
                ],
            );
            Some((text, !fits))
        }
        None => Some((tr("multi_hoop.header_empty").to_owned(), false)),
    };
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let send = ui
            .add_enabled(can_send, primary_button(palette, &send_text, 0.0))
            .accessible_name(send_text.as_str());
        let send = match &reason {
            Some(reason) => send.on_disabled_hover_text(reason),
            None => send,
        };
        if send.clicked() {
            *action = Some(PageAction::Send);
        }
        let sheet = ui
            .add_enabled(can_send, theme::button(sheet_text))
            .accessible_name(sheet_text);
        let sheet = match &reason {
            Some(reason) => sheet.on_disabled_hover_text(reason),
            None => sheet,
        };
        if sheet.clicked() {
            *action = Some(PageAction::WorkSheet);
        }
        if let Some((text, warn)) = badge {
            Frame::NONE
                .fill(palette.bg2)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .font(FontId::new(11.5, FontFamily::Proportional))
                                .color(if warn { palette.warn } else { palette.ink2 }),
                        )
                        .selectable(false),
                    );
                });
        }
    });
}

fn section_label(ui: &mut Ui, palette: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(fonts::sans_medium(10.5))
                .color(palette.ink2),
        )
        .selectable(false),
    );
}

fn paint_label_row(ui: &mut Ui, palette: &Palette, left: &str, right: &str) {
    let width = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(ScreenVec2::new(width, 18.0), Sense::hover());
    let painter = ui.painter();
    painter.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        left,
        FontId::new(12.0, FontFamily::Proportional),
        palette.ink2,
    );
    painter.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        right,
        FontId::new(12.0, FontFamily::Monospace),
        palette.ink2,
    );
}

fn left_contents(ui: &mut Ui, state: &mut State, palette: &Palette, entries: &[HoopEntry]) {
    ui.spacing_mut().item_spacing = ScreenVec2::new(8.0, 8.0);

    section_label(ui, palette, tr("multi_hoop.section_hoop"));
    for (index, entry) in entries.iter().enumerate() {
        let selected = same_hoop(state.options.hoop_mm, [entry.width_mm, entry.height_mm]);
        let parts_label = match state.hoop_parts(index, selected) {
            Some(1) => tr("multi_hoop.hoop_parts_one").to_owned(),
            Some(n) => tr_args("multi_hoop.hoop_parts_many", &[("n", &format::count(n))]),
            None => tr("multi_hoop.hoop_parts_unknown").to_owned(),
        };
        let response = hoop_row(ui, palette, entry, &parts_label, selected);
        if response.clicked() && !selected {
            state.options.hoop_mm = [entry.width_mm, entry.height_mm];
            state.selected = None;
        }
    }

    ui.add_space(6.0);
    section_label(ui, palette, tr("multi_hoop.section_orientation"));
    let gap = 4.0;
    let seg_w = ((ui.available_width() - 2.0 * gap) / 3.0).max(40.0);
    let choices = [
        (Orientation::Auto, tr("multi_hoop.orient_auto")),
        (Orientation::Horizontal, tr("multi_hoop.orient_horizontal")),
        (Orientation::Vertical, tr("multi_hoop.orient_vertical")),
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (value, label) in choices {
            let selected = state.options.orientation == value;
            let response = ui
                .add_sized([seg_w, 30.0], theme::small_button(label).selected(selected))
                .accessible_name(label);
            if response.clicked() && !selected {
                state.options.orientation = value;
                state.selected = None;
            }
        }
    });

    ui.add_space(6.0);
    let overlap_label = tr("multi_hoop.section_overlap");
    let overlap_text = tr_args(
        "multi_hoop.overlap_value",
        &[("value", &format::number(state.options.overlap_mm, 1))],
    );
    paint_label_row(ui, palette, overlap_label, &overlap_text);
    let slider = ui
        .add(
            egui::Slider::new(&mut state.options.overlap_mm, 0.0..=MAX_OVERLAP_MM)
                .step_by(OVERLAP_STEP_MM)
                .show_value(false),
        )
        .accessible_name(overlap_label);
    state.dragging = slider.dragged();
    if slider.changed() {
        let snapped = (state.options.overlap_mm / OVERLAP_STEP_MM).round() * OVERLAP_STEP_MM;
        state.options.overlap_mm = snapped.clamp(0.0, MAX_OVERLAP_MM);
    }
    if state.options.overlap_mm < MIN_MARKS_OVERLAP_MM - 1e-9 {
        widgets::muted_text(ui, palette, tr("multi_hoop.overlap_marks_warning"));
    }
    widgets::muted_text(ui, palette, tr("multi_hoop.overlap_hint"));

    ui.add_space(6.0);
    section_label(ui, palette, tr("multi_hoop.section_options"));
    let options = [
        (
            tr("multi_hoop.opt_smart"),
            tr("multi_hoop.opt_smart_hint"),
            &mut state.options.smart as &mut bool,
        ),
        (
            tr("multi_hoop.opt_marks"),
            tr("multi_hoop.opt_marks_hint"),
            &mut state.options.marks,
        ),
        (
            tr("multi_hoop.opt_basting"),
            tr("multi_hoop.opt_basting_hint"),
            &mut state.options.basting,
        ),
    ];
    for (label, hint, value) in options {
        if widgets::switch_row(ui, palette, label, *value, true).clicked() {
            *value = !*value;
        }
        widgets::muted_text(ui, palette, hint);
        ui.add_space(2.0);
    }
}

fn hoop_row(
    ui: &mut Ui,
    palette: &Palette,
    entry: &HoopEntry,
    parts: &str,
    selected: bool,
) -> Response {
    let width = ui.available_width().max(40.0);
    let (rect, response) = ui.allocate_exact_size(ScreenVec2::new(width, 54.0), Sense::click());
    let radius = CornerRadius::same(10);
    let (bg, border) = if selected {
        (palette.sel, Stroke::new(1.5, palette.acc))
    } else if response.hovered() {
        (palette.bg2, Stroke::new(1.0, palette.ink3))
    } else {
        (palette.panel_solid, Stroke::new(1.0, palette.line2))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, bg);
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    let size_text = tr_args(
        "multi_hoop.hoop_size",
        &[
            ("width", &format::length(entry.width_mm)),
            ("height", &format::length(entry.height_mm)),
        ],
    );
    let color = if selected { palette.acc } else { palette.ink2 };
    let max_side = 22.0_f32;
    let ratio = (entry.width_mm / entry.height_mm.max(0.1)) as f32;
    let (rw, rh) = if ratio >= 1.0 {
        (max_side, max_side / ratio)
    } else {
        (max_side * ratio, max_side)
    };
    let icon_center = Pos2::new(rect.left() + 22.0, rect.center().y);
    painter.rect_stroke(
        Rect::from_center_size(icon_center, ScreenVec2::new(rw, rh)),
        CornerRadius::same(3),
        Stroke::new(1.4, color),
        StrokeKind::Inside,
    );
    let text_left = rect.left() + 44.0;
    painter.text(
        Pos2::new(text_left, rect.top() + 19.0),
        Align2::LEFT_CENTER,
        &entry.title,
        fonts::sans_medium(13.0),
        palette.ink,
    );
    painter.text(
        Pos2::new(text_left, rect.top() + 37.0),
        Align2::LEFT_CENTER,
        &size_text,
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    painter.text(
        Pos2::new(rect.right() - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        parts,
        FontId::new(11.5, FontFamily::Monospace),
        palette.ink2,
    );
    let label = tr_args(
        "multi_hoop.hoop_row",
        &[
            ("name", &entry.title),
            ("size", &size_text),
            ("parts", parts),
        ],
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label.as_str()));
    response.accessible_name(label)
}

fn right_contents(
    ui: &mut Ui,
    state: &mut State,
    palette: &Palette,
    action: &mut Option<PageAction>,
) {
    let division = match state.division() {
        Some(Division::Ready(data)) => Some(Arc::clone(data)),
        _ => None,
    };
    let part_count = division.as_ref().map_or(0, |data| data.parts.len());
    let total_points = division.as_ref().map_or(0, |data| data.total_points);
    let reason = state.disabled_reason();
    let can_send = state.can_send();
    let options = state.options.clone();

    egui::Panel::bottom("multi_hoop_order_footer")
        .frame(Frame::NONE)
        .show(ui, |ui| {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            if let Some(reason) = &reason {
                ui.add(
                    egui::Label::new(
                        RichText::new(reason)
                            .font(FontId::new(12.0, FontFamily::Proportional))
                            .color(palette.err),
                    )
                    .wrap(),
                );
                if let Some(data) = &division {
                    for name in &data.blocking {
                        let text = tr_args("multi_hoop.problem_too_large", &[("name", name)]);
                        ui.add(
                            egui::Label::new(
                                RichText::new(text)
                                    .font(FontId::new(12.0, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .wrap(),
                        );
                    }
                }
                ui.add_space(4.0);
            }
            let note = if options.marks {
                tr("multi_hoop.footer_note")
            } else {
                tr("multi_hoop.footer_note_plain")
            };
            widgets::muted_text(ui, palette, note);
            ui.add_space(6.0);
            let label = footer_send_label(part_count);
            let width = ui.available_width().max(40.0);
            let button = ui.add_enabled(can_send, primary_button(palette, &label, width));
            let button = button.accessible_name(label.as_str());
            let button = match &reason {
                Some(reason) => button.on_disabled_hover_text(reason),
                None => button,
            };
            if button.clicked() {
                *action = Some(PageAction::Send);
            }
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                section_label(ui, palette, tr("multi_hoop.order_title"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = tr_args(
                        "multi_hoop.total_points",
                        &[("points", &format::count(total_points))],
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .font(FontId::new(11.0, FontFamily::Monospace))
                                .color(palette.ink2),
                        )
                        .selectable(false),
                    );
                });
            });
            ui.add_space(6.0);
            let mut clicked: Option<usize> = None;
            let selected = state.selected;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let Some(data) = &division else {
                        return;
                    };
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for part in &data.parts {
                        let is_selected = selected == Some(part.cell_index);
                        let response = part_row(ui, palette, part, is_selected);
                        if response.clicked() {
                            clicked = Some(part.cell_index);
                        }
                    }
                });
            if let Some(cell_index) = clicked {
                state.selected = Some(cell_index);
            }
        });
}

fn part_row(ui: &mut Ui, palette: &Palette, part: &PartRow, selected: bool) -> Response {
    let width = ui.available_width().max(40.0);
    let left_pad = 46.0_f32;
    let right_pad = 12.0_f32;
    let wrap_width = (width - left_pad - right_pad).max(30.0);
    let probe = ui.painter().clone();
    let title_galley =
        probe.layout_no_wrap(part.title.clone(), fonts::sans_medium(13.0), palette.ink);
    let meta_galley = probe.layout_no_wrap(
        part.meta.clone(),
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    let how_galley = probe.layout(
        part.how.clone(),
        FontId::new(12.0, FontFamily::Proportional),
        palette.ink2,
        wrap_width,
    );
    let height = 12.0
        + title_galley.size().y
        + 3.0
        + meta_galley.size().y
        + 4.0
        + how_galley.size().y
        + 12.0;
    let (rect, response) = ui.allocate_exact_size(ScreenVec2::new(width, height), Sense::click());
    let radius = CornerRadius::same(10);
    if selected {
        ui.painter().rect_filled(rect, radius, palette.sel);
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.2, palette.acc),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, radius, palette.bg2);
    } else {
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, palette.line),
            StrokeKind::Inside,
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    let painter = ui.painter();
    let badge_center = Pos2::new(rect.left() + 24.0, rect.top() + 22.0);
    painter.circle_filled(badge_center, 11.0, part.color);
    painter.text(
        badge_center,
        Align2::CENTER_CENTER,
        part.number.to_string(),
        fonts::mono_medium(10.5),
        Color32::WHITE,
    );
    let text_left = rect.left() + left_pad;
    let title_top = rect.top() + 12.0;
    let title_h = title_galley.size().y;
    painter.galley(Pos2::new(text_left, title_top), title_galley, palette.ink);
    let meta_top = title_top + title_h + 3.0;
    let meta_h = meta_galley.size().y;
    painter.galley(Pos2::new(text_left, meta_top), meta_galley, palette.ink2);
    let how_top = meta_top + meta_h + 4.0;
    painter.galley(Pos2::new(text_left, how_top), how_galley, palette.ink2);
    let name = tr_args(
        "multi_hoop.part_row_name",
        &[
            ("title", &part.title),
            ("meta", &part.meta),
            ("how", &part.how),
        ],
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name.as_str()));
    response.accessible_name(name)
}

fn target_map(view_rect: Rect, bounds: RectMm) -> PreviewMap {
    let width = bounds.width().max(1.0) as f32;
    let height = bounds.height().max(1.0) as f32;
    let inner = view_rect.shrink2(ScreenVec2::new(
        view_rect.width() * 0.06,
        view_rect.height() * 0.06,
    ));
    let scale = (inner.width() / (width * 1.06))
        .min(inner.height() / (height * 1.06))
        .max(0.05);
    PreviewMap {
        center: view_rect.center(),
        mid: bounds.center(),
        scale,
    }
}

fn lerp_map(a: PreviewMap, b: PreviewMap, t: f64) -> PreviewMap {
    let t32 = t as f32;
    PreviewMap {
        center: Pos2::new(
            a.center.x + (b.center.x - a.center.x) * t32,
            a.center.y + (b.center.y - a.center.y) * t32,
        ),
        mid: Vec2::new(
            a.mid.x + (b.mid.x - a.mid.x) * t,
            a.mid.y + (b.mid.y - a.mid.y) * t,
        ),
        scale: a.scale + (b.scale - a.scale) * t32,
    }
}

fn stitched_mesh(
    ctx: &egui::Context,
    state: &mut State,
    key: StitchKey,
    data: &DesignData,
) -> Arc<Mesh> {
    if let Some(drawn) = &state.stitches
        && drawn.key == key
    {
        return Arc::clone(&drawn.mesh);
    }
    let mut mesh = Mesh::default();
    let take = data.blocks.len().min(MAX_PREVIEW_SEGMENTS);
    if let Some(per_block) = MAX_PREVIEW_SEGMENTS.checked_div(take) {
        let per_block = per_block.max(1);
        for block in data.blocks.iter().take(take) {
            let lines = thin_lines(
                block.lines.iter().map(Vec::as_slice),
                key.map,
                key.pixels_per_point,
                per_block,
            );
            let color = widgets::color_of(block.rgb);
            stroke_lines(ctx, &lines, None, Stroke::new(1.0, color), &mut mesh);
        }
    }
    let mesh = Arc::new(mesh);
    state.stitches = Some(DrawnStitches {
        key,
        mesh: Arc::clone(&mesh),
    });
    mesh
}

fn screen_to_rect(map: PreviewMap, rect: RectMm) -> Rect {
    let a = map.to_screen(Vec2::new(rect.min.x, rect.max.y));
    let b = map.to_screen(Vec2::new(rect.max.x, rect.min.y));
    Rect::from_two_pos(a, b)
}

fn center_contents(
    ui: &mut Ui,
    app: &RicuciApp,
    state: &mut State,
    palette: &Palette,
    entries: &[HoopEntry],
    action: &mut Option<PageAction>,
) {
    let rect = ui.available_rect_before_wrap();
    let stage = Rect::from_min_max(
        Pos2::new(rect.left() + 20.0, rect.top() + 16.0),
        Pos2::new(rect.right() - 20.0, rect.bottom() - 58.0),
    );
    let view_rect = stage.shrink(24.0);
    let painter = ui.painter().with_clip_rect(stage);
    painter.rect_filled(stage, CornerRadius::same(14), palette.panel_solid);
    painter.rect_stroke(
        stage,
        CornerRadius::same(14),
        Stroke::new(1.0, palette.line2),
        StrokeKind::Inside,
    );

    let division = state.division().cloned();
    let data = state.data.as_ref().map(Arc::clone);
    let grid_bounds = match &division {
        Some(Division::Ready(parts)) => {
            let mut bounds = parts.layout.bounds;
            for part in &parts.parts {
                bounds = RectMm {
                    min: Vec2::new(
                        bounds.min.x.min(part.rect.min.x),
                        bounds.min.y.min(part.rect.min.y),
                    ),
                    max: Vec2::new(
                        bounds.max.x.max(part.rect.max.x),
                        bounds.max.y.max(part.rect.max.y),
                    ),
                };
            }
            Some(bounds)
        }
        _ => data.as_ref().and_then(|data| data.bounds),
    };

    let mut map = None;
    if let Some(bounds) = grid_bounds {
        let anim_s = ui.style().animation_time;
        let now = ui.input(|input| input.time);
        let target = target_map(view_rect, bounds);
        let view = match state.view {
            Some(mut view) => {
                if view.target != target {
                    view.from = view.current;
                    view.target = target;
                    view.start = now;
                }
                let t = if anim_s > 0.0 {
                    ((now - view.start) / f64::from(anim_s)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let eased = t * t * (3.0 - 2.0 * t);
                view.current = if t >= 1.0 {
                    view.target
                } else {
                    lerp_map(view.from, view.target, eased)
                };
                state.view = Some(view);
                if t < 1.0 {
                    ui.ctx().request_repaint();
                }
                view.current
            }
            None => {
                state.view = Some(ViewAnim {
                    current: target,
                    from: target,
                    target,
                    start: now,
                });
                target
            }
        };
        map = Some(view);
    }

    let Some(map_now) = map else {
        if let Some(message) = division.as_ref().and_then(Division::message) {
            ui.painter().text(
                stage.center(),
                Align2::CENTER_CENTER,
                message,
                FontId::new(14.0, FontFamily::Proportional),
                palette.ink2,
            );
        }
        return;
    };

    if let Some(data) = &data
        && !data.blocks.is_empty()
    {
        let key = StitchKey {
            generation: data.generation,
            map: map_now,
            pixels_per_point: ui.painter().pixels_per_point(),
        };
        let mesh = stitched_mesh(ui.ctx(), state, key, data);
        painter.add(EguiShape::Mesh(mesh));
    }

    if let Some(Division::Ready(parts)) = &division {
        let selected = state.selected;
        // The badges keep clear of the alignment marks drawn on top.
        let mark_centers: Vec<Pos2> = parts
            .layout
            .marks
            .iter()
            .map(|mark| map_now.to_screen(mark.center))
            .collect();
        for part in &parts.parts {
            let cell_rect = screen_to_rect(map_now, part.rect);
            let clipped = cell_rect.intersect(view_rect.expand(1.0));
            let is_selected = selected == Some(part.cell_index);
            let fill = Color32::from_rgba_unmultiplied(
                part.color.r(),
                part.color.g(),
                part.color.b(),
                if is_selected { 64 } else { 26 },
            );
            painter.rect_filled(cell_rect, CornerRadius::same(4), fill);
            if is_selected {
                painter.rect_stroke(
                    cell_rect,
                    CornerRadius::same(4),
                    Stroke::new(1.8, part.color),
                    StrokeKind::Inside,
                );
            } else {
                let corners = [
                    cell_rect.left_top(),
                    cell_rect.right_top(),
                    cell_rect.right_bottom(),
                    cell_rect.left_bottom(),
                    cell_rect.left_top(),
                ];
                for shape in
                    EguiShape::dashed_line(&corners, Stroke::new(1.1, part.color), 5.0, 3.0)
                {
                    painter.add(shape);
                }
            }
            let badge_radius = (cell_rect.width().min(cell_rect.height()) * 0.08).clamp(8.0, 11.0);
            let badge_center = badge_place(cell_rect, badge_radius, &mark_centers);
            painter.circle_filled(badge_center, badge_radius, part.color);
            painter.text(
                badge_center,
                Align2::CENTER_CENTER,
                part.number.to_string(),
                fonts::mono_medium(10.5),
                Color32::WHITE,
            );
            let response = ui.interact(
                clipped,
                ui.scope_id().with(("multi_hoop_cell", part.cell_index)),
                Sense::click(),
            );
            let name = tr_args("multi_hoop.cell_name", &[("n", &part.number.to_string())]);
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, is_selected, name.as_str())
            });
            let response = response.accessible_name(name);
            if response.has_focus() {
                painter.rect_stroke(
                    cell_rect.expand(1.0),
                    CornerRadius::same(5),
                    Stroke::new(theme::FOCUS_WIDTH, palette.acc),
                    StrokeKind::Outside,
                );
            }
            if response.clicked() {
                state.selected = Some(part.cell_index);
                ui.ctx().request_repaint();
            }
        }
        for cut in &parts.layout.cuts {
            if cut.points.len() < 2 {
                continue;
            }
            let points: Vec<Pos2> = cut.points.iter().map(|&p| map_now.to_screen(p)).collect();
            painter.add(EguiShape::line(points, Stroke::new(1.3, palette.acc)));
        }
        for mark in &parts.layout.marks {
            let center = map_now.to_screen(mark.center);
            painter.circle_filled(center, 5.5, palette.panel_solid);
            painter.circle_stroke(center, 5.5, Stroke::new(1.0, palette.acc));
            painter.line_segment(
                [
                    Pos2::new(center.x - 7.0, center.y),
                    Pos2::new(center.x + 7.0, center.y),
                ],
                Stroke::new(1.4, palette.acc),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y - 7.0),
                    Pos2::new(center.x, center.y + 7.0),
                ],
                Stroke::new(1.4, palette.acc),
            );
            painter.text(
                Pos2::new(center.x + 8.0, center.y - 8.0),
                Align2::LEFT_BOTTOM,
                mark.label.to_string(),
                fonts::mono_medium(10.0),
                palette.acc,
            );
        }
        if let Some(data) = &data {
            for problem in &parts.layout.problems {
                let SplitProblem::TooLarge(id) = problem else {
                    continue;
                };
                let pos = data
                    .objects
                    .get(id)
                    .and_then(|info| info.bounds)
                    .map_or(view_rect.center(), |bounds| {
                        map_now.to_screen(bounds.center())
                    });
                let marker = tr("multi_hoop.problem_marker");
                painter.circle_filled(pos, 12.0, palette.warn);
                painter.text(
                    pos,
                    Align2::CENTER_CENTER,
                    marker,
                    fonts::mono_medium(13.0),
                    Color32::WHITE,
                );
                let name = app
                    .editor()
                    .document()
                    .object(*id)
                    .map_or("", |object| object.name.as_str());
                let text = tr_args("multi_hoop.problem_too_large", &[("name", name)]);
                let galley = painter.layout_no_wrap(
                    text,
                    FontId::new(11.5, FontFamily::Proportional),
                    palette.ink,
                );
                let pill = Rect::from_min_size(
                    Pos2::new(pos.x + 16.0, pos.y - galley.size().y * 0.5 - 4.0),
                    galley.size() + ScreenVec2::new(12.0, 8.0),
                );
                painter.rect_filled(pill, CornerRadius::same(6), palette.panel_solid);
                painter.rect_stroke(
                    pill,
                    CornerRadius::same(6),
                    Stroke::new(1.0, palette.warn),
                    StrokeKind::Inside,
                );
                painter.galley(
                    Pos2::new(pill.left() + 6.0, pill.top() + 4.0),
                    galley,
                    palette.ink,
                );
            }
        }

        if parts.can_send()
            && parts.parts.len() == 1
            && parts.layout.columns == 1
            && parts.layout.rows == 1
        {
            let ctx = ui.ctx().clone();
            egui::Area::new(egui::Id::unique("multi_hoop_fits"))
                .order(egui::Order::Foreground)
                .pivot(Align2::CENTER_TOP)
                .fixed_pos(Pos2::new(stage.center().x, stage.top() + 12.0))
                .show(&ctx, |ui| {
                    Frame::NONE
                        .fill(palette.panel)
                        .stroke(Stroke::new(1.0, palette.line2))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.horizontal_centered(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(tr("multi_hoop.fits_message"))
                                            .font(FontId::new(13.0, FontFamily::Proportional))
                                            .color(palette.ink),
                                    )
                                    .wrap(),
                                );
                                let label = tr("multi_hoop.fits_back");
                                let response = ui
                                    .add(theme::small_button(label))
                                    .accessible_name(tr("multi_hoop.fits_back_name"));
                                if response.clicked() {
                                    *action = Some(PageAction::Back);
                                }
                            });
                        });
                });
        }

        let hoop_name = entries
            .iter()
            .find(|entry| same_hoop(state.options.hoop_mm, [entry.width_mm, entry.height_mm]))
            .map_or_else(
                || size_title(state.options.hoop_mm[0], state.options.hoop_mm[1]),
                |entry| entry.title.clone(),
            );
        let parts_text = if parts.parts.len() == 1 {
            tr("multi_hoop.caption_part_one").to_owned()
        } else {
            tr_args(
                "multi_hoop.caption_part_many",
                &[("n", &format::count(parts.parts.len()))],
            )
        };
        let caption = tr_args(
            "multi_hoop.caption",
            &[
                ("name", &app.document_name().to_uppercase()),
                ("width", &format::length(parts.layout.bounds.width())),
                ("height", &format::length(parts.layout.bounds.height())),
                ("parts", &parts_text),
                ("hoop", &hoop_name.to_uppercase()),
            ],
        );
        ui.painter().text(
            Pos2::new(rect.center().x, rect.bottom() - 28.0),
            Align2::CENTER_CENTER,
            caption,
            FontId::new(11.0, FontFamily::Monospace),
            palette.ink2,
        );
    }
    if let Some(message) = division.as_ref().and_then(Division::message) {
        painter.text(
            stage.center(),
            Align2::CENTER_CENTER,
            message,
            FontId::new(14.0, FontFamily::Proportional),
            palette.ink2,
        );
    }

    let preview_name = tr("multi_hoop.preview_name");
    let response = ui.interact(
        stage,
        ui.scope_id().with("multi_hoop_preview"),
        Sense::hover(),
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, preview_name));
    let _ = response.accessible_name(preview_name.to_owned());
}

/// The instruction of the first part, with how to hoop the fabric when the
/// layout turns the hoop (ADR 0022, amendment of 2026-12-23): the files are
/// turned by 90° clockwise into the hoop as the machine holds it.
pub(crate) fn with_turn_note(first: &str, turned: bool) -> String {
    if turned {
        format!("{first} {}", tr("multi_hoop.turned_note"))
    } else {
        first.to_owned()
    }
}

/// Where the number badge of a part goes: the first corner of the cell (top
/// left, top right, bottom left, bottom right) clear of every alignment mark,
/// or the corner farthest from them.
fn badge_place(cell: Rect, radius: f32, marks: &[Pos2]) -> Pos2 {
    let dx = (cell.width() * 0.12).clamp(12.0, 18.0);
    let dy = (cell.height() * 0.16).clamp(12.0, 18.0);
    let corners = [
        Pos2::new(cell.left() + dx, cell.top() + dy),
        Pos2::new(cell.right() - dx, cell.top() + dy),
        Pos2::new(cell.left() + dx, cell.bottom() - dy),
        Pos2::new(cell.right() - dx, cell.bottom() - dy),
    ];
    // A mark is drawn 7 px each way, with its letter up to about 20 px right
    // and above: keep the badge that far from its centre.
    let clear = radius + 22.0;
    let nearest = |p: Pos2| {
        marks
            .iter()
            .map(|m| m.distance(p))
            .fold(f32::INFINITY, f32::min)
    };
    corners
        .iter()
        .copied()
        .find(|c| nearest(*c) > clear)
        .unwrap_or_else(|| {
            corners
                .iter()
                .copied()
                .max_by(|a, b| nearest(*a).total_cmp(&nearest(*b)))
                .unwrap_or(corners[0])
        })
}

#[cfg(test)]
mod badge_tests {
    use super::badge_place;
    use eframe::egui::{Pos2, Rect};

    #[test]
    fn the_badge_moves_away_from_a_mark_in_its_corner() {
        let cell = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(200.0, 150.0));
        let top_left = badge_place(cell, 10.0, &[]);
        assert_eq!(top_left, Pos2::new(18.0, 18.0));
        let moved = badge_place(cell, 10.0, &[Pos2::new(20.0, 20.0)]);
        assert_eq!(moved, Pos2::new(182.0, 18.0), "top right");
        let corners = [
            Pos2::new(18.0, 18.0),
            Pos2::new(182.0, 18.0),
            Pos2::new(18.0, 132.0),
            Pos2::new(182.0, 132.0),
        ];
        let everywhere = badge_place(cell, 10.0, &[corners[0], corners[1], corners[2]]);
        assert_eq!(everywhere, corners[3], "the only free corner");
    }
}
