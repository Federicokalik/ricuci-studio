// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a small text store lives: a JSON file in the data folder on the
//! desktop, a key of `localStorage` in the browser, or memory only (a session,
//! for the interface tests). The same rules as the machines (ADR 0023,
//! point 2): the size is checked before reading, a text that does not read is
//! set aside under a numbered name and never overwritten, writes are atomic.

/// Most texts set aside, after the first.
const MAX_BAD: u32 = 9;

/// The names of one store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Names {
    /// File name in the data folder, for example `settings.json`.
    pub(crate) file: &'static str,
    /// Key of `localStorage`, for example `ricuci.settings`.
    pub(crate) key: &'static str,
    /// Largest text, bytes.
    pub(crate) max_bytes: usize,
}

/// Where the text is.
#[derive(Debug, Default)]
pub(crate) enum Place {
    /// Not resolved yet: the data folder or the browser.
    #[default]
    Platform,
    /// Memory only.
    Session,
    /// A folder on the desktop.
    #[cfg(not(target_arch = "wasm32"))]
    Folder(std::path::PathBuf),
    /// `localStorage` of the browser.
    #[cfg(target_arch = "wasm32")]
    Browser,
}

/// What a read finds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Content {
    /// No text yet.
    Nothing,
    /// The text.
    Text(String),
    /// A text that cannot be read: too large, not UTF-8, not a file.
    Unreadable,
}

fn numbered(base: &str, n: u32) -> String {
    if n == 0 {
        base.to_owned()
    } else {
        format!("{base}.{n}")
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Place {
    /// A folder chosen by the caller (tests).
    #[cfg(test)]
    pub(crate) fn in_folder(folder: &std::path::Path) -> Self {
        Self::Folder(folder.to_path_buf())
    }

    /// Finds the data folder; memory only when there is none.
    pub(crate) fn resolve(&mut self) {
        if matches!(self, Self::Platform) {
            *self = crate::fonts_online::cache::data_dir().map_or(Self::Session, Self::Folder);
        }
    }

    /// Reads the text.
    pub(crate) fn read(&self, names: Names) -> Content {
        let Self::Folder(folder) = self else {
            return Content::Nothing;
        };
        let path = folder.join(names.file);
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Content::Nothing,
            Ok(m) if m.is_file() && m.len() <= names.max_bytes as u64 => {}
            _ => return Content::Unreadable,
        }
        crate::files::read_path(&path)
            .ok()
            .filter(|bytes| bytes.len() <= names.max_bytes)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map_or(Content::Unreadable, Content::Text)
    }

    /// Keeps a text that does not read under another name: the first free
    /// one, or the one of the oldest text when none is free.
    pub(crate) fn set_aside(&self, names: Names) -> bool {
        let Self::Folder(folder) = self else {
            return true;
        };
        let bad = format!("{}.bad", names.file);
        let mut oldest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
        let mut free = None;
        for n in 0..=MAX_BAD {
            let path = folder.join(numbered(&bad, n));
            match std::fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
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
            .is_some_and(|path| std::fs::rename(folder.join(names.file), path).is_ok())
    }

    /// Writes the text atomically.
    pub(crate) fn write(&self, names: Names, text: &str) -> bool {
        let Self::Folder(folder) = self else {
            return true;
        };
        std::fs::create_dir_all(folder).is_ok()
            && crate::files::write_atomic(&folder.join(names.file), text.as_bytes()).is_ok()
    }
}

#[cfg(target_arch = "wasm32")]
impl Place {
    /// The browser.
    pub(crate) fn resolve(&mut self) {
        if matches!(self, Self::Platform) {
            *self = Self::Browser;
        }
    }

    /// Reads the text.
    pub(crate) fn read(&self, names: Names) -> Content {
        if !matches!(self, Self::Browser) {
            return Content::Nothing;
        }
        match local_storage().and_then(|s| s.get_item(names.key).ok().flatten()) {
            None => Content::Nothing,
            Some(text) if text.len() <= names.max_bytes => Content::Text(text),
            Some(_) => Content::Unreadable,
        }
    }

    /// Keeps a text that does not read under another key.
    pub(crate) fn set_aside(&self, names: Names) -> bool {
        if !matches!(self, Self::Browser) {
            return true;
        }
        let Some(storage) = local_storage() else {
            return false;
        };
        let Ok(Some(text)) = storage.get_item(names.key) else {
            return false;
        };
        let bad = format!("{}.bad", names.key);
        let key = |n| numbered(&bad, n);
        let target = (0..=MAX_BAD)
            .find(|n| matches!(storage.get_item(&key(*n)), Ok(None)))
            .map_or_else(
                || {
                    for n in 1..=MAX_BAD {
                        if let Ok(Some(old)) = storage.get_item(&key(n)) {
                            let _ = storage.set_item(&key(n - 1), &old);
                        }
                    }
                    key(MAX_BAD)
                },
                key,
            );
        // Remove first: the quota may not have room for two copies.
        if storage.remove_item(names.key).is_err() {
            return false;
        }
        if storage.set_item(&target, &text).is_ok() {
            return true;
        }
        let _ = storage.set_item(names.key, &text);
        false
    }

    /// Writes the text.
    pub(crate) fn write(&self, names: Names, text: &str) -> bool {
        !matches!(self, Self::Browser)
            || local_storage().is_some_and(|s| s.set_item(names.key, text).is_ok())
    }
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const NAMES: Names = Names {
        file: "prova.json",
        key: "ricuci.prova",
        max_bytes: 64,
    };

    fn folder(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ricuci-stored-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_text_is_written_read_and_set_aside() {
        let dir = folder("cycle");
        let place = Place::in_folder(&dir);
        assert_eq!(place.read(NAMES), Content::Nothing);
        assert!(place.write(NAMES, "{\"a\":1}"));
        assert_eq!(place.read(NAMES), Content::Text("{\"a\":1}".into()));
        std::fs::write(dir.join(NAMES.file), vec![b'x'; 65]).unwrap();
        assert_eq!(place.read(NAMES), Content::Unreadable, "too large");
        assert!(place.set_aside(NAMES));
        assert!(dir.join("prova.json.bad").is_file());
        assert_eq!(place.read(NAMES), Content::Nothing);
        std::fs::write(dir.join(NAMES.file), b"rotto").unwrap();
        assert!(place.set_aside(NAMES));
        assert!(dir.join("prova.json.bad.1").is_file(), "the first stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_touches_nothing() {
        let place = Place::Session;
        assert!(place.write(NAMES, "x"));
        assert_eq!(place.read(NAMES), Content::Nothing);
    }
}
