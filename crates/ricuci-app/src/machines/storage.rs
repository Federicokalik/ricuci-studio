// SPDX-License-Identifier: AGPL-3.0-or-later

//! The saved form of the machines, and where it is kept.

use ricuci_formats::machines::preset;
use serde::{Deserialize, Serialize};

use super::{
    MAX_MACHINES, MAX_NAME_BYTES, MAX_STORE_BYTES, MachineProfile, OwnedHoop, PreferredDestination,
};

/// Name of the file in the data folder of the app.
#[cfg(not(target_arch = "wasm32"))]
const FILE_NAME: &str = "machines.json";
/// Name a file that does not read gets.
#[cfg(not(target_arch = "wasm32"))]
const BAD_FILE_NAME: &str = "machines.json.bad";

/// Key in the `localStorage` of the browser.
#[cfg(target_arch = "wasm32")]
const STORAGE_KEY: &str = "ricuci.machines";
/// Key a text that does not read gets.
#[cfg(target_arch = "wasm32")]
const BAD_STORAGE_KEY: &str = "ricuci.machines.bad";

/// Longest path of a preferred folder, bytes. [`MAX_NAME_BYTES`] is for
/// names: a common path is longer.
const MAX_FOLDER_BYTES: usize = 4096;
/// Largest id: every JSON reader keeps it exact.
const MAX_ID: u64 = 1 << 53;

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

    /// Keeps what does not read under another name.
    pub(super) fn set_aside(&self) -> bool {
        let Self::Folder(folder) = self else {
            return true;
        };
        std::fs::rename(folder.join(FILE_NAME), folder.join(BAD_FILE_NAME)).is_ok()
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

    /// Keeps what does not read under another key.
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
        // Remove first: the quota may not have room for two copies.
        if storage.remove_item(STORAGE_KEY).is_err() {
            return false;
        }
        if storage.set_item(BAD_STORAGE_KEY, &text).is_ok() {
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

#[derive(Serialize)]
struct SavedStore {
    current: Option<u64>,
    machines: Vec<SavedMachine>,
}

/// [`SavedStore`] as it is read: a machine that does not read drops only
/// itself.
#[derive(Deserialize)]
struct LooseStore {
    #[serde(default)]
    current: serde_json::Value,
    machines: Vec<serde_json::Value>,
}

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

/// The JSON of the store; `None` never happens for valid machines.
pub(super) fn to_json(machines: &[MachineProfile], current: Option<u64>) -> Option<String> {
    let machines = machines.iter().map(to_saved).collect();
    serde_json::to_string_pretty(&SavedStore { current, machines }).ok()
}

/// The valid machines of a saved store, at most [`MAX_MACHINES`], and the
/// current id; `None` when the text is not a store.
pub(super) fn parse(text: &str) -> Option<(Vec<MachineProfile>, Option<u64>)> {
    let store: LooseStore = serde_json::from_str(text).ok()?;
    let mut machines: Vec<MachineProfile> = Vec::new();
    for value in store.machines {
        if machines.len() == MAX_MACHINES {
            break;
        }
        let profile = serde_json::from_value(value).ok().and_then(from_saved);
        if let Some(profile) = profile
            && !machines.iter().any(|m| m.id == profile.id)
        {
            machines.push(profile);
        }
    }
    Some((machines, store.current.as_u64()))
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
        profile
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
