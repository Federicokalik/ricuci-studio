// SPDX-License-Identifier: AGPL-3.0-or-later

//! The version history of the documents (ADR 0028).
//!
//! Module rules:
//! - a version is a snapshot of the `.ric` bytes ([`ricuci_doc::versions`])
//!   with its metadata and the SHA-256 of the `.ric` bytes: the snapshot has
//!   no checksum of its own, so [`VersionStore::load`] checks the digest
//!   after inflating;
//! - versions belong to a document id ([`ricuci_doc::Document::id`]), never
//!   to a path; they live in the data folder (`versioni/<id>/`, desktop) or
//!   in IndexedDB (browser), never beside the user's file;
//! - after every new version [`ricuci_doc::versions::retain`] decides what
//!   stays; named versions always stay, up to [`versions::MAX_VERSIONS`] named
//!   versions and [`versions::MAX_VERSION_BYTES`] of named snapshots per
//!   document: past that [`VersionStoreError::NamedLimit`] asks to take a
//!   name away first;
//! - [`VersionStore::session`] keeps everything in memory: interface tests
//!   and a system without a data folder;
//! - untrusted input: the document id is checked before it becomes a path,
//!   `index.json` has limits and what does not read stays in the file, a
//!   broken index is put aside (`index.json.bad`, never overwritten), and one
//!   missing or altered version only makes that version [`Corrupt`];
//! - in the browser the index is read on first use and the snapshots are read
//!   one at a time when needed (`load` answers [`VersionStoreError::Loading`]
//!   until it arrives), kept in a cache of the last few;
//! - two windows: an empty lock file in the folder of the document
//!   (`versions.lock`, like `queue.lock`), short wait, and every write reads
//!   the index again under the lock before writing the version file and then
//!   the index atomically.

#[cfg(target_arch = "wasm32")]
mod browser;
mod index;
#[cfg(not(target_arch = "wasm32"))]
mod place;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ricuci_doc::versions::{self, Summary, VersionMeta};
use sha2::{Digest, Sha256};

/// Seconds between two automatic versions while the design changes.
pub const AUTOSAVE_SECS: f64 = 120.0;

/// A version as the history lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionInfo {
    /// Metadata: number, time, name, automatic, summary, bytes.
    pub meta: VersionMeta,
    /// SHA-256 of the `.ric` bytes.
    pub digest: [u8; 32],
}

/// Why a version could not be written or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionStoreError {
    /// Not a document id ([`ricuci_doc::is_document_id`]).
    BadId,
    /// No version with that number.
    NotFound,
    /// The stored version does not inflate or does not match its digest.
    Corrupt,
    /// Larger than [`versions::MAX_RESTORED_BYTES`].
    TooLarge,
    /// A name longer than [`versions::MAX_NAME_BYTES`] or with control
    /// characters.
    BadName,
    /// The disk or the browser refused the write.
    Write,
    /// The snapshot is being read from the browser storage: [`VersionStore::poll`]
    /// will answer and [`VersionStore::load`] can be tried again.
    Loading,
    /// Too many named versions, or too many bytes of named versions, of one
    /// document: at most [`versions::MAX_VERSIONS`] and
    /// [`versions::MAX_VERSION_BYTES`]. Take a name away first.
    NamedLimit,
}

/// Where the versions live.
#[derive(Debug, Default)]
enum Place {
    /// Memory only.
    #[default]
    Session,
    /// The root folder `<data folder>/versioni` (desktop).
    #[cfg(not(target_arch = "wasm32"))]
    Folder(std::path::PathBuf),
    /// IndexedDB.
    #[cfg(target_arch = "wasm32")]
    Browser(browser::Web),
}

/// One document in memory: metadata, unread entries of its index and, for
/// the memory places, the snapshots.
#[derive(Debug, Default)]
struct Doc {
    entries: Vec<VersionInfo>,
    kept: Vec<serde_json::Value>,
    snapshots: BTreeMap<u64, Arc<[u8]>>,
    loaded: bool,
    /// SHA-256 of the index text last read or written (desktop refresh).
    #[cfg(not(target_arch = "wasm32"))]
    fingerprint: Option<[u8; 32]>,
    /// The disk did not let the index be read: nothing is written.
    read_failed: bool,
}

#[derive(Debug, Default)]
struct Inner {
    docs: BTreeMap<String, Doc>,
    revision: u64,
    #[cfg(target_arch = "wasm32")]
    requested: std::collections::HashSet<String>,
    /// Browser: snapshots whose read is on the way.
    #[cfg(target_arch = "wasm32")]
    requested_snapshots: std::collections::HashSet<(String, u64)>,
    /// Browser: snapshots that the storage did not give.
    #[cfg(target_arch = "wasm32")]
    missing_snapshots: std::collections::HashSet<(String, u64)>,
    /// Browser: cache order, oldest first: (document, version).
    #[cfg(target_arch = "wasm32")]
    snapshot_order: Vec<(String, u64)>,
}

/// Most snapshots kept in memory in the browser.
#[cfg(target_arch = "wasm32")]
const SNAPSHOT_CACHE: usize = 4;
/// Most bytes of the snapshots kept in memory in the browser.
#[cfg(target_arch = "wasm32")]
const SNAPSHOT_CACHE_BYTES: usize = 2 * index::MAX_SNAPSHOT_BYTES;

/// The versions of every document, loaded per document on first use.
#[derive(Debug, Default)]
pub struct VersionStore {
    place: Place,
    inner: Mutex<Inner>,
}

/// SHA-256 of `bytes`.
#[must_use]
pub fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn name_ok(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= versions::MAX_NAME_BYTES
        && !name.chars().any(char::is_control)
}

fn lock_inner(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `true` when naming `adding_bytes` as a new named version of a document
/// would pass the cap of named versions, leaving out the entry `exclude`.
fn named_limit_hit(entries: &[VersionInfo], exclude: Option<u64>, adding_bytes: u64) -> bool {
    let mut count = 0usize;
    let mut bytes = 0u128;
    for entry in entries {
        if entry.meta.name.is_some() && Some(entry.meta.seq) != exclude {
            count += 1;
            bytes += u128::from(entry.meta.bytes);
        }
    }
    count + 1 > versions::MAX_VERSIONS
        || bytes + u128::from(adding_bytes) > u128::from(versions::MAX_VERSION_BYTES)
}

/// Browser: puts a snapshot in the small cache, evicting the oldest ones.
#[cfg(target_arch = "wasm32")]
fn cache_snapshot(inner: &mut Inner, doc_id: &str, seq: u64, bytes: Arc<[u8]>) {
    let Some(doc) = inner.docs.get_mut(doc_id) else {
        return;
    };
    doc.snapshots.insert(seq, bytes);
    let key = (doc_id.to_owned(), seq);
    inner.missing_snapshots.remove(&key);
    inner.requested_snapshots.remove(&key);
    inner.snapshot_order.retain(|old| *old != key);
    inner.snapshot_order.push(key);
    loop {
        let count = inner.snapshot_order.len();
        let total: usize = inner
            .snapshot_order
            .iter()
            .map(|(doc, seq)| {
                inner
                    .docs
                    .get(doc)
                    .and_then(|doc| doc.snapshots.get(seq))
                    .map_or(0, |bytes| bytes.len())
            })
            .sum();
        if count <= SNAPSHOT_CACHE && total <= SNAPSHOT_CACHE_BYTES {
            break;
        }
        if count <= 1 {
            break;
        }
        let old = inner.snapshot_order.remove(0);
        if let Some(doc) = inner.docs.get_mut(&old.0) {
            doc.snapshots.remove(&old.1);
        }
    }
}

/// Browser: forgets a snapshot of a dropped or reloaded version.
#[cfg(target_arch = "wasm32")]
fn forget_snapshot(inner: &mut Inner, doc_id: &str, seq: u64) {
    if let Some(doc) = inner.docs.get_mut(doc_id) {
        doc.snapshots.remove(&seq);
    }
    let key = (doc_id.to_owned(), seq);
    inner.snapshot_order.retain(|old| *old != key);
    inner.missing_snapshots.remove(&key);
    inner.requested_snapshots.remove(&key);
}

/// Browser: forgets every cached snapshot of a document whose index was read
/// again.
#[cfg(target_arch = "wasm32")]
fn forget_doc_snapshots(inner: &mut Inner, doc_id: &str) {
    if let Some(doc) = inner.docs.get_mut(doc_id) {
        doc.snapshots.clear();
    }
    inner.snapshot_order.retain(|(doc, _)| doc != doc_id);
    inner.missing_snapshots.retain(|(doc, _)| doc != doc_id);
    inner.requested_snapshots.retain(|(doc, _)| doc != doc_id);
}

/// Sequence number of a new version: past every entry read and past every
/// unread entry that shows a usable number.
fn next_seq(doc: &Doc) -> Option<u64> {
    let top = doc
        .entries
        .iter()
        .map(|info| info.meta.seq)
        .chain(doc.kept.iter().filter_map(index::kept_seq))
        .max()
        .unwrap_or(0);
    let seq = top.checked_add(1)?;
    (seq <= index::MAX_SEQ).then_some(seq)
}

/// Applies [`versions::retain`] to `entries` at `now`; returns the kept
/// entries and the numbers dropped.
fn retain_entries(entries: Vec<VersionInfo>, now: i64) -> (Vec<VersionInfo>, Vec<u64>) {
    let metas: Vec<VersionMeta> = entries.iter().map(|e| e.meta.clone()).collect();
    let keep = versions::retain(&metas, now);
    let mut flags = keep.into_iter();
    let mut kept = Vec::with_capacity(entries.len());
    let mut dropped = Vec::new();
    for entry in entries {
        if flags.next().unwrap_or(true) {
            kept.push(entry);
        } else {
            dropped.push(entry.meta.seq);
        }
    }
    (kept, dropped)
}

#[cfg(not(target_arch = "wasm32"))]
impl VersionStore {
    fn read_folder_doc(folder: &std::path::Path) -> Result<Doc, ()> {
        use place::IndexRead;

        let decoded = |bytes: &[u8]| std::str::from_utf8(bytes).ok().and_then(index::decode);
        match place::read_index(folder) {
            IndexRead::Nothing => Ok(Doc {
                loaded: true,
                ..Doc::default()
            }),
            IndexRead::Failed => Err(()),
            IndexRead::Invalid => {
                if place::set_aside_index(folder) {
                    Ok(Doc {
                        loaded: true,
                        ..Doc::default()
                    })
                } else {
                    Err(())
                }
            }
            IndexRead::Data(bytes) => match decoded(&bytes) {
                Some(data) => Ok(Doc {
                    entries: data.entries,
                    kept: data.kept,
                    loaded: true,
                    fingerprint: Some(digest(&bytes)),
                    ..Doc::default()
                }),
                None => {
                    if place::set_aside_index(folder) {
                        Ok(Doc {
                            loaded: true,
                            ..Doc::default()
                        })
                    } else {
                        Err(())
                    }
                }
            },
        }
    }
}

impl VersionStore {
    /// Versions in memory only.
    #[must_use]
    pub fn session() -> Self {
        Self {
            place: Place::Session,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// The versions in the folder `folder` (desktop tests and internal use):
    /// the root under which one folder per document is made.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn in_folder(folder: &std::path::Path) -> Self {
        Self {
            place: Place::Folder(folder.to_path_buf()),
            inner: Mutex::new(Inner::default()),
        }
    }

    /// The versions of the data folder (desktop) or of the browser. Without a
    /// data folder they stay in memory.
    #[must_use]
    pub fn platform() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            match crate::fonts_online::cache::data_dir() {
                Some(dir) => Self::in_folder(&dir.join("versioni")),
                None => Self::session(),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                place: Place::Browser(browser::Web::default()),
                inner: Mutex::new(Inner::default()),
            }
        }
    }

    /// Changes whenever a list changes: pages cache on it.
    #[must_use]
    pub fn revision(&self) -> u64 {
        lock_inner(&self.inner).revision
    }

    /// Tells the browser where to request a frame when an answer arrives.
    /// No-op on the desktop.
    pub fn set_context(&self, ctx: &eframe::egui::Context) {
        let _ = ctx;
        #[cfg(target_arch = "wasm32")]
        if let Place::Browser(web) = &self.place {
            web.set_context(ctx);
        }
    }

    /// The browser reads and writes asynchronously: call every frame.
    pub fn poll(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            let events: Vec<browser::Event> = match &self.place {
                Place::Browser(web) => web.poll(),
                _ => Vec::new(),
            };
            if events.is_empty() {
                return;
            }
            let mut inner = lock_inner(&self.inner);
            for event in events {
                match event {
                    browser::Event::Loaded { doc_id, result } => match result {
                        browser::LoadResult::Data { text } => {
                            inner.requested.remove(&doc_id);
                            forget_doc_snapshots(&mut inner, &doc_id);
                            match index::decode(&text) {
                                Some(data) => {
                                    let doc = inner.docs.entry(doc_id).or_default();
                                    doc.entries = data.entries;
                                    doc.kept = data.kept;
                                    doc.read_failed = false;
                                    doc.loaded = true;
                                    inner.revision += 1;
                                }
                                None => {
                                    inner.docs.remove(&doc_id);
                                    inner.revision += 1;
                                }
                            }
                        }
                        browser::LoadResult::Empty => {
                            inner.requested.remove(&doc_id);
                            forget_doc_snapshots(&mut inner, &doc_id);
                            let doc = inner.docs.entry(doc_id).or_default();
                            doc.loaded = true;
                            doc.read_failed = false;
                            inner.revision += 1;
                        }
                        browser::LoadResult::Failed => {
                            inner.requested.remove(&doc_id);
                            inner.docs.remove(&doc_id);
                        }
                    },
                    browser::Event::Snapshot { doc_id, seq, bytes } => {
                        let key = (doc_id.clone(), seq);
                        inner.requested_snapshots.remove(&key);
                        let present = inner.docs.get(&doc_id).is_some_and(|doc| {
                            doc.loaded && doc.entries.iter().any(|entry| entry.meta.seq == seq)
                        });
                        if present {
                            match bytes {
                                Some(bytes) => {
                                    cache_snapshot(&mut inner, &doc_id, seq, Arc::from(bytes));
                                }
                                None => {
                                    inner.missing_snapshots.insert(key);
                                }
                            }
                            inner.revision += 1;
                        }
                    }
                }
            }
        }
    }

    /// The versions of `doc_id` are still loading (browser).
    #[must_use]
    pub fn is_loading(&self, doc_id: &str) -> bool {
        if !ricuci_doc::is_document_id(doc_id) {
            return false;
        }
        let inner = lock_inner(&self.inner);
        if let Some(doc) = inner.docs.get(doc_id)
            && !doc.loaded
        {
            return true;
        }
        #[cfg(target_arch = "wasm32")]
        {
            inner.requested.contains(doc_id)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            false
        }
    }

    /// `doc_id` was just made: it has no versions anywhere, so there is
    /// nothing to wait for (in the browser the first version would otherwise
    /// wait for an IndexedDB read; live run of P9).
    pub fn begin_new(&self, doc_id: &str) {
        if !ricuci_doc::is_document_id(doc_id) {
            return;
        }
        let mut inner = lock_inner(&self.inner);
        inner.docs.entry(doc_id.to_owned()).or_insert_with(|| Doc {
            loaded: true,
            ..Doc::default()
        });
    }

    /// Starts reading the versions of `doc_id` (browser: asynchronously), so
    /// that they are ready when the history or a new version needs them.
    pub fn prefetch(&self, doc_id: &str) {
        let _ = self.list(doc_id);
    }

    /// Loads `doc_id` on first use.
    fn ensure_loaded(place: &Place, inner: &mut Inner, doc_id: &str) {
        if inner.docs.get(doc_id).is_some_and(|doc| doc.loaded) {
            return;
        }
        match place {
            Place::Session => {}
            #[cfg(not(target_arch = "wasm32"))]
            Place::Folder(root) => {
                let folder = place::doc_folder(root, doc_id);
                let doc = match place::read_index(&folder) {
                    place::IndexRead::Failed => Doc {
                        loaded: true,
                        read_failed: true,
                        ..Doc::default()
                    },
                    place::IndexRead::Nothing => Doc {
                        loaded: true,
                        ..Doc::default()
                    },
                    place::IndexRead::Invalid => Self::load_locked(&folder),
                    place::IndexRead::Data(bytes) => {
                        match std::str::from_utf8(&bytes).ok().and_then(index::decode) {
                            Some(data) => Doc {
                                entries: data.entries,
                                kept: data.kept,
                                loaded: true,
                                fingerprint: Some(digest(&bytes)),
                                ..Doc::default()
                            },
                            None => Self::load_locked(&folder),
                        }
                    }
                };
                inner.docs.insert(doc_id.to_owned(), doc);
            }
            #[cfg(target_arch = "wasm32")]
            Place::Browser(web) => {
                if !inner.requested.contains(doc_id) {
                    inner.docs.insert(
                        doc_id.to_owned(),
                        Doc {
                            loaded: false,
                            ..Doc::default()
                        },
                    );
                    inner.requested.insert(doc_id.to_owned());
                    web.load(doc_id.to_owned());
                }
            }
        }
    }

    /// Reads the index of `folder` while holding its lock; a broken index is
    /// put aside; `Err` marks the document unreadable, never overwritten.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_locked(folder: &std::path::Path) -> Doc {
        let _lock = place::lock(folder).ok().flatten();
        match VersionStore::read_folder_doc(folder) {
            Ok(doc) => doc,
            Err(()) => Doc {
                loaded: true,
                read_failed: true,
                ..Doc::default()
            },
        }
    }

    /// Records the `.ric` bytes `ric` of `doc_id` as a new version and
    /// applies the retention rules at `now` (UTC seconds). Returns its
    /// number.
    ///
    /// # Errors
    ///
    /// [`VersionStoreError`] for a bad id or name, bytes too large, or a
    /// refused write.
    pub fn record(
        &mut self,
        doc_id: &str,
        ric: &[u8],
        name: Option<&str>,
        auto: bool,
        summary: Summary,
        now: i64,
    ) -> Result<u64, VersionStoreError> {
        if !ricuci_doc::is_document_id(doc_id) {
            return Err(VersionStoreError::BadId);
        }
        if ric.len() > versions::MAX_RESTORED_BYTES {
            return Err(VersionStoreError::TooLarge);
        }
        if name.is_some_and(|n| !name_ok(n)) {
            return Err(VersionStoreError::BadName);
        }
        let snapshot = versions::snapshot(ric);
        let ric_digest = digest(ric);
        let mut inner = lock_inner(&self.inner);
        match &self.place {
            Place::Session => {
                Self::ensure_loaded(&self.place, &mut inner, doc_id);
                let doc = inner.docs.entry(doc_id.to_owned()).or_insert_with(|| Doc {
                    loaded: true,
                    ..Doc::default()
                });
                let seq = next_seq(doc).ok_or(VersionStoreError::Write)?;
                if name.is_some() && named_limit_hit(&doc.entries, None, snapshot.len() as u64) {
                    return Err(VersionStoreError::NamedLimit);
                }
                doc.entries.push(VersionInfo {
                    meta: VersionMeta {
                        seq,
                        time: now,
                        name: name.map(str::to_owned),
                        auto,
                        summary,
                        bytes: snapshot.len() as u64,
                    },
                    digest: ric_digest,
                });
                let entries = std::mem::take(&mut doc.entries);
                let (entries, dropped) = retain_entries(entries, now);
                doc.entries = entries;
                for seq in dropped {
                    doc.snapshots.remove(&seq);
                }
                doc.snapshots.insert(seq, Arc::from(snapshot));
                inner.revision += 1;
                Ok(seq)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Place::Folder(root) => {
                let folder = place::doc_folder(root, doc_id);
                let _lock = place::lock(&folder).map_err(|_| VersionStoreError::Write)?;
                let mut doc = VersionStore::read_folder_doc(&folder)
                    .map_err(|()| VersionStoreError::Write)?;
                let seq = next_seq(&doc).ok_or(VersionStoreError::Write)?;
                if name.is_some() && named_limit_hit(&doc.entries, None, snapshot.len() as u64) {
                    return Err(VersionStoreError::NamedLimit);
                }
                if !place::write_snapshot(&folder, seq, &snapshot) {
                    return Err(VersionStoreError::Write);
                }
                doc.entries.push(VersionInfo {
                    meta: VersionMeta {
                        seq,
                        time: now,
                        name: name.map(str::to_owned),
                        auto,
                        summary,
                        bytes: snapshot.len() as u64,
                    },
                    digest: ric_digest,
                });
                let entries = std::mem::take(&mut doc.entries);
                let (entries, dropped) = retain_entries(entries, now);
                doc.entries = entries;
                let Some(text) = index::encode(&doc.entries, &doc.kept) else {
                    place::remove_snapshot(&folder, seq);
                    return Err(VersionStoreError::Write);
                };
                if !place::write_index(&folder, &text) {
                    place::remove_snapshot(&folder, seq);
                    return Err(VersionStoreError::Write);
                }
                for dropped_seq in dropped {
                    place::remove_snapshot(&folder, dropped_seq);
                }
                doc.fingerprint = Some(digest(text.as_bytes()));
                inner.docs.insert(doc_id.to_owned(), doc);
                inner.revision += 1;
                Ok(seq)
            }
            #[cfg(target_arch = "wasm32")]
            Place::Browser(web) => {
                Self::ensure_loaded(&self.place, &mut inner, doc_id);
                let Some(doc) = inner.docs.get(doc_id).filter(|doc| doc.loaded) else {
                    return Err(VersionStoreError::Write);
                };
                if doc.read_failed {
                    return Err(VersionStoreError::Write);
                }
                let seq = next_seq(doc).ok_or(VersionStoreError::Write)?;
                if name.is_some() && named_limit_hit(&doc.entries, None, snapshot.len() as u64) {
                    return Err(VersionStoreError::NamedLimit);
                }
                let mut entries = doc.entries.clone();
                entries.push(VersionInfo {
                    meta: VersionMeta {
                        seq,
                        time: now,
                        name: name.map(str::to_owned),
                        auto,
                        summary,
                        bytes: snapshot.len() as u64,
                    },
                    digest: ric_digest,
                });
                let (entries, dropped) = retain_entries(entries, now);
                let Some(text) = index::encode(&entries, &doc.kept) else {
                    return Err(VersionStoreError::Write);
                };
                let bytes: Arc<[u8]> = Arc::from(snapshot);
                if let Some(doc) = inner.docs.get_mut(doc_id) {
                    doc.entries = entries;
                }
                for seq in &dropped {
                    forget_snapshot(&mut inner, doc_id, *seq);
                }
                cache_snapshot(&mut inner, doc_id, seq, Arc::clone(&bytes));
                inner.revision += 1;
                web.write(doc_id.to_owned(), text, Some((seq, bytes)), dropped);
                Ok(seq)
            }
        }
    }

    /// The versions of `doc_id`, newest first. The first call reads them from
    /// the folder (desktop) or starts loading them (browser).
    #[must_use]
    pub fn list(&self, doc_id: &str) -> Vec<VersionInfo> {
        if !ricuci_doc::is_document_id(doc_id) {
            return Vec::new();
        }
        let mut inner = lock_inner(&self.inner);
        Self::ensure_loaded(&self.place, &mut inner, doc_id);
        #[cfg(not(target_arch = "wasm32"))]
        if let Place::Folder(root) = &self.place {
            Self::refresh_folder(root, &mut inner, doc_id);
        }
        let mut out: Vec<VersionInfo> = inner
            .docs
            .get(doc_id)
            .map(|doc| doc.entries.clone())
            .unwrap_or_default();
        out.sort_by_key(|v| std::cmp::Reverse(v.meta.seq));
        out
    }

    /// Reloads the index of `doc_id` when another window changed it.
    #[cfg(not(target_arch = "wasm32"))]
    fn refresh_folder(root: &std::path::Path, inner: &mut Inner, doc_id: &str) {
        let folder = place::doc_folder(root, doc_id);
        let place::IndexRead::Data(bytes) = place::read_index(&folder) else {
            return;
        };
        let fingerprint = digest(&bytes);
        let changed = inner
            .docs
            .get(doc_id)
            .is_none_or(|doc| doc.fingerprint != Some(fingerprint));
        if !changed {
            return;
        }
        let Some(data) = std::str::from_utf8(&bytes).ok().and_then(index::decode) else {
            return;
        };
        if let Some(doc) = inner.docs.get_mut(doc_id) {
            doc.entries = data.entries;
            doc.kept = data.kept;
            doc.fingerprint = Some(fingerprint);
            doc.loaded = true;
            doc.read_failed = false;
            inner.revision += 1;
        }
    }

    /// The `.ric` bytes of version `seq` of `doc_id`, checked against their
    /// digest. In the browser a snapshot is read from the storage when it is
    /// needed: until it arrives this returns [`VersionStoreError::Loading`]
    /// and [`Self::poll`] asks a new frame when the cache changed.
    ///
    /// # Errors
    ///
    /// [`VersionStoreError::NotFound`], [`VersionStoreError::Corrupt`],
    /// [`VersionStoreError::TooLarge`] or [`VersionStoreError::Loading`].
    pub fn load(&self, doc_id: &str, seq: u64) -> Result<Vec<u8>, VersionStoreError> {
        if !ricuci_doc::is_document_id(doc_id) {
            return Err(VersionStoreError::NotFound);
        }
        let mut inner = lock_inner(&self.inner);
        Self::ensure_loaded(&self.place, &mut inner, doc_id);
        let (expected_digest, bytes_len) = {
            let doc = inner
                .docs
                .get(doc_id)
                .filter(|doc| !doc.read_failed)
                .ok_or(VersionStoreError::NotFound)?;
            let info = doc
                .entries
                .iter()
                .find(|entry| entry.meta.seq == seq)
                .ok_or(VersionStoreError::NotFound)?;
            (info.digest, info.meta.bytes)
        };
        let snapshot: Vec<u8> = match &self.place {
            Place::Session => inner
                .docs
                .get(doc_id)
                .and_then(|doc| doc.snapshots.get(&seq))
                .map(|bytes| bytes.to_vec())
                .ok_or(VersionStoreError::Corrupt)?,
            #[cfg(not(target_arch = "wasm32"))]
            Place::Folder(root) => {
                let folder = place::doc_folder(root, doc_id);
                place::read_snapshot(&folder, seq, bytes_len).ok_or(VersionStoreError::Corrupt)?
            }
            #[cfg(target_arch = "wasm32")]
            Place::Browser(web) => {
                let key = (doc_id.to_owned(), seq);
                if inner.missing_snapshots.contains(&key) {
                    return Err(VersionStoreError::Corrupt);
                }
                if let Some(bytes) = inner
                    .docs
                    .get(doc_id)
                    .and_then(|doc| doc.snapshots.get(&seq))
                    .cloned()
                {
                    if bytes.len() as u64 != bytes_len {
                        return Err(VersionStoreError::Corrupt);
                    }
                    if let Some(pos) = inner.snapshot_order.iter().position(|k| *k == key) {
                        let key = inner.snapshot_order.remove(pos);
                        inner.snapshot_order.push(key);
                    }
                    bytes.to_vec()
                } else {
                    if inner.requested_snapshots.insert(key) {
                        web.request_snapshot(doc_id.to_owned(), seq);
                    }
                    return Err(VersionStoreError::Loading);
                }
            }
        };
        drop(inner);
        let bytes = versions::restore(&snapshot).map_err(|e| match e {
            versions::VersionError::TooLarge => VersionStoreError::TooLarge,
            _ => VersionStoreError::Corrupt,
        })?;
        if digest(&bytes) != expected_digest {
            return Err(VersionStoreError::Corrupt);
        }
        Ok(bytes)
    }

    /// Gives version `seq` of `doc_id` the name `name`, or takes it away.
    ///
    /// # Errors
    ///
    /// [`VersionStoreError::BadId`], [`VersionStoreError::NotFound`],
    /// [`VersionStoreError::BadName`] or [`VersionStoreError::NamedLimit`],
    /// and [`VersionStoreError::Write`] when the index cannot be saved.
    pub fn rename(
        &mut self,
        doc_id: &str,
        seq: u64,
        name: Option<&str>,
    ) -> Result<(), VersionStoreError> {
        if !ricuci_doc::is_document_id(doc_id) {
            return Err(VersionStoreError::BadId);
        }
        if name.is_some_and(|n| !name_ok(n)) {
            return Err(VersionStoreError::BadName);
        }
        let mut inner = lock_inner(&self.inner);
        match &self.place {
            Place::Session => {
                let doc = inner.docs.get(doc_id).ok_or(VersionStoreError::NotFound)?;
                let entry = doc
                    .entries
                    .iter()
                    .find(|e| e.meta.seq == seq)
                    .ok_or(VersionStoreError::NotFound)?;
                if name.is_some()
                    && entry.meta.name.is_none()
                    && named_limit_hit(&doc.entries, Some(seq), entry.meta.bytes)
                {
                    return Err(VersionStoreError::NamedLimit);
                }
                let entry = inner
                    .docs
                    .get_mut(doc_id)
                    .and_then(|doc| doc.entries.iter_mut().find(|e| e.meta.seq == seq))
                    .ok_or(VersionStoreError::NotFound)?;
                entry.meta.name = name.map(str::to_owned);
                inner.revision += 1;
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Place::Folder(root) => {
                let folder = place::doc_folder(root, doc_id);
                if matches!(place::read_index(&folder), place::IndexRead::Nothing) {
                    return Err(VersionStoreError::NotFound);
                }
                let _lock = place::lock(&folder).map_err(|_| VersionStoreError::Write)?;
                let mut doc = VersionStore::read_folder_doc(&folder)
                    .map_err(|()| VersionStoreError::Write)?;
                let entry = doc
                    .entries
                    .iter()
                    .find(|e| e.meta.seq == seq)
                    .ok_or(VersionStoreError::NotFound)?;
                if name.is_some()
                    && entry.meta.name.is_none()
                    && named_limit_hit(&doc.entries, Some(seq), entry.meta.bytes)
                {
                    return Err(VersionStoreError::NamedLimit);
                }
                let entry = doc
                    .entries
                    .iter_mut()
                    .find(|e| e.meta.seq == seq)
                    .ok_or(VersionStoreError::NotFound)?;
                entry.meta.name = name.map(str::to_owned);
                let Some(text) = index::encode(&doc.entries, &doc.kept) else {
                    return Err(VersionStoreError::Write);
                };
                if !place::write_index(&folder, &text) {
                    return Err(VersionStoreError::Write);
                }
                doc.fingerprint = Some(digest(text.as_bytes()));
                inner.docs.insert(doc_id.to_owned(), doc);
                inner.revision += 1;
                Ok(())
            }
            #[cfg(target_arch = "wasm32")]
            Place::Browser(web) => {
                Self::ensure_loaded(&self.place, &mut inner, doc_id);
                let Some(doc) = inner.docs.get_mut(doc_id).filter(|doc| doc.loaded) else {
                    return Err(VersionStoreError::Write);
                };
                if doc.read_failed {
                    return Err(VersionStoreError::Write);
                }
                let Some(entry) = doc.entries.iter().find(|e| e.meta.seq == seq) else {
                    return Err(VersionStoreError::NotFound);
                };
                if name.is_some()
                    && entry.meta.name.is_none()
                    && named_limit_hit(&doc.entries, Some(seq), entry.meta.bytes)
                {
                    return Err(VersionStoreError::NamedLimit);
                }
                let Some(entry) = doc.entries.iter_mut().find(|e| e.meta.seq == seq) else {
                    return Err(VersionStoreError::NotFound);
                };
                entry.meta.name = name.map(str::to_owned);
                let Some(text) = index::encode(&doc.entries, &doc.kept) else {
                    return Err(VersionStoreError::Write);
                };
                inner.revision += 1;
                web.write_index(doc_id.to_owned(), text);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    fn temp_folder(name: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("ricuci-versions-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_version_comes_back_as_it_was() {
        let mut store = VersionStore::session();
        let seq = store
            .record(ID, b"uno", None, false, Summary::default(), 1_000)
            .unwrap();
        let named = store
            .record(
                ID,
                b"due",
                Some("Prima prova"),
                false,
                Summary::default(),
                1_060,
            )
            .unwrap();
        assert_eq!(store.load(ID, seq).unwrap(), b"uno");
        assert_eq!(store.load(ID, named).unwrap(), b"due");
        let list = store.list(ID);
        assert_eq!(list[0].meta.seq, named, "newest first");
        assert_eq!(list[0].meta.name.as_deref(), Some("Prima prova"));
        assert_eq!(store.load(ID, 99), Err(VersionStoreError::NotFound));
    }

    #[test]
    fn bad_ids_and_names_are_refused() {
        let mut store = VersionStore::session();
        assert_eq!(
            store.record("../x", b"a", None, true, Summary::default(), 0),
            Err(VersionStoreError::BadId)
        );
        assert_eq!(
            store.record(
                "0123456789abcdef0123456789abcde/",
                b"a",
                None,
                true,
                Summary::default(),
                0
            ),
            Err(VersionStoreError::BadId)
        );
        assert_eq!(
            store.record(ID, b"a", Some("a\nb"), true, Summary::default(), 0),
            Err(VersionStoreError::BadName)
        );
        assert_eq!(
            store.rename("../x", 1, Some("nome")),
            Err(VersionStoreError::BadId)
        );
        assert!(store.list("../x").is_empty());
    }

    #[test]
    fn a_changed_snapshot_is_corrupt() {
        let mut store = VersionStore::session();
        let seq = store
            .record(ID, b"contenuto", None, false, Summary::default(), 0)
            .unwrap();
        let inner = lock_inner(&store.inner);
        let doc = inner.docs.get(ID).unwrap();
        assert!(doc.snapshots.contains_key(&seq));
        drop(inner);
        let mut inner = lock_inner(&store.inner);
        let bytes = Arc::make_mut(
            inner
                .docs
                .get_mut(ID)
                .unwrap()
                .snapshots
                .get_mut(&seq)
                .unwrap(),
        );
        bytes[0] ^= 1;
        drop(inner);
        assert_eq!(store.load(ID, seq), Err(VersionStoreError::Corrupt));
    }

    #[test]
    fn versions_survive_a_restart_in_the_same_folder() {
        let root = temp_folder("restart");
        let mut versions = vec![];
        {
            let mut store = VersionStore::in_folder(&root);
            versions.push(
                store
                    .record(ID, b"uno", None, false, Summary::default(), 1_000)
                    .unwrap(),
            );
            versions.push(
                store
                    .record(
                        ID,
                        b"due",
                        Some("Con nome"),
                        false,
                        Summary::default(),
                        2_000,
                    )
                    .unwrap(),
            );
            store.rename(ID, versions[0], Some("Primo")).unwrap();
            let before = store.list(ID);
            let folder = root.join(ID);
            assert!(folder.join("index.json").is_file());
            assert!(folder.join("1.rvs").is_file());
            assert!(folder.join("2.rvs").is_file());
            let text = std::fs::read_to_string(folder.join("index.json")).unwrap();
            assert!(text.contains("\"format\":1"));
            assert!(text.contains(&index::digest_hex(&digest(b"uno"))));
            assert_eq!(before.len(), 2);
        }
        let again = VersionStore::in_folder(&root);
        let list = again.list(ID);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].meta.seq, 2);
        assert_eq!(list[0].meta.name.as_deref(), Some("Con nome"));
        assert_eq!(list[1].meta.name.as_deref(), Some("Primo"));
        assert_eq!(again.load(ID, 1).unwrap(), b"uno");
        assert_eq!(again.load(ID, 2).unwrap(), b"due");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_broken_index_is_put_aside_and_never_overwritten() {
        let root = temp_folder("bad-index");
        let folder = root.join(ID);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("index.json"), b"non e un indice").unwrap();
        let mut store = VersionStore::in_folder(&root);
        assert!(store.list(ID).is_empty());
        assert!(!folder.join("index.json").exists());
        assert_eq!(
            std::fs::read(folder.join("index.json.bad")).unwrap(),
            b"non e un indice"
        );
        let seq = store
            .record(ID, b"nuovo", None, false, Summary::default(), 10)
            .unwrap();
        assert_eq!(seq, 1);
        // A second broken index takes the next name; the first stays.
        std::fs::write(folder.join("index.json"), b"rotto di nuovo").unwrap();
        let again = VersionStore::in_folder(&root);
        assert!(again.list(ID).is_empty());
        assert_eq!(
            std::fs::read(folder.join("index.json.bad.1")).unwrap(),
            b"rotto di nuovo"
        );
        assert_eq!(
            std::fs::read(folder.join("index.json.bad")).unwrap(),
            b"non e un indice"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_altered_or_missing_snapshot_is_corrupt_only_for_that_version() {
        let root = temp_folder("corrupt");
        let mut store = VersionStore::in_folder(&root);
        let one = store
            .record(ID, b"primo", None, false, Summary::default(), 100)
            .unwrap();
        let two = store
            .record(ID, b"secondo", None, false, Summary::default(), 200)
            .unwrap();
        let folder = root.join(ID);
        let path = folder.join(format!("{one}.rvs"));
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[0] ^= 0xFF;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(store.load(ID, one), Err(VersionStoreError::Corrupt));
        assert_eq!(store.load(ID, two).unwrap(), b"secondo");
        assert_eq!(store.list(ID).len(), 2, "the entry stays in the list");
        std::fs::remove_file(folder.join(format!("{two}.rvs"))).unwrap();
        assert_eq!(store.load(ID, two), Err(VersionStoreError::Corrupt));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn unread_index_entries_stay_in_the_file() {
        let root = temp_folder("kept");
        let folder = root.join(ID);
        std::fs::create_dir_all(&folder).unwrap();
        let raw = format!(
            r#"{{"format":1,"versions":[
                {{"seq":1,"time":100,"auto":false,
                  "summary":{{"objects":1,"stitches":0,"colors":0}},
                  "bytes":{},
                  "digest":"{}"}},
                {{"seq":2,"time":"domani","future":true}}
            ]}}"#,
            versions::snapshot(b"uno").len(),
            index::digest_hex(&digest(b"uno"))
        );
        std::fs::write(folder.join("index.json"), raw).unwrap();
        std::fs::write(folder.join("1.rvs"), versions::snapshot(b"uno")).unwrap();
        let mut store = VersionStore::in_folder(&root);
        assert_eq!(store.list(ID).len(), 1);
        store.rename(ID, 1, Some("Rinominata")).unwrap();
        store
            .record(ID, b"due", None, false, Summary::default(), 300)
            .unwrap();
        let text = std::fs::read_to_string(folder.join("index.json")).unwrap();
        assert!(text.contains("\"future\":true"), "{text}");
        assert!(text.contains("domani"), "{text}");
        let again = VersionStore::in_folder(&root);
        assert_eq!(again.list(ID).len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn retention_deletes_only_the_snapshots_it_dropped() {
        let root = temp_folder("retain");
        let mut store = VersionStore::in_folder(&root);
        let day = 24 * 3600;
        let one = store
            .record(ID, b"uno", None, true, Summary::default(), 0)
            .unwrap();
        let two = store
            .record(ID, b"due", None, true, Summary::default(), 1_000)
            .unwrap();
        let folder = root.join(ID);
        std::fs::write(folder.join("note.txt"), b"mio").unwrap();
        std::fs::write(folder.join("extra.rvs"), b"mio").unwrap();
        assert!(folder.join("1.rvs").exists());
        assert!(folder.join("2.rvs").exists());
        // Day 0 is old and past 30 days: only the newest of its week stays.
        let three = store
            .record(ID, b"tre", None, true, Summary::default(), 40 * day)
            .unwrap();
        assert!(!folder.join("1.rvs").exists(), "the oldest automatic went");
        assert!(folder.join("2.rvs").exists());
        assert!(folder.join("3.rvs").exists());
        assert_eq!(store.load(ID, one), Err(VersionStoreError::NotFound));
        assert_eq!(store.load(ID, two).unwrap(), b"due");
        assert_eq!(store.load(ID, three).unwrap(), b"tre");
        assert!(folder.join("note.txt").exists());
        assert!(folder.join("extra.rvs").exists());
        assert_eq!(store.list(ID).len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn two_instances_merge_their_indices_under_the_lock() {
        let root = temp_folder("two");
        let mut first = VersionStore::in_folder(&root);
        let mut second = VersionStore::in_folder(&root);
        // Both read the same initial state.
        assert!(first.list(ID).is_empty());
        assert!(second.list(ID).is_empty());
        let one = first
            .record(ID, b"uno", None, false, Summary::default(), 100)
            .unwrap();
        let two = second
            .record(ID, b"due", None, false, Summary::default(), 200)
            .unwrap();
        assert_ne!(one, two);
        assert_eq!(first.list(ID).len(), 2);
        assert_eq!(second.list(ID).len(), 2);
        assert_eq!(first.load(ID, two).unwrap(), b"due");
        assert_eq!(second.load(ID, one).unwrap(), b"uno");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_snapshot_file_is_corrupt() {
        let root = temp_folder("missing");
        let mut store = VersionStore::in_folder(&root);
        let seq = store
            .record(ID, b"uno", None, false, Summary::default(), 100)
            .unwrap();
        std::fs::remove_file(root.join(ID).join(format!("{seq}.rvs"))).unwrap();
        assert_eq!(store.load(ID, seq), Err(VersionStoreError::Corrupt));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn named_versions_are_capped_at_200_per_document() {
        let mut store = VersionStore::session();
        for i in 0..200u64 {
            store
                .record(
                    ID,
                    b"x",
                    Some(&format!("versione {i}")),
                    false,
                    Summary::default(),
                    i as i64,
                )
                .unwrap();
        }
        let unnamed = store
            .record(ID, b"y", None, false, Summary::default(), 500)
            .unwrap();
        assert_eq!(
            store.record(ID, b"z", Some("troppo"), false, Summary::default(), 600),
            Err(VersionStoreError::NamedLimit)
        );
        assert_eq!(
            store.rename(ID, unnamed, Some("tardi")),
            Err(VersionStoreError::NamedLimit)
        );
        // Taking a name away frees room for another named version.
        store.rename(ID, 1, None).unwrap();
        store.rename(ID, unnamed, Some("tardi")).unwrap();
        assert_eq!(
            store.record(ID, b"w", Some("ancora"), false, Summary::default(), 700),
            Err(VersionStoreError::NamedLimit)
        );
        assert_eq!(
            store
                .list(ID)
                .iter()
                .filter(|v| v.meta.name.is_some())
                .count(),
            200
        );
    }

    #[test]
    fn named_versions_are_capped_by_bytes_on_the_desktop() {
        let root = temp_folder("named-bytes");
        let folder = root.join(ID);
        std::fs::create_dir_all(&folder).unwrap();
        let entries: Vec<VersionInfo> = (1..=8u64)
            .map(|seq| VersionInfo {
                meta: VersionMeta {
                    seq,
                    time: seq as i64,
                    name: Some(format!("Grande {seq}")),
                    auto: false,
                    summary: Summary::default(),
                    bytes: index::MAX_SNAPSHOT_BYTES as u64,
                },
                digest: [0; 32],
            })
            .collect();
        std::fs::write(
            folder.join("index.json"),
            index::encode(&entries, &[]).unwrap(),
        )
        .unwrap();
        let mut store = VersionStore::in_folder(&root);
        assert_eq!(store.list(ID).len(), 8);
        assert_eq!(
            store.record(
                ID,
                b"nuova",
                Some("Pesante"),
                false,
                Summary::default(),
                100
            ),
            Err(VersionStoreError::NamedLimit)
        );
        let unnamed = store
            .record(ID, b"auto", None, false, Summary::default(), 200)
            .unwrap();
        assert_eq!(
            store.rename(ID, unnamed, Some("Tardi")),
            Err(VersionStoreError::NamedLimit)
        );
        // Renaming a version that already has a name keeps its weight.
        store.rename(ID, 1, Some("Grande rinominata")).unwrap();
        // Taking one name away makes room for the small new named version.
        store.rename(ID, 1, None).unwrap();
        store.rename(ID, unnamed, Some("Tardi")).unwrap();
        let named = store
            .list(ID)
            .into_iter()
            .filter(|v| v.meta.name.is_some())
            .count();
        assert_eq!(named, 8);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn named_limit_counts_only_named_entries_and_the_new_one() {
        let one = VersionInfo {
            meta: VersionMeta {
                seq: 1,
                time: 0,
                name: Some("Uno".into()),
                auto: false,
                summary: Summary::default(),
                bytes: versions::MAX_VERSION_BYTES - 5,
            },
            digest: [0; 32],
        };
        let entries = [one];
        assert!(!named_limit_hit(&entries, None, 5));
        assert!(named_limit_hit(&entries, None, 6));
        assert!(!named_limit_hit(&entries, None, 0));
        // Without a name the entry does not count.
        let mut unnamed = entries.clone();
        unnamed[0].meta.name = None;
        assert!(!named_limit_hit(&unnamed, None, 11));
        assert!(named_limit_hit(
            &unnamed,
            None,
            versions::MAX_VERSION_BYTES + 1
        ));
    }
}
