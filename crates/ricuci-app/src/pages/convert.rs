// SPDX-License-Identifier: AGPL-3.0-or-later

//! Batch conversion (mockup Converti.dc.html, ADR 0027): files and folders,
//! destinations, options, one job per file, report with filters, writing into
//! a folder (desktop) or one ZIP (browser).

mod scan;

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::SystemTime;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Rect,
    RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use ricuci_formats::batch::{FileReport, Note, Options, Outcome, Target};
use ricuci_formats::{Format, Hoop, READABLE, ReadError, WRITABLE};
use ricuci_jobs::{Job, JobOutput};

use crate::app::RicuciApp;
use crate::convert::{
    BatchOutcome, CsvReportRow, FileStatus, MAX_OUTPUT_BYTES, NameAllocator, PendingFile,
    ZipBuilder, ZipError, check_zip_input, notes_text, outcome_text, report_csv_rows, write_batch,
};
use crate::files::{FileError, MAX_PICKED_BYTES, MAX_PICKED_FILES, PickedFile, format_label};
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::jobs::{JobId, Key};
use crate::machines::MachineProfile;
use crate::pages::Page;
use crate::panels::widgets;
use crate::send::names::same_file_key;
use crate::theme::{self, Palette};

use scan::Scanned;

const SIDE_WIDTH: f32 = 380.0;
const FOOTER_HEIGHT: f32 = 138.0;
/// Most files read or converted at the same time: what is in flight is not
/// counted in the output budget yet, so it stays small (review P9, G1).
const MAX_IN_FLIGHT: usize = if cfg!(target_arch = "wasm32") { 4 } else { 16 };
/// Tallest list of names in the «Sostituisci» window.
const REPLACE_LIST_HEIGHT: f32 = 240.0;
const CSV_NAME: &str = "rapporto.csv";
const FILE_ROW_HEIGHT: f32 = 34.0;
const REPORT_ROW_HEIGHT: f32 = 44.0;
const TABLE_MAX_HEIGHT: f32 = 440.0;
const FILE_COLS: [f32; 4] = [360.0, 100.0, 110.0, 100.0];
const REPORT_COLS: [f32; 6] = [200.0, 60.0, 100.0, 80.0, 110.0, 300.0];

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_convert_state")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Machines,
    Formats,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Running,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FolderPurpose {
    Source,
    Output,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Outcome(Outcome),
    Memory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskTag {
    Row(usize),
    Csv,
}

/// One report held for the page, without the bytes once they are written,
/// skipped for the budget or handed to the writer thread.
#[derive(Debug, Default)]
struct RowState {
    report: Option<FileReport>,
    memory_skipped: bool,
    /// What happened to the input file on the disk, for the notes.
    disk_note: Option<&'static str>,
    planned: Vec<String>,
    statuses: Option<Vec<FileStatus>>,
    dispatched: bool,
}

/// One input file, with its bytes until the first conversion moves them into
/// the job (review P9, G1).
#[derive(Debug)]
struct Input {
    name: String,
    bytes: Option<Vec<u8>>,
    error: Option<FileError>,
    path: Option<PathBuf>,
    size: Option<u64>,
    /// Last change of the file when it entered the list.
    #[cfg(not(target_arch = "wasm32"))]
    modified: Option<SystemTime>,
    format: Option<Format>,
}

impl Input {
    fn from_picked(file: PickedFile) -> Self {
        let format = match &file.bytes {
            Ok(bytes) => ricuci_formats::detect(bytes).or_else(|| Format::from_name(&file.name)),
            Err(_) => Format::from_name(&file.name),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let modified = file.path.as_deref().and_then(modified_time);
        match file.bytes {
            Ok(bytes) => {
                let size = bytes.len() as u64;
                Self {
                    name: file.name,
                    bytes: Some(bytes),
                    error: None,
                    path: file.path,
                    size: Some(size),
                    #[cfg(not(target_arch = "wasm32"))]
                    modified,
                    format,
                }
            }
            Err(error) => Self {
                name: file.name,
                bytes: None,
                error: Some(error),
                path: file.path,
                size: None,
                #[cfg(not(target_arch = "wasm32"))]
                modified,
                format,
            },
        }
    }

    /// Bytes kept in memory for this file.
    fn held(&self) -> u64 {
        self.bytes.as_ref().map_or(0, |bytes| bytes.len() as u64)
    }
}

/// Last change of the file at `path`, without following links.
#[cfg(not(target_arch = "wasm32"))]
fn modified_time(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::symlink_metadata(path).ok()?.modified().ok()
}

/// One write task sent to the writer thread (desktop).
struct WriteTask {
    generation: u64,
    folder: PathBuf,
    files: Vec<PendingFile>,
    owners: Vec<(TaskTag, usize)>,
    skip_existing: bool,
    cancel: Arc<AtomicBool>,
}

enum WriteResult {
    Done(Vec<FileStatus>),
    NeedsConfirm(Vec<String>),
}

struct WriteMsg {
    generation: u64,
    folder: PathBuf,
    owners: Vec<(TaskTag, usize)>,
    result: WriteResult,
    files: Option<Vec<PendingFile>>,
    released_bytes: u64,
}

/// A file read again from the disk for a new conversion.
struct ReadMsg {
    generation: u64,
    index: usize,
    bytes: Result<Vec<u8>, FileError>,
    /// The file is not the one that entered the list.
    changed: bool,
}

struct PendingConfirm {
    generation: u64,
    folder: PathBuf,
    files: Vec<PendingFile>,
    owners: Vec<(TaskTag, usize)>,
    names: Vec<String>,
    keys: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CsvState {
    None,
    InFlight,
    Done,
    Failed,
    Canceled,
}

#[derive(Debug)]
struct ZipRun {
    builder: ZipBuilder,
    row: usize,
    output: usize,
}

#[derive(Debug)]
enum ScanRequest {
    Folder(PathBuf),
    #[cfg(not(target_arch = "wasm32"))]
    Paths(Vec<PathBuf>),
    #[cfg(target_arch = "wasm32")]
    Web(Vec<eframe::egui::DroppedFileHandle>),
}

impl std::fmt::Debug for WriteTask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WriteTask")
            .field("generation", &self.generation)
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

/// Persistent state of the page between frames.
struct State {
    last_frame: u64,
    entries: Vec<Input>,
    rows: Vec<RowState>,
    mode: Mode,
    machines: BTreeSet<u64>,
    formats: BTreeSet<Format>,
    fit: bool,
    use_owned: bool,
    skip: bool,
    out_folder: Option<PathBuf>,
    folder_request: Option<FolderPurpose>,
    scan_rx: Option<Receiver<Scanned>>,
    scan_id: u64,
    scanning: bool,
    scan_cancel: Option<Arc<AtomicBool>>,
    pending_scan: Option<ScanRequest>,
    phase: Phase,
    run_targets: Vec<Target>,
    run_options: Options,
    submitted: Vec<Option<JobId>>,
    arrived: Vec<Option<FileReport>>,
    next_row: usize,
    /// First file not handed to a reader or to a job yet.
    next_submit: usize,
    /// Files being read again from the disk.
    reading: usize,
    #[cfg(not(target_arch = "wasm32"))]
    read_tx: Sender<ReadMsg>,
    read_rx: Receiver<ReadMsg>,
    name_allocator: NameAllocator,
    held_output_bytes: u64,
    budget_limit: u64,
    input_limit: u64,
    cancelled: bool,
    filter: Filter,
    final_message: Option<String>,
    generation: u64,
    write_cancel: Arc<AtomicBool>,
    writer_tx: Option<Sender<WriteTask>>,
    writer_rx: Option<Receiver<WriteMsg>>,
    inflight_writes: usize,
    streaming: bool,
    write_folder: Option<PathBuf>,
    csv_state: CsvState,
    write_reported: bool,
    pending_conflicts: VecDeque<PendingConfirm>,
    replace_since: Option<u64>,
    /// How many of `pending_conflicts` the open «Sostituisci» window shows.
    asked: Option<usize>,
    zip_run: Option<ZipRun>,
}

impl State {
    fn fresh() -> Self {
        let (_read_tx, read_rx) = mpsc::channel();
        Self {
            last_frame: 0,
            entries: Vec::new(),
            rows: Vec::new(),
            mode: Mode::Machines,
            machines: BTreeSet::new(),
            formats: BTreeSet::new(),
            fit: true,
            use_owned: true,
            skip: false,
            out_folder: None,
            folder_request: None,
            scan_rx: None,
            scan_id: 0,
            scanning: false,
            scan_cancel: None,
            pending_scan: None,
            phase: Phase::Idle,
            run_targets: Vec::new(),
            run_options: Options::default(),
            submitted: Vec::new(),
            arrived: Vec::new(),
            next_row: 0,
            next_submit: 0,
            reading: 0,
            #[cfg(not(target_arch = "wasm32"))]
            read_tx: _read_tx,
            read_rx,
            name_allocator: NameAllocator::new(),
            held_output_bytes: 0,
            budget_limit: MAX_OUTPUT_BYTES,
            input_limit: MAX_PICKED_BYTES,
            cancelled: false,
            filter: Filter::All,
            final_message: None,
            generation: 0,
            write_cancel: Arc::new(AtomicBool::new(false)),
            writer_tx: None,
            writer_rx: None,
            inflight_writes: 0,
            streaming: false,
            write_folder: None,
            csv_state: CsvState::None,
            write_reported: false,
            pending_conflicts: VecDeque::new(),
            replace_since: None,
            asked: None,
            zip_run: None,
        }
    }

    fn reset_conversion(&mut self, app: &mut RicuciApp) {
        abort_jobs(self, app);
        abort_writer(self);
        self.generation = self.generation.wrapping_add(1);
        self.write_cancel = Arc::new(AtomicBool::new(false));
        self.phase = Phase::Idle;
        self.run_targets.clear();
        self.submitted.clear();
        self.arrived.clear();
        self.next_row = 0;
        self.next_submit = 0;
        self.reading = 0;
        self.name_allocator = NameAllocator::new();
        self.held_output_bytes = 0;
        self.cancelled = false;
        self.filter = Filter::All;
        self.final_message = None;
        self.inflight_writes = 0;
        self.streaming = false;
        self.write_folder = None;
        self.csv_state = CsvState::None;
        self.write_reported = false;
        self.zip_run = None;
        self.replace_since = None;
        self.rows = (0..self.entries.len())
            .map(|_| RowState::default())
            .collect();
    }

    fn targets(&self, machines: &[MachineProfile]) -> Vec<Target> {
        match self.mode {
            Mode::Machines => machines
                .iter()
                .filter(|machine| self.machines.contains(&machine.id))
                .map(|machine| Target::Machine {
                    name: machine.name.clone(),
                    format: machine.format,
                    hoops: machine.hoops.iter().map(owned_hoop).collect(),
                })
                .collect(),
            Mode::Formats => WRITABLE
                .iter()
                .filter(|format| self.formats.contains(format))
                .map(|format| Target::Format(*format))
                .collect(),
        }
    }
}

fn owned_hoop(hoop: &crate::machines::OwnedHoop) -> Hoop {
    let tenths = |mm: f64| -> u32 {
        let value = (mm * 10.0).round();
        if value.is_finite() && value > 0.0 {
            value.min(f64::from(u32::MAX)) as u32
        } else {
            0
        }
    };
    let name = hoop.name.trim();
    Hoop {
        width: tenths(hoop.width_mm),
        height: tenths(hoop.height_mm),
        name: (!name.is_empty()).then(|| name.to_owned()),
    }
}

enum Action {
    PickFiles,
    PickFolder(FolderPurpose),
    Remove(usize),
    Clear,
    Start,
    Cancel,
    WriteFolder,
    SaveZip,
    ConfirmReplace,
    CancelReplace,
}

/// Shows the page; the header «Torna al disegno» and Esc go back.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    app.machines.ensure_loaded();
    let id = state_id();
    let holder = ctx
        .data(|data| data.get_temp::<Arc<Mutex<State>>>(id))
        .unwrap_or_else(|| Arc::new(Mutex::new(State::fresh())));
    let mut guard = match holder.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let state = &mut *guard;
    let fresh = state.last_frame == 0 || frame > state.last_frame.saturating_add(1);
    if fresh {
        if state.last_frame != 0 {
            abort_jobs(state, app);
            abort_writer(state);
            cancel_scan(state);
        }
        // A folder chosen by another page is not ours (review P9, m4).
        let _ = app.picked_folder.take();
        *state = State::fresh();
    }
    state.last_frame = frame;

    if let Some(files) = app.picked_files.take() {
        append_picked(state, app, files);
    }
    if state.folder_request.is_some()
        && let Some(folder) = app.picked_folder.take()
    {
        handle_folder_picked(state, app, &ctx, folder);
    }
    poll_scan(state, app, &ctx);
    handle_dropped(&ctx, state, app);
    poll_writer(state);
    poll_reads(state, app);
    poll_jobs(state, app);
    pump_jobs(state, app);
    flush_ready(state);
    process_zip(state, app, &ctx);
    maybe_finish_csv(state);
    report_written_once(state, app);
    if state.phase == Phase::Running
        || state.scanning
        || state.inflight_writes > 0
        || state.zip_run.is_some()
    {
        ctx.request_repaint();
    }

    let machines = app.machines.machines().to_vec();
    let owned = app.library.owned_colors();
    let targets = state.targets(&machines);

    let leave = super::page_header(
        ui,
        app,
        palette,
        "convert_header",
        tr("page.convert"),
        |ui| {
            let badge = tr_args(
                "convert.header_badge",
                &[
                    ("read", &READABLE.len().to_string()),
                    ("write", &WRITABLE.len().to_string()),
                ],
            );
            ui.add(
                egui::Label::new(
                    RichText::new(badge)
                        .font(FontId::new(11.5, FontFamily::Monospace))
                        .color(palette.ink2),
                )
                .selectable(false),
            );
        },
    );
    if leave {
        if state.asked.is_some() {
            cancel_conflicts(state);
        } else {
            abort_jobs(state, app);
            abort_writer(state);
            cancel_scan(state);
            ctx.data_mut(|data| data.remove::<Arc<Mutex<State>>>(id));
            app.page = Page::Editor;
            return;
        }
    }

    let mut actions: Vec<Action> = Vec::new();

    egui::Panel::right("convert_side")
        .exact_size(SIDE_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(20, 16)),
        )
        .show(ui, |ui| {
            ui.set_width((SIDE_WIDTH - 40.0).max(40.0));
            let settings_height = (ui.available_height() - FOOTER_HEIGHT).max(120.0);
            ScrollArea::vertical()
                .max_height(settings_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    side_settings(ui, palette, state, &machines, &owned, &mut actions);
                });
            ui.add_space(4.0);
            side_footer(ui, palette, state, &targets, &mut actions);
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.bg))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    Frame::NONE
                        .inner_margin(Margin {
                            left: 28,
                            right: 28,
                            top: 22,
                            bottom: 28,
                        })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 12.0;
                            main_contents(ui, palette, state, &mut actions);
                        });
                });
        });

    modal(&ctx, palette, state, frame, &mut actions);

    for action in actions {
        match action {
            Action::PickFiles => app.pick_files(&ctx),
            Action::PickFolder(purpose) => request_folder(state, app, &ctx, purpose),
            Action::Remove(index) => {
                if state.phase == Phase::Idle && index < state.entries.len() {
                    state.entries.remove(index);
                    state.reset_conversion(app);
                }
            }
            Action::Clear => {
                if state.phase == Phase::Idle {
                    cancel_scan(state);
                    state.entries.clear();
                    state.reset_conversion(app);
                }
            }
            Action::Start => start(state, app),
            Action::Cancel => cancel_running(state, app),
            Action::WriteFolder => {
                if let Some(folder) = state.out_folder.clone() {
                    begin_write(state, folder);
                } else {
                    // The choice of a folder never starts the writing
                    // (review P9, m4): the user presses the button again.
                    request_folder(state, app, &ctx, FolderPurpose::Output);
                }
            }
            Action::SaveZip => begin_zip(state, app),
            Action::ConfirmReplace => confirm_conflicts(state),
            Action::CancelReplace => cancel_conflicts(state),
        }
    }
    maybe_finish_csv(state);
    report_written_once(state, app);
    if state.phase == Phase::Running || state.inflight_writes > 0 || state.zip_run.is_some() {
        ctx.request_repaint();
    }

    ctx.data_mut(|data| data.insert_temp(id, Arc::clone(&holder)));
}

fn abort_jobs(state: &State, app: &mut RicuciApp) {
    let count = state
        .entries
        .len()
        .max(state.rows.len())
        .max(state.submitted.len());
    for index in 0..count {
        app.jobs.cancel(Key::File(index as u64));
    }
}

fn abort_writer(state: &mut State) {
    state.write_cancel.store(true, Ordering::Relaxed);
    state.pending_conflicts.clear();
    state.asked = None;
    state.replace_since = None;
    state.inflight_writes = 0;
    state.zip_run = None;
}

fn cancel_scan(state: &mut State) {
    if let Some(cancel) = state.scan_cancel.take() {
        cancel.store(true, Ordering::Relaxed);
    }
    state.scan_rx = None;
    state.scanning = false;
    state.pending_scan = None;
}

fn append_picked(state: &mut State, app: &mut RicuciApp, files: Vec<PickedFile>) {
    if state.phase != Phase::Idle {
        state.reset_conversion(app);
    }
    let room = MAX_PICKED_FILES.saturating_sub(state.entries.len());
    let mut incoming = files;
    if incoming.len() > room {
        let max = MAX_PICKED_FILES.to_string();
        let text = tr_args("convert.limit_files", &[("max", &max)]);
        app.show_notice(text, true);
        incoming.truncate(room);
    }
    let before = state.entries.len();
    // The budget of the bytes read holds for the whole list, not for each
    // choice or drop (review P9, G1).
    let mut held: u64 = state.entries.iter().map(Input::held).sum();
    for mut file in incoming {
        if let Ok(bytes) = &file.bytes {
            let size = bytes.len() as u64;
            if exceeds_budget(held, size, state.input_limit) {
                file.bytes = Err(FileError::TooLarge);
            } else {
                held += size;
            }
        }
        state.entries.push(Input::from_picked(file));
    }
    state
        .rows
        .extend((0..state.entries.len() - before).map(|_| RowState::default()));
}

/// The answer of the next folder request, instead of the dialog of the
/// system: the interface tests cannot open one.
#[doc(hidden)]
pub fn answer_next_folder(ctx: &egui::Context, folder: PathBuf) {
    ctx.data_mut(|data| data.insert_temp(folder_answer_id(), folder));
}

fn folder_answer_id() -> egui::Id {
    egui::Id::unique("ricuci_convert_folder_answer")
}

fn request_folder(
    state: &mut State,
    app: &mut RicuciApp,
    ctx: &egui::Context,
    purpose: FolderPurpose,
) {
    // A folder already there was chosen for another page (review P9, m4).
    let _ = app.picked_folder.take();
    state.folder_request = Some(purpose);
    match ctx.data_mut(|data| data.remove_temp::<PathBuf>(folder_answer_id())) {
        Some(folder) => handle_folder_picked(state, app, ctx, folder),
        None => app.pick_folder(ctx),
    }
}

fn handle_folder_picked(
    state: &mut State,
    app: &mut RicuciApp,
    ctx: &egui::Context,
    folder: PathBuf,
) {
    let Some(purpose) = state.folder_request.take() else {
        return;
    };
    match purpose {
        FolderPurpose::Source => request_scan(state, app, ctx, ScanRequest::Folder(folder)),
        FolderPurpose::Output => state.out_folder = Some(folder),
    }
}

fn launcher_scan(
    state: &mut State,
    app: &mut RicuciApp,
    ctx: &egui::Context,
    request: ScanRequest,
) {
    state.scan_id = state.scan_id.wrapping_add(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let id = state.scan_id;
    let launched = match &request {
        ScanRequest::Folder(root) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                scan::spawn_folder(root.clone(), id, tx, Arc::clone(&cancel))
            }
            #[cfg(target_arch = "wasm32")]
            {
                let _ = (root, id, tx, &cancel);
                false
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        ScanRequest::Paths(paths) => {
            scan::spawn_paths(paths.clone(), id, tx, Arc::clone(&cancel));
            true
        }
        #[cfg(target_arch = "wasm32")]
        ScanRequest::Web(handles) => {
            scan::spawn_dropped_web(handles.clone(), id, tx, Arc::clone(&cancel));
            true
        }
    };
    if launched {
        state.scan_rx = Some(rx);
        state.scan_cancel = Some(cancel);
        state.scanning = true;
        state.pending_scan = None;
        ctx.request_repaint();
    } else {
        state.scan_rx = None;
        state.scan_cancel = None;
        state.scanning = false;
        if matches!(request, ScanRequest::Folder(_)) {
            app.show_notice(tr("convert.folder_error").to_owned(), true);
        }
    }
}

fn request_scan(state: &mut State, app: &mut RicuciApp, ctx: &egui::Context, request: ScanRequest) {
    if state.scanning {
        if let Some(cancel) = state.scan_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        state.pending_scan = Some(request);
        ctx.request_repaint();
    } else {
        launcher_scan(state, app, ctx, request);
    }
}

fn poll_scan(state: &mut State, app: &mut RicuciApp, ctx: &egui::Context) {
    let mut message = None;
    let mut disconnected = false;
    if let Some(rx) = &state.scan_rx {
        match rx.try_recv() {
            Ok(scanned) => message = Some(scanned),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => disconnected = true,
        }
    }
    if let Some(scanned) = message {
        state.scan_rx = None;
        state.scan_cancel = None;
        state.scanning = false;
        if scanned.id == state.scan_id && !scanned.cancelled {
            // One notice for everything left out: a second one would hide
            // the first.
            let mut left_out = Vec::new();
            if scanned.truncated {
                let max = MAX_PICKED_FILES.to_string();
                left_out.push(tr_args("convert.limit_scan", &[("max", &max)]));
            }
            if scanned.cloud_skipped > 0 {
                let count = scanned.cloud_skipped.to_string();
                left_out.push(tr_args("convert.cloud_skipped", &[("count", &count)]));
            }
            if !scanned.files.is_empty() {
                append_picked(state, app, scanned.files);
            } else if left_out.is_empty() {
                app.show_notice(tr("convert.folder_empty").to_owned(), false);
            }
            if !left_out.is_empty() {
                app.show_notice(left_out.join(" "), true);
            }
        }
        if let Some(next) = state.pending_scan.take() {
            launcher_scan(state, app, ctx, next);
        }
    } else if disconnected {
        state.scan_rx = None;
        state.scan_cancel = None;
        state.scanning = false;
        if let Some(next) = state.pending_scan.take() {
            launcher_scan(state, app, ctx, next);
        }
    }
}

fn handle_dropped(ctx: &egui::Context, state: &mut State, app: &mut RicuciApp) {
    let dropped = ctx.input(|input| input.raw.dropped_files.clone());
    if dropped.is_empty() {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let paths: Vec<PathBuf> = dropped
            .iter()
            .map(|file| file.path().to_path_buf())
            .collect();
        request_scan(state, app, ctx, ScanRequest::Paths(paths));
    }
    #[cfg(target_arch = "wasm32")]
    {
        request_scan(state, app, ctx, ScanRequest::Web(dropped));
    }
}

/// The report of a file that gives no output.
fn empty_report(entry: &Input) -> FileReport {
    FileReport {
        name: entry.name.clone(),
        from: entry.format,
        size: None,
        stitches: 0,
        outcome: Outcome::Unreadable,
        notes: Vec::new(),
        outputs: Vec::new(),
    }
}

fn start(state: &mut State, app: &mut RicuciApp) {
    let machines = app.machines.machines().to_vec();
    let targets = state.targets(&machines);
    let can_start =
        !targets.is_empty() && !state.entries.is_empty() && state.phase != Phase::Running;
    if !can_start {
        return;
    }
    let owned = app.library.owned_colors();
    state.run_options = Options {
        check: true,
        fit: state.fit,
        owned_threads: if state.use_owned && !owned.is_empty() {
            Some(owned)
        } else {
            None
        },
        label: None,
    };
    abort_jobs(state, app);
    abort_writer(state);
    state.generation = state.generation.wrapping_add(1);
    state.write_cancel = Arc::new(AtomicBool::new(false));
    state.run_targets = targets;
    state.submitted = vec![None; state.entries.len()];
    state.arrived = vec![None; state.entries.len()];
    state.rows = (0..state.entries.len())
        .map(|_| RowState::default())
        .collect();
    state.next_row = 0;
    state.next_submit = 0;
    state.reading = 0;
    state.name_allocator = NameAllocator::new();
    state.held_output_bytes = 0;
    state.cancelled = false;
    state.filter = Filter::All;
    state.final_message = None;
    state.write_reported = false;
    state.write_folder = None;
    state.csv_state = CsvState::None;
    state.inflight_writes = 0;
    state.zip_run = None;
    state.streaming = cfg!(not(target_arch = "wasm32")) && state.out_folder.is_some();
    if state.streaming {
        state.write_folder = state.out_folder.clone();
    }
    state.phase = Phase::Running;
    pump_jobs(state, app);
}

/// Hands files to the readers and to the jobs, a few at a time: what is in
/// flight has no place in the budget yet. While the bytes held are many and
/// the writer thread can still free some, no new file starts.
fn pump_jobs(state: &mut State, app: &mut RicuciApp) {
    while state.phase == Phase::Running
        && state.next_submit < state.entries.len()
        && state.reading + state.submitted.iter().flatten().count() < MAX_IN_FLIGHT
        && !(state.streaming && over_half_budget(state))
    {
        let index = state.next_submit;
        state.next_submit += 1;
        if let Some(error) = state.entries[index].error {
            fail(state, app, index, error);
            continue;
        }
        let entry = &mut state.entries[index];
        // A file with a path moves into its job and a second conversion
        // reads it again from the disk. Without a path (every file of the
        // browser) the job gets a copy, or the file could be converted only
        // once: MAX_IN_FLIGHT bounds the copies alive together.
        let bytes = if entry.path.is_some() {
            entry.bytes.take()
        } else {
            entry.bytes.clone()
        };
        match bytes {
            Some(bytes) => submit(state, app, index, bytes),
            None => read_again(state, app, index),
        }
    }
}

fn over_half_budget(state: &State) -> bool {
    state.held_output_bytes >= state.budget_limit / 2
}

fn submit(state: &mut State, app: &mut RicuciApp, index: usize, bytes: Vec<u8>) {
    let job = Job::Convert {
        bytes,
        name: state.entries[index].name.clone(),
        targets: state.run_targets.clone(),
        options: state.run_options.clone(),
    };
    state.submitted[index] = Some(app.jobs.submit(Key::File(index as u64), job));
}

/// Reads again, on its own thread, a file whose bytes went into a job.
fn read_again(state: &mut State, app: &mut RicuciApp, index: usize) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = state.entries[index].path.clone() {
        let tx = state.read_tx.clone();
        let generation = state.generation;
        let cancel = Arc::clone(&state.write_cancel);
        let (size, modified) = (state.entries[index].size, state.entries[index].modified);
        let spawned = std::thread::Builder::new()
            .name("ricuci-convert-read".into())
            .spawn(move || {
                let bytes = scan::read_again(&path, &cancel);
                let changed = bytes
                    .as_ref()
                    .is_ok_and(|bytes| Some(bytes.len() as u64) != size)
                    || modified_time(&path) != modified;
                let _ = tx.send(ReadMsg {
                    generation,
                    index,
                    bytes,
                    changed,
                });
            });
        if spawned.is_ok() {
            state.reading += 1;
            return;
        }
    }
    fail(state, app, index, FileError::DiskRead);
}

fn poll_reads(state: &mut State, app: &mut RicuciApp) {
    while let Ok(message) = state.read_rx.try_recv() {
        if message.generation != state.generation || state.phase != Phase::Running {
            continue;
        }
        state.reading = state.reading.saturating_sub(1);
        if state.arrived[message.index].is_some() {
            // Skipped meanwhile for the memory limit.
            continue;
        }
        match message.bytes {
            Ok(bytes) => {
                if message.changed {
                    state.rows[message.index].disk_note = Some(tr("convert.note_disk_changed"));
                }
                submit(state, app, message.index, bytes);
            }
            Err(error) => fail(state, app, message.index, error),
        }
    }
}

fn fail(state: &mut State, app: &mut RicuciApp, index: usize, error: FileError) {
    let note = match error {
        FileError::TooLarge => None,
        FileError::DiskRead | FileError::DiskWrite => Some(tr("convert.note_disk_unreadable")),
    };
    give_up(state, app, index, note);
}

/// A row without a conversion: too large when there is no `note`.
fn give_up(state: &mut State, app: &mut RicuciApp, index: usize, note: Option<&'static str>) {
    let mut report = empty_report(&state.entries[index]);
    if note.is_none() {
        report.notes.push(Note::Read(ReadError::TooLarge));
    }
    state.rows[index].disk_note = note;
    arrive(state, app, index, report);
}

fn output_bytes(report: &FileReport) -> u64 {
    report
        .outputs
        .iter()
        .map(|output| output.bytes.len() as u64)
        .sum()
}

/// Takes the report of a file. Its bytes count at once, also while it waits
/// for the files before it (review P9, G1).
fn arrive(state: &mut State, app: &mut RicuciApp, index: usize, report: FileReport) {
    let bytes = output_bytes(&report);
    if exceeds_budget(state.held_output_bytes, bytes, state.budget_limit) {
        hit_budget(state, app, index, report);
    } else {
        state.held_output_bytes += bytes;
        state.arrived[index] = Some(report);
    }
}

fn poll_jobs(state: &mut State, app: &mut RicuciApp) {
    if state.phase != Phase::Running {
        return;
    }
    for index in 0..state.entries.len() {
        let Some(expected) = state.submitted[index] else {
            continue;
        };
        let Some((id, output)) = app.jobs.take(Key::File(index as u64)) else {
            continue;
        };
        if id != expected {
            continue;
        }
        state.submitted[index] = None;
        match output {
            JobOutput::Converted(report) => arrive(state, app, index, report),
            // Every job gives a row, or the conversion would never end.
            other => {
                log::error!(
                    "conversion of {} gave no report: {other:?}",
                    state.entries[index].name
                );
                give_up(state, app, index, Some(tr("convert.note_job_failed")));
            }
        }
    }
}

/// Moves the reports that arrived into the rows, in input order: the names
/// do not depend on which job ends first.
fn flush_ready(state: &mut State) {
    if state.phase != Phase::Running {
        return;
    }
    while state.next_row < state.entries.len() {
        let index = state.next_row;
        let Some(report) = state.arrived[index].take() else {
            if state.cancelled {
                state.next_row += 1;
                continue;
            }
            return;
        };
        state.next_row += 1;
        let names: Vec<String> = report
            .outputs
            .iter()
            .map(|output| {
                state
                    .name_allocator
                    .allocate(&report.name, output, &state.run_targets)
            })
            .collect();
        let row = &mut state.rows[index];
        // Nothing to write: the row is complete.
        row.statuses = names.is_empty().then(Vec::new);
        row.planned = names;
        row.report = Some(report);
        if state.streaming
            && let Some(folder) = state.write_folder.clone()
        {
            let files = take_row_files(state, index);
            let owners: Vec<(TaskTag, usize)> = (0..files.len())
                .map(|slot| (TaskTag::Row(index), slot))
                .collect();
            state.rows[index].dispatched = true;
            let skip = state.skip;
            dispatch_write(state, &folder, files, owners, skip);
        }
    }
    state.phase = Phase::Finished;
}

fn exceeds_budget(held: u64, add: u64, limit: u64) -> bool {
    held.saturating_add(add) > limit
}

fn take_row_files(state: &mut State, index: usize) -> Vec<PendingFile> {
    let planned = state.rows[index].planned.clone();
    let Some(report) = state.rows[index].report.as_mut() else {
        return Vec::new();
    };
    planned
        .iter()
        .zip(report.outputs.drain(..))
        .map(|(name, output)| PendingFile {
            name: name.clone(),
            bytes: output.bytes,
            replace: false,
        })
        .collect()
}

/// The outputs of `index` do not fit: they are dropped, the files already
/// converted stay, the work left is cancelled (review P9, G1).
fn hit_budget(state: &mut State, app: &mut RicuciApp, index: usize, mut report: FileReport) {
    report.outputs = Vec::new();
    state.arrived[index] = Some(report);
    state.rows[index].memory_skipped = true;
    for other in 0..state.entries.len() {
        if state.arrived[other].is_some() || state.rows[other].report.is_some() {
            continue;
        }
        app.jobs.cancel(Key::File(other as u64));
        state.submitted[other] = None;
        state.arrived[other] = Some(empty_report(&state.entries[other]));
        state.rows[other].memory_skipped = true;
    }
    state.next_submit = state.entries.len();
}

fn cancel_running(state: &mut State, app: &mut RicuciApp) {
    if state.phase != Phase::Running {
        return;
    }
    abort_jobs(state, app);
    state.submitted.fill(None);
    state.next_submit = state.entries.len();
    state.cancelled = true;
    // The files already converted stay in the report, also the ones that
    // waited for a slower file before them.
    flush_ready(state);
}

fn ensure_writer(state: &mut State) {
    if state.writer_tx.is_some() {
        return;
    }
    let (task_tx, task_rx) = mpsc::channel::<WriteTask>();
    let (msg_tx, msg_rx) = mpsc::channel::<WriteMsg>();
    let spawned = std::thread::Builder::new()
        .name("ricuci-convert-write".into())
        .spawn(move || writer_loop(task_rx, msg_tx));
    if spawned.is_ok() {
        state.writer_tx = Some(task_tx);
        state.writer_rx = Some(msg_rx);
    } else {
        log::error!("the writer thread does not start");
    }
}

fn writer_loop(rx: Receiver<WriteTask>, tx: Sender<WriteMsg>) {
    while let Ok(task) = rx.recv() {
        let generation = task.generation;
        let folder = task.folder;
        let owners = task.owners;
        let skip_existing = task.skip_existing;
        let mut files = task.files;
        let cancel = task.cancel;
        let released: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
        let result = if cancel.load(Ordering::Relaxed) {
            WriteResult::Done(vec![FileStatus::Canceled; files.len()])
        } else {
            match write_batch(&mut files, &folder, skip_existing, &cancel) {
                BatchOutcome::NeedsConfirm(names) => WriteResult::NeedsConfirm(names),
                BatchOutcome::Done(statuses) => WriteResult::Done(statuses),
            }
        };
        let (files_back, released_bytes) = match &result {
            WriteResult::NeedsConfirm(_) => (Some(files), 0),
            WriteResult::Done(_) => (None, released),
        };
        let msg = WriteMsg {
            generation,
            folder,
            owners,
            result,
            files: files_back,
            released_bytes,
        };
        if tx.send(msg).is_err() {
            break;
        }
    }
}

fn dispatch_write(
    state: &mut State,
    folder: &std::path::Path,
    files: Vec<PendingFile>,
    owners: Vec<(TaskTag, usize)>,
    skip_existing: bool,
) {
    if files.is_empty() {
        return;
    }
    state.inflight_writes += 1;
    let task = WriteTask {
        generation: state.generation,
        folder: folder.to_path_buf(),
        files,
        owners,
        skip_existing,
        cancel: Arc::clone(&state.write_cancel),
    };
    send_task(state, task);
}

/// Sends a task already counted in `inflight_writes`; when the writer thread
/// is not there its files are marked as failed.
fn send_task(state: &mut State, task: WriteTask) {
    ensure_writer(state);
    let refused = match &state.writer_tx {
        Some(tx) => tx.send(task).err().map(|error| error.0),
        None => Some(task),
    };
    if let Some(task) = refused {
        release(state, &task.files);
        let statuses = vec![FileStatus::Failed; task.owners.len()];
        apply_statuses(state, &task.owners, &statuses);
    }
}

/// The write of `files` ended: they are not in flight and not held any more.
fn release(state: &mut State, files: &[PendingFile]) {
    let bytes: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
    state.held_output_bytes = state.held_output_bytes.saturating_sub(bytes);
    state.inflight_writes = state.inflight_writes.saturating_sub(1);
}

fn poll_writer(state: &mut State) {
    let mut messages = Vec::new();
    if let Some(rx) = &state.writer_rx {
        while let Ok(message) = rx.try_recv() {
            messages.push(message);
        }
    }
    for message in messages {
        if message.generation != state.generation {
            continue;
        }
        state.held_output_bytes = state
            .held_output_bytes
            .saturating_sub(message.released_bytes);
        match message.result {
            WriteResult::Done(statuses) => {
                state.inflight_writes = state.inflight_writes.saturating_sub(1);
                apply_statuses(state, &message.owners, &statuses);
            }
            WriteResult::NeedsConfirm(names) => {
                let keys: HashSet<String> = names.iter().map(|name| same_file_key(name)).collect();
                state.pending_conflicts.push_back(PendingConfirm {
                    generation: message.generation,
                    folder: message.folder,
                    files: message.files.unwrap_or_default(),
                    owners: message.owners,
                    names,
                    keys,
                });
            }
        }
    }
}

fn apply_statuses(state: &mut State, owners: &[(TaskTag, usize)], statuses: &[FileStatus]) {
    for ((tag, slot), status) in owners.iter().zip(statuses.iter()) {
        match tag {
            TaskTag::Row(index) => {
                if let Some(row) = state.rows.get_mut(*index) {
                    if row.statuses.is_none() {
                        row.statuses = Some(vec![FileStatus::Canceled; row.planned.len()]);
                    }
                    if let Some(list) = &mut row.statuses
                        && let Some(entry) = list.get_mut(*slot)
                    {
                        *entry = *status;
                    }
                }
            }
            TaskTag::Csv => {
                state.csv_state = match status {
                    FileStatus::Written => CsvState::Done,
                    FileStatus::Failed => CsvState::Failed,
                    _ => CsvState::Canceled,
                };
            }
        }
    }
}

/// «Annulla»: the files of the batches shown stay as they are on the disk.
fn cancel_conflicts(state: &mut State) {
    for pending in take_asked(state) {
        release(state, &pending.files);
        let statuses: Vec<FileStatus> = pending
            .files
            .iter()
            .map(|file| {
                if pending.keys.contains(&same_file_key(&file.name)) {
                    FileStatus::SkippedExists
                } else {
                    FileStatus::Canceled
                }
            })
            .collect();
        apply_statuses(state, &pending.owners, &statuses);
    }
}

/// The batches the «Sostituisci» window shows; the ones that came after it
/// opened wait for the next window (review P9, m2).
fn take_asked(state: &mut State) -> Vec<PendingConfirm> {
    let count = state
        .asked
        .take()
        .unwrap_or(0)
        .min(state.pending_conflicts.len());
    state.replace_since = None;
    state.pending_conflicts.drain(..count).collect()
}

fn confirm_conflicts(state: &mut State) {
    for mut pending in take_asked(state) {
        for file in &mut pending.files {
            file.replace = pending.keys.contains(&same_file_key(&file.name));
        }
        // Only the names shown in the window are replaced: a file with
        // another name that appeared meanwhile is skipped (review P9, m2).
        let task = WriteTask {
            generation: pending.generation,
            folder: pending.folder,
            files: pending.files,
            owners: pending.owners,
            skip_existing: true,
            cancel: Arc::clone(&state.write_cancel),
        };
        send_task(state, task);
    }
}

fn begin_write(state: &mut State, folder: PathBuf) {
    if state.phase != Phase::Finished || state.inflight_writes > 0 {
        return;
    }
    state.write_folder = Some(folder.clone());
    state.csv_state = CsvState::None;
    state.write_reported = false;
    state.final_message = None;
    let skip = state.skip;
    let mut files = Vec::new();
    let mut owners = Vec::new();
    for index in 0..state.entries.len() {
        if state.rows[index].dispatched || state.rows[index].memory_skipped {
            continue;
        }
        let Some(report) = state.rows[index].report.as_ref() else {
            continue;
        };
        if report.outputs.is_empty() && state.rows[index].planned.is_empty() {
            state.rows[index].statuses = Some(Vec::new());
            continue;
        }
        let planned_len = state.rows[index].planned.len();
        let taken = take_row_files(state, index);
        if taken.is_empty() {
            state.rows[index].statuses = Some(Vec::new());
            continue;
        }
        state.rows[index].dispatched = true;
        state.rows[index].statuses = None;
        for slot in 0..taken.len().min(planned_len) {
            owners.push((TaskTag::Row(index), slot));
        }
        files.extend(taken);
    }
    if !files.is_empty() {
        dispatch_write(state, &folder, files, owners, skip);
    }
}

fn maybe_finish_csv(state: &mut State) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    if state.write_folder.is_none()
        || state.phase != Phase::Finished
        || state.csv_state != CsvState::None
        || state.inflight_writes > 0
        || !state.pending_conflicts.is_empty()
    {
        return;
    }
    for row in &state.rows {
        if row.report.is_some() && row.statuses.is_none() {
            return;
        }
        if let Some(report) = &row.report
            && !report.outputs.is_empty()
        {
            return;
        }
    }
    let csv = csv_text(state);
    state.csv_state = CsvState::InFlight;
    let folder = state.write_folder.clone().unwrap_or_default();
    let owners = vec![(TaskTag::Csv, 0)];
    let files = vec![PendingFile {
        name: CSV_NAME.to_owned(),
        bytes: csv.into_bytes(),
        replace: false,
    }];
    dispatch_write(state, &folder, files, owners, false);
}

fn written_message(count: usize, folder: &std::path::Path) -> String {
    let folder = folder.display().to_string();
    if count == 1 {
        tr_args("convert.written_in_one", &[("folder", &folder)])
    } else {
        tr_args(
            "convert.written_in_many",
            &[("count", &count.to_string()), ("folder", &folder)],
        )
    }
}

fn report_written_once(state: &mut State, app: &mut RicuciApp) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let Some(folder) = state.write_folder.as_ref() else {
        return;
    };
    if state.write_reported
        || state.inflight_writes > 0
        || !state.pending_conflicts.is_empty()
        || !matches!(
            state.csv_state,
            CsvState::Done | CsvState::Failed | CsvState::Canceled
        )
    {
        return;
    }
    state.write_reported = true;
    let written: usize = state
        .rows
        .iter()
        .filter_map(|row| row.statuses.as_ref())
        .flatten()
        .filter(|status| **status == FileStatus::Written)
        .count();
    let failed = state
        .rows
        .iter()
        .filter_map(|row| row.statuses.as_ref())
        .flatten()
        .any(|status| *status == FileStatus::Failed);
    let csv_ok = state.csv_state == CsvState::Done;
    let message = written_message(written, folder);
    state.final_message = Some(message.clone());
    if failed || state.csv_state == CsvState::Failed {
        let error = tr_args("convert.write_error", &[("written", &written.to_string())]);
        app.show_notice(error, true);
    } else if state.csv_state == CsvState::Canceled {
        app.show_notice(tr("convert.csv_not_written").to_owned(), true);
    } else if csv_ok {
        app.show_notice(message, false);
    }
}

fn zip_error_text(error: &ZipError) -> String {
    match error {
        ZipError::TooManyEntries(count) => {
            tr_args("convert.zip_too_many", &[("count", &count.to_string())])
        }
        ZipError::OverBudget(_) => tr("convert.zip_over_budget").to_owned(),
        ZipError::TooLarge => tr("convert.zip_too_large").to_owned(),
    }
}

fn begin_zip(state: &mut State, app: &mut RicuciApp) {
    if state.phase != Phase::Finished
        || state.zip_run.is_some()
        || state.inflight_writes > 0
        || !state.pending_conflicts.is_empty()
    {
        return;
    }
    state.final_message = None;
    // Sum every size before compressing anything (review P9, G1).
    let sizes = state
        .rows
        .iter()
        .filter_map(|row| row.report.as_ref())
        .flat_map(|report| report.outputs.iter())
        .map(|output| output.bytes.len() as u64);
    if let Err(error) = check_zip_input(sizes, state.budget_limit) {
        app.show_notice(zip_error_text(&error), true);
        return;
    }
    state.zip_run = Some(ZipRun {
        builder: ZipBuilder::new(),
        row: 0,
        output: 0,
    });
}

/// Compresses one file per frame (review P9, m10). The outputs stay in the
/// rows: the user can ask for the ZIP again.
fn process_zip(state: &mut State, app: &mut RicuciApp, ctx: &egui::Context) {
    let Some(mut run) = state.zip_run.take() else {
        return;
    };
    while let Some(row) = state.rows.get(run.row) {
        let output = row
            .report
            .as_ref()
            .and_then(|report| report.outputs.get(run.output));
        let (Some(output), Some(name)) = (output, row.planned.get(run.output)) else {
            run.row += 1;
            run.output = 0;
            continue;
        };
        if let Err(error) = run.builder.add_entry(name, &output.bytes) {
            app.show_notice(zip_error_text(&error), true);
            return;
        }
        run.output += 1;
        ctx.request_repaint();
        state.zip_run = Some(run);
        return;
    }
    for row in &mut state.rows {
        if row.report.is_some() && row.statuses.is_none() {
            row.statuses = Some(vec![FileStatus::Written; row.planned.len()]);
        }
    }
    match run.builder.finish(&csv_text(state)) {
        Ok(bytes) => {
            let count: usize = state.rows.iter().map(|row| row.planned.len()).sum();
            app.save_zip(ctx, tr("convert.zip_name").to_owned(), bytes);
            let text = if count == 1 {
                tr("convert.zip_ready_one").to_owned()
            } else {
                tr_args("convert.zip_ready_many", &[("count", &count.to_string())])
            };
            state.final_message = Some(text.clone());
            app.show_notice(text, false);
        }
        Err(error) => app.show_notice(zip_error_text(&error), true),
    }
}

/// The report, with what happened to every file.
fn csv_text(state: &State) -> String {
    let rows: Vec<CsvReportRow<'_>> = state
        .rows
        .iter()
        .filter_map(|row| {
            Some(CsvReportRow {
                report: row.report.as_ref()?,
                names: &row.planned,
                statuses: row.statuses.as_deref().unwrap_or(&[]),
                memory_skipped: row.memory_skipped,
                disk_note: row.disk_note,
            })
        })
        .collect();
    report_csv_rows(&rows, &state.run_targets)
}

fn recognized_format(entry: &Input) -> Option<Format> {
    entry.format
}

fn file_size_text(entry: &Input) -> String {
    match entry.size {
        Some(bytes) => size_text(bytes),
        None => "—".to_owned(),
    }
}

fn size_text(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value < KB {
        tr_args("send.size_b", &[("n", &bytes.to_string())])
    } else if value < MB {
        tr_args("send.size_kb", &[("n", &format::number(value / KB, 1))])
    } else if value < GB {
        tr_args("send.size_mb", &[("n", &format::number(value / MB, 1))])
    } else {
        tr_args("send.size_gb", &[("n", &format::number(value / GB, 1))])
    }
}

fn hoops_text(machine: &MachineProfile) -> String {
    if machine.hoops.is_empty() {
        return tr("convert.machine_no_hoops").to_owned();
    }
    machine
        .hoops
        .iter()
        .map(|hoop| {
            tr_args(
                "convert.machine_hoop",
                &[
                    ("width", &format::length(hoop.width_mm)),
                    ("height", &format::length(hoop.height_mm)),
                ],
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn side_settings(
    ui: &mut Ui,
    palette: &Palette,
    state: &mut State,
    machines: &[MachineProfile],
    owned: &[u32],
    actions: &mut Vec<Action>,
) {
    widgets::caption(ui, palette, tr("convert.for"));
    ui.add_space(4.0);
    let modes = [
        (Mode::Machines, tr("convert.mode_machines")),
        (Mode::Formats, tr("convert.mode_formats")),
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (mode, label) in modes {
            let selected = state.mode == mode;
            if ui
                .add(theme::small_button(label).selected(selected))
                .accessible_name(label)
                .clicked()
            {
                state.mode = mode;
            }
        }
    });
    ui.add_space(8.0);
    match state.mode {
        Mode::Machines => {
            if machines.is_empty() {
                widgets::muted_text(ui, palette, tr("convert.no_machines"));
            } else {
                for machine in machines {
                    let on = state.machines.contains(&machine.id);
                    if machine_row(ui, palette, machine, on).clicked() {
                        if on {
                            state.machines.remove(&machine.id);
                        } else {
                            state.machines.insert(machine.id);
                        }
                    }
                }
            }
        }
        Mode::Formats => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                for format in WRITABLE {
                    let label = format_label(format);
                    let on = state.formats.contains(&format);
                    if ui
                        .add(theme::small_button(&label).selected(on))
                        .accessible_name(label.as_str())
                        .clicked()
                    {
                        if on {
                            state.formats.remove(&format);
                        } else {
                            state.formats.insert(format);
                        }
                    }
                }
            });
            ui.add_space(6.0);
            widgets::muted_text(ui, palette, tr("convert.formats_hint"));
        }
    }
    ui.add_space(14.0);
    widgets::caption(ui, palette, tr("convert.controls"));
    ui.add_space(2.0);
    if option_row(
        ui,
        palette,
        tr("convert.opt_fit"),
        tr("convert.opt_fit_hint"),
        state.fit,
        true,
    ) {
        state.fit = !state.fit;
    }
    let owned_available = !owned.is_empty();
    let owned_hint = if owned_available {
        tr("convert.opt_owned_hint")
    } else {
        tr("convert.opt_owned_empty")
    };
    if option_row(
        ui,
        palette,
        tr("convert.opt_owned"),
        owned_hint,
        state.use_owned && owned_available,
        owned_available,
    ) && owned_available
    {
        state.use_owned = !state.use_owned;
    }
    let desktop = cfg!(not(target_arch = "wasm32"));
    let skip_hint = if desktop {
        tr("convert.opt_skip_hint")
    } else {
        tr("convert.opt_skip_browser")
    };
    if option_row(
        ui,
        palette,
        tr("convert.opt_skip"),
        skip_hint,
        state.skip && desktop,
        desktop,
    ) && desktop
    {
        state.skip = !state.skip;
    }
    if desktop {
        ui.add_space(14.0);
        widgets::caption(ui, palette, tr("convert.destination"));
        ui.add_space(4.0);
        match &state.out_folder {
            Some(folder) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(folder.display().to_string())
                            .font(FontId::new(11.5, FontFamily::Monospace))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
            }
            None => widgets::muted_text(ui, palette, tr("convert.no_folder")),
        }
        let label = if state.out_folder.is_some() {
            tr("convert.change_folder")
        } else {
            tr("convert.choose_folder")
        };
        if ui
            .add(theme::small_button(label))
            .accessible_name(label)
            .clicked()
        {
            actions.push(Action::PickFolder(FolderPurpose::Output));
        }
    }
}

fn machine_row(
    ui: &mut Ui,
    palette: &Palette,
    machine: &MachineProfile,
    on: bool,
) -> egui::Response {
    let width = ui.available_width().max(120.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 52.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), palette.panel_solid);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, if on { palette.acc } else { palette.line }),
        StrokeKind::Inside,
    );
    let box_rect = Rect::from_min_size(
        egui::pos2(rect.left() + 12.0, rect.center().y - 9.0),
        Vec2::new(18.0, 18.0),
    );
    painter.rect_filled(
        box_rect,
        CornerRadius::same(5),
        if on {
            palette.ink
        } else {
            Color32::TRANSPARENT
        },
    );
    painter.rect_stroke(
        box_rect,
        CornerRadius::same(5),
        Stroke::new(1.5, if on { palette.ink } else { palette.ink2 }),
        StrokeKind::Inside,
    );
    if on {
        painter.line_segment(
            [
                egui::pos2(box_rect.left() + 4.0, box_rect.center().y),
                egui::pos2(box_rect.center().x - 1.0, box_rect.bottom() - 5.0),
            ],
            Stroke::new(2.0, palette.panel_solid),
        );
        painter.line_segment(
            [
                egui::pos2(box_rect.center().x - 1.0, box_rect.bottom() - 5.0),
                egui::pos2(box_rect.right() - 4.0, box_rect.top() + 5.0),
            ],
            Stroke::new(2.0, palette.panel_solid),
        );
    }
    let text_left = box_rect.right() + 10.0;
    painter.text(
        egui::pos2(text_left, rect.top() + 18.0),
        Align2::LEFT_CENTER,
        &machine.name,
        fonts::sans_medium(13.0),
        palette.ink,
    );
    let meta = tr_args(
        "convert.machine_meta",
        &[
            ("format", &format_label(machine.format)),
            ("hoops", &hoops_text(machine)),
        ],
    );
    painter.text(
        egui::pos2(text_left, rect.top() + 36.0),
        Align2::LEFT_CENTER,
        meta,
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(10),
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, machine.name.as_str()));
    response.accessible_name(machine.name.clone())
}

#[allow(clippy::too_many_arguments)]
fn option_row(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    hint: &str,
    checked: bool,
    enabled: bool,
) -> bool {
    let width = ui.available_width().max(160.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 52.0), Sense::click());
    let active = enabled && ui.is_enabled();
    let response = if active {
        response
    } else {
        response.on_hover_text(tr("props.disabled_control"))
    };
    let painter = ui.painter();
    let text_color = if active { palette.ink } else { palette.ink3 };
    painter.text(
        egui::pos2(rect.left(), rect.top() + 16.0),
        Align2::LEFT_CENTER,
        label,
        fonts::sans_medium(13.0),
        text_color,
    );
    painter.text(
        egui::pos2(rect.left(), rect.top() + 36.0),
        Align2::LEFT_CENTER,
        hint,
        FontId::new(11.0, FontFamily::Proportional),
        if active { palette.ink2 } else { palette.ink3 },
    );
    let track = Rect::from_center_size(
        egui::pos2(rect.right() - 18.0, rect.center().y),
        Vec2::new(34.0, 18.0),
    );
    let track_color = if !active {
        palette.line
    } else if checked {
        palette.acc
    } else {
        palette.line2
    };
    painter.rect_filled(track, CornerRadius::same(9), track_color);
    let knob_x = if checked {
        track.right() - 9.0
    } else {
        track.left() + 9.0
    };
    painter.circle_filled(
        egui::pos2(knob_x, track.center().y),
        6.0,
        if active {
            palette.panel_solid
        } else {
            palette.ink3
        },
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(8),
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, active, checked, label));
    active && response.clicked()
}

fn side_footer(
    ui: &mut Ui,
    palette: &Palette,
    state: &State,
    targets: &[Target],
    actions: &mut Vec<Action>,
) {
    if state.phase == Phase::Running {
        let total = state.entries.len().max(1);
        let done = state.rows.iter().filter(|row| row.report.is_some()).count();
        let width = ui.available_width().max(120.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(3), palette.line);
        let fraction = (done as f32 / total as f32).clamp(0.0, 1.0);
        if fraction > 0.0 {
            let fill =
                Rect::from_min_size(rect.min, Vec2::new(rect.width() * fraction, rect.height()));
            painter.rect_filled(fill, CornerRadius::same(3), palette.acc);
        }
        ui.add_space(6.0);
        let progress = tr_args(
            "convert.progress",
            &[
                ("done", &done.to_string()),
                ("total", &state.entries.len().to_string()),
            ],
        );
        ui.label(
            RichText::new(progress)
                .font(FontId::new(11.5, FontFamily::Monospace))
                .color(palette.ink2),
        );
        ui.add_space(4.0);
        let cancel = tr("convert.cancel");
        if ui
            .add(theme::button(cancel))
            .accessible_name(cancel)
            .clicked()
        {
            actions.push(Action::Cancel);
        }
        return;
    }
    if state.scanning {
        let text = tr("convert.scanning");
        ui.label(
            RichText::new(text)
                .font(FontId::new(11.5, FontFamily::Monospace))
                .color(palette.ink2),
        );
    } else if state.inflight_writes > 0 {
        let text = tr("convert.writing");
        ui.label(
            RichText::new(text)
                .font(FontId::new(11.5, FontFamily::Monospace))
                .color(palette.ink2),
        );
    } else if targets.is_empty() {
        let text = tr("convert.need_target");
        ui.label(
            RichText::new(text)
                .color(palette.warn)
                .font(fonts::sans_medium(12.0)),
        );
    } else {
        let args = [
            ("files", state.entries.len().to_string()),
            ("targets", targets.len().to_string()),
        ];
        let args = [
            (args[0].0, args[0].1.as_str()),
            (args[1].0, args[1].1.as_str()),
        ];
        let text = if targets.len() == 1 {
            tr_args("convert.out_summary_one", &args)
        } else {
            tr_args("convert.out_summary", &args)
        };
        ui.label(
            RichText::new(text)
                .font(FontId::new(11.5, FontFamily::Monospace))
                .color(palette.ink2),
        );
    }
    ui.add_space(4.0);
    let label = match state.phase {
        Phase::Finished => tr("convert.start_again").to_owned(),
        _ => tr_args(
            "convert.start",
            &[("files", &state.entries.len().to_string())],
        ),
    };
    let can_start = !state.entries.is_empty()
        && !targets.is_empty()
        && !state.scanning
        && state.inflight_writes == 0
        && state.zip_run.is_none();
    let response = ui.add_enabled(can_start, theme::button(label.as_str()));
    let response = response.accessible_name(label.as_str());
    if response.clicked() {
        actions.push(Action::Start);
    }
}

fn main_contents(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    drop_zone(ui, palette, state, actions);
    if state.phase == Phase::Idle {
        file_list(ui, palette, state, actions);
    } else {
        report_section(ui, palette, state, actions);
    }
}

fn drop_zone(ui: &mut Ui, palette: &Palette, state: &State, actions: &mut Vec<Action>) {
    let hovering = ui.ctx().input(|input| !input.raw.hovered_files.is_empty());
    Frame::NONE
        .fill(palette.panel)
        .stroke(Stroke::new(
            2.0,
            if hovering { palette.acc } else { palette.line2 },
        ))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::symmetric(20, 18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(44.0, 44.0), Sense::hover());
                ui.painter()
                    .rect_filled(icon_rect, CornerRadius::same(12), palette.bg2);
                ui.painter().text(
                    icon_rect.center(),
                    Align2::CENTER_CENTER,
                    "+",
                    FontId::new(24.0, FontFamily::Proportional),
                    palette.ink2,
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let title = if hovering {
                        tr("convert.drop_active")
                    } else {
                        tr("convert.drop_title")
                    };
                    ui.label(
                        RichText::new(title)
                            .font(fonts::sans_medium(14.0))
                            .color(palette.ink),
                    );
                    let formats: String = READABLE
                        .iter()
                        .map(|f| f.extension().to_uppercase())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let line = tr_args("convert.drop_formats", &[("formats", &formats)]);
                    ui.label(
                        RichText::new(line)
                            .font(FontId::new(11.0, FontFamily::Monospace))
                            .color(palette.ink3),
                    );
                });
                let pick = tr("convert.choose_files");
                if ui.add(theme::button(pick)).accessible_name(pick).clicked() {
                    actions.push(Action::PickFiles);
                }
                if cfg!(not(target_arch = "wasm32")) {
                    let folder = if state.scanning {
                        tr("convert.scanning")
                    } else {
                        tr("convert.choose_folder_source")
                    };
                    if ui
                        .add_enabled(!state.scanning, theme::button(folder))
                        .accessible_name(folder)
                        .clicked()
                    {
                        actions.push(Action::PickFolder(FolderPurpose::Source));
                    }
                }
            });
        });
}

fn file_list(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let count = tr_args(
            "convert.queue_count",
            &[("count", &state.entries.len().to_string())],
        );
        ui.label(
            RichText::new(count)
                .font(fonts::sans_medium(12.0))
                .color(palette.ink2),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let clear = tr("convert.remove_all");
            if ui
                .add_enabled(!state.entries.is_empty(), theme::small_button(clear))
                .accessible_name(clear)
                .clicked()
            {
                actions.push(Action::Clear);
            }
        });
    });
    if state.entries.is_empty() {
        widgets::muted_text(ui, palette, tr("convert.no_files"));
        return;
    }
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            table_head(
                ui,
                palette,
                &[
                    (FILE_COLS[0], tr("convert.csv_file")),
                    (FILE_COLS[1], tr("convert.col_format")),
                    (FILE_COLS[2], tr("convert.col_size")),
                    (FILE_COLS[3], ""),
                ],
            );
            ui.separator();
            ScrollArea::vertical()
                .id_salt("convert_files_scroll")
                .max_height(TABLE_MAX_HEIGHT)
                .auto_shrink([false, true])
                .show_rows(ui, FILE_ROW_HEIGHT, state.entries.len(), |ui, range| {
                    for index in range {
                        let Some(entry) = state.entries.get(index) else {
                            continue;
                        };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            cell_text(
                                ui,
                                FILE_COLS[0],
                                FILE_ROW_HEIGHT,
                                &entry.name,
                                FontId::new(12.5, FontFamily::Monospace),
                                palette.ink,
                            );
                            let format = recognized_format(entry)
                                .map_or_else(|| "—".to_owned(), |f| f.extension().to_uppercase());
                            cell_text(
                                ui,
                                FILE_COLS[1],
                                FILE_ROW_HEIGHT,
                                &format,
                                FontId::new(11.5, FontFamily::Monospace),
                                palette.ink2,
                            );
                            cell_text(
                                ui,
                                FILE_COLS[2],
                                FILE_ROW_HEIGHT,
                                &file_size_text(entry),
                                FontId::new(11.5, FontFamily::Monospace),
                                palette.ink2,
                            );
                            let remove = tr_args("convert.remove_named", &[("name", &entry.name)]);
                            if ui
                                .add_sized(
                                    [FILE_COLS[3], 28.0],
                                    theme::small_button(tr("convert.remove")),
                                )
                                .accessible_name(remove.as_str())
                                .clicked()
                            {
                                actions.push(Action::Remove(index));
                            }
                        });
                    }
                });
        });
}

fn table_head(ui: &mut Ui, palette: &Palette, cells: &[(f32, &str)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (width, text) in cells {
            ui.add_sized(
                [*width, 24.0],
                egui::Label::new(
                    RichText::new(*text)
                        .font(fonts::sans_medium(10.5))
                        .color(palette.ink2),
                )
                .truncate(),
            );
        }
    });
}

fn cell_text(
    ui: &mut Ui,
    width: f32,
    height: f32,
    text: &str,
    font: FontId,
    color: Color32,
) -> egui::Response {
    ui.add_sized(
        [width, height],
        egui::Label::new(RichText::new(text).font(font).color(color)).truncate(),
    )
}

fn row_outcome_text(row: &RowState) -> &'static str {
    if row.memory_skipped {
        return tr("convert.outcome_memory");
    }
    row.report
        .as_ref()
        .map_or("", |report| outcome_text(report.outcome))
}

fn row_matches_filter(row: &RowState, filter: Filter) -> bool {
    match filter {
        Filter::All => true,
        Filter::Memory => row.memory_skipped,
        Filter::Outcome(outcome) => {
            !row.memory_skipped
                && row
                    .report
                    .as_ref()
                    .is_some_and(|report| report.outcome == outcome)
        }
    }
}

fn report_section(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
        let all_count = state.rows.iter().filter(|row| row.report.is_some()).count();
        let all_label = tr_args("convert.filter_all", &[("count", &all_count.to_string())]);
        if ui
            .add(theme::small_button(all_label.as_str()).selected(state.filter == Filter::All))
            .accessible_name(all_label.as_str())
            .clicked()
        {
            state.filter = Filter::All;
        }
        for outcome in [
            Outcome::Done,
            Outcome::Changed,
            Outcome::PartlySkipped,
            Outcome::Unreadable,
            Outcome::NeedsSplit,
        ] {
            let count = state
                .rows
                .iter()
                .filter(|row| row_matches_filter(row, Filter::Outcome(outcome)))
                .count();
            let label = tr_args(
                "convert.filter_outcome",
                &[
                    ("label", outcome_text(outcome)),
                    ("count", &count.to_string()),
                ],
            );
            if ui
                .add(
                    theme::small_button(label.as_str())
                        .selected(state.filter == Filter::Outcome(outcome)),
                )
                .accessible_name(label.as_str())
                .clicked()
            {
                state.filter = Filter::Outcome(outcome);
            }
        }
        let memory_count = state.rows.iter().filter(|row| row.memory_skipped).count();
        if memory_count > 0 {
            let label = tr_args(
                "convert.filter_outcome",
                &[
                    ("label", tr("convert.outcome_memory")),
                    ("count", &memory_count.to_string()),
                ],
            );
            if ui
                .add(theme::small_button(label.as_str()).selected(state.filter == Filter::Memory))
                .accessible_name(label.as_str())
                .clicked()
            {
                state.filter = Filter::Memory;
            }
        }
    });
    totals_line(ui, palette, state);
    let rows: Vec<usize> = state
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            if row.report.is_none() {
                return (state.filter == Filter::All).then_some(index);
            }
            row_matches_filter(row, state.filter).then_some(index)
        })
        .collect();
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            if rows.is_empty() {
                widgets::muted_text(ui, palette, tr("convert.report_empty"));
                return;
            }
            table_head(
                ui,
                palette,
                &[
                    (REPORT_COLS[0], tr("convert.csv_file")),
                    (REPORT_COLS[1], tr("convert.col_from")),
                    (REPORT_COLS[2], tr("convert.col_measures")),
                    (REPORT_COLS[3], tr("convert.col_stitches")),
                    (REPORT_COLS[4], tr("convert.col_outcome")),
                    (REPORT_COLS[5], tr("convert.col_notes")),
                ],
            );
            ui.separator();
            ScrollArea::vertical()
                .id_salt("convert_report_scroll")
                .max_height(TABLE_MAX_HEIGHT)
                .auto_shrink([false, true])
                .show_rows(ui, REPORT_ROW_HEIGHT, rows.len(), |ui, range| {
                    for slot in range {
                        let Some(&index) = rows.get(slot) else {
                            continue;
                        };
                        let Some(entry) = state.entries.get(index) else {
                            continue;
                        };
                        let row = &state.rows[index];
                        match &row.report {
                            Some(report) => {
                                report_row(ui, palette, state, index, report, &entry.name)
                            }
                            None => pending_row(ui, palette, entry, state),
                        }
                    }
                });
        });
    if state.phase == Phase::Finished {
        done_card(ui, palette, state, actions);
    }
}

fn totals_line(ui: &mut Ui, palette: &Palette, state: &State) {
    let count_outcome = |outcome: Outcome| {
        state
            .rows
            .iter()
            .filter(|row| row_matches_filter(row, Filter::Outcome(outcome)))
            .count()
    };
    let written: usize = state
        .rows
        .iter()
        .filter_map(|row| row.statuses.as_ref())
        .flatten()
        .filter(|status| **status == FileStatus::Written)
        .count();
    let total = state.rows.iter().filter(|row| row.report.is_some()).count();
    let memory = state.rows.iter().filter(|row| row.memory_skipped).count();
    let text = tr_args(
        "convert.totals",
        &[
            ("total", &total.to_string()),
            ("written", &written.to_string()),
            ("changed", &count_outcome(Outcome::Changed).to_string()),
            ("partly", &count_outcome(Outcome::PartlySkipped).to_string()),
            (
                "unreadable",
                &count_outcome(Outcome::Unreadable).to_string(),
            ),
            ("split", &count_outcome(Outcome::NeedsSplit).to_string()),
            ("memory", &memory.to_string()),
        ],
    );
    ui.label(
        RichText::new(text)
            .font(FontId::new(11.5, FontFamily::Monospace))
            .color(palette.ink2),
    );
}

fn append_note(text: &mut String, note: &str) {
    if note.is_empty() {
        return;
    }
    if !text.is_empty() {
        text.push_str(" · ");
    }
    text.push_str(note);
}

fn row_notes(state: &State, index: usize) -> String {
    let row = &state.rows[index];
    let mut text = row
        .report
        .as_ref()
        .map_or_else(String::new, |report| notes_text(report, &state.run_targets));
    if let Some(note) = row.disk_note {
        append_note(&mut text, note);
    }
    if row.memory_skipped {
        append_note(&mut text, tr("convert.note_memory_limit"));
    }
    if let Some(statuses) = &row.statuses {
        let names_for = |status: FileStatus| -> String {
            row.planned
                .iter()
                .zip(statuses.iter())
                .filter(|(_, actual)| **actual == status)
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let written = names_for(FileStatus::Written);
        if !written.is_empty() {
            let note = tr_args("convert.note_written_names", &[("names", &written)]);
            append_note(&mut text, &note);
        }
        let skipped = names_for(FileStatus::SkippedExists);
        if !skipped.is_empty() {
            let note = tr_args("convert.note_skipped_names", &[("names", &skipped)]);
            append_note(&mut text, &note);
        }
        let failed = names_for(FileStatus::Failed);
        if !failed.is_empty() {
            let note = tr_args("convert.note_failed_names", &[("names", &failed)]);
            append_note(&mut text, &note);
        }
        let canceled = names_for(FileStatus::Canceled);
        if !canceled.is_empty() {
            let note = tr_args("convert.note_canceled_names", &[("names", &canceled)]);
            append_note(&mut text, &note);
        }
    }
    text
}

fn report_row(
    ui: &mut Ui,
    palette: &Palette,
    state: &State,
    index: usize,
    report: &FileReport,
    fallback_name: &str,
) {
    let row = &state.rows[index];
    let name = if report.name.is_empty() {
        fallback_name
    } else {
        report.name.as_str()
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        cell_text(
            ui,
            REPORT_COLS[0],
            REPORT_ROW_HEIGHT,
            name,
            FontId::new(12.5, FontFamily::Monospace),
            palette.ink,
        );
        let from = report
            .from
            .map_or_else(|| "—".to_owned(), |f| f.extension().to_uppercase());
        cell_text(
            ui,
            REPORT_COLS[1],
            REPORT_ROW_HEIGHT,
            &from,
            FontId::new(12.5, FontFamily::Monospace),
            palette.ink2,
        );
        let size = match report.size {
            Some((width, height)) => tr_args(
                "convert.csv_size_value",
                &[
                    ("width", &format::length(f64::from(width) / 10.0)),
                    ("height", &format::length(f64::from(height) / 10.0)),
                ],
            ),
            None => "—".to_owned(),
        };
        cell_text(
            ui,
            REPORT_COLS[2],
            REPORT_ROW_HEIGHT,
            &size,
            FontId::new(11.5, FontFamily::Monospace),
            palette.ink2,
        );
        let stitches = if report.size.is_some() {
            format::count(report.stitches)
        } else {
            "—".to_owned()
        };
        cell_text(
            ui,
            REPORT_COLS[3],
            REPORT_ROW_HEIGHT,
            &stitches,
            FontId::new(11.5, FontFamily::Monospace),
            palette.ink2,
        );
        let outcome_label = row_outcome_text(row);
        let color = if row.memory_skipped {
            palette.warn
        } else {
            match report.outcome {
                Outcome::Done => palette.ok,
                Outcome::Unreadable => palette.err,
                Outcome::Changed | Outcome::PartlySkipped | Outcome::NeedsSplit => palette.warn,
            }
        };
        cell_text(
            ui,
            REPORT_COLS[4],
            REPORT_ROW_HEIGHT,
            outcome_label,
            fonts::sans_medium(12.0),
            color,
        );
        let notes = row_notes(state, index);
        let notes = if notes.is_empty() {
            "—".to_owned()
        } else {
            notes
        };
        ui.add_sized(
            [REPORT_COLS[5], REPORT_ROW_HEIGHT],
            egui::Label::new(
                RichText::new(notes.as_str())
                    .font(FontId::new(11.5, FontFamily::Proportional))
                    .color(palette.ink2),
            )
            .wrap(),
        );
    });
}

fn pending_row(ui: &mut Ui, palette: &Palette, entry: &Input, state: &State) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        cell_text(
            ui,
            REPORT_COLS[0],
            REPORT_ROW_HEIGHT,
            &entry.name,
            FontId::new(12.5, FontFamily::Monospace),
            palette.ink,
        );
        let from = recognized_format(entry)
            .map_or_else(|| "—".to_owned(), |f| f.extension().to_uppercase());
        cell_text(
            ui,
            REPORT_COLS[1],
            REPORT_ROW_HEIGHT,
            &from,
            FontId::new(11.5, FontFamily::Monospace),
            palette.ink2,
        );
        cell_text(
            ui,
            REPORT_COLS[2],
            REPORT_ROW_HEIGHT,
            &file_size_text(entry),
            FontId::new(11.5, FontFamily::Monospace),
            palette.ink2,
        );
        cell_text(
            ui,
            REPORT_COLS[3],
            REPORT_ROW_HEIGHT,
            "",
            FontId::new(11.5, FontFamily::Monospace),
            palette.ink2,
        );
        let (text, color) = if state.phase == Phase::Finished && state.cancelled {
            (tr("convert.status_cancelled"), palette.ink2)
        } else {
            (tr("convert.status_pending"), palette.ink3)
        };
        cell_text(
            ui,
            REPORT_COLS[4],
            REPORT_ROW_HEIGHT,
            text,
            fonts::sans_medium(12.0),
            color,
        );
        cell_text(
            ui,
            REPORT_COLS[5],
            REPORT_ROW_HEIGHT,
            "",
            FontId::new(11.5, FontFamily::Proportional),
            palette.ink2,
        );
    });
}

fn done_card(ui: &mut Ui, palette: &Palette, state: &State, actions: &mut Vec<Action>) {
    let has_reports = state.rows.iter().any(|row| row.report.is_some());
    let busy =
        state.inflight_writes > 0 || state.zip_run.is_some() || !state.pending_conflicts.is_empty();
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if let Some(message) = &state.final_message {
                    ui.label(
                        RichText::new(tr("convert.outcome_done"))
                            .font(fonts::sans_medium(12.0))
                            .color(palette.ok),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(message)
                                .font(fonts::sans_medium(13.5))
                                .color(palette.ink),
                        )
                        .wrap(),
                    );
                }
                if state.inflight_writes > 0 {
                    let text = tr("convert.writing");
                    ui.label(
                        RichText::new(text)
                            .font(FontId::new(11.5, FontFamily::Monospace))
                            .color(palette.ink2),
                    );
                }
                if cfg!(not(target_arch = "wasm32")) {
                    let write = tr("convert.write_folder");
                    let enabled = has_reports && !busy && state.write_folder.is_none();
                    if ui
                        .add_enabled(enabled, theme::button(write))
                        .accessible_name(write)
                        .clicked()
                    {
                        actions.push(Action::WriteFolder);
                    }
                } else {
                    let zip = tr("convert.zip");
                    let enabled = has_reports && !busy;
                    if ui
                        .add_enabled(enabled, theme::button(zip))
                        .accessible_name(zip)
                        .clicked()
                    {
                        actions.push(Action::SaveZip);
                    }
                }
            });
        });
}

fn modal(
    ctx: &egui::Context,
    palette: &Palette,
    state: &mut State,
    frame: u64,
    actions: &mut Vec<Action>,
) {
    if state.pending_conflicts.is_empty() {
        return;
    }
    // One window for all the files that clash, not one for each input file:
    // it waits for the end of the writes, or for the memory to fill up.
    let settled =
        state.phase == Phase::Finished && state.inflight_writes <= state.pending_conflicts.len();
    if state.asked.is_none() && !settled && !over_half_budget(state) {
        return;
    }
    let asked = *state.asked.get_or_insert(state.pending_conflicts.len());
    let first_frame = match state.replace_since {
        Some(since) => since == frame,
        None => {
            state.replace_since = Some(frame);
            true
        }
    };
    let names = state
        .pending_conflicts
        .iter()
        .take(asked)
        .flat_map(|pending| pending.names.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    let mut choice: Option<bool> = None;
    let modal = egui::Modal::new(egui::Id::unique("convert_replace_modal"))
        .backdrop_color(Color32::from_black_alpha(90))
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line2))
                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                .inner_margin(Margin::same(20)),
        )
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.add(egui::Label::new(
                RichText::new(tr("convert.replace_title"))
                    .font(fonts::sans_medium(16.0))
                    .color(palette.ink),
            ));
            ui.add_space(8.0);
            ScrollArea::vertical()
                .id_salt("convert_replace_names")
                .max_height(REPLACE_LIST_HEIGHT)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(names.as_str())
                                .font(FontId::new(11.5, FontFamily::Monospace))
                                .color(palette.ink2),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    RichText::new(tr("convert.replace_body"))
                        .font(FontId::new(12.5, FontFamily::Proportional))
                        .color(palette.ink2),
                )
                .wrap(),
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let replace = tr("convert.replace");
                if ui
                    .add(theme::button(replace))
                    .accessible_name(replace)
                    .clicked()
                {
                    choice = Some(true);
                }
                let cancel = tr("convert.cancel");
                if ui
                    .add(theme::button(cancel))
                    .accessible_name(cancel)
                    .clicked()
                {
                    choice = Some(false);
                }
            });
        });
    match choice {
        Some(true) => actions.push(Action::ConfirmReplace),
        Some(false) => actions.push(Action::CancelReplace),
        None if !first_frame && modal.should_close() => actions.push(Action::CancelReplace),
        None => {}
    }
}

/// Tests of the helpers of the page.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_hoops_become_tenths_of_a_millimetre() {
        let hoop = owned_hoop(&crate::machines::OwnedHoop {
            width_mm: 130.0,
            height_mm: 180.5,
            name: " grande ".into(),
        });
        assert_eq!(hoop.width, 1300);
        assert_eq!(hoop.height, 1805);
        assert_eq!(hoop.name.as_deref(), Some("grande"));
    }

    #[test]
    fn the_size_is_written_in_italian_units() {
        assert_eq!(size_text(900), "900 B");
        assert!(size_text(2048).contains("KB"));
    }

    #[test]
    fn a_new_scan_request_cancels_the_old_scan_and_waits_for_it() {
        let mut app = RicuciApp::new(
            &egui::Context::default(),
            crate::app::StartOptions::default(),
            None,
        );
        let ctx = egui::Context::default();
        let mut state = State::fresh();
        let cancel = Arc::new(AtomicBool::new(false));
        state.scanning = true;
        state.scan_cancel = Some(Arc::clone(&cancel));
        state.scan_id = 7;
        request_scan(
            &mut state,
            &mut app,
            &ctx,
            ScanRequest::Folder(PathBuf::from("nuova")),
        );
        assert!(
            cancel.load(Ordering::Relaxed),
            "the old scan is asked to stop"
        );
        assert!(state.scanning, "one scan at a time");
        assert!(state.pending_scan.is_some(), "the new scan waits");
        assert_eq!(state.scan_id, 7, "no second thread started meanwhile");
    }

    #[test]
    fn budget_refuses_over_the_limit() {
        assert!(exceeds_budget(0, 10, 5));
        assert!(!exceeds_budget(0, 5, 5));
        assert!(exceeds_budget(u64::MAX, 1, 5));
        let limit = MAX_OUTPUT_BYTES;
        assert!(limit >= 256 * 1024 * 1024);
    }

    fn test_app() -> RicuciApp {
        RicuciApp::new(
            &egui::Context::default(),
            crate::app::StartOptions::default(),
            None,
        )
    }

    fn report_of(name: &str, bytes: usize) -> FileReport {
        FileReport {
            name: name.into(),
            from: Some(Format::Dst),
            size: Some((10, 10)),
            stitches: 2,
            outcome: Outcome::Done,
            notes: Vec::new(),
            outputs: vec![ricuci_formats::batch::Output {
                target: 0,
                format: Format::Dst,
                hoop: None,
                scale_percent: 100,
                bytes: vec![0_u8; bytes],
            }],
        }
    }

    /// A conversion of `count` files that all wait for their job.
    fn running(count: usize, budget: u64) -> State {
        let mut state = State::fresh();
        for index in 0..count {
            state.entries.push(Input::from_picked(PickedFile {
                name: format!("f{index}.dst"),
                bytes: Ok(vec![1]),
                path: None,
            }));
            state.rows.push(RowState::default());
            state.arrived.push(None);
            state.submitted.push(Some(index as JobId + 1));
        }
        state.run_targets = vec![Target::Format(Format::Dst)];
        state.next_submit = count;
        state.budget_limit = budget;
        state.phase = Phase::Running;
        state
    }

    #[test]
    fn a_report_over_budget_is_skipped_and_the_work_left_is_cancelled() {
        let mut app = test_app();
        let mut state = running(4, 10);
        // The third ends first: it waits for the others, and already counts.
        arrive(&mut state, &mut app, 2, report_of("f2.dst", 6));
        flush_ready(&mut state);
        assert_eq!(state.held_output_bytes, 6);
        assert!(state.rows[2].report.is_none());
        // The second does not fit: the first and the last are cancelled.
        arrive(&mut state, &mut app, 1, report_of("f1.dst", 5));
        flush_ready(&mut state);
        assert_eq!(state.phase, Phase::Finished);
        assert_eq!(state.held_output_bytes, 6);
        assert!(state.submitted.iter().skip(3).all(Option::is_none));
        let skipped: Vec<bool> = state.rows.iter().map(|row| row.memory_skipped).collect();
        assert_eq!(skipped, [true, true, false, true]);
        assert_eq!(state.rows[2].planned, ["f2_dst.dst"]);
        for index in [0, 1, 3] {
            let row = &state.rows[index];
            assert!(row.report.as_ref().unwrap().outputs.is_empty());
            assert_eq!(row_outcome_text(row), tr("convert.outcome_memory"));
            assert!(row_matches_filter(row, Filter::Memory));
            assert!(!row_matches_filter(row, Filter::Outcome(Outcome::Done)));
        }
    }

    #[test]
    fn cancel_keeps_a_file_that_waited_for_a_slower_one() {
        let mut app = test_app();
        let mut state = running(3, 100);
        arrive(&mut state, &mut app, 1, report_of("f1.dst", 6));
        cancel_running(&mut state, &mut app);
        assert_eq!(state.phase, Phase::Finished);
        assert!(state.rows[0].report.is_none());
        assert_eq!(state.rows[1].planned, ["f1_dst.dst"]);
        assert!(state.rows[2].report.is_none());
    }

    #[test]
    fn the_list_has_one_budget_for_every_choice() {
        let mut app = test_app();
        let mut state = State::fresh();
        state.input_limit = 10;
        for name in ["a.dst", "b.dst", "c.dst"] {
            let file = PickedFile {
                name: name.into(),
                bytes: Ok(vec![0; 4]),
                path: None,
            };
            append_picked(&mut state, &mut app, vec![file]);
        }
        let errors: Vec<Option<FileError>> = state.entries.iter().map(|e| e.error).collect();
        assert_eq!(errors, [None, None, Some(FileError::TooLarge)]);
    }

    #[test]
    fn few_files_are_in_flight_together() {
        let mut app = test_app();
        app.jobs.start_without_worker(&egui::Context::default());
        let count = MAX_IN_FLIGHT + 5;
        let mut state = running(count, 100);
        state.submitted.fill(None);
        state.next_submit = 0;
        pump_jobs(&mut state, &mut app);
        assert_eq!(state.next_submit, MAX_IN_FLIGHT);
        // The files without a path keep their bytes for a second conversion.
        assert!(state.entries.iter().all(|entry| entry.held() == 1));
    }

    #[test]
    fn the_zip_takes_one_file_per_frame_and_keeps_the_outputs() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        let mut state = running(2, 100);
        for index in 0..2 {
            let name = format!("f{index}.dst");
            arrive(&mut state, &mut app, index, report_of(&name, 6));
        }
        flush_ready(&mut state);
        begin_zip(&mut state, &mut app);
        process_zip(&mut state, &mut app, &ctx);
        let run = state.zip_run.as_ref().unwrap();
        assert_eq!((run.row, run.output), (0, 1));
        assert_eq!(output_bytes(state.rows[0].report.as_ref().unwrap()), 6);
        // Over the budget it does not start.
        state.zip_run = None;
        state.budget_limit = 11;
        begin_zip(&mut state, &mut app);
        assert!(state.zip_run.is_none());
    }
}
