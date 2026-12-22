// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fonts of the user, kept by digest (ADR 0021, point 6).
//!
//! - Desktop: the folder `fonts/` of the data folder of the app, one file per
//!   font named with [`FontDigest::to_hex`], never with a name that comes from
//!   a font or a URL, and `index.json` for the list «I miei caratteri»;
//! - browser: IndexedDB ([`super::browser`]);
//! - when neither works: the memory of the session, with a notice.
//!
//! What comes back from the cache is untrusted: its digest must be the one of
//! its name, checked before [`Font::from_bytes`] reads it, and an entry of the
//! index with a name, a key or a URL that the app does not write is left out.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ricuci_doc::FontRef;
#[cfg(not(target_arch = "wasm32"))]
use ricuci_text::MAX_FONT_BYTES;
use ricuci_text::catalog::{self, License, MAX_FAMILY_CHARS, SourceId};
use ricuci_text::{Category, Font, FontDigest, TextError};
use serde::{Deserialize, Serialize};

use super::FontProblem;
#[cfg(target_arch = "wasm32")]
use super::Waker;
#[cfg(target_arch = "wasm32")]
use super::browser::{self, BrowserEvent};

/// Name of the index file.
#[cfg(not(target_arch = "wasm32"))]
const INDEX_NAME: &str = "index.json";

/// Largest index file read, in bytes.
#[cfg(not(target_arch = "wasm32"))]
const MAX_INDEX_BYTES: usize = 16 * 1024 * 1024;

/// A font of the user, as the index describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedFont {
    /// How a text refers to it: always [`FontRef::Library`] or
    /// [`FontRef::Local`].
    pub reference: FontRef,
    /// Kind of typeface, when the library gives it.
    pub category: Option<Category>,
    /// Licence, for a font of a library.
    pub license: Option<License>,
}

impl CachedFont {
    /// SHA-256 of the file; `None` for a built-in font, which is never cached.
    #[must_use]
    pub const fn digest(&self) -> Option<FontDigest> {
        digest_of(&self.reference)
    }

    /// Family name.
    #[must_use]
    pub fn family(&self) -> &str {
        match &self.reference {
            FontRef::Builtin(_) => "",
            FontRef::Library { family, .. } | FontRef::Local { family, .. } => family,
        }
    }

    /// `font` with the family and the kind of this description.
    fn describe(&self, font: Font) -> Font {
        let mut info = font.info().clone();
        self.family().clone_into(&mut info.family);
        if self.category.is_some() {
            info.category = self.category;
        }
        font.with_info(info)
    }

    /// The saved form; `None` for a built-in font.
    pub(super) fn to_saved(&self) -> Option<SavedFont> {
        let (library, digest) = match &self.reference {
            FontRef::Builtin(_) => return None,
            FontRef::Library {
                source,
                key,
                url,
                digest,
                ..
            } => {
                let library = SavedLibrary {
                    source: source.id().to_owned(),
                    key: key.clone(),
                    url: url.clone(),
                };
                (Some(library), digest)
            }
            FontRef::Local { digest, .. } => (None, digest),
        };
        Some(SavedFont {
            sha256: digest.to_hex(),
            family: self.family().to_owned(),
            library,
            category: self.category.map(|c| category_id(c).to_owned()),
            license: self.license.map(|l| l.spdx().to_owned()),
        })
    }

    /// `None` for a digest or a library that does not read, a family over
    /// [`MAX_FAMILY_CHARS`], or a key and a URL that
    /// [`catalog::library_file`] refuses.
    pub(super) fn from_saved(saved: SavedFont) -> Option<Self> {
        let family = saved.family;
        if family.chars().nth(MAX_FAMILY_CHARS).is_some() {
            return None;
        }
        let digest = FontDigest::from_hex(&saved.sha256)?;
        let reference = match saved.library {
            None => FontRef::Local { family, digest },
            Some(library) => {
                let source = SourceId::from_id(&library.source)?;
                let file = catalog::library_file(source, &library.key, &library.url).ok()?;
                FontRef::Library {
                    source,
                    key: library.key,
                    family,
                    url: file.url,
                    digest,
                }
            }
        };
        Some(Self {
            reference,
            category: saved.category.and_then(|id| {
                Category::ALL
                    .into_iter()
                    .find(|category| category_id(*category) == id)
            }),
            license: saved.license.as_deref().and_then(License::from_spdx),
        })
    }
}

/// A font in the saved index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SavedFont {
    sha256: String,
    family: String,
    /// Missing for a font of the user's computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    library: Option<SavedLibrary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    license: Option<String>,
}

/// Where a library font comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SavedLibrary {
    source: String,
    key: String,
    url: String,
}

/// `family` within the limit of the index.
pub(super) fn clip_family(family: &str) -> String {
    family.chars().take(MAX_FAMILY_CHARS).collect()
}

/// Reads with `read` the bytes of the font `digest`, only when they are the
/// ones of that digest: other bytes never reach the font reader.
///
/// # Errors
///
/// [`FontProblem::Integrity`] for other bytes, or the problem of `read`.
pub(super) fn read_checked(
    digest: FontDigest,
    bytes: Vec<u8>,
    read: impl FnOnce(Arc<[u8]>) -> Result<Font, TextError>,
) -> Result<Font, FontProblem> {
    if FontDigest::of(&bytes) != digest {
        return Err(FontProblem::Integrity);
    }
    read(Arc::from(bytes)).map_err(|e| FontProblem::of_font(&e))
}

/// The digest a reference asks for; `None` for a built-in font.
#[must_use]
pub const fn digest_of(font: &FontRef) -> Option<FontDigest> {
    match font {
        FontRef::Builtin(_) => None,
        FontRef::Library { digest, .. } | FontRef::Local { digest, .. } => Some(*digest),
    }
}

const fn category_id(category: Category) -> &'static str {
    match category {
        Category::Sans => "sans",
        Category::Serif => "serif",
        Category::Handwriting => "handwriting",
        Category::Display => "display",
        Category::Monospace => "monospace",
    }
}

/// Where the files are.
#[derive(Debug)]
enum Backend {
    /// Only the memory of the session.
    Session,
    #[cfg(not(target_arch = "wasm32"))]
    Folder(PathBuf),
    #[cfg(target_arch = "wasm32")]
    Browser(browser::Database),
}

/// Answer of [`FontCache::load`].
#[derive(Debug, Clone)]
pub enum Lookup {
    /// The font, checked.
    Found(Font),
    /// Not in the cache, or discarded because its content does not match.
    Missing,
    /// The browser is reading it: [`FontCache::get`] has it after a
    /// [`FontCache::poll`], unless it turns out to be missing.
    Pending,
}

/// The fonts of the user.
#[derive(Debug)]
pub struct FontCache {
    backend: Backend,
    /// The fonts read or added in this session.
    memory: BTreeMap<FontDigest, Font>,
    list: Vec<CachedFont>,
    /// The saved index was read (or, in the browser, asked for).
    listed: bool,
    pending: BTreeSet<FontDigest>,
    /// A font could not be saved: it lasts until the app closes.
    session_only: bool,
}

impl FontCache {
    /// The cache of the platform. No file is read before the first use.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn platform() -> Self {
        Self::with_backend(data_dir().map_or(Backend::Session, |folder| {
            Backend::Folder(folder.join("fonts"))
        }))
    }

    /// The cache of the browser. `waker` asks for a frame when an answer of
    /// the database arrives.
    #[cfg(target_arch = "wasm32")]
    #[must_use]
    pub fn platform(waker: Waker) -> Self {
        Self::with_backend(Backend::Browser(browser::Database::new(waker)))
    }

    /// A cache in `folder` (tests).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn in_folder(folder: &Path) -> Self {
        Self::with_backend(Backend::Folder(folder.to_path_buf()))
    }

    /// A cache in the memory of the session only.
    #[must_use]
    pub fn session() -> Self {
        Self::with_backend(Backend::Session)
    }

    fn with_backend(backend: Backend) -> Self {
        Self {
            backend,
            memory: BTreeMap::new(),
            list: Vec::new(),
            listed: false,
            pending: BTreeSet::new(),
            session_only: false,
        }
    }

    /// `true` when a font of this session could not be saved.
    #[must_use]
    pub const fn session_only(&self) -> bool {
        self.session_only
    }

    /// The fonts of the user, by family.
    pub fn list(&mut self) -> &[CachedFont] {
        if !self.listed {
            self.listed = true;
            match &self.backend {
                Backend::Session => {}
                #[cfg(not(target_arch = "wasm32"))]
                Backend::Folder(folder) => {
                    for entry in read_index(folder) {
                        upsert(&mut self.list, entry);
                    }
                }
                #[cfg(target_arch = "wasm32")]
                Backend::Browser(database) => database.read_index(),
            }
        }
        &self.list
    }

    /// The description of the font `digest`, when the index has one.
    pub fn entry(&mut self, digest: &FontDigest) -> Option<&CachedFont> {
        self.list().iter().find(|e| e.digest() == Some(*digest))
    }

    /// The fonts read or added in this session.
    pub fn loaded(&self) -> impl Iterator<Item = &Font> {
        self.memory.values()
    }

    /// A font read or added in this session.
    #[must_use]
    pub fn get(&self, digest: &FontDigest) -> Option<&Font> {
        self.memory.get(digest)
    }

    /// Whether the browser is still reading the font.
    #[must_use]
    pub fn is_pending(&self, digest: &FontDigest) -> bool {
        self.pending.contains(digest)
    }

    /// Adds `font`, already checked, with its description. When it cannot be
    /// saved it stays in memory and [`Self::session_only`] says so.
    pub fn store(&mut self, entry: CachedFont, font: Font) {
        if entry.digest() != Some(font.digest()) {
            return;
        }
        let _ = self.list();
        let font = entry.describe(font);
        match &self.backend {
            Backend::Session => self.session_only = true,
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Folder(folder) => {
                if save_font(folder, &entry, &font).is_err() {
                    self.session_only = true;
                }
            }
            #[cfg(target_arch = "wasm32")]
            Backend::Browser(database) => database.put(&entry, &font),
        }
        self.memory.insert(font.digest(), font);
        upsert(&mut self.list, entry);
    }

    /// Looks for the font with this digest: in memory, then in the files.
    pub fn load(&mut self, digest: FontDigest) -> Lookup {
        if let Some(font) = self.memory.get(&digest) {
            return Lookup::Found(font.clone());
        }
        match &self.backend {
            Backend::Session => Lookup::Missing,
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Folder(folder) => {
                let Ok(bytes) = read_capped(&folder.join(digest.to_hex()), MAX_FONT_BYTES) else {
                    return Lookup::Missing;
                };
                match self.accept(digest, bytes) {
                    Some(font) => Lookup::Found(font),
                    None => Lookup::Missing,
                }
            }
            #[cfg(target_arch = "wasm32")]
            Backend::Browser(database) => {
                if self.pending.insert(digest) {
                    database.get(digest);
                }
                Lookup::Pending
            }
        }
    }

    /// Takes the answers of the browser database; nothing to do elsewhere.
    pub fn poll(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            let events = match &self.backend {
                Backend::Browser(database) => database.poll(),
                Backend::Session => Vec::new(),
            };
            for event in events {
                match event {
                    BrowserEvent::Index(entries) => {
                        for entry in entries {
                            // A font added meanwhile is newer than the index.
                            if !self.list.iter().any(|e| e.digest() == entry.digest()) {
                                upsert(&mut self.list, entry);
                            }
                        }
                    }
                    BrowserEvent::Font { digest, bytes } => {
                        self.pending.remove(&digest);
                        if let Some(bytes) = bytes {
                            let _ = self.accept(digest, bytes);
                        }
                    }
                    BrowserEvent::NotSaved => self.session_only = true,
                }
            }
        }
    }

    /// Checks the bytes of a cached file; discards the file when they are not
    /// the font of its name.
    fn accept(&mut self, digest: FontDigest, bytes: Vec<u8>) -> Option<Font> {
        let Ok(font) = read_checked(digest, bytes, Font::from_bytes) else {
            self.discard(digest);
            return None;
        };
        let font = match self.entry(&digest) {
            Some(entry) => entry.describe(font),
            None => font,
        };
        self.memory.insert(digest, font.clone());
        Some(font)
    }

    fn discard(&mut self, digest: FontDigest) {
        let _ = self.list();
        self.list.retain(|e| e.digest() != Some(digest));
        match &self.backend {
            Backend::Session => {}
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Folder(folder) => {
                let _ = std::fs::remove_file(folder.join(digest.to_hex()));
                let mut entries = read_index(folder);
                entries.retain(|e| e.digest() != Some(digest));
                let _ = write_index(folder, &entries);
            }
            #[cfg(target_arch = "wasm32")]
            Backend::Browser(database) => database.delete(digest),
        }
    }
}

/// Adds or replaces the entry with the same digest, in family order.
fn upsert(list: &mut Vec<CachedFont>, entry: CachedFont) {
    list.retain(|e| e.digest() != entry.digest());
    let key = |e: &CachedFont| (crate::palette::normalize(e.family()), e.digest());
    let at = list.partition_point(|e| key(e) <= key(&entry));
    list.insert(at, entry);
}

/// The data folder of the app; `None` when the system does not give one.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn data_dir() -> Option<PathBuf> {
    // The XDG rules ask to ignore a relative path; the others are absolute.
    let folder = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(target_os = "windows") {
        folder("APPDATA").map(|p| p.join("Ricuci Studio"))
    } else if cfg!(target_os = "macos") {
        folder("HOME").map(|p| p.join("Library/Application Support/Ricuci Studio"))
    } else {
        folder("XDG_DATA_HOME")
            .or_else(|| folder("HOME").map(|p| p.join(".local/share")))
            .map(|p| p.join("ricuci-studio"))
    }
}

/// Reads a regular file of at most `cap` bytes. The size comes from the open
/// handle and is checked again on what is read.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_capped(path: &Path, cap: usize) -> Result<Vec<u8>, ReadProblem> {
    use std::io::Read as _;

    let file = std::fs::File::open(path).map_err(|_| ReadProblem::Unreadable)?;
    let metadata = file.metadata().map_err(|_| ReadProblem::Unreadable)?;
    if !metadata.is_file() {
        return Err(ReadProblem::Unreadable);
    }
    let limit = cap as u64;
    if metadata.len() > limit {
        return Err(ReadProblem::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ReadProblem::Unreadable)?;
    if bytes.len() > cap {
        return Err(ReadProblem::TooLarge);
    }
    Ok(bytes)
}

/// Why [`read_capped`] gave nothing.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadProblem {
    /// Over the cap.
    TooLarge,
    /// Not a file, or the disk refused.
    Unreadable,
}

#[cfg(not(target_arch = "wasm32"))]
fn save_font(
    folder: &Path,
    entry: &CachedFont,
    font: &Font,
) -> Result<(), crate::files::FileError> {
    use crate::files::{FileError, write_atomic};

    std::fs::create_dir_all(folder).map_err(|_| FileError::DiskWrite)?;
    write_atomic(&folder.join(font.digest().to_hex()), font.bytes())?;
    // Read again: another window of the app may have added a font.
    let mut entries = read_index(folder);
    upsert(&mut entries, entry.clone());
    write_index(folder, &entries)
}

/// The index of `folder`; empty when it is missing or damaged. A font that is
/// not in the index is still found by its digest.
#[cfg(not(target_arch = "wasm32"))]
fn read_index(folder: &Path) -> Vec<CachedFont> {
    read_capped(&folder.join(INDEX_NAME), MAX_INDEX_BYTES)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<SavedFont>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(CachedFont::from_saved)
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn write_index(folder: &Path, entries: &[CachedFont]) -> Result<(), crate::files::FileError> {
    let saved: Vec<SavedFont> = entries.iter().filter_map(CachedFont::to_saved).collect();
    let text = serde_json::to_vec(&saved).map_err(|_| crate::files::FileError::DiskWrite)?;
    crate::files::write_atomic(&folder.join(INDEX_NAME), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> CachedFont {
        CachedFont {
            reference: FontRef::Library {
                source: SourceId::Fontsource,
                key: "caveat".into(),
                family: "Caveat \"è\"".into(),
                url: "https://cdn.jsdelivr.net/fontsource/fonts/caveat@5.2.8/latin-400-normal.ttf"
                    .into(),
                digest: FontDigest::of(b"a"),
            },
            category: Some(Category::Handwriting),
            license: Some(License::Ofl11),
        }
    }

    #[test]
    fn an_index_entry_round_trips() {
        let local = CachedFont {
            reference: FontRef::Local {
                family: "Mio".into(),
                digest: FontDigest::of(b"b"),
            },
            category: None,
            license: None,
        };
        for entry in [library(), local] {
            let text = serde_json::to_string(&entry.to_saved().unwrap()).unwrap();
            let saved = serde_json::from_str(&text).unwrap();
            assert_eq!(CachedFont::from_saved(saved), Some(entry));
        }
    }

    #[test]
    fn a_digest_or_a_library_that_does_not_read_is_left_out() {
        let mut saved = library().to_saved().unwrap();
        saved.sha256 = "../../evil".into();
        assert_eq!(CachedFont::from_saved(saved), None);
        let mut saved = library().to_saved().unwrap();
        saved.library.as_mut().unwrap().source = "other".into();
        assert_eq!(CachedFont::from_saved(saved), None);
    }

    #[test]
    fn an_index_entry_out_of_the_limits_is_left_out() {
        let with = |change: &dyn Fn(&mut SavedFont)| {
            let mut saved = library().to_saved().unwrap();
            change(&mut saved);
            CachedFont::from_saved(saved)
        };
        assert!(with(&|s| s.family = "è".repeat(MAX_FAMILY_CHARS)).is_some());
        assert_eq!(with(&|s| s.family = "è".repeat(MAX_FAMILY_CHARS + 1)), None);
        assert_eq!(with(&|s| s.family = "a".repeat(1_000_000)), None);
        assert_eq!(
            with(&|s| {
                s.library = None;
                s.family = "a".repeat(1_000_000);
            }),
            None
        );
        assert_eq!(
            with(&|s| s.library.as_mut().unwrap().key = "a".repeat(201)),
            None
        );
        for url in [
            "https://cdn.jsdelivr.net/gh/attacker/repo@1.0.0/x.ttf",
            "https://cdn.jsdelivr.net/fontsource/fonts/caveat@5.2.8/latin-400-normal.ttf?a",
            "https://evil.example/x.ttf",
            "",
        ] {
            let entry = with(&|s| s.library.as_mut().unwrap().url = url.into());
            assert_eq!(entry, None, "{url}");
        }
    }

    #[test]
    fn bytes_with_another_digest_never_reach_the_font_reader() {
        let reads = std::cell::Cell::new(0);
        let read = |bytes: Arc<[u8]>| {
            reads.set(reads.get() + 1);
            Font::from_bytes(bytes)
        };
        let good = ricuci_doc::BuiltinFont::Caveat.bytes().to_vec();
        let digest = FontDigest::of(&good);
        let mut bad = good.clone();
        bad[100] ^= 1;
        for bytes in [bad, b"not a font".to_vec(), Vec::new()] {
            assert_eq!(
                read_checked(digest, bytes, read).err(),
                Some(FontProblem::Integrity)
            );
        }
        assert_eq!(reads.get(), 0);
        assert!(read_checked(digest, good, read).is_ok());
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn the_data_folder_is_absolute() {
        if let Some(folder) = data_dir() {
            assert!(folder.is_absolute());
        }
    }
}
