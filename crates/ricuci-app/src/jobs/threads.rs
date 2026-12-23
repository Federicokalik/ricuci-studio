// SPDX-License-Identifier: AGPL-3.0-or-later

//! The jobs of the desktop app: a few threads that share one queue.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use eframe::egui;
use ricuci_jobs::{Job, JobError, JobOutput, run_in};

use super::queue::{Claim, JobId, Key, Queue};

/// Most threads of the jobs.
pub const MAX_THREADS: usize = 4;

#[derive(Debug, Default)]
struct State {
    queue: Queue,
    /// Threads that wait for a job.
    idle: usize,
    closed: bool,
}

#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    work: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // The queue is whole between two calls: a panic elsewhere under the
        // lock leaves nothing half done.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The threads. They start when there is work and end with the pool, without
/// anyone waiting for the job they are on.
#[derive(Debug)]
pub(super) struct Pool {
    shared: Arc<Shared>,
    ctx: egui::Context,
    threads: usize,
    limit: usize,
}

impl Pool {
    pub(super) fn new(ctx: egui::Context) -> Self {
        // One core stays to the interface.
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        Self {
            shared: Arc::default(),
            ctx,
            threads: 0,
            limit: cores.saturating_sub(1).clamp(1, MAX_THREADS),
        }
    }

    pub(super) fn submit(&mut self, key: Key, job: Job) -> JobId {
        let (id, short) = {
            let mut state = self.shared.lock();
            let id = state.queue.submit(key, job);
            (id, state.idle < state.queue.waiting())
        };
        if short && self.threads < self.limit {
            self.spawn();
        }
        self.shared.work.notify_one();
        if self.threads == 0 {
            // The system gives no thread at all: here, late but done.
            log::error!("no thread for the jobs");
            let _ = super::run_one(&mut self.shared.lock().queue);
            self.ctx.request_repaint();
        }
        id
    }

    fn spawn(&mut self) {
        let shared = Arc::clone(&self.shared);
        let ctx = self.ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("ricuci-jobs".into())
            .spawn(move || work(&shared, &ctx));
        match spawned {
            Ok(_) => self.threads += 1,
            Err(error) => log::error!("a thread for the jobs does not start: {error}"),
        }
    }

    pub(super) fn with<T>(&self, with: impl FnOnce(&mut Queue) -> T) -> T {
        with(&mut self.shared.lock().queue)
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.closed = true;
        state.queue.cancel_all();
        drop(state);
        self.shared.work.notify_all();
    }
}

/// The life of a thread.
fn work(shared: &Shared, ctx: &egui::Context) {
    let mut state = shared.lock();
    while !state.closed {
        let Some(claim) = state.queue.claim() else {
            state.idle += 1;
            state = shared
                .work
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            state.idle -= 1;
            continue;
        };
        drop(state);
        let Claim {
            key,
            id,
            job,
            cancel,
            mut context,
        } = claim;
        // A defect in a job must not leave its key waiting for ever.
        let result = catch_unwind(AssertUnwindSafe(|| {
            let output = run_in(&job, &mut context, &cancel);
            (context, output)
        }));
        let (context, output) = match result {
            Ok((context, output)) => (Some(context), output),
            Err(_) => {
                log::error!("a job of {key:?} stopped half way");
                (None, JobOutput::Failed(JobError::Crashed))
            }
        };
        // The document can be large: freed before the lock.
        drop(job);
        state = shared.lock();
        let kept = state.queue.finish(key, id, context, output);
        if kept {
            drop(state);
            ctx.request_repaint();
            state = shared.lock();
        }
    }
}
