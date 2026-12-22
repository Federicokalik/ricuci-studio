// SPDX-License-Identifier: AGPL-3.0-or-later

//! The HTTP client of the font libraries (ADR 0021, points 1 and 5).
//!
//! - Only `GET`, only the hosts of the library, checked before the request
//!   and again on the final URL after the redirects;
//! - a size cap checked while the data arrives, and at once when the server
//!   declares a larger file;
//! - one overall deadline ([`TIMEOUT_S`]), kept by the caller: `ehttp` limits
//!   only the time of the body on the desktop, and nothing in the browser;
//! - no cookies, no credentials, no data of the user: one generic
//!   `User-Agent` on the desktop, `Accept` everywhere.
//!
//! A [`FetchRequest`] can only be built for an allowed URL, so no [`Fetcher`]
//! ever sees another one.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ricuci_text::MAX_FONT_BYTES;
use ricuci_text::catalog::{SourceId, allowed_url};

use super::FontProblem;

/// Longest time of one request, in seconds.
pub const TIMEOUT_S: f64 = 30.0;

/// Largest list or description of a library, in bytes (16 MiB).
pub const MAX_LIST_BYTES: usize = 16 * 1024 * 1024;

/// Generic on purpose: no version, nothing about the user.
#[cfg(not(target_arch = "wasm32"))]
const USER_AGENT: &str = "RicuciStudio";

/// What a request downloads: it decides the size cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payload {
    /// A font file, at most [`MAX_FONT_BYTES`].
    Font,
    /// A list or the details of a font, at most [`MAX_LIST_BYTES`].
    List,
}

impl Payload {
    /// Largest number of bytes accepted.
    #[must_use]
    pub const fn cap(self) -> usize {
        match self {
            Self::Font => MAX_FONT_BYTES,
            Self::List => MAX_LIST_BYTES,
        }
    }
}

/// A `GET` to a host of a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequest {
    source: SourceId,
    url: String,
    payload: Payload,
}

impl FetchRequest {
    /// A request for `url`, which must be on a host of `source`.
    ///
    /// # Errors
    ///
    /// [`FontProblem::Host`] for any other URL.
    pub fn new(source: SourceId, url: &str, payload: Payload) -> Result<Self, FontProblem> {
        if !allowed_url(source, url) {
            return Err(FontProblem::Host);
        }
        Ok(Self {
            source,
            url: url.to_owned(),
            payload,
        })
    }

    /// The library.
    #[must_use]
    pub const fn source(&self) -> SourceId {
        self.source
    }

    /// The URL.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// What it downloads.
    #[must_use]
    pub const fn payload(&self) -> Payload {
        self.payload
    }
}

/// Called once with the whole body or with the reason of the failure.
pub type Reply = Box<dyn FnOnce(Result<Vec<u8>, FontProblem>) + Send>;

/// Performs the requests: [`HttpFetcher`] in the app, a fake in the tests.
pub trait Fetcher {
    /// Starts `request` and returns at once; `reply` may run on any thread.
    /// The transfer stops as soon as possible once `cancel` is set.
    fn fetch(&self, request: FetchRequest, cancel: Arc<AtomicBool>, reply: Reply);
}

/// Collects a body and enforces the rules on it, apart from the transport.
#[derive(Debug)]
pub struct Collector {
    source: SourceId,
    cap: usize,
    accepted: bool,
    bytes: Vec<u8>,
}

impl Collector {
    /// An empty collector for a payload of `source`.
    #[must_use]
    pub const fn new(source: SourceId, payload: Payload) -> Self {
        Self {
            source,
            cap: payload.cap(),
            accepted: false,
            bytes: Vec::new(),
        }
    }

    /// Checks the header of the response: final URL, status and declared
    /// length.
    ///
    /// # Errors
    ///
    /// [`FontProblem::Host`], [`FontProblem::Status`] or
    /// [`FontProblem::TooLarge`]; the transfer must stop.
    pub fn header(
        &mut self,
        final_url: &str,
        status: u16,
        content_length: Option<&str>,
    ) -> Result<(), FontProblem> {
        if !allowed_url(self.source, final_url) {
            return Err(FontProblem::Host);
        }
        if !(200..300).contains(&status) {
            return Err(FontProblem::Status(status));
        }
        // A length that is not a number says nothing: the cap below still
        // holds. A number too big for `u64` is certainly over the cap.
        if let Some(text) = content_length.map(str::trim)
            && !text.is_empty()
            && text.bytes().all(|b| b.is_ascii_digit())
            && text.parse::<u64>().map_or(true, |n| n > self.cap as u64)
        {
            return Err(FontProblem::TooLarge);
        }
        self.accepted = true;
        Ok(())
    }

    /// Adds a piece of the body.
    ///
    /// # Errors
    ///
    /// [`FontProblem::TooLarge`] when the body goes over the cap, before
    /// keeping the piece; [`FontProblem::Network`] for a body without an
    /// accepted header.
    pub fn chunk(&mut self, chunk: &[u8]) -> Result<(), FontProblem> {
        if !self.accepted {
            return Err(FontProblem::Network);
        }
        if chunk.len() > self.cap - self.bytes.len() {
            return Err(FontProblem::TooLarge);
        }
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }

    /// The whole body.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// The real client, on `ehttp`.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpFetcher;

impl Fetcher for HttpFetcher {
    fn fetch(&self, request: FetchRequest, cancel: Arc<AtomicBool>, reply: Reply) {
        let collector = Collector::new(request.source, request.payload);
        // Taken when the reply is sent, so that it is sent once.
        let state = Mutex::new(Some((collector, reply)));
        ehttp::streaming::fetch(ehttp_request(&request), move |part| {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            if cancel.load(Ordering::Acquire) {
                *state = None;
                return ControlFlow::Break(());
            }
            let Some((collector, _)) = state.as_mut() else {
                return ControlFlow::Break(());
            };
            let step = match part {
                // The text of the error may hold the URL: it is not kept.
                Err(_) => Err(FontProblem::Network),
                Ok(ehttp::streaming::Part::Response(response)) => collector
                    .header(
                        &response.url,
                        response.status,
                        response.headers.get("content-length"),
                    )
                    .map(|()| false),
                Ok(ehttp::streaming::Part::Chunk(chunk)) if chunk.is_empty() => Ok(true),
                Ok(ehttp::streaming::Part::Chunk(chunk)) => collector.chunk(&chunk).map(|()| false),
            };
            match step {
                Ok(false) => ControlFlow::Continue(()),
                Ok(true) => {
                    if let Some((collector, reply)) = state.take() {
                        reply(Ok(collector.finish()));
                    }
                    ControlFlow::Break(())
                }
                Err(problem) => {
                    if let Some((_, reply)) = state.take() {
                        reply(Err(problem));
                    }
                    ControlFlow::Break(())
                }
            }
        });
    }
}

/// `GET` with `Accept` only (and the generic `User-Agent` on the desktop: a
/// browser sends its own). In the browser `ehttp` omits the credentials.
fn ehttp_request(request: &FetchRequest) -> ehttp::Request {
    let out =
        ehttp::Request::get(&request.url).with_timeout(Some(Duration::from_secs_f64(TIMEOUT_S)));
    #[cfg(not(target_arch = "wasm32"))]
    let out = out.with_header("User-Agent", USER_AGENT);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT_URL: &str = "https://cdn.jsdelivr.net/fontsource/fonts/caveat@5.2.8/a.ttf";

    fn collector(payload: Payload) -> Collector {
        let mut c = Collector::new(SourceId::Fontsource, payload);
        c.header(FONT_URL, 200, None).unwrap();
        c
    }

    #[test]
    fn the_cap_holds_while_the_data_arrives() {
        for payload in [Payload::Font, Payload::List] {
            let mut c = collector(payload);
            c.chunk(&vec![1; payload.cap() - 1]).unwrap();
            c.chunk(&[1]).unwrap();
            assert_eq!(c.chunk(&[1]), Err(FontProblem::TooLarge));
            assert_eq!(c.finish().len(), payload.cap(), "nothing over the cap");
        }
    }

    #[test]
    fn a_declared_length_over_the_cap_stops_at_once() {
        let header = |length: &str| {
            Collector::new(SourceId::Fontsource, Payload::Font).header(FONT_URL, 200, Some(length))
        };
        assert_eq!(header(&MAX_FONT_BYTES.to_string()), Ok(()));
        for length in [
            (MAX_FONT_BYTES + 1).to_string(),
            "99999999999999999999999999".to_owned(),
        ] {
            assert_eq!(header(&length), Err(FontProblem::TooLarge), "{length}");
        }
        assert_eq!(header("abc"), Ok(()), "the cap on the body still holds");
    }

    #[test]
    fn requests_and_final_urls_stay_on_the_hosts_of_the_library() {
        for url in [
            "http://cdn.jsdelivr.net/a.ttf",
            "https://cdn.jsdelivr.net:8443/a.ttf",
            "https://user@cdn.jsdelivr.net/a.ttf",
            "https://cdn.jsdelivr.net@evil.example/a.ttf",
            "https://cdn.jsdelivr.net.evil.example/a.ttf",
            "https://evil.cdn.jsdelivr.net/a.ttf",
            "https://cdn.jsdelivr.net\\@evil.example/a.ttf",
            "https://raw.githubusercontent.com/a.ttf",
            "file:///etc/passwd",
            "",
        ] {
            assert_eq!(
                FetchRequest::new(SourceId::Fontsource, url, Payload::Font),
                Err(FontProblem::Host),
                "{url}"
            );
            assert_eq!(
                Collector::new(SourceId::Fontsource, Payload::Font).header(url, 200, None),
                Err(FontProblem::Host),
                "redirect to {url}"
            );
        }
        assert!(FetchRequest::new(SourceId::Fontsource, FONT_URL, Payload::Font).is_ok());
    }

    #[test]
    fn other_statuses_and_bodies_without_a_header_are_errors() {
        for status in [199, 300, 304, 404, 500] {
            assert_eq!(
                Collector::new(SourceId::Fontsource, Payload::Font).header(FONT_URL, status, None),
                Err(FontProblem::Status(status))
            );
        }
        assert_eq!(
            Collector::new(SourceId::Fontsource, Payload::Font).chunk(&[1]),
            Err(FontProblem::Network)
        );
    }

    #[test]
    fn the_request_has_no_data_of_the_user() {
        let request = FetchRequest::new(SourceId::Fontsource, FONT_URL, Payload::Font).unwrap();
        let out = ehttp_request(&request);
        assert_eq!(out.method, ehttp::Method::GET);
        assert_eq!(out.url, FONT_URL);
        assert!(out.body.is_empty());
        assert_eq!(out.timeout, Some(Duration::from_secs(30)));
        assert_eq!(
            out.headers.headers,
            [
                ("Accept".to_owned(), "*/*".to_owned()),
                ("User-Agent".to_owned(), "RicuciStudio".to_owned()),
            ]
        );
    }
}
