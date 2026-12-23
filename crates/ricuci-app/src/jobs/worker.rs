// SPDX-License-Identifier: AGPL-3.0-or-later

//! The jobs of the browser: one Web Worker, the crate `ricuci-worker`.
//!
//! Protocol, over `postMessage`:
//! 1. the worker says it is ready with a number, the version of the encoding
//!    it speaks; another version is an old worker from the browser cache, and
//!    counts as broken;
//! 2. the page sends one job, an `ArrayBuffer` (transferred) with the bytes of
//!    `ricuci_jobs::encode_job_for`;
//! 3. the worker answers it with an `ArrayBuffer` (transferred) with the bytes
//!    of `ricuci_jobs::encode_output`; only then the page sends the next one.
//!
//! One job at a time needs no numbers in the messages, and leaves the queue on
//! this side, where a request still waiting can be replaced. A job already
//! sent runs to its end; its answer is dropped if nobody wants it any more.
//!
//! The worker is broken when the browser reports an error (missing file, no
//! memory, a defect) or when it is not ready within [`READY_WITHIN_S`]. The
//! job it had fails, and is not tried again here: it could take the page down
//! too. The queue goes back to the runner.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use eframe::egui;
use js_sys::{Array, ArrayBuffer, Uint8Array};
use ricuci_jobs::{
    ENCODING_VERSION, Job, JobError, JobOutput, KnownFonts, decode_output, encode_job_for, run_in,
};
use wasm_bindgen::prelude::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use web_sys::{Event, MessageEvent, Worker};

use super::queue::{Claim, JobId, Key, Queue};

/// The script trunk makes for the worker of `web/index.html`, beside the page.
const SCRIPT: &str = "./ricuci-worker_loader.js";
/// Time the worker has to load, seconds.
const READY_WITHIN_S: f64 = 20.0;

/// The page side of the worker.
#[derive(Debug)]
struct Shared {
    worker: Worker,
    ctx: egui::Context,
    queue: Queue,
    known: KnownFonts,
    ready: bool,
    broken: bool,
    /// The job the worker has.
    sent: Option<(Key, JobId)>,
}

/// The worker and what listens to it.
#[derive(Debug)]
pub(super) struct Link {
    shared: Rc<RefCell<Shared>>,
    /// Time by which the worker must be ready.
    deadline: f64,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(Event)>,
}

impl Link {
    pub(super) fn new(ctx: &egui::Context) -> Result<Self, String> {
        let worker = Worker::new(SCRIPT).map_err(|error| format!("{error:?}"))?;
        let shared = Rc::new(RefCell::new(Shared {
            worker: worker.clone(),
            ctx: ctx.clone(),
            queue: Queue::default(),
            known: KnownFonts::new(),
            ready: false,
            broken: false,
            sent: None,
        }));
        let for_message = Rc::clone(&shared);
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            for_message.borrow_mut().receive(&event.data());
        });
        let for_error = Rc::clone(&shared);
        let on_error = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
            for_error
                .borrow_mut()
                .fail("the worker stopped with an error");
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        worker.set_onmessageerror(Some(on_error.as_ref().unchecked_ref()));
        ctx.request_repaint_after(Duration::from_secs_f64(READY_WITHIN_S));
        Ok(Self {
            shared,
            deadline: ctx.input(|input| input.time) + READY_WITHIN_S,
            _on_message: on_message,
            _on_error: on_error,
        })
    }

    pub(super) fn submit(&self, key: Key, job: Job) -> JobId {
        let mut shared = self.shared.borrow_mut();
        let id = shared.queue.submit(key, job);
        shared.send_next();
        id
    }

    pub(super) fn with<T>(&self, with: impl FnOnce(&mut Queue) -> T) -> T {
        with(&mut self.shared.borrow_mut().queue)
    }

    /// The queue, when the worker is broken.
    pub(super) fn broken(&self) -> Option<Queue> {
        let mut shared = self.shared.borrow_mut();
        if !shared.ready && shared.ctx.input(|input| input.time) >= self.deadline {
            shared.fail("the worker is not ready in time");
        }
        shared.broken.then(|| std::mem::take(&mut shared.queue))
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let shared = self.shared.borrow();
        shared.worker.set_onmessage(None);
        shared.worker.set_onerror(None);
        shared.worker.set_onmessageerror(None);
        shared.worker.terminate();
    }
}

impl Shared {
    fn receive(&mut self, data: &JsValue) {
        if let Some(version) = data.as_f64() {
            if version == f64::from(ENCODING_VERSION) {
                self.ready = true;
                self.send_next();
            } else {
                self.fail("the worker is of another version");
            }
        } else if let Some(buffer) = data.dyn_ref::<ArrayBuffer>() {
            let bytes = Uint8Array::new(buffer).to_vec();
            let output = decode_output(&bytes).unwrap_or_else(JobOutput::Failed);
            self.end(output);
            self.send_next();
        } else {
            self.fail("the worker sent an unknown message");
        }
    }

    /// The job the worker had ended with `output`.
    fn end(&mut self, output: JobOutput) {
        if let Some((key, id)) = self.sent.take()
            && self.queue.finish(key, id, None, output)
        {
            self.ctx.request_repaint();
        }
    }

    fn fail(&mut self, why: &str) {
        if !self.broken {
            log::error!("{why}");
            self.broken = true;
            self.end(JobOutput::Failed(JobError::Crashed));
            self.ctx.request_repaint();
        }
    }

    /// Sends the next job if the worker is free.
    fn send_next(&mut self) {
        while self.ready && !self.broken && self.sent.is_none() {
            let Some(claim) = self.queue.claim() else {
                return;
            };
            let Claim {
                key,
                id,
                job,
                cancel,
                mut context,
            } = claim;
            let Ok(bytes) = encode_job_for(&job, &mut self.known) else {
                // A document no file can hold: the job runs here.
                let output = run_in(&job, &mut context, &cancel);
                let _ = self.queue.finish(key, id, Some(context), output);
                self.ctx.request_repaint();
                continue;
            };
            self.sent = Some((key, id));
            let buffer = Uint8Array::from(bytes.as_slice()).buffer();
            let transfer = Array::of1(&buffer);
            if let Err(error) = self.worker.post_message_with_transfer(&buffer, &transfer) {
                self.fail(&format!("a job does not reach the worker: {error:?}"));
            }
        }
    }
}
