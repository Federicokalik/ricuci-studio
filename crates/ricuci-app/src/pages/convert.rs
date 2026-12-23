// SPDX-License-Identifier: AGPL-3.0-or-later

//! Batch conversion (mockup Converti.dc.html, ADR 0027): files and folders,
//! destinations, options, one job per file, report with filters, writing into
//! a folder (desktop) or one ZIP (browser).

mod scan;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Rect,
    RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use ricuci_formats::batch::{FileReport, Note, Options, Outcome, Target};
use ricuci_formats::{Format, Hoop, READABLE, ReadError, WRITABLE};
use ricuci_jobs::{Job, JobOutput};

use crate::app::RicuciApp;
use crate::convert::{
    Named, WriteFolderError, ZipError, notes_text, outcome_text, output_files, report_csv,
    zip_checked,
};
use crate::files::{FileError, MAX_PICKED_FILES, PickedFile, format_label};
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::jobs::{JobId, Key};
use crate::machines::MachineProfile;
use crate::pages::Page;
use crate::panels::widgets;
use crate::theme::{self, Palette};

use scan::Scanned;

const SIDE_WIDTH: f32 = 380.0;
const FOOTER_HEIGHT: f32 = 138.0;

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
    Write,
}

struct ReplacePending {
    folder: PathBuf,
    names: Vec<String>,
}

/// Persistent state of the page between frames.
struct State {
    last_frame: u64,
    entries: Vec<PickedFile>,
    mode: Mode,
    machines: BTreeSet<u64>,
    formats: BTreeSet<Format>,
    check: bool,
    fit: bool,
    use_owned: bool,
    skip: bool,
    out_folder: Option<PathBuf>,
    folder_request: Option<FolderPurpose>,
    scan_rx: Option<Receiver<Scanned>>,
    scan_id: u64,
    scanning: bool,
    phase: Phase,
    run_targets: Vec<Target>,
    reports: Vec<Option<FileReport>>,
    submitted: Vec<Option<JobId>>,
    cancelled: bool,
    filter: Option<Outcome>,
    final_message: Option<String>,
    pending_replace: Option<ReplacePending>,
    replace_since: Option<u64>,
}

impl State {
    fn fresh() -> Self {
        Self {
            last_frame: 0,
            entries: Vec::new(),
            mode: Mode::Machines,
            machines: BTreeSet::new(),
            formats: BTreeSet::new(),
            check: true,
            fit: true,
            use_owned: true,
            skip: false,
            out_folder: None,
            folder_request: None,
            scan_rx: None,
            scan_id: 0,
            scanning: false,
            phase: Phase::Idle,
            run_targets: Vec::new(),
            reports: Vec::new(),
            submitted: Vec::new(),
            cancelled: false,
            filter: None,
            final_message: None,
            pending_replace: None,
            replace_since: None,
        }
    }

    fn reset_conversion(&mut self) {
        self.phase = Phase::Idle;
        self.run_targets.clear();
        self.reports.clear();
        self.submitted.clear();
        self.cancelled = false;
        self.filter = None;
        self.final_message = None;
        self.pending_replace = None;
        self.replace_since = None;
    }

    fn done_count(&self) -> usize {
        self.reports.iter().filter(|r| r.is_some()).count()
    }

    fn collected(&self) -> Vec<FileReport> {
        self.reports.iter().flatten().cloned().collect()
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
    Replace,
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
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        *state = State::fresh();
    }
    state.last_frame = frame;

    if let Some(files) = app.picked_files.take() {
        append_picked(state, app, files);
    }
    if let Some(folder) = app.picked_folder.take() {
        handle_folder_picked(state, app, &ctx, folder);
    }
    poll_scan(state, app);
    handle_dropped(&ctx, state, app);
    poll_jobs(state, app);

    let machines = app.machines.machines().to_vec();
    let owned = app.library.owned_colors();
    let targets = state.targets(&machines);

    if state.phase == Phase::Running || state.scanning {
        ctx.request_repaint();
    }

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
        if state.pending_replace.is_some() {
            state.pending_replace = None;
            state.replace_since = None;
        } else {
            cancel_all(state, app);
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
            Action::PickFolder(purpose) => {
                state.folder_request = Some(purpose);
                app.pick_folder(&ctx);
            }
            Action::Remove(index) => {
                if state.phase == Phase::Idle && index < state.entries.len() {
                    state.entries.remove(index);
                    state.reset_conversion();
                }
            }
            Action::Clear => {
                if state.phase == Phase::Idle {
                    state.entries.clear();
                    state.reset_conversion();
                }
            }
            Action::Start => start(state, app),
            Action::Cancel => cancel_running(state, app),
            Action::WriteFolder => {
                if let Some(folder) = state.out_folder.clone() {
                    attempt_write(state, app, &folder, false);
                } else {
                    state.folder_request = Some(FolderPurpose::Write);
                    app.pick_folder(&ctx);
                }
            }
            Action::SaveZip => save_zip(state, app, &ctx),
            Action::Replace => {
                if let Some(pending) = state.pending_replace.take() {
                    state.replace_since = None;
                    attempt_write(state, app, &pending.folder, true);
                }
            }
            Action::CancelReplace => {
                state.pending_replace = None;
                state.replace_since = None;
            }
        }
    }

    ctx.data_mut(|data| data.insert_temp(id, Arc::clone(&holder)));
}

fn append_picked(state: &mut State, app: &mut RicuciApp, files: Vec<PickedFile>) {
    if state.phase != Phase::Idle {
        state.reset_conversion();
    }
    let room = MAX_PICKED_FILES.saturating_sub(state.entries.len());
    let mut incoming = files;
    if incoming.len() > room {
        let max = MAX_PICKED_FILES.to_string();
        let text = tr_args("convert.limit_files", &[("max", &max)]);
        app.show_notice(text, true);
        incoming.truncate(room);
    }
    state.entries.extend(incoming);
}

fn handle_folder_picked(
    state: &mut State,
    app: &mut RicuciApp,
    ctx: &egui::Context,
    folder: PathBuf,
) {
    match state.folder_request.take() {
        Some(FolderPurpose::Source) => start_folder_scan(state, app, ctx, folder),
        Some(FolderPurpose::Output) => state.out_folder = Some(folder),
        Some(FolderPurpose::Write) => {
            state.out_folder = Some(folder.clone());
            attempt_write(state, app, &folder, false);
        }
        None => {
            if state.phase == Phase::Finished {
                state.out_folder = Some(folder.clone());
                attempt_write(state, app, &folder, false);
            } else {
                state.out_folder = Some(folder);
            }
        }
    }
}

fn start_folder_scan(state: &mut State, app: &mut RicuciApp, ctx: &egui::Context, root: PathBuf) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        state.scan_id = state.scan_id.wrapping_add(1);
        let (tx, rx) = mpsc::channel();
        if scan::spawn_folder(root, state.scan_id, tx) {
            state.scan_rx = Some(rx);
            state.scanning = true;
            ctx.request_repaint();
        } else {
            state.scan_rx = None;
            state.scanning = false;
            app.show_notice(tr("convert.folder_error").to_owned(), true);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (state, app, ctx, root);
    }
}

fn poll_scan(state: &mut State, app: &mut RicuciApp) {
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
        state.scanning = false;
        if scanned.id == state.scan_id {
            if scanned.truncated {
                let max = MAX_PICKED_FILES.to_string();
                let text = tr_args("convert.limit_files", &[("max", &max)]);
                app.show_notice(text, true);
            }
            let empty = scanned.files.is_empty();
            append_picked(state, app, scanned.files);
            if empty {
                app.show_notice(tr("convert.folder_empty").to_owned(), false);
            }
        }
    } else if disconnected {
        state.scan_rx = None;
        state.scanning = false;
    }
}

fn handle_dropped(ctx: &egui::Context, state: &mut State, _app: &mut RicuciApp) {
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
        state.scan_id = state.scan_id.wrapping_add(1);
        let (tx, rx) = mpsc::channel();
        scan::spawn_paths(paths, state.scan_id, tx);
        state.scan_rx = Some(rx);
        state.scanning = true;
        ctx.request_repaint();
    }
    #[cfg(target_arch = "wasm32")]
    {
        state.scan_id = state.scan_id.wrapping_add(1);
        let (tx, rx) = mpsc::channel();
        scan::spawn_dropped_web(dropped, state.scan_id, tx);
        state.scan_rx = Some(rx);
        state.scanning = true;
        ctx.request_repaint();
    }
}

fn start(state: &mut State, app: &mut RicuciApp) {
    let machines = app.machines.machines().to_vec();
    let targets = state.targets(&machines);
    if targets.is_empty() || state.entries.is_empty() || state.phase == Phase::Running {
        return;
    }
    let owned = app.library.owned_colors();
    let options = Options {
        check: state.check,
        fit: state.fit,
        owned_threads: if state.use_owned && !owned.is_empty() {
            Some(owned)
        } else {
            None
        },
        label: None,
    };
    state.run_targets = targets;
    state.reports = vec![None; state.entries.len()];
    state.submitted = vec![None; state.entries.len()];
    state.cancelled = false;
    state.filter = None;
    state.final_message = None;
    state.pending_replace = None;
    state.replace_since = None;
    state.phase = Phase::Running;
    for (index, entry) in state.entries.iter().enumerate() {
        match &entry.bytes {
            Ok(bytes) => {
                let job = Job::Convert {
                    bytes: bytes.clone(),
                    name: entry.name.clone(),
                    targets: state.run_targets.clone(),
                    options: options.clone(),
                };
                let id = app.jobs.submit(Key::File(index as u64), job);
                state.submitted[index] = Some(id);
            }
            Err(error) => {
                state.reports[index] = Some(unreadable_report(&entry.name, *error));
            }
        }
    }
    if state.done_count() == state.entries.len() {
        state.phase = Phase::Finished;
    }
}

fn unreadable_report(name: &str, error: FileError) -> FileReport {
    let read = match error {
        FileError::TooLarge => ReadError::TooLarge,
        FileError::DiskRead | FileError::DiskWrite => ReadError::BadSignature,
    };
    FileReport {
        name: name.to_owned(),
        from: Format::from_name(name),
        size: None,
        stitches: 0,
        outcome: Outcome::Unreadable,
        notes: vec![Note::Read(read)],
        outputs: Vec::new(),
    }
}

fn poll_jobs(state: &mut State, app: &mut RicuciApp) {
    if state.phase != Phase::Running {
        return;
    }
    let mut remaining = 0_usize;
    for index in 0..state.entries.len() {
        if state.reports[index].is_none()
            && let Some(expected) = state.submitted[index]
            && let Some((id, output)) = app.jobs.take(Key::File(index as u64))
            && id == expected
        {
            state.submitted[index] = None;
            match output {
                JobOutput::Converted(report) => state.reports[index] = Some(report),
                JobOutput::Cancelled => {}
                JobOutput::Failed(error) => {
                    log::error!(
                        "conversion of {} failed: {error}",
                        state.entries[index].name
                    );
                    state.reports[index] = Some(unreadable_report(
                        &state.entries[index].name,
                        FileError::DiskRead,
                    ));
                }
                other => {
                    log::error!("conversion gave no report: {other:?}");
                }
            }
        }
        if state.reports[index].is_none() && state.submitted[index].is_some() {
            remaining += 1;
        }
    }
    if remaining == 0 {
        state.phase = Phase::Finished;
    }
}

fn cancel_running(state: &mut State, app: &mut RicuciApp) {
    if state.phase != Phase::Running {
        return;
    }
    for index in 0..state.entries.len() {
        if state.reports[index].is_none() && state.submitted[index].is_some() {
            app.jobs.cancel(Key::File(index as u64));
            state.submitted[index] = None;
        }
    }
    state.cancelled = true;
    state.phase = Phase::Finished;
}

fn cancel_all(state: &mut State, app: &mut RicuciApp) {
    if state.phase == Phase::Running {
        cancel_running(state, app);
    }
    for index in 0..state.entries.len() {
        if let Some(id) = state.submitted.get(index).copied().flatten() {
            let _ = id;
            app.jobs.cancel(Key::File(index as u64));
        }
    }
}

fn bundle(state: &State) -> (Vec<Named>, String) {
    let reports = state.collected();
    let files = output_files(&reports, &state.run_targets);
    let csv = report_csv(&reports, &state.run_targets);
    (files, csv)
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

fn attempt_write(state: &mut State, app: &mut RicuciApp, folder: &std::path::Path, replace: bool) {
    let (files, csv) = bundle(state);
    let mut all = files;
    all.push(Named {
        name: "rapporto.csv".into(),
        bytes: csv.into_bytes(),
    });
    if !replace && state.skip {
        loop {
            match crate::convert::write_folder(&all, folder, false) {
                Ok(written) => {
                    let count = written
                        .iter()
                        .filter(|n| n.as_str() != "rapporto.csv")
                        .count();
                    finish_write(state, app, folder, count);
                    return;
                }
                Err(WriteFolderError::Exists(names)) => {
                    let before = all.len();
                    all.retain(|file| !names.contains(&file.name));
                    if all.len() == before || all.is_empty() {
                        finish_write(state, app, folder, 0);
                        return;
                    }
                }
                Err(WriteFolderError::Write(written)) => {
                    write_failed(
                        state,
                        app,
                        written
                            .iter()
                            .filter(|n| n.as_str() != "rapporto.csv")
                            .count(),
                    );
                    return;
                }
            }
        }
    }
    match crate::convert::write_folder(&all, folder, replace) {
        Ok(written) => {
            let count = written
                .iter()
                .filter(|n| n.as_str() != "rapporto.csv")
                .count();
            finish_write(state, app, folder, count);
        }
        Err(WriteFolderError::Exists(names)) => {
            state.pending_replace = Some(ReplacePending {
                folder: folder.to_path_buf(),
                names,
            });
            state.replace_since = None;
        }
        Err(WriteFolderError::Write(written)) => {
            write_failed(
                state,
                app,
                written
                    .iter()
                    .filter(|n| n.as_str() != "rapporto.csv")
                    .count(),
            );
        }
    }
}

fn finish_write(state: &mut State, app: &mut RicuciApp, folder: &std::path::Path, count: usize) {
    let text = written_message(count, folder);
    state.final_message = Some(text.clone());
    app.show_notice(text, false);
}

fn write_failed(state: &mut State, app: &mut RicuciApp, written: usize) {
    let text = tr_args("convert.write_error", &[("written", &written.to_string())]);
    state.final_message = None;
    app.show_notice(text, true);
}

fn save_zip(state: &mut State, app: &mut RicuciApp, ctx: &egui::Context) {
    let (files, csv) = bundle(state);
    let count = files.len();
    match zip_checked(&files, &csv) {
        Ok(bytes) => {
            let name = tr("convert.zip_name").to_owned();
            app.save_zip(ctx, name, bytes);
            let text = if count == 1 {
                tr_args("convert.zip_ready_one", &[])
            } else {
                tr_args("convert.zip_ready_many", &[("count", &count.to_string())])
            };
            state.final_message = Some(text.clone());
            app.show_notice(text, false);
        }
        Err(error) => {
            let text = match error {
                ZipError::TooManyEntries(count) => {
                    tr_args("convert.zip_too_many", &[("count", &count.to_string())])
                }
                ZipError::TooLarge => tr("convert.zip_too_large").to_owned(),
            };
            app.show_notice(text, true);
        }
    }
}

fn recognized_format(entry: &PickedFile) -> Option<Format> {
    match &entry.bytes {
        Ok(bytes) => ricuci_formats::detect(bytes).or_else(|| Format::from_name(&entry.name)),
        Err(_) => Format::from_name(&entry.name),
    }
}

fn file_size_text(entry: &PickedFile) -> String {
    match &entry.bytes {
        Ok(bytes) => size_text(bytes.len() as u64),
        Err(_) => "—".to_owned(),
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
        tr("convert.opt_check"),
        tr("convert.opt_check_hint"),
        state.check,
        true,
    ) {
        state.check = !state.check;
    }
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
        let done = state.done_count();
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
    } else if targets.is_empty() {
        let text = tr("convert.need_target");
        ui.label(
            RichText::new(text)
                .color(palette.warn)
                .font(fonts::sans_medium(12.0)),
        );
    } else {
        let text = tr_args(
            "convert.out_summary",
            &[
                ("files", &state.entries.len().to_string()),
                ("targets", &targets.len().to_string()),
            ],
        );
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
    let enabled = !state.entries.is_empty() && !targets.is_empty() && !state.scanning;
    let response = ui.add_enabled(enabled, theme::button(label.as_str()));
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

const FILE_ROW_HEIGHT: f32 = 34.0;
const REPORT_ROW_HEIGHT: f32 = 44.0;
const TABLE_MAX_HEIGHT: f32 = 440.0;
const FILE_COLS: [f32; 4] = [360.0, 100.0, 110.0, 100.0];
const REPORT_COLS: [f32; 6] = [200.0, 60.0, 100.0, 80.0, 110.0, 300.0];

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

fn report_section(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
        let all_count = state.done_count();
        let all_label = tr_args("convert.filter_all", &[("count", &all_count.to_string())]);
        if ui
            .add(theme::small_button(all_label.as_str()).selected(state.filter.is_none()))
            .accessible_name(all_label.as_str())
            .clicked()
        {
            state.filter = None;
        }
        for outcome in [
            Outcome::Done,
            Outcome::Changed,
            Outcome::PartlySkipped,
            Outcome::Unreadable,
            Outcome::NeedsSplit,
        ] {
            let count = state
                .reports
                .iter()
                .flatten()
                .filter(|report| report.outcome == outcome)
                .count();
            let label = tr_args(
                "convert.filter_outcome",
                &[
                    ("label", outcome_text(outcome)),
                    ("count", &count.to_string()),
                ],
            );
            if ui
                .add(theme::small_button(label.as_str()).selected(state.filter == Some(outcome)))
                .accessible_name(label.as_str())
                .clicked()
            {
                state.filter = Some(outcome);
            }
        }
    });
    totals_line(ui, palette, state);
    let rows: Vec<usize> = state
        .entries
        .iter()
        .enumerate()
        .filter_map(|(index, _)| {
            let report = state.reports.get(index).and_then(Option::as_ref);
            match report {
                Some(report) => state
                    .filter
                    .is_none_or(|filter| report.outcome == filter)
                    .then_some(index),
                None => state.filter.is_none().then_some(index),
            }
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
                        match state.reports.get(index).and_then(Option::as_ref) {
                            Some(report) => {
                                report_row(ui, palette, report, &entry.name, &state.run_targets)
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
            .reports
            .iter()
            .flatten()
            .filter(|report| report.outcome == outcome)
            .count()
    };
    let written: usize = state
        .reports
        .iter()
        .flatten()
        .map(|report| report.outputs.len())
        .sum();
    let total = state.done_count();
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
        ],
    );
    ui.label(
        RichText::new(text)
            .font(FontId::new(11.5, FontFamily::Monospace))
            .color(palette.ink2),
    );
}

fn report_row(
    ui: &mut Ui,
    palette: &Palette,
    report: &FileReport,
    fallback_name: &str,
    targets: &[Target],
) {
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
            FontId::new(11.5, FontFamily::Monospace),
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
        let color = match report.outcome {
            Outcome::Done => palette.ok,
            Outcome::Unreadable => palette.err,
            Outcome::Changed | Outcome::PartlySkipped | Outcome::NeedsSplit => palette.warn,
        };
        cell_text(
            ui,
            REPORT_COLS[4],
            REPORT_ROW_HEIGHT,
            outcome_text(report.outcome),
            fonts::sans_medium(12.0),
            color,
        );
        let notes = notes_text(report, targets);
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

fn pending_row(ui: &mut Ui, palette: &Palette, entry: &PickedFile, state: &State) {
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
    let has_reports = state.reports.iter().any(Option::is_some);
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
                if cfg!(not(target_arch = "wasm32")) {
                    let write = tr("convert.write_folder");
                    if ui
                        .add_enabled(has_reports, theme::button(write))
                        .accessible_name(write)
                        .clicked()
                    {
                        actions.push(Action::WriteFolder);
                    }
                } else {
                    let zip = tr("convert.zip");
                    if ui
                        .add_enabled(has_reports, theme::button(zip))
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
    let Some(pending) = &state.pending_replace else {
        return;
    };
    let first_frame = match state.replace_since {
        Some(since) => since == frame,
        None => {
            state.replace_since = Some(frame);
            true
        }
    };
    let names = pending.names.join("\n");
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
            ui.add(
                egui::Label::new(
                    RichText::new(names.as_str())
                        .font(FontId::new(11.5, FontFamily::Monospace))
                        .color(palette.ink2),
                )
                .wrap(),
            );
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
        Some(true) => actions.push(Action::Replace),
        Some(false) => actions.push(Action::CancelReplace),
        None if !first_frame && modal.should_close() => actions.push(Action::CancelReplace),
        None => {}
    }
}

/// Detects the format of a file name, for the tests.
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
    fn convert_file_is_the_core_one() {
        let report = ricuci_formats::batch::convert(b"x", "x.pes", &[], &Options::default());
        assert_eq!(report.outcome, Outcome::Unreadable);
    }
}
