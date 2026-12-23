// SPDX-License-Identifier: AGPL-3.0-or-later

//! Production queue (ADR 0023), mockup `Coda.dc.html`: open orders, numbers
//! of the day, one lane per machine with the estimated end and «Raggruppa per
//! colore», the detail of the selected job with pieces made, machine, threads,
//! notes, «Sagoma» and «Invia».
//!
//! The page derives the lanes from the store on each frame; 2000 jobs take
//! under a frame in release. Writes go through [`QueueStore`]: a failed save
//! rolls the store back and shows the message.
//!
//! «Invia» writes only the frozen design, checked as the Send page does
//! ([`prepare`]): everything that stops it is known before the click and is
//! checked again after it. Names come from a file: each is drawn on one line,
//! cut to its place.

mod prepare;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Modal,
    Pos2, Rect, Response, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
    Vec2, WidgetInfo,
};
use ricuci_print::{Garment, PlacementOptions, placement_sheet, to_pdf};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::app::RicuciApp;
use crate::files;
use crate::fonts;
use crate::format::LocalNow;
use crate::format::{self, Counted};
use crate::i18n::{tr, tr_args};
use crate::machines::MachineProfile;
#[cfg(not(target_arch = "wasm32"))]
use crate::machines::PreferredDestination;
use crate::pages::Page;
use crate::panels::widgets;
use crate::queue::{JOB_CHANGE_MIN, Job, Order, QueueError, QueueStore};
use crate::send::{self, Destination, SendError, SendEvent};
use crate::theme::{self, Palette};

use prepare::{Block as SendBlock, JobCopy, Preparation, Prepared};

const LEFT_WIDTH: f32 = 300.0;
const RIGHT_WIDTH: f32 = 330.0;
const LANE_LABEL_WIDTH: f32 = 170.0;
const LANE_HEIGHT: f32 = 84.0;
const DAY_START_MIN: f64 = 8.0 * 60.0;
const DAY_END_MIN: f64 = 19.0 * 60.0;
const DAY_SPAN_MIN: f64 = DAY_END_MIN - DAY_START_MIN;
const DEFAULT_SPEED: f64 = 700.0;
/// Designs named on the card of an order.
const CARD_DESIGNS: usize = 3;
/// Threads listed in the detail of a job.
const MAX_THREAD_ROWS: usize = 48;
/// Characters of a name laid out on one line: more never fit.
const MAX_LINE_CHARS: usize = 80;
/// Seconds without typing after which the notes are saved.
const NOTES_PAUSE_S: f64 = 1.0;

/// `text` cut to [`MAX_LINE_CHARS`], so that a long one costs no layout.
fn short(text: &str) -> String {
    match text.char_indices().nth(MAX_LINE_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// Paints `text` on one line from `left`, centred on its height, cut with
/// «…» at `width`.
fn line(painter: &egui::Painter, left: Pos2, width: f32, text: &str, font: FontId, color: Color32) {
    if width < 4.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(short(text), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = painter.layout_job(job);
    let top = left.y - galley.size().y * 0.5;
    painter.galley(Pos2::new(left.x, top), galley, color);
}

/// Order colours of the form, in the order of the swatches.
const ORDER_COLORS: [u32; 6] = [
    0x2F_55_D4, 0x1F_8A_5B, 0xB9_97_5B, 0xE2_70_2F, 0xC0_39_2B, 0x8E_44_AD,
];

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_queue_state")
}

/// Colours of the swatches, with their translated names.
fn color_name(index: usize) -> &'static str {
    match index {
        0 => tr("queue.color_blue"),
        1 => tr("queue.color_green"),
        2 => tr("queue.color_gold"),
        3 => tr("queue.color_orange"),
        4 => tr("queue.color_red"),
        _ => tr("queue.color_plum"),
    }
}

impl LocalNow {
    fn due_key(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    fn header_date(self) -> String {
        format!("{:02}/{:02}/{:04}", self.day, self.month, self.year)
    }

    fn clock(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    fn minutes_since_midnight(self) -> f64 {
        f64::from(self.hour) * 60.0 + f64::from(self.minute)
    }
}

/// A calendar day `YYYY-MM-DD` as `(year, month, day)`.
/// The delivery day as the form writes it, `GG/MM/AAAA` (also with `.` or
/// `-`, and one-digit day or month), as the store keeps it, `AAAA-MM-GG`.
/// Any other text goes on as it is: the store refuses it.
fn due_from_form(text: &str) -> String {
    let text = text.trim();
    let parts: Vec<&str> = text.split(['/', '.', '-']).collect();
    if let [day, month, year] = parts[..]
        && (1..=2).contains(&day.len())
        && (1..=2).contains(&month.len())
        && year.len() == 4
        && [day, month, year]
            .iter()
            .all(|part| part.bytes().all(|b| b.is_ascii_digit()))
    {
        return format!("{year}-{month:0>2}-{day:0>2}");
    }
    text.to_owned()
}

/// The stored day `AAAA-MM-GG` as the form writes it, `GG/MM/AAAA`.
fn due_to_form(day: &str) -> String {
    match parse_date(day) {
        Some((year, month, day)) => format!("{day:02}/{month:02}/{year:04}"),
        None => day.to_owned(),
    }
}

fn parse_date(day: &str) -> Option<(i32, u32, u32)> {
    let bytes = day.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| day.get(range)?.parse::<u32>().ok();
    let year = i32::try_from(number(0..4)?).ok()?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    ((1..=days).contains(&day)).then_some((year, month, day))
}

fn date_tuple(now: LocalNow) -> (i32, u32, u32) {
    (now.year, now.month, now.day)
}

fn due_state(order: &Order, now: LocalNow, remaining: u64) -> Option<&'static str> {
    let due = order.due.as_deref()?;
    let parsed = parse_date(due)?;
    let due_tuple = parsed;
    let today = date_tuple(now);
    if due_tuple == today && remaining > 0 {
        Some(tr("queue.due_today"))
    } else if due_tuple < today && remaining > 0 {
        Some(tr("queue.due_overdue"))
    } else {
        None
    }
}

fn due_badge(order: &Order, now: LocalNow, remaining: u64) -> (String, Option<&'static str>) {
    if let Some(state) = due_state(order, now, remaining) {
        return (state.to_owned(), Some(state));
    }
    match order.due.as_deref().and_then(parse_date) {
        Some((_, month, day)) => (format!("{day:02}/{month:02}"), None),
        None => (String::new(), None),
    }
}

/// What the detail and the lane blocks need of a job.
#[derive(Clone, Debug)]
struct Block {
    job_id: u64,
    design: String,
    color: u32,
    left: u32,
    start_min: f64,
    dur_min: f64,
    missing: bool,
}

#[derive(Clone, Debug)]
struct Lane {
    name: String,
    meta: String,
    blocks: Vec<Block>,
    end_min: f64,
    changes: usize,
}

/// Everything the page derives from the store in one pass.
#[derive(Clone, Debug, Default)]
struct Schedule {
    lanes: Vec<Lane>,
    changes: usize,
    ungrouped_changes: usize,
    total_minutes: f64,
    pieces_left: u64,
    due_today: usize,
    order_count: usize,
    machine_count: usize,
    jobs_scheduled: usize,
}

fn piece_minutes(job: &Job, speed: f64) -> f64 {
    let speed = if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        DEFAULT_SPEED
    };
    let piece_s = job.summary.piece_s;
    if !piece_s.is_finite() || piece_s <= 0.0 {
        0.0
    } else {
        piece_s / 60.0 * (DEFAULT_SPEED / speed)
    }
}

fn first_thread_rgb(job: &Job) -> Option<u32> {
    job.summary
        .threads
        .first()
        .map(|thread| thread.rgb & 0x00FF_FFFF)
}

fn last_thread_rgb(job: &Job) -> Option<u32> {
    job.summary
        .threads
        .last()
        .map(|thread| thread.rgb & 0x00FF_FFFF)
}

fn first_thread_key(job: &Job) -> (u8, u32, String) {
    match job.summary.threads.first() {
        Some(thread) => (
            0,
            thread.rgb & 0x00FF_FFFF,
            thread.description.clone().unwrap_or_default(),
        ),
        None => (1, 0, String::new()),
    }
}

fn lane_changes(jobs: &[&Job]) -> usize {
    let mut changes = 0usize;
    let mut previous_last: Option<u32> = None;
    for job in jobs {
        let first = first_thread_rgb(job);
        if let Some(previous) = previous_last
            && first != Some(previous)
        {
            changes += 1;
        }
        previous_last = last_thread_rgb(job);
    }
    changes
}

fn assigned_machine(job: &Job, machines: &[MachineProfile]) -> Option<u64> {
    job.machine
        .filter(|id| machines.iter().any(|machine| machine.id == *id))
}

fn build_lane(
    jobs: &[&Job],
    orders: &HashMap<u64, &Order>,
    speed: f64,
    group: bool,
    copies: &HashSet<u64>,
) -> (Vec<Block>, f64, usize) {
    let mut lane_jobs: Vec<&Job> = jobs.to_vec();
    if group {
        lane_jobs.sort_by_key(|job| first_thread_key(job));
    }
    let changes = lane_changes(&lane_jobs);
    let mut blocks = Vec::with_capacity(lane_jobs.len());
    let mut t = 0.0;
    for (index, job) in lane_jobs.iter().enumerate() {
        if index > 0 {
            t += JOB_CHANGE_MIN;
        }
        let left = job.pieces.saturating_sub(job.done);
        let dur = f64::from(left) * piece_minutes(job, speed);
        let color = orders
            .get(&job.order)
            .map_or(0x5A_57_4F, |order| order.color & 0x00FF_FFFF);
        let missing = !copies.contains(&job.id);
        blocks.push(Block {
            job_id: job.id,
            design: job.design.clone(),
            color,
            left,
            start_min: t,
            dur_min: dur,
            missing,
        });
        t += dur;
    }
    (blocks, t, changes)
}

fn build_schedule(
    queue: &QueueStore,
    machines: &[MachineProfile],
    group: bool,
    now: LocalNow,
    copies: &HashSet<u64>,
) -> Schedule {
    let jobs = queue.jobs();
    let mut orders: HashMap<u64, &Order> = HashMap::new();
    for order in queue.orders() {
        orders.insert(order.id, order);
    }
    let today = now.due_key();
    let mut out = Schedule {
        order_count: queue.orders().len(),
        machine_count: machines.len(),
        jobs_scheduled: jobs.len(),
        ..Schedule::default()
    };
    for job in jobs {
        out.pieces_left += u64::from(job.pieces.saturating_sub(job.done));
        if let Some(order) = orders.get(&job.order)
            && order.due.as_deref() == Some(today.as_str())
            && job.pieces > job.done
        {
            out.due_today += 1;
        }
    }
    let mut definitions: Vec<(Option<u64>, String, String, f64)> = machines
        .iter()
        .map(|machine| {
            let meta = lane_meta(machine);
            (
                Some(machine.id),
                machine.name.clone(),
                meta,
                machine.stitches_per_minute,
            )
        })
        .collect();
    definitions.push((
        None,
        tr("queue.lane_unassigned").to_owned(),
        tr("queue.lane_unassigned_meta").to_owned(),
        DEFAULT_SPEED,
    ));
    let mut lanes = Vec::with_capacity(definitions.len());
    for (machine_id, name, meta, speed) in definitions {
        let lane_jobs: Vec<&Job> = jobs
            .iter()
            .filter(|job| assigned_machine(job, machines) == machine_id)
            .collect();
        let ungrouped = lane_changes(&lane_jobs);
        let (blocks, end_min, changes) = build_lane(&lane_jobs, &orders, speed, group, copies);
        out.ungrouped_changes += ungrouped;
        out.changes += changes;
        out.total_minutes += end_min;
        lanes.push(Lane {
            name,
            meta,
            blocks,
            end_min,
            changes,
        });
    }
    out.lanes = lanes;
    out
}

fn lane_meta(machine: &MachineProfile) -> String {
    let format_name = files::format_label(machine.format);
    let largest = machine
        .hoops
        .iter()
        .max_by(|a, b| (a.width_mm * a.height_mm).total_cmp(&(b.width_mm * b.height_mm)));
    match largest {
        Some(hoop) => tr_args(
            "queue.lane_meta",
            &[
                ("format", &format_name),
                (
                    "hoop",
                    &format!(
                        "{} × {} mm",
                        format::length(hoop.width_mm),
                        format::length(hoop.height_mm)
                    ),
                ),
            ],
        ),
        None => tr_args("queue.lane_no_hoop", &[("format", &format_name)]),
    }
}

fn duration_text(minutes: f64) -> String {
    let total = minutes.round().max(0.0);
    let total = if total.is_finite() { total as i64 } else { 0 };
    let hours = total / 60;
    let mins = total % 60;
    tr_args(
        "queue.time_hm",
        &[
            ("hours", &hours.to_string()),
            ("minutes", &format!("{mins:02}")),
        ],
    )
}

fn end_text(end_min: f64) -> String {
    let clock = (DAY_START_MIN + end_min).round();
    let clock = if clock.is_finite() { clock as i64 } else { 0 };
    let hours = clock / 60;
    let minutes = clock % 60;
    let time = format!("{hours:02}:{minutes:02}");
    if clock > 19 * 60 {
        tr_args("queue.lane_end_overtime", &[("time", &time)])
    } else {
        tr_args("queue.lane_end", &[("time", &time)])
    }
}

#[derive(Clone, Debug)]
struct OrderForm {
    client: String,
    due: String,
    color: u32,
    error: Option<String>,
}

impl Default for OrderForm {
    fn default() -> Self {
        Self {
            client: String::new(),
            due: String::new(),
            color: ORDER_COLORS[0],
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
enum Dialog {
    NewOrder(OrderForm),
    EditOrder(u64, OrderForm),
    ConfirmDeleteOrder(u64),
    ConfirmDeleteJob(u64),
}

/// Persistent state of the page between frames.
#[derive(Clone, Debug, Default)]
struct State {
    last_frame: u64,
    selected_job: Option<u64>,
    selected_order: Option<u64>,
    group_by_color: bool,
    dialog: Option<Dialog>,
    notes_edit: Option<NotesEdit>,
    machine_menu: Option<u64>,
    /// The jobs with a copy, for a copy revision of the store.
    copies: Option<(u64, Arc<HashSet<u64>>)>,
    preparation: Preparation,
}

/// Notes typed and not saved, or refused by the last save.
#[derive(Clone, Debug)]
struct NotesEdit {
    job: u64,
    text: String,
    /// Time of the last key, s; `None` once a save was tried.
    typed: Option<f64>,
}

impl State {
    fn fresh() -> Self {
        Self::default()
    }

    /// The copy of `job` turned out missing or changed.
    fn mark_missing(&mut self, job: u64) {
        if let Some((_, copies)) = &mut self.copies
            && copies.contains(&job)
        {
            Arc::make_mut(copies).remove(&job);
        }
    }

    /// Saves the notes that wait. Refused ones stay in the field, saved at
    /// the next change.
    fn save_notes(&mut self, app: &mut RicuciApp) {
        let Some(edit) = &mut self.notes_edit else {
            return;
        };
        if edit.typed.take().is_none() {
            return;
        }
        match app.queue.set_job_notes(edit.job, &edit.text) {
            Ok(()) => self.notes_edit = None,
            Err(error) => app.show_notice(queue_error_text(&error), true),
        }
    }

    fn select_job(&mut self, app: &mut RicuciApp, job: Option<u64>) {
        self.save_notes(app);
        self.selected_job = job;
        self.notes_edit = None;
        self.machine_menu = None;
    }
}

#[derive(Clone, Debug)]
enum Action {
    SelectJob(u64),
    SelectOrder(u64),
    AddOpenJob(u64),
    OpenEditOrder(u64),
    OpenDeleteOrder(u64),
    OpenDeleteJob(u64),
    SetDone(u64, u32),
    SetPieces(u64, u32),
    SetMachine(u64, Option<u64>),
    SaveNotes,
    MoveJob(u64, i32),
    ConfirmSaveOrder { id: Option<u64>, form: OrderForm },
    ConfirmDeleteOrder(u64),
    ConfirmDeleteJob(u64),
    GenerateSagoma(u64),
    SendJob(u64),
}

fn queue_error_text(error: &QueueError) -> String {
    match error {
        QueueError::Full => tr("queue.error_full").to_owned(),
        QueueError::Invalid(_) => tr("queue.error_invalid").to_owned(),
        QueueError::Unknown(_) => tr("queue.error_unknown").to_owned(),
        QueueError::MissingCopy(_) => tr("queue.copy_missing").to_owned(),
        QueueError::Write => tr("queue.error_write").to_owned(),
        QueueError::Changed => tr("queue.error_changed").to_owned(),
        QueueError::Unreadable => tr("queue.unreadable").to_owned(),
    }
}

fn send_error_text(error: &SendError) -> String {
    match error {
        SendError::Exists(names) => {
            tr_args("queue.send_error_exists", &[("names", &names.join(", "))])
        }
        SendError::Missing => tr("queue.send_error_missing").to_owned(),
        SendError::NoSpace { needed, free } => {
            let mb = |bytes: u64| format::number(bytes as f64 / 1_048_576.0, 1);
            tr_args(
                "queue.send_error_nospace",
                &[("needed", &mb(*needed)), ("free", &mb(*free))],
            )
        }
        SendError::BadName(name) => tr_args("queue.send_error_badname", &[("name", name)]),
        SendError::Write(_) => tr("queue.send_error_write").to_owned(),
        SendError::Verify(_) => tr("queue.send_error_verify").to_owned(),
        SendError::Unsupported => tr("queue.send_error_unsupported").to_owned(),
    }
}

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_else(State::fresh);
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        // The page was left some other way: its last notes are still here.
        state.save_notes(app);
        state = State::fresh();
    }
    state.last_frame = frame;
    app.queue.bind_context(&ctx);
    app.machines.ensure_loaded();
    app.queue.ensure_loaded();
    if let Some(error) = app.queue.take_error() {
        app.show_notice(queue_error_text(&error), true);
    }
    for event in app.sender.poll() {
        match event {
            SendEvent::Done { names } => {
                let text = tr_args("queue.send_done", &[("names", &names.join(", "))]);
                app.show_notice(text, false);
            }
            SendEvent::Failed { error, .. } => {
                let reason = send_error_text(&error);
                let text = tr_args("queue.send_failed", &[("reason", &reason)]);
                app.show_notice(text, true);
            }
        }
    }

    let now = crate::format::local_now();
    let unreadable = app.queue.is_unreadable();
    let loaded = app.queue.is_loaded() && !unreadable;
    let mut new_order_clicked = false;
    let mut toggle_group = false;
    let dialog_open = state.dialog.is_some();
    let mut leave = super::page_header(ui, app, palette, "queue_header", tr("page.queue"), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let new_label = tr("queue.new_order");
        let new_button = ui
            .add_enabled(loaded, primary_button(palette, new_label))
            .accessible_name(new_label);
        if new_button.clicked() && loaded {
            new_order_clicked = true;
        }
        let switch = group_switch(ui, palette, state.group_by_color, loaded);
        if switch.clicked() && loaded {
            toggle_group = true;
        }
        ui.add(
            egui::Label::new(
                RichText::new(now.header_date())
                    .font(FontId::new(12.0, FontFamily::Monospace))
                    .color(palette.ink2),
            )
            .selectable(false),
        );
    });
    if leave && dialog_open {
        // Esc closes the dialog first, then the page.
        state.dialog = None;
        leave = false;
    }
    if toggle_group {
        state.group_by_color = !state.group_by_color;
    }
    if new_order_clicked {
        state.dialog = Some(Dialog::NewOrder(OrderForm::default()));
    }

    if !loaded {
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(palette.bg))
            .show(ui, |ui| {
                ui.add_space((ui.available_height() * 0.5 - 40.0).max(0.0));
                ui.vertical_centered(|ui| {
                    let (text, color) = if unreadable {
                        (tr("queue.unreadable"), palette.err)
                    } else {
                        (tr("queue.loading"), palette.ink2)
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .font(fonts::sans_medium(15.0))
                                .color(color),
                        )
                        .selectable(false),
                    );
                    if unreadable {
                        ui.add_space(12.0);
                        let label = tr("queue.retry");
                        if ui
                            .add(primary_button(palette, label))
                            .accessible_name(label)
                            .clicked()
                        {
                            app.queue.retry();
                            ctx.request_repaint();
                        }
                    }
                });
            });
        if leave {
            ctx.data_mut(|data| data.remove::<State>(id));
            app.page = Page::Editor;
            return;
        }
        ctx.data_mut(|data| data.insert_temp(id, state));
        return;
    }

    // Keep the selections valid after deletions and reloads.
    if !app
        .queue
        .jobs()
        .iter()
        .any(|job| Some(job.id) == state.selected_job)
    {
        // The job of the notes is gone too.
        state.notes_edit = None;
        let first = app.queue.jobs().first().map(|job| job.id);
        state.select_job(app, first);
    }
    if !app
        .queue
        .orders()
        .iter()
        .any(|order| Some(order.id) == state.selected_order)
    {
        state.selected_order = app.queue.orders().first().map(|order| order.id);
    }

    // Copy availability changes only when a copy changes.
    let copy_rev = app.queue.copy_revision();
    if state.copies.as_ref().map(|(rev, _)| *rev) != Some(copy_rev) {
        state.copies = Some((copy_rev, Arc::new(app.queue.jobs_with_copy())));
    }
    let selected_job = state
        .selected_job
        .and_then(|id| app.queue.jobs().iter().find(|job| job.id == id))
        .cloned();
    let selected_order = selected_job
        .as_ref()
        .and_then(|job| {
            app.queue
                .orders()
                .iter()
                .find(|order| order.id == job.order)
        })
        .cloned();
    if let Some(job) = &selected_job {
        app.queue.request_copy(job.id);
    }
    let copy = match &selected_job {
        Some(job) => state.preparation.update(&ctx, app, job),
        None => JobCopy::Missing,
    };
    if let (JobCopy::Missing, Some(job)) = (&copy, &selected_job) {
        state.mark_missing(job.id);
    }
    let copies = state
        .copies
        .as_ref()
        .map(|(_, copies)| Arc::clone(copies))
        .unwrap_or_default();
    let machines = app.machines.machines().to_vec();
    let schedule = build_schedule(&app.queue, &machines, state.group_by_color, now, &copies);
    let mut totals: HashMap<u64, (u64, u64)> = HashMap::new();
    for order in app.queue.orders() {
        totals.insert(order.id, (0, 0));
    }
    for job in app.queue.jobs() {
        if let Some(entry) = totals.get_mut(&job.order) {
            entry.0 += u64::from(job.done.min(job.pieces));
            entry.1 += u64::from(job.pieces);
        }
    }

    let mut actions: Vec<Action> = Vec::new();
    let has_design = !app.editor.document().objects.is_empty();

    egui::Panel::left("queue_left")
        .exact_size(LEFT_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(12, 14)),
        )
        .show(ui, |ui| {
            ui.set_width((LEFT_WIDTH - 24.0).max(40.0));
            left_contents(
                ui,
                &app.queue,
                &mut state,
                palette,
                now,
                &totals,
                has_design,
                &mut actions,
            );
        });

    egui::Panel::right("queue_right")
        .exact_size(RIGHT_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(0, 0)),
        )
        .show(ui, |ui| {
            ui.set_width(RIGHT_WIDTH);
            right_contents(
                ui,
                &mut state,
                palette,
                selected_job.as_ref(),
                selected_order.as_ref(),
                &app.queue,
                &machines,
                &copy,
                app.sender.is_busy(),
                &mut actions,
            );
        });

    egui::CentralPanel::default()
        .frame(
            Frame::NONE
                .fill(palette.bg)
                .inner_margin(Margin::symmetric(18, 16)),
        )
        .show(ui, |ui| {
            center_contents(ui, &schedule, &mut state, palette, now, &mut actions);
        });

    if let Some(dialog) = state.dialog.take() {
        dialog_contents(ui, palette, &app.queue, &mut state, dialog, &mut actions);
    }

    if state
        .notes_edit
        .as_ref()
        .and_then(|edit| edit.typed)
        .is_some_and(|typed| ctx.input(|i| i.time) - typed >= NOTES_PAUSE_S)
    {
        actions.push(Action::SaveNotes);
    }
    if leave && state.dialog.is_none() {
        state.save_notes(app);
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }

    for action in actions {
        apply_action(action, app, &mut state, &ctx, palette);
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

fn primary_button(palette: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text.to_owned())
            .font(fonts::sans_medium(13.0))
            .color(palette.panel),
    )
    .fill(palette.ink)
    .min_size(Vec2::new(0.0, theme::BUTTON_HEIGHT))
    .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
}

fn group_switch(ui: &mut Ui, p: &Palette, checked: bool, enabled: bool) -> Response {
    let label = tr("queue.group_color");
    let font = FontId::new(12.5, FontFamily::Proportional);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), p.ink);
    let label_w = galley.size().x;
    let width = label_w + 8.0 + 34.0 + 11.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    let active = enabled && ui.is_enabled();
    let response = if active {
        response
    } else {
        response.on_disabled_hover_text(tr("queue.loading"))
    };
    let painter = ui.painter();
    let text_color = if active { p.ink } else { p.ink3 };
    painter.galley(
        Pos2::new(rect.left(), rect.center().y - galley.size().y * 0.5),
        ui.painter()
            .layout_no_wrap(label.to_owned(), font, text_color),
        text_color,
    );
    let track = Rect::from_min_size(
        Pos2::new(rect.left() + label_w + 8.0, rect.center().y - 9.0),
        Vec2::new(34.0, 18.0),
    );
    let track_color = if !active {
        p.line
    } else if checked {
        p.acc
    } else {
        p.line2
    };
    painter.rect_filled(track, CornerRadius::same(9), track_color);
    let knob_x = if checked {
        track.right() - 9.0
    } else {
        track.left() + 9.0
    };
    painter.circle_filled(
        Pos2::new(knob_x, track.center().y),
        6.0,
        if active { p.panel_solid } else { p.ink3 },
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(6),
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Outside,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, active, checked, label));
    response.accessible_name(label.to_owned())
}

#[allow(clippy::too_many_arguments)]
fn left_contents(
    ui: &mut Ui,
    queue: &QueueStore,
    state: &mut State,
    p: &Palette,
    now: LocalNow,
    totals: &HashMap<u64, (u64, u64)>,
    has_design: bool,
    actions: &mut Vec<Action>,
) {
    let orders = queue.orders();
    // The first designs of each order, and how many it has.
    let mut designs: HashMap<u64, (Vec<String>, usize)> = HashMap::new();
    for job in queue.jobs() {
        let (names, count) = designs.entry(job.order).or_default();
        if names.len() < CARD_DESIGNS {
            names.push(short(&job.design));
        }
        *count += 1;
    }
    ui.add(
        egui::Label::new(
            RichText::new(tr_args(
                "queue.orders_cap",
                &[("n", &format::count(orders.len()))],
            ))
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
        )
        .selectable(false),
    );
    ui.add_space(4.0);
    let footer = 112.0;
    let list_height = (ui.available_height() - footer).max(80.0);
    if orders.is_empty() {
        ui.add_space(6.0);
        widgets::muted_text(ui, p, tr("queue.no_orders"));
    } else {
        ScrollArea::vertical()
            .id_salt("queue_orders")
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for order in orders {
                    let (done, total) = totals.get(&order.id).copied().unwrap_or((0, 0));
                    let remaining = total.saturating_sub(done);
                    let (caption, more) = match designs.get(&order.id) {
                        None => (tr("queue.order_jobs_none").to_owned(), String::new()),
                        Some((names, count)) => {
                            let more = match count.saturating_sub(names.len()) {
                                0 => String::new(),
                                rest => tr_args("queue.more", &[("n", &format::count(rest))]),
                            };
                            (names.join(" · "), more)
                        }
                    };
                    let response = order_card(
                        ui,
                        p,
                        order,
                        done,
                        total,
                        state.selected_order == Some(order.id),
                        now,
                        remaining,
                        &caption,
                        &more,
                    );
                    if response.clicked() {
                        actions.push(Action::SelectOrder(order.id));
                    }
                }
            });
    }

    ui.add_space(8.0);
    let order_id = state.selected_order;
    let enabled = order_id.is_some() && has_design;
    let reason = if order_id.is_none() {
        tr("queue.reason_no_order")
    } else {
        tr("queue.reason_empty_design")
    };
    let label = tr("queue.add_open");
    let width = ui.available_width();
    let button = ui.add_enabled(
        enabled,
        theme::button(label).min_size(Vec2::new(width, theme::BUTTON_HEIGHT)),
    );
    let button = button.accessible_name(label);
    let button = if enabled {
        button
    } else {
        button.on_disabled_hover_text(reason)
    };
    if button.clicked()
        && let Some(order) = order_id
    {
        actions.push(Action::AddOpenJob(order));
    }

    if let Some(selected) = orders.iter().find(|order| Some(order.id) == order_id) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let edit = tr("queue.edit_order");
            let response = ui.add(theme::small_button(edit)).accessible_name(edit);
            if response.clicked() {
                actions.push(Action::OpenEditOrder(selected.id));
            }
            let delete = tr("queue.delete_order");
            let response = ui.add(theme::small_button(delete)).accessible_name(delete);
            if response.clicked() {
                actions.push(Action::OpenDeleteOrder(selected.id));
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn order_card(
    ui: &mut Ui,
    p: &Palette,
    order: &Order,
    done: u64,
    total: u64,
    selected: bool,
    now: LocalNow,
    remaining: u64,
    caption: &str,
    more: &str,
) -> Response {
    let width = ui.available_width();
    let height = 78.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let radius = CornerRadius::same(12);
    let (badge, badge_state) = due_badge(order, now, remaining);
    let border = if selected {
        Stroke::new(1.5, p.acc)
    } else if badge_state == Some(tr("queue.due_overdue")) {
        Stroke::new(1.5, p.err)
    } else if badge_state == Some(tr("queue.due_today")) {
        Stroke::new(1.5, p.warn)
    } else {
        Stroke::new(1.0, p.line2)
    };
    let fill = if selected {
        p.sel
    } else if response.hovered() {
        p.bg2
    } else {
        p.panel_solid
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Outside,
        );
    }
    let clip = painter.with_clip_rect(rect.shrink(8.0));
    let left = rect.left() + 12.0;
    let top = rect.top() + 10.0;
    let color = color_of(order.color);
    clip.rect_filled(
        Rect::from_min_size(Pos2::new(left, top + 2.0), Vec2::splat(10.0)),
        CornerRadius::same(3),
        color,
    );
    let badge_w = if badge.is_empty() {
        0.0
    } else {
        badge.chars().count() as f32 * 6.2 + 14.0
    };
    let badge_x = rect.right() - 10.0 - badge_w;
    line(
        &clip,
        Pos2::new(left + 18.0, top + 8.0),
        badge_x - 4.0 - (left + 18.0),
        &order.client,
        fonts::sans_medium(13.5),
        p.ink,
    );
    if !badge.is_empty() {
        let (fill, ink) = match badge_state {
            Some(state) if state == tr("queue.due_overdue") => (p.err, p.panel_solid),
            Some(state) if state == tr("queue.due_today") => (p.warn, p.panel_solid),
            _ => (p.bg2, p.ink2),
        };
        let badge_rect =
            Rect::from_min_size(Pos2::new(badge_x, top - 2.0), Vec2::new(badge_w, 18.0));
        clip.rect_filled(badge_rect, CornerRadius::same(9), fill);
        clip.text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            badge,
            fonts::mono_medium(10.0),
            ink,
        );
    }
    // The count of the other designs keeps its place: the names are cut.
    let caption_font = FontId::new(12.0, FontFamily::Proportional);
    let mut caption_right = rect.right() - 12.0;
    if !more.is_empty() {
        let drawn = clip.text(
            Pos2::new(caption_right, top + 24.0),
            Align2::RIGHT_CENTER,
            more,
            caption_font.clone(),
            p.ink2,
        );
        caption_right = drawn.left() - 6.0;
    }
    line(
        &clip,
        Pos2::new(left, top + 24.0),
        caption_right - left,
        caption,
        caption_font,
        p.ink2,
    );
    let bar_left = left;
    let bar_right = rect.right() - 62.0;
    let bar = Rect::from_min_size(
        Pos2::new(bar_left, rect.bottom() - 20.0),
        Vec2::new((bar_right - bar_left).max(10.0), 6.0),
    );
    clip.rect_filled(bar, CornerRadius::same(3), p.line);
    let ratio = if total > 0 {
        (done as f64 / total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = Rect::from_min_size(bar.min, Vec2::new(bar.width() * ratio as f32, bar.height()));
    clip.rect_filled(filled, CornerRadius::same(3), color);
    clip.text(
        Pos2::new(rect.right() - 12.0, rect.bottom() - 17.0),
        Align2::RIGHT_CENTER,
        format!("{done}/{total}"),
        fonts::mono_medium(11.0),
        p.ink2,
    );
    let accessible = tr_args(
        "queue.order_card_name",
        &[
            ("client", &order.client),
            ("done", &format::count(usize::try_from(done).unwrap_or(0))),
            ("total", &format::count(usize::try_from(total).unwrap_or(0))),
        ],
    );
    response
        .widget_info(|| WidgetInfo::selected(Role::Button, true, selected, accessible.as_str()));
    response.accessible_name(accessible)
}

fn color_of(rgb: u32) -> Color32 {
    Color32::from_rgb(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

fn center_contents(
    ui: &mut Ui,
    schedule: &Schedule,
    state: &mut State,
    p: &Palette,
    now: LocalNow,
    actions: &mut Vec<Action>,
) {
    let width = ui.available_width();
    let gap = 12.0;
    let card_w = ((width - gap * 3.0) / 4.0).max(60.0);
    let changes_sub = if state.group_by_color {
        let saved = schedule.ungrouped_changes.saturating_sub(schedule.changes);
        tr_args("queue.kpi_changes_saved", &[("n", &format::count(saved))])
    } else {
        tr("queue.kpi_changes_sub").to_owned()
    };
    let due_sub = if schedule.due_today == 0 {
        tr("queue.kpi_due_zero").to_owned()
    } else {
        let n = format::count(schedule.due_today);
        if schedule.due_today == 1 {
            tr_args("queue.kpi_due_one", &[("n", &n)])
        } else {
            tr_args("queue.kpi_due_some", &[("n", &n)])
        }
    };
    let kpis = [
        (
            tr("queue.kpi_left"),
            format::count(usize::try_from(schedule.pieces_left).unwrap_or(0)),
            if schedule.order_count == 1 {
                tr_args("queue.kpi_left_sub_one", &[("n", "1")])
            } else {
                tr_args(
                    "queue.kpi_left_sub",
                    &[("n", &format::count(schedule.order_count))],
                )
            },
        ),
        (
            tr("queue.kpi_hours"),
            format::number(schedule.total_minutes / 60.0, 1),
            if schedule.machine_count == 1 {
                tr_args("queue.kpi_hours_sub_one", &[("n", "1")])
            } else {
                tr_args(
                    "queue.kpi_hours_sub",
                    &[("n", &format::count(schedule.machine_count))],
                )
            },
        ),
        (
            tr("queue.kpi_changes"),
            format::count(schedule.changes),
            changes_sub,
        ),
        (
            tr("queue.kpi_due"),
            format::count(schedule.due_today),
            due_sub,
        ),
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (caption, value, sub) in &kpis {
            let (rect, response) = ui.allocate_exact_size(Vec2::new(card_w, 78.0), Sense::hover());
            let accessible = tr_args(
                "queue.kpi_card_name",
                &[("caption", caption), ("value", value)],
            );
            response.widget_info(|| WidgetInfo::labeled(Role::Label, true, accessible.as_str()));
            let response = response.accessible_name(accessible);
            let _ = &response;
            let radius = CornerRadius::same(12);
            let painter = ui.painter();
            painter.rect_filled(rect, radius, p.panel_solid);
            painter.rect_stroke(rect, radius, Stroke::new(1.0, p.line2), StrokeKind::Inside);
            let clip = painter.with_clip_rect(rect.shrink(10.0));
            let left = rect.left() + 12.0;
            clip.text(
                Pos2::new(left, rect.top() + 16.0),
                Align2::LEFT_CENTER,
                caption,
                fonts::sans_medium(9.5),
                p.ink2,
            );
            clip.text(
                Pos2::new(left, rect.top() + 38.0),
                Align2::LEFT_CENTER,
                value,
                fonts::mono_medium(22.0),
                p.ink,
            );
            clip.text(
                Pos2::new(left, rect.top() + 60.0),
                Align2::LEFT_CENTER,
                sub,
                FontId::new(11.5, FontFamily::Proportional),
                p.ink2,
            );
        }
    });
    ui.add_space(14.0);

    let card_height = ui.available_height().max(120.0);
    let (card_rect, _) = ui.allocate_exact_size(Vec2::new(width, card_height), Sense::hover());
    let radius = CornerRadius::same(14);
    let painter = ui.painter();
    painter.rect_filled(card_rect, radius, p.panel_solid);
    painter.rect_stroke(
        card_rect,
        radius,
        Stroke::new(1.0, p.line2),
        StrokeKind::Inside,
    );
    let header_h = 30.0;
    let footer_h = 34.0;
    let lanes_rect = Rect::from_min_max(
        Pos2::new(card_rect.left(), card_rect.top() + header_h),
        Pos2::new(card_rect.right(), card_rect.bottom() - footer_h),
    );
    let lane_left = card_rect.left() + LANE_LABEL_WIDTH;
    let lane_width = (card_rect.right() - lane_left).max(80.0);
    let hour_w = lane_width / 11.0;
    let clip = painter.with_clip_rect(card_rect);
    for hour in 8..=18 {
        let x = lane_left + (hour - 8) as f32 * hour_w + 4.0;
        clip.text(
            Pos2::new(x, card_rect.top() + 14.0),
            Align2::LEFT_CENTER,
            format!("{hour}:00"),
            fonts::mono_medium(10.0),
            p.ink2,
        );
    }
    clip.line_segment(
        [
            Pos2::new(card_rect.left(), card_rect.top() + header_h),
            Pos2::new(card_rect.right(), card_rect.top() + header_h),
        ],
        Stroke::new(1.0, p.line),
    );
    clip.line_segment(
        [
            Pos2::new(card_rect.left(), card_rect.bottom() - footer_h),
            Pos2::new(card_rect.right(), card_rect.bottom() - footer_h),
        ],
        Stroke::new(1.0, p.line),
    );
    let now_minutes = now.minutes_since_midnight() - DAY_START_MIN;
    let now_fraction = (now_minutes / DAY_SPAN_MIN) as f32;
    let now_x = lane_left + now_fraction * lane_width;
    let show_now = (0.0..=1.0).contains(&now_fraction);
    if schedule.jobs_scheduled == 0 {
        clip.text(
            lanes_rect.center(),
            Align2::CENTER_CENTER,
            tr("queue.empty_jobs"),
            FontId::new(13.0, FontFamily::Proportional),
            p.ink2,
        );
    } else {
        let mut lanes_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(lanes_rect)
                .layout(Layout::top_down(Align::LEFT)),
        );
        lanes_ui.set_clip_rect(lanes_rect);
        ScrollArea::vertical()
            .id_salt("queue_lanes")
            .auto_shrink([false, false])
            .show(&mut lanes_ui, |ui| {
                for lane in &schedule.lanes {
                    lane_row(
                        ui,
                        p,
                        lane,
                        card_rect.left(),
                        lane_left,
                        lane_width,
                        hour_w,
                        now_x,
                        show_now,
                        state.selected_job,
                        actions,
                    );
                }
            });
    }
    let footer = tr_args("queue.footer", &[("time", &now.clock())]);
    clip.text(
        Pos2::new(card_rect.left() + 14.0, card_rect.bottom() - footer_h * 0.5),
        Align2::LEFT_CENTER,
        footer,
        FontId::new(11.0, FontFamily::Monospace),
        p.ink2,
    );
}

#[allow(clippy::too_many_arguments)]
fn lane_row(
    ui: &mut Ui,
    p: &Palette,
    lane: &Lane,
    card_left: f32,
    lane_left: f32,
    lane_width: f32,
    hour_w: f32,
    now_x: f32,
    show_now: bool,
    selected: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let row_width = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(row_width, LANE_HEIGHT), Sense::hover());
    let painter = ui.painter();
    let label_rect = Rect::from_min_max(
        Pos2::new(rect.left(), rect.top()),
        Pos2::new(rect.left() + LANE_LABEL_WIDTH, rect.bottom()),
    );
    let lane_response = ui.interact(
        label_rect,
        ui.scope_id().with(("queue_lane", lane.name.as_str())),
        Sense::hover(),
    );
    lane_response.widget_info(|| WidgetInfo::labeled(Role::Label, true, lane.name.as_str()));
    let _ = lane_response.accessible_name(lane.name.clone());
    let painter = painter.with_clip_rect(Rect::from_min_max(
        Pos2::new(card_left, rect.top()),
        Pos2::new(lane_left + lane_width, rect.bottom()),
    ));
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, p.line),
    );
    painter.line_segment(
        [
            Pos2::new(label_rect.right(), rect.top()),
            Pos2::new(label_rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, p.line),
    );
    let dot = if lane.name == tr("queue.lane_unassigned") {
        p.ink3
    } else {
        p.ok
    };
    painter.circle_filled(
        Pos2::new(label_rect.left() + 14.0, rect.top() + 22.0),
        4.0,
        dot,
    );
    line(
        &painter,
        Pos2::new(label_rect.left() + 24.0, rect.top() + 22.0),
        LANE_LABEL_WIDTH - 30.0,
        &lane.name,
        fonts::sans_medium(13.0),
        p.ink,
    );
    line(
        &painter,
        Pos2::new(label_rect.left() + 14.0, rect.top() + 43.0),
        LANE_LABEL_WIDTH - 20.0,
        &lane.meta,
        FontId::new(10.5, FontFamily::Monospace),
        p.ink2,
    );
    let changes = format::counted(lane.changes, Counted::Changes);
    let load = tr_args(
        "queue.lane_load",
        &[("end", &end_text(lane.end_min)), ("changes", &changes)],
    );
    line(
        &painter,
        Pos2::new(label_rect.left() + 14.0, rect.top() + 60.0),
        LANE_LABEL_WIDTH - 20.0,
        &load,
        FontId::new(10.5, FontFamily::Monospace),
        p.ink2,
    );
    let timeline = Rect::from_min_max(
        Pos2::new(lane_left, rect.top()),
        Pos2::new(lane_left + lane_width, rect.bottom()),
    );
    for hour in 0..=11 {
        let x = lane_left + hour as f32 * hour_w;
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0, p.line),
        );
    }
    if show_now {
        painter.line_segment(
            [
                Pos2::new(now_x, rect.top()),
                Pos2::new(now_x, rect.bottom()),
            ],
            Stroke::new(2.0, p.acc),
        );
    }
    for block in &lane.blocks {
        let x0 = lane_left + (block.start_min / DAY_SPAN_MIN) as f32 * lane_width;
        let w = ((block.dur_min / DAY_SPAN_MIN) as f32 * lane_width).max(6.0);
        let block_rect = Rect::from_min_size(
            Pos2::new(x0, rect.top() + 8.0),
            Vec2::new(w, LANE_HEIGHT - 16.0),
        )
        .intersect(timeline);
        if block_rect.width() <= 0.0 {
            continue;
        }
        let is_selected = selected == Some(block.job_id);
        let fill = color_of(block.color);
        let fg = if luminance(fill) > 0.62 {
            Color32::from_rgb(0x17, 0x15, 0x0F)
        } else {
            Color32::WHITE
        };
        let time = duration_text(block.dur_min);
        let meta = tr_args(
            "queue.block_meta",
            &[("left", &block.left.to_string()), ("time", &time)],
        );
        let accessible = if block.missing {
            tr_args(
                "queue.block_name_missing",
                &[
                    ("design", &block.design),
                    ("left", &format::count(block.left as usize)),
                    ("time", &meta),
                ],
            )
        } else {
            tr_args(
                "queue.block_name",
                &[
                    ("design", &block.design),
                    ("left", &format::count(block.left as usize)),
                    ("time", &meta),
                ],
            )
        };
        let response = ui.interact(
            block_rect,
            ui.scope_id().with(("queue_block", block.job_id)),
            Sense::click(),
        );
        let painter = ui.painter().with_clip_rect(timeline);
        painter.rect_filled(block_rect, CornerRadius::same(8), fill);
        if block.missing {
            let badge = tr("queue.copy_missing_badge");
            let badge_w = (badge.chars().count() as f32 * 5.8 + 10.0).min(block_rect.width());
            let badge_rect = Rect::from_min_size(
                Pos2::new(block_rect.right() - badge_w - 2.0, block_rect.top() + 2.0),
                Vec2::new(badge_w, 14.0),
            );
            painter.rect_filled(badge_rect, CornerRadius::same(7), p.err);
            if badge_rect.width() > 30.0 {
                painter.text(
                    badge_rect.center(),
                    Align2::CENTER_CENTER,
                    badge,
                    fonts::mono_medium(8.0),
                    Color32::WHITE,
                );
            }
        }
        if is_selected {
            painter.rect_stroke(
                block_rect.expand(1.0),
                CornerRadius::same(9),
                Stroke::new(2.0, p.ink),
                StrokeKind::Outside,
            );
        }
        if response.has_focus() {
            painter.rect_stroke(
                block_rect.expand(2.0),
                CornerRadius::same(10),
                Stroke::new(theme::FOCUS_WIDTH, p.acc),
                StrokeKind::Outside,
            );
        }
        let text_clip = painter.with_clip_rect(block_rect.shrink(6.0));
        let text_width = block_rect.width() - 14.0;
        line(
            &text_clip,
            Pos2::new(block_rect.left() + 8.0, block_rect.top() + 14.0),
            text_width,
            &block.design,
            fonts::sans_medium(11.5),
            fg,
        );
        line(
            &text_clip,
            Pos2::new(block_rect.left() + 8.0, block_rect.top() + 30.0),
            text_width,
            &meta,
            FontId::new(10.0, FontFamily::Monospace),
            fg,
        );
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, true, is_selected, accessible.as_str())
        });
        let response = response.accessible_name(accessible);
        if response.clicked() {
            actions.push(Action::SelectJob(block.job_id));
        }
    }
}

fn luminance(color: Color32) -> f32 {
    let r = f32::from(color.r()) / 255.0;
    let g = f32::from(color.g()) / 255.0;
    let b = f32::from(color.b()) / 255.0;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[allow(clippy::too_many_arguments)]
fn right_contents(
    ui: &mut Ui,
    state: &mut State,
    p: &Palette,
    job: Option<&Job>,
    order: Option<&Order>,
    queue: &QueueStore,
    machines: &[MachineProfile],
    copy: &JobCopy,
    sender_busy: bool,
    actions: &mut Vec<Action>,
) {
    let Some(job) = job else {
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            widgets::muted_text(ui, p, tr("queue.detail_empty"));
        });
        return;
    };
    let copy_ok = !matches!(copy, JobCopy::Missing);
    let selected_machine = job
        .machine
        .and_then(|id| machines.iter().find(|m| m.id == id));
    // What the design itself says about its machine, once it is ready.
    let checked = match (copy, selected_machine) {
        (JobCopy::Ready(prepared), Some(machine)) => {
            Some(state.preparation.check(prepared, job, machine))
        }
        _ => None,
    };
    let block = checked.and_then(Result::err);
    let unfaithful = matches!(copy, JobCopy::Ready(prepared) if !prepared.is_faithful(job));
    let footer_h = 58.0;
    let body_height = (ui.available_height() - footer_h).max(80.0);
    ScrollArea::vertical()
        .id_salt("queue_detail")
        .max_height(body_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width();
            ui.set_width(width);
            Frame::NONE
                .inner_margin(Margin::symmetric(20, 16))
                .show(ui, |ui| {
                    ui.set_width((width - 40.0).max(40.0));
                    ui.set_max_width((width - 40.0).max(40.0));
                    let caption = match order {
                        Some(order) => match order.due.as_deref().and_then(parse_date) {
                            Some((_, month, day)) => tr_args(
                                "queue.job_order",
                                &[
                                    ("client", &order.client),
                                    ("due", &format!("{day:02}/{month:02}")),
                                ],
                            ),
                            None => tr_args("queue.job_order_no_due", &[("client", &order.client)]),
                        },
                        None => String::new(),
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(caption)
                                .font(fonts::sans_medium(10.5))
                                .color(p.ink2),
                        )
                        .selectable(false)
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&job.design)
                                .font(fonts::sans_medium(20.0))
                                .color(p.ink),
                        )
                        .selectable(false)
                        .truncate(),
                    );
                    let meta = tr_args(
                        "queue.job_meta",
                        &[
                            ("width", &format::length(job.summary.size_mm[0])),
                            ("height", &format::length(job.summary.size_mm[1])),
                            ("minutes", &format::number(job.summary.piece_s / 60.0, 0)),
                            ("pieces", &format::count(job.pieces as usize)),
                        ],
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(meta)
                                .font(FontId::new(11.0, FontFamily::Monospace))
                                .color(p.ink2),
                        )
                        .selectable(false),
                    );
                    if !copy_ok {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr("queue.copy_missing_badge"))
                                    .font(fonts::sans_medium(10.5))
                                    .color(p.err),
                            )
                            .selectable(false),
                        );
                    }
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // Order in the queue: up and down.
                    let index = queue
                        .jobs()
                        .iter()
                        .position(|j| j.id == job.id)
                        .unwrap_or(0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let up_label = tr("queue.job_up");
                        let up = ui
                            .add_enabled(index > 0, theme::small_button(up_label))
                            .accessible_name(up_label);
                        if up.clicked() && index > 0 {
                            actions.push(Action::MoveJob(job.id, -1));
                        }
                        let down_label = tr("queue.job_down");
                        let down = ui
                            .add_enabled(
                                index + 1 < queue.jobs().len(),
                                theme::small_button(down_label),
                            )
                            .accessible_name(down_label);
                        if down.clicked() && index + 1 < queue.jobs().len() {
                            actions.push(Action::MoveJob(job.id, 1));
                        }
                        let delete_label = tr("queue.delete_job");
                        let delete = ui
                            .add(theme::small_button(delete_label))
                            .accessible_name(delete_label);
                        if delete.clicked() {
                            actions.push(Action::OpenDeleteJob(job.id));
                        }
                    });
                    ui.add_space(10.0);

                    // Pieces made.
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr("queue.done_label"))
                                .font(FontId::new(13.0, FontFamily::Proportional))
                                .color(p.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let plus_label = tr("queue.done_plus");
                            let plus = ui
                                .add_enabled(job.done < job.pieces, theme::small_button("+"))
                                .accessible_name(plus_label);
                            if plus.clicked() && job.done < job.pieces {
                                actions.push(Action::SetDone(job.id, job.done.saturating_add(1)));
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{} / {}", job.done, job.pieces))
                                        .font(fonts::mono_medium(13.0))
                                        .color(p.ink),
                                )
                                .selectable(false),
                            );
                            let minus_label = tr("queue.done_minus");
                            let minus = ui
                                .add_enabled(job.done > 0, theme::small_button("−"))
                                .accessible_name(minus_label);
                            if minus.clicked() && job.done > 0 {
                                actions.push(Action::SetDone(job.id, job.done.saturating_sub(1)));
                            }
                        });
                    });
                    ui.add_space(8.0);

                    // Total pieces.
                    ui.horizontal(|ui| {
                        let label = ui.label(
                            RichText::new(tr("queue.pieces_label"))
                                .font(FontId::new(13.0, FontFamily::Proportional))
                                .color(p.ink),
                        );
                        let mut pieces = job.pieces;
                        let response = ui
                            .add(
                                egui::DragValue::new(&mut pieces)
                                    .range(1..=1_000_000)
                                    .speed(1.0),
                            )
                            .labelled_by(label.id);
                        if response.changed() && pieces != job.pieces {
                            actions.push(Action::SetPieces(job.id, pieces));
                        }
                    });
                    ui.add_space(12.0);

                    // Machine.
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("queue.machine_label"))
                                .font(fonts::sans_medium(10.5))
                                .color(p.ink2),
                        )
                        .selectable(false),
                    );
                    let selected_name = selected_machine
                        .map_or_else(|| tr("queue.machine_none").to_owned(), |m| m.name.clone());
                    let choice_label = tr_args("queue.machine_choice", &[("name", &selected_name)]);
                    let choice = ui
                        .add(
                            theme::small_button(selected_name.clone())
                                .truncate()
                                .min_size(Vec2::new(
                                    ui.available_width(),
                                    theme::SMALL_BUTTON_HEIGHT,
                                )),
                        )
                        .accessible_name(choice_label);
                    if choice.clicked() {
                        state.machine_menu = if state.machine_menu == Some(job.id) {
                            None
                        } else {
                            Some(job.id)
                        };
                    }
                    if state.machine_menu == Some(job.id) {
                        ui.add_space(4.0);
                        Frame::NONE
                            .fill(p.panel_solid)
                            .stroke(Stroke::new(1.0, p.line2))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width((ui.available_width() - 12.0).max(40.0));
                                let none_label = tr("queue.machine_none");
                                if ui
                                    .add(
                                        theme::small_button(none_label)
                                            .selected(job.machine.is_none()),
                                    )
                                    .accessible_name(none_label)
                                    .clicked()
                                {
                                    actions.push(Action::SetMachine(job.id, None));
                                    state.machine_menu = None;
                                }
                                for machine in machines {
                                    let selected = job.machine == Some(machine.id);
                                    if ui
                                        .add(
                                            theme::small_button(machine.name.clone())
                                                .selected(selected)
                                                .truncate()
                                                .min_size(Vec2::new(
                                                    ui.available_width(),
                                                    theme::SMALL_BUTTON_HEIGHT,
                                                )),
                                        )
                                        .accessible_name(machine.name.clone())
                                        .clicked()
                                    {
                                        actions.push(Action::SetMachine(job.id, Some(machine.id)));
                                        state.machine_menu = None;
                                    }
                                }
                            });
                    }
                    if let Some(machine) = selected_machine
                        && let Some(warning) = match (copy, block) {
                            // The box below says it, machine or not.
                            (_, Some(SendBlock::Stitches)) => None,
                            (_, Some(block)) => Some(block.text(machine)),
                            (JobCopy::Ready(_), None) => None,
                            // Not ready yet: the summary knows the size.
                            _ => (!fits_machine(job.summary.size_mm, machine))
                                .then(|| SendBlock::Hoop.text(machine)),
                        }
                    {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(warning)
                                    .font(FontId::new(12.0, FontFamily::Proportional))
                                    .color(p.warn),
                            )
                            .wrap(),
                        );
                    }
                    ui.add_space(12.0);

                    // Threads.
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("queue.threads_label"))
                                .font(fonts::sans_medium(10.5))
                                .color(p.ink2),
                        )
                        .selectable(false),
                    );
                    if job.summary.threads.is_empty() {
                        widgets::muted_text(ui, p, tr("queue.no_threads"));
                    } else {
                        for thread in job.summary.threads.iter().take(MAX_THREAD_ROWS) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let (rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(5),
                                    color_of(thread.rgb & 0x00FF_FFFF),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    CornerRadius::same(5),
                                    Stroke::new(1.0, p.line2),
                                    StrokeKind::Inside,
                                );
                                let name = short(&widgets::thread_display_name(Some(thread)));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(name)
                                            .font(FontId::new(12.5, FontFamily::Proportional))
                                            .color(p.ink),
                                    )
                                    .selectable(false)
                                    .truncate(),
                                );
                            });
                        }
                        let rest = job.summary.threads.len().saturating_sub(MAX_THREAD_ROWS);
                        if rest > 0 {
                            let more = tr_args("queue.more", &[("n", &format::count(rest))]);
                            widgets::muted_text(ui, p, &more);
                        }
                    }
                    ui.add_space(12.0);

                    // Notes.
                    let label = ui.label(
                        RichText::new(tr("queue.notes_label"))
                            .font(fonts::sans_medium(10.5))
                            .color(p.ink2),
                    );
                    let mut buffer = match &state.notes_edit {
                        Some(edit) if edit.job == job.id => edit.text.clone(),
                        _ => job.notes.clone(),
                    };
                    let response = ui
                        .add(
                            TextEdit::multiline(&mut buffer)
                                .desired_rows(3)
                                .desired_width(ui.available_width())
                                .hint_text(tr("queue.notes_hint")),
                        )
                        .labelled_by(label.id);
                    if response.changed() {
                        state.notes_edit = Some(NotesEdit {
                            job: job.id,
                            text: buffer,
                            typed: Some(ui.input(|i| i.time)),
                        });
                        ui.request_repaint_after(std::time::Duration::from_secs_f64(NOTES_PAUSE_S));
                    }
                    if response.lost_focus() {
                        actions.push(Action::SaveNotes);
                    }
                    if !copy_ok {
                        ui.add_space(10.0);
                        widgets::error_box(ui, p, tr("queue.copy_missing"));
                    } else if unfaithful {
                        ui.add_space(10.0);
                        widgets::error_box(ui, p, tr("queue.reason_stitches"));
                    }
                });
        });

    // Footer with «Sagoma» and «Invia».
    let footer = Frame::NONE
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .inner_margin(Margin::symmetric(20, 12));
    footer.show(ui, |ui| {
        ui.set_width((RIGHT_WIDTH - 40.0).max(40.0));
        let button_w = ((ui.available_width() - 8.0) / 2.0).max(40.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let sagoma_label = tr("queue.sagoma");
            let copy_reason = match copy {
                JobCopy::Missing => Some(tr("queue.reason_copy_missing")),
                JobCopy::Waiting => Some(tr("queue.reason_preparing")),
                JobCopy::Ready(_) if unfaithful => Some(tr("queue.reason_stitches")),
                JobCopy::Ready(_) => None,
            };
            let sagoma = ui
                .add_enabled(
                    copy_reason.is_none(),
                    theme::button(sagoma_label).min_size(Vec2::new(button_w, theme::BUTTON_HEIGHT)),
                )
                .accessible_name(sagoma_label);
            let sagoma = match copy_reason {
                Some(reason) => sagoma.on_disabled_hover_text(reason),
                None => sagoma,
            };
            if sagoma.clicked() && copy_reason.is_none() {
                actions.push(Action::GenerateSagoma(job.id));
            }
            let send_label = tr("queue.send");
            let send_reason = if let Some(reason) = copy_reason {
                Some(reason.to_owned())
            } else if sender_busy {
                Some(tr("queue.reason_sender_busy").to_owned())
            } else if let Some(machine) = selected_machine {
                block.map(|block| block.text(machine))
            } else if job.machine.is_some() {
                Some(tr("queue.reason_machine_missing").to_owned())
            } else {
                Some(tr("queue.reason_no_machine").to_owned())
            };
            let send_enabled = send_reason.is_none();
            let send = ui
                .add_enabled(
                    send_enabled,
                    primary_button(p, send_label)
                        .min_size(Vec2::new(button_w, theme::BUTTON_HEIGHT)),
                )
                .accessible_name(send_label);
            let send = match send_reason {
                Some(reason) => send.on_disabled_hover_text(reason),
                None => send,
            };
            if send.clicked() && send_enabled {
                actions.push(Action::SendJob(job.id));
            }
        });
    });
}

fn dialog_contents(
    ui: &mut Ui,
    p: &Palette,
    queue: &QueueStore,
    state: &mut State,
    dialog: Dialog,
    actions: &mut Vec<Action>,
) {
    let ctx = ui.ctx().clone();
    match dialog {
        Dialog::NewOrder(form) => order_form_dialog(&ctx, p, state, None, form, actions),
        Dialog::EditOrder(id, form) => {
            order_form_dialog(&ctx, p, state, Some(id), form, actions);
        }
        Dialog::ConfirmDeleteOrder(order_id) => {
            let Some(order) = queue.orders().iter().find(|o| o.id == order_id) else {
                state.dialog = None;
                return;
            };
            let count = queue
                .jobs()
                .iter()
                .filter(|job| job.order == order_id)
                .count();
            let mut confirm = false;
            let mut cancel = false;
            Modal::new(egui::Id::unique("queue_delete_order_modal"))
                .backdrop_color(Color32::from_black_alpha(70))
                .frame(
                    Frame::NONE
                        .fill(p.panel_solid)
                        .stroke(Stroke::new(1.0, p.line2))
                        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                        .inner_margin(Margin::same(20)),
                )
                .show(&ctx, |ui| {
                    ui.set_width(380.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("queue.confirm_delete_order_title"))
                                .font(fonts::sans_medium(16.0))
                                .color(p.ink),
                        )
                        .selectable(false),
                    );
                    ui.add_space(8.0);
                    let client = short(&order.client);
                    let body = match count {
                        0 => tr_args(
                            "queue.confirm_delete_order_body_none",
                            &[("client", &client)],
                        ),
                        1 => tr_args(
                            "queue.confirm_delete_order_body_one",
                            &[("client", &client)],
                        ),
                        _ => tr_args(
                            "queue.confirm_delete_order_body",
                            &[("client", &client), ("n", &format::count(count))],
                        ),
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(body)
                                .font(FontId::new(12.5, FontFamily::Proportional))
                                .color(p.ink2),
                        )
                        .wrap(),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let cancel_label = tr("queue.cancel");
                        if ui
                            .add(theme::button(cancel_label))
                            .accessible_name(cancel_label)
                            .clicked()
                        {
                            cancel = true;
                        }
                        let delete_label = tr("queue.delete");
                        if ui
                            .add(theme::button(delete_label))
                            .accessible_name(delete_label)
                            .clicked()
                        {
                            confirm = true;
                        }
                    });
                });
            if confirm {
                actions.push(Action::ConfirmDeleteOrder(order_id));
            } else if cancel {
                state.dialog = None;
            } else {
                state.dialog = Some(Dialog::ConfirmDeleteOrder(order_id));
            }
        }
        Dialog::ConfirmDeleteJob(job_id) => {
            let Some(job) = queue.jobs().iter().find(|j| j.id == job_id) else {
                state.dialog = None;
                return;
            };
            let design = short(&job.design);
            let mut confirm = false;
            let mut cancel = false;
            Modal::new(egui::Id::unique("queue_delete_job_modal"))
                .backdrop_color(Color32::from_black_alpha(70))
                .frame(
                    Frame::NONE
                        .fill(p.panel_solid)
                        .stroke(Stroke::new(1.0, p.line2))
                        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                        .inner_margin(Margin::same(20)),
                )
                .show(&ctx, |ui| {
                    ui.set_width(380.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("queue.confirm_delete_job_title"))
                                .font(fonts::sans_medium(16.0))
                                .color(p.ink),
                        )
                        .selectable(false),
                    );
                    ui.add_space(8.0);
                    let body = tr_args("queue.confirm_delete_job_body", &[("design", &design)]);
                    ui.add(
                        egui::Label::new(
                            RichText::new(body)
                                .font(FontId::new(12.5, FontFamily::Proportional))
                                .color(p.ink2),
                        )
                        .wrap(),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let cancel_label = tr("queue.cancel");
                        if ui
                            .add(theme::button(cancel_label))
                            .accessible_name(cancel_label)
                            .clicked()
                        {
                            cancel = true;
                        }
                        let delete_label = tr("queue.delete");
                        if ui
                            .add(theme::button(delete_label))
                            .accessible_name(delete_label)
                            .clicked()
                        {
                            confirm = true;
                        }
                    });
                });
            if confirm {
                actions.push(Action::ConfirmDeleteJob(job_id));
            } else if cancel {
                state.dialog = None;
            } else {
                state.dialog = Some(Dialog::ConfirmDeleteJob(job_id));
            }
        }
    }
}

fn order_form_dialog(
    ctx: &egui::Context,
    p: &Palette,
    state: &mut State,
    editing: Option<u64>,
    mut form: OrderForm,
    actions: &mut Vec<Action>,
) {
    let title = if editing.is_some() {
        tr("queue.edit_order_title")
    } else {
        tr("queue.new_order_title")
    };
    let mut cancel = false;
    let mut save = false;
    Modal::new(egui::Id::unique("queue_order_modal"))
        .backdrop_color(Color32::from_black_alpha(70))
        .frame(
            Frame::NONE
                .fill(p.panel_solid)
                .stroke(Stroke::new(1.0, p.line2))
                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                .inner_margin(Margin::same(20)),
        )
        .show(ctx, |ui| {
            ui.set_width(360.0);
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .font(fonts::sans_medium(16.0))
                        .color(p.ink),
                )
                .selectable(false),
            );
            ui.add_space(10.0);
            let client_label = ui.label(tr("queue.order_client"));
            ui.add(TextEdit::singleline(&mut form.client))
                .labelled_by(client_label.id);
            ui.add_space(6.0);
            let due_label = ui.label(tr("queue.order_due"));
            ui.add(TextEdit::singleline(&mut form.due))
                .labelled_by(due_label.id);
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(tr("queue.order_color"))
                        .font(FontId::new(12.0, FontFamily::Proportional))
                        .color(p.ink2),
                )
                .selectable(false),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (index, rgb) in ORDER_COLORS.iter().enumerate() {
                    let name = color_name(index);
                    let selected = form.color == *rgb;
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    let painter = ui.painter();
                    if selected {
                        painter.circle_stroke(rect.center(), 13.0, Stroke::new(2.0, p.acc));
                    }
                    painter.circle_filled(rect.center(), 10.0, color_of(*rgb));
                    if response.has_focus() {
                        painter.circle_stroke(
                            rect.center(),
                            14.0,
                            Stroke::new(theme::FOCUS_WIDTH, p.acc),
                        );
                    }
                    response
                        .widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
                    let response = response.accessible_name(name.to_owned());
                    if response.clicked() {
                        form.color = *rgb;
                    }
                }
            });
            if let Some(error) = &form.error {
                ui.add_space(8.0);
                widgets::error_box(ui, p, error);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let cancel_label = tr("queue.cancel");
                if ui
                    .add(theme::button(cancel_label))
                    .accessible_name(cancel_label)
                    .clicked()
                {
                    cancel = true;
                }
                let save_label = tr("queue.order_save");
                if ui
                    .add(primary_button(p, save_label))
                    .accessible_name(save_label)
                    .clicked()
                {
                    save = true;
                }
            });
        });
    if cancel {
        state.dialog = None;
    } else if save {
        actions.push(Action::ConfirmSaveOrder {
            id: editing,
            form: form.clone(),
        });
    } else {
        state.dialog = Some(match editing {
            Some(id) => Dialog::EditOrder(id, form),
            None => Dialog::NewOrder(form),
        });
    }
}

fn apply_action(
    action: Action,
    app: &mut RicuciApp,
    state: &mut State,
    ctx: &egui::Context,
    palette: &Palette,
) {
    let _ = palette;
    match action {
        Action::SelectJob(id) => state.select_job(app, Some(id)),
        Action::SelectOrder(id) => {
            state.selected_order = Some(id);
        }
        Action::AddOpenJob(order) => {
            let name = app.document_name().to_owned();
            let added = {
                let editor = &app.editor;
                app.queue
                    .add_job(order, &name, editor.document(), editor.fonts(), 1)
            };
            match added {
                Ok(job) => state.select_job(app, Some(job)),
                Err(error) => app.show_notice(queue_error_text(&error), true),
            }
        }
        Action::OpenEditOrder(id) => {
            if let Some(order) = app.queue.orders().iter().find(|o| o.id == id) {
                state.dialog = Some(Dialog::EditOrder(
                    id,
                    OrderForm {
                        client: order.client.clone(),
                        due: order.due.as_deref().map(due_to_form).unwrap_or_default(),
                        color: order.color,
                        error: None,
                    },
                ));
            }
        }
        Action::OpenDeleteOrder(id) => {
            state.dialog = Some(Dialog::ConfirmDeleteOrder(id));
        }
        Action::OpenDeleteJob(id) => {
            state.dialog = Some(Dialog::ConfirmDeleteJob(id));
        }
        Action::SetDone(id, done) => {
            if let Err(error) = app.queue.set_job_done(id, done) {
                app.show_notice(queue_error_text(&error), true);
            }
        }
        Action::SetPieces(id, pieces) => {
            if let Err(error) = app.queue.set_job_pieces(id, pieces) {
                app.show_notice(queue_error_text(&error), true);
            }
        }
        Action::SetMachine(id, machine) => {
            if let Err(error) = app.queue.set_job_machine(id, machine) {
                app.show_notice(queue_error_text(&error), true);
            }
        }
        Action::SaveNotes => state.save_notes(app),
        Action::MoveJob(id, delta) => {
            if let Err(error) = app.queue.move_job(id, delta) {
                app.show_notice(queue_error_text(&error), true);
            }
        }
        Action::ConfirmSaveOrder { id, mut form } => {
            let due_text = due_from_form(&form.due);
            let due = if due_text.is_empty() {
                None
            } else {
                Some(due_text.as_str())
            };
            let result = match id {
                Some(id) => app
                    .queue
                    .update_order(id, &form.client, due, form.color)
                    .map(|()| id),
                None => app.queue.add_order(&form.client, due, form.color),
            };
            match result {
                Ok(saved) => {
                    state.dialog = None;
                    state.selected_order = Some(saved);
                }
                Err(QueueError::Invalid("client")) => {
                    form.error = Some(tr("queue.order_client_missing").to_owned());
                    state.dialog = Some(match id {
                        Some(id) => Dialog::EditOrder(id, form),
                        None => Dialog::NewOrder(form),
                    });
                }
                Err(QueueError::Invalid("due")) => {
                    form.error = Some(tr("queue.order_due_invalid").to_owned());
                    state.dialog = Some(match id {
                        Some(id) => Dialog::EditOrder(id, form),
                        None => Dialog::NewOrder(form),
                    });
                }
                Err(error) => {
                    let text = queue_error_text(&error);
                    form.error = Some(text.clone());
                    app.show_notice(text, true);
                    state.dialog = Some(match id {
                        Some(id) => Dialog::EditOrder(id, form),
                        None => Dialog::NewOrder(form),
                    });
                }
            }
        }
        Action::ConfirmDeleteOrder(id) => match app.queue.remove_order(id) {
            Ok(()) => {
                state.dialog = None;
                if state.selected_order == Some(id) {
                    state.selected_order = None;
                }
                if state
                    .selected_job
                    .is_some_and(|job| !app.queue.jobs().iter().any(|j| j.id == job))
                {
                    state.selected_job = None;
                    state.notes_edit = None;
                }
            }
            Err(error) => {
                state.dialog = None;
                app.show_notice(queue_error_text(&error), true);
            }
        },
        Action::ConfirmDeleteJob(id) => match app.queue.remove_job(id) {
            Ok(()) => {
                state.dialog = None;
                if state.selected_job == Some(id) {
                    state.selected_job = None;
                    state.notes_edit = None;
                }
            }
            Err(error) => {
                state.dialog = None;
                app.show_notice(queue_error_text(&error), true);
            }
        },
        Action::GenerateSagoma(id) => generate_sagoma(id, app, state, ctx),
        Action::SendJob(id) => send_job(id, app, state, ctx),
    }
}

fn fits_machine(size: [f64; 2], machine: &MachineProfile) -> bool {
    machine.hoops.iter().any(|hoop| {
        (size[0] <= hoop.width_mm && size[1] <= hoop.height_mm)
            || (size[0] <= hoop.height_mm && size[1] <= hoop.width_mm)
    })
}

fn pdf_name(design: &str) -> String {
    let native = files::proposed_native_name(design);
    let stem = native.strip_suffix(".ric").unwrap_or(&native);
    format!("{stem}.pdf")
}

/// The job `job_id` with its frozen design, checked again right before it is
/// used: the copy is still the one of the job and gives its stitches. The
/// error is the message to show.
fn ready_design(
    job_id: u64,
    app: &mut RicuciApp,
    state: &mut State,
    ctx: &egui::Context,
) -> Result<(Job, Arc<Prepared>), &'static str> {
    let job = app
        .queue
        .jobs()
        .iter()
        .find(|job| job.id == job_id)
        .cloned()
        .ok_or_else(|| tr("queue.error_unknown"))?;
    let intact = app
        .queue
        .copy_source(job_id)
        .is_some_and(|source| source.is_intact());
    #[cfg(target_arch = "wasm32")]
    // The bytes were checked when the database gave them; since then they
    // may have left the memory, not changed.
    let intact = intact || app.queue.has_copy(job_id);
    if !intact {
        state.preparation.forget(&job, app.queue.copy_revision());
        state.mark_missing(job_id);
        return Err(tr("queue.copy_missing"));
    }
    match state.preparation.update(ctx, app, &job) {
        JobCopy::Ready(prepared) if prepared.is_faithful(&job) => Ok((job, prepared)),
        JobCopy::Ready(_) => Err(tr("queue.reason_stitches")),
        JobCopy::Waiting => Err(tr("queue.reason_preparing")),
        JobCopy::Missing => Err(tr("queue.copy_missing")),
    }
}

fn generate_sagoma(job_id: u64, app: &mut RicuciApp, state: &mut State, ctx: &egui::Context) {
    let (job, prepared) = match ready_design(job_id, app, state, ctx) {
        Ok(ready) => ready,
        Err(reason) => {
            app.show_notice(reason.to_owned(), true);
            return;
        }
    };
    let input = crate::pages::print::placement_input(
        &prepared.document,
        &prepared.output.design,
        &job.design,
        PlacementOptions::default(),
        Garment::Free,
    );
    let sheet = match placement_sheet(&input) {
        Ok(sheet) => sheet,
        Err(_) => {
            app.show_notice(tr("queue.error_pdf").to_owned(), true);
            return;
        }
    };
    let bytes = match to_pdf(&sheet, &fonts::sheet_fonts()) {
        Ok(bytes) => bytes,
        Err(_) => {
            app.show_notice(tr("queue.error_pdf").to_owned(), true);
            return;
        }
    };
    app.save_pdf(ctx, pdf_name(&job.design), bytes);
}

fn destination_for(machine: &MachineProfile) -> Option<Destination> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = machine;
        Some(Destination::Download)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        match &machine.destination {
            PreferredDestination::Folder(path) if !path.is_empty() => {
                Some(Destination::Folder(path.clone().into()))
            }
            PreferredDestination::Folder(_) => None,
            PreferredDestination::Usb => send::drives()
                .into_iter()
                .next()
                .map(|drive| Destination::Drive(drive.mount)),
            PreferredDestination::Download => Some(Destination::Download),
        }
    }
}

fn send_job(job_id: u64, app: &mut RicuciApp, state: &mut State, ctx: &egui::Context) {
    let (job, prepared) = match ready_design(job_id, app, state, ctx) {
        Ok(ready) => ready,
        Err(reason) => {
            app.show_notice(reason.to_owned(), true);
            return;
        }
    };
    let Some(machine) = job
        .machine
        .and_then(|id| app.machines.machines().iter().find(|m| m.id == id).cloned())
    else {
        app.show_notice(tr("queue.reason_no_machine").to_owned(), true);
        return;
    };
    let hoop = match state.preparation.check(&prepared, &job, &machine) {
        Ok(hoop) => hoop,
        Err(block) => {
            app.show_notice(block.text(&machine), true);
            return;
        }
    };
    let date = files::now_stamp();
    let file = match send::machine_file(
        &prepared.output,
        &job.design,
        &date,
        machine.format,
        Some(&hoop),
    ) {
        Ok(file) => file,
        Err(_) => {
            app.show_notice(tr("queue.error_send_file").to_owned(), true);
            return;
        }
    };
    let Some(destination) = destination_for(&machine) else {
        app.show_notice(tr("queue.no_drive").to_owned(), true);
        return;
    };
    app.sender.start(ctx, vec![file], destination, false);
}

#[cfg(test)]
mod due_tests {
    use super::{due_from_form, due_to_form};

    #[test]
    fn the_form_writes_days_as_the_interface_does() {
        assert_eq!(due_from_form("24/12/2026"), "2026-12-24");
        assert_eq!(due_from_form(" 1.2.2027 "), "2027-02-01");
        assert_eq!(due_from_form("3-4-2027"), "2027-04-03");
        assert_eq!(
            due_from_form("2026-12-24"),
            "2026-12-24",
            "already stored form"
        );
        assert_eq!(due_from_form(""), "");
        assert_eq!(due_from_form("domani"), "domani", "the store refuses it");
        assert_eq!(due_from_form("24/12/26"), "24/12/26");
        assert_eq!(due_to_form("2026-12-24"), "24/12/2026");
        assert_eq!(due_to_form(&due_from_form("7/1/2027")), "07/01/2027");
    }
}
