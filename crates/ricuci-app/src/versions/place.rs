// SPDX-License-Identifier: AGPL-3.0-or-later

//! The document folders of the version history on the desktop: `<data
//! folder>/versioni/<id>/` with `index.json` and one `<seq>.rvs` per version.
//!
//! Two windows: an empty `versions.lock` file in the folder of the document
//! makes «read, compare, write» one step, with a short wait like the queue
//! (`queue.lock`). The lock file stays in the folder.

use std::fs::{File, TryLockError};
use std::io::{Error, ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::index::{MAX_INDEX_BYTES, MAX_SNAPSHOT_BYTES};

/// Name of the index in the document folder.
const INDEX_FILE: &str = "index.json";
/// First name a broken index gets.
const BAD_FILE: &str = "index.json.bad";
/// Empty file whose lock makes «read, compare, write» one step between two
/// windows. It stays in the folder.
const LOCK_FILE: &str = "versions.lock";
/// Tries for the lock, one every [`LOCK_PAUSE`]: another window holds it for
/// one save only.
const LOCK_TRIES: u32 = 40;
const LOCK_PAUSE: Duration = Duration::from_millis(10);
/// Largest number of broken indexes put aside: ten in all.
const MAX_BAD: u32 = 9;

/// What reads from the saved index.
pub(super) enum IndexRead {
    /// No index yet.
    Nothing,
    /// The text of the index.
    Data(Vec<u8>),
    /// It was read and it is not an index.
    Invalid,
    /// The disk did not let it be read.
    Failed,
}

/// Name number `n` of a broken index: `index.json.bad`, `.bad.1`, …
fn bad_name(n: u32) -> String {
    if n == 0 {
        BAD_FILE.to_owned()
    } else {
        format!("{BAD_FILE}.{n}")
    }
}

/// Folder of the document `doc_id` under `root`; the id must already be valid
/// (`ricuci_doc::is_document_id`).
pub(super) fn doc_folder(root: &Path, doc_id: &str) -> PathBuf {
    root.join(doc_id)
}

/// Reads a regular file of at most `cap` bytes from one handle; `Ok(None)`
/// when it is larger.
pub(super) fn read_capped(path: &Path, cap: usize) -> std::io::Result<Option<Vec<u8>>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Error::from(ErrorKind::InvalidInput));
    }
    if metadata.len() > cap as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(cap));
    file.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() <= cap).then_some(bytes))
}

/// Reads `index.json` of the document folder. A missing folder or file is
/// [`IndexRead::Nothing`]; a file larger than [`MAX_INDEX_BYTES`] is invalid.
pub(super) fn read_index(folder: &Path) -> IndexRead {
    match read_capped(&folder.join(INDEX_FILE), MAX_INDEX_BYTES) {
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            IndexRead::Nothing
        }
        Err(_) => IndexRead::Failed,
        Ok(None) => IndexRead::Invalid,
        Ok(Some(bytes)) => IndexRead::Data(bytes),
    }
}

/// Locks the document folder, creating it first. `Ok(None)` where the file
/// system has no locks at all: the rewrite of the whole index still keeps
/// every version file, and the last writer of the index wins.
pub(super) fn lock(folder: &Path) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(folder)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK_FILE))?;
    for _ in 0..LOCK_TRIES {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) => std::thread::sleep(LOCK_PAUSE),
            Err(TryLockError::Error(error)) if error.kind() == ErrorKind::Unsupported => {
                return Ok(None);
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    Err(Error::from(ErrorKind::WouldBlock))
}

/// Keeps a broken `index.json` under another name: the first free one, or
/// the one of the oldest file when all ten are taken. The caller holds the
/// lock.
pub(super) fn set_aside_index(folder: &Path) -> bool {
    let mut oldest: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut free = None;
    for n in 0..=MAX_BAD {
        let path = folder.join(bad_name(n));
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                free = Some(path);
                break;
            }
            Ok(metadata) if metadata.is_file() => {
                let time = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
                if oldest.as_ref().is_none_or(|(old, _)| time < *old) {
                    oldest = Some((time, path));
                }
            }
            // Not one of ours: it stays.
            _ => {}
        }
    }
    free.or(oldest.map(|(_, path)| path))
        .is_some_and(|path| std::fs::rename(folder.join(INDEX_FILE), path).is_ok())
}

/// Writes the index atomically.
pub(super) fn write_index(folder: &Path, text: &str) -> bool {
    std::fs::create_dir_all(folder).is_ok()
        && crate::files::write_atomic(&folder.join(INDEX_FILE), text.as_bytes()).is_ok()
}

/// Name of the snapshot file of version `seq`: `<seq>.rvs`.
fn snapshot_name(seq: u64) -> String {
    format!("{seq}.rvs")
}

/// Writes the snapshot file of version `seq` atomically.
pub(super) fn write_snapshot(folder: &Path, seq: u64, bytes: &[u8]) -> bool {
    crate::files::write_atomic(&folder.join(snapshot_name(seq)), bytes).is_ok()
}

/// Reads the snapshot file of version `seq`, which must be exactly `len`
/// bytes; `None` when it is missing, unreadable or another size.
pub(super) fn read_snapshot(folder: &Path, seq: u64, len: u64) -> Option<Vec<u8>> {
    let len = usize::try_from(len)
        .ok()
        .filter(|len| *len <= MAX_SNAPSHOT_BYTES)?;
    let bytes = read_capped(&folder.join(snapshot_name(seq)), len).ok()??;
    (bytes.len() == len).then_some(bytes)
}

/// Deletes the snapshot file of version `seq` of the document folder: only a
/// regular file whose name is exactly `<number>.rvs`.
pub(super) fn remove_snapshot(folder: &Path, seq: u64) {
    let path = folder.join(snapshot_name(seq));
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_names_are_numbers_only() {
        assert_eq!(snapshot_name(1), "1.rvs");
        assert_eq!(snapshot_name(42), "42.rvs");
    }
}
