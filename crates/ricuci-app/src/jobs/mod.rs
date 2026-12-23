// SPDX-License-Identifier: AGPL-3.0-or-later

//! Work off the interface thread (ADR 0029): the check of the editor and the
//! stitches of the Lettering preview.
//!
//! - A job goes in the queue of its [`Key`]. A new request on a key takes the
//!   place of the one before, which is cancelled; one job per key runs at a
//!   time, and the keys take turns.
//! - The interface asks at every frame with [`Runner::take`], which never
//!   waits; an answer that arrives asks for a repaint.
//! - Where the jobs run ([`Place`]): on threads (desktop), in a Web Worker
//!   (browser), one per frame on this thread when the worker does not start or
//!   breaks. A runner that was not started runs a job in [`Runner::submit`]:
//!   the interface tests see the result in the same frame.
//!
//! The place never changes a result: every one calls `ricuci_jobs::run_in`.

mod queue;
#[cfg(not(target_arch = "wasm32"))]
mod threads;
#[cfg(target_arch = "wasm32")]
mod worker;

use std::time::Duration;

use eframe::egui;
use ricuci_jobs::{Job, JobOutput, run_in};

use queue::{Claim, Queue};
pub use queue::{JobId, Key};

use crate::editor::Editor;

#[cfg(not(target_arch = "wasm32"))]
pub use threads::MAX_THREADS;

/// Time a job lasts before the interface says it is running, seconds: a
/// shorter one would only flicker.
pub const SHOW_AFTER_S: f64 = 0.15;

/// Where the jobs run.
#[derive(Debug, Default)]
enum Place {
    /// In [`Runner::submit`].
    #[default]
    Immediate,
    /// One per call of [`Runner::poll`], on this thread.
    Frames(Queue),
    #[cfg(not(target_arch = "wasm32"))]
    Threads(threads::Pool),
    #[cfg(target_arch = "wasm32")]
    Worker(worker::Link),
}

/// The jobs of the app.
#[derive(Debug, Default)]
pub struct Runner {
    place: Place,
    /// The jobs of [`Place::Immediate`].
    here: Queue,
    /// To ask for a repaint; `None` until the runner starts.
    ctx: Option<egui::Context>,
    /// The browser worker is gone and nobody said it yet.
    lost: bool,
    /// The last check asked, and the generation it is of.
    checking: Option<(JobId, u64)>,
}

impl Runner {
    /// A runner that runs every job at once, until [`Self::start`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs the jobs off this thread from now on: threads on the desktop, a
    /// Web Worker in the browser.
    pub fn start(&mut self, ctx: &egui::Context) {
        self.ctx = Some(ctx.clone());
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.place = Place::Threads(threads::Pool::new(ctx.clone()));
        }
        #[cfg(target_arch = "wasm32")]
        match worker::Link::new(ctx) {
            Ok(link) => self.place = Place::Worker(link),
            Err(error) => {
                log::error!("the worker does not start: {error}");
                self.fall_back(Queue::default());
            }
        }
    }

    /// Runs the jobs on this thread, one per frame, as when the browser
    /// worker does not start.
    pub fn start_without_worker(&mut self, ctx: &egui::Context) {
        self.ctx = Some(ctx.clone());
        self.fall_back(Queue::default());
    }

    fn fall_back(&mut self, queue: Queue) {
        self.place = Place::Frames(queue);
        self.lost = true;
        self.repaint();
    }

    fn repaint(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    /// The jobs do not run in [`Self::submit`].
    #[must_use]
    pub const fn is_started(&self) -> bool {
        !matches!(self.place, Place::Immediate)
    }

    /// Asks for `job` on `key`, in place of the job asked there before.
    /// Returns its number, which [`Self::take`] gives back.
    pub fn submit(&mut self, key: Key, job: Job) -> JobId {
        match &mut self.place {
            Place::Immediate => {
                let id = self.here.submit(key, job);
                while run_one(&mut self.here) {}
                id
            }
            Place::Frames(queue) => {
                let id = queue.submit(key, job);
                self.repaint();
                id
            }
            #[cfg(not(target_arch = "wasm32"))]
            Place::Threads(pool) => pool.submit(key, job),
            #[cfg(target_arch = "wasm32")]
            Place::Worker(link) => link.submit(key, job),
        }
    }

    /// Runs `with` on the queue, wherever it is.
    fn queue<T>(&mut self, with: impl FnOnce(&mut Queue) -> T) -> T {
        match &mut self.place {
            Place::Immediate => with(&mut self.here),
            Place::Frames(queue) => with(queue),
            #[cfg(not(target_arch = "wasm32"))]
            Place::Threads(pool) => pool.with(with),
            #[cfg(target_arch = "wasm32")]
            Place::Worker(link) => link.with(with),
        }
    }

    /// Drops the job of `key` and its answer.
    pub fn cancel(&mut self, key: Key) {
        self.queue(|queue| queue.cancel(key));
    }

    /// The answer to the last request on `key`, once.
    pub fn take(&mut self, key: Key) -> Option<(JobId, JobOutput)> {
        self.queue(|queue| queue.take(key))
    }

    /// The last request on `key` has no answer yet.
    pub fn is_busy(&mut self, key: Key) -> bool {
        self.queue(|queue| queue.is_busy(key))
    }

    /// The generation of the design whose check is the request `id`.
    fn check_generation(&self, id: JobId) -> Option<u64> {
        self.checking
            .and_then(|(asked, generation)| (asked == id).then_some(generation))
    }

    /// Once per frame, before the answers are read: runs one job when there
    /// is no worker, and notices a worker that broke.
    pub fn poll(&mut self) {
        #[cfg(target_arch = "wasm32")]
        if let Place::Worker(link) = &mut self.place
            && let Some(queue) = link.broken()
        {
            self.fall_back(queue);
            return;
        }
        if let Place::Frames(queue) = &mut self.place
            && run_one(queue)
        {
            self.repaint();
        }
    }

    /// Whether the worker is gone; `true` once, for the message.
    pub fn take_lost(&mut self) -> bool {
        std::mem::take(&mut self.lost)
    }
}

/// Time the status bar says that the browser worker is missing, seconds.
const NOTICE_S: f64 = 8.0;

/// The work of `jobs` at the start of a frame. `notice` is until when the
/// status bar says that the worker is missing; returns the new one.
pub fn frame(ctx: &egui::Context, jobs: &mut Runner, notice: Option<f64>) -> Option<f64> {
    jobs.poll();
    let now = ctx.input(|input| input.time);
    let notice = if jobs.take_lost() {
        Some(now + NOTICE_S)
    } else {
        notice.filter(|&until| now < until)
    };
    if let Some(until) = notice {
        ctx.request_repaint_after(Duration::from_secs_f64((until - now).max(0.0)));
    }
    notice
}

/// Moves the sewing check of `editor` to and from `jobs`, once per frame.
pub fn check(jobs: &mut Runner, editor: &mut Editor) {
    editor.set_check_in_job(jobs.is_started());
    if !jobs.is_started() {
        return;
    }
    if let Some((id, output)) = jobs.take(Key::Check)
        && let Some(generation) = jobs.check_generation(id)
    {
        let issues = match output {
            JobOutput::Checked(issues) => Some(issues),
            other => {
                log::error!("the check has no result: {other:?}");
                None
            }
        };
        let _ = editor.set_issues(generation, issues);
    }
    if let Some((generation, job)) = editor.check_job() {
        let id = jobs.submit(Key::Check, job);
        jobs.checking = Some((id, generation));
    }
}

/// Runs the next job of `queue` here; `false` when there is none.
fn run_one(queue: &mut Queue) -> bool {
    let Some(claim) = queue.claim() else {
        return false;
    };
    let Claim {
        key,
        id,
        job,
        cancel,
        mut context,
    } = claim;
    let output = run_in(&job, &mut context, &cancel);
    queue.finish(key, id, Some(context), output);
    true
}
