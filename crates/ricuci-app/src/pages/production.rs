// SPDX-License-Identifier: AGPL-3.0-or-later

//! Simulate and work sheet (ADR 0023, ADR 0024), mockup `Produzione.dc.html`.
//!
//! - Header: the sewing check badge and «Invia alla macchina».
//! - Simulation: a read-only hoop on the editor mesh with the chosen fabric
//!   under the stitches, a player in stitches, the remaining time and thread
//!   figures, and the thread change notice.
//! - Quick quote: pieces and hourly cost, kept across visits in egui memory.
//! - Work sheet: A4 preview, PDF export and print, production fields committed
//!   as one `SetProduction` step at the end of an edit. The sheet is rebuilt
//!   only when the design, the production data, the machine or the division
//!   changes.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Label, Layout, Margin, Pos2,
    Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use ricuci_doc::machine::Command as MachineCommand;
use ricuci_doc::production::{Fabric, MAX_FIELD_BYTES, MAX_NOTES_BYTES, Production};
use ricuci_doc::split::{self, Part, SplitOptions};
use ricuci_doc::stats::{self, DesignStats, Rates, ThreadUse};
use ricuci_doc::{Command, CommandKind, FALLBACK_PALETTE, MachineDesign, StitchCache, Thread};
use ricuci_print::{
    Paper, PartSection, PrintError, Sheet, ThreadRow, WorkSheetInput, WorkSheetLabels,
};

use crate::app::RicuciApp;
use crate::camera::Camera;
use crate::canvas::{self, FIT_MARGIN_PT, FRAME_MM};
use crate::editor::Editor;
use crate::files::{self, PrintFailure};
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::machines::{DEFAULT_SPEED, MachineProfile};
use crate::panels::check;
use crate::panels::properties::fabric_name;
use crate::panels::widgets;
use crate::render::{FabricLayer, FrameOptions, StitchCallback};
use crate::sheet_view;
use crate::theme::{self, Palette};
use crate::view::ViewMode;

/// Width of the work sheet column, points.
const SHEET_WIDTH: f32 = 480.0;
/// Stitches after a colour change during which the change notice shows.
const WARNING_STITCHES: usize = 260;
/// Playback speeds.
const SPEEDS: [u8; 3] = [1, 4, 16];
/// Default pieces of the quick quote.
const DEFAULT_PIECES: u32 = 25;
/// Default hourly cost of the quick quote.
const DEFAULT_RATE: &str = "18";
/// Limits of the pieces of the quick quote.
const MIN_PIECES: u32 = 1;
const MAX_PIECES: u32 = 9999;
/// Seconds in an hour.
const SECONDS_PER_HOUR: f64 = 3600.0;
/// Seconds in a minute.
const SECONDS_PER_MINUTE: f64 = 60.0;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_production_state")
}

/// One part's placement on the sheet.
#[derive(Clone)]
struct Timeline {
    /// For each stitch ordinal: the mesh instance that begins its segment.
    stitch_instances: Vec<u32>,
    /// Trims, at the number of stitches before them.
    trims: Vec<usize>,
    /// Stops, at the number of stitches before them.
    stops: Vec<usize>,
    /// Instances of the design mesh.
    instances: u32,
}

impl Timeline {
    fn build(design: &MachineDesign) -> Self {
        let mut timeline = Self {
            stitch_instances: Vec::new(),
            trims: Vec::new(),
            stops: Vec::new(),
            instances: 0,
        };
        let mut stitches = 0usize;
        let mut previous: Option<MachineCommand> = None;
        for record in &design.records {
            match record.command {
                MachineCommand::Stitch => {
                    let cutoff = timeline.instances;
                    timeline.stitch_instances.push(cutoff);
                    stitches = stitches.saturating_add(1);
                    if previous == Some(MachineCommand::Stitch) {
                        timeline.instances = timeline.instances.saturating_add(1);
                    }
                }
                MachineCommand::Jump => {
                    if previous.is_some() {
                        timeline.instances = timeline.instances.saturating_add(1);
                    }
                }
                MachineCommand::Trim => timeline.trims.push(stitches),
                MachineCommand::Stop => timeline.stops.push(stitches),
                MachineCommand::ColorChange | MachineCommand::End => {}
            }
            previous = Some(record.command);
        }
        timeline
    }
}

/// Counts, thread table and timeline of the design, built once per generation.
#[derive(Clone)]
struct DesignData {
    generation: u64,
    stats: DesignStats,
    timeline: Timeline,
    rows: Vec<ThreadRow>,
    block_starts: Vec<usize>,
    block_rgbs: Vec<u32>,
}

impl DesignData {
    fn build(editor: &Editor) -> Self {
        let output = editor.output();
        let stats = stats::stats(&output.design, &ThreadUse::default());
        let timeline = Timeline::build(&output.design);
        let mut rows = Vec::with_capacity(stats.blocks.len());
        let mut block_starts = Vec::with_capacity(stats.blocks.len());
        let mut block_rgbs = Vec::with_capacity(stats.blocks.len());
        let mut cumulative = 0usize;
        for (index, block) in stats.blocks.iter().enumerate() {
            let rgb = block.thread.as_ref().map_or_else(
                || FALLBACK_PALETTE[index % FALLBACK_PALETTE.len()],
                |thread| thread.rgb & 0x00FF_FFFF,
            );
            let name = if let Some(thread) = &block.thread {
                widgets::thread_display_name(Some(thread))
            } else {
                let fallback = Thread::rgb(rgb);
                widgets::thread_display_name(Some(&fallback))
            };
            let code = block
                .thread
                .as_ref()
                .and_then(|thread| thread.catalog.clone())
                .unwrap_or_default();
            rows.push(ThreadRow {
                rgb,
                name,
                code,
                stitches: block.stitches,
                meters: block.top_thread_m,
            });
            block_starts.push(cumulative);
            block_rgbs.push(rgb);
            cumulative = cumulative.saturating_add(block.stitches);
        }
        debug_assert_eq!(cumulative, stats.stitches);
        debug_assert_eq!(timeline.stitch_instances.len(), stats.stitches);
        debug_assert_eq!(timeline.instances as usize, editor.mesh().instances.len());
        Self {
            generation: editor.generation(),
            stats,
            timeline,
            rows,
            block_starts,
            block_rgbs,
        }
    }
}

/// Why the work sheet cache was built, to rebuild it only on a change.
#[derive(Clone, PartialEq)]
struct SheetKey {
    generation: u64,
    production: Production,
    machine: Option<MachineProfile>,
    split: Option<SplitOptions>,
    name: String,
    file_name: String,
    date: String,
}

#[allow(clippy::too_many_arguments)]
fn key_matches(
    key: &SheetKey,
    generation: u64,
    production: &Production,
    machine: Option<&MachineProfile>,
    split: Option<&SplitOptions>,
    name: &str,
    file_name: &str,
    date: &str,
) -> bool {
    key.generation == generation
        && key.production == *production
        && key.machine.as_ref() == machine
        && key.split.as_ref() == split
        && key.name == name
        && key.file_name == file_name
        && key.date == date
}

/// The built sheet of the current document.
struct SheetCache {
    key: SheetKey,
    input: WorkSheetInput,
    sheet: Result<Sheet, PrintError>,
}

/// The PDF of a sheet, when it was asked for.
struct PdfCache {
    key: SheetKey,
    result: Result<Vec<u8>, PrintError>,
}

/// State of the page across frames and visits.
#[derive(Clone)]
struct State {
    camera: Camera,
    fit_pending: bool,
    auto_fit: Option<(Vec2, Camera)>,
    position: f64,
    playing: bool,
    last_time: Option<f64>,
    speed: u8,
    pieces: u32,
    rate_text: String,
    design: Option<Arc<DesignData>>,
    sheet: Option<Arc<SheetCache>>,
    pdf: Option<Arc<PdfCache>>,
    sheet_page: usize,
    draft_stabilizer: String,
    draft_needle: String,
    draft_bobbin: String,
    draft_notes: String,
    draft_dirty: [bool; 4],
    synced_production: Production,
}

impl Default for State {
    fn default() -> Self {
        Self {
            camera: Camera::new(),
            fit_pending: true,
            auto_fit: None,
            position: 0.0,
            playing: false,
            last_time: None,
            speed: 1,
            pieces: DEFAULT_PIECES,
            rate_text: DEFAULT_RATE.to_owned(),
            design: None,
            sheet: None,
            pdf: None,
            sheet_page: 0,
            draft_stabilizer: String::new(),
            draft_needle: String::new(),
            draft_bobbin: String::new(),
            draft_notes: String::new(),
            draft_dirty: [false; 4],
            synced_production: Production::default(),
        }
    }
}

impl State {
    fn pdf_bytes(&mut self) -> Option<Result<Vec<u8>, PrintError>> {
        let sheet = self.sheet.as_ref()?;
        if let Some(pdf) = self.pdf.as_ref()
            && pdf.key == sheet.key
        {
            return Some(pdf.result.clone());
        }
        let result = work_sheet_pdf(&sheet.input);
        self.pdf = Some(Arc::new(PdfCache {
            key: sheet.key.clone(),
            result: result.clone(),
        }));
        Some(result)
    }

    fn advance(&mut self, now: f64, total: usize, spm: f64) {
        if !self.playing {
            self.last_time = Some(now);
            return;
        }
        if total == 0 {
            self.playing = false;
            self.position = 0.0;
            self.last_time = Some(now);
            return;
        }
        let last = self.last_time.unwrap_or(now);
        let dt = if now.is_finite() && last.is_finite() {
            (now - last).max(0.0)
        } else {
            0.0
        };
        self.last_time = Some(now);
        let speed = f64::from(self.speed.max(1));
        let per_second = spm.max(0.0) / SECONDS_PER_MINUTE * speed;
        let next = self.position + dt * per_second;
        if !next.is_finite() || next >= total as f64 {
            self.position = total as f64;
            self.playing = false;
        } else {
            self.position = next.max(0.0);
        }
    }

    fn toggle_play(&mut self, now: f64, total: usize) {
        if self.playing {
            self.playing = false;
            self.last_time = Some(now);
            return;
        }
        if total == 0 {
            self.playing = false;
            self.position = 0.0;
            return;
        }
        if self.position >= total as f64 {
            self.position = 0.0;
        }
        self.playing = true;
        self.last_time = Some(now);
    }

    /// First mesh instance faded at the current position; `None` at the end.
    fn playhead(&self) -> Option<u32> {
        let design = self.design.as_ref()?;
        let total = design.stats.stitches;
        if total == 0 || self.position >= total as f64 {
            return None;
        }
        let index = stitch_index(self.position, total);
        let cutoff = *design.timeline.stitch_instances.get(index)?;
        if u64::from(cutoff) >= u64::from(design.timeline.instances) {
            None
        } else {
            Some(cutoff)
        }
    }
}

/// Controls collected from the work sheet column.
#[derive(Default)]
struct RightAction {
    export: bool,
    print: bool,
    commit: Option<Production>,
}

/// Values of the simulation controls, copied before the UI borrows the state.
struct ControlInfo {
    total: usize,
    color_value: String,
    remaining_value: String,
    top_value: String,
    bobbin_value: String,
    trims_value: String,
    warning: Option<WarningInfo>,
    quote_stats: DesignStats,
    rates: Rates,
}

struct WarningInfo {
    rgb: u32,
    text: String,
}

/// Colour of a block, from its thread or the fallback palette.
fn block_rgb(block: &ricuci_doc::stats::BlockStats, index: usize, rows: &[ThreadRow]) -> u32 {
    rows.get(index).map_or_else(
        || {
            block
                .thread
                .as_ref()
                .map_or(FALLBACK_PALETTE[index % FALLBACK_PALETTE.len()], |thread| {
                    thread.rgb & 0x00FF_FFFF
                })
        },
        |row| row.rgb,
    )
}

fn stitch_index(position: f64, total: usize) -> usize {
    if total == 0 || !position.is_finite() {
        return 0;
    }
    let floor = position.floor().clamp(0.0, total as f64);
    let index = floor as usize;
    index.min(total.saturating_sub(1))
}

fn displayed_position(position: f64, total: usize) -> usize {
    if total == 0 || !position.is_finite() {
        return 0;
    }
    let rounded = position.round().clamp(0.0, total as f64);
    rounded as usize
}

fn format_time(seconds: f64) -> String {
    let whole = if seconds.is_finite() && seconds > 0.0 {
        seconds.round().min(u64::MAX as f64) as u64
    } else {
        0
    };
    let minutes = whole / 60;
    let rest = whole % 60;
    tr_args(
        "production.time_value",
        &[
            ("minutes", &format::count(minutes as usize)),
            ("seconds", &format!("{rest:02}")),
        ],
    )
}

fn rates_for(machine: Option<&MachineProfile>) -> Rates {
    let speed = machine.map_or(DEFAULT_SPEED, |m| m.stitches_per_minute);
    let speed = if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        DEFAULT_SPEED
    };
    Rates {
        stitches_per_minute: speed,
        ..Rates::default()
    }
}

fn control_info(design: Option<&DesignData>, position: f64, rates: &Rates) -> ControlInfo {
    let Some(design) = design else {
        return ControlInfo {
            total: 0,
            color_value: tr_args("production.color_value", &[("n", "0"), ("m", "0")]),
            remaining_value: format_time(0.0),
            top_value: tr_args(
                "production.meters_value",
                &[("value", &format::number(0.0, 1))],
            ),
            bobbin_value: tr_args(
                "production.meters_value",
                &[("value", &format::number(0.0, 1))],
            ),
            trims_value: format::count(0),
            warning: None,
            quote_stats: DesignStats::default(),
            rates: *rates,
        };
    };
    let total = design.stats.stitches;
    let index = stitch_index(position, total);
    let block_count = design.block_starts.len();
    let current_block = if block_count == 0 {
        None
    } else {
        let found = design
            .block_starts
            .partition_point(|&start| start <= index)
            .saturating_sub(1);
        Some(found.min(block_count - 1))
    };
    let (color_n, color_m) = match current_block {
        Some(block) if total > 0 => (block + 1, block_count),
        _ => (0, block_count),
    };
    let color_value = tr_args(
        "production.color_value",
        &[
            ("n", &format::count(color_n)),
            ("m", &format::count(color_m)),
        ],
    );

    let completed = index;
    let remaining_stitches = total.saturating_sub(completed);
    let remaining_changes = if remaining_stitches == 0 {
        0
    } else {
        design
            .block_starts
            .iter()
            .skip(1)
            .filter(|&&start| start >= completed)
            .count()
    };
    let remaining_trims = design
        .timeline
        .trims
        .iter()
        .filter(|&&at| at >= completed)
        .count();
    let remaining_stops = design
        .timeline
        .stops
        .iter()
        .filter(|&&at| at >= completed)
        .count();
    let remaining_stats = DesignStats {
        stitches: remaining_stitches,
        color_changes: remaining_changes,
        trims: remaining_trims,
        stops: remaining_stops,
        ..DesignStats::default()
    };
    let remaining_value = format_time(stats::sew_time_s(&remaining_stats, rates));

    let warning = current_block.and_then(|block| {
        let start = design.block_starts.get(block).copied().unwrap_or(0);
        let row = design.rows.get(block)?;
        if block > 0
            && total > 0
            && index >= start
            && index < start.saturating_add(WARNING_STITCHES)
            && index < total
        {
            let text = if row.code.is_empty() {
                tr_args("production.change_thread_no_code", &[("name", &row.name)])
            } else {
                tr_args(
                    "production.change_thread",
                    &[("name", &row.name), ("code", &row.code)],
                )
            };
            Some(WarningInfo {
                rgb: block_rgb(design.stats.blocks.get(block)?, block, &design.rows),
                text,
            })
        } else {
            None
        }
    });

    ControlInfo {
        total,
        color_value,
        remaining_value,
        top_value: tr_args(
            "production.meters_value",
            &[("value", &format::number(design.stats.top_thread_m, 1))],
        ),
        bobbin_value: tr_args(
            "production.meters_value",
            &[("value", &format::number(design.stats.bobbin_m, 1))],
        ),
        trims_value: format::count(design.stats.trims),
        warning,
        quote_stats: DesignStats {
            stitches: design.stats.stitches,
            color_changes: design.stats.color_changes,
            trims: design.stats.trims,
            stops: design.stats.stops,
            ..DesignStats::default()
        },
        rates: *rates,
    }
}

/// Text of the quick quote with the Italian format.
#[must_use]
pub fn quote_summary(stats: &DesignStats, rates: &Rates, pieces: u32, hourly_cost: f64) -> String {
    let quote = stats::quote(stats, rates, pieces, hourly_cost);
    let each = format::number(quote.per_piece_cost, 2);
    let total = format::number(quote.total_cost, 2);
    let hours = format::number(quote.total_s / SECONDS_PER_HOUR, 1);
    let pieces_text = format::count(usize::try_from(pieces).unwrap_or(usize::MAX));
    let args = [
        ("each", each.as_str()),
        ("total", total.as_str()),
        ("pieces", pieces_text.as_str()),
        ("hours", hours.as_str()),
    ];
    if pieces == 1 {
        tr_args("production.quote_value_one", &args)
    } else {
        tr_args("production.quote_value", &args)
    }
}

/// Position text of the simulation: «12 / 50.000 pt».
#[must_use]
pub fn position_text(pos: usize, total: usize) -> String {
    tr_args(
        "production.position_value",
        &[
            ("pos", &format::count(pos)),
            ("total", &format::count(total)),
        ],
    )
}

fn truncate_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn field_or_empty(text: &str) -> String {
    if text.trim().is_empty() {
        tr("production.empty_value").to_owned()
    } else {
        text.to_owned()
    }
}

fn part_direction(
    value: f64,
    positive: &'static str,
    negative: &'static str,
) -> Option<&'static str> {
    if value > 0.05 {
        Some(positive)
    } else if value < -0.05 {
        Some(negative)
    } else {
        None
    }
}

/// The colour of each block of a part's file: its own threads, the marks
/// included.
fn part_colors(design: &MachineDesign) -> Vec<u32> {
    if design.threads.is_empty() {
        FALLBACK_PALETTE.to_vec()
    } else {
        design.threads.iter().map(|t| t.rgb & 0x00FF_FFFF).collect()
    }
}

fn part_instruction(index: usize, part: &Part) -> String {
    let [x, y] = [part.move_from_previous_mm.x, part.move_from_previous_mm.y];
    if index == 0 || (x.abs() <= 0.05 && y.abs() <= 0.05) {
        return crate::pages::multi_hoop::with_turn_note(tr("production.part_first"), part.turned);
    }
    let dx = part_direction(
        x,
        tr("production.direction_right"),
        tr("production.direction_left"),
    );
    let dy = part_direction(
        y,
        tr("production.direction_up"),
        tr("production.direction_down"),
    );
    match (dx, dy) {
        (Some(dx), Some(dy)) => tr_args(
            "production.part_move_xy",
            &[
                ("x", &format::length(x.abs())),
                ("dx", dx),
                ("y", &format::length(y.abs())),
                ("dy", dy),
            ],
        ),
        (Some(direction), None) => tr_args(
            "production.part_move",
            &[
                ("distance", &format::length(x.abs())),
                ("direction", direction),
            ],
        ),
        (None, Some(direction)) => tr_args(
            "production.part_move",
            &[
                ("distance", &format::length(y.abs())),
                ("direction", direction),
            ],
        ),
        (None, None) => tr("production.part_first").to_owned(),
    }
}

/// Builds the work sheet input of `app` for the date `today` in `DD/MM/YYYY`.
#[must_use]
pub fn sheet_input(app: &mut RicuciApp, today: &str) -> WorkSheetInput {
    app.editor_mut().refresh();
    app.machines.ensure_loaded();
    let design = DesignData::build(app.editor());
    sheet_input_from(
        app.editor(),
        app.document_name(),
        app.split.as_ref(),
        app.machines.current(),
        today,
        &design,
    )
}

fn sheet_input_from(
    editor: &Editor,
    name: &str,
    split_options: Option<&SplitOptions>,
    machine: Option<&MachineProfile>,
    today: &str,
    design: &DesignData,
) -> WorkSheetInput {
    let doc = editor.document();
    let production = &doc.production;
    let rates = rates_for(machine);
    let time_s = stats::sew_time_s(&design.stats, &rates);
    let file = if editor.file_name().is_empty() {
        files::proposed_native_name(name)
    } else {
        editor.file_name().to_owned()
    };
    let subtitle = tr_args(
        "production.sheet_subtitle",
        &[("file", &file), ("date", today)],
    );
    let labels = WorkSheetLabels {
        head: tr("production.sheet_head").to_owned(),
        number: tr("production.sheet_number").to_owned(),
        thread: tr("production.sheet_thread").to_owned(),
        code: tr("production.sheet_code").to_owned(),
        stitches: tr("production.sheet_stitches").to_owned(),
        meters: tr("production.sheet_meters").to_owned(),
        notes: tr("production.sheet_notes_heading").to_owned(),
        part: tr("production.sheet_part").to_owned(),
        page: tr("production.sheet_page").to_owned(),
    };
    let [hoop_w, hoop_h] = editor.hoop_mm();
    let size_value = || {
        tr_args(
            "production.size_value",
            &[
                ("width", &format::length(design.stats.size_mm[0])),
                ("height", &format::length(design.stats.size_mm[1])),
            ],
        )
    };
    let hoop_value = tr_args(
        "production.size_value",
        &[
            ("width", &format::length(hoop_w)),
            ("height", &format::length(hoop_h)),
        ],
    );
    let machine_value = match machine {
        Some(machine) => {
            let brand =
                ricuci_formats::machines::preset(&machine.preset).map_or("", |preset| preset.brand);
            if brand.is_empty() {
                machine.name.clone()
            } else {
                tr_args(
                    "production.machine_value",
                    &[("brand", brand), ("name", &machine.name)],
                )
            }
        }
        None => tr("production.no_machine").to_owned(),
    };
    let time_value = tr_args(
        "production.spec_time_value",
        &[
            ("minutes", &format::length(time_s / SECONDS_PER_MINUTE)),
            ("speed", &format::length(rates.stitches_per_minute)),
        ],
    );
    let fabric_value = production.fabric.map_or_else(
        || tr("fabric.none").to_owned(),
        |fabric| fabric_name(fabric).to_owned(),
    );
    let specs = vec![
        (tr("production.spec_size").to_owned(), size_value()),
        (
            tr("production.spec_stitches").to_owned(),
            format::count(design.stats.stitches),
        ),
        (tr("production.spec_time").to_owned(), time_value),
        (tr("production.spec_machine").to_owned(), machine_value),
        (tr("production.spec_hoop").to_owned(), hoop_value),
        (tr("production.spec_fabric").to_owned(), fabric_value),
        (
            tr("production.spec_stabilizer").to_owned(),
            field_or_empty(&production.stabilizer),
        ),
        (
            tr("production.spec_needle").to_owned(),
            field_or_empty(&production.needle),
        ),
        (
            tr("production.spec_bobbin").to_owned(),
            field_or_empty(&production.bobbin),
        ),
    ];
    let mut parts = Vec::new();
    if let Some(options) = split_options {
        let mut cache = StitchCache::new();
        if let Ok(plan) = split::split(doc, &mut cache, options) {
            let mut part_cache = StitchCache::new();
            for (index, part) in plan.parts.iter().enumerate() {
                let output = part.document.to_machine(&mut part_cache);
                parts.push(PartSection {
                    block_colors: part_colors(&output.design),
                    design: output.design,
                    instruction: part_instruction(index, part),
                });
            }
        }
    }
    WorkSheetInput {
        paper: Paper::A4,
        labels,
        name: name.to_owned(),
        subtitle,
        design: editor.output().design.clone(),
        block_colors: design.block_rgbs.clone(),
        specs,
        threads: design.rows.clone(),
        notes: production.notes.clone(),
        parts,
    }
}

/// Builds the PDF of a work sheet from its input, with the app's fonts embedded.
///
/// # Errors
///
/// A [`PrintError`] of the layout or of the PDF writer.
pub fn work_sheet_pdf(input: &WorkSheetInput) -> Result<Vec<u8>, PrintError> {
    let sheet = ricuci_print::work_sheet(input)?;
    ricuci_print::to_pdf(&sheet, &fonts::sheet_fonts())
}

fn today_local() -> String {
    crate::format::local_now().day_text()
}

fn work_sheet_file_name(document_name: &str) -> String {
    let native = files::proposed_native_name(document_name);
    let stem = native.strip_suffix(".ric").unwrap_or(&native);
    format!("{stem}.pdf")
}

#[allow(clippy::too_many_arguments)]
fn ensure_sheet(
    editor: &Editor,
    state: &mut State,
    production: &Production,
    machine: Option<&MachineProfile>,
    split_options: Option<&SplitOptions>,
    doc_name: &str,
    file_name: &str,
    date: &str,
) {
    let generation = editor.generation();
    let dirty = state.sheet.as_ref().is_none_or(|cache| {
        !key_matches(
            &cache.key,
            generation,
            production,
            machine,
            split_options,
            doc_name,
            file_name,
            date,
        )
    });
    if dirty && let Some(design) = state.design.as_deref() {
        let input = sheet_input_from(editor, doc_name, split_options, machine, date, design);
        let sheet = ricuci_print::work_sheet(&input);
        let key = SheetKey {
            generation,
            production: production.clone(),
            machine: machine.cloned(),
            split: split_options.cloned(),
            name: doc_name.to_owned(),
            file_name: file_name.to_owned(),
            date: date.to_owned(),
        };
        state.sheet = Some(Arc::new(SheetCache { key, input, sheet }));
        state.pdf = None;
        state.sheet_page = 0;
    }
}

fn drafts_to_production(state: &State, production: &Production) -> Production {
    Production {
        fabric: production.fabric,
        stabilizer: truncate_bytes(&state.draft_stabilizer, MAX_FIELD_BYTES),
        needle: truncate_bytes(&state.draft_needle, MAX_FIELD_BYTES),
        bobbin: truncate_bytes(&state.draft_bobbin, MAX_FIELD_BYTES),
        notes: truncate_bytes(&state.draft_notes, MAX_NOTES_BYTES),
    }
}

fn commit_drafts(app: &mut RicuciApp, state: &mut State, production: &Production) -> bool {
    let next = drafts_to_production(state, production);
    state.draft_stabilizer = next.stabilizer.clone();
    state.draft_needle = next.needle.clone();
    state.draft_bobbin = next.bobbin.clone();
    state.draft_notes = next.notes.clone();
    state.draft_dirty = [false; 4];
    if next == *production {
        return false;
    }
    let ok = app.execute_command(
        Command::SetProduction {
            production: next.clone(),
        },
        CommandKind::Production,
    );
    if ok {
        state.synced_production = next;
    }
    ok
}

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_default();
    app.editor_mut().refresh();
    app.machines.ensure_loaded();

    let generation = app.editor().generation();
    if state
        .design
        .as_ref()
        .is_none_or(|design| design.generation != generation)
    {
        state.design = Some(Arc::new(DesignData::build(app.editor())));
    }
    let production = app.editor().document().production.clone();
    if production.stabilizer != state.synced_production.stabilizer {
        state.draft_stabilizer = production.stabilizer.clone();
    }
    if production.needle != state.synced_production.needle {
        state.draft_needle = production.needle.clone();
    }
    if production.bobbin != state.synced_production.bobbin {
        state.draft_bobbin = production.bobbin.clone();
    }
    if production.notes != state.synced_production.notes {
        state.draft_notes = production.notes.clone();
    }
    state.synced_production = production.clone();

    let total = state
        .design
        .as_ref()
        .map_or(0, |design| design.stats.stitches);
    if !state.position.is_finite() || state.position < 0.0 {
        state.position = 0.0;
    }
    if total == 0 {
        state.position = 0.0;
        state.playing = false;
    } else if state.position > total as f64 {
        state.position = total as f64;
    }
    let rates = rates_for(app.machines.current());
    let now = ui.input(|input| input.time);
    state.advance(now, total, rates.stitches_per_minute);
    if state.playing {
        ctx.request_repaint();
    }

    let machine = app.machines.current().cloned();
    let split_options = app.split.clone();
    let doc_name = app.document_name().to_owned();
    let file_name = app.editor().file_name().to_owned();
    let today = today_local();
    ensure_sheet(
        app.editor(),
        &mut state,
        &production,
        machine.as_ref(),
        split_options.as_ref(),
        &doc_name,
        &file_name,
        &today,
    );

    let info = control_info(state.design.as_deref(), state.position, &rates);

    let issue_count = app.editor().issues().len();
    let highest = check::highest_severity(app.editor().issues());
    let badge_text = if issue_count == 0 {
        tr("production.check_ok").to_owned()
    } else if issue_count == 1 {
        tr_args(
            "production.check_issue_one",
            &[("n", &format::count(issue_count))],
        )
    } else {
        tr_args(
            "production.check_issue_many",
            &[("n", &format::count(issue_count))],
        )
    };
    let badge_color = check::semaphore_color(highest, palette);
    let has_objects = !app.editor().document().objects.is_empty();
    let mut go_send = false;
    let leave = super::page_header(
        ui,
        app,
        palette,
        "production_header",
        tr("page.production"),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let send_label = tr("production.send");
            let send = ui
                .add_enabled(
                    has_objects,
                    egui::Button::new(
                        RichText::new(send_label)
                            .font(fonts::sans_medium(13.0))
                            .color(palette.panel),
                    )
                    .fill(palette.ink)
                    .min_size(Vec2::new(0.0, theme::SMALL_BUTTON_HEIGHT))
                    .corner_radius(CornerRadius::same(theme::FIELD_RADIUS)),
                )
                .accessible_name(send_label);
            let send = if has_objects {
                send
            } else {
                send.on_disabled_hover_text(tr("command.reason_empty_design"))
            };
            if send.clicked() {
                go_send = true;
            }
            let _ = check::badge_widget(ui, &badge_text, badge_color);
        },
    );
    if leave || go_send {
        let current = app.editor().document().production.clone();
        let _ = commit_drafts(app, &mut state, &current);
        ctx.data_mut(|data| data.insert_temp(id, state));
        app.page = if go_send {
            super::Page::Send
        } else {
            super::Page::Editor
        };
        return;
    }

    let mut right_action = RightAction::default();
    egui::Panel::right("production_sheet")
        .exact_size(SHEET_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.bg2)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::same(0)),
        )
        .show(ui, |ui| {
            right_panel_contents(ui, &mut state, palette, &production, &mut right_action);
        });

    let mut chosen_fabric: Option<Option<Fabric>> = None;
    egui::Panel::bottom("production_controls")
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(20, 14)),
        )
        .show(ui, |ui| {
            controls_contents(ui, &mut state, palette, &info);
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.stage))
        .show(ui, |ui| {
            chosen_fabric = simulation_canvas(
                ui,
                &mut state,
                app,
                palette,
                &production,
                info.warning.as_ref(),
            );
        });

    if let Some(next) = right_action.commit {
        let current = app.editor().document().production.clone();
        if next != current {
            let ok = app.execute_command(
                Command::SetProduction {
                    production: next.clone(),
                },
                CommandKind::Production,
            );
            if ok {
                state.synced_production = next;
            }
            ctx.request_repaint();
        }
    }
    if let Some(next_fabric) = chosen_fabric {
        let current = app.editor().document().production.clone();
        if current.fabric != next_fabric {
            let mut next = current;
            next.fabric = next_fabric;
            let ok = app.execute_command(
                Command::SetProduction {
                    production: next.clone(),
                },
                CommandKind::Production,
            );
            if ok {
                state.synced_production = next;
            }
            ctx.request_repaint();
        }
    }
    if right_action.export || right_action.print {
        let production_now = app.editor().document().production.clone();
        let machine_now = app.machines.current().cloned();
        let split_now = app.split.clone();
        ensure_sheet(
            app.editor(),
            &mut state,
            &production_now,
            machine_now.as_ref(),
            split_now.as_ref(),
            &doc_name,
            &file_name,
            &today,
        );
        let file = work_sheet_file_name(&doc_name);
        let pdf = state.pdf_bytes();
        match pdf {
            Some(Ok(bytes)) if right_action.export => app.save_pdf(&ctx, file, bytes),
            Some(Ok(bytes)) => {
                if let Err(error) = files::print_pdf(&file, &bytes) {
                    let text = match error {
                        PrintFailure::Write => tr("production.print_failed_write"),
                        PrintFailure::NoViewer => tr("production.print_failed_viewer"),
                    };
                    app.show_notice(text.to_owned(), true);
                }
            }
            Some(Err(_)) | None => {
                app.show_notice(tr("production.pdf_failed").to_owned(), true);
            }
        }
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

fn right_panel_contents(
    ui: &mut Ui,
    state: &mut State,
    palette: &Palette,
    production: &Production,
    action: &mut RightAction,
) {
    Frame::NONE
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.add_space(2.0);
                ui.add(
                    Label::new(
                        RichText::new(tr("production.sheet_title"))
                            .font(FontId::new(11.0, FontFamily::Monospace))
                            .color(palette.ink2),
                    )
                    .selectable(false),
                );
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    let print_label = tr("production.print");
                    if ui
                        .add(theme::small_button(print_label))
                        .accessible_name(print_label)
                        .clicked()
                    {
                        action.print = true;
                    }
                    let export_label = tr("production.export_pdf");
                    if ui
                        .add(theme::small_button(export_label))
                        .accessible_name(export_label)
                        .clicked()
                    {
                        action.export = true;
                    }
                });
            });
        });
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.set_width((SHEET_WIDTH - 32.0).max(100.0));
                    sheet_preview(ui, state, palette);
                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(10.0);
                    production_fields(ui, state, palette, production, action);
                });
        });
}

fn sheet_preview(ui: &mut Ui, state: &mut State, palette: &Palette) {
    let mut page_count = 0usize;
    let mut page_index = 0usize;
    let mut error = false;
    if let Some(cache) = state.sheet.as_ref() {
        match &cache.sheet {
            Ok(sheet) => {
                page_count = sheet.pages.len();
                if page_count > 0 {
                    page_index = state.sheet_page.min(page_count - 1);
                    let page = &sheet.pages[page_index];
                    let width = ui.available_width().max(80.0);
                    let height = (width * 297.0 / 210.0).clamp(80.0, 400.0);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
                    response.widget_info(|| {
                        WidgetInfo::labeled(Role::Image, true, tr("production.sheet_preview"))
                    });
                    sheet_view::paint_page(ui.painter(), rect, page, palette);
                }
            }
            Err(_) => error = true,
        }
    }
    if error || page_count == 0 {
        widgets::muted_text(ui, palette, tr("production.sheet_error"));
        return;
    }
    state.sheet_page = page_index;
    if page_count > 1 {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let prev_label = tr("production.page_prev");
            if ui
                .add_enabled(page_index > 0, theme::small_button(prev_label))
                .accessible_name(prev_label)
                .clicked()
            {
                state.sheet_page = page_index.saturating_sub(1);
            }
            ui.add(
                Label::new(
                    RichText::new(tr_args(
                        "production.sheet_page_of",
                        &[
                            ("page", &format::count(page_index + 1)),
                            ("pages", &format::count(page_count)),
                        ],
                    ))
                    .font(FontId::new(12.0, FontFamily::Monospace))
                    .color(palette.ink2),
                )
                .selectable(false),
            );
            let next_label = tr("production.page_next");
            if ui
                .add_enabled(page_index + 1 < page_count, theme::small_button(next_label))
                .accessible_name(next_label)
                .clicked()
            {
                state.sheet_page = (page_index + 1).min(page_count - 1);
            }
        });
    }
}

fn production_fields(
    ui: &mut Ui,
    state: &mut State,
    palette: &Palette,
    production: &Production,
    action: &mut RightAction,
) {
    widgets::caption(ui, palette, tr("production.data_title"));
    ui.add_space(4.0);
    let State {
        draft_stabilizer,
        draft_needle,
        draft_bobbin,
        draft_notes,
        draft_dirty,
        ..
    } = state;
    let mut committed = false;
    committed |= edit_field(
        ui,
        palette,
        tr("production.stabilizer"),
        draft_stabilizer,
        &mut draft_dirty[0],
        false,
        MAX_FIELD_BYTES,
    );
    committed |= edit_field(
        ui,
        palette,
        tr("production.needle"),
        draft_needle,
        &mut draft_dirty[1],
        false,
        MAX_FIELD_BYTES,
    );
    committed |= edit_field(
        ui,
        palette,
        tr("production.bobbin"),
        draft_bobbin,
        &mut draft_dirty[2],
        false,
        MAX_FIELD_BYTES,
    );
    committed |= edit_field(
        ui,
        palette,
        tr("production.notes"),
        draft_notes,
        &mut draft_dirty[3],
        true,
        MAX_NOTES_BYTES,
    );
    if committed {
        let next = Production {
            fabric: production.fabric,
            stabilizer: truncate_bytes(draft_stabilizer, MAX_FIELD_BYTES),
            needle: truncate_bytes(draft_needle, MAX_FIELD_BYTES),
            bobbin: truncate_bytes(draft_bobbin, MAX_FIELD_BYTES),
            notes: truncate_bytes(draft_notes, MAX_NOTES_BYTES),
        };
        *draft_stabilizer = next.stabilizer.clone();
        *draft_needle = next.needle.clone();
        *draft_bobbin = next.bobbin.clone();
        *draft_notes = next.notes.clone();
        if next != *production {
            action.commit = Some(next);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn edit_field(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    value: &mut String,
    dirty: &mut bool,
    multiline: bool,
    max_bytes: usize,
) -> bool {
    widgets::caption(ui, palette, label);
    let edit = if multiline {
        egui::TextEdit::multiline(value).desired_rows(3)
    } else {
        egui::TextEdit::singleline(value)
    };
    let edit = edit
        .desired_width(f32::INFINITY)
        .char_limit(max_bytes)
        .font(FontId::new(12.5, FontFamily::Proportional))
        .margin(Margin::symmetric(8, 6));
    let response = ui.add(edit).accessible_name(label.to_owned());
    if response.changed() {
        *dirty = true;
    }
    let ended = response.lost_focus()
        || (response.changed() && !response.has_focus() && !response.is_pointer_button_down_on());
    if ended && *dirty {
        *dirty = false;
        return true;
    }
    false
}

fn transport_button(ui: &mut Ui, palette: &Palette, playing: bool, name: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let response = response.accessible_name(name.to_owned());
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 21.0, palette.ink);
    let foreground = palette.panel;
    if playing {
        for offset in [-5.0, 5.0] {
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(rect.center().x + offset, rect.center().y),
                    Vec2::new(4.5, 14.0),
                ),
                0,
                foreground,
            );
        }
    } else {
        let points = vec![
            Pos2::new(rect.center().x - 4.0, rect.center().y - 8.0),
            Pos2::new(rect.center().x - 4.0, rect.center().y + 8.0),
            Pos2::new(rect.center().x + 8.0, rect.center().y),
        ];
        painter.add(egui::Shape::convex_polygon(
            points,
            foreground,
            Stroke::NONE,
        ));
    }
    if response.hovered() {
        painter.circle_stroke(rect.center(), 21.0, Stroke::new(1.5, palette.acc));
    }
    if response.has_focus() {
        painter.circle_stroke(
            rect.center(),
            23.0,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
        );
    }
    response
}

fn speed_label(speed: u8) -> &'static str {
    match speed {
        4 => tr("production.speed_4x"),
        16 => tr("production.speed_16x"),
        _ => tr("production.speed_1x"),
    }
}

/// Paints `text` inline without an accessibility node of its own.
fn inline_label(ui: &mut Ui, text: &str, font: FontId, color: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let size = galley.size();
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().galley(rect.min, galley, color);
}

fn parse_rate(text: &str) -> f64 {
    match widgets::parse_number(text) {
        Some(value) if value.is_finite() && value >= 0.0 => value,
        _ => 0.0,
    }
}

fn controls_contents(ui: &mut Ui, state: &mut State, palette: &Palette, info: &ControlInfo) {
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label(tr("production.controls_name")),
        |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let play_name = if state.playing {
                    tr("production.pause")
                } else {
                    tr("production.play")
                };
                let play = transport_button(ui, palette, state.playing, play_name);
                if play.clicked() {
                    let now = ui.input(|input| input.time);
                    state.toggle_play(now, info.total);
                }
                ui.scope_builder(
                    egui::UiBuilder::new().accessibility_label(tr("production.controls_name")),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for speed in SPEEDS {
                                let label = speed_label(speed);
                                let selected = state.speed == speed;
                                let response = ui
                                    .add(theme::small_button(label).selected(selected))
                                    .accessible_name(label);
                                if response.clicked() {
                                    state.speed = speed;
                                }
                            }
                        });
                    },
                );
                let slider_width = ui.available_width().clamp(80.0, 320.0);
                ui.spacing_mut().slider_width = slider_width;
                let mut position = state.position;
                let slider = ui
                    .add_enabled(
                        info.total > 0,
                        egui::Slider::new(&mut position, 0.0..=info.total as f64).show_value(false),
                    )
                    .accessible_name(tr("production.position"));
                if slider.changed() {
                    state.position = position.clamp(0.0, info.total as f64);
                    state.playing = false;
                }
                let shown = displayed_position(state.position, info.total);
                ui.add(
                    Label::new(
                        RichText::new(position_text(shown, info.total))
                            .font(FontId::new(12.0, FontFamily::Monospace))
                            .color(palette.ink),
                    )
                    .selectable(false),
                );
            });

            let cards = [
                (tr("production.num_color"), info.color_value.as_str()),
                (
                    tr("production.num_remaining"),
                    info.remaining_value.as_str(),
                ),
                (tr("production.num_top"), info.top_value.as_str()),
                (tr("production.num_bobbin"), info.bobbin_value.as_str()),
                (tr("production.num_trims"), info.trims_value.as_str()),
            ];
            ui.columns(5, |columns| {
                for (column, (label, value)) in columns.iter_mut().zip(cards) {
                    let cell_width = column.available_width();
                    Frame::NONE
                        .fill(palette.bg2)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(column, |ui| {
                            ui.set_width(cell_width);
                            ui.add(
                                Label::new(
                                    RichText::new(label)
                                        .font(fonts::sans_medium(10.0))
                                        .color(palette.ink2),
                                )
                                .selectable(false),
                            );
                            ui.add(
                                Label::new(
                                    RichText::new(value)
                                        .font(FontId::new(17.0, FontFamily::Monospace))
                                        .color(palette.ink),
                                )
                                .selectable(false),
                            );
                        });
                }
            });

            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                ui.add(
                    Label::new(
                        RichText::new(tr("production.quick_quote"))
                            .font(fonts::sans_medium(10.5))
                            .color(palette.ink2),
                    )
                    .selectable(false),
                );
                inline_label(
                    ui,
                    tr("production.pieces"),
                    FontId::new(12.5, FontFamily::Proportional),
                    palette.ink,
                );
                let minus_label = tr("production.pieces_minus");
                if ui
                    .add(theme::small_button("−"))
                    .accessible_name(minus_label)
                    .clicked()
                {
                    state.pieces = state.pieces.saturating_sub(1).max(MIN_PIECES);
                }
                ui.add(
                    Label::new(
                        RichText::new(format::count(
                            usize::try_from(state.pieces).unwrap_or(usize::MAX),
                        ))
                        .font(FontId::new(12.0, FontFamily::Monospace))
                        .color(palette.ink),
                    )
                    .selectable(false),
                );
                let plus_label = tr("production.pieces_plus");
                if ui
                    .add(theme::small_button("+"))
                    .accessible_name(plus_label)
                    .clicked()
                {
                    state.pieces = state.pieces.saturating_add(1).min(MAX_PIECES);
                }
                inline_label(
                    ui,
                    tr("production.rate"),
                    FontId::new(12.5, FontFamily::Proportional),
                    palette.ink,
                );
                ui.add(
                    egui::TextEdit::singleline(&mut state.rate_text)
                        .desired_width(70.0)
                        .font(FontId::new(12.0, FontFamily::Monospace))
                        .margin(Margin::symmetric(7, 5)),
                )
                .accessible_name(tr("production.rate"));
                let quote = quote_summary(
                    &info.quote_stats,
                    &info.rates,
                    state.pieces,
                    parse_rate(&state.rate_text),
                );
                // The rest of the row, top-down so the result wraps rather than
                // run under the work sheet column (a horizontal row does not
                // wrap its labels).
                let rest = Vec2::new(ui.available_width().max(0.0), 0.0);
                ui.allocate_ui_with_layout(rest, Layout::top_down(egui::Align::Max), |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(quote)
                                .font(FontId::new(12.5, FontFamily::Monospace))
                                .color(palette.ink),
                        )
                        .wrap()
                        .selectable(false),
                    );
                });
            });
        },
    );
}

fn field_rect(camera: &Camera, viewport: Rect, hoop_mm: [f64; 2]) -> Rect {
    let hoop = canvas::hoop_rect(hoop_mm);
    Rect::from_two_pos(
        camera.to_screen(hoop.min.to_vec2(), viewport),
        camera.to_screen(hoop.max.to_vec2(), viewport),
    )
}

fn paint_grid(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    field: Rect,
    hoop_mm: [f64; 2],
    palette: &Palette,
) {
    let points_per_mm = camera.points_per_mm();
    let fine = Stroke::new(1.0, palette.line);
    let coarse = Stroke::new(1.0, palette.line2);
    let show_fine = canvas::fine_grid_visible(points_per_mm);
    let fine_step = 2.5_f32;
    let [width, height] = [hoop_mm[0] as f32, hoop_mm[1] as f32];
    let max_lines = 500;
    let first_x = (-width * 0.5 / fine_step).ceil() as i32;
    let last_x = (width * 0.5 / fine_step).floor() as i32;
    if last_x.saturating_sub(first_x) <= max_lines {
        for step in first_x..=last_x {
            let stroke = if step % 4 == 0 {
                coarse
            } else if show_fine {
                fine
            } else {
                continue;
            };
            let x = camera
                .to_screen(Vec2::new(step as f32 * fine_step, 0.0), viewport)
                .x;
            painter.line_segment(
                [Pos2::new(x, field.min.y), Pos2::new(x, field.max.y)],
                stroke,
            );
        }
    }
    let first_y = (-height * 0.5 / fine_step).ceil() as i32;
    let last_y = (height * 0.5 / fine_step).floor() as i32;
    if last_y.saturating_sub(first_y) <= max_lines {
        for step in first_y..=last_y {
            let stroke = if step % 4 == 0 {
                coarse
            } else if show_fine {
                fine
            } else {
                continue;
            };
            let y = camera
                .to_screen(Vec2::new(0.0, step as f32 * fine_step), viewport)
                .y;
            painter.line_segment(
                [Pos2::new(field.min.x, y), Pos2::new(field.max.x, y)],
                stroke,
            );
        }
    }
}

fn paint_frame(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    hoop_mm: [f64; 2],
    palette: &Palette,
) {
    let field = field_rect(camera, viewport, hoop_mm);
    painter.rect_stroke(
        field,
        0.0,
        Stroke::new(1.0, palette.ink3),
        StrokeKind::Inside,
    );
    let margin = FRAME_MM * camera.points_per_mm();
    let frame = field.expand(margin);
    let radius = (margin * 0.6).round().clamp(2.0, 40.0) as u8;
    painter.rect_stroke(
        frame,
        CornerRadius::same(radius),
        Stroke::new(1.2, palette.ink2),
        StrokeKind::Outside,
    );
    let centre = camera.to_screen(Vec2::ZERO, viewport);
    let arm = 0.5 * 3.0 * camera.points_per_mm();
    let stroke = Stroke::new(1.0, palette.acc);
    painter.line_segment(
        [centre - Vec2::new(arm, 0.0), centre + Vec2::new(arm, 0.0)],
        stroke,
    );
    painter.line_segment(
        [centre - Vec2::new(0.0, arm), centre + Vec2::new(0.0, arm)],
        stroke,
    );
}

fn simulation_canvas(
    ui: &mut Ui,
    state: &mut State,
    app: &RicuciApp,
    palette: &Palette,
    production: &Production,
    warning: Option<&WarningInfo>,
) -> Option<Option<Fabric>> {
    let mesh = Arc::clone(app.editor().mesh());
    let generation = app.editor().generation();
    let hoop_mm = app.editor().hoop_mm();
    let size = ui.available_size();
    let (viewport, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let time = ui.input(|input| input.time);

    let refit = state
        .auto_fit
        .is_some_and(|(last_size, camera)| last_size != viewport.size() && camera == state.camera);
    if std::mem::take(&mut state.fit_pending) || refit {
        state
            .camera
            .fit(canvas::fit_rect(hoop_mm), viewport, FIT_MARGIN_PT);
        state.auto_fit = Some((viewport.size(), state.camera));
    } else if state
        .auto_fit
        .is_some_and(|(_, camera)| camera != state.camera)
    {
        state.auto_fit = None;
    }

    let smooth = canvas::smooth_zoom(ui);
    let (zoom_delta, scroll) = ui.input(|input| (input.zoom_delta(), input.smooth_scroll_delta));
    if response.hovered() {
        if (zoom_delta - 1.0).abs() > f32::EPSILON {
            let anchor = response.hover_pos().unwrap_or_else(|| viewport.center());
            if smooth {
                state.camera.zoom_about_smooth(zoom_delta, anchor, viewport);
            } else {
                state.camera.zoom_about(zoom_delta, anchor, viewport);
            }
        } else if scroll.y != 0.0 {
            let anchor = response.hover_pos().unwrap_or_else(|| viewport.center());
            let factor = (scroll.y * 0.0025).exp();
            if smooth {
                state.camera.zoom_about_smooth(factor, anchor, viewport);
            } else {
                state.camera.zoom_about(factor, anchor, viewport);
            }
        }
    }
    if response.dragged_by(egui::PointerButton::Primary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        state.camera.pan_by(response.drag_delta());
    }
    let released = response.drag_stopped_by(egui::PointerButton::Primary)
        || response.drag_stopped_by(egui::PointerButton::Middle);
    if smooth && released {
        let velocity = ui.input(|input| input.pointer.velocity());
        state.camera.fling(velocity);
    }
    if state.camera.step(time) {
        ui.ctx().request_repaint();
    }

    let fabric = production.fabric;
    let playhead = state.playhead();
    let painter = ui.painter_at(viewport);
    painter.rect_filled(viewport, 0.0, palette.stage);
    let field = field_rect(&state.camera, viewport, hoop_mm);
    painter.rect_filled(field, 0.0, palette.panel_solid);
    if fabric.is_none() {
        paint_grid(&painter, &state.camera, viewport, field, hoop_mm, palette);
    }
    if !mesh.instances.is_empty() || fabric.is_some() {
        let options = FrameOptions {
            glass: None,
            playhead,
            fabric: fabric.map(|fabric| FabricLayer {
                fabric,
                hoop_mm: [hoop_mm[0] as f32, hoop_mm[1] as f32],
                line: palette.line,
                line2: palette.line2,
            }),
        };
        let callback = StitchCallback::new(
            generation,
            Arc::clone(&mesh),
            ViewMode::Realistic,
            &state.camera,
            viewport,
            ui.ctx().pixels_per_point(),
            palette.ink2,
            &options,
        );
        painter.add(egui::Shape::Callback(
            eframe::egui_wgpu::Callback::new_paint_callback(viewport, callback),
        ));
    }
    paint_frame(&painter, &state.camera, viewport, hoop_mm, palette);

    let label = tr_args(
        "production.simulation_name",
        &[("name", app.document_name())],
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, label.clone()));

    let ctx = ui.ctx().clone();
    let mut chosen: Option<Option<Fabric>> = None;
    egui::Area::new(egui::Id::unique("production_fabric_chips"))
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::new(viewport.right() - 12.0, viewport.top() + 12.0))
        .pivot(Align2::RIGHT_TOP)
        .show(&ctx, |ui| {
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::symmetric(4, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let none_label = tr("fabric.none");
                        let none_selected = fabric.is_none();
                        if ui
                            .add(theme::small_button(none_label).selected(none_selected))
                            .accessible_name(none_label)
                            .clicked()
                            && !none_selected
                        {
                            chosen = Some(None);
                        }
                        for item in Fabric::ALL {
                            let label = fabric_name(item);
                            let selected = fabric == Some(item);
                            if ui
                                .add(theme::small_button(label).selected(selected))
                                .accessible_name(label)
                                .clicked()
                                && !selected
                            {
                                chosen = Some(Some(item));
                            }
                        }
                    });
                });
        });
    if let Some(warning) = warning {
        egui::Area::new(egui::Id::unique("production_thread_warning"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(viewport.center().x, viewport.top() + 20.0))
            .pivot(Align2::CENTER_TOP)
            .interactable(false)
            .show(&ctx, |ui| {
                Frame::NONE
                    .fill(palette.panel_solid)
                    .stroke(Stroke::new(1.0, palette.line))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(4),
                                widgets::color_of(warning.rgb),
                            );
                            ui.add(
                                Label::new(
                                    RichText::new(&warning.text)
                                        .font(FontId::new(13.5, FontFamily::Proportional))
                                        .color(palette.ink),
                                )
                                .selectable(false),
                            );
                        });
                    });
            });
    }
    chosen
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use ricuci_doc::machine::Record;

    #[test]
    fn quote_of_25_pieces_at_18_euros_has_the_expected_text() {
        let stats = DesignStats {
            stitches: 1400,
            color_changes: 1,
            trims: 2,
            stops: 0,
            ..DesignStats::default()
        };
        let text = quote_summary(&stats, &Rates::default(), 25, 18.0);
        assert_eq!(text, "0,69 € a pezzo · 17,25 € per 25 pezzi · ≈ 1,0 h");
        let one = quote_summary(&stats, &Rates::default(), 1, 18.0);
        assert_eq!(one, "0,69 € a pezzo · 0,69 € per 1 pezzo · ≈ 0,0 h");
    }

    #[test]
    fn truncate_bytes_keeps_valid_utf8() {
        assert_eq!(truncate_bytes("abc", 4), "abc");
        assert_eq!(truncate_bytes("è", 1), "");
        assert_eq!(truncate_bytes("aèb", 2), "a");
    }

    #[test]
    fn timeline_counts_instances_like_the_mesh() {
        let design = MachineDesign {
            records: vec![
                Record::new(0.0, 0.0, MachineCommand::Stitch),
                Record::new(10.0, 0.0, MachineCommand::Stitch),
                Record::new(10.0, 0.0, MachineCommand::Trim),
                Record::new(20.0, 0.0, MachineCommand::Jump),
                Record::new(20.0, 0.0, MachineCommand::Stitch),
                Record::new(30.0, 0.0, MachineCommand::Stitch),
                Record::new(30.0, 0.0, MachineCommand::ColorChange),
                Record::new(40.0, 0.0, MachineCommand::Stitch),
                Record::new(50.0, 0.0, MachineCommand::Stitch),
            ],
            ..MachineDesign::default()
        };
        let timeline = Timeline::build(&design);
        let mesh = crate::mesh::build(&design);
        assert_eq!(timeline.instances as usize, mesh.instances.len());
        assert_eq!(timeline.stitch_instances.len(), 6);
        assert_eq!(timeline.stitch_instances, vec![0, 0, 2, 2, 3, 3]);
        assert_eq!(timeline.trims, vec![2]);
    }

    #[test]
    fn position_text_uses_italian_numbers() {
        assert_eq!(position_text(12, 50_000), "12 / 50.000 pt");
    }
}
