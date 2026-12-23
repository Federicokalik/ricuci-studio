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
//! - A copy belongs to its job: the job keeps the SHA-256 of the bytes and
//!   every read checks it. A new copy is never written over another file.
//! - Two windows: a save first compares the archive with the one this store
//!   read or wrote last. When it changed nothing is written, the store reads
//!   it again and the change is refused with [`QueueError::Changed`].
//! - An archive that does not parse is put aside (`queue.json.bad`, `.bad.1`,
//!   …) and the copies stay. An archive the disk does not let read is left
//!   alone: the store is read only ([`QueueStore::is_unreadable`]) until
//!   [`QueueStore::retry`] reads it.
//! - Untrusted input: at most [`MAX_ORDERS`] orders, [`MAX_JOBS`] jobs,
//!   [`MAX_QUEUE_BYTES`] for `queue.json`, names within
//!   [`MAX_NAME_BYTES`], notes within [`MAX_TEXT_BYTES`];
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
#[cfg(any(target_arch = "wasm32", test))]
mod outbox;
mod place;

use std::collections::HashSet;
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use std::sync::mpsc::{self, Receiver, Sender};

use ricuci_doc::stats::{Rates, ThreadUse, sew_time_s, stats};
use ricuci_doc::{Document, FontLibrary, MachineDesign, StitchCache, Thread};

use archive::StoreData;
use place::Place;
#[cfg(not(target_arch = "wasm32"))]
use place::{ArchiveRead, NewCopy};

/// Most orders.
pub const MAX_ORDERS: usize = 500;
/// Most jobs.
pub const MAX_JOBS: usize = 2000;
/// Largest `queue.json`, bytes.
pub const MAX_QUEUE_BYTES: usize = 4 * 1024 * 1024;
/// Longest client or design name, bytes.
pub const MAX_NAME_BYTES: usize = 200;
/// Longest note, bytes.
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
    /// SHA-256 of the bytes of the frozen copy, 64 lowercase hexadecimal
    /// digits. A job of an archive without it has no usable copy.
    pub copy_sha256: Option<String>,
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
    /// Another window changed the queue: it was read again, nothing was
    /// written.
    Changed,
    /// The saved queue cannot be read now: the store is read only.
    Unreadable,
}

/// Copies the browser store keeps in memory once they are saved or read.
#[cfg(target_arch = "wasm32")]
const KEPT_COPIES: usize = 4;

/// The bytes of a frozen copy, or where they are. It can go to another
/// thread: reading and checking a large copy takes a while.
#[derive(Clone, Debug)]
pub struct CopySource {
    bytes: CopyBytes,
    sha256: String,
}

#[derive(Clone, Debug)]
enum CopyBytes {
    Memory(Arc<[u8]>),
    #[cfg(not(target_arch = "wasm32"))]
    File(std::path::PathBuf),
}

impl CopySource {
    /// The bytes, when they are the ones of the job.
    fn read(&self) -> Option<Arc<[u8]>> {
        let bytes = match &self.bytes {
            CopyBytes::Memory(bytes) => Arc::clone(bytes),
            #[cfg(not(target_arch = "wasm32"))]
            CopyBytes::File(path) => place::read_capped(path, place::MAX_FILE_BYTES)
                .ok()
                .flatten()?
                .into(),
        };
        (archive::copy_hash(&bytes) == self.sha256).then_some(bytes)
    }

    /// The bytes are there and are still the ones of the job.
    #[must_use]
    pub fn is_intact(&self) -> bool {
        self.read().is_some()
    }

    /// The design; `None` when the copy is missing, changed or unreadable.
    #[must_use]
    pub fn document(&self) -> Option<Document> {
        ricuci_doc::native::load(&self.read()?).ok()
    }
}

/// What the browser store needs besides the orders and the jobs.
#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
struct Web {
    tx: Sender<browser::BrowserEvent>,
    rx: Receiver<browser::BrowserEvent>,
    waker: browser::Waker,
    requested: bool,
    outbox: outbox::Outbox,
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
            outbox: outbox::Outbox::default(),
            requested_copies: HashSet::new(),
            known_missing: HashSet::new(),
        }
    }
}

/// The orders and the jobs.
#[derive(Debug, Default)]
pub struct QueueStore {
    data: StoreData,
    loaded: bool,
    place: Place,
    /// The saved archive could not be read, or put aside: a save would lose
    /// it.
    unreadable: bool,
    /// The archive this store read or wrote last.
    #[cfg(not(target_arch = "wasm32"))]
    seen: archive::Seen,
    /// Copies in memory, the most recent last: all of them in a session
    /// store, the last few in the browser, none on the desktop.
    copies: Vec<(u64, Arc<[u8]>)>,
    revision: u64,
    copy_revision: u64,
    error: Option<QueueError>,
    #[cfg(target_arch = "wasm32")]
    web: Web,
}

impl QueueStore {
    /// A store in memory only.
    #[must_use]
    pub fn session() -> Self {
        Self {
            loaded: true,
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
        #[cfg(not(target_arch = "wasm32"))]
        if !self.loaded {
            self.place.resolve();
            self.loaded = true;
            let mut read = self.place.read_archive();
            // Kept until the end: only one window puts the archive aside.
            let mut _lock = None;
            if matches!(read, ArchiveRead::Invalid) {
                read = match self.place.lock() {
                    Ok(lock) => {
                        _lock = lock;
                        self.place.read_archive()
                    }
                    Err(_) => ArchiveRead::Failed,
                };
            }
            self.take_in(read);
        }
        #[cfg(target_arch = "wasm32")]
        {
            if !self.loaded && !self.web.requested {
                self.place.resolve();
                if matches!(self.place, Place::Browser) {
                    self.web.requested = true;
                    browser::load(self.web.tx.clone(), self.web.waker.clone());
                } else {
                    self.loaded = true;
                }
            }
            self.poll();
        }
    }

    /// Replaces the store with what was read. The caller holds the lock when
    /// the archive is not valid.
    #[cfg(not(target_arch = "wasm32"))]
    fn take_in(&mut self, read: ArchiveRead) {
        self.unreadable = false;
        match read {
            ArchiveRead::Data(data, seen) => {
                self.adopt(data);
                self.seen = Some(seen);
            }
            ArchiveRead::Failed => self.unreadable = true,
            ArchiveRead::Invalid if !self.place.set_aside_archive() => self.unreadable = true,
            ArchiveRead::Nothing | ArchiveRead::Invalid => {
                self.adopt(StoreData {
                    next_job: archive::id_after(self.place.copy_ids().into_iter()),
                    ..StoreData::default()
                });
                self.seen = None;
            }
        }
    }

    /// The saved queue could not be read: the store is read only and
    /// [`Self::retry`] tries again.
    #[must_use]
    pub fn is_unreadable(&self) -> bool {
        self.unreadable
    }

    /// Reads the saved queue again after [`Self::is_unreadable`].
    pub fn retry(&mut self) {
        if self.unreadable {
            self.unreadable = false;
            self.loaded = false;
            self.ensure_loaded();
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
                    browser::BrowserEvent::Loaded(result) => self.take_loaded(result),
                    browser::BrowserEvent::Saved(result) => self.take_saved(result),
                    browser::BrowserEvent::Copy { job, bytes } => self.take_copy(job, bytes),
                }
            }
            self.send_next();
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn take_loaded(&mut self, result: browser::LoadResult) {
        self.web.requested = false;
        self.loaded = true;
        let (data, seen) = match result {
            browser::LoadResult::Data(data, seen) => (data, Some(seen)),
            browser::LoadResult::Empty { used } => {
                let data = StoreData {
                    next_job: archive::id_after(used.into_iter()),
                    ..StoreData::default()
                };
                (data, None)
            }
            browser::LoadResult::Failed => {
                self.unreadable = true;
                return;
            }
        };
        self.web.outbox.reset(data.clone(), seen);
        self.adopt(data);
    }

    #[cfg(target_arch = "wasm32")]
    fn take_saved(&mut self, result: outbox::SaveResult) {
        let renumbered = match &result {
            outbox::SaveResult::Taken { job, .. } => Some(*job),
            _ => None,
        };
        match self.web.outbox.answer(result, &mut self.data) {
            outbox::Outcome::Continue => {
                if let Some(job) = renumbered {
                    // The bytes under the old id are of another job.
                    self.copies.retain(|(id, _)| *id != job);
                    self.changed(true);
                }
            }
            outbox::Outcome::Restore(data) => {
                self.adopt(data);
                self.error = Some(QueueError::Write);
            }
            outbox::Outcome::Reload => {
                self.loaded = false;
                self.error = Some(QueueError::Changed);
                self.ensure_loaded();
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn take_copy(&mut self, job: u64, bytes: Option<Arc<[u8]>>) {
        self.web.requested_copies.remove(&job);
        let expected = self.job(job).and_then(|j| j.copy_sha256.clone());
        match bytes {
            Some(bytes) if expected == Some(archive::copy_hash(&bytes)) => {
                self.keep_copy(job, bytes);
            }
            _ => {
                self.web.known_missing.insert(job);
            }
        }
        self.changed(true);
    }

    /// Starts the next save, when one waits and none runs.
    #[cfg(target_arch = "wasm32")]
    fn send_next(&mut self) {
        if let Some(request) = self.web.outbox.next(&self.data) {
            browser::save(request, self.web.tx.clone(), self.web.waker.clone());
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
        self.web.waker.set(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = ctx;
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
        &self.data.orders
    }

    /// The jobs, in queue order.
    #[must_use]
    pub fn jobs(&self) -> &[Job] {
        &self.data.jobs
    }

    fn job(&self, id: u64) -> Option<&Job> {
        self.data.jobs.iter().find(|job| job.id == id)
    }

    fn changed(&mut self, copies: bool) {
        self.revision = self.revision.wrapping_add(1);
        if copies {
            self.copy_revision = self.copy_revision.wrapping_add(1);
        }
    }

    /// Replaces the orders and the jobs; copies are read again when needed.
    fn adopt(&mut self, data: StoreData) {
        self.data = data;
        self.copies.clear();
        #[cfg(target_arch = "wasm32")]
        {
            self.web.requested_copies.clear();
            self.web.known_missing.clear();
        }
        self.changed(true);
    }

    /// Keeps a copy in memory as the most recent one.
    fn keep_copy(&mut self, job: u64, bytes: Arc<[u8]>) {
        self.copies.retain(|(id, _)| *id != job);
        self.copies.push((job, bytes));
        #[cfg(target_arch = "wasm32")]
        if !self.place.is_session() && self.copies.len() > KEPT_COPIES {
            self.copies.remove(0);
        }
    }

    fn ready_for_change(&mut self) -> Result<(), QueueError> {
        self.ensure_loaded();
        if self.unreadable {
            Err(QueueError::Unreadable)
        } else if self.loaded {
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
        if self.data.orders.len() >= MAX_ORDERS {
            return Err(QueueError::Full);
        }
        let id = self.data.next_order.max(1);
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
        let mut data = self.data.clone();
        data.orders.push(order);
        data.next_order = id.saturating_add(1);
        self.commit(data, None, &[])?;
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
        let Some(index) = self.data.orders.iter().position(|o| o.id == id) else {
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
        let mut data = self.data.clone();
        data.orders[index] = order;
        self.commit(data, None, &[])
    }

    /// Removes the order `id` together with its jobs and their copies, then
    /// saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown order or a failed write.
    pub fn remove_order(&mut self, id: u64) -> Result<(), QueueError> {
        self.ready_for_change()?;
        if !self.data.orders.iter().any(|o| o.id == id) {
            return Err(QueueError::Unknown(id));
        }
        let mut data = self.data.clone();
        data.orders.retain(|order| order.id != id);
        data.jobs.retain(|job| job.order != id);
        let removed: Vec<u64> = self
            .data
            .jobs
            .iter()
            .filter(|job| job.order == id)
            .map(|job| job.id)
            .collect();
        self.commit(data, None, &removed)
    }

    /// Adds a job with a frozen copy of `document` under `order`, then saves.
    /// `fonts` are the ones its texts use: the summary counts their stitches.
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
        fonts: &FontLibrary,
        pieces: u32,
    ) -> Result<u64, QueueError> {
        self.ready_for_change()?;
        if self.data.jobs.len() >= MAX_JOBS {
            return Err(QueueError::Full);
        }
        if !self.data.orders.iter().any(|o| o.id == order) {
            return Err(QueueError::Unknown(order));
        }
        let id = self.data.next_job.max(1);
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
        let bytes: Arc<[u8]> = bytes.into();
        let job = Job {
            id,
            order,
            design,
            pieces,
            done: 0,
            machine: None,
            notes: String::new(),
            copy_sha256: Some(archive::copy_hash(&bytes)),
            summary: summarise(document, fonts),
        };
        archive::validate_job(&job)?;
        let mut data = self.data.clone();
        data.jobs.push(job);
        data.next_job = id.saturating_add(1);
        self.commit(data, Some(bytes), &[])?;
        // The saved id: the first one may have had a copy already.
        self.data
            .jobs
            .last()
            .map(|job| job.id)
            .ok_or(QueueError::Write)
    }

    /// The frozen copy of a job's design, checked against its SHA-256.
    ///
    /// # Errors
    ///
    /// [`QueueError::MissingCopy`] when it is missing, changed or unreadable,
    /// or [`QueueError::Unknown`] when the job is not in the queue.
    pub fn design(&self, job: u64) -> Result<Document, QueueError> {
        if self.job(job).is_none() {
            return Err(QueueError::Unknown(job));
        }
        self.copy_source(job)
            .and_then(|source| source.document())
            .ok_or(QueueError::MissingCopy(job))
    }

    /// Where the copy of `job` is read from; `None` when there is none, or
    /// when the browser has not answered [`Self::request_copy`] yet.
    #[must_use]
    pub fn copy_source(&self, job: u64) -> Option<CopySource> {
        let sha256 = self.job(job)?.copy_sha256.clone()?;
        let kept = self
            .copies
            .iter()
            .find(|(id, _)| *id == job)
            .map(|(_, bytes)| Arc::clone(bytes));
        #[cfg(target_arch = "wasm32")]
        let kept = kept.or_else(|| self.web.outbox.copy(job));
        let bytes = kept.map(CopyBytes::Memory);
        #[cfg(not(target_arch = "wasm32"))]
        let bytes = bytes.or_else(|| self.place.copy_path(job).map(CopyBytes::File));
        Some(CopySource {
            bytes: bytes?,
            sha256,
        })
    }

    /// `true` when the copy of `job` is probably there, without reading it;
    /// on the browser it is discovered when [`Self::request_copy`] answers.
    #[must_use]
    pub fn has_copy(&self, job: u64) -> bool {
        if self.job(job).is_none_or(|j| j.copy_sha256.is_none()) {
            return false;
        }
        if self.copies.iter().any(|(id, _)| *id == job) {
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.place.copy_exists(job)
        }
        #[cfg(target_arch = "wasm32")]
        {
            !self.place.is_session() && !self.web.known_missing.contains(&job)
        }
    }

    /// The jobs [`Self::has_copy`] is true for, in one pass over the folder.
    #[must_use]
    pub fn jobs_with_copy(&self) -> HashSet<u64> {
        let mut present: HashSet<u64> = self.copies.iter().map(|(id, _)| *id).collect();
        #[cfg(not(target_arch = "wasm32"))]
        present.extend(self.place.copy_ids());
        #[cfg(target_arch = "wasm32")]
        present.extend(
            self.data
                .jobs
                .iter()
                .map(|job| job.id)
                .filter(|id| self.has_copy(*id)),
        );
        self.data
            .jobs
            .iter()
            .filter(|job| job.copy_sha256.is_some() && present.contains(&job.id))
            .map(|job| job.id)
            .collect()
    }

    /// Asks the browser for the copy of `job` (no-op on the desktop).
    pub fn request_copy(&mut self, job: u64) {
        #[cfg(target_arch = "wasm32")]
        {
            if !self.has_copy(job)
                || self.copy_source(job).is_some()
                || self.web.requested_copies.contains(&job)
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
        if self.job(id).is_none() {
            return Err(QueueError::Unknown(id));
        }
        let mut data = self.data.clone();
        data.jobs.retain(|job| job.id != id);
        self.commit(data, None, &[id])
    }

    /// Moves job `id` by `delta` places in the queue order and saves.
    ///
    /// # Errors
    ///
    /// [`QueueError`] for an unknown job or a failed write.
    pub fn move_job(&mut self, id: u64, delta: i32) -> Result<(), QueueError> {
        self.ready_for_change()?;
        let Some(index) = self.data.jobs.iter().position(|j| j.id == id) else {
            return Err(QueueError::Unknown(id));
        };
        let last = self.data.jobs.len().saturating_sub(1);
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
        let mut data = self.data.clone();
        let job = data.jobs.remove(index);
        data.jobs.insert(target, job);
        self.commit(data, None, &[])
    }

    /// Saves `data` and makes it the state of the store. `added` is the copy
    /// of its last job, `removed` the jobs whose copies go.
    fn commit(
        &mut self,
        data: StoreData,
        added: Option<Arc<[u8]>>,
        removed: &[u64],
    ) -> Result<(), QueueError> {
        let copies_changed = added.is_some() || !removed.is_empty();
        let text = archive::encode(&data).ok_or(QueueError::Write)?;
        if text.len() > MAX_QUEUE_BYTES {
            return Err(QueueError::Invalid("queue"));
        }
        if self.place.is_session() {
            self.data = data;
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            self.save(data, text, added.as_deref(), removed)?;
            #[cfg(target_arch = "wasm32")]
            {
                self.data = data;
                let put = added.clone().zip(self.data.jobs.last().map(|job| job.id));
                self.web.outbox.change(
                    put.map(|(bytes, id)| (id, outbox::CopyOp::Put(bytes)))
                        .into_iter()
                        .chain(removed.iter().map(|id| (*id, outbox::CopyOp::Delete))),
                );
                self.send_next();
            }
        }
        self.copies.retain(|(id, _)| !removed.contains(id));
        // The desktop reads its copies from the folder.
        if (cfg!(target_arch = "wasm32") || self.place.is_session())
            && let Some(bytes) = added
            && let Some(id) = self.data.jobs.last().map(|job| job.id)
        {
            self.keep_copy(id, bytes);
        }
        self.changed(copies_changed);
        Ok(())
    }

    /// Writes `data`, encoded in `text`, to the queue folder: the new copy
    /// first, the archive next, the removed copies last. Nothing changes when
    /// it fails, but for an archive another window wrote, which is read.
    #[cfg(not(target_arch = "wasm32"))]
    fn save(
        &mut self,
        mut data: StoreData,
        mut text: String,
        added: Option<&[u8]>,
        removed: &[u64],
    ) -> Result<(), QueueError> {
        if !self.place.create_folder() {
            return Err(QueueError::Write);
        }
        let _lock = self.place.lock().map_err(|_| QueueError::Write)?;
        if !self.place.archive_is(self.seen) {
            let read = self.place.read_archive();
            self.take_in(read);
            return Err(if self.unreadable {
                QueueError::Unreadable
            } else {
                QueueError::Changed
            });
        }
        let mut written = None;
        if let Some(bytes) = added {
            let mut id = data
                .jobs
                .last()
                .map(|job| job.id)
                .ok_or(QueueError::Write)?;
            loop {
                match self.place.create_copy(id, bytes) {
                    NewCopy::Written => break,
                    NewCopy::Taken if id < archive::MAX_ID => id += 1,
                    NewCopy::Taken => return Err(QueueError::Full),
                    NewCopy::Failed => return Err(QueueError::Write),
                }
            }
            written = Some(id);
            if let Some(job) = data.jobs.last_mut()
                && job.id != id
            {
                job.id = id;
                data.next_job = id.saturating_add(1);
                text = archive::encode(&data).unwrap_or_default();
            }
        }
        if text.is_empty() || !self.place.write_archive(&text) {
            if let Some(id) = written {
                self.place.remove_copy(id);
            }
            return Err(QueueError::Write);
        }
        self.seen = Some(archive::fingerprint(text.as_bytes()));
        for id in removed {
            self.place.remove_copy(*id);
        }
        self.data = data;
        Ok(())
    }
}

fn edit_job(
    store: &mut QueueStore,
    id: u64,
    change: impl FnOnce(&mut Job) -> Result<(), QueueError>,
) -> Result<(), QueueError> {
    let mut data = store.data.clone();
    let job = data
        .jobs
        .iter_mut()
        .find(|job| job.id == id)
        .ok_or(QueueError::Unknown(id))?;
    change(job)?;
    archive::validate_job(job)?;
    store.commit(data, None, &[])
}

/// Summary of a design: size, stitches, threads and time of one piece at
/// 700 stitches per minute.
fn summarise(document: &Document, fonts: &FontLibrary) -> JobSummary {
    let mut cache = StitchCache::with_fonts(fonts.clone());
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
