// SPDX-License-Identifier: AGPL-3.0-or-later

//! Production queue (ADR 0023, point 8): orders and jobs, one lane per
//! machine.
//!
//! # Contract (W0 of the P8; slice Q writes the bodies)
//!
//! - An [`Order`] has a client, a due date and a colour; a [`Job`] belongs to
//!   an order and holds a **frozen copy** of its design (the `.ric` bytes of
//!   [`ricuci_doc::native::save`]) with its [`JobSummary`]: it can be sent or
//!   moved to another machine even if the original file changes or goes.
//! - Dates: a due date is a calendar day `YYYY-MM-DD` the user picks, with no
//!   time zone; times of the store are UTC (AGENTS.md).
//! - Storage: on the desktop `<data folder>/queue/` with `queue.json` (orders,
//!   jobs without the copies) and one `<job id>.ric` per job; in the browser
//!   IndexedDB (database `ricuci-queue`). The store loads on first use
//!   ([`QueueStore::ensure_loaded`]). Writes are atomic.
//! - Untrusted input: at most [`MAX_ORDERS`] orders, [`MAX_JOBS`] jobs,
//!   [`MAX_QUEUE_BYTES`] for `queue.json`, texts within [`MAX_TEXT_BYTES`];
//!   a copy is read with the `.ric` limits only when it is used. A job whose
//!   copy is missing stays in the list, marked, and cannot be sent.
//! - Lanes: per machine, the jobs in queue order; time of a job = pieces
//!   left × time per piece ([`ricuci_doc::stats`] with the machine's speed),
//!   plus [`JOB_CHANGE_MIN`] between two jobs; «Raggruppa per colore» orders a
//!   lane by the first thread to cut thread changes.
//! - [`QueueStore::session`] keeps everything in memory (tests).

mod archive;
#[cfg(target_arch = "wasm32")]
mod browser;
mod place;

use std::collections::HashMap;

#[cfg(target_arch = "wasm32")]
use std::collections::HashSet;
#[cfg(target_arch = "wasm32")]
use std::sync::mpsc::{self, Receiver, Sender};

use ricuci_doc::stats::{Rates, ThreadUse, sew_time_s, stats};
use ricuci_doc::{Document, MachineDesign, StitchCache, Thread};

use archive::StoreData;
#[cfg(not(target_arch = "wasm32"))]
use place::ArchiveRead;
use place::Place;

/// Most orders.
pub const MAX_ORDERS: usize = 500;
/// Most jobs.
pub const MAX_JOBS: usize = 2000;
/// Largest `queue.json`, bytes.
pub const MAX_QUEUE_BYTES: usize = 4 * 1024 * 1024;
/// Longest client name, design name or note, bytes.
pub const MAX_TEXT_BYTES: usize = 2000;
/// Minutes between two jobs on a machine (our value, ADR 0023).
pub const JOB_CHANGE_MIN: f64 = 10.0;

/// A client's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    /// Stable id.
    pub id: u64,
    /// Client, for example «Pro Loco».
    pub client: String,
    /// Due day, `YYYY-MM-DD`.
    pub due: Option<String>,
    /// Colour of the order in the lanes, `0xRRGGBB`.
    pub color: u32,
}

/// What a job's design is, for the list without opening the copy.
#[derive(Clone, Debug, PartialEq)]
pub struct JobSummary {
    /// Width and height, mm.
    pub size_mm: [f64; 2],
    /// Stitches.
    pub stitches: usize,
    /// Threads in sewing order.
    pub threads: Vec<Thread>,
    /// Estimated time of one piece at 700 stitches per minute, s.
    pub piece_s: f64,
}

/// A job: pieces of one design on one machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// Stable id.
    pub id: u64,
    /// The order.
    pub order: u64,
    /// Design name.
    pub design: String,
    /// Pieces to make.
    pub pieces: u32,
    /// Pieces made.
    pub done: u32,
    /// The machine (a [`crate::machines::MachineProfile`] id), if chosen.
    pub machine: Option<u64>,
    /// Notes for whoever sews it.
    pub notes: String,
    /// Summary of the frozen copy.
    pub summary: JobSummary,
}

/// Why the queue could not be changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueError {
    /// Too many orders or jobs.
    Full,
    /// A field is out of its range: which one.
    Invalid(&'static str),
    /// No order or job with this id.
    Unknown(u64),
    /// The copy of the design is missing or unreadable.
    MissingCopy(u64),
    /// The disk or the browser refused the write.
    Write,
}

/// State of the store, kept for a rollback of a failed browser write.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Debug, Default)]
struct Snapshot {
    orders: Vec<Order>,
    jobs: Vec<Job>,
    next_order: u64,
    next_job: u64,
    copies: HashMap<u64, Vec<u8>>,
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
struct Web {
    tx: Sender<browser::BrowserEvent>,
    rx: Receiver<browser::BrowserEvent>,
    waker: browser::Waker,
    requested: bool,
    pending: HashMap<u64, Snapshot>,
    persisted: Snapshot,
    persisted_rev: u64,
    requested_copies: HashSet<u64>,
    known_missing: HashSet<u64>,
}

#[cfg(target_arch = "wasm32")]
impl Default for Web {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            waker: browser::Waker::default(),
            requested: false,
            pending: HashMap::new(),
            persisted: Snapshot::default(),
            persisted_rev: 0,
            requested_copies: HashSet::new(),
            known_missing: HashSet::new(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct Web;

#[cfg(not(target_arch = "wasm32"))]
fn new_web() -> Web {
    Web
}

#[cfg(target_arch = "wasm32")]
fn new_web() -> Web {
    Web::default()
}

/// The orders and the jobs.
#[derive(Debug)]
pub struct QueueStore {
    orders: Vec<Order>,
    jobs: Vec<Job>,
    loaded: bool,
    session: bool,
    next_order: u64,
    next_job: u64,
    place: Place,
    /// The saved store does not read and could not be put aside yet: a save
    /// would lose it.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    unreadable: bool,
    /// Copies kept in memory: the session store, and the copies added or
    /// read in the browser.
    copies: HashMap<u64, Vec<u8>>,
    revision: u64,
    copy_revision: u64,
    error: Option<QueueError>,
    web: Web,
}

impl Default for QueueStore {
    fn default() -> Self {
        Self {
            orders: Vec::new(),
            jobs: Vec::new(),
            loaded: false,
            session: false,
            next_order: 1,
            next_job: 1,
            place: Place::default(),
            unreadable: false,
            copies: HashMap::new(),
            revision: 0,
            copy_revision: 0,
            error: None,
            web: new_web(),
        }
    }
}

impl QueueStore {
    /// A store in memory only.
    #[must_use]
    pub fn session() -> Self {
        Self {
            loaded: true,
            session: true,
            place: Place::Session,
            ..Self::default()
        }
    }

    /// A store in the queue folder `folder` (desktop tests and internal use).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn in_folder(folder: &std::path::Path) -> Self {
        Self {
            place: Place::in_folder(folder),
            ..Self::default()
        }
    }

    /// Loads the store on first use (module rules).
    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            self.poll();
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.place.resolve();
            let read = self.place.read_archive();
            self.loaded = true;
            match read {
                ArchiveRead::Nothing => self.clear_data(),
                ArchiveRead::Text(text) => match archive::decode(&text) {
                    Some(data) => self.adopt(data),
                    None => {
                        self.fail_read();
                        self.clear_data();
                    }
                },
                ArchiveRead::Unreadable => {
                    self.fail_read();
                    self.clear_data();
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            if self.session {
                self.loaded = true;
                self.poll();
                return;
            }
            if !self.web.requested {
                self.web.requested = true;
                self.place.resolve();
                if matches!(self.place, Place::Browser) {
                    browser::load(self.web.tx.clone(), self.web.waker.clone());
                } else {
                    self.loaded = true;
                    self.clear_data();
                }
            }
            self.poll();
        }
    }

    /// Answers from the background (the browser's IndexedDB). Call it once
    /// per frame on the queue page.
    pub fn poll(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            let events: Vec<_> = self.web.rx.try_iter().collect();
            for event in events {
                match event {
                    browser::BrowserEvent::Loaded(result) => {
                        self.loaded = true;
                        self.web.requested = false;
                        match result {
                            browser::LoadResult::Nothing => {
                                self.clear_data();
                                self.snapshot_persisted();
                            }
                            browser::LoadResult::Text(text) => match archive::decode(&text) {
                                Some(data) => {
                                    self.adopt(data);
                                    self.snapshot_persisted();
                                }
                                None => {
                                    browser::set_aside(text, self.web.waker.clone());
                                    self.clear_data();
                                    self.snapshot_persisted();
                                }
                            },
                            browser::LoadResult::Unreadable => {
                                self.clear_data();
                                self.snapshot_persisted();
                            }
                        }
                    }
                    browser::BrowserEvent::Saved { revision, ok } => {
                        if ok {
                            if let Some(state) = self.web.pending.remove(&revision)
                                && revision > self.web.persisted_rev
                            {
                                self.web.persisted = state;
                                self.web.persisted_rev = revision;
                            }
                            self.web.pending.retain(|key, _| *key > revision);
                        } else {
                            self.web.pending.retain(|key, _| *key > revision);
                            self.error = Some(QueueError::Write);
                            if revision == self.revision {
                                let persisted = self.web.persisted.clone();
                                self.restore(persisted);
                                self.revision = self.revision.wrapping_add(1);
                            }
                        }
                    }
                    browser::BrowserEvent::Copy { job, bytes } => {
                        self.web.requested_copies.remove(&job);
                        match bytes {
                            Some(bytes) => {
                                self.copies.insert(job, bytes);
                                self.web.known_missing.remove(&job);
                            }
                            None => {
                                self.copies.remove(&job);
                                self.web.known_missing.insert(job);
                            }
                        }
                        self.revision = self.revision.wrapping_add(1);
                        self.copy_revision = self.copy_revision.wrapping_add(1);
                    }
                }
            }
        }
    }

    /// `true` once the store has been read.
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Gives the browser waker a context for its answers (no effect on the
    /// desktop).
    pub fn bind_context(&mut self, ctx: &eframe::egui::Context) {
        #[cfg(target_arch = "wasm32")]
        let _ = &self.web.waker;
        #[cfg(target_arch = "wasm32")]
        self.web.waker.set(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = ctx;
            let _ = &self.web;
        }
    }

    /// Counter that changes at every change of the store; the page caches
    /// what it derives from the jobs on it.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Counter that changes when a frozen copy is added, removed or read.
    #[must_use]
    pub fn copy_revision(&self) -> u64 {
        self.copy_revision
    }

    /// Takes the error of a background write, if any.
    pub fn take_error(&mut self) -> Option<QueueError> {
        self.error.take()
    }

    /// The orders.
    #[must_use]
    pub fn orders(&self) -> &[Order] {
        &self.orders
    }

    /// The jobs, in queue order.
    #[must_use]
    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    fn clear_data(&mut self) {
        self.orders.clear();
        self.jobs.clear();
        self.next_order = 1;
        self.next_job = 1;
        self.copies.clear();
        self.revision = self.revision.wrapping_add(1);
        self.copy_revision = self.copy_revision.wrapping_add(1);
    }

    fn adopt(&mut self, data: StoreData) {
        self.orders = data.orders;
        self.jobs = data.jobs;
        self.next_order = data.next_order.max(1);
        self.next_job = data.next_job.max(1);
        self.copies.clear();
        self.revision = self.revision.wrapping_add(1);
        self.copy_revision = self.copy_revision.wrapping_add(1);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn fail_read(&mut self) {
        self.unreadable = !self.place.set_aside_archive();
    }

    #[cfg(target_arch = "wasm32")]
    fn snapshot_persisted(&mut self) {
        self.web.persisted = self.snapshot();
        self.web.persisted_rev = self.revision;
    }

    #[cfg(target_arch = "wasm32")]
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            orders: self.orders.clone(),
            jobs: self.jobs.clone(),
            next_order: self.next_order,
            next_job: self.next_job,
            copies: self.copies.clone(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn restore(&mut self, snapshot: Snapshot) {
        self.orders = snapshot.orders;
        self.jobs = snapshot.jobs;
        self.next_order = snapshot.next_order;
        self.next_job = snapshot.next_job;
        self.copies = snapshot.copies;
    }

    fn memory_copies(&self) -> bool {
        self.session || self.place.is_session()
    }

    fn ready_for_change(&mut self) -> Result<(), QueueError> {
        self.ensure_loaded();
        if self.loaded {
            Ok(())
        } else {
            Err(QueueError::Write)
        }
    }

    /// Adds an order and saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for a full queue, an invalid field or a failed write.
    pub fn add_order(
        &mut self,
        client: &str,
        due: Option<&str>,
        color: u32,
    ) -> Result<u64, QueueError> {
        self.ready_for_change()?;
        if self.orders.len() >= MAX_ORDERS {
            return Err(QueueError::Full);
        }
        let id = self.next_order.max(1);
        if id > archive::MAX_ID {
            return Err(QueueError::Full);
        }
        let order = Order {
            id,
            client: client.trim().to_owned(),
            due: due
                .map(str::trim)
                .filter(|day| !day.is_empty())
                .map(str::to_owned),
            color,
        };
        archive::validate_order(&order)?;
        let mut orders = self.orders.clone();
        orders.push(order);
        self.commit(
            orders,
            self.jobs.clone(),
            id.saturating_add(1),
            self.next_job,
            Vec::new(),
        )?;
        Ok(id)
    }

    /// Replaces the fields of the order `id` and saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown order, an invalid field or a failed
    /// write.
    pub fn update_order(
        &mut self,
        id: u64,
        client: &str,
        due: Option<&str>,
        color: u32,
    ) -> Result<(), QueueError> {
        self.ready_for_change()?;
        let Some(index) = self.orders.iter().position(|o| o.id == id) else {
            return Err(QueueError::Unknown(id));
        };
        let order = Order {
            id,
            client: client.trim().to_owned(),
            due: due
                .map(str::trim)
                .filter(|day| !day.is_empty())
                .map(str::to_owned),
            color,
        };
        archive::validate_order(&order)?;
        let mut orders = self.orders.clone();
        orders[index] = order;
        self.commit(
            orders,
            self.jobs.clone(),
            self.next_order,
            self.next_job,
            Vec::new(),
        )
    }

    /// Removes the order `id` together with its jobs and their copies, then
    /// saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown order or a failed write.
    pub fn remove_order(&mut self, id: u64) -> Result<(), QueueError> {
        self.ready_for_change()?;
        if !self.orders.iter().any(|o| o.id == id) {
            return Err(QueueError::Unknown(id));
        }
        let orders: Vec<Order> = self.orders.iter().filter(|o| o.id != id).cloned().collect();
        let removed: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| j.order == id)
            .map(|j| j.id)
            .collect();
        let jobs: Vec<Job> = self
            .jobs
            .iter()
            .filter(|j| j.order != id)
            .cloned()
            .collect();
        let copies = removed.into_iter().map(|job| (job, None)).collect();
        self.commit(orders, jobs, self.next_order, self.next_job, copies)
    }

    /// Adds a job with a frozen copy of `document` under `order`, then saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for a full queue, an unknown order, an invalid field or
    /// a failed write.
    pub fn add_job(
        &mut self,
        order: u64,
        design: &str,
        document: &Document,
        pieces: u32,
    ) -> Result<u64, QueueError> {
        self.ready_for_change()?;
        if self.jobs.len() >= MAX_JOBS {
            return Err(QueueError::Full);
        }
        if !self.orders.iter().any(|o| o.id == order) {
            return Err(QueueError::Unknown(order));
        }
        let id = self.next_job.max(1);
        if id > archive::MAX_ID {
            return Err(QueueError::Full);
        }
        let design = design.trim().to_owned();
        let bytes = ricuci_doc::native::save(
            document,
            &ricuci_doc::native::SaveMeta {
                saved_at: crate::files::now_iso_utc(),
                app: env!("CARGO_PKG_VERSION").to_owned(),
            },
        )
        .map_err(|_| QueueError::Invalid("document"))?;
        let summary = summarise(document);
        let job = Job {
            id,
            order,
            design,
            pieces,
            done: 0,
            machine: None,
            notes: String::new(),
            summary,
        };
        archive::validate_job(&job)?;
        let mut jobs = self.jobs.clone();
        jobs.push(job);
        self.commit(
            self.orders.clone(),
            jobs,
            self.next_order,
            id.saturating_add(1),
            vec![(id, Some(bytes))],
        )?;
        Ok(id)
    }

    /// The frozen copy of a job's design.
    ///
    /// # Errors
    ///
    /// [`QueueError::MissingCopy`] when it is missing or unreadable, or
    /// [`QueueError::Unknown`] when the job is not in the queue.
    pub fn design(&self, job: u64) -> Result<Document, QueueError> {
        if !self.jobs.iter().any(|j| j.id == job) {
            return Err(QueueError::Unknown(job));
        }
        let bytes = self.copy_bytes(job).ok_or(QueueError::MissingCopy(job))?;
        ricuci_doc::native::load(&bytes).map_err(|_| QueueError::MissingCopy(job))
    }

    fn copy_bytes(&self, job: u64) -> Option<Vec<u8>> {
        if let Some(bytes) = self.copies.get(&job) {
            return Some(bytes.clone());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !self.memory_copies() {
                return self.place.read_copy(job);
            }
        }
        None
    }

    /// `true` when the copy of `job` is probably there; on the browser it is
    /// discovered when [`Self::request_copy`] answers.
    #[must_use]
    pub fn has_copy(&self, job: u64) -> bool {
        if !self.jobs.iter().any(|j| j.id == job) {
            return false;
        }
        if self.copies.contains_key(&job) {
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.memory_copies() {
                return false;
            }
            self.place.copy_exists(job)
        }
        #[cfg(target_arch = "wasm32")]
        {
            !self.web.known_missing.contains(&job)
        }
    }

    /// Asks the browser for the copy of `job` (no-op on the desktop).
    pub fn request_copy(&mut self, job: u64) {
        #[cfg(target_arch = "wasm32")]
        {
            if self.session || !self.jobs.iter().any(|j| j.id == job) {
                return;
            }
            if self.copies.contains_key(&job)
                || self.web.requested_copies.contains(&job)
                || self.web.known_missing.contains(&job)
            {
                return;
            }
            if matches!(self.place, Place::Browser) {
                self.web.requested_copies.insert(job);
                browser::read_copy(job, self.web.tx.clone(), self.web.waker.clone());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = job;
    }

    /// Changes the total pieces of job `id` and saves; the pieces made stay
    /// within the new total.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown job, an invalid number or a failed write.
    pub fn set_job_pieces(&mut self, id: u64, pieces: u32) -> Result<(), QueueError> {
        self.ready_for_change()?;
        edit_job(self, id, |job| {
            if pieces == 0 || pieces > archive::MAX_PIECES {
                return Err(QueueError::Invalid("pieces"));
            }
            job.pieces = pieces;
            job.done = job.done.min(pieces);
            Ok(())
        })
    }

    /// Changes the pieces made of job `id` and saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown job, more pieces made than total or a
    /// failed write.
    pub fn set_job_done(&mut self, id: u64, done: u32) -> Result<(), QueueError> {
        self.ready_for_change()?;
        edit_job(self, id, |job| {
            if done > job.pieces {
                return Err(QueueError::Invalid("done"));
            }
            job.done = done;
            Ok(())
        })
    }

    /// Changes the machine of job `id` and saves; `None` leaves it unassigned.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown job, an invalid machine id or a failed
    /// write.
    pub fn set_job_machine(&mut self, id: u64, machine: Option<u64>) -> Result<(), QueueError> {
        self.ready_for_change()?;
        edit_job(self, id, |job| {
            if machine.is_some_and(|m| !(1..=archive::MAX_ID).contains(&m)) {
                return Err(QueueError::Invalid("machine"));
            }
            job.machine = machine;
            Ok(())
        })
    }

    /// Changes the notes of job `id` and saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown job, notes over the limit or a failed
    /// write.
    pub fn set_job_notes(&mut self, id: u64, notes: &str) -> Result<(), QueueError> {
        self.ready_for_change()?;
        edit_job(self, id, |job| {
            if !archive::text(notes, MAX_TEXT_BYTES, true) {
                return Err(QueueError::Invalid("notes"));
            }
            job.notes = notes.to_owned();
            Ok(())
        })
    }

    /// Removes job `id` and its copy, then saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown job or a failed write.
    pub fn remove_job(&mut self, id: u64) -> Result<(), QueueError> {
        self.ready_for_change()?;
        if !self.jobs.iter().any(|j| j.id == id) {
            return Err(QueueError::Unknown(id));
        }
        let jobs: Vec<Job> = self.jobs.iter().filter(|j| j.id != id).cloned().collect();
        self.commit(
            self.orders.clone(),
            jobs,
            self.next_order,
            self.next_job,
            vec![(id, None)],
        )
    }

    /// Moves job `id` by `delta` places in the queue order and saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown job or a failed write.
    pub fn move_job(&mut self, id: u64, delta: i32) -> Result<(), QueueError> {
        self.ready_for_change()?;
        let Some(index) = self.jobs.iter().position(|j| j.id == id) else {
            return Err(QueueError::Unknown(id));
        };
        let last = self.jobs.len().saturating_sub(1);
        let target = if delta >= 0 {
            index
                .saturating_add(usize::try_from(delta).unwrap_or(usize::MAX))
                .min(last)
        } else {
            index.saturating_sub(usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX))
        };
        if target == index {
            return Ok(());
        }
        let mut jobs = self.jobs.clone();
        let job = jobs.remove(index);
        jobs.insert(target, job);
        self.commit(
            self.orders.clone(),
            jobs,
            self.next_order,
            self.next_job,
            Vec::new(),
        )
    }

    fn commit(
        &mut self,
        orders: Vec<Order>,
        jobs: Vec<Job>,
        next_order: u64,
        next_job: u64,
        copies: Vec<(u64, Option<Vec<u8>>)>,
    ) -> Result<(), QueueError> {
        let text = archive::encode(&StoreData {
            orders: orders.clone(),
            jobs: jobs.clone(),
            next_order,
            next_job,
        })
        .ok_or(QueueError::Write)?;
        if text.len() > MAX_QUEUE_BYTES {
            return Err(QueueError::Invalid("queue"));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let copy_changed = !copies.is_empty();
            if self.unreadable {
                if !self.place.set_aside_archive() {
                    return Err(QueueError::Write);
                }
                self.unreadable = false;
            }
            let memory = self.memory_copies();
            let mut written: Vec<u64> = Vec::new();
            for (job, op) in &copies {
                if let Some(bytes) = op
                    && !memory
                {
                    if self.place.write_copy(*job, bytes) {
                        written.push(*job);
                    } else {
                        for id in &written {
                            let _ = self.place.remove_copy(*id);
                        }
                        return Err(QueueError::Write);
                    }
                }
            }
            if !self.place.write_archive(&text) {
                for id in &written {
                    let _ = self.place.remove_copy(*id);
                }
                return Err(QueueError::Write);
            }
            for (job, op) in copies {
                match op {
                    Some(bytes) => {
                        if memory {
                            self.copies.insert(job, bytes);
                        }
                    }
                    None => {
                        if memory {
                            self.copies.remove(&job);
                        } else {
                            let _ = self.place.remove_copy(job);
                        }
                    }
                }
            }
            self.orders = orders;
            self.jobs = jobs;
            self.next_order = next_order;
            self.next_job = next_job;
            self.revision = self.revision.wrapping_add(1);
            if copy_changed {
                self.copy_revision = self.copy_revision.wrapping_add(1);
            }
            Ok(())
        }
        #[cfg(target_arch = "wasm32")]
        {
            let memory = self.memory_copies();
            let new_revision = self.revision.wrapping_add(1);
            let copy_changed = !copies.is_empty();
            let mut browser_copies = Vec::new();
            self.orders = orders;
            self.jobs = jobs;
            self.next_order = next_order;
            self.next_job = next_job;
            self.revision = new_revision;
            if copy_changed {
                self.copy_revision = self.copy_revision.wrapping_add(1);
            }
            for (job, op) in copies {
                match op {
                    Some(bytes) => {
                        self.copies.insert(job, bytes.clone());
                        if !memory {
                            browser_copies.push((job, Some(bytes)));
                        }
                    }
                    None => {
                        self.copies.remove(&job);
                        self.web.known_missing.remove(&job);
                        self.web.requested_copies.remove(&job);
                        if !memory {
                            browser_copies.push((job, None));
                        }
                    }
                }
            }
            if memory {
                return Ok(());
            }
            self.web.pending.insert(new_revision, self.snapshot());
            browser::save(
                new_revision,
                text,
                browser_copies,
                self.web.tx.clone(),
                self.web.waker.clone(),
            );
            Ok(())
        }
    }
}

fn edit_job(
    store: &mut QueueStore,
    id: u64,
    change: impl FnOnce(&mut Job) -> Result<(), QueueError>,
) -> Result<(), QueueError> {
    let Some(index) = store.jobs.iter().position(|j| j.id == id) else {
        return Err(QueueError::Unknown(id));
    };
    let mut jobs = store.jobs.clone();
    let job = jobs.get_mut(index).ok_or(QueueError::Unknown(id))?;
    change(job)?;
    archive::validate_job(job)?;
    store.commit(
        store.orders.clone(),
        jobs,
        store.next_order,
        store.next_job,
        Vec::new(),
    )
}

/// Summary of a design: size, stitches, threads and time of one piece at
/// 700 stitches per minute.
fn summarise(document: &Document) -> JobSummary {
    let mut cache = StitchCache::default();
    let output = document.to_machine(&mut cache);
    let design: &MachineDesign = &output.design;
    let counts = stats(design, &ThreadUse::default());
    let piece_s = sew_time_s(&counts, &Rates::default());
    let threads = if design.threads.is_empty() {
        counts
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                block.thread.clone().unwrap_or_else(|| {
                    let palette = ricuci_doc::FALLBACK_PALETTE;
                    Thread::rgb(palette[index % palette.len()])
                })
            })
            .collect()
    } else {
        design.threads.clone()
    };
    JobSummary {
        size_mm: counts.size_mm,
        stitches: counts.stitches,
        threads,
        piece_s,
    }
}
