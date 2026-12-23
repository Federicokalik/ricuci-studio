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
//!   stays; named versions always stay;
//! - [`VersionStore::session`] keeps everything in memory: interface tests
//!   and a system without a data folder. The persistent places are slice U5.

use std::collections::BTreeMap;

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
}

#[derive(Debug, Clone)]
struct Stored {
    info: VersionInfo,
    snapshot: Vec<u8>,
}

/// Where the versions live.
#[derive(Debug, Default)]
enum Place {
    /// Memory only.
    #[default]
    Session,
}

/// The versions of every document, loaded per document on first use.
#[derive(Debug, Default)]
pub struct VersionStore {
    place: Place,
    docs: BTreeMap<String, Vec<Stored>>,
    revision: u64,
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

impl VersionStore {
    /// Versions in memory only.
    #[must_use]
    pub fn session() -> Self {
        Self {
            place: Place::Session,
            ..Self::default()
        }
    }

    /// The versions of the data folder (desktop) or of the browser. Until
    /// slice U5 they stay in memory.
    #[must_use]
    pub fn platform() -> Self {
        Self::session()
    }

    /// Changes whenever a list changes: pages cache on it.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The browser reads and writes asynchronously: call every frame.
    pub fn poll(&mut self) {
        match self.place {
            Place::Session => {}
        }
    }

    /// The versions of `doc_id` are still loading (browser).
    #[must_use]
    pub fn is_loading(&self, doc_id: &str) -> bool {
        let _ = doc_id;
        false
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
        let list = self.docs.entry(doc_id.to_owned()).or_default();
        let seq = list.iter().map(|s| s.info.meta.seq).max().unwrap_or(0) + 1;
        let snapshot = versions::snapshot(ric);
        list.push(Stored {
            info: VersionInfo {
                meta: VersionMeta {
                    seq,
                    time: now,
                    name: name.map(str::to_owned),
                    auto,
                    summary,
                    bytes: snapshot.len() as u64,
                },
                digest: digest(ric),
            },
            snapshot,
        });
        let metas: Vec<VersionMeta> = list.iter().map(|s| s.info.meta.clone()).collect();
        let keep = versions::retain(&metas, now);
        let mut flags = keep.into_iter();
        list.retain(|_| flags.next().unwrap_or(true));
        self.revision += 1;
        Ok(seq)
    }

    /// The versions of `doc_id`, newest first.
    #[must_use]
    pub fn list(&self, doc_id: &str) -> Vec<VersionInfo> {
        let mut out: Vec<VersionInfo> = self
            .docs
            .get(doc_id)
            .map(|list| list.iter().map(|s| s.info.clone()).collect())
            .unwrap_or_default();
        out.sort_by_key(|v| std::cmp::Reverse(v.meta.seq));
        out
    }

    /// The `.ric` bytes of version `seq` of `doc_id`, checked against their
    /// digest.
    ///
    /// # Errors
    ///
    /// [`VersionStoreError::NotFound`], [`VersionStoreError::Corrupt`] or
    /// [`VersionStoreError::TooLarge`].
    pub fn load(&self, doc_id: &str, seq: u64) -> Result<Vec<u8>, VersionStoreError> {
        let stored = self
            .docs
            .get(doc_id)
            .and_then(|list| list.iter().find(|s| s.info.meta.seq == seq))
            .ok_or(VersionStoreError::NotFound)?;
        let bytes = versions::restore(&stored.snapshot).map_err(|e| match e {
            versions::VersionError::TooLarge => VersionStoreError::TooLarge,
            _ => VersionStoreError::Corrupt,
        })?;
        if digest(&bytes) != stored.info.digest {
            return Err(VersionStoreError::Corrupt);
        }
        Ok(bytes)
    }

    /// Gives version `seq` of `doc_id` the name `name`, or takes it away.
    ///
    /// # Errors
    ///
    /// [`VersionStoreError::NotFound`] or [`VersionStoreError::BadName`].
    pub fn rename(
        &mut self,
        doc_id: &str,
        seq: u64,
        name: Option<&str>,
    ) -> Result<(), VersionStoreError> {
        if name.is_some_and(|n| !name_ok(n)) {
            return Err(VersionStoreError::BadName);
        }
        let stored = self
            .docs
            .get_mut(doc_id)
            .and_then(|list| list.iter_mut().find(|s| s.info.meta.seq == seq))
            .ok_or(VersionStoreError::NotFound)?;
        stored.info.meta.name = name.map(str::to_owned);
        self.revision += 1;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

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
            store.record(ID, b"a", Some("a\nb"), true, Summary::default(), 0),
            Err(VersionStoreError::BadName)
        );
    }

    #[test]
    fn a_changed_snapshot_is_corrupt() {
        let mut store = VersionStore::session();
        let seq = store
            .record(ID, b"contenuto", None, false, Summary::default(), 0)
            .unwrap();
        let stored = store.docs.get_mut(ID).unwrap().first_mut().unwrap();
        stored.info.digest[0] ^= 1;
        assert_eq!(store.load(ID, seq), Err(VersionStoreError::Corrupt));
    }
}
