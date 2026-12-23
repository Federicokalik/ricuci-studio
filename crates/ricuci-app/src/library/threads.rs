// SPDX-License-Identifier: AGPL-3.0-or-later

//! Threads of the Library: the drawer, the shopping list, the catalogues the
//! user imports and the search index over all catalogues (ADR 0026).
//!
//! - Storage goes through [`crate::stored::Place`]: `threads.json` in the data
//!   folder on the desktop, `ricuci.library.threads` in the browser, memory
//!   only in a session.
//! - The saved text is untrusted: every entry is checked on its own; entries
//!   that do not read are kept as they are and written back, fields this
//!   version does not know stay at the top level, and a text that cannot be
//!   read is set aside (`threads.json.bad`, `.bad.1`, ...) and never
//!   overwritten.

use std::collections::HashSet;
use std::sync::OnceLock;

use ricuci_threads::{
    CATALOGS, CatalogView, MAX_USER_ENTRIES, MAX_USER_TEXT_BYTES, UserCatalog, UserEntry,
    parse_csv, parse_gpl,
};
use serde_json::{Map, Value};

use crate::stored::{Content, Names, Place};

use super::LibraryError;

/// Most threads in the drawer.
pub const MAX_DRAWER_THREADS: usize = 2000;
/// Most catalogues imported by the user.
pub const MAX_USER_CATALOGS: usize = 20;
/// Most items added by hand to the shopping list.
pub const MAX_SHOPPING_MANUAL: usize = 500;
/// Longest text of a shopping list item, bytes.
pub const MAX_SHOPPING_TEXT_BYTES: usize = 200;
/// Largest quantity kept for one owned thread.
pub const MAX_QUANTITY: u32 = 9999;
/// Longest catalogue id, code or name stored, bytes.
const MAX_FIELD_BYTES: usize = 512;
/// Largest saved threads store, bytes.
const MAX_STORE_BYTES: usize = 8 * 1024 * 1024;
/// Most unread entries of each kind kept as they are.
const MAX_KEPT: usize = 1000;

const NAMES: Names = Names {
    file: "threads.json",
    key: "ricuci.library.threads",
    max_bytes: MAX_STORE_BYTES,
};

/// A thread the user owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedThread {
    /// Catalogue id (shipped) or name (imported).
    pub catalog: String,
    /// Code in its catalogue; may be empty.
    pub code: String,
    /// Name of the colour; may be empty.
    pub name: String,
    /// Colour, `0xRRGGBB`.
    pub rgb: u32,
    /// Spools owned, at least one.
    pub quantity: u32,
    /// «Quasi finito»: it goes on the shopping list.
    pub almost_finished: bool,
}

impl OwnedThread {
    /// Whether this is the same thread as `(catalog, code, rgb)`.
    fn is(&self, catalog: &str, code: &str, rgb: u32) -> bool {
        self.catalog == catalog && self.code == code && self.rgb == rgb
    }
}

/// The key of an owned thread in the page state.
impl OwnedThread {
    /// Stable key of this owned thread in a page.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}\u{1f}{}\u{1f}{:06X}", self.catalog, self.code, self.rgb)
    }
}

/// One line of the shopping list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShoppingEntry {
    /// Text of the line.
    pub text: String,
    /// `true` for a thread marked «quasi finito».
    pub almost_finished: bool,
    /// Position in the manual list when added by hand.
    pub manual_index: Option<usize>,
}

/// A catalogue: one line shipped with the app or one imported by the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CatalogRef {
    /// Index into [`ricuci_threads::CATALOGS`].
    Shipped(usize),
    /// Index into [`super::Library::user_catalogs`].
    User(usize),
}

/// A thread found in a catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadHit {
    /// The catalogue.
    pub catalog: CatalogRef,
    /// Index of the thread in the catalogue.
    pub entry: usize,
}

/// What a search looks at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadFilter {
    /// One catalogue only; `None` searches all of them.
    pub catalog: Option<CatalogRef>,
    /// Only threads in the drawer.
    pub only_owned: bool,
}

/// The result of a search: the first hits shown and how many matched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResult {
    /// The first hits, in catalogue order.
    pub hits: Vec<ThreadHit>,
    /// Every matching thread.
    pub total: usize,
}

/// Information about a catalogue for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogInfo {
    /// Stable id (shipped) or name (imported).
    pub id: String,
    /// Brand (shipped) or name (imported).
    pub brand: String,
    /// Line; empty for imported catalogues.
    pub line: String,
    /// Number of threads.
    pub len: usize,
    /// Source project name, for shipped catalogues.
    pub source: Option<String>,
    /// Source address, for shipped catalogues.
    pub url: Option<String>,
    /// Licence expression, for shipped catalogues.
    pub licence: Option<String>,
}

/// A lower-case entry of the search index.
struct IndexedEntry {
    catalog: CatalogRef,
    entry: usize,
    code_lower: String,
    name_lower: String,
}

/// Lower-case code and name of every shipped and imported thread.
struct SearchIndex {
    entries: Vec<IndexedEntry>,
}

fn build_index(catalogs: &[UserCatalog]) -> SearchIndex {
    let mut entries = Vec::new();
    for (c, catalog) in CATALOGS.iter().enumerate() {
        for (i, thread) in catalog.entries.iter().enumerate() {
            entries.push(IndexedEntry {
                catalog: CatalogRef::Shipped(c),
                entry: i,
                code_lower: thread.code.to_lowercase(),
                name_lower: thread.name.to_lowercase(),
            });
        }
    }
    for (c, catalog) in catalogs.iter().enumerate() {
        for (i, thread) in catalog.entries.iter().enumerate() {
            entries.push(IndexedEntry {
                catalog: CatalogRef::User(c),
                entry: i,
                code_lower: thread.code.to_lowercase(),
                name_lower: thread.name.to_lowercase(),
            });
        }
    }
    SearchIndex { entries }
}

/// Everything read from the threads store, or the defaults.
#[derive(Default)]
struct StoreData {
    owned: Vec<OwnedThread>,
    manual: Vec<String>,
    catalogs: Vec<UserCatalog>,
    kept_owned: Vec<Value>,
    kept_shopping: Vec<Value>,
    kept_catalogs: Vec<Value>,
    extra: Map<String, Value>,
}

/// The threads of the Library and where they are kept.
pub(super) struct ThreadStore {
    place: Place,
    loaded: bool,
    /// The saved text could not be read and could not be set aside yet.
    unreadable: bool,
    owned: Vec<OwnedThread>,
    manual: Vec<String>,
    catalogs: Vec<UserCatalog>,
    kept_owned: Vec<Value>,
    kept_shopping: Vec<Value>,
    kept_catalogs: Vec<Value>,
    extra: Map<String, Value>,
    index: OnceLock<SearchIndex>,
}

impl std::fmt::Debug for ThreadStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThreadStore")
            .field("loaded", &self.loaded)
            .field("owned", &self.owned.len())
            .field("manual", &self.manual.len())
            .field("catalogs", &self.catalogs.len())
            .finish_non_exhaustive()
    }
}

impl ThreadStore {
    /// Memory only.
    pub(super) fn session() -> Self {
        Self {
            place: Place::Session,
            loaded: true,
            unreadable: false,
            owned: Vec::new(),
            manual: Vec::new(),
            catalogs: Vec::new(),
            kept_owned: Vec::new(),
            kept_shopping: Vec::new(),
            kept_catalogs: Vec::new(),
            extra: Map::new(),
            index: OnceLock::new(),
        }
    }

    /// `threads.json` in `folder`.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn in_folder(folder: &std::path::Path) -> Self {
        let mut store = Self {
            place: Place::Folder(folder.to_path_buf()),
            loaded: false,
            unreadable: false,
            owned: Vec::new(),
            manual: Vec::new(),
            catalogs: Vec::new(),
            kept_owned: Vec::new(),
            kept_shopping: Vec::new(),
            kept_catalogs: Vec::new(),
            extra: Map::new(),
            index: OnceLock::new(),
        };
        store.ensure_loaded();
        store
    }

    /// The platform place (the browser's `localStorage`).
    #[cfg(target_arch = "wasm32")]
    pub(super) fn platform() -> Self {
        let mut store = Self {
            place: Place::Platform,
            loaded: false,
            unreadable: false,
            owned: Vec::new(),
            manual: Vec::new(),
            catalogs: Vec::new(),
            kept_owned: Vec::new(),
            kept_shopping: Vec::new(),
            kept_catalogs: Vec::new(),
            extra: Map::new(),
            index: OnceLock::new(),
        };
        store.ensure_loaded();
        store
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.place.resolve();
        match self.place.read(NAMES) {
            Content::Nothing => {}
            Content::Text(text) => match decode(&text) {
                Some(data) => self.adopt(data),
                None => self.unreadable = !self.place.set_aside(NAMES),
            },
            Content::Unreadable => self.unreadable = !self.place.set_aside(NAMES),
        }
    }

    fn adopt(&mut self, data: StoreData) {
        self.owned = data.owned;
        self.manual = data.manual;
        self.catalogs = data.catalogs;
        self.kept_owned = data.kept_owned;
        self.kept_shopping = data.kept_shopping;
        self.kept_catalogs = data.kept_catalogs;
        self.extra = data.extra;
        self.index = OnceLock::new();
    }

    /// The drawer.
    pub(super) fn owned(&self) -> &[OwnedThread] {
        &self.owned
    }

    /// The catalogues imported by the user.
    pub(super) fn catalogs(&self) -> &[UserCatalog] {
        &self.catalogs
    }

    /// The colours of the owned threads, distinct, in drawer order.
    pub(super) fn owned_colors(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for owned in &self.owned {
            if !out.contains(&owned.rgb) {
                out.push(owned.rgb);
            }
        }
        out
    }

    /// The thread at `hit`, through the catalogue view.
    pub(super) fn entry(
        &self,
        catalog: CatalogRef,
        entry: usize,
    ) -> Option<ricuci_threads::EntryRef<'_>> {
        match catalog {
            CatalogRef::Shipped(i) => CATALOGS.get(i).and_then(|c| c.entry(entry)),
            CatalogRef::User(i) => self.catalogs.get(i).and_then(|c| c.entry(entry)),
        }
    }

    /// Information about `catalog`.
    pub(super) fn catalog_info(&self, catalog: CatalogRef) -> Option<CatalogInfo> {
        match catalog {
            CatalogRef::Shipped(i) => {
                let c = CATALOGS.get(i)?;
                Some(CatalogInfo {
                    id: c.id.to_owned(),
                    brand: c.brand.to_owned(),
                    line: c.line.to_owned(),
                    len: c.entries.len(),
                    source: Some(c.source.name.to_owned()),
                    url: Some(c.source.url.to_owned()),
                    licence: Some(c.source.licence.to_owned()),
                })
            }
            CatalogRef::User(i) => {
                let c = self.catalogs.get(i)?;
                Some(CatalogInfo {
                    id: c.name.clone(),
                    brand: c.name.clone(),
                    line: String::new(),
                    len: c.entries.len(),
                    source: None,
                    url: None,
                    licence: None,
                })
            }
        }
    }

    /// The id used to match owned threads to a catalogue.
    pub(super) fn catalog_id(&self, catalog: CatalogRef) -> Option<&str> {
        match catalog {
            CatalogRef::Shipped(i) => CATALOGS.get(i).map(|c| c.id),
            CatalogRef::User(i) => self.catalogs.get(i).map(|c| c.name.as_str()),
        }
    }

    /// Searches all threads; `query` matches code or name, case-insensitive.
    pub(super) fn search(&self, query: &str, filter: ThreadFilter, limit: usize) -> SearchResult {
        let index = self.index.get_or_init(|| build_index(&self.catalogs));
        let q = query.trim().to_lowercase();
        let owned: HashSet<String> = if filter.only_owned {
            self.owned
                .iter()
                .map(|o| format!("{}\u{1f}{}\u{1f}{:06X}", o.catalog, o.code, o.rgb))
                .collect()
        } else {
            HashSet::new()
        };
        let mut hits = Vec::new();
        let mut total = 0usize;
        for item in &index.entries {
            if let Some(only) = filter.catalog
                && item.catalog != only
            {
                continue;
            }
            if filter.only_owned
                && let (Some(id), Some(entry)) = (
                    self.catalog_id(item.catalog),
                    self.entry(item.catalog, item.entry),
                )
            {
                let key = format!("{id}\u{1f}{}\u{1f}{:06X}", entry.code, entry.rgb);
                if !owned.contains(&key) {
                    continue;
                }
            }
            if !q.is_empty() && !item.code_lower.contains(&q) && !item.name_lower.contains(&q) {
                continue;
            }
            total += 1;
            if hits.len() < limit {
                hits.push(ThreadHit {
                    catalog: item.catalog,
                    entry: item.entry,
                });
            }
        }
        SearchResult { hits, total }
    }

    /// Quantity of the owned thread, when present.
    pub(super) fn owned_quantity(&self, catalog: &str, code: &str, rgb: u32) -> Option<u32> {
        self.owned
            .iter()
            .find(|o| o.is(catalog, code, rgb))
            .map(|o| o.quantity)
    }

    /// The owned thread, when present.
    pub(super) fn owned_thread(&self, catalog: &str, code: &str, rgb: u32) -> Option<&OwnedThread> {
        self.owned.iter().find(|o| o.is(catalog, code, rgb))
    }

    /// Adds a thread to the drawer or keeps the one already there.
    pub(super) fn add_owned(
        &mut self,
        catalog: &str,
        code: &str,
        name: &str,
        rgb: u32,
    ) -> Result<(), LibraryError> {
        if catalog.trim().is_empty() || rgb > 0x00FF_FFFF {
            return Err(LibraryError::Invalid("thread"));
        }
        if !field_ok(catalog) || !field_ok(code) || !field_ok(name) {
            return Err(LibraryError::Invalid("thread"));
        }
        let mut owned = self.owned.clone();
        if let Some(existing) = owned.iter_mut().find(|o| o.is(catalog, code, rgb)) {
            if existing.quantity == 0 {
                existing.quantity = 1;
            }
        } else {
            if owned.len() >= MAX_DRAWER_THREADS {
                return Err(LibraryError::Full);
            }
            owned.push(OwnedThread {
                catalog: catalog.to_owned(),
                code: code.to_owned(),
                name: name.to_owned(),
                rgb,
                quantity: 1,
                almost_finished: false,
            });
        }
        self.commit(owned, self.manual.clone(), self.catalogs.clone())
    }

    /// Takes a thread out of the drawer.
    pub(super) fn remove_owned(
        &mut self,
        catalog: &str,
        code: &str,
        rgb: u32,
    ) -> Result<(), LibraryError> {
        let mut owned = self.owned.clone();
        let before = owned.len();
        owned.retain(|o| !o.is(catalog, code, rgb));
        if owned.len() == before {
            return Ok(());
        }
        self.commit(owned, self.manual.clone(), self.catalogs.clone())
    }

    /// Changes the spools of an owned thread; zero takes it out.
    pub(super) fn set_quantity(
        &mut self,
        catalog: &str,
        code: &str,
        rgb: u32,
        quantity: u32,
    ) -> Result<(), LibraryError> {
        if quantity > MAX_QUANTITY {
            return Err(LibraryError::Invalid("quantity"));
        }
        let mut owned = self.owned.clone();
        if quantity == 0 {
            owned.retain(|o| !o.is(catalog, code, rgb));
        } else if let Some(entry) = owned.iter_mut().find(|o| o.is(catalog, code, rgb)) {
            entry.quantity = quantity;
        } else {
            return Err(LibraryError::Invalid("thread"));
        }
        self.commit(owned, self.manual.clone(), self.catalogs.clone())
    }

    /// Marks an owned thread «quasi finito», or clears the mark.
    pub(super) fn set_almost_finished(
        &mut self,
        catalog: &str,
        code: &str,
        rgb: u32,
        almost_finished: bool,
    ) -> Result<(), LibraryError> {
        let mut owned = self.owned.clone();
        let Some(entry) = owned.iter_mut().find(|o| o.is(catalog, code, rgb)) else {
            return Err(LibraryError::Invalid("thread"));
        };
        if entry.almost_finished == almost_finished {
            return Ok(());
        }
        entry.almost_finished = almost_finished;
        self.commit(owned, self.manual.clone(), self.catalogs.clone())
    }

    /// The shopping list: almost-finished owned threads, then manual items.
    pub(super) fn shopping_list(&self) -> Vec<ShoppingEntry> {
        let mut out = Vec::new();
        for owned in &self.owned {
            if owned.almost_finished {
                let label = if owned.code.is_empty() {
                    owned.name.clone()
                } else if owned.name.is_empty() {
                    owned.code.clone()
                } else {
                    format!("{} {}", owned.code, owned.name)
                };
                out.push(ShoppingEntry {
                    text: format!("{} · {}", owned.catalog, label),
                    almost_finished: true,
                    manual_index: None,
                });
            }
        }
        for (index, text) in self.manual.iter().enumerate() {
            out.push(ShoppingEntry {
                text: text.clone(),
                almost_finished: false,
                manual_index: Some(index),
            });
        }
        out
    }

    /// The shopping list as plain text, one item per line.
    pub(super) fn shopping_text(&self) -> String {
        self.shopping_list()
            .into_iter()
            .map(|item| item.text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Adds an item typed by the user to the shopping list.
    pub(super) fn add_shopping(&mut self, text: &str) -> Result<(), LibraryError> {
        let text = text.trim();
        if text.is_empty() || text.len() > MAX_SHOPPING_TEXT_BYTES || text.contains('\n') {
            return Err(LibraryError::Invalid("shopping"));
        }
        if self.manual.len() >= MAX_SHOPPING_MANUAL {
            return Err(LibraryError::Full);
        }
        let mut manual = self.manual.clone();
        manual.push(text.to_owned());
        self.commit(self.owned.clone(), manual, self.catalogs.clone())
    }

    /// Removes the manual item at `index`.
    pub(super) fn remove_shopping(&mut self, index: usize) -> Result<(), LibraryError> {
        if index >= self.manual.len() {
            return Err(LibraryError::Invalid("shopping"));
        }
        let mut manual = self.manual.clone();
        manual.remove(index);
        self.commit(self.owned.clone(), manual, self.catalogs.clone())
    }

    /// Imports a `.gpl` or CSV catalogue, keeping the name in `file_name`.
    pub(super) fn import_catalog(
        &mut self,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<String, LibraryError> {
        let (stem, ext) = match file_name.rsplit_once('.') {
            Some((stem, ext)) => (stem, ext.to_ascii_lowercase()),
            None => (file_name, String::new()),
        };
        let parsed = match ext.as_str() {
            "gpl" => parse_gpl(bytes),
            "csv" => parse_csv(stem, bytes),
            _ => {
                let looks_gpl = bytes
                    .strip_prefix(b"\xEF\xBB\xBF")
                    .unwrap_or(bytes)
                    .starts_with(b"GIMP Palette");
                if looks_gpl {
                    parse_gpl(bytes)
                } else {
                    parse_csv(stem, bytes)
                }
            }
        };
        let mut catalog = parsed.map_err(LibraryError::Import)?;
        if catalog.name.trim().is_empty() {
            catalog.name = clip(stem, MAX_USER_TEXT_BYTES);
        }
        if catalog.name.trim().is_empty() {
            return Err(LibraryError::Invalid("catalog"));
        }
        let name = catalog.name.clone();
        let mut catalogs = self.catalogs.clone();
        if let Some(existing) = catalogs.iter_mut().find(|c| c.name == name) {
            *existing = catalog;
        } else {
            if catalogs.len() >= MAX_USER_CATALOGS {
                return Err(LibraryError::Full);
            }
            catalogs.push(catalog);
        }
        self.commit(self.owned.clone(), self.manual.clone(), catalogs)?;
        Ok(name)
    }

    /// Removes the imported catalogue named `name`.
    pub(super) fn remove_catalog(&mut self, name: &str) -> Result<(), LibraryError> {
        let mut catalogs = self.catalogs.clone();
        let before = catalogs.len();
        catalogs.retain(|c| c.name != name);
        if catalogs.len() == before {
            return Ok(());
        }
        self.commit(self.owned.clone(), self.manual.clone(), catalogs)
    }

    /// Saves the changed state; nothing changes when the write fails.
    fn commit(
        &mut self,
        owned: Vec<OwnedThread>,
        manual: Vec<String>,
        catalogs: Vec<UserCatalog>,
    ) -> Result<(), LibraryError> {
        if self.unreadable {
            if !self.place.set_aside(NAMES) {
                return Err(LibraryError::Write);
            }
            self.unreadable = false;
        }
        let text = encode(&StoreData {
            owned: owned.clone(),
            manual: manual.clone(),
            catalogs: catalogs.clone(),
            kept_owned: self.kept_owned.clone(),
            kept_shopping: self.kept_shopping.clone(),
            kept_catalogs: self.kept_catalogs.clone(),
            extra: self.extra.clone(),
        })
        .ok_or(LibraryError::Write)?;
        if text.len() > MAX_STORE_BYTES {
            return Err(LibraryError::Invalid("catalog"));
        }
        if !self.place.write(NAMES, &text) {
            return Err(LibraryError::Write);
        }
        self.owned = owned;
        self.manual = manual;
        self.catalogs = catalogs;
        self.index = OnceLock::new();
        Ok(())
    }
}

fn field_ok(text: &str) -> bool {
    text.len() <= MAX_FIELD_BYTES && !text.chars().any(char::is_control)
}

fn clip(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end().to_owned()
}

fn parse_rgb(value: &Value) -> Option<u32> {
    let rgb = value.as_u64()?;
    (rgb <= 0x00FF_FFFF).then_some(rgb as u32)
}

fn parse_text(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (text.len() <= MAX_FIELD_BYTES).then(|| text.to_owned())
}

fn parse_owned(value: &Value) -> Option<OwnedThread> {
    let object = value.as_object()?;
    let catalog = parse_text(object.get("catalog")?)?;
    let code = parse_text(object.get("code")?)?;
    let name = parse_text(object.get("name")?)?;
    let rgb = parse_rgb(object.get("rgb")?)?;
    let quantity = object.get("quantity")?.as_u64()?;
    if !(1..=u64::from(MAX_QUANTITY)).contains(&quantity) || catalog.trim().is_empty() {
        return None;
    }
    let almost_finished = object
        .get("almost_finished")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(OwnedThread {
        catalog,
        code,
        name,
        rgb,
        quantity: quantity as u32,
        almost_finished,
    })
}

fn parse_catalog(value: &Value) -> Option<UserCatalog> {
    let object = value.as_object()?;
    let name = parse_text(object.get("name")?)?;
    if name.trim().is_empty() {
        return None;
    }
    let list = object.get("entries")?.as_array()?;
    if list.is_empty() || list.len() > MAX_USER_ENTRIES {
        return None;
    }
    let mut entries = Vec::with_capacity(list.len());
    for item in list {
        let entry = item.as_object()?;
        let code = parse_text(entry.get("code")?)?;
        let name = parse_text(entry.get("name")?)?;
        let rgb = parse_rgb(entry.get("rgb")?)?;
        if code.len() > MAX_USER_TEXT_BYTES || name.len() > MAX_USER_TEXT_BYTES {
            return None;
        }
        entries.push(UserEntry { code, name, rgb });
    }
    if name.len() > MAX_USER_TEXT_BYTES {
        return None;
    }
    Some(UserCatalog { name, entries })
}

fn decode(text: &str) -> Option<StoreData> {
    let Value::Object(mut map) = serde_json::from_str::<Value>(text).ok()? else {
        return None;
    };
    let take_array = |map: &mut Map<String, Value>, key: &str| -> Option<Vec<Value>> {
        match map.remove(key) {
            None | Some(Value::Null) => Some(Vec::new()),
            Some(Value::Array(list)) => Some(list),
            Some(_) => None,
        }
    };
    let owned_values = take_array(&mut map, "owned")?;
    let shopping_values = take_array(&mut map, "shopping")?;
    let catalog_values = take_array(&mut map, "catalogs")?;
    map.remove("version");
    let mut data = StoreData {
        extra: map,
        ..StoreData::default()
    };
    for value in owned_values {
        let parsed = parse_owned(&value).filter(|thread| {
            data.owned.len() < MAX_DRAWER_THREADS
                && !data
                    .owned
                    .iter()
                    .any(|o| o.is(&thread.catalog, &thread.code, thread.rgb))
        });
        match parsed {
            Some(thread) => data.owned.push(thread),
            None if data.kept_owned.len() < MAX_KEPT => data.kept_owned.push(value),
            None => {}
        }
    }
    for value in shopping_values {
        let valid = value
            .as_str()
            .filter(|text| {
                !text.trim().is_empty()
                    && text.len() <= MAX_SHOPPING_TEXT_BYTES
                    && !text.contains('\n')
            })
            .map(str::to_owned);
        match valid {
            Some(text) if data.manual.len() < MAX_SHOPPING_MANUAL => data.manual.push(text),
            _ if data.kept_shopping.len() < MAX_KEPT => data.kept_shopping.push(value),
            _ => {}
        }
    }
    for value in catalog_values {
        let parsed = parse_catalog(&value).filter(|catalog| {
            data.catalogs.len() < MAX_USER_CATALOGS
                && !data.catalogs.iter().any(|c| c.name == catalog.name)
        });
        match parsed {
            Some(catalog) => data.catalogs.push(catalog),
            None if data.kept_catalogs.len() < MAX_KEPT => data.kept_catalogs.push(value),
            None => {}
        }
    }
    Some(data)
}

fn encode(data: &StoreData) -> Option<String> {
    let mut map = Map::new();
    map.insert("version".into(), 1u64.into());
    let owned: Vec<Value> = data
        .owned
        .iter()
        .map(|t| {
            let mut o = Map::new();
            o.insert("catalog".into(), t.catalog.clone().into());
            o.insert("code".into(), t.code.clone().into());
            o.insert("name".into(), t.name.clone().into());
            o.insert("rgb".into(), u64::from(t.rgb).into());
            o.insert("quantity".into(), u64::from(t.quantity).into());
            o.insert("almost_finished".into(), t.almost_finished.into());
            Value::Object(o)
        })
        .chain(data.kept_owned.iter().cloned())
        .collect();
    map.insert("owned".into(), Value::Array(owned));
    let shopping: Vec<Value> = data
        .manual
        .iter()
        .map(|text| Value::String(text.clone()))
        .chain(data.kept_shopping.iter().cloned())
        .collect();
    map.insert("shopping".into(), Value::Array(shopping));
    let catalogs: Vec<Value> = data
        .catalogs
        .iter()
        .map(|c| {
            let entries: Vec<Value> = c
                .entries
                .iter()
                .map(|e| {
                    let mut o = Map::new();
                    o.insert("code".into(), e.code.clone().into());
                    o.insert("name".into(), e.name.clone().into());
                    o.insert("rgb".into(), u64::from(e.rgb).into());
                    Value::Object(o)
                })
                .collect();
            let mut o = Map::new();
            o.insert("name".into(), c.name.clone().into());
            o.insert("entries".into(), Value::Array(entries));
            Value::Object(o)
        })
        .chain(data.kept_catalogs.iter().cloned())
        .collect();
    map.insert("catalogs".into(), Value::Array(catalogs));
    for (key, value) in &data.extra {
        if !map.contains_key(key) {
            map.insert(key.clone(), value.clone());
        }
    }
    serde_json::to_string(&Value::Object(map)).ok()
}
