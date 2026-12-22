// SPDX-License-Identifier: AGPL-3.0-or-later

//! The desktop client: `ureq` with `rustls`, one thread per request.

use std::io::Read as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ureq::config::Config;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, ResponseExt as _};

use super::{Collector, FetchRequest, Fetcher, Reply, TIMEOUT_S};
use crate::fonts_online::FontProblem;

/// Generic on purpose: no version, nothing about the user.
const USER_AGENT: &str = "RicuciStudio";

/// Bytes read at a time: the cap and the cancel are checked after each piece.
const CHUNK_BYTES: usize = 64 * 1024;

/// The real client. Its rules are in `config`, for every request.
#[derive(Debug, Clone)]
pub struct HttpFetcher {
    agent: Agent,
}

impl Default for HttpFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpFetcher {
    /// The client; it opens no connection until the first request.
    #[must_use]
    pub fn new() -> Self {
        Self {
            agent: Agent::new_with_config(config()),
        }
    }
}

/// No redirects, HTTPS only, one deadline from the name lookup to the last
/// byte of the body, TLS with `ring` and the root certificates of Mozilla.
/// `ureq` is built without cookies. No compressed body is asked for, whatever
/// features another crate turns on; the cap counts the bytes that come out.
fn config() -> Config {
    // Deprecated only for its lack of post-quantum key exchange. ADR 0021
    // (point 8) chose it over `aws-lc-rs`, which needs CMake and an assembler
    // on Windows; what travels here is public font files.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    Agent::config_builder()
        .max_redirects(0)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs_f64(TIMEOUT_S)))
        .tls_config(tls)
        .user_agent(USER_AGENT)
        .accept("*/*")
        .accept_encoding("")
        .build()
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, request: FetchRequest, cancel: Arc<AtomicBool>, reply: Reply) {
        let agent = self.agent.clone();
        // Shared, to answer also when the thread does not start.
        let reply = Arc::new(Mutex::new(Some(reply)));
        let in_thread = Arc::clone(&reply);
        let started = std::thread::Builder::new()
            .name("fonts".to_owned())
            .spawn(move || {
                if let Some(result) = download(&agent, &request, &cancel) {
                    answer(&in_thread, result);
                }
            });
        if started.is_err() {
            answer(&reply, Err(FontProblem::Network));
        }
    }
}

fn answer(reply: &Mutex<Option<Reply>>, result: Result<Vec<u8>, FontProblem>) {
    let reply = reply.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(reply) = reply {
        reply(result);
    }
}

/// The whole body; `None` once `cancel` is set, when nobody waits any more.
fn download(
    agent: &Agent,
    request: &FetchRequest,
    cancel: &AtomicBool,
) -> Option<Result<Vec<u8>, FontProblem>> {
    let cancelled = || cancel.load(Ordering::Acquire);
    if cancelled() {
        return None;
    }
    let mut response = match agent.get(request.url()).call() {
        Ok(response) => response,
        Err(error) => return Some(Err(problem(&error))),
    };
    let mut collector = Collector::new(request.source(), request.payload());
    let length = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok());
    let final_url = response.get_uri().to_string();
    if let Err(problem) = collector.header(&final_url, response.status().as_u16(), length) {
        return Some(Err(problem));
    }
    let mut body = response.body_mut().as_reader();
    let mut chunk = vec![0; CHUNK_BYTES];
    loop {
        if cancelled() {
            return None;
        }
        match body.read(&mut chunk) {
            Ok(0) => return Some(Ok(collector.finish())),
            Ok(n) => {
                if let Err(problem) = collector.chunk(&chunk[..n]) {
                    return Some(Err(problem));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Some(Err(problem(&ureq::Error::from(error)))),
        }
    }
}

/// The text of the error may hold the URL: it is not kept.
fn problem(error: &ureq::Error) -> FontProblem {
    match error {
        ureq::Error::Timeout(_) => FontProblem::Timeout,
        ureq::Error::TooManyRedirects | ureq::Error::RedirectFailed => FontProblem::Redirect,
        ureq::Error::RequireHttpsOnly(_) => FontProblem::Host,
        _ => FontProblem::Network,
    }
}

/// The real client over a transport in memory: no socket, no name lookup.
#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use ricuci_text::catalog::SourceId;
    use ureq::http::Uri;
    use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
    use ureq::unversioned::transport::{
        Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, Transport,
    };

    use super::*;
    use crate::fonts_online::http::Payload;

    const URL: &str = "https://cdn.jsdelivr.net/fontsource/fonts/caveat@5.2.8/latin-400-normal.ttf";

    /// What the fake server saw.
    #[derive(Debug, Default)]
    struct Seen {
        hosts: Vec<String>,
        sent: Vec<u8>,
        /// Shortest time left given to the transport for a read.
        read_limit: Option<Duration>,
    }

    /// What the fake server does after `head`.
    #[derive(Debug, Clone, Copy)]
    enum Then {
        Close,
        /// Zeros without an end.
        Zeros,
        /// The time is over.
        Stall,
    }

    #[derive(Debug, Clone)]
    struct Server {
        seen: Arc<Mutex<Seen>>,
        head: Vec<u8>,
        then: Then,
    }

    #[derive(Debug)]
    struct Wire {
        server: Server,
        at: usize,
        buffers: LazyBuffers,
    }

    impl Resolver for Server {
        fn resolve(
            &self,
            _: &Uri,
            _: &Config,
            _: NextTimeout,
        ) -> Result<ResolvedSocketAddrs, ureq::Error> {
            let mut out = self.empty();
            out.push(([127, 0, 0, 1], 1).into());
            Ok(out)
        }
    }

    impl Connector for Server {
        type Out = Wire;

        fn connect(
            &self,
            details: &ConnectionDetails<'_>,
            _: Option<()>,
        ) -> Result<Option<Wire>, ureq::Error> {
            let host = details.uri.host().unwrap().to_owned();
            self.seen.lock().unwrap().hosts.push(host);
            Ok(Some(Wire {
                server: self.clone(),
                at: 0,
                buffers: LazyBuffers::new(64 * 1024, 64 * 1024),
            }))
        }
    }

    impl Transport for Wire {
        fn buffers(&mut self) -> &mut dyn Buffers {
            &mut self.buffers
        }

        fn transmit_output(&mut self, amount: usize, _: NextTimeout) -> Result<(), ureq::Error> {
            let output = &self.buffers.output()[..amount];
            self.server.seen.lock().unwrap().sent.extend(output);
            Ok(())
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
            let left: Duration = *timeout.after;
            let mut seen = self.server.seen.lock().unwrap();
            seen.read_limit = Some(seen.read_limit.map_or(left, |l| l.min(left)));
            drop(seen);
            let head = &self.server.head[self.at..];
            let space = self.buffers.input_append_buf();
            let n = if head.is_empty() {
                match self.server.then {
                    Then::Close => 0,
                    Then::Zeros => {
                        space.fill(0);
                        space.len()
                    }
                    Then::Stall => return Err(ureq::Error::Timeout(timeout.reason)),
                }
            } else {
                let n = head.len().min(space.len());
                space[..n].copy_from_slice(&head[..n]);
                self.at += n;
                n
            };
            self.buffers.input_appended(n);
            Ok(n > 0)
        }

        fn is_open(&mut self) -> bool {
            true
        }

        fn is_tls(&self) -> bool {
            true
        }
    }

    fn run(head: &str, then: Then, payload: Payload) -> (Result<Vec<u8>, FontProblem>, Seen) {
        let server = Server {
            seen: Arc::default(),
            head: head.as_bytes().to_vec(),
            then,
        };
        let seen = Arc::clone(&server.seen);
        let fetcher = HttpFetcher {
            agent: Agent::with_parts(config(), server.clone(), server),
        };
        let request = FetchRequest::new(SourceId::Fontsource, URL, payload).unwrap();
        let (tx, rx) = mpsc::channel();
        fetcher.fetch(
            request,
            Arc::default(),
            Box::new(move |result| tx.send(result).unwrap()),
        );
        let result = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        let seen = std::mem::take(&mut *seen.lock().unwrap());
        (result, seen)
    }

    #[test]
    fn a_redirect_is_an_error_and_its_target_is_never_contacted() {
        for status in [301, 302, 303, 307, 308] {
            for target in [
                "https://evil.example/x.ttf",
                "http://cdn.jsdelivr.net/x.ttf",
                "https://cdn.jsdelivr.net/npm/evil@1.0.0/x.ttf",
            ] {
                let head = format!(
                    "HTTP/1.1 {status} Moved\r\nLocation: {target}\r\nContent-Length: 2\r\n\r\nok"
                );
                let (result, seen) = run(&head, Then::Close, Payload::Font);
                assert_eq!(result, Err(FontProblem::Redirect), "{status} {target}");
                assert_eq!(seen.hosts, ["cdn.jsdelivr.net"], "{status} {target}");
                let sent = String::from_utf8(seen.sent).unwrap();
                assert_eq!(sent.matches("GET ").count(), 1);
            }
        }
    }

    #[test]
    fn the_request_has_no_data_of_the_user() {
        let head = "HTTP/1.1 200 OK\r\nSet-Cookie: a=b\r\nContent-Length: 4\r\n\r\nfont";
        let (result, seen) = run(head, Then::Close, Payload::Font);
        assert_eq!(result.unwrap(), b"font");
        let sent = String::from_utf8(seen.sent).unwrap().to_lowercase();
        let mut lines: Vec<_> = sent.trim_end().split("\r\n").collect();
        lines.sort_unstable();
        assert_eq!(
            lines,
            [
                "accept: */*",
                "get /fontsource/fonts/caveat@5.2.8/latin-400-normal.ttf http/1.1",
                "host: cdn.jsdelivr.net",
                "user-agent: ricucistudio",
            ]
        );
    }

    #[test]
    fn a_body_without_an_end_stops_at_the_cap() {
        let head = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
        let (result, _) = run(head, Then::Zeros, Payload::Font);
        assert_eq!(result, Err(FontProblem::TooLarge));
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            Payload::Font.cap() + 1
        );
        let (result, _) = run(&head, Then::Stall, Payload::Font);
        assert_eq!(result, Err(FontProblem::TooLarge), "before the body");
    }

    #[test]
    fn the_deadline_covers_the_headers_and_the_body() {
        for head in ["", "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nfo"] {
            let (result, seen) = run(head, Then::Stall, Payload::Font);
            assert_eq!(result, Err(FontProblem::Timeout), "{head:?}");
            assert!(seen.read_limit.unwrap() <= Duration::from_secs(30));
        }
        let config = config();
        assert_eq!(config.timeouts().global, Some(Duration::from_secs(30)));
        assert_eq!(config.max_redirects(), 0);
        assert!(config.https_only());
    }

    #[test]
    fn a_broken_transfer_and_an_error_status_are_told_apart() {
        let cut = "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nfo";
        assert_eq!(
            run(cut, Then::Close, Payload::Font).0,
            Err(FontProblem::Network)
        );
        let missing = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(
            run(missing, Then::Close, Payload::Font).0,
            Err(FontProblem::Status(404))
        );
    }

    #[test]
    fn a_cancelled_request_is_not_sent_and_has_no_answer() {
        let agent = Agent::new_with_config(config());
        let request = FetchRequest::new(SourceId::Fontsource, URL, Payload::Font).unwrap();
        assert!(download(&agent, &request, &AtomicBool::new(true)).is_none());
    }
}
