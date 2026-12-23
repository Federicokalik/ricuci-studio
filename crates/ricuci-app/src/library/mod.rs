// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Library of threads and designs (ADR 0026).
//!
//! Module rules:
//! - **threads**: the shipped catalogues ([`ricuci_threads::CATALOGS`]), the
//!   catalogues the user imports (`.gpl`, CSV, with the limits of
//!   `ricuci-threads`) and «Il mio cassetto»: the threads the user owns,
//!   with quantity, «quasi finito» and the shopping list. Conversion and
//!   checks prefer the owned threads ([`Library::owned_colors`]);
//! - **designs**: on the desktop the folders of the settings
//!   (`library_folders`) are read where they are, never moved or changed;
//!   the scan runs off the interface thread, does not follow links, has
//!   limits of depth, files and bytes; index and thumbnails live in
//!   `<data folder>/libreria/`. In the browser the files the user adds are
//!   copied into IndexedDB;
//! - everything saved is read as untrusted data: limits, unknown fields
//!   kept, a text that does not read set aside, never overwritten;
//! - [`Library::session`] keeps everything in memory: interface tests and a
//!   system without a data folder. [`Library::in_folder`] uses a folder
//!   chosen by the caller (desktop tests).

#[cfg(target_arch = "wasm32")]
mod browser;
mod design;
#[cfg(not(target_arch = "wasm32"))]
mod fs;
#[cfg(not(target_arch = "wasm32"))]
mod scan;
mod threads;

use std::cell::RefCell;
use std::collections::HashMap;
#[cfg(any(target_arch = "wasm32", test))]
use std::collections::HashSet;
#[cfg(any(target_arch = "wasm32", test))]
use std::collections::VecDeque;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read as _;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
#[cfg(any(target_arch = "wasm32", test))]
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::TryRecvError;

#[cfg(target_arch = "wasm32")]
use std::sync::mpsc::{self, Sender};

use ricuci_doc::MachineDesign;
use ricuci_threads::{EntryRef, ImportError, MAX_USER_FILE_BYTES, UserCatalog};
use serde_json::{Map, Value};

#[cfg(not(target_arch = "wasm32"))]
use crate::stored::{Content, Names, Place};

#[cfg(not(target_arch = "wasm32"))]
use design::IndexData;

pub use design::{DesignEntry, DesignFormat, MAX_DESIGN_BYTES, Thumbnail, fits_hoop_mm};
pub use threads::{
    CatalogInfo, CatalogRef, MAX_DRAWER_THREADS, MAX_QUANTITY, MAX_SHOPPING_MANUAL,
    MAX_SHOPPING_TEXT_BYTES, MAX_USER_CATALOGS, OwnedThread, SearchResult, ShoppingEntry,
    ThreadFilter, ThreadHit,
};

/// Deepest subfolder level read in the design folders.
pub const MAX_SCAN_DEPTH: usize = 8;
/// Most design files considered in one scan.
pub const MAX_SCAN_FILES: usize = 20_000;
/// Most folders visited in one scan.
pub const MAX_SCAN_FOLDERS: usize = 50_000;
/// Most entries read in one folder.
pub const MAX_SCAN_ENTRIES_PER_FOLDER: usize = 20_000;
/// Most files a browser «Aggiungi file» accepts at once.
pub const MAX_BROWSER_PICK_FILES: usize = 500;
/// Most bytes a browser «Aggiungi file» accepts at once.
pub const MAX_BROWSER_PICK_BYTES: u64 = 512 * 1024 * 1024;
/// Most bytes kept in the browser's design byte cache.
pub const MAX_BROWSER_CACHE_BYTES: usize = 128 * 1024 * 1024;
/// Most designs kept in the browser's design byte cache.
pub const MAX_BROWSER_CACHE_ENTRIES: usize = 64;

/// Whether a selection of `len` more bytes still fits the browser pick budget.
#[cfg(any(target_arch = "wasm32", test))]
pub(super) fn pick_budget_allows(count: usize, total: u64, len: u64) -> bool {
    count < MAX_BROWSER_PICK_FILES
        && len <= MAX_DESIGN_BYTES
        && total
            .checked_add(len)
            .is_some_and(|next| next <= MAX_BROWSER_PICK_BYTES)
}

/// A byte-bounded LRU cache for the browser copies of the designs.
#[cfg(any(target_arch = "wasm32", test))]
struct ByteCache {
    max_bytes: usize,
    max_entries: usize,
    total: usize,
    entries: HashMap<String, Arc<[u8]>>,
    order: VecDeque<String>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl ByteCache {
    fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self {
            max_bytes,
            max_entries,
            total: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    fn get(&mut self, id: &str) -> Option<Vec<u8>> {
        let bytes = self.entries.get(id)?.clone();
        self.order.retain(|key| key != id);
        self.order.push_back(id.to_owned());
        Some(bytes.to_vec())
    }

    fn insert(&mut self, id: String, bytes: Arc<[u8]>) {
        self.remove(&id);
        if bytes.len() > self.max_bytes || self.max_entries == 0 {
            return;
        }
        while !self.entries.is_empty()
            && (self.total.saturating_add(bytes.len()) > self.max_bytes
                || self.entries.len() >= self.max_entries)
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.total = self.total.saturating_sub(old.len());
            }
        }
        self.total = self.total.saturating_add(bytes.len());
        self.entries.insert(id.clone(), bytes);
        self.order.push_back(id);
    }

    fn remove(&mut self, id: &str) -> bool {
        let removed = self.entries.remove(id);
        if let Some(old) = &removed {
            self.total = self.total.saturating_sub(old.len());
            self.order.retain(|key| key != id);
        }
        removed.is_some()
    }
}

/// Why the Library could not change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryError {
    /// The drawer, the catalogues or the shopping list is full.
    Full,
    /// A field is out of its range: which one.
    Invalid(&'static str),
    /// The disk or the browser refused the write.
    Write,
    /// A catalogue file that does not read: why.
    Import(ImportError),
}

/// How a scan is going.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanProgress {
    /// A scan runs in the background.
    pub running: bool,
    /// Candidate files checked so far.
    pub scanned: usize,
    /// Designs found so far.
    pub found: usize,
    /// The scan stopped at [`MAX_SCAN_FILES`].
    pub truncated: bool,
}

/// A file chosen for «Importa un catalogo».
struct ImportPick {
    file_name: String,
    /// `None` when the file could not be read.
    bytes: Option<Vec<u8>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct ScanJob {
    rx: Receiver<scan::ScanOutcome>,
}

#[cfg(not(target_arch = "wasm32"))]
const INDEX_NAMES: Names = Names {
    file: "index.json",
    key: "ricuci.library.index",
    max_bytes: design::MAX_INDEX_BYTES,
};

#[cfg(any(target_arch = "wasm32", test))]
type PendingAdded = Vec<(String, Arc<[u8]>, Option<Thumbnail>)>;

/// Whether the browser index can be written now (security review 1, M2):
/// only after the initial load answered, and not while another save runs.
#[cfg(any(target_arch = "wasm32", test))]
fn web_can_save(loaded: bool, unreadable: bool, saving: bool, has_work: bool) -> bool {
    loaded && !unreadable && !saving && has_work
}

/// Joins the designs chosen while the initial load was still running after
/// the loaded ones, dropping a pending choice whose id is already taken.
#[cfg(any(target_arch = "wasm32", test))]
fn merge_pending_designs(
    mut loaded: Vec<DesignEntry>,
    current: Vec<DesignEntry>,
    pending_ids: &HashSet<String>,
    pending_added: &mut PendingAdded,
) -> Vec<DesignEntry> {
    let pending: Vec<DesignEntry> = current
        .into_iter()
        .filter(|entry| pending_ids.contains(&entry.id))
        .collect();
    for entry in pending {
        if loaded.iter().any(|existing| existing.id == entry.id) {
            pending_added.retain(|(id, _, _)| id != &entry.id);
        } else {
            loaded.push(entry);
        }
    }
    loaded
}

#[cfg(target_arch = "wasm32")]
struct WebState {
    tx: Sender<browser::BrowserEvent>,
    rx: Receiver<browser::BrowserEvent>,
    waker: browser::Waker,
    load_requested: bool,
    loaded: bool,
    requested_bytes: HashSet<String>,
    requested_thumbs: RefCell<HashSet<String>>,
    bytes: RefCell<ByteCache>,
    picked_rx: Option<Receiver<browser::PickedDesign>>,
    next_id: u64,
    thumbs: RefCell<HashMap<String, Option<Thumbnail>>>,
    saving: bool,
    unreadable: bool,
    pending_added: PendingAdded,
    pending_removed: Vec<String>,
    inflight: Option<(PendingAdded, Vec<String>)>,
    meta_dirty: bool,
}

#[cfg(target_arch = "wasm32")]
impl std::fmt::Debug for WebState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebState")
            .field("load_requested", &self.load_requested)
            .field("loaded", &self.loaded)
            .field("bytes", &self.bytes.borrow().entries.len())
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

#[cfg(target_arch = "wasm32")]
impl Default for WebState {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            waker: browser::Waker::default(),
            load_requested: false,
            loaded: false,
            requested_bytes: HashSet::new(),
            requested_thumbs: RefCell::new(HashSet::new()),
            bytes: RefCell::new(ByteCache::new(
                MAX_BROWSER_CACHE_BYTES,
                MAX_BROWSER_CACHE_ENTRIES,
            )),
            picked_rx: None,
            next_id: 1,
            thumbs: RefCell::new(HashMap::new()),
            saving: false,
            unreadable: false,
            pending_added: Vec::new(),
            pending_removed: Vec::new(),
            inflight: None,
            meta_dirty: false,
        }
    }
}

/// The Library: owned threads, imported catalogues, designs.
pub struct Library {
    revision: u64,
    catalogs_revision: u64,
    design_revision: u64,
    threads: threads::ThreadStore,
    #[cfg(not(target_arch = "wasm32"))]
    lib_folder: Option<PathBuf>,
    folders: Vec<String>,
    designs: Vec<DesignEntry>,
    designs_kept: Vec<Value>,
    designs_extra: Map<String, Value>,
    thumb_cache: RefCell<HashMap<String, Option<Thumbnail>>>,
    machines_hoops: Vec<(f64, f64)>,
    machines_signature: String,
    #[cfg(not(target_arch = "wasm32"))]
    designs_unreadable: bool,
    #[cfg(not(target_arch = "wasm32"))]
    scan: Option<ScanJob>,
    #[cfg(not(target_arch = "wasm32"))]
    scan_counters: scan::Counters,
    #[cfg(not(target_arch = "wasm32"))]
    scan_waker: scan::Waker,
    #[cfg(not(target_arch = "wasm32"))]
    rescan_after: bool,
    import_rx: Option<Receiver<Option<ImportPick>>>,
    import_result: Option<Result<String, LibraryError>>,
    #[cfg(target_arch = "wasm32")]
    web: WebState,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("revision", &self.revision)
            .field("folders", &self.folders)
            .field("designs", &self.designs.len())
            .field("threads", &self.threads)
            .finish_non_exhaustive()
    }
}

impl Default for Library {
    fn default() -> Self {
        Self::session()
    }
}

impl Library {
    /// A Library in memory only.
    #[must_use]
    pub fn session() -> Self {
        Self {
            revision: 0,
            catalogs_revision: 0,
            design_revision: 0,
            threads: threads::ThreadStore::session(),
            #[cfg(not(target_arch = "wasm32"))]
            lib_folder: None,
            folders: Vec::new(),
            designs: Vec::new(),
            designs_kept: Vec::new(),
            designs_extra: Map::new(),
            thumb_cache: RefCell::new(HashMap::new()),
            machines_hoops: Vec::new(),
            machines_signature: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            designs_unreadable: false,
            #[cfg(not(target_arch = "wasm32"))]
            scan: None,
            #[cfg(not(target_arch = "wasm32"))]
            scan_counters: scan::Counters::default(),
            #[cfg(not(target_arch = "wasm32"))]
            scan_waker: scan::Waker::default(),
            #[cfg(not(target_arch = "wasm32"))]
            rescan_after: false,
            import_rx: None,
            import_result: None,
            #[cfg(target_arch = "wasm32")]
            web: WebState::default(),
        }
    }

    /// The Library of the data folder (desktop) or of the browser, reading
    /// the design folders `folders`.
    #[must_use]
    pub fn platform(folders: &[String]) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::fonts_online::cache::data_dir()
                .map_or_else(Self::session, |dir| Self::in_folder(&dir, folders))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut library = Self::session();
            library.threads = threads::ThreadStore::platform();
            library.folders = folders.to_vec();
            library
        }
    }

    /// A Library that keeps `threads.json` and `libreria/` in `data_folder`
    /// and scans `folders` (desktop; tests use a temporary folder here).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn in_folder(data_folder: &Path, folders: &[String]) -> Self {
        let lib_folder = data_folder.join("libreria");
        let (designs, designs_kept, designs_extra, designs_unreadable) =
            load_index(&lib_folder, folders);
        let mut library = Self {
            revision: 0,
            catalogs_revision: 0,
            design_revision: 0,
            threads: threads::ThreadStore::in_folder(data_folder),
            lib_folder: Some(lib_folder),
            folders: folders.to_vec(),
            designs,
            designs_kept,
            designs_extra,
            thumb_cache: RefCell::new(HashMap::new()),
            machines_hoops: Vec::new(),
            machines_signature: String::new(),
            designs_unreadable,
            scan: None,
            scan_counters: scan::Counters::default(),
            scan_waker: scan::Waker::default(),
            rescan_after: false,
            import_rx: None,
            import_result: None,
        };
        library.start_scan();
        library
    }

    /// Background scans and browser requests: call every frame.
    pub fn poll(&mut self, ctx: &eframe::egui::Context) {
        self.poll_import();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.scan_waker.set(ctx);
            if self.scan.is_some() {
                let received = self
                    .scan
                    .as_ref()
                    .map(|job| job.rx.try_recv())
                    .unwrap_or(Err(TryRecvError::Disconnected));
                match received {
                    Ok(outcome) => {
                        self.scan = None;
                        self.apply_scan(outcome);
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => {
                        self.scan = None;
                    }
                }
            }
            if self.scan.is_none() && self.rescan_after {
                self.rescan_after = false;
                self.start_scan();
            }
        }
        #[cfg(target_arch = "wasm32")]
        self.poll_web(ctx);
    }

    /// Changes whenever the Library changes: pages cache on it.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes when the imported catalogues change: equivalents cache on it.
    #[must_use]
    pub fn catalogs_revision(&self) -> u64 {
        self.catalogs_revision
    }

    /// Changes when the list of designs changes: thumbnails cache on it.
    #[must_use]
    pub fn design_revision(&self) -> u64 {
        self.design_revision
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn catalogs_changed(&mut self) {
        self.catalogs_revision = self.catalogs_revision.wrapping_add(1);
        self.changed();
    }

    fn designs_changed(&mut self) {
        self.design_revision = self.design_revision.wrapping_add(1);
        self.changed();
    }

    /// The colours of the threads the user owns (`0xRRGGBB`), for the
    /// conversion and the checks; empty when the drawer is empty.
    #[must_use]
    pub fn owned_colors(&self) -> Vec<u32> {
        self.threads.owned_colors()
    }

    /// The threads in the drawer.
    #[must_use]
    pub fn owned(&self) -> &[OwnedThread] {
        self.threads.owned()
    }

    /// The thread owned with this identity, when it is in the drawer.
    #[must_use]
    pub fn owned_thread(&self, catalog: &str, code: &str, rgb: u32) -> Option<&OwnedThread> {
        self.threads.owned_thread(catalog, code, rgb)
    }

    /// The spools owned of a thread, when it is in the drawer.
    #[must_use]
    pub fn owned_quantity(&self, catalog: &str, code: &str, rgb: u32) -> Option<u32> {
        self.threads.owned_quantity(catalog, code, rgb)
    }

    /// Adds a thread to the drawer with one spool.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Full`], [`LibraryError::Invalid`] or
    /// [`LibraryError::Write`].
    pub fn add_to_drawer(
        &mut self,
        catalog: &str,
        code: &str,
        name: &str,
        rgb: u32,
    ) -> Result<(), LibraryError> {
        let result = self.threads.add_owned(catalog, code, name, rgb);
        if result.is_ok() {
            self.changed();
        }
        result
    }

    /// Takes a thread out of the drawer.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Write`] when the disk refuses the save.
    pub fn remove_from_drawer(
        &mut self,
        catalog: &str,
        code: &str,
        rgb: u32,
    ) -> Result<(), LibraryError> {
        let result = self.threads.remove_owned(catalog, code, rgb);
        if result.is_ok() {
            self.changed();
        }
        result
    }

    /// Changes the spools owned of a thread; zero takes it out.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Invalid`], [`LibraryError::Write`].
    pub fn set_quantity(
        &mut self,
        catalog: &str,
        code: &str,
        rgb: u32,
        quantity: u32,
    ) -> Result<(), LibraryError> {
        let result = self.threads.set_quantity(catalog, code, rgb, quantity);
        if result.is_ok() {
            self.changed();
        }
        result
    }

    /// Marks an owned thread «quasi finito», or clears the mark.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Invalid`], [`LibraryError::Write`].
    pub fn set_almost_finished(
        &mut self,
        catalog: &str,
        code: &str,
        rgb: u32,
        almost_finished: bool,
    ) -> Result<(), LibraryError> {
        let result = self
            .threads
            .set_almost_finished(catalog, code, rgb, almost_finished);
        if result.is_ok() {
            self.changed();
        }
        result
    }

    /// The shopping list: almost-finished threads and manual items.
    #[must_use]
    pub fn shopping_list(&self) -> Vec<ShoppingEntry> {
        self.threads.shopping_list()
    }

    /// The shopping list as plain text, one item per line.
    #[must_use]
    pub fn shopping_text(&self) -> String {
        self.threads.shopping_text()
    }

    /// Adds a manual item to the shopping list.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Invalid`], [`LibraryError::Full`], [`LibraryError::Write`].
    pub fn add_shopping_item(&mut self, text: &str) -> Result<(), LibraryError> {
        let result = self.threads.add_shopping(text);
        if result.is_ok() {
            self.changed();
        }
        result
    }

    /// Removes the manual item at `index`.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Invalid`], [`LibraryError::Write`].
    pub fn remove_shopping_item(&mut self, index: usize) -> Result<(), LibraryError> {
        let result = self.threads.remove_shopping(index);
        if result.is_ok() {
            self.changed();
        }
        result
    }

    /// The catalogues imported by the user.
    #[must_use]
    pub fn user_catalogs(&self) -> &[UserCatalog] {
        self.threads.catalogs()
    }

    /// Information about a shipped or imported catalogue.
    #[must_use]
    pub fn catalog_info(&self, catalog: CatalogRef) -> Option<CatalogInfo> {
        self.threads.catalog_info(catalog)
    }

    /// Stable id of a catalogue, for matching owned threads.
    #[must_use]
    pub fn catalog_id(&self, catalog: CatalogRef) -> Option<&str> {
        self.threads.catalog_id(catalog)
    }

    /// The thread at `catalog` and `entry`.
    #[must_use]
    pub fn entry(&self, catalog: CatalogRef, entry: usize) -> Option<EntryRef<'_>> {
        self.threads.entry(catalog, entry)
    }

    /// Searches code and name of every thread.
    #[must_use]
    pub fn search_threads(&self, query: &str, filter: ThreadFilter, limit: usize) -> SearchResult {
        self.threads.search(query, filter, limit)
    }

    /// Imports a `.gpl` or CSV catalogue from its bytes. Returns its name.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Import`] with the [`ImportError`] of the reader,
    /// [`LibraryError::Full`] past [`MAX_USER_CATALOGS`], [`LibraryError::Write`].
    pub fn import_catalog(
        &mut self,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<String, LibraryError> {
        let result = self.threads.import_catalog(file_name, bytes);
        if result.is_ok() {
            self.catalogs_changed();
        }
        result
    }

    /// Removes an imported catalogue by its name.
    ///
    /// # Errors
    ///
    /// [`LibraryError::Write`].
    pub fn remove_catalog(&mut self, name: &str) -> Result<(), LibraryError> {
        let had = self.threads.catalogs().iter().any(|c| c.name == name);
        let result = self.threads.remove_catalog(name);
        if result.is_ok() && had {
            self.catalogs_changed();
        }
        result
    }

    /// Opens the picker for «Importa un catalogo»; the answer arrives in
    /// [`Self::take_import_result`] and through [`Self::poll`].
    pub fn pick_catalog_file(&mut self, ctx: &eframe::egui::Context) {
        if self.import_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.import_rx = Some(rx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let picked = rfd::FileDialog::new()
                    .add_filter("Cataloghi di fili", &["gpl", "csv"])
                    .pick_file();
                let message = picked.map(|path| {
                    let file_name = crate::files::file_name_of_path(&path);
                    let bytes = read_import_file(&path);
                    ImportPick { file_name, bytes }
                });
                let _ = tx.send(message);
                ctx.request_repaint();
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .add_filter("Cataloghi di fili", &["gpl", "csv"])
                    .pick_file()
                    .await;
                let message = match picked {
                    None => None,
                    Some(handle) => {
                        let file_name = handle.file_name();
                        let bytes = if handle.inner().size() > MAX_USER_FILE_BYTES as f64 {
                            Some(vec![0u8; MAX_USER_FILE_BYTES + 1])
                        } else {
                            let bytes = handle.read().await;
                            Some(bytes)
                        };
                        Some(ImportPick { file_name, bytes })
                    }
                };
                let _ = tx.send(message);
                ctx.request_repaint();
            });
        }
    }

    /// The result of the last «Importa un catalogo», once.
    pub fn take_import_result(&mut self) -> Option<Result<String, LibraryError>> {
        self.import_result.take()
    }

    fn poll_import(&mut self) {
        let received = match &self.import_rx {
            None => return,
            Some(rx) => rx.try_recv(),
        };
        let message = match received {
            Ok(message) => {
                self.import_rx = None;
                message
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.import_rx = None;
                return;
            }
        };
        let Some(pick) = message else {
            return;
        };
        let result = match pick.bytes {
            Some(bytes) => self.threads.import_catalog(&pick.file_name, &bytes),
            None => Err(LibraryError::Invalid("import")),
        };
        if result.is_ok() {
            self.catalogs_changed();
        }
        self.import_result = Some(result);
    }

    /// The design folders configured.
    #[must_use]
    pub fn folders(&self) -> &[String] {
        &self.folders
    }

    /// Replaces the design folders; starts a scan when they changed.
    pub fn set_folders(&mut self, folders: &[String]) -> bool {
        if self.folders == folders {
            return false;
        }
        self.folders = folders.to_vec();
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.scan.is_some() {
                self.rescan_after = true;
            } else {
                self.start_scan();
            }
        }
        true
    }

    /// Scans the design folders again (desktop).
    pub fn rescan(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.scan.is_some() {
                self.rescan_after = true;
            } else {
                self.start_scan();
            }
        }
    }

    /// The scan runs in the background.
    #[must_use]
    pub fn is_scanning(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.scan.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Progress of the scan.
    #[must_use]
    pub fn scan_progress(&self) -> ScanProgress {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::sync::atomic::Ordering;
            ScanProgress {
                running: self.scan.is_some(),
                scanned: self.scan_counters.scanned.load(Ordering::Relaxed),
                found: self.scan_counters.found.load(Ordering::Relaxed),
                truncated: self.scan_counters.truncated.load(Ordering::Relaxed),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            ScanProgress::default()
        }
    }

    /// The designs found, in path order.
    #[must_use]
    pub fn designs(&self) -> &[DesignEntry] {
        &self.designs
    }

    /// The design with `id`.
    #[must_use]
    pub fn design(&self, id: &str) -> Option<&DesignEntry> {
        self.designs.iter().find(|entry| entry.id == id)
    }

    /// Tells the Library the hoops of the user's machines: the scan computes
    /// «entra nelle mie macchine» from the design measurements, off the
    /// interface thread, and saves it in the index (security review 1, m6).
    pub fn set_machines(&mut self, machines: &[crate::machines::MachineProfile]) {
        let signature = machines_signature(machines);
        if signature == self.machines_signature {
            return;
        }
        self.machines_signature = signature;
        self.machines_hoops = machines
            .iter()
            .flat_map(|machine| {
                machine
                    .hoops
                    .iter()
                    .map(|hoop| (hoop.width_mm, hoop.height_mm))
            })
            .collect();
        let hoops = self.machines_hoops.clone();
        for entry in &mut self.designs {
            entry.fits_machines = design::fits_any_hoop(entry.size_mm, &hoops);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.folders.is_empty() {
                self.save_index();
                self.designs_changed();
            } else if self.scan.is_some() {
                self.rescan_after = true;
            } else {
                self.start_scan();
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.designs_changed();
            self.web.meta_dirty = true;
            self.flush_web();
        }
    }

    /// The verified path of a desktop design: `path` must equal `id` and
    /// stay below one of the configured folders (security review 1, m4).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn design_path(&self, id: &str) -> Option<PathBuf> {
        let entry = self.design(id)?;
        let path = entry.path.as_deref()?;
        if path != id || path != entry.id || !design::path_under_folders(path, &self.folders) {
            return None;
        }
        Some(PathBuf::from(path))
    }

    /// The bytes of a design (desktop reads the user's file; the browser
    /// answers from the copies already read, keeping the cache bounded).
    #[must_use]
    pub fn design_bytes(&self, id: &str) -> Option<Vec<u8>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = self.design_path(id)?;
            fs::read_regular_bounded(&path, MAX_DESIGN_BYTES)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let entry = self.design(id)?;
            self.web.bytes.borrow_mut().get(&entry.id)
        }
    }

    /// The preview of a design, read from its file on first view or taken
    /// from the scan (security review 1, m5).
    #[must_use]
    pub fn design_thumbnail(&self, id: &str) -> Option<Thumbnail> {
        let entry = self.design(id)?;
        if let Some(thumb) = &entry.thumbnail {
            return Some(thumb.clone());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            {
                let cache = self.thumb_cache.borrow();
                if let Some(cached) = cache.get(id) {
                    return cached.clone();
                }
            }
            let loaded = self.lib_folder.as_ref().and_then(|lib| {
                let path = lib.join("thumbs").join(design::thumb_file_name(id));
                design::read_thumb_file(&path)
            });
            self.thumb_cache
                .borrow_mut()
                .insert(id.to_owned(), loaded.clone());
            loaded
        }
        #[cfg(target_arch = "wasm32")]
        {
            {
                let cache = self.web.thumbs.borrow();
                if let Some(cached) = cache.get(id) {
                    return cached.clone();
                }
            }
            if self.web.requested_thumbs.borrow_mut().insert(id.to_owned()) {
                browser::read_thumb(id.to_owned(), self.web.tx.clone(), self.web.waker.clone());
            }
            None
        }
    }

    /// Asks the browser for the bytes of a design; on the desktop it does
    /// nothing (the file is read directly).
    pub fn request_design_bytes(&mut self, id: &str, ctx: &eframe::egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (id, ctx);
        }
        #[cfg(target_arch = "wasm32")]
        {
            if self.web.bytes.borrow().contains(id)
                || !self.web.requested_bytes.insert(id.to_owned())
            {
                return;
            }
            self.web.waker.set(ctx);
            browser::read_bytes(id.to_owned(), self.web.tx.clone(), self.web.waker.clone());
        }
    }

    /// A parsed design for the compatibility checks of the detail.
    #[must_use]
    pub fn design_machine(&self, id: &str) -> Option<MachineDesign> {
        let entry = self.design(id)?;
        let bytes = self.design_bytes(id)?;
        design::parse_machine(entry.format, &bytes)
    }

    /// Opens the browser's file picker for designs (browser only).
    pub fn pick_design_files(&mut self, ctx: &eframe::egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = ctx;
        }
        #[cfg(target_arch = "wasm32")]
        {
            if self.web.picked_rx.is_some() {
                return;
            }
            let (tx, rx) = mpsc::channel();
            self.web.picked_rx = Some(rx);
            self.web.waker.set(ctx);
            browser::pick_designs(tx, self.web.waker.clone());
        }
    }

    /// Removes a design from the Library (in the browser, its copy too).
    ///
    /// # Errors
    ///
    /// [`LibraryError::Write`] when the index cannot be saved.
    pub fn remove_design(&mut self, id: &str) -> Result<(), LibraryError> {
        let Some(index) = self.designs.iter().position(|entry| entry.id == id) else {
            return Ok(());
        };
        let entry = self.designs[index].clone();
        let _ = &entry;
        self.designs.remove(index);
        self.thumb_cache.borrow_mut().remove(id);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(lib) = &self.lib_folder {
                let _ = std::fs::remove_file(
                    lib.join("thumbs").join(design::thumb_file_name(&entry.id)),
                );
            }
            self.save_index();
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web.bytes.borrow_mut().remove(id);
            self.web.thumbs.borrow_mut().remove(id);
            self.web
                .pending_added
                .retain(|(key, _, _)| key.as_str() != id);
            self.web.pending_removed.push(id.to_owned());
        }
        self.designs_changed();
        #[cfg(target_arch = "wasm32")]
        self.flush_web();
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_scan(&mut self) {
        if self.folders.is_empty() {
            self.scan = None;
            if !self.designs.is_empty() {
                self.designs.clear();
                self.designs_changed();
                self.save_index();
            }
            return;
        }
        let previous = self.designs.clone();
        let folders = self.folders.clone();
        let lib_dir = self.lib_folder.clone();
        if let Some((rx, counters)) = scan::start(
            folders,
            previous,
            lib_dir,
            self.machines_hoops.clone(),
            self.scan_waker.clone(),
        ) {
            self.scan = Some(ScanJob { rx });
            self.scan_counters = counters;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn apply_scan(&mut self, outcome: scan::ScanOutcome) {
        self.designs = outcome.entries;
        self.designs_kept.truncate(design::MAX_KEPT);
        self.thumb_cache.borrow_mut().clear();
        self.save_index();
        self.designs_changed();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_index(&mut self) {
        let Some(lib) = &self.lib_folder else {
            return;
        };
        let place = Place::Folder(lib.clone());
        if self.designs_unreadable {
            if !place.set_aside(INDEX_NAMES) {
                return;
            }
            self.designs_unreadable = false;
        }
        let Some(text) =
            design::encode_index(&self.designs, &self.designs_kept, &self.designs_extra, true)
        else {
            return;
        };
        if text.len() <= design::MAX_INDEX_BYTES {
            let _ = place.write(INDEX_NAMES, &text);
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn poll_web(&mut self, ctx: &eframe::egui::Context) {
        self.web.waker.set(ctx);
        if !self.web.load_requested {
            self.web.load_requested = true;
            browser::load(self.web.tx.clone(), self.web.waker.clone());
        }
        let events: Vec<_> = self.web.rx.try_iter().collect();
        let mut failed_save = false;
        for event in events {
            match event {
                browser::BrowserEvent::Loaded(result) => self.finish_web_load(result),
                browser::BrowserEvent::Saved(ok) => {
                    self.web.saving = false;
                    let inflight = self.web.inflight.take();
                    if ok {
                        self.flush_web();
                    } else if let Some((added, removed)) = inflight {
                        let mut merged_added = added;
                        merged_added.extend(std::mem::take(&mut self.web.pending_added));
                        self.web.pending_added = merged_added;
                        let mut merged_removed = removed;
                        merged_removed.extend(std::mem::take(&mut self.web.pending_removed));
                        self.web.pending_removed = merged_removed;
                        failed_save = true;
                    }
                }
                browser::BrowserEvent::Bytes { id, bytes } => {
                    self.web.requested_bytes.remove(&id);
                    if let Some(bytes) = bytes {
                        self.web.bytes.borrow_mut().insert(id, Arc::from(bytes));
                        self.designs_changed();
                    }
                }
                browser::BrowserEvent::Thumb { id, thumb } => {
                    self.web
                        .thumbs
                        .borrow_mut()
                        .insert(id.clone(), thumb.clone());
                    if let Some(entry) = self.designs.iter_mut().find(|entry| entry.id == id) {
                        entry.thumbnail = thumb;
                    }
                    self.designs_changed();
                }
            }
        }
        let mut picked = Vec::new();
        if let Some(rx) = &self.web.picked_rx {
            loop {
                match rx.try_recv() {
                    Ok(item) => picked.push(item),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.web.picked_rx = None;
                        break;
                    }
                }
            }
        }
        let mut added_any = false;
        for item in picked {
            let Some(bytes) = item.bytes else {
                continue;
            };
            let bytes: Arc<[u8]> = Arc::from(bytes);
            let mut id = String::new();
            for _ in 0..16 {
                id = design::unique_browser_id(&bytes, web_now_ms(), self.web.next_id);
                self.web.next_id = self.web.next_id.saturating_add(1);
                if !self.designs.iter().any(|entry| entry.id == id)
                    && !self.web.pending_added.iter().any(|(key, _, _)| key == &id)
                {
                    break;
                }
            }
            let Some(mut entry) = design::entry_from_bytes(
                &id,
                &item.name,
                "",
                None,
                &bytes,
                bytes.len() as u64,
                0,
                None,
            ) else {
                continue;
            };
            entry.fits_machines = design::fits_any_hoop(entry.size_mm, &self.machines_hoops);
            if let Some(thumb) = &entry.thumbnail {
                self.web
                    .thumbs
                    .borrow_mut()
                    .insert(id.clone(), Some(thumb.clone()));
            }
            self.web
                .bytes
                .borrow_mut()
                .insert(id.clone(), Arc::clone(&bytes));
            self.web
                .pending_added
                .push((id, bytes, entry.thumbnail.clone()));
            self.designs.push(entry);
            added_any = true;
        }
        if added_any {
            self.designs_changed();
        }
        if !failed_save {
            self.flush_web();
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn finish_web_load(&mut self, result: browser::LoadResult) {
        self.web.loaded = true;
        match result {
            browser::LoadResult::Data(data) => {
                self.web.unreadable = false;
                let pending_ids: HashSet<String> = self
                    .web
                    .pending_added
                    .iter()
                    .map(|(id, _, _)| id.clone())
                    .collect();
                let current = std::mem::take(&mut self.designs);
                self.web.next_id = self
                    .web
                    .next_id
                    .max(design::max_legacy_id(&data.entries, &data.kept).saturating_add(1));
                self.designs = merge_pending_designs(
                    data.entries,
                    current,
                    &pending_ids,
                    &mut self.web.pending_added,
                );
                self.designs_kept = data.kept;
                self.designs_extra = data.extra;
                let hoops = self.machines_hoops.clone();
                let mut fits_changed = false;
                for entry in &mut self.designs {
                    let fits = design::fits_any_hoop(entry.size_mm, &hoops);
                    if entry.fits_machines != fits {
                        entry.fits_machines = fits;
                        fits_changed = true;
                    }
                }
                if fits_changed {
                    self.web.meta_dirty = true;
                }
                self.designs_changed();
            }
            browser::LoadResult::Empty => {
                self.web.unreadable = false;
                self.web.next_id = self.web.next_id.max(
                    design::max_legacy_id(&self.designs, &self.designs_kept).saturating_add(1),
                );
            }
            browser::LoadResult::Failed => {
                self.web.unreadable = true;
                return;
            }
        }
        self.flush_web();
    }

    #[cfg(target_arch = "wasm32")]
    fn flush_web(&mut self) {
        let has_work = !self.web.pending_added.is_empty()
            || !self.web.pending_removed.is_empty()
            || self.web.meta_dirty;
        if !web_can_save(
            self.web.loaded,
            self.web.unreadable,
            self.web.saving,
            has_work,
        ) {
            return;
        }
        let Some(text) = design::encode_index(
            &self.designs,
            &self.designs_kept,
            &self.designs_extra,
            false,
        ) else {
            return;
        };
        let added = std::mem::take(&mut self.web.pending_added);
        let removed = std::mem::take(&mut self.web.pending_removed);
        self.web.meta_dirty = false;
        self.web.saving = true;
        self.web.inflight = Some((added.clone(), removed.clone()));
        browser::save(
            text,
            added,
            removed,
            self.web.tx.clone(),
            self.web.waker.clone(),
        );
    }
}

#[cfg(target_arch = "wasm32")]
fn web_now_ms() -> f64 {
    js_sys::Date::now()
}

fn machines_signature(machines: &[crate::machines::MachineProfile]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for machine in machines {
        for hoop in &machine.hoops {
            let _ = writeln!(
                out,
                "{:016x}x{:016x};",
                hoop.width_mm.to_bits(),
                hoop.height_mm.to_bits()
            );
        }
        out.push('|');
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn load_index(
    lib_folder: &Path,
    folders: &[String],
) -> (Vec<DesignEntry>, Vec<Value>, Map<String, Value>, bool) {
    let place = Place::Folder(lib_folder.to_path_buf());
    match place.read(INDEX_NAMES) {
        Content::Nothing => (Vec::new(), Vec::new(), Map::new(), false),
        Content::Text(text) => match design::decode_index(&text, Some(folders)) {
            Some(IndexData {
                entries,
                kept,
                extra,
            }) => (entries, kept, extra, false),
            None => {
                let unreadable = !place.set_aside(INDEX_NAMES);
                (Vec::new(), Vec::new(), Map::new(), unreadable)
            }
        },
        Content::Unreadable => {
            let unreadable = !place.set_aside(INDEX_NAMES);
            (Vec::new(), Vec::new(), Map::new(), unreadable)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_import_file(path: &Path) -> Option<Vec<u8>> {
    let file = fs::open_regular_nofollow(path)?;
    let metadata = file.metadata().ok()?;
    if fs::metadata_skipped(&metadata) || !metadata.is_file() {
        return None;
    }
    if metadata.len() > MAX_USER_FILE_BYTES as u64 {
        return Some(vec![0u8; MAX_USER_FILE_BYTES + 1]);
    }
    let mut bytes = Vec::new();
    file.take(MAX_USER_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
