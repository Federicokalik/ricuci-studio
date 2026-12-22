// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fonts from the open font libraries and from the user's computer
//! (ADR 0021): consent per library, download only on a click, checks
//! before reading, cache by digest (desktop folder, IndexedDB on the web).
//! The only network code of the app.
//!
//! # For the pages
//!
//! The app owns one [`FontsOnline`]: it calls [`FontsOnline::poll`] at the
//! start of every frame, [`FontsOnline::load_cached`] after opening a
//! document and [`FontsOnline::show`] at the end of the frame. A page:
//!
//! - opens the window «Altri caratteri» with [`FontsOnline::open_dialog`] and
//!   asks [`FontsOnline::take_chosen`] at every frame for the font the user
//!   chose there (it is already in the library of the editor);
//! - for a text whose font is missing, reads [`FontsOnline::state`] and
//!   offers «Scarica di nuovo» with [`FontsOnline::redownload`].
//!
//! # Where the rules are
//!
//! - Every request goes through `FontsOnline::request`: first the consent,
//!   then the host ([`http::FetchRequest::new`]).
//! - The address of every font file goes through `FontsOnline::request_font`:
//!   only the ones [`catalog::library_file`] accepts, never one that a
//!   document chose.
//! - Redirects, caps and status: [`http::Collector`].
//! - Digests: `FontsOnline::finish` and [`cache`], before
//!   [`Font::from_bytes`].

pub mod cache;
pub mod consent;
pub mod http;

#[cfg(target_arch = "wasm32")]
mod browser;
mod dialog;
mod local;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eframe::egui;
use ricuci_doc::{FontRef, ObjectBody};
use ricuci_text::catalog::{self, CatalogEntry, FileRef, SourceId};
use ricuci_text::{Font, FontDigest, TextError};

use crate::editor::Editor;
use crate::i18n::{tr, tr_args};
use cache::{CachedFont, FontCache, Lookup, digest_of};
use consent::Consent;
use dialog::{DialogState, Tab};
use http::{FetchRequest, Fetcher, HttpFetcher, Payload, TIMEOUT_S};
use local::PickedFile;

/// Why a font or a list did not arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontProblem {
    /// The user has not accepted the terms and the privacy of the library.
    NoConsent,
    /// The URL is not one of the library.
    Host,
    /// The server sent to another address: never followed.
    Redirect,
    /// No connection, or the transfer broke.
    Network,
    /// The server answered with this HTTP status.
    Status(u16),
    /// Longer than [`http::TIMEOUT_S`].
    Timeout,
    /// Over the size cap.
    TooLarge,
    /// The digest is not the expected one.
    Integrity,
    /// The list or the details of the library do not read.
    BadList,
    /// The file is not a font Ricuci reads.
    NotAFont,
    /// The font has no outlines.
    NoOutlines,
    /// The file of the computer or of the cache does not read.
    Unreadable,
}

impl FontProblem {
    /// The reason, as a sentence for the user.
    #[must_use]
    pub fn text(self) -> String {
        match self {
            Self::NoConsent => tr("fonts.error_consent").to_owned(),
            Self::Host => tr("fonts.error_host").to_owned(),
            Self::Redirect => tr("fonts.error_redirect").to_owned(),
            Self::Network => tr("fonts.error_network").to_owned(),
            Self::Status(code) => tr_args("fonts.error_status", &[("code", &code.to_string())]),
            Self::Timeout => tr("fonts.error_timeout").to_owned(),
            Self::TooLarge => tr("fonts.error_too_large").to_owned(),
            Self::Integrity => tr("fonts.error_integrity").to_owned(),
            Self::BadList => tr("fonts.error_list").to_owned(),
            Self::NotAFont => tr("fonts.error_not_a_font").to_owned(),
            Self::NoOutlines => tr("fonts.error_no_outlines").to_owned(),
            Self::Unreadable => tr("fonts.error_unreadable").to_owned(),
        }
    }

    /// The problem of a file that should be a font.
    fn of_font(error: &TextError) -> Self {
        match error {
            TextError::TooLarge => Self::TooLarge,
            TextError::NoOutlines => Self::NoOutlines,
            TextError::Integrity => Self::Integrity,
            _ => Self::NotAFont,
        }
    }
}

/// A font chosen in the window, with the reference for the text.
#[derive(Debug, Clone)]
pub struct ChosenFont {
    /// The font, checked.
    pub font: Font,
    /// How the text refers to it.
    pub reference: FontRef,
}

/// Whether a font can be used now ([`FontsOnline::state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontState {
    /// Built in, or read in this session.
    Ready,
    /// The browser is reading its cache, or the download is running.
    Busy,
    /// The last [`FontsOnline::redownload`] failed.
    Failed(FontProblem),
    /// Not here. A library font can be downloaded again; a local one must be
    /// picked again from the computer.
    Missing,
}

/// Asks the interface for a frame from any thread. It holds the context of
/// the last [`FontsOnline::poll`]; before the first one it does nothing,
/// because a first frame is coming anyway.
#[derive(Debug, Clone, Default)]
pub struct Waker(Arc<Mutex<Option<egui::Context>>>);

impl Waker {
    fn set(&self, ctx: &egui::Context) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(ctx.clone());
    }

    /// Asks for a frame.
    pub fn wake(&self) {
        let ctx = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
}

/// Answers of the background work.
#[derive(Debug)]
enum Event {
    /// A request ended.
    Fetched {
        job: u64,
        result: Result<Vec<u8>, FontProblem>,
    },
    /// The file dialog closed; `None` without a choice.
    Picked(Option<Result<PickedFile, FontProblem>>),
}

/// What a request is for.
#[derive(Debug, Clone)]
enum Task {
    /// The list of Fontsource.
    List,
    /// The details of a Fontsource font, to know its file.
    Details(CatalogEntry),
    /// The file of a font of a list.
    File { entry: CatalogEntry, file: FileRef },
    /// The file of a font a document refers to.
    Again { font: CachedFont, file: FileRef },
}

/// A running request.
#[derive(Debug)]
struct Job {
    id: u64,
    source: SourceId,
    task: Task,
    cancel: Arc<AtomicBool>,
    /// Interface time of the first frame that saw it.
    started: Option<f64>,
}

/// A list that comes from the network.
#[derive(Debug, Default)]
enum ListState {
    #[default]
    NotLoaded,
    Loading,
    Ready(Vec<CatalogEntry>),
    Failed(FontProblem),
}

/// Result of the last file picked from the computer.
#[derive(Debug, Default)]
enum LocalState {
    #[default]
    Idle,
    Picking,
    Added(CachedFont),
    Failed(FontProblem),
}

/// The fonts of the libraries and of the user's computer.
pub struct FontsOnline {
    fetcher: Box<dyn Fetcher>,
    consent: Consent,
    cache: FontCache,
    waker: Waker,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    jobs: Vec<Job>,
    next_job: u64,
    google: Option<Result<Vec<CatalogEntry>, FontProblem>>,
    fontsource: ListState,
    /// Failed downloads of the lists, by library and key.
    failures: BTreeMap<(SourceId, String), FontProblem>,
    /// Failed downloads of fonts of a document, and cached files that did
    /// not read, by digest.
    broken: BTreeMap<FontDigest, FontProblem>,
    /// A font to download again once its library is accepted.
    after_consent: Option<FontRef>,
    local: LocalState,
    /// The last choice of consent could not be saved.
    consent_not_saved: bool,
    dialog: DialogState,
    /// Chosen in the window, while the browser reads it.
    choosing: Option<FontRef>,
    chosen: Option<FontRef>,
    /// Fonts of the cache already asked for by [`Self::load_user_fonts`]:
    /// each is read once per session, found or not.
    asked: BTreeSet<FontDigest>,
    #[cfg(not(target_arch = "wasm32"))]
    parent: Option<Arc<crate::files::ParentHook>>,
}

impl std::fmt::Debug for FontsOnline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontsOnline")
            .field("jobs", &self.jobs)
            .field("dialog", &self.dialog)
            .finish_non_exhaustive()
    }
}

impl Default for FontsOnline {
    fn default() -> Self {
        Self::new()
    }
}

impl FontsOnline {
    /// The real client, consent and cache. It reads and downloads nothing
    /// until it is used.
    #[must_use]
    pub fn new() -> Self {
        let waker = Waker::default();
        #[cfg(not(target_arch = "wasm32"))]
        let cache = FontCache::platform();
        #[cfg(target_arch = "wasm32")]
        let cache = FontCache::platform(waker.clone());
        Self::assemble(
            Box::new(HttpFetcher::new()),
            Consent::platform(),
            cache,
            waker,
        )
    }

    /// With other parts: the tests use a fake client and a temporary folder.
    #[must_use]
    pub fn with_parts(fetcher: Box<dyn Fetcher>, consent: Consent, cache: FontCache) -> Self {
        Self::assemble(fetcher, consent, cache, Waker::default())
    }

    fn assemble(
        fetcher: Box<dyn Fetcher>,
        consent: Consent,
        cache: FontCache,
        waker: Waker,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            fetcher,
            consent,
            cache,
            waker,
            tx,
            rx,
            jobs: Vec::new(),
            next_job: 0,
            google: None,
            fontsource: ListState::NotLoaded,
            failures: BTreeMap::new(),
            broken: BTreeMap::new(),
            after_consent: None,
            local: LocalState::Idle,
            consent_not_saved: false,
            dialog: DialogState::default(),
            choosing: None,
            chosen: None,
            asked: BTreeSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            parent: None,
        }
    }

    /// Sets the parent window of the file dialog, as
    /// [`crate::files::Files::set_parent`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_parent(&mut self, parent: Arc<crate::files::ParentHook>) {
        self.parent = Some(parent);
    }

    /// Opens the window «Altri caratteri» and forgets the previous choice.
    pub fn open_dialog(&mut self) {
        self.chosen = None;
        self.choosing = None;
        self.after_consent = None;
        self.dialog.open();
    }

    /// Whether the window is open: the shortcuts of the page must wait.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.dialog.is_open()
    }

    /// The font chosen in the window since [`Self::open_dialog`], once.
    pub fn take_chosen(&mut self) -> Option<FontRef> {
        self.chosen.take()
    }

    /// The fonts of the user (downloaded or from the computer) that the
    /// cache index lists, for the font list of the Lettering page.
    pub fn user_fonts(&mut self) -> Vec<CachedFont> {
        self.cache.list().to_vec()
    }

    /// Whether the user accepted `source`.
    pub fn has_consent(&mut self, source: SourceId) -> bool {
        self.consent.is_given(source)
    }

    /// Records «Accetto» for `source`.
    pub fn accept(&mut self, source: SourceId) {
        self.consent_not_saved = !self.consent.give(source);
    }

    /// Takes the consent back and stops the running requests of `source`.
    /// The fonts already downloaded stay.
    pub fn revoke(&mut self, source: SourceId) {
        self.consent_not_saved = !self.consent.revoke(source);
        self.jobs.retain(|job| {
            if job.source == source {
                job.cancel.store(true, Ordering::Release);
            }
            job.source != source
        });
        self.failures.retain(|(s, _), _| *s != source);
        if source == SourceId::Fontsource {
            self.fontsource = ListState::NotLoaded;
        }
    }

    /// Whether `font` can be used, is on its way or is missing.
    #[must_use]
    pub fn state(&self, font: &FontRef) -> FontState {
        let Some(digest) = digest_of(font) else {
            return FontState::Ready;
        };
        if self.cache.get(&digest).is_some() {
            return FontState::Ready;
        }
        let downloading = self.jobs.iter().any(
            |job| matches!(&job.task, Task::Again { font, .. } if font.digest() == Some(digest)),
        );
        if downloading || self.cache.is_pending(&digest) {
            return FontState::Busy;
        }
        self.broken
            .get(&digest)
            .map_or(FontState::Missing, |problem| FontState::Failed(*problem))
    }

    /// Registers in `editor` every font of the cache («I miei caratteri»):
    /// the Lettering page lists them with their heights and uses them.
    /// Each is read once per session; in the browser it arrives with
    /// [`Self::poll`]. No network.
    pub fn load_user_fonts(&mut self, editor: &mut Editor) {
        let wanted: Vec<FontDigest> = self
            .cache
            .list()
            .iter()
            .filter_map(CachedFont::digest)
            .filter(|digest| !editor.fonts().contains(digest) && !self.asked.contains(digest))
            .collect();
        for digest in wanted {
            self.asked.insert(digest);
            if let Lookup::Found(font) = self.cache.load(digest) {
                editor.add_font(font);
            }
        }
    }

    /// Registers in `editor` the library and local fonts of its texts that
    /// are in the cache. The others stay missing. No network.
    pub fn load_cached(&mut self, editor: &mut Editor) {
        let wanted: Vec<FontDigest> = editor
            .document()
            .objects
            .iter()
            .filter_map(|object| match &object.body {
                ObjectBody::Text(text) => digest_of(&text.spec.font),
                _ => None,
            })
            .filter(|digest| !editor.fonts().contains(digest))
            .collect();
        for digest in wanted {
            // A pending font is added by `poll`.
            if let Lookup::Found(font) = self.cache.load(digest) {
                editor.add_font(font);
            }
        }
    }

    /// Downloads again a library font of a document, from the address of the
    /// library for its key ([`catalog::library_file`]): a URL of the document
    /// that is not that one is refused. Only a file with the same SHA-256 is
    /// accepted. Without
    /// consent it opens the window on the terms of the library and starts
    /// after «Accetto». Follow it with [`Self::state`]. Built-in and local
    /// fonts cannot be downloaded: nothing happens.
    pub fn redownload(&mut self, font: &FontRef) {
        let FontRef::Library {
            source,
            key,
            family,
            url,
            digest,
        } = font
        else {
            return;
        };
        if self.state(font) == FontState::Busy || self.cache.get(digest).is_some() {
            return;
        }
        if !self.has_consent(*source) {
            self.after_consent = Some(font.clone());
            self.dialog.open();
            self.dialog.tab = Tab::of(*source);
            return;
        }
        self.broken.remove(digest);
        let listed = self.catalog_entry(*source, key);
        let started = self.request_font(*source, key, url, |file| Task::Again {
            font: CachedFont {
                reference: FontRef::Library {
                    source: *source,
                    key: key.clone(),
                    family: cache::clip_family(family),
                    url: file.url.clone(),
                    digest: *digest,
                },
                category: listed.as_ref().map(|e| e.category),
                license: listed.as_ref().map(|e| e.license),
            },
            file,
        });
        if let Err(problem) = started {
            self.broken.insert(*digest, problem);
        }
    }

    /// Downloads a font of a list; the result shows in the window and
    /// [`Self::poll`] adds the font to the editor.
    pub fn download(&mut self, entry: &CatalogEntry) {
        if self.is_downloading(entry) {
            return;
        }
        let id = (entry.source, entry.key.clone());
        self.failures.remove(&id);
        let started = match entry.source {
            SourceId::GoogleFonts => catalog::google_fonts_file(entry)
                .map_err(|_| FontProblem::BadList)
                .and_then(|file| self.request_file(entry.clone(), &file.url)),
            SourceId::Fontsource => catalog::fontsource_details_url(&entry.key)
                .ok_or(FontProblem::BadList)
                .and_then(|url| {
                    let task = Task::Details(entry.clone());
                    self.request(entry.source, &url, Payload::List, task)
                }),
        };
        if let Err(problem) = started {
            self.failures.insert(id, problem);
        }
    }

    /// Takes the finished work: call it at the start of every frame. The
    /// fonts read in this session are added to `editor` when it does not have
    /// them, also after it changed document.
    pub fn poll(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        self.waker.set(ctx);
        let events: Vec<Event> = self.rx.try_iter().collect();
        for event in events {
            match event {
                Event::Fetched { job, result } => {
                    // A job that timed out or was revoked is no longer here.
                    if let Some(at) = self.jobs.iter().position(|j| j.id == job) {
                        let job = self.jobs.swap_remove(at);
                        self.finish(job.task, result);
                    }
                }
                Event::Picked(picked) => self.picked(picked),
            }
        }
        self.cache.poll();
        self.expire(ctx);
        for font in self.cache.loaded() {
            if !editor.fonts().contains(&font.digest()) {
                editor.add_font(font.clone());
            }
        }
    }

    /// Stops the requests over the deadline.
    fn expire(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let mut late = Vec::new();
        let mut next = f64::INFINITY;
        self.jobs.retain(|job| {
            let left = job.started.map_or(TIMEOUT_S, |t| t + TIMEOUT_S - now);
            if left > 0.0 {
                next = next.min(left);
                return true;
            }
            job.cancel.store(true, Ordering::Release);
            late.push(job.task.clone());
            false
        });
        for job in &mut self.jobs {
            job.started.get_or_insert(now);
        }
        for task in late {
            self.finish(task, Err(FontProblem::Timeout));
        }
        if next.is_finite() {
            ctx.request_repaint_after(Duration::from_secs_f64(next));
        }
    }

    /// The only place a request starts from: consent first, then the host.
    fn request(
        &mut self,
        source: SourceId,
        url: &str,
        payload: Payload,
        task: Task,
    ) -> Result<(), FontProblem> {
        if !self.consent.is_given(source) {
            return Err(FontProblem::NoConsent);
        }
        let request = FetchRequest::new(source, url, payload)?;
        let id = self.next_job;
        self.next_job += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.jobs.push(Job {
            id,
            source,
            task,
            cancel: Arc::clone(&cancel),
            started: None,
        });
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        let reply = Box::new(move |result| {
            let _ = tx.send(Event::Fetched { job: id, result });
            waker.wake();
        });
        self.fetcher.fetch(request, cancel, reply);
        // The deadline starts at the next frame.
        self.waker.wake();
        Ok(())
    }

    /// The only place the download of a font file starts from: the file is the
    /// one of the library for `key`, whatever `url` says.
    fn request_font(
        &mut self,
        source: SourceId,
        key: &str,
        url: &str,
        task: impl FnOnce(FileRef) -> Task,
    ) -> Result<(), FontProblem> {
        let file = catalog::library_file(source, key, url).map_err(|_| FontProblem::Host)?;
        let url = file.url.clone();
        self.request(source, &url, Payload::Font, task(file))
    }

    fn request_file(&mut self, entry: CatalogEntry, url: &str) -> Result<(), FontProblem> {
        let key = entry.key.clone();
        self.request_font(entry.source, &key, url, |file| Task::File { entry, file })
    }

    /// Starts the download of the Fontsource list, once.
    fn load_fontsource(&mut self) {
        let Some(url) = catalog::list_url(SourceId::Fontsource) else {
            return;
        };
        self.fontsource = match self.request(SourceId::Fontsource, url, Payload::List, Task::List) {
            Ok(()) => ListState::Loading,
            Err(problem) => ListState::Failed(problem),
        };
    }

    /// Checks what a request brought and goes on to the next step.
    fn finish(&mut self, task: Task, result: Result<Vec<u8>, FontProblem>) {
        match task {
            Task::List => {
                self.dialog.lists_changed();
                self.fontsource = match result.and_then(|bytes| {
                    catalog::fontsource_list(&bytes).map_err(|_| FontProblem::BadList)
                }) {
                    Ok(entries) => ListState::Ready(entries),
                    Err(problem) => ListState::Failed(problem),
                };
            }
            Task::Details(entry) => {
                let id = (entry.source, entry.key.clone());
                let next = result
                    .and_then(|bytes| {
                        catalog::fontsource_files(&bytes)
                            .ok()
                            .and_then(|files| files.into_iter().next())
                            .ok_or(FontProblem::BadList)
                    })
                    .and_then(|file| self.request_file(entry, &file.url));
                if let Err(problem) = next {
                    self.failures.insert(id, problem);
                }
            }
            Task::File { entry, file } => {
                let checked = result.and_then(|bytes| {
                    catalog::verify(&file, &bytes)
                        .and_then(|()| Font::from_bytes(Arc::from(bytes)))
                        .map_err(|e| FontProblem::of_font(&e))
                });
                match checked {
                    Ok(font) => {
                        let cached = CachedFont {
                            reference: FontRef::Library {
                                source: entry.source,
                                key: entry.key,
                                family: entry.family,
                                url: file.url,
                                digest: font.digest(),
                            },
                            category: Some(entry.category),
                            license: Some(entry.license),
                        };
                        self.keep(cached, font);
                    }
                    Err(problem) => {
                        self.failures.insert((entry.source, entry.key), problem);
                    }
                }
            }
            Task::Again { font: cached, file } => {
                let Some(digest) = cached.digest() else {
                    return;
                };
                let checked = result.and_then(|bytes| {
                    catalog::verify(&file, &bytes).map_err(|e| FontProblem::of_font(&e))?;
                    cache::read_checked(digest, bytes, Font::from_bytes)
                });
                match checked {
                    Ok(font) => self.keep(cached, font),
                    Err(problem) => {
                        self.broken.insert(digest, problem);
                    }
                }
            }
        }
    }

    fn keep(&mut self, cached: CachedFont, font: Font) {
        self.broken.remove(&font.digest());
        self.cache.store(cached, font);
        self.dialog.lists_changed();
    }

    /// Opens the file dialog, unless it is already open.
    fn pick_local(&mut self) {
        if matches!(self.local, LocalState::Picking) {
            return;
        }
        self.local = LocalState::Picking;
        #[cfg(not(target_arch = "wasm32"))]
        local::pick(self.tx.clone(), self.waker.clone(), self.parent.clone());
        #[cfg(target_arch = "wasm32")]
        local::pick(self.tx.clone(), self.waker.clone());
    }

    fn picked(&mut self, picked: Option<Result<PickedFile, FontProblem>>) {
        self.local = match picked {
            None => LocalState::Idle,
            Some(Err(problem)) => LocalState::Failed(problem),
            Some(Ok(file)) => match self.add_local(&file.stem, file.bytes) {
                Ok(cached) => LocalState::Added(cached),
                Err(problem) => LocalState::Failed(problem),
            },
        };
    }

    /// Adds a font of the user's computer; `stem` names it when the font has
    /// no family of its own. [`Self::poll`] adds it to the editor.
    ///
    /// # Errors
    ///
    /// The [`FontProblem`] of a file that is not a usable font.
    pub fn add_local(&mut self, stem: &str, bytes: Vec<u8>) -> Result<CachedFont, FontProblem> {
        let font = Font::from_bytes(Arc::from(bytes)).map_err(|e| FontProblem::of_font(&e))?;
        let family = match font.info().family.trim() {
            "" => stem,
            family => family,
        };
        let digest = font.digest();
        let cached = CachedFont {
            reference: FontRef::Local {
                family: cache::clip_family(family),
                digest,
            },
            category: None,
            license: None,
        };
        // The file may already be here from a library, with its licence and
        // the address to download it again: that description stays.
        if let Some(known) = self.cache.entry(&digest).cloned()
            && matches!(known.reference, FontRef::Library { .. })
        {
            self.keep(known, font);
        } else {
            self.keep(cached.clone(), font);
        }
        Ok(cached)
    }

    fn is_downloading(&self, entry: &CatalogEntry) -> bool {
        self.jobs.iter().any(|job| match &job.task {
            Task::Details(e) | Task::File { entry: e, .. } => {
                e.source == entry.source && e.key == entry.key
            }
            Task::List | Task::Again { .. } => false,
        })
    }

    /// The downloaded font of a list entry, when it is in the cache.
    fn downloaded(&mut self, entry: &CatalogEntry) -> Option<CachedFont> {
        self.cache
            .list()
            .iter()
            .find(|cached| {
                matches!(&cached.reference, FontRef::Library { source, key, .. }
                    if *source == entry.source && *key == entry.key)
            })
            .cloned()
    }

    fn google_list(&mut self) -> Result<&[CatalogEntry], FontProblem> {
        match self
            .google
            .get_or_insert_with(|| catalog::google_fonts().map_err(|_| FontProblem::BadList))
        {
            Ok(entries) => Ok(entries),
            Err(problem) => Err(*problem),
        }
    }

    /// The entry of a library font, when its list is at hand.
    fn catalog_entry(&mut self, source: SourceId, key: &str) -> Option<CatalogEntry> {
        let entries = match source {
            SourceId::GoogleFonts => self.google_list().ok()?,
            SourceId::Fontsource => match &self.fontsource {
                ListState::Ready(entries) => entries,
                _ => return None,
            },
        };
        entries.iter().find(|e| e.key == key).cloned()
    }

    /// The user wants `font`, from the cache.
    fn choose(&mut self, font: &FontRef) {
        let Some(digest) = digest_of(font) else {
            return;
        };
        self.broken.remove(&digest);
        let _ = self.cache.load(digest);
        self.choosing = Some(font.clone());
    }

    /// The font of [`Self::choose`], once it is read.
    fn resolve_choice(&mut self) -> Option<ChosenFont> {
        let reference = self.choosing.clone()?;
        let digest = digest_of(&reference)?;
        if let Some(font) = self.cache.get(&digest) {
            let font = font.clone();
            self.choosing = None;
            self.chosen = Some(reference.clone());
            self.dialog.close();
            return Some(ChosenFont { font, reference });
        }
        if !self.cache.is_pending(&digest) {
            self.choosing = None;
            self.broken.insert(digest, FontProblem::Unreadable);
            self.dialog.lists_changed();
        }
        None
    }
}
