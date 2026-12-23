// SPDX-License-Identifier: AGPL-3.0-or-later

//! Send to the machine (ADR 0023), mockup `Invia.dc.html`: the user's
//! machines, connection, format, compatibility, files and the actual send.
//!
//! # Work of a frame
//!
//! - The machine files, compatibility checks and the optional work sheet are
//!   computed once by [`model::compute`] and cached in [`State`] behind an
//!   [`std::sync::Arc`]. The key is the document generation and name, the
//!   machine's relevant fields, format, hoop, split options and sheet switch.
//!   A frame only reads the cached value.
//! - Drives are listed on opening the page and when «Aggiorna» is pressed,
//!   never on every frame.
//! - [`RicuciApp::sender`] is polled every frame while it runs; its results
//!   become the outcome panel or the replace confirmation modal.

mod model;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Pos2,
    Rect, Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2 as ScreenVec2, WidgetInfo,
};
use ricuci_doc::check::Severity;
use ricuci_formats::Format;
use ricuci_formats::WarningCode;
use ricuci_formats::compat::{Check, CheckKind, Verdict};
use ricuci_formats::machines::{BRAND_PRESETS, MachinePreset, preset};

use crate::app::RicuciApp;
use crate::files;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::machines::{
    DEFAULT_SPEED, MAX_NAME_BYTES, MachineProfile, OwnedHoop, PreferredDestination, StoreError,
};
use crate::pages::Page;
use crate::panels::{check, widgets};
use crate::send::{self, Destination, Drive, OutFile, SendError, SendEvent};
use crate::theme::{self, Palette};

use model::{Computed, ComputedKey};

const LEFT_WIDTH: f32 = 330.0;
const RIGHT_WIDTH: f32 = 370.0;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_send_state")
}

/// How the files leave Ricuci.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Connection {
    Usb,
    Folder,
    Download,
}

/// The kind of destination of a send or outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DestKind {
    Usb,
    Folder,
    Download,
}

/// The resolved destination and its visible label / blocking reason.
#[derive(Clone, Debug)]
struct DestInfo {
    kind: DestKind,
    destination: Option<Destination>,
    label: String,
    reason: Option<String>,
}

/// What a finished send leaves on the page.
#[derive(Clone, Debug)]
enum Outcome {
    Done {
        kind: DestKind,
        names: Vec<String>,
    },
    Failed {
        error: SendError,
        written: Vec<String>,
    },
}

/// The last send started, kept for the «Sostituisci» retry.
#[derive(Clone, Debug)]
struct LastSend {
    files: Vec<OutFile>,
    destination: Destination,
    kind: DestKind,
}

/// The files that already exist in the destination, waiting for an answer.
#[derive(Clone, Debug)]
struct PendingReplace {
    names: Vec<String>,
}

/// The machine waiting for the delete confirmation.
#[derive(Clone, Debug)]
struct DeleteConfirm {
    id: u64,
    name: String,
}

/// A machine being added or edited.
#[derive(Clone, Debug)]
struct MachineDraft {
    id: u64,
    editing: bool,
    name: String,
    preset: String,
    format: Format,
    hoops: Vec<OwnedHoop>,
    speed: f64,
    destination: DraftDestination,
    folder_path: String,
    custom_width: String,
    custom_height: String,
    custom_name: String,
    focus_name: bool,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DraftDestination {
    Usb,
    Folder,
    Download,
}

impl DraftDestination {
    fn of(destination: &PreferredDestination) -> Self {
        match destination {
            PreferredDestination::Usb => Self::Usb,
            PreferredDestination::Folder(_) => Self::Folder,
            // The desktop has no download: such a machine sends to the key,
            // as `default_connection` already does.
            PreferredDestination::Download if !cfg!(target_arch = "wasm32") => Self::Usb,
            PreferredDestination::Download => Self::Download,
        }
    }
}

impl MachineDraft {
    fn new_default(id: u64) -> Self {
        let first = &BRAND_PRESETS[0];
        let destination = if cfg!(target_arch = "wasm32") {
            DraftDestination::Download
        } else {
            DraftDestination::Usb
        };
        Self {
            id,
            editing: false,
            name: String::new(),
            preset: first.id.to_owned(),
            format: first.format,
            hoops: Vec::new(),
            speed: DEFAULT_SPEED,
            destination,
            folder_path: String::new(),
            custom_width: String::new(),
            custom_height: String::new(),
            custom_name: String::new(),
            focus_name: true,
            error: None,
        }
    }

    fn from_profile(machine: &MachineProfile) -> Self {
        let folder_path = match &machine.destination {
            PreferredDestination::Folder(path) => path.clone(),
            PreferredDestination::Usb | PreferredDestination::Download => String::new(),
        };
        Self {
            id: machine.id,
            editing: true,
            name: machine.name.clone(),
            preset: machine.preset.clone(),
            format: machine.format,
            hoops: machine.hoops.clone(),
            speed: machine.stitches_per_minute,
            destination: DraftDestination::of(&machine.destination),
            folder_path,
            custom_width: String::new(),
            custom_height: String::new(),
            custom_name: String::new(),
            focus_name: true,
            error: None,
        }
    }

    fn preset(&self) -> Option<&'static MachinePreset> {
        preset(&self.preset)
    }

    fn add_custom_hoop(&mut self) {
        let Some(width) = widgets::parse_number(&self.custom_width) else {
            self.error = Some(tr("machines.error_custom").to_owned());
            return;
        };
        let Some(height) = widgets::parse_number(&self.custom_height) else {
            self.error = Some(tr("machines.error_custom").to_owned());
            return;
        };
        if !(1.0..=2000.0).contains(&width) || !(1.0..=2000.0).contains(&height) {
            self.error = Some(tr("machines.error_custom").to_owned());
            return;
        }
        let name = if self.custom_name.trim().is_empty() {
            format!("{}x{}", format::length(width), format::length(height))
        } else {
            self.custom_name.trim().to_owned()
        };
        if name.len() > MAX_NAME_BYTES || name.chars().any(char::is_control) {
            self.error = Some(tr("machines.error_custom_name").to_owned());
            return;
        }
        let owned = OwnedHoop {
            width_mm: width,
            height_mm: height,
            name,
        };
        if self.hoops.iter().any(|h| same_owned_hoop(h, &owned)) {
            self.error = Some(tr("machines.error_duplicate_hoop").to_owned());
            return;
        }
        self.hoops.push(owned);
        self.custom_width.clear();
        self.custom_height.clear();
        self.custom_name.clear();
        self.error = None;
    }

    fn profile(&mut self) -> Option<MachineProfile> {
        let name = self.name.trim().to_owned();
        if name.is_empty() || name.len() > MAX_NAME_BYTES {
            self.error = Some(tr("machines.error_name").to_owned());
            return None;
        }
        if name.chars().any(char::is_control) {
            self.error = Some(tr("machines.error_name").to_owned());
            return None;
        }
        let destination = match self.destination {
            DraftDestination::Usb => PreferredDestination::Usb,
            DraftDestination::Download => PreferredDestination::Download,
            DraftDestination::Folder => {
                let path = self.folder_path.trim();
                if path.is_empty() || path.chars().any(char::is_control) {
                    self.error = Some(tr("machines.error_folder").to_owned());
                    return None;
                }
                PreferredDestination::Folder(path.to_owned())
            }
        };
        let speed = if self.speed.is_finite() {
            self.speed.clamp(100.0, 2000.0)
        } else {
            DEFAULT_SPEED
        };
        Some(MachineProfile {
            id: self.id,
            name,
            preset: self.preset.clone(),
            format: self.format,
            hoops: self.hoops.clone(),
            stitches_per_minute: speed,
            destination,
        })
    }
}

fn same_owned_hoop(a: &OwnedHoop, b: &OwnedHoop) -> bool {
    (a.width_mm - b.width_mm).abs() < 1e-6
        && (a.height_mm - b.height_mm).abs() < 1e-6
        && a.name == b.name
}

fn same_catalog_hoop(owned: &OwnedHoop, preset: &ricuci_formats::hoops::HoopPreset) -> bool {
    (owned.width_mm * 10.0).round() == f64::from(preset.width)
        && (owned.height_mm * 10.0).round() == f64::from(preset.height)
        && owned.name == preset.name
}

/// What the left column asked for.
#[derive(Clone, Debug)]
enum Action {
    PickMachine(u64),
    OpenAdd,
    OpenEdit,
    OpenDelete,
    PickConn(Connection),
    PickDrive(PathBuf),
    RefreshDrives,
    PickFolder,
    PickFormat(Format),
    PickHoop(usize),
    Shrink(u32),
    Divide,
    OpenCheck,
    Send,
    ReplaceExists,
    CancelExists,
    SaveDraft(MachineProfile),
    CancelDraft,
    DeleteMachine,
    CancelDelete,
}

/// Persistent state of the page between frames.
#[derive(Clone)]
struct State {
    last_frame: u64,
    current_id: Option<u64>,
    conn: Option<Connection>,
    folder: Option<PathBuf>,
    selected_hoop: Option<usize>,
    selected_drive: Option<PathBuf>,
    drives: Vec<Drive>,
    add_sheet: bool,
    computed: Option<Arc<Computed>>,
    outcome: Option<Outcome>,
    pending_replace: Option<PendingReplace>,
    exists_since: Option<u64>,
    last_send: Option<LastSend>,
    last_kind: Option<DestKind>,
    draft: Option<MachineDraft>,
    delete_confirm: Option<DeleteConfirm>,
    store_error: Option<String>,
}

impl State {
    fn fresh() -> Self {
        let drives = send::drives();
        Self {
            last_frame: 0,
            current_id: None,
            conn: None,
            folder: None,
            selected_hoop: None,
            selected_drive: None,
            drives,
            add_sheet: false,
            computed: None,
            outcome: None,
            pending_replace: None,
            exists_since: None,
            last_send: None,
            last_kind: None,
            draft: None,
            delete_confirm: None,
            store_error: None,
        }
    }

    fn overlay_open(&self) -> bool {
        self.draft.is_some() || self.delete_confirm.is_some() || self.pending_replace.is_some()
    }

    fn reset_for_machine(&mut self, current_id: Option<u64>) {
        self.current_id = current_id;
        self.conn = None;
        self.folder = None;
        self.selected_hoop = None;
        self.selected_drive = None;
        self.outcome = None;
        self.pending_replace = None;
        self.exists_since = None;
        self.last_send = None;
        self.last_kind = None;
        self.draft = None;
        self.delete_confirm = None;
        self.store_error = None;
        self.computed = None;
    }

    fn handle_event(&mut self, ctx: &egui::Context, event: SendEvent) {
        match event {
            SendEvent::Done { names } => {
                let kind = self.last_kind.unwrap_or(DestKind::Folder);
                self.outcome = Some(Outcome::Done { kind, names });
                self.pending_replace = None;
                self.exists_since = None;
            }
            SendEvent::Failed { error, written } => {
                if let SendError::Exists(names) = &error {
                    if self.last_send.is_some() {
                        self.pending_replace = Some(PendingReplace {
                            names: names.clone(),
                        });
                        self.exists_since = Some(ctx.cumulative_frame_nr());
                        self.outcome = None;
                    } else {
                        self.outcome = Some(Outcome::Failed { error, written });
                    }
                } else {
                    self.outcome = Some(Outcome::Failed { error, written });
                }
            }
        }
    }

    fn apply_picked_folder(&mut self, app: &mut RicuciApp, path: PathBuf) {
        self.folder = Some(path.clone());
        self.conn = Some(Connection::Folder);
        self.outcome = None;
        if let Some(mut machine) = app.machines.current().cloned() {
            machine.destination = PreferredDestination::Folder(path.to_string_lossy().into_owned());
            match app.machines.upsert(machine) {
                Ok(()) => self.store_error = None,
                Err(error) => self.store_error = Some(store_error_text(&error)),
            }
        }
    }
}

fn default_connection(machine: &MachineProfile) -> Connection {
    if cfg!(target_arch = "wasm32") {
        Connection::Download
    } else {
        match machine.destination {
            PreferredDestination::Folder(_) => Connection::Folder,
            PreferredDestination::Usb | PreferredDestination::Download => Connection::Usb,
        }
    }
}

fn folder_of(machine: &MachineProfile) -> Option<PathBuf> {
    match &machine.destination {
        PreferredDestination::Folder(path) if !path.is_empty() => Some(PathBuf::from(path)),
        PreferredDestination::Usb
        | PreferredDestination::Folder(_)
        | PreferredDestination::Download => None,
    }
}

fn store_error_text(error: &StoreError) -> String {
    match error {
        StoreError::TooMany => tr("machines.error_too_many").to_owned(),
        StoreError::Invalid("name") => tr("machines.error_name").to_owned(),
        StoreError::Invalid("preset") => tr("machines.error_preset").to_owned(),
        StoreError::Invalid("format") => tr("machines.error_format").to_owned(),
        StoreError::Invalid("hoops") => tr("machines.error_hoops").to_owned(),
        StoreError::Invalid("stitches_per_minute") => tr("machines.error_speed").to_owned(),
        StoreError::Invalid("destination") => tr("machines.error_destination").to_owned(),
        StoreError::Invalid(_) => tr("machines.error_invalid").to_owned(),
        StoreError::Write => tr("machines.error_write").to_owned(),
    }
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

fn card<R>(ui: &mut Ui, palette: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width().max(80.0);
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width((width - 24.0).max(40.0));
            ui.spacing_mut().item_spacing.y = 6.0;
            add(ui)
        })
        .inner
}

fn format_note(format: Format) -> &'static str {
    match format {
        Format::Dst | Format::Exp => tr("send.fmt_no_colors"),
        _ => tr("send.fmt_with_colors"),
    }
}

fn hoop_chip_label(hoop: &OwnedHoop) -> String {
    let size = model::hoop_size_text(hoop.width_mm, hoop.height_mm);
    let name = hoop.name.trim();
    if name.is_empty() || name == size {
        size
    } else {
        tr_args("send.hoop_named", &[("name", name), ("size", &size)])
    }
}

fn mount_short(path: &Path) -> String {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        format!("({}:)", (bytes[0] as char).to_ascii_uppercase())
    } else {
        format!("({text})")
    }
}

fn active_drive_index(drives: &[Drive], selected: Option<&Path>) -> Option<usize> {
    selected
        .and_then(|selected| drives.iter().position(|d| d.mount.as_path() == selected))
        .or_else(|| (!drives.is_empty()).then_some(0))
}

fn drive_label(drive: &Drive) -> String {
    let name = drive.label.trim();
    if name.is_empty() || name == drive.mount.to_string_lossy() {
        tr_args(
            "send.dest_usb_unlabeled",
            &[("mount", &mount_short(&drive.mount))],
        )
    } else {
        tr_args(
            "send.dest_usb",
            &[("name", name), ("mount", &mount_short(&drive.mount))],
        )
    }
}

fn drive_row_label(drive: &Drive) -> String {
    let name = drive.label.trim();
    let display = if name.is_empty() || name == drive.mount.to_string_lossy() {
        drive.mount.to_string_lossy().into_owned()
    } else {
        format!("{name} {}", mount_short(&drive.mount))
    };
    tr_args(
        "send.drive_row",
        &[
            ("name", &display),
            ("free", &model::format_size(drive.free_bytes)),
        ],
    )
}

fn resolve_destination(
    conn: Connection,
    drives: &[Drive],
    selected_drive: Option<&Path>,
    folder: Option<&Path>,
) -> DestInfo {
    match conn {
        Connection::Usb => {
            let index = active_drive_index(drives, selected_drive);
            if let Some(drive) = index.and_then(|i| drives.get(i)) {
                DestInfo {
                    kind: DestKind::Usb,
                    destination: Some(Destination::Drive(drive.mount.clone())),
                    label: drive_label(drive),
                    reason: None,
                }
            } else {
                DestInfo {
                    kind: DestKind::Usb,
                    destination: None,
                    label: tr("send.dest_no_drive").to_owned(),
                    reason: Some(tr("send.reason_no_drive").to_owned()),
                }
            }
        }
        Connection::Folder => match folder {
            Some(path) => DestInfo {
                kind: DestKind::Folder,
                destination: Some(Destination::Folder(path.to_path_buf())),
                label: tr_args("send.dest_folder", &[("path", &path.to_string_lossy())]),
                reason: None,
            },
            None => DestInfo {
                kind: DestKind::Folder,
                destination: None,
                label: tr("send.dest_no_folder").to_owned(),
                reason: Some(tr("send.reason_no_folder").to_owned()),
            },
        },
        Connection::Download => DestInfo {
            kind: DestKind::Download,
            destination: Some(Destination::Download),
            label: tr("send.dest_download").to_owned(),
            reason: None,
        },
    }
}

fn action_label(kind: DestKind) -> String {
    match kind {
        DestKind::Usb => tr("send.action_usb").to_owned(),
        DestKind::Folder => tr("send.action_folder").to_owned(),
        DestKind::Download => tr("send.action_download").to_owned(),
    }
}

fn done_text(kind: DestKind) -> &'static str {
    match kind {
        DestKind::Usb => tr("send.done_usb"),
        DestKind::Folder => tr("send.done_folder"),
        DestKind::Download => tr("send.done_download"),
    }
}

/// Why the list of files is empty: no machine, no hoop, a failed division,
/// an empty design.
fn empty_list_reason(computed: &Computed) -> String {
    if computed.key.machine.is_none() {
        return tr("send.reason_no_machine").to_owned();
    }
    if computed.key.hoop.is_none() {
        return tr("send.reason_no_hoops").to_owned();
    }
    if let Some(error) = &computed.division_error {
        return error.clone();
    }
    if computed.empty {
        tr("send.reason_empty").to_owned()
    } else {
        tr("send.reason_no_stitches").to_owned()
    }
}

fn blocked_reason(
    computed: &Computed,
    machine: Option<&MachineProfile>,
    dest: &DestInfo,
    replace_open: bool,
) -> Option<String> {
    if replace_open {
        return Some(tr("send.reason_modal").to_owned());
    }
    let Some(machine) = machine else {
        return Some(tr("send.reason_no_machine").to_owned());
    };
    if computed.division_error.is_some() {
        return computed.division_error.clone();
    }
    if computed.empty {
        return Some(tr("send.reason_empty").to_owned());
    }
    if machine.hoops.is_empty() {
        return Some(tr("send.reason_no_hoops").to_owned());
    }
    if computed.files.is_empty() {
        return Some(tr("send.reason_no_stitches").to_owned());
    }
    if let Some(error) = &computed.sheet_error {
        return Some(error.clone());
    }
    if !computed.files_can_send() {
        return Some(tr("send.reason_compat").to_owned());
    }
    if let Some(reason) = &dest.reason {
        return Some(reason.clone());
    }
    if dest.destination.is_none() {
        return Some(tr("send.reason_no_destination").to_owned());
    }
    None
}

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    app.editor_mut().refresh();
    app.machines.ensure_loaded();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_else(State::fresh);
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        state = State::fresh();
    }
    state.last_frame = frame;

    let events = app.sender.poll();
    for event in events {
        state.handle_event(&ctx, event);
    }
    if let Some(path) = app.picked_folder.take() {
        state.apply_picked_folder(app, path);
    }

    let current_id = app.machines.current().map(|m| m.id);
    if state.current_id != current_id {
        state.reset_for_machine(current_id);
    }
    let machine = app.machines.current().cloned();
    if let Some(machine) = &machine {
        if state.conn.is_none() {
            state.conn = Some(default_connection(machine));
        }
        if state.folder.is_none() {
            state.folder = folder_of(machine);
        }
    } else {
        state.conn = None;
        state.folder = None;
    }
    let conn = state.conn.unwrap_or(Connection::Usb);
    let destination = resolve_destination(
        conn,
        &state.drives,
        state.selected_drive.as_deref(),
        state.folder.as_deref(),
    );

    let extents = model::sending_extents(app);
    let resolved_hoop = machine
        .as_ref()
        .and_then(|machine| model::resolve_hoop(machine, state.selected_hoop, &extents));
    let key = ComputedKey::new(
        app,
        machine.as_ref(),
        resolved_hoop.as_ref().map(|(_, hoop, _)| hoop),
        state.add_sheet,
    );
    let recompute = state
        .computed
        .as_ref()
        .is_none_or(|cached| cached.key != key);
    if recompute {
        let computed = model::compute(app, &key);
        state.computed = Some(Arc::new(computed));
    }
    let computed = match state.computed.as_ref() {
        Some(computed) => Arc::clone(computed),
        None => Arc::new(model::compute(app, &key)),
    };

    let busy = app.sender.is_busy();
    let replace_open = state.pending_replace.is_some();
    let reason = if busy {
        None
    } else {
        blocked_reason(&computed, machine.as_ref(), &destination, replace_open)
    };
    let machine_list = app.machines.machines().to_vec();

    let mut actions: Vec<Action> = Vec::new();

    let leave = super::page_header(ui, app, palette, "send_header", tr("page.send"), |_ui| {});

    let show_left_actions = !state.overlay_open();
    egui::Panel::left("send_left")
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
                .show(ui, |ui| {
                    left_contents(
                        ui,
                        palette,
                        &machine_list,
                        current_id,
                        state.store_error.as_deref(),
                        show_left_actions,
                        &mut actions,
                    );
                });
        });

    egui::Panel::right("send_right")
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
            right_contents(
                ui,
                palette,
                &mut state,
                &computed,
                &destination,
                busy,
                reason.as_deref(),
                &mut actions,
            );
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.stage))
        .show(ui, |ui| {
            center_contents(
                ui,
                palette,
                &state,
                machine.as_ref(),
                &computed,
                resolved_hoop.as_ref(),
                &mut actions,
            );
        });

    if leave {
        if state.overlay_open() {
            // Esc closes the open window before leaving the page.
            if state.draft.is_some() {
                state.draft = None;
            } else if state.delete_confirm.is_some() {
                state.delete_confirm = None;
            } else {
                state.pending_replace = None;
                state.exists_since = None;
            }
            ctx.data_mut(|data| data.insert_temp(id, state));
            return;
        }
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }

    modal_windows(&ctx, palette, &mut state, &mut actions);

    let mut left_page = false;
    for action in actions {
        match action {
            Action::PickMachine(machine_id) => {
                app.machines.set_current(machine_id);
                state.outcome = None;
                ctx.request_repaint();
            }
            Action::OpenAdd => {
                state.draft = Some(MachineDraft::new_default(app.machines.new_id()));
                state.store_error = None;
                ctx.request_repaint();
            }
            Action::OpenEdit => {
                if let Some(machine) = app.machines.current() {
                    state.draft = Some(MachineDraft::from_profile(machine));
                    state.store_error = None;
                    ctx.request_repaint();
                }
            }
            Action::OpenDelete => {
                if let Some(machine) = app.machines.current() {
                    state.delete_confirm = Some(DeleteConfirm {
                        id: machine.id,
                        name: machine.name.clone(),
                    });
                    ctx.request_repaint();
                }
            }
            Action::PickConn(conn) => {
                state.conn = Some(conn);
                state.outcome = None;
                ctx.request_repaint();
            }
            Action::PickDrive(mount) => {
                state.selected_drive = Some(mount);
                state.outcome = None;
                ctx.request_repaint();
            }
            Action::RefreshDrives => {
                state.drives = send::drives();
                if let Some(selected) = state.selected_drive.as_ref()
                    && !state
                        .drives
                        .iter()
                        .any(|drive| drive.mount.as_path() == selected.as_path())
                {
                    state.selected_drive = None;
                }
                ctx.request_repaint();
            }
            Action::PickFolder => {
                app.pick_folder(&ctx);
            }
            Action::PickFormat(format) => {
                if let Some(machine) = app.machines.current().cloned() {
                    let mut updated = machine;
                    updated.format = format;
                    match app.machines.upsert(updated) {
                        Ok(()) => {
                            state.store_error = None;
                            state.outcome = None;
                            state.computed = None;
                        }
                        Err(error) => {
                            state.store_error = Some(store_error_text(&error));
                        }
                    }
                    ctx.request_repaint();
                }
            }
            Action::PickHoop(index) => {
                state.selected_hoop = Some(index);
                state.outcome = None;
                ctx.request_repaint();
            }
            Action::Shrink(percent) => {
                match model::shrink_design(app, percent) {
                    Ok(()) => {
                        state.outcome = None;
                        state.computed = None;
                    }
                    Err(error) => {
                        log::warn!("shrink failed: {error}");
                        app.show_notice(tr("send.shrink_failed").to_owned(), true);
                    }
                }
                ctx.request_repaint();
            }
            Action::Divide => {
                if let Some(hoop) = computed.key.hoop.as_ref() {
                    let mut options = app.split.clone().unwrap_or_default();
                    options.hoop_mm = [hoop.width_mm, hoop.height_mm];
                    app.split = Some(options);
                }
                left_page = true;
                app.page = Page::MultiHoop;
                break;
            }
            Action::OpenCheck => {
                app.editor_mut().refresh();
                app.open_check();
                left_page = true;
                app.page = Page::Editor;
                break;
            }
            Action::Send => {
                if let (Some(destination), false) = (
                    destination.destination.clone(),
                    computed.out_files().is_empty(),
                ) {
                    let files = computed.out_files();
                    state.outcome = None;
                    state.pending_replace = None;
                    state.exists_since = None;
                    state.last_kind = Some(destination_kind(&destination));
                    state.last_send = Some(LastSend {
                        files: files.clone(),
                        destination: destination.clone(),
                        kind: destination_kind(&destination),
                    });
                    app.sender.start(&ctx, files, destination, false);
                    ctx.request_repaint();
                }
            }
            Action::ReplaceExists => {
                if let Some(last) = state.last_send.clone() {
                    state.outcome = None;
                    state.pending_replace = None;
                    state.exists_since = None;
                    state.last_kind = Some(last.kind);
                    app.sender.start(&ctx, last.files, last.destination, true);
                    ctx.request_repaint();
                }
            }
            Action::CancelExists => {
                state.pending_replace = None;
                state.exists_since = None;
                ctx.request_repaint();
            }
            Action::SaveDraft(profile) => {
                let was_new = !state.draft.as_ref().is_some_and(|draft| draft.editing);
                let machine_id = profile.id;
                match app.machines.upsert(profile.clone()) {
                    Ok(()) => {
                        if was_new {
                            app.machines.set_current(machine_id);
                        }
                        state.draft = None;
                        state.selected_hoop = None;
                        state.folder = folder_of(&profile);
                        state.conn = Some(default_connection(&profile));
                        state.outcome = None;
                        state.store_error = None;
                        state.computed = None;
                    }
                    Err(error) => {
                        if let Some(draft) = state.draft.as_mut() {
                            draft.error = Some(store_error_text(&error));
                        }
                    }
                }
                ctx.request_repaint();
            }
            Action::CancelDraft => {
                state.draft = None;
                ctx.request_repaint();
            }
            Action::DeleteMachine => {
                if let Some(confirm) = state.delete_confirm.take() {
                    match app.machines.remove(confirm.id) {
                        Ok(()) => {
                            state.store_error = None;
                            state.computed = None;
                            state.draft = None;
                        }
                        Err(error) => {
                            state.store_error = Some(store_error_text(&error));
                        }
                    }
                }
                ctx.request_repaint();
            }
            Action::CancelDelete => {
                state.delete_confirm = None;
                ctx.request_repaint();
            }
        }
    }

    if left_page {
        ctx.data_mut(|data| data.remove::<State>(id));
        return;
    }

    if busy || app.sender.is_busy() {
        ctx.request_repaint();
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

/// The kind of a concrete destination.
fn destination_kind(destination: &Destination) -> DestKind {
    match destination {
        Destination::Drive(_) => DestKind::Usb,
        Destination::Folder(_) => DestKind::Folder,
        Destination::Download => DestKind::Download,
    }
}

// ---------------------------------------------------------------------------
// Left column: machines
// ---------------------------------------------------------------------------

fn left_contents(
    ui: &mut Ui,
    palette: &Palette,
    machines: &[MachineProfile],
    current_id: Option<u64>,
    store_error: Option<&str>,
    show_actions: bool,
    actions: &mut Vec<Action>,
) {
    ui.spacing_mut().item_spacing = ScreenVec2::new(8.0, 8.0);
    section_label(ui, palette, tr("machines.section"));

    if let Some(error) = store_error {
        ui.add(
            egui::Label::new(
                RichText::new(error)
                    .font(FontId::new(12.0, FontFamily::Proportional))
                    .color(palette.err),
            )
            .wrap(),
        );
    }

    if machines.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new(tr("machines.empty"))
                    .font(FontId::new(12.5, FontFamily::Proportional))
                    .color(palette.ink2),
            )
            .wrap(),
        );
    } else {
        for machine in machines {
            let selected = current_id == Some(machine.id);
            let response = machine_row(ui, palette, machine, selected);
            if response.clicked() && !selected {
                actions.push(Action::PickMachine(machine.id));
            }
        }
    }

    ui.add_space(4.0);
    let add_label = tr("machines.add");
    if ui
        .add(theme::button(add_label))
        .accessible_name(add_label)
        .clicked()
    {
        actions.push(Action::OpenAdd);
    }

    if current_id.is_some() && show_actions {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let edit_label = tr("machines.edit");
            if ui
                .add(theme::small_button(edit_label))
                .accessible_name(edit_label)
                .clicked()
            {
                actions.push(Action::OpenEdit);
            }
            let delete_label = tr("machines.delete");
            if ui
                .add(theme::small_button(delete_label))
                .accessible_name(delete_label)
                .clicked()
            {
                actions.push(Action::OpenDelete);
            }
        });
    }
}

fn machine_row(
    ui: &mut Ui,
    palette: &Palette,
    machine: &MachineProfile,
    selected: bool,
) -> Response {
    let width = ui.available_width().max(40.0);
    let (rect, response) = ui.allocate_exact_size(ScreenVec2::new(width, 66.0), Sense::click());
    let radius = CornerRadius::same(12);
    if selected {
        ui.painter().rect_filled(rect, radius, palette.sel);
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, palette.acc),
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

    let brand = model::machine_preset(machine).map_or("", |preset| preset.brand);
    let format_label = files::format_label(machine.format);
    let largest = model::largest_hoop(machine)
        .map(|hoop| model::hoop_size_text(hoop.width_mm, hoop.height_mm));
    let accessible = match &largest {
        Some(hoop) => tr_args(
            "machines.row",
            &[
                ("name", &machine.name),
                ("brand", brand),
                ("hoop", hoop),
                ("format", &format_label),
            ],
        ),
        None => tr_args(
            "machines.row_no_hoop",
            &[
                ("name", &machine.name),
                ("brand", brand),
                ("format", &format_label),
            ],
        ),
    };

    let dot = Pos2::new(rect.left() + 16.0, rect.top() + 20.0);
    ui.painter()
        .circle_filled(dot, 4.0, if selected { palette.acc } else { palette.ink3 });
    let left = rect.left() + 30.0;
    ui.painter().text(
        Pos2::new(left, rect.top() + 20.0),
        Align2::LEFT_CENTER,
        &machine.name,
        fonts::sans_medium(13.5),
        palette.ink,
    );
    ui.painter().text(
        Pos2::new(left, rect.top() + 40.0),
        Align2::LEFT_CENTER,
        brand,
        FontId::new(11.5, FontFamily::Proportional),
        palette.ink2,
    );
    let badge = format_label;
    let galley = ui
        .painter()
        .layout_no_wrap(badge.clone(), fonts::mono_medium(10.5), palette.ink2);
    let badge_rect = Rect::from_min_size(
        Pos2::new(rect.right() - galley.size().x - 20.0, rect.top() + 11.0),
        ScreenVec2::new(galley.size().x + 12.0, 18.0),
    );
    ui.painter()
        .rect_filled(badge_rect, CornerRadius::same(9), palette.bg2);
    ui.painter().text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        badge,
        fonts::mono_medium(10.5),
        palette.ink2,
    );
    ui.painter().text(
        Pos2::new(rect.right() - 12.0, rect.top() + 45.0),
        Align2::RIGHT_CENTER,
        tr_args(
            "machines.row_hoop_max",
            &[(
                "hoop",
                &largest.unwrap_or_else(|| tr("machines.row_no_hoop_short").to_owned()),
            )],
        ),
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    response
        .widget_info(|| WidgetInfo::selected(Role::Button, true, selected, accessible.as_str()));
    response.accessible_name(accessible)
}

// ---------------------------------------------------------------------------
// Right column: files, progress, outcome and send button
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn right_contents(
    ui: &mut Ui,
    palette: &Palette,
    state: &mut State,
    computed: &Computed,
    destination: &DestInfo,
    busy: bool,
    reason: Option<&str>,
    actions: &mut Vec<Action>,
) {
    egui::Panel::bottom("send_footer")
        .frame(Frame::NONE)
        .show(ui, |ui| {
            if busy {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add(egui::Spinner::new());
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("send.sending"))
                                .font(FontId::new(12.5, FontFamily::Proportional))
                                .color(palette.ink2),
                        )
                        .selectable(false),
                    );
                });
                ui.add(
                    egui::ProgressBar::new(0.5)
                        .animate(true)
                        .desired_width(ui.available_width()),
                );
                ui.add_space(4.0);
            }

            if let Some(outcome) = &state.outcome {
                outcome_box(ui, palette, outcome);
                ui.add_space(4.0);
            }

            ui.separator();
            ui.add_space(4.0);

            let label = if busy {
                tr("send.action_busy").to_owned()
            } else {
                action_label(destination.kind)
            };
            let enabled = !busy && reason.is_none();
            let width = ui.available_width().max(40.0);
            let button = ui
                .add_enabled(
                    enabled,
                    primary_button(palette, &label, width).min_size(ScreenVec2::new(width, 40.0)),
                )
                .accessible_name(label.as_str());
            let button = match reason {
                Some(reason) => button.on_disabled_hover_text(reason),
                None => button,
            };
            if button.clicked() && enabled {
                actions.push(Action::Send);
            }
            if let Some(reason) = reason {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(reason)
                            .font(FontId::new(11.5, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
            }
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                section_label(ui, palette, tr("send.section_files"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&destination.label)
                                .font(FontId::new(11.0, FontFamily::Monospace))
                                .color(palette.ink2),
                        )
                        .wrap(),
                    );
                });
            });
            ui.add_space(4.0);

            let sheet_label = tr("send.add_sheet");
            let checkbox = ui
                .checkbox(&mut state.add_sheet, sheet_label)
                .accessible_name(sheet_label);
            if checkbox.changed() {
                state.outcome = None;
            }
            if let Some(error) = &computed.sheet_error {
                ui.add(
                    egui::Label::new(
                        RichText::new(error)
                            .font(FontId::new(11.5, FontFamily::Proportional))
                            .color(palette.err),
                    )
                    .wrap(),
                );
            }

            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if computed.files.is_empty() && computed.sheet.is_none() {
                        let message = empty_list_reason(computed);
                        ui.add(
                            egui::Label::new(
                                RichText::new(message)
                                    .font(FontId::new(12.0, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .wrap(),
                        );
                    }
                    for entry in &computed.files {
                        let state_text = row_state(&entry.file.name, state.outcome.as_ref(), busy);
                        let meta = tr_args(
                            "send.file_meta",
                            &[
                                ("width", &format::length(entry.width_mm)),
                                ("height", &format::length(entry.height_mm)),
                                ("points", &format::count(entry.stitches)),
                                ("size", &model::format_size(entry.file.bytes.len() as u64)),
                            ],
                        );
                        file_row(ui, palette, &entry.file.name, &meta, state_text, busy);
                    }
                    if let Some(sheet) = &computed.sheet {
                        let state_text = row_state(&sheet.file.name, state.outcome.as_ref(), busy);
                        let meta = tr_args(
                            "send.sheet_meta",
                            &[("size", &model::format_size(sheet.file.bytes.len() as u64))],
                        );
                        file_row(ui, palette, &sheet.file.name, &meta, state_text, busy);
                    }
                });
        });
}

fn row_state(name: &str, outcome: Option<&Outcome>, busy: bool) -> &'static str {
    if busy {
        return tr("send.file_sending");
    }
    match outcome {
        Some(Outcome::Done { names, .. }) if names.iter().any(|n| n == name) => {
            tr("send.file_sent")
        }
        Some(Outcome::Failed { written, .. }) if written.iter().any(|n| n == name) => {
            tr("send.file_sent")
        }
        Some(Outcome::Failed { .. }) => tr("send.file_failed"),
        Some(Outcome::Done { .. }) => tr("send.file_ready"),
        None => tr("send.file_ready"),
    }
}

fn file_row(ui: &mut Ui, palette: &Palette, name: &str, meta: &str, state_text: &str, busy: bool) {
    let width = ui.available_width().max(80.0);
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.set_width((width - 20.0).max(40.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (rect, _) = ui.allocate_exact_size(ScreenVec2::new(34.0, 34.0), Sense::hover());
                paint_file_icon(ui.painter(), rect, palette);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(name)
                                .font(FontId::new(11.5, FontFamily::Monospace))
                                .color(palette.ink),
                        )
                        .wrap(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(meta)
                                .font(FontId::new(10.0, FontFamily::Monospace))
                                .color(palette.ink2),
                        )
                        .wrap(),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(state_text)
                                .font(FontId::new(10.5, FontFamily::Monospace))
                                .color(if busy { palette.acc } else { palette.ink2 }),
                        )
                        .selectable(false),
                    );
                });
            });
        });
}

fn paint_file_icon(painter: &egui::Painter, rect: Rect, palette: &Palette) {
    let bg = Rect::from_min_size(rect.min, ScreenVec2::splat(34.0));
    painter.rect_filled(bg, CornerRadius::same(8), palette.bg2);
    let paper = Rect::from_center_size(bg.center(), ScreenVec2::new(14.0, 18.0));
    painter.rect_stroke(
        paper,
        CornerRadius::same(2),
        Stroke::new(1.2, palette.ink2),
        StrokeKind::Inside,
    );
    for i in 0..3 {
        let y = paper.top() + 5.0 + i as f32 * 3.5;
        painter.line_segment(
            [
                Pos2::new(paper.left() + 3.0, y),
                Pos2::new(paper.right() - 3.0, y),
            ],
            Stroke::new(1.0, palette.ink3),
        );
    }
}

fn outcome_box(ui: &mut Ui, palette: &Palette, outcome: &Outcome) {
    let (color, title, details) = match outcome {
        Outcome::Done { kind, names } => {
            let title = done_text(*kind).to_owned();
            let names = if names.is_empty() {
                Vec::new()
            } else {
                vec![tr_args("send.done_names", &[("names", &names.join(", "))])]
            };
            (palette.ok, title, names)
        }
        Outcome::Failed { error, written } => {
            let mut details = Vec::new();
            if !written.is_empty() {
                details.push(tr_args(
                    "send.written_files",
                    &[("names", &written.join(", "))],
                ));
            }
            (palette.err, model::send_error_text(error), details)
        }
    };
    let width = ui.available_width().max(80.0);
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, color))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width((width - 20.0).max(40.0));
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .font(fonts::sans_medium(12.5))
                        .color(color),
                )
                .wrap(),
            );
            for line in details {
                ui.add(
                    egui::Label::new(
                        RichText::new(line)
                            .font(FontId::new(11.0, FontFamily::Monospace))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
            }
        });
}

// ---------------------------------------------------------------------------
// Center column: machine, connection, format, hoop, compatibility
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn center_contents(
    ui: &mut Ui,
    palette: &Palette,
    state: &State,
    machine: Option<&MachineProfile>,
    computed: &Computed,
    resolved_hoop: Option<&(usize, OwnedHoop, bool)>,
    actions: &mut Vec<Action>,
) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(24, 12))
                .show(ui, |ui| {
                    if let Some(machine) = machine {
                        machine_header(ui, palette, machine);
                    } else {
                        no_machine_card(ui, palette);
                    }
                    ui.add_space(6.0);
                    connection_section(ui, palette, state, actions);
                    ui.add_space(8.0);
                    let Some(machine) = machine else {
                        return;
                    };

                    card(ui, palette, |ui| {
                        format_section(ui, palette, machine, actions);
                    });
                    ui.add_space(8.0);
                    card(ui, palette, |ui| {
                        hoop_section(ui, palette, state, machine, resolved_hoop, actions);
                    });
                    ui.add_space(8.0);
                    card(ui, palette, |ui| {
                        compatibility_section(ui, palette, computed, &computed.issues, actions);
                    });
                });
        });
}

fn no_machine_card(ui: &mut Ui, palette: &Palette) {
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::same(22))
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(560.0));
            ui.add(
                egui::Label::new(
                    RichText::new(tr("send.no_machine"))
                        .font(FontId::new(14.0, FontFamily::Proportional))
                        .color(palette.ink2),
                )
                .wrap(),
            );
        });
}

fn machine_header(ui: &mut Ui, palette: &Palette, machine: &MachineProfile) {
    let preset = model::machine_preset(machine);
    let brand = preset.map_or("", |p| p.brand);
    section_label(ui, palette, brand);
    ui.add(
        egui::Label::new(
            RichText::new(&machine.name)
                .font(FontId::new(34.0, FontFamily::Name(fonts::SERIF.into())))
                .color(palette.ink),
        )
        .selectable(false),
    );
    let max_hoop = model::largest_hoop(machine).map_or_else(
        || tr("send.no_hoops").to_owned(),
        |hoop| {
            tr_args(
                "send.max_hoop",
                &[(
                    "size",
                    &model::hoop_size_text(hoop.width_mm, hoop.height_mm),
                )],
            )
        },
    );
    ui.add(
        egui::Label::new(
            RichText::new(max_hoop)
                .font(FontId::new(12.5, FontFamily::Proportional))
                .color(palette.ink2),
        )
        .selectable(false),
    );
}

fn connection_section(ui: &mut Ui, palette: &Palette, state: &State, actions: &mut Vec<Action>) {
    section_label(ui, palette, tr("send.section_connection"));
    let current = state.conn.unwrap_or(Connection::Usb);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = ScreenVec2::new(6.0, 6.0);
        let mut buttons: Vec<(Connection, &'static str)> = Vec::new();
        if cfg!(target_arch = "wasm32") {
            buttons.push((Connection::Download, tr("send.conn_download")));
        } else {
            buttons.push((Connection::Usb, tr("send.conn_usb")));
            buttons.push((Connection::Folder, tr("send.conn_folder")));
        }
        for (conn, label) in buttons {
            let selected = current == conn;
            let response = ui
                .add(theme::small_button(label).selected(selected))
                .accessible_name(label);
            if response.clicked() && !selected {
                actions.push(Action::PickConn(conn));
            }
        }
        let wifi_label = tr("send.conn_wifi");
        let wifi = ui
            .add_enabled(false, theme::small_button(wifi_label))
            .accessible_name(wifi_label)
            .on_disabled_hover_text(tr("send.wifi_reason"));
        let _ = wifi;
    });
    widgets::muted_text(ui, palette, tr("send.wifi_reason"));

    if cfg!(target_arch = "wasm32") {
        if current == Connection::Download {
            widgets::muted_text(ui, palette, tr("send.download_hint"));
        }
        return;
    }

    match current {
        Connection::Usb => {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                section_label(ui, palette, tr("send.section_drives"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = tr("send.refresh_drives");
                    if ui
                        .add(theme::small_button(label))
                        .accessible_name(label)
                        .clicked()
                    {
                        actions.push(Action::RefreshDrives);
                    }
                });
            });
            if state.drives.is_empty() {
                widgets::muted_text(ui, palette, tr("send.no_drive"));
            } else {
                let active = active_drive_index(&state.drives, state.selected_drive.as_deref());
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (index, drive) in state.drives.iter().enumerate() {
                        let label = drive_row_label(drive);
                        let selected = active == Some(index);
                        let response = ui
                            .add(theme::small_button(&label).selected(selected))
                            .accessible_name(label.as_str());
                        if response.clicked() && !selected {
                            actions.push(Action::PickDrive(drive.mount.clone()));
                        }
                    }
                });
            }
        }
        Connection::Folder => {
            ui.add_space(4.0);
            if let Some(path) = &state.folder {
                ui.add(
                    egui::Label::new(
                        RichText::new(path.to_string_lossy())
                            .font(FontId::new(11.5, FontFamily::Monospace))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
                let label = tr("send.change_folder");
                if ui
                    .add(theme::small_button(label))
                    .accessible_name(label)
                    .clicked()
                {
                    actions.push(Action::PickFolder);
                }
            } else {
                widgets::muted_text(ui, palette, tr("send.folder_none"));
                let label = tr("send.choose_folder");
                if ui
                    .add(theme::small_button(label))
                    .accessible_name(label)
                    .clicked()
                {
                    actions.push(Action::PickFolder);
                }
            }
        }
        Connection::Download => {}
    }
}

fn format_section(
    ui: &mut Ui,
    palette: &Palette,
    machine: &MachineProfile,
    actions: &mut Vec<Action>,
) {
    section_label(ui, palette, tr("send.section_format"));
    let format_text = files::format_label(machine.format);
    let current = tr_args("send.current_format", &[("format", &format_text)]);
    let (rect, response) = ui.allocate_exact_size(
        ScreenVec2::new(ui.available_width().max(40.0), 38.0),
        Sense::hover(),
    );
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        format_text,
        fonts::mono_medium(28.0),
        palette.ink,
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, current.as_str()));
    widgets::muted_text(ui, palette, format_note(machine.format));
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = ScreenVec2::new(6.0, 6.0);
        let formats: Vec<Format> = preset(&machine.preset)
            .map(|preset| preset.formats().collect())
            .unwrap_or_else(|| vec![machine.format]);
        for format in formats {
            let label = files::format_label(format);
            let selected = machine.format == format;
            let response = ui
                .add(theme::small_button(&label).selected(selected))
                .accessible_name(label.as_str());
            if response.clicked() && !selected {
                actions.push(Action::PickFormat(format));
            }
        }
    });
}

fn hoop_section(
    ui: &mut Ui,
    palette: &Palette,
    state: &State,
    machine: &MachineProfile,
    resolved_hoop: Option<&(usize, OwnedHoop, bool)>,
    actions: &mut Vec<Action>,
) {
    section_label(ui, palette, tr("send.section_hoop"));
    if machine.hoops.is_empty() {
        widgets::muted_text(ui, palette, tr("send.no_hoops_add"));
        return;
    }
    let selected_index = resolved_hoop.map(|(index, _, _)| *index);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = ScreenVec2::new(6.0, 6.0);
        for (index, hoop) in machine.hoops.iter().enumerate() {
            let label = hoop_chip_label(hoop);
            let selected = selected_index == Some(index);
            let response = ui
                .add(theme::small_button(&label).selected(selected))
                .accessible_name(label.as_str());
            if response.clicked() && !selected {
                actions.push(Action::PickHoop(index));
            }
        }
    });
    if state.selected_hoop.is_none()
        && let Some((_, _, auto_fits)) = resolved_hoop
    {
        let hint = if *auto_fits {
            tr("send.hoop_auto")
        } else {
            tr("send.hoop_auto_largest")
        };
        widgets::muted_text(ui, palette, hint);
    }
}

fn compatibility_section(
    ui: &mut Ui,
    palette: &Palette,
    computed: &Computed,
    issues: &[ricuci_doc::check::Issue],
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        section_label(ui, palette, tr("send.section_compat"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !computed.files.is_empty() {
                let verdict = computed.verdict();
                let (text, color) = verdict_badge(verdict, computed, palette);
                let _ = check::badge_widget(ui, &text, color);
            }
        });
    });

    ui.horizontal_wrapped(|ui| {
        section_label(ui, palette, tr("send.check_section"));
        let (text, color) = if issues.is_empty() {
            (tr("check.ready").to_owned(), palette.ok)
        } else {
            (
                check::count_text(issues.len()),
                check::semaphore_color(
                    Some(
                        issues
                            .iter()
                            .map(|issue| issue.severity)
                            .max()
                            .unwrap_or(Severity::Warning),
                    ),
                    palette,
                ),
            )
        };
        let _ = check::badge_widget(ui, &text, color);
        let label = tr("send.open_check");
        if ui
            .add(theme::small_button(label))
            .accessible_name(label)
            .clicked()
        {
            actions.push(Action::OpenCheck);
        }
    });

    if computed.files.is_empty() {
        let message = empty_list_reason(computed);
        widgets::muted_text(ui, palette, &message);
        return;
    }

    let multiple = computed.files.len() > 1;
    for entry in &computed.files {
        if multiple {
            let label = tr_args("send.compat_file", &[("file", &entry.file.name)]);
            section_label(ui, palette, &label);
        }
        for check in &entry.compat.checks {
            render_check(ui, palette, check);
        }
    }

    if computed.hoop_blocked {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = ScreenVec2::new(8.0, 6.0);
            let percent = computed.fit_percent.unwrap_or(0);
            let shrink_label = tr_args("send.shrink_to", &[("percent", &percent.to_string())]);
            let disabled = if computed.has_blocks {
                Some(tr("send.shrink_blocked_blocks"))
            } else if computed.fit_percent.is_none_or(|value| value < 1) {
                Some(tr("send.shrink_too_large"))
            } else {
                None
            };
            let enabled = disabled.is_none();
            let response = ui
                .add_enabled(enabled, theme::small_button(&shrink_label))
                .accessible_name(shrink_label.as_str());
            let response = match disabled {
                Some(reason) => response.on_disabled_hover_text(reason),
                None => response,
            };
            if response.clicked() && enabled {
                actions.push(Action::Shrink(percent));
            }
            let divide_label = tr("send.divide");
            if ui
                .add(theme::small_button(divide_label))
                .accessible_name(divide_label)
                .clicked()
            {
                actions.push(Action::Divide);
            }
        });
        let reason = if computed.has_blocks {
            Some(tr("send.shrink_blocked_blocks"))
        } else if computed.fit_percent.is_none_or(|value| value < 1) {
            Some(tr("send.shrink_too_large"))
        } else {
            None
        };
        if let Some(reason) = reason {
            ui.add(
                egui::Label::new(
                    RichText::new(reason)
                        .font(FontId::new(11.5, FontFamily::Proportional))
                        .color(palette.warn),
                )
                .wrap(),
            );
        }
    }
}

fn verdict_badge(verdict: Verdict, computed: &Computed, palette: &Palette) -> (String, Color32) {
    match verdict {
        Verdict::Ok => (tr("send.badge_ok").to_owned(), palette.ok),
        Verdict::Warning => (tr("send.badge_warn").to_owned(), palette.warn),
        Verdict::Blocked => {
            if computed.hoop_blocked {
                (tr("send.badge_not_fit").to_owned(), palette.err)
            } else {
                (tr("send.badge_blocked").to_owned(), palette.err)
            }
        }
    }
}

fn render_check(ui: &mut Ui, palette: &Palette, check: &Check) {
    let color = verdict_color(check.verdict, palette);
    match &check.kind {
        CheckKind::Hoop {
            design_mm,
            hoop_mm,
            turned,
        } => {
            let value = tr_args(
                "send.check_hoop_value",
                &[
                    ("design_w", &format::length(design_mm[0])),
                    ("design_h", &format::length(design_mm[1])),
                    ("hoop_w", &format::length(hoop_mm[0])),
                    ("hoop_h", &format::length(hoop_mm[1])),
                ],
            );
            let value = if *turned {
                format!("{value} · {}", tr("send.check_hoop_turned"))
            } else {
                value
            };
            check_row(
                ui,
                palette,
                check.verdict,
                tr("send.check_hoop"),
                &value,
                color,
            );
        }
        CheckKind::Write { error, warnings } => {
            let value = match error {
                Some(error) => model::write_error_text(error).to_owned(),
                None => tr("send.check_write_ok").to_owned(),
            };
            check_row(
                ui,
                palette,
                check.verdict,
                tr("send.check_write"),
                &value,
                color,
            );
            for warning in warnings {
                warning_row(ui, palette, *warning);
            }
        }
        CheckKind::Colors { kept, blocks } => {
            let value = if *kept {
                tr_args(
                    "send.check_colors_kept",
                    &[("blocks", &format::counted(*blocks, format::Counted::Colors))],
                )
            } else {
                tr("send.check_colors_lost").to_owned()
            };
            check_row(
                ui,
                palette,
                check.verdict,
                tr("send.check_colors"),
                &value,
                color,
            );
        }
    }
}

fn warning_row(ui: &mut Ui, palette: &Palette, code: WarningCode) {
    check_row(
        ui,
        palette,
        Verdict::Warning,
        model::warning_text(code),
        tr("send.check_warning_tag"),
        palette.warn,
    );
}

fn check_row(
    ui: &mut Ui,
    palette: &Palette,
    verdict: Verdict,
    label: &str,
    value: &str,
    color: Color32,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (icon_rect, _) = ui.allocate_exact_size(ScreenVec2::new(16.0, 16.0), Sense::hover());
        paint_verdict_icon(ui.painter(), icon_rect.center(), verdict, palette);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(
                    RichText::new(label)
                        .font(FontId::new(12.5, FontFamily::Proportional))
                        .color(palette.ink),
                )
                .wrap(),
            );
            if !value.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(value)
                            .font(FontId::new(10.8, FontFamily::Monospace))
                            .color(color),
                    )
                    .wrap(),
                );
            }
        });
    });
}

fn verdict_color(verdict: Verdict, palette: &Palette) -> Color32 {
    match verdict {
        Verdict::Ok => palette.ink2,
        Verdict::Warning => palette.warn,
        Verdict::Blocked => palette.err,
    }
}

fn paint_verdict_icon(painter: &egui::Painter, center: Pos2, verdict: Verdict, palette: &Palette) {
    let color = match verdict {
        Verdict::Ok => palette.ok,
        Verdict::Warning => palette.warn,
        Verdict::Blocked => palette.err,
    };
    painter.circle_stroke(center, 7.0, Stroke::new(1.8, color));
    match verdict {
        Verdict::Ok => {
            painter.line_segment(
                [
                    Pos2::new(center.x - 3.2, center.y + 0.1),
                    Pos2::new(center.x - 0.8, center.y + 2.6),
                ],
                Stroke::new(1.8, color),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - 0.8, center.y + 2.6),
                    Pos2::new(center.x + 3.6, center.y - 2.4),
                ],
                Stroke::new(1.8, color),
            );
        }
        Verdict::Warning => {
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y - 3.6),
                    Pos2::new(center.x, center.y + 0.6),
                ],
                Stroke::new(1.8, color),
            );
            painter.circle_filled(Pos2::new(center.x, center.y + 3.1), 1.1, color);
        }
        Verdict::Blocked => {
            painter.line_segment(
                [
                    Pos2::new(center.x - 3.0, center.y - 3.0),
                    Pos2::new(center.x + 3.0, center.y + 3.0),
                ],
                Stroke::new(1.8, color),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + 3.0, center.y - 3.0),
                    Pos2::new(center.x - 3.0, center.y + 3.0),
                ],
                Stroke::new(1.8, color),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Modals: machine editor, delete confirmation, replace confirmation
// ---------------------------------------------------------------------------

fn modal_windows(
    ctx: &egui::Context,
    palette: &Palette,
    state: &mut State,
    actions: &mut Vec<Action>,
) {
    if state.draft.is_some() {
        let mut draft_action: Option<DraftAction> = None;
        let modal = egui::Modal::new(egui::Id::unique("send_machine_modal"))
            .backdrop_color(Color32::from_black_alpha(90))
            .frame(
                Frame::NONE
                    .fill(palette.panel)
                    .stroke(Stroke::new(1.0, palette.line2))
                    .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                if let Some(draft) = state.draft.as_mut() {
                    draft_contents(ui, palette, draft, &mut draft_action);
                }
            });
        match draft_action {
            Some(DraftAction::Save(profile)) => actions.push(Action::SaveDraft(profile)),
            Some(DraftAction::Cancel) => actions.push(Action::CancelDraft),
            None if modal.should_close() => actions.push(Action::CancelDraft),
            None => {}
        }
    }

    if let Some(confirm) = state.delete_confirm.clone() {
        let name = confirm.name;
        let mut choice: Option<bool> = None;
        let modal = egui::Modal::new(egui::Id::unique("send_delete_modal"))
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
                ui.add(
                    egui::Label::new(
                        RichText::new(tr_args("machines.delete_title", &[("name", &name)]))
                            .font(fonts::sans_medium(16.0))
                            .color(palette.ink),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("machines.delete_body"))
                            .font(FontId::new(12.5, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let confirm_label = tr("machines.delete_confirm");
                    if ui
                        .add(theme::button(confirm_label))
                        .accessible_name(confirm_label)
                        .clicked()
                    {
                        choice = Some(true);
                    }
                    let cancel_label = tr("machines.delete_cancel");
                    if ui
                        .add(theme::button(cancel_label))
                        .accessible_name(cancel_label)
                        .clicked()
                    {
                        choice = Some(false);
                    }
                });
            });
        match choice {
            Some(true) => actions.push(Action::DeleteMachine),
            Some(false) => actions.push(Action::CancelDelete),
            None if modal.should_close() => actions.push(Action::CancelDelete),
            None => {}
        }
    }

    if state.pending_replace.is_some() {
        let first_frame = state.exists_since == Some(ctx.cumulative_frame_nr());
        let names = state
            .pending_replace
            .as_ref()
            .map(|pending| pending.names.join("\n"))
            .unwrap_or_default();
        let mut choice: Option<bool> = None;
        let modal = egui::Modal::new(egui::Id::unique("send_exists_modal"))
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
                    RichText::new(tr("send.exists_title"))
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
                        RichText::new(tr("send.exists_body"))
                            .font(FontId::new(12.5, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let replace_label = tr("send.replace");
                    if ui
                        .add(theme::button(replace_label))
                        .accessible_name(replace_label)
                        .clicked()
                    {
                        choice = Some(true);
                    }
                    let cancel_label = tr("send.cancel");
                    if ui
                        .add(theme::button(cancel_label))
                        .accessible_name(cancel_label)
                        .clicked()
                    {
                        choice = Some(false);
                    }
                });
            });
        match choice {
            Some(true) => actions.push(Action::ReplaceExists),
            Some(false) => actions.push(Action::CancelExists),
            None if !first_frame && modal.should_close() => {
                actions.push(Action::CancelExists);
            }
            None => {}
        }
    }
}

#[derive(Clone, Debug)]
enum DraftAction {
    Save(MachineProfile),
    Cancel,
}

fn draft_contents(
    ui: &mut Ui,
    palette: &Palette,
    draft: &mut MachineDraft,
    action: &mut Option<DraftAction>,
) {
    ui.set_width(600.0);
    let title = if draft.editing {
        tr("machines.form_title_edit")
    } else {
        tr("machines.form_title_add")
    };
    ui.add(
        egui::Label::new(
            RichText::new(title)
                .font(FontId::new(22.0, FontFamily::Name(fonts::SERIF.into())))
                .color(palette.ink),
        )
        .selectable(false),
    );
    ui.add_space(6.0);

    let max_height = (ui.ctx().content_rect().height() - 220.0).max(220.0);
    egui::ScrollArea::vertical()
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;

            ui.label(
                RichText::new(tr("machines.field_name_title"))
                    .font(fonts::sans_medium(11.5))
                    .color(palette.ink2),
            );
            let name_response = ui
                .add(
                    egui::TextEdit::singleline(&mut draft.name)
                        .hint_text(tr("machines.field_name_hint"))
                        .desired_width(ui.available_width()),
                )
                .accessible_name(tr("machines.field_name"));
            if draft.focus_name {
                name_response.request_focus();
                draft.focus_name = false;
            }

            ui.add_space(4.0);
            ui.label(
                RichText::new(tr("machines.field_brand"))
                    .font(fonts::sans_medium(11.5))
                    .color(palette.ink2),
            );
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = ScreenVec2::new(5.0, 5.0);
                for preset in &BRAND_PRESETS {
                    let selected = draft.preset == preset.id;
                    let name = tr_args("machines.brand_option", &[("brand", preset.brand)]);
                    let response = ui
                        .add(theme::small_button(preset.brand).selected(selected))
                        .accessible_name(name.as_str());
                    if response.clicked() && !selected {
                        draft.preset = preset.id.to_owned();
                        draft.format = preset.format;
                        draft.hoops.clear();
                        draft.error = None;
                    }
                }
            });

            ui.add_space(2.0);
            ui.label(
                RichText::new(tr("machines.field_format"))
                    .font(fonts::sans_medium(11.5))
                    .color(palette.ink2),
            );
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = ScreenVec2::new(5.0, 5.0);
                let formats: Vec<Format> = draft
                    .preset()
                    .map(|preset| preset.formats().collect())
                    .unwrap_or_default();
                for format in formats {
                    let selected = draft.format == format;
                    let visible = files::format_label(format);
                    let name = tr_args("machines.format_option", &[("format", &visible)]);
                    let response = ui
                        .add(theme::small_button(&visible).selected(selected))
                        .accessible_name(name.as_str());
                    if response.clicked() && !selected {
                        draft.format = format;
                    }
                }
            });

            ui.add_space(4.0);
            ui.label(
                RichText::new(tr("machines.field_hoops"))
                    .font(fonts::sans_medium(11.5))
                    .color(palette.ink2),
            );
            widgets::muted_text(ui, palette, tr("machines.catalog_hint"));
            if let Some(preset) = draft.preset() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = ScreenVec2::new(14.0, 4.0);
                    for hoop in preset.hoops() {
                        let size = tr_args(
                            "machines.hoop_size",
                            &[
                                ("width", &format::length(f64::from(hoop.width) / 10.0)),
                                ("height", &format::length(f64::from(hoop.height) / 10.0)),
                            ],
                        );
                        let label = tr_args("machines.hoop_checkbox", &[("size", &size)]);
                        let mut checked = draft
                            .hoops
                            .iter()
                            .any(|owned| same_catalog_hoop(owned, hoop));
                        let response = ui
                            .checkbox(&mut checked, &label)
                            .accessible_name(label.as_str());
                        if response.changed() {
                            if checked {
                                draft.hoops.push(OwnedHoop {
                                    width_mm: f64::from(hoop.width) / 10.0,
                                    height_mm: f64::from(hoop.height) / 10.0,
                                    name: hoop.name.to_owned(),
                                });
                            } else {
                                draft.hoops.retain(|owned| !same_catalog_hoop(owned, hoop));
                            }
                            draft.error = None;
                        }
                    }
                });
            }
            let custom: Vec<OwnedHoop> = draft
                .hoops
                .iter()
                .filter(|owned| {
                    !draft.preset().is_some_and(|preset| {
                        preset
                            .hoops()
                            .iter()
                            .any(|hoop| same_catalog_hoop(owned, hoop))
                    })
                })
                .cloned()
                .collect();
            for owned in custom {
                ui.horizontal(|ui| {
                    let label = tr_args(
                        "machines.hoop_custom_row",
                        &[
                            (
                                "name",
                                if owned.name.trim().is_empty() {
                                    tr("machines.hoop_unnamed")
                                } else {
                                    owned.name.trim()
                                },
                            ),
                            (
                                "size",
                                &tr_args(
                                    "machines.hoop_size",
                                    &[
                                        ("width", &format::length(owned.width_mm)),
                                        ("height", &format::length(owned.height_mm)),
                                    ],
                                ),
                            ),
                        ],
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&label)
                                .font(FontId::new(11.5, FontFamily::Monospace))
                                .color(palette.ink2),
                        )
                        .selectable(false),
                    );
                    let remove_label = tr_args("machines.remove_hoop", &[("name", &owned.name)]);
                    if ui
                        .add(theme::small_button(tr("machines.remove")))
                        .accessible_name(remove_label.as_str())
                        .clicked()
                    {
                        draft.hoops.retain(|h| !same_owned_hoop(h, &owned));
                    }
                });
            }

            ui.add_space(4.0);
            ui.label(
                RichText::new(tr("machines.custom_title"))
                    .font(fonts::sans_medium(11.5))
                    .color(palette.ink2),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(
                    egui::TextEdit::singleline(&mut draft.custom_width)
                        .hint_text(tr("machines.custom_width"))
                        .desired_width(60.0),
                )
                .accessible_name(tr("machines.custom_width"));
                ui.add(
                    egui::TextEdit::singleline(&mut draft.custom_height)
                        .hint_text(tr("machines.custom_height"))
                        .desired_width(60.0),
                )
                .accessible_name(tr("machines.custom_height"));
                ui.add(
                    egui::TextEdit::singleline(&mut draft.custom_name)
                        .hint_text(tr("machines.custom_name"))
                        .desired_width(170.0),
                )
                .accessible_name(tr("machines.custom_name"));
                let add_label = tr("machines.custom_add");
                if ui
                    .add(theme::small_button(add_label))
                    .accessible_name(add_label)
                    .clicked()
                {
                    draft.add_custom_hoop();
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(tr("machines.field_speed_title"))
                        .font(fonts::sans_medium(11.5))
                        .color(palette.ink2),
                );
                ui.add(
                    egui::DragValue::new(&mut draft.speed)
                        .range(100.0..=2000.0)
                        .speed(10.0)
                        .suffix(format!(" {}", tr("machines.speed_unit"))),
                )
                .accessible_name(tr("machines.field_speed"));
            });

            ui.add_space(4.0);
            ui.label(
                RichText::new(tr("machines.field_destination"))
                    .font(fonts::sans_medium(11.5))
                    .color(palette.ink2),
            );
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = ScreenVec2::new(5.0, 5.0);
                for (dest, visible, accessible) in [
                    (
                        DraftDestination::Usb,
                        tr("machines.dest_usb"),
                        tr("machines.dest_usb_option"),
                    ),
                    (
                        DraftDestination::Folder,
                        tr("machines.dest_folder"),
                        tr("machines.dest_folder_option"),
                    ),
                    (
                        DraftDestination::Download,
                        tr("machines.dest_download"),
                        tr("machines.dest_download_option"),
                    ),
                ] {
                    // Only the browser downloads (ADR 0023, point 6).
                    if dest == DraftDestination::Download && !cfg!(target_arch = "wasm32") {
                        continue;
                    }
                    let selected = draft.destination == dest;
                    let response = ui
                        .add(theme::small_button(visible).selected(selected))
                        .accessible_name(accessible);
                    if response.clicked() && !selected {
                        draft.destination = dest;
                    }
                }
            });
            if draft.destination == DraftDestination::Folder {
                ui.label(
                    RichText::new(tr("machines.folder_path_title"))
                        .font(fonts::sans_medium(11.5))
                        .color(palette.ink2),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut draft.folder_path)
                        .hint_text(tr("machines.folder_path_hint"))
                        .desired_width(ui.available_width()),
                )
                .accessible_name(tr("machines.folder_path"));
            }

            if let Some(error) = &draft.error {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(error)
                            .font(FontId::new(12.0, FontFamily::Proportional))
                            .color(palette.err),
                    )
                    .wrap(),
                );
            }
        });

    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let save_label = tr("machines.save");
        if ui
            .add(primary_button(palette, save_label, 0.0))
            .accessible_name(save_label)
            .clicked()
            && let Some(profile) = draft.profile()
        {
            *action = Some(DraftAction::Save(profile));
        }
        let cancel_label = tr("machines.cancel");
        if ui
            .add(theme::button(cancel_label))
            .accessible_name(cancel_label)
            .clicked()
        {
            *action = Some(DraftAction::Cancel);
        }
    });
}
