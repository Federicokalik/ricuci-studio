// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Web Worker of the browser app (ADR 0029): runs the jobs of
//! `ricuci-jobs` off the interface thread.
//!
//! trunk builds it from the second Rust link of `web/index.html`, with a
//! script that loads it (`ricuci-worker_loader.js`). The protocol is written
//! in `ricuci-app`, `src/jobs/worker.rs`: a number with the version of the
//! encoding when it is ready, then one `ArrayBuffer` back for each one that
//! comes. On the desktop the jobs run on threads and this program is empty.

#[cfg(not(target_arch = "wasm32"))]
fn main() {}

#[cfg(target_arch = "wasm32")]
fn main() -> Result<(), wasm_bindgen::JsValue> {
    use js_sys::{Array, ArrayBuffer, Uint8Array};
    use ricuci_jobs::{Cancel, Context, ENCODING_VERSION, JobOutput, encode_output, run_in};
    use wasm_bindgen::prelude::Closure;
    use wasm_bindgen::{JsCast as _, JsValue};
    use web_sys::{DedicatedWorkerGlobalScope, MessageEvent};

    let scope: DedicatedWorkerGlobalScope = js_sys::global().dyn_into()?;
    let answer = scope.clone();
    let mut context = Context::new();
    let on_message = Closure::<dyn FnMut(MessageEvent) -> Result<(), JsValue>>::new(
        move |event: MessageEvent| {
            let buffer: ArrayBuffer = event.data().dyn_into()?;
            let output = match context.decode_job(&Uint8Array::new(&buffer).to_vec()) {
                // Nobody can set this flag from the page: a job that is no
                // longer wanted runs to its end, and the page drops it.
                Ok(job) => run_in(&job, &mut context, &Cancel::new()),
                Err(error) => JobOutput::Failed(error),
            };
            let bytes = encode_output(&output);
            let buffer = Uint8Array::from(bytes.as_slice()).buffer();
            answer.post_message_with_transfer(&buffer, &Array::of1(&buffer))
        },
    );
    scope.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    // It listens as long as the worker lives.
    on_message.forget();
    scope.post_message(&JsValue::from(ENCODING_VERSION))
}
