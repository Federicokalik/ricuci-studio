// SPDX-License-Identifier: AGPL-3.0-or-later

//! The saved form of the machines, and where it is kept.

use ricuci_formats::machines::preset;
use serde::{Deserialize, Serialize};

use super::{
    MAX_HOOPS, MAX_MACHINES, MAX_NAME_BYTES, MAX_STORE_BYTES, MachineProfile, OwnedHoop,
    PreferredDestination,
};

/// Name of the file in the data folder of the app.
#[cfg(not(target_arch = "wasm32"))]
const FILE_NAME: &str = "machines.json";
/// Name a file that does not read gets, see [`numbered`].
#[cfg(not(target_arch = "wasm32"))]
const BAD_FILE_NAME: &str = "machines.json.bad";

/// Key in the `localStorage` of the browser.
#[cfg(target_arch = "wasm32")]
const STORAGE_KEY: &str = "ricuci.machines";
/// Key a text that does not read gets, see [`numbered`].
#[cfg(target_arch = "wasm32")]
const BAD_STORAGE_KEY: &str = "ricuci.machines.bad";

/// Largest number of what is put aside: ten in all.
const MAX_BAD: u32 = 9;

/// Longest path of a preferred folder, bytes. [`MAX_NAME_BYTES`] is for
/// names: a common path is longer.
const MAX_FOLDER_BYTES: usize = 4096;
/// Largest id: every JSON reader keeps it exact.
pub(super) const MAX_ID: u64 = 1 << 53;

/// Where the store is kept.
#[derive(Debug, Default)]
pub(super) enum Place {
    /// Not decided yet: creating the app looks for no folder.
    #[default]
    Platform,
    /// Only until the app closes.
    Session,
    /// The data folder on the desktop.
    #[cfg(not(target_arch = "wasm32"))]
    Folder(std::path::PathBuf),
    /// The `localStorage` of the browser.
    #[cfg(target_arch = "wasm32")]
    Browser,
}

/// Name number `n` of what is put aside: `base`, `base.1`, …
fn numbered(base: &str, n: u32) -> String {
    if n == 0 {
        base.to_owned()
    } else {
        format!("{base}.{n}")
    }
}

/// What a place holds.
pub(super) enum Content {
    /// No store yet.
    Nothing,
    /// A text within [`MAX_STORE_BYTES`].
    Text(String),
    /// Something that is not such a text.
    Unreadable,
}

#[cfg(not(target_arch = "wasm32"))]
impl Place {
    #[cfg(test)]
    pub(super) fn in_folder(folder: &std::path::Path) -> Self {
        Self::Folder(folder.to_path_buf())
    }

    /// Finds the place of the platform; the session without a data folder.
    pub(super) fn resolve(&mut self) {
        if matches!(self, Self::Platform) {
            *self = crate::fonts_online::cache::data_dir().map_or(Self::Session, Self::Folder);
        }
    }

    pub(super) fn read(&self) -> Content {
        let Self::Folder(folder) = self else {
            return Content::Nothing;
        };
        let path = folder.join(FILE_NAME);
        // The size first: a huge file is never read.
        match std::fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Content::Nothing,
            Ok(m) if m.is_file() && m.len() <= MAX_STORE_BYTES as u64 => {}
            _ => return Content::Unreadable,
        }
        crate::files::read_path(&path)
            .ok()
            .filter(|bytes| bytes.len() <= MAX_STORE_BYTES)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map_or(Content::Unreadable, Content::Text)
    }

    /// Keeps what does not read under another name: the first free one, or
    /// the one of the oldest file when none is free.
    pub(super) fn set_aside(&self) -> bool {
        let Self::Folder(folder) = self else {
            return true;
        };
        let mut oldest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
        let mut free = None;
        for n in 0..=MAX_BAD {
            let path = folder.join(numbered(BAD_FILE_NAME, n));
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
            .is_some_and(|path| std::fs::rename(folder.join(FILE_NAME), path).is_ok())
    }

    pub(super) fn write(&self, text: &str) -> bool {
        let Self::Folder(folder) = self else {
            return true;
        };
        std::fs::create_dir_all(folder).is_ok()
            && crate::files::write_atomic(&folder.join(FILE_NAME), text.as_bytes()).is_ok()
    }
}

#[cfg(target_arch = "wasm32")]
impl Place {
    /// Finds the place of the platform.
    pub(super) fn resolve(&mut self) {
        if matches!(self, Self::Platform) {
            *self = Self::Browser;
        }
    }

    pub(super) fn read(&self) -> Content {
        if !matches!(self, Self::Browser) {
            return Content::Nothing;
        }
        match local_storage().and_then(|s| s.get_item(STORAGE_KEY).ok().flatten()) {
            None => Content::Nothing,
            Some(text) if text.len() <= MAX_STORE_BYTES => Content::Text(text),
            Some(_) => Content::Unreadable,
        }
    }

    /// Keeps what does not read under another key: the first free one, or
    /// the last after the oldest text is dropped.
    pub(super) fn set_aside(&self) -> bool {
        if !matches!(self, Self::Browser) {
            return true;
        }
        let Some(storage) = local_storage() else {
            return false;
        };
        let Ok(Some(text)) = storage.get_item(STORAGE_KEY) else {
            return false;
        };
        let key = free_bad_key(&storage);
        // Remove first: the quota may not have room for two copies.
        if storage.remove_item(STORAGE_KEY).is_err() {
            return false;
        }
        if storage.set_item(&key, &text).is_ok() {
            return true;
        }
        let _ = storage.set_item(STORAGE_KEY, &text);
        false
    }

    pub(super) fn write(&self, text: &str) -> bool {
        !matches!(self, Self::Browser)
            || local_storage().is_some_and(|s| s.set_item(STORAGE_KEY, text).is_ok())
    }
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// The first free key for a text that does not read. When none is free every
/// text moves one key down over the oldest, the one of the first key: the
/// storage has no dates.
#[cfg(target_arch = "wasm32")]
fn free_bad_key(storage: &web_sys::Storage) -> String {
    let key = |n| numbered(BAD_STORAGE_KEY, n);
    if let Some(n) = (0..=MAX_BAD).find(|n| matches!(storage.get_item(&key(*n)), Ok(None))) {
        return key(n);
    }
    for n in 1..=MAX_BAD {
        if let Ok(Some(text)) = storage.get_item(&key(n)) {
            let _ = storage.set_item(&key(n - 1), &text);
        }
    }
    key(MAX_BAD)
}

#[derive(Serialize)]
struct SavedStore<'a> {
    current: Option<u64>,
    machines: Vec<SavedEntry<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum SavedEntry<'a> {
    Machine(SavedMachine),
    /// A machine this version does not read, as it was.
    Unread(&'a serde_json::Value),
}

/// [`SavedStore`] as it is read: a machine that does not read leaves out
/// only itself.
#[derive(Deserialize)]
struct LooseStore {
    #[serde(default)]
    current: serde_json::Value,
    machines: Vec<serde_json::Value>,
}

/// Fields of a saved machine that this version does not know, kept as they
/// are and written back (a newer version may have added them).
pub(super) type ExtraFields = serde_json::Map<String, serde_json::Value>;

#[derive(Serialize, Deserialize)]
struct SavedMachine {
    id: u64,
    name: String,
    /// Id of the brand preset.
    preset: String,
    /// Extension of the format, for example `pes`.
    format: String,
    hoops: Vec<SavedHoop>,
    stitches_per_minute: f64,
    destination: SavedDestination,
    /// Every other field, as it was read.
    #[serde(flatten)]
    extra: ExtraFields,
}

#[derive(Serialize, Deserialize)]
struct SavedHoop {
    width_mm: f64,
    height_mm: f64,
    name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum SavedDestination {
    Usb,
    Folder { path: String },
    Download,
}

/// What [`parse`] finds in a saved store.
pub(super) struct Parsed {
    /// The valid machines, at most [`MAX_MACHINES`].
    pub(super) machines: Vec<MachineProfile>,
    /// Every other entry, as it is.
    pub(super) unread: Vec<serde_json::Value>,
    /// The current id, not checked.
    pub(super) current: Option<u64>,
    /// Fields this version does not know, by machine id (only machines that
    /// have some).
    pub(super) extras: std::collections::BTreeMap<u64, ExtraFields>,
}

/// The JSON of the store, the `unread` entries last; `None` never happens for
/// valid machines.
pub(super) fn to_json(
    machines: &[MachineProfile],
    unread: &[serde_json::Value],
    current: Option<u64>,
    extras: &std::collections::BTreeMap<u64, ExtraFields>,
) -> Option<String> {
    let machines = machines
        .iter()
        .map(|m| {
            let mut saved = to_saved(m);
            if let Some(extra) = extras.get(&m.id) {
                saved.extra.clone_from(extra);
            }
            SavedEntry::Machine(saved)
        })
        .chain(unread.iter().map(SavedEntry::Unread))
        .collect();
    let store = SavedStore { current, machines };
    let text = serde_json::to_string_pretty(&store).ok()?;
    if text.len() <= MAX_STORE_BYTES {
        return Some(text);
    }
    // Entries that came without spaces may fit only without them.
    serde_json::to_string(&store).ok()
}

/// Reads a saved store; `None` when the text is not one.
pub(super) fn parse(text: &str) -> Option<Parsed> {
    let store: LooseStore = serde_json::from_str(text).ok()?;
    let mut machines: Vec<MachineProfile> = Vec::new();
    let mut unread = Vec::new();
    let mut extras = std::collections::BTreeMap::new();
    for value in store.machines {
        let profile = SavedMachine::deserialize(&value)
            .ok()
            .and_then(|mut saved| {
                let extra = std::mem::take(&mut saved.extra);
                from_saved(saved).map(|p| (p, extra))
            })
            .filter(|(p, _)| {
                machines.len() < MAX_MACHINES && machines.iter().all(|m| m.id != p.id)
            });
        match profile {
            Some((profile, extra)) => {
                if !extra.is_empty() {
                    extras.insert(profile.id, extra);
                }
                machines.push(profile);
            }
            None => unread.push(value),
        }
    }
    Some(Parsed {
        machines,
        unread,
        current: store.current.as_u64(),
        extras,
    })
}

/// The id of an entry that was not read, if it has a valid one.
pub(super) fn unread_id(entry: &serde_json::Value) -> Option<u64> {
    entry
        .get("id")?
        .as_u64()
        .filter(|id| (1..=MAX_ID).contains(id))
}

fn to_saved(profile: &MachineProfile) -> SavedMachine {
    SavedMachine {
        id: profile.id,
        name: profile.name.clone(),
        preset: profile.preset.clone(),
        format: profile.format.extension().to_owned(),
        hoops: profile
            .hoops
            .iter()
            .map(|h| SavedHoop {
                width_mm: h.width_mm,
                height_mm: h.height_mm,
                name: h.name.clone(),
            })
            .collect(),
        stitches_per_minute: profile.stitches_per_minute,
        destination: match &profile.destination {
            PreferredDestination::Usb => SavedDestination::Usb,
            PreferredDestination::Folder(path) => SavedDestination::Folder { path: path.clone() },
            PreferredDestination::Download => SavedDestination::Download,
        },
        extra: ExtraFields::new(),
    }
}

fn from_saved(saved: SavedMachine) -> Option<MachineProfile> {
    let format = preset(&saved.preset)?
        .formats()
        .find(|f| f.extension() == saved.format)?;
    let profile = MachineProfile {
        id: saved.id,
        name: saved.name,
        preset: saved.preset,
        format,
        hoops: saved
            .hoops
            .into_iter()
            .map(|h| OwnedHoop {
                width_mm: h.width_mm,
                height_mm: h.height_mm,
                name: h.name,
            })
            .collect(),
        stitches_per_minute: saved.stitches_per_minute,
        destination: match saved.destination {
            SavedDestination::Usb => PreferredDestination::Usb,
            SavedDestination::Folder { path } => PreferredDestination::Folder(path),
            SavedDestination::Download => PreferredDestination::Download,
        },
    };
    validate(&profile).is_ok().then_some(profile)
}

/// Checks every field against the limits of the store.
///
/// # Errors
///
/// The name of the first field out of its range.
pub(super) fn validate(profile: &MachineProfile) -> Result<(), &'static str> {
    let check = |valid: bool, field: &'static str| if valid { Ok(()) } else { Err(field) };
    let text = |text: &str, max: usize| text.len() <= max && !text.chars().any(char::is_control);
    // `contains` is false for NaN.
    let side = |mm: f64| (1.0..=2000.0).contains(&mm);

    check((1..=MAX_ID).contains(&profile.id), "id")?;
    check(
        !profile.name.trim().is_empty() && text(&profile.name, MAX_NAME_BYTES),
        "name",
    )?;
    let preset = preset(&profile.preset).ok_or("preset")?;
    check(preset.formats().any(|f| f == profile.format), "format")?;
    check(
        profile.hoops.len() <= MAX_HOOPS
            && profile
                .hoops
                .iter()
                .all(|h| side(h.width_mm) && side(h.height_mm) && text(&h.name, MAX_NAME_BYTES)),
        "hoops",
    )?;
    check(
        (100.0..=2000.0).contains(&profile.stitches_per_minute),
        "stitches_per_minute",
    )?;
    check(
        match &profile.destination {
            PreferredDestination::Folder(path) => !path.is_empty() && text(path, MAX_FOLDER_BYTES),
            PreferredDestination::Usb | PreferredDestination::Download => true,
        },
        "destination",
    )
}
