// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the queue is kept: the desktop folder or the browser's IndexedDB.

/// Largest `.ric` copy read, bytes.
pub(super) const MAX_FILE_BYTES: usize = ricuci_doc::native::MAX_FILE_BYTES;

/// Largest number of what is put aside: ten in all.
const MAX_BAD: u32 = 9;

/// Name number `n` of what is put aside: `base`, `base.1`, …
fn numbered(base: &str, n: u32) -> String {
    if n == 0 {
        base.to_owned()
    } else {
        format!("{base}.{n}")
    }
}

/// The names of what is put aside, in the order they are used.
pub(super) fn bad_names(base: &str) -> impl Iterator<Item = String> {
    (0..=MAX_BAD).map(move |n| numbered(base, n))
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use std::fs::{File, TryLockError};
    use std::io::{Error, ErrorKind, Read as _, Write as _};
    use std::path::{Path, PathBuf};

    use super::MAX_FILE_BYTES;
    use crate::queue::MAX_QUEUE_BYTES;
    use crate::queue::archive::{self, MAX_ID, StoreData};

    /// Name of the archive in the queue folder.
    const FILE_NAME: &str = "queue.json";
    /// First name a broken archive gets, see [`super::bad_names`].
    const BAD_FILE_NAME: &str = "queue.json.bad";
    /// Empty file whose lock makes «read, compare, write» one step between
    /// two windows. It stays in the folder.
    const LOCK_FILE_NAME: &str = "queue.lock";
    /// Tries for the lock, one every [`LOCK_PAUSE`]: another window holds it
    /// for one save only.
    const LOCK_TRIES: u32 = 40;
    const LOCK_PAUSE: std::time::Duration = std::time::Duration::from_millis(10);

    /// What reads from the saved archive.
    pub(crate) enum ArchiveRead {
        /// No archive yet.
        Nothing,
        /// A valid archive and the SHA-256 of its text.
        Data(StoreData, [u8; 32]),
        /// It was read and it is not an archive.
        Invalid,
        /// The disk did not let it be read: it may be a good archive.
        Failed,
    }

    /// How a new copy went.
    pub(crate) enum NewCopy {
        /// Written.
        Written,
        /// The id has a copy already: it was not touched.
        Taken,
        /// The disk refused.
        Failed,
    }

    /// Where the store is kept.
    #[derive(Debug, Default)]
    pub(crate) enum Place {
        /// Not decided yet: the data folder is looked up on first use.
        #[default]
        Platform,
        /// Only until the app closes.
        Session,
        /// The queue folder in the data folder.
        Folder(PathBuf),
    }

    /// The bytes of the file at `path`, read from one handle; `None` past
    /// `cap`.
    pub(crate) fn read_capped(path: &Path, cap: usize) -> std::io::Result<Option<Vec<u8>>> {
        let file = File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(Error::from(ErrorKind::InvalidInput));
        }
        let mut bytes = Vec::new();
        file.take(cap as u64 + 1).read_to_end(&mut bytes)?;
        Ok((bytes.len() <= cap).then_some(bytes))
    }

    /// The job of a copy named `<id>.ric`, exactly as the store writes it.
    fn copy_id(name: &str) -> Option<u64> {
        let id: u64 = name.strip_suffix(".ric")?.parse().ok()?;
        ((1..=MAX_ID).contains(&id) && name == format!("{id}.ric")).then_some(id)
    }

    impl Place {
        pub(crate) fn in_folder(folder: &Path) -> Self {
            Self::Folder(folder.to_path_buf())
        }

        pub(crate) fn is_session(&self) -> bool {
            matches!(self, Self::Session)
        }

        /// Finds the queue folder of the platform.
        pub(crate) fn resolve(&mut self) {
            if matches!(self, Self::Platform) {
                *self = crate::fonts_online::cache::data_dir()
                    .map_or(Self::Session, |dir| Self::Folder(dir.join("queue")));
            }
        }

        /// Keeps other windows out of the archive until the file is dropped.
        /// `Ok(None)` where there is nothing to lock or no lock at all (some
        /// network folders): the comparison before a write still holds.
        pub(crate) fn lock(&self) -> std::io::Result<Option<File>> {
            let Self::Folder(folder) = self else {
                return Ok(None);
            };
            let file = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(folder.join(LOCK_FILE_NAME))?;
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

        /// The archive is still the one of `seen`, without parsing it.
        pub(crate) fn archive_is(&self, seen: archive::Seen) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            match read_capped(&folder.join(FILE_NAME), MAX_QUEUE_BYTES) {
                Ok(Some(bytes)) => seen == Some(archive::fingerprint(&bytes)),
                Ok(None) => false,
                Err(error) => error.kind() == ErrorKind::NotFound && seen.is_none(),
            }
        }

        pub(crate) fn read_archive(&self) -> ArchiveRead {
            let Self::Folder(folder) = self else {
                return ArchiveRead::Nothing;
            };
            match read_capped(&folder.join(FILE_NAME), MAX_QUEUE_BYTES) {
                Err(error)
                    if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
                {
                    ArchiveRead::Nothing
                }
                Err(_) => ArchiveRead::Failed,
                Ok(bytes) => bytes
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|text| {
                        archive::decode(&text).map(|data| {
                            ArchiveRead::Data(data, archive::fingerprint(text.as_bytes()))
                        })
                    })
                    .unwrap_or(ArchiveRead::Invalid),
            }
        }

        /// Keeps what is not an archive under another name: the first free
        /// one, or the one of the oldest file when all ten are taken.
        pub(crate) fn set_aside_archive(&self) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            let mut oldest: Option<(std::time::SystemTime, PathBuf)> = None;
            let mut free = None;
            for name in super::bad_names(BAD_FILE_NAME) {
                let path = folder.join(name);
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
                .is_some_and(|path| std::fs::rename(folder.join(FILE_NAME), path).is_ok())
        }

        pub(crate) fn create_folder(&self) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            std::fs::create_dir_all(folder).is_ok()
        }

        pub(crate) fn write_archive(&self, text: &str) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            crate::files::write_atomic(&folder.join(FILE_NAME), text.as_bytes()).is_ok()
        }

        /// Writes the copy of a new job, never over an existing file.
        pub(crate) fn create_copy(&self, job: u64, bytes: &[u8]) -> NewCopy {
            let Self::Folder(folder) = self else {
                return NewCopy::Written;
            };
            let path = folder.join(format!("{job}.ric"));
            let mut file = match File::options().write(true).create_new(true).open(&path) {
                Ok(file) => file,
                // Windows answers «access denied» for a folder of that name.
                Err(_) if std::fs::symlink_metadata(&path).is_ok() => return NewCopy::Taken,
                Err(_) => return NewCopy::Failed,
            };
            let written = file.write_all(bytes).and_then(|()| file.sync_all());
            drop(file);
            if written.is_ok() {
                NewCopy::Written
            } else {
                // Created just above: ours.
                let _ = std::fs::remove_file(&path);
                NewCopy::Failed
            }
        }

        pub(crate) fn remove_copy(&self, job: u64) {
            if let Self::Folder(folder) = self {
                let _ = std::fs::remove_file(folder.join(format!("{job}.ric")));
            }
        }

        /// The file of the copy of `job`; `None` when there is no folder.
        pub(crate) fn copy_path(&self, job: u64) -> Option<PathBuf> {
            let Self::Folder(folder) = self else {
                return None;
            };
            Some(folder.join(format!("{job}.ric")))
        }

        pub(crate) fn copy_exists(&self, job: u64) -> bool {
            self.copy_path(job)
                .and_then(|path| std::fs::metadata(path).ok())
                .is_some_and(|meta| meta.is_file() && meta.len() <= MAX_FILE_BYTES as u64)
        }

        /// The jobs with a copy in the folder, in one pass.
        pub(crate) fn copy_ids(&self) -> Vec<u64> {
            let Self::Folder(folder) = self else {
                return Vec::new();
            };
            std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| copy_id(entry.file_name().to_str()?))
                .collect()
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    /// Where the store is kept.
    #[derive(Debug, Default)]
    pub(crate) enum Place {
        /// Not decided yet.
        #[default]
        Platform,
        /// Only until the page closes.
        Session,
        /// The IndexedDB database of the queue.
        Browser,
    }

    impl Place {
        pub(crate) fn is_session(&self) -> bool {
            matches!(self, Self::Session)
        }

        pub(crate) fn resolve(&mut self) {
            if matches!(self, Self::Platform) {
                *self = Self::Browser;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) use desktop::{ArchiveRead, NewCopy, Place, read_capped};
#[cfg(target_arch = "wasm32")]
pub(super) use web::Place;
