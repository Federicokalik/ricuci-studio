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

use ricuci_doc::Thread;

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

/// The orders and the jobs.
#[derive(Debug, Default)]
pub struct QueueStore {
    orders: Vec<Order>,
    jobs: Vec<Job>,
    loaded: bool,
    session: bool,
}

impl QueueStore {
    /// A store in memory only.
    #[must_use]
    pub fn session() -> Self {
        Self {
            loaded: true,
            session: true,
            ..Self::default()
        }
    }

    /// Loads the store on first use (module rules).
    pub fn ensure_loaded(&mut self) {
        // W0 placeholder of the P8 contracts: slice Q reads the store.
        self.loaded = true;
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
        document: &ricuci_doc::Document,
        pieces: u32,
    ) -> Result<u64, QueueError> {
        // W0 placeholder of the P8 contracts: slice Q writes the body.
        let _ = (order, design, document, pieces, self.session);
        Err(QueueError::Write)
    }

    /// The frozen copy of a job's design.
    ///
    /// # Errors
    ///
    /// [`QueueError::MissingCopy`] when it is missing or unreadable.
    pub fn design(&self, job: u64) -> Result<ricuci_doc::Document, QueueError> {
        // W0 placeholder of the P8 contracts: slice Q writes the body.
        Err(QueueError::MissingCopy(job))
    }
}
