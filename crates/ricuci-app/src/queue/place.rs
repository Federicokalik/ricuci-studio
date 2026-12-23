// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the queue is kept: the desktop folder or the browser's IndexedDB.

/// Largest `.ric` copy read, bytes.
pub(super) const MAX_FILE_BYTES: usize = ricuci_doc::native::MAX_FILE_BYTES;

/// What reads from the saved archive.
#[cfg(not(target_arch = "wasm32"))]
pub(super) enum ArchiveRead {
    /// No archive yet.
    Nothing,
    /// Its text, within [`MAX_QUEUE_BYTES`].
    Text(String),
    /// Something that is not a valid archive text.
    Unreadable,
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use std::path::PathBuf;

    use super::{ArchiveRead, MAX_FILE_BYTES};
    use crate::queue::MAX_QUEUE_BYTES;

    /// Name of the archive in the queue folder.
    pub(super) const FILE_NAME: &str = "queue.json";
    /// Name a broken archive gets.
    pub(super) const BAD_FILE_NAME: &str = "queue.json.bad";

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

    impl Place {
        pub(crate) fn in_folder(folder: &std::path::Path) -> Self {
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

        pub(crate) fn read_archive(&self) -> ArchiveRead {
            let Self::Folder(folder) = self else {
                return ArchiveRead::Nothing;
            };
            let path = folder.join(FILE_NAME);
            match std::fs::metadata(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return ArchiveRead::Nothing;
                }
                Ok(meta) if meta.is_file() && meta.len() <= MAX_QUEUE_BYTES as u64 => {}
                _ => return ArchiveRead::Unreadable,
            }
            match std::fs::read(&path) {
                Ok(bytes) if bytes.len() <= MAX_QUEUE_BYTES => {
                    String::from_utf8(bytes).map_or(ArchiveRead::Unreadable, ArchiveRead::Text)
                }
                _ => ArchiveRead::Unreadable,
            }
        }

        /// Keeps what does not read under `queue.json.bad`.
        pub(crate) fn set_aside_archive(&self) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            let from = folder.join(FILE_NAME);
            let to = folder.join(BAD_FILE_NAME);
            let _ = std::fs::remove_file(&to);
            std::fs::rename(&from, &to).is_ok() || !from.exists()
        }

        pub(crate) fn write_archive(&self, text: &str) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            std::fs::create_dir_all(folder).is_ok()
                && crate::files::write_atomic(&folder.join(FILE_NAME), text.as_bytes()).is_ok()
        }

        pub(crate) fn write_copy(&self, job: u64, bytes: &[u8]) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            std::fs::create_dir_all(folder).is_ok()
                && crate::files::write_atomic(&folder.join(format!("{job}.ric")), bytes).is_ok()
        }

        pub(crate) fn remove_copy(&self, job: u64) -> bool {
            let Self::Folder(folder) = self else {
                return true;
            };
            match std::fs::remove_file(folder.join(format!("{job}.ric"))) {
                Ok(()) => true,
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            }
        }

        pub(crate) fn read_copy(&self, job: u64) -> Option<Vec<u8>> {
            let Self::Folder(folder) = self else {
                return None;
            };
            let path = folder.join(format!("{job}.ric"));
            let meta = std::fs::metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES as u64 {
                return None;
            }
            std::fs::read(&path)
                .ok()
                .filter(|bytes| bytes.len() <= MAX_FILE_BYTES)
        }

        pub(crate) fn copy_exists(&self, job: u64) -> bool {
            let Self::Folder(folder) = self else {
                return false;
            };
            std::fs::metadata(folder.join(format!("{job}.ric")))
                .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_FILE_BYTES as u64)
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
pub(crate) use desktop::Place;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::Place;
