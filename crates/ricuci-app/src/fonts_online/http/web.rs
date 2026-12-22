// SPDX-License-Identifier: AGPL-3.0-or-later

//! The browser client: `fetch`, read piece by piece.
//!
//! The browser is told to fail on a redirect, to send no `Referer`, no
//! cookies and no credentials. An `AbortController` stops the request at the
//! deadline and when the app cancels it, also while nothing arrives.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use js_sys::{Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, ReadableStreamDefaultReader, ReferrerPolicy, RequestCredentials, RequestInit,
    RequestMode, RequestRedirect, Response, Window,
};

use super::{Collector, FetchRequest, Fetcher, Reply, TIMEOUT_S};
use crate::fonts_online::FontProblem;

/// How often the cancel of the app is looked at, in milliseconds.
const CANCEL_POLL_MS: i32 = 250;

/// The real client.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpFetcher;

impl HttpFetcher {
    /// The client; nothing is contacted until the first request.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, request: FetchRequest, cancel: Arc<AtomicBool>, reply: Reply) {
        spawn_local(async move {
            let result = run(&request, &cancel).await;
            // Once cancelled nobody waits for the answer.
            if !cancel.load(Ordering::Acquire) {
                reply(result);
            }
        });
    }
}

/// The request with its deadline and its cancel.
async fn run(request: &FetchRequest, cancel: &Arc<AtomicBool>) -> Result<Vec<u8>, FontProblem> {
    let window = web_sys::window().ok_or(FontProblem::Network)?;
    let controller = AbortController::new().map_err(|_| FontProblem::Network)?;
    // Without its timers a request could last for ever: it does not start.
    let timers = Timers::start(&window, &controller, cancel).map_err(|_| FontProblem::Network)?;
    let result = download(&window, &controller, request).await;
    // Stops what is left of the body after an error; nothing after the end.
    controller.abort();
    match result {
        Err(_) if timers.expired.get() => Err(FontProblem::Timeout),
        result => result,
    }
}

async fn download(
    window: &Window,
    controller: &AbortController,
    request: &FetchRequest,
) -> Result<Vec<u8>, FontProblem> {
    let init = RequestInit::new();
    init.set_method("GET");
    init.set_mode(RequestMode::Cors);
    init.set_credentials(RequestCredentials::Omit);
    init.set_redirect(RequestRedirect::Error);
    init.set_referrer_policy(ReferrerPolicy::NoReferrer);
    init.set_signal(Some(&controller.signal()));
    // `Accept: */*` is what the browser sends on its own.
    let response: Response = JsFuture::from(window.fetch_with_str_and_init(request.url(), &init))
        .await
        .and_then(|value| value.dyn_into())
        .map_err(network)?;
    if response.redirected() {
        return Err(FontProblem::Redirect);
    }
    let length = response.headers().get("content-length").ok().flatten();
    let mut collector = Collector::new(request.source(), request.payload());
    collector.header(&response.url(), response.status(), length.as_deref())?;

    let body = response.body().ok_or(FontProblem::Network)?;
    let reader = ReadableStreamDefaultReader::new(&body).map_err(network)?;
    loop {
        let part = JsFuture::from(reader.read()).await.map_err(network)?;
        let done = Reflect::get(&part, &"done".into()).map_err(network)?;
        if done.is_truthy() {
            return Ok(collector.finish());
        }
        let chunk: Uint8Array = Reflect::get(&part, &"value".into())
            .and_then(|value| value.dyn_into())
            .map_err(network)?;
        // Before the piece is copied.
        collector.admit(chunk.length() as usize)?;
        collector.chunk(&chunk.to_vec())?;
    }
}

/// The text of the error may hold the URL: it is not kept. A refused redirect
/// is here too, because the browser does not tell it apart.
fn network(_: JsValue) -> FontProblem {
    FontProblem::Network
}

/// The timers that abort a request; they stop when dropped.
struct Timers {
    window: Window,
    deadline: i32,
    poll: Option<i32>,
    /// The deadline has passed.
    expired: Rc<Cell<bool>>,
    /// Kept alive as long as the timers.
    _closures: [Closure<dyn FnMut()>; 2],
}

impl Timers {
    fn start(
        window: &Window,
        controller: &AbortController,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Self, JsValue> {
        let expired = Rc::new(Cell::new(false));
        let on_deadline = {
            let (expired, controller) = (Rc::clone(&expired), controller.clone());
            Closure::<dyn FnMut()>::new(move || {
                expired.set(true);
                controller.abort();
            })
        };
        let on_poll = {
            let (cancel, controller) = (Arc::clone(cancel), controller.clone());
            Closure::<dyn FnMut()>::new(move || {
                if cancel.load(Ordering::Acquire) {
                    controller.abort();
                }
            })
        };
        let deadline = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            on_deadline.as_ref().unchecked_ref(),
            (TIMEOUT_S * 1000.0) as i32,
        )?;
        let poll = window.set_interval_with_callback_and_timeout_and_arguments_0(
            on_poll.as_ref().unchecked_ref(),
            CANCEL_POLL_MS,
        );
        let mut timers = Self {
            window: window.clone(),
            deadline,
            poll: None,
            expired,
            _closures: [on_deadline, on_poll],
        };
        // On an error the drop stops the first timer.
        timers.poll = Some(poll?);
        Ok(timers)
    }
}

impl Drop for Timers {
    fn drop(&mut self) {
        self.window.clear_timeout_with_handle(self.deadline);
        if let Some(poll) = self.poll {
            self.window.clear_interval_with_handle(poll);
        }
    }
}
