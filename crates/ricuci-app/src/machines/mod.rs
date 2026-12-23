// SPDX-License-Identifier: AGPL-3.0-or-later

//! «Le mie macchine» (ADR 0023, point 2): the user's machines.
//!
//! # Contract (W0 of the P8; slice I writes the bodies)
//!
//! - A [`MachineProfile`] has a name, a preset of
//!   [`ricuci_formats::machines::BRAND_PRESETS`], the format chosen among the
//!   preset's, the hoops the user owns (from the catalogue or custom), the
//!   speed for the estimates and the preferred destination.
//! - Storage: `<data folder>/machines.json` on the desktop
//!   ([`crate::fonts_online::cache::data_dir`]), `localStorage` key
//!   `ricuci.machines` in the browser. The store loads on first use
//!   ([`MachineStore::ensure_loaded`]): starting the app never reads it.
//! - The file is untrusted input: at most [`MAX_STORE_BYTES`] and
//!   [`MAX_MACHINES`] machines, texts within [`MAX_NAME_BYTES`], at most
//!   [`MAX_HOOPS`] hoops within 1–2000 mm, speed within 100–2000 stitches per
//!   minute, a format the preset writes; anything else leaves that machine
//!   out, never a panic. A machine left out (from another version of the app,
//!   for example) stays in the file: every save writes it back as it was,
//!   after the others. A file that does not parse is kept aside
//!   (`machines.json.bad`, then `.bad.1` … `.bad.9`, then in place of the
//!   oldest) and the store starts empty.
//! - Writes are atomic ([`crate::files::write_atomic`]).
//! - [`MachineStore::session`] keeps everything in memory: tests and a
//!   system without a data folder.

mod storage;

use ricuci_formats::Format;

use storage::{Content, Place};

/// Most machines in the store.
pub const MAX_MACHINES: usize = 32;
/// Largest store file, bytes.
pub const MAX_STORE_BYTES: usize = 256 * 1024;
/// Most hoops of a machine.
pub const MAX_HOOPS: usize = 64;
/// Longest machine or hoop name, bytes.
pub const MAX_NAME_BYTES: usize = 80;
/// Default speed, stitches per minute.
pub const DEFAULT_SPEED: f64 = 700.0;

/// A hoop the user owns, sewing field in mm.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedHoop {
    /// Width, mm.
    pub width_mm: f64,
    /// Height, mm.
    pub height_mm: f64,
    /// Name, for example `130x180` or the user's own.
    pub name: String,
}

/// Where files go by default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PreferredDestination {
    /// The first USB key Ricuci finds.
    #[default]
    Usb,
    /// A folder on the desktop.
    Folder(String),
    /// A download (the browser).
    Download,
}

/// One machine of the user.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineProfile {
    /// Stable id in the store.
    pub id: u64,
    /// The user's name, for example «Laboratorio».
    pub name: String,
    /// Id of the brand preset.
    pub preset: String,
    /// Format of the files, one the preset lists.
    pub format: Format,
    /// Owned hoops; the first is the default.
    pub hoops: Vec<OwnedHoop>,
    /// Stitches per minute, for the estimates.
    pub stitches_per_minute: f64,
    /// Preferred destination.
    pub destination: PreferredDestination,
}

impl MachineProfile {
    /// A machine of the checked model `model` (ADR 0025, point 1) with the
    /// id `id`: its name, the preset of its brand, its format and all its
    /// embroidery fields. `None` when no brand preset reads its format.
    #[must_use]
    pub fn from_model(
        id: u64,
        model: &ricuci_formats::machine_models::MachineModel,
    ) -> Option<Self> {
        let preset = ricuci_formats::machines::preset_for_model(model)?;
        // A multi-position hoop is not a field the machine sews at once: the
        // profile keeps the single fields, and larger designs are split.
        let hoops = model
            .single_hoops()
            .take(MAX_HOOPS)
            .map(|h| OwnedHoop {
                width_mm: f64::from(h.width) / 10.0,
                height_mm: f64::from(h.height) / 10.0,
                name: clip(h.name, MAX_NAME_BYTES),
            })
            .collect();
        let destination = if cfg!(target_arch = "wasm32") {
            PreferredDestination::Download
        } else {
            PreferredDestination::Usb
        };
        Some(Self {
            id,
            name: clip(model.label, MAX_NAME_BYTES),
            preset: preset.id.to_owned(),
            format: model.format,
            hoops,
            stitches_per_minute: DEFAULT_SPEED,
            destination,
        })
    }
}

/// `text` cut to at most `max` bytes, on a character boundary.
fn clip(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end().to_owned()
}

/// Why the store could not be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// More than [`MAX_MACHINES`] machines.
    TooMany,
    /// A field is out of its range: which one.
    Invalid(&'static str),
    /// The disk or the browser refused the write.
    Write,
}

/// The user's machines.
#[derive(Debug, Default)]
pub struct MachineStore {
    machines: Vec<MachineProfile>,
    current: Option<u64>,
    /// The saved machines this version does not read, as they are.
    unread: Vec<serde_json::Value>,
    /// Fields of the saved machines this version does not know, by id:
    /// written back with their machine.
    extras: std::collections::BTreeMap<u64, storage::ExtraFields>,
    loaded: bool,
    place: Place,
    /// The saved store does not read and could not be put aside yet: a save
    /// would lose it.
    unreadable: bool,
}

impl MachineStore {
    /// A store in memory only, with `machines`.
    #[must_use]
    pub fn session(machines: Vec<MachineProfile>) -> Self {
        let current = machines.first().map(|m| m.id);
        Self {
            machines,
            current,
            unread: Vec::new(),
            extras: std::collections::BTreeMap::new(),
            loaded: true,
            place: Place::Session,
            unreadable: false,
        }
    }

    /// Loads the store on first use (module rules).
    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.place.resolve();
        let saved = match self.place.read() {
            Content::Nothing => return,
            Content::Text(text) => storage::parse(&text),
            Content::Unreadable => None,
        };
        match saved {
            Some(saved) => {
                let machines = saved.machines;
                self.current = saved
                    .current
                    .filter(|id| machines.iter().any(|m| m.id == *id))
                    .or_else(|| machines.first().map(|m| m.id));
                self.machines = machines;
                self.unread = saved.unread;
                self.extras = saved.extras;
            }
            None => self.unreadable = !self.place.set_aside(),
        }
    }

    /// A store in the data folder `folder`.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    fn in_folder(folder: &std::path::Path) -> Self {
        Self {
            place: Place::in_folder(folder),
            ..Self::default()
        }
    }

    fn save(&mut self) -> Result<(), StoreError> {
        if self.unreadable {
            if !self.place.set_aside() {
                return Err(StoreError::Write);
            }
            self.unreadable = false;
        }
        let text = storage::to_json(&self.machines, &self.unread, self.current, &self.extras)
            .ok_or(StoreError::Write)?;
        // A longer file would not load again. The hoops take most of it.
        if text.len() > MAX_STORE_BYTES {
            return Err(StoreError::Invalid("hoops"));
        }
        if self.place.write(&text) {
            Ok(())
        } else {
            Err(StoreError::Write)
        }
    }

    /// Takes `machines` and `current` if they can be saved; otherwise the
    /// store stays as it was, like the file.
    fn commit(
        &mut self,
        machines: Vec<MachineProfile>,
        current: Option<u64>,
    ) -> Result<(), StoreError> {
        let old_machines = std::mem::replace(&mut self.machines, machines);
        let old_current = std::mem::replace(&mut self.current, current);
        let result = self.save();
        if result.is_err() {
            self.machines = old_machines;
            self.current = old_current;
        }
        result
    }

    /// The machines, in the order the user added them.
    #[must_use]
    pub fn machines(&self) -> &[MachineProfile] {
        &self.machines
    }

    /// The machine chosen last, if any.
    #[must_use]
    pub fn current(&self) -> Option<&MachineProfile> {
        let id = self.current?;
        self.machines.iter().find(|m| m.id == id)
    }

    /// Chooses the machine with `id` and saves the choice; when that fails
    /// the choice holds until the app closes.
    pub fn set_current(&mut self, id: u64) {
        if self.current != Some(id) && self.machines.iter().any(|m| m.id == id) {
            self.current = Some(id);
            let _ = self.save();
        }
    }

    /// Adds `profile` (a new id) or replaces the one with its id, then saves.
    /// The first machine becomes the current one. Take the id from
    /// [`Self::new_id`] after [`Self::ensure_loaded`].
    ///
    /// # Errors
    ///
    /// [`StoreError`] for a full store, an invalid field or a failed write.
    pub fn upsert(&mut self, profile: MachineProfile) -> Result<(), StoreError> {
        self.ensure_loaded();
        storage::validate(&profile).map_err(StoreError::Invalid)?;
        let id = profile.id;
        let mut machines = self.machines.clone();
        if let Some(old) = machines.iter_mut().find(|m| m.id == id) {
            *old = profile;
        } else if machines.len() >= MAX_MACHINES {
            return Err(StoreError::TooMany);
        } else {
            machines.push(profile);
        }
        self.commit(machines, self.current.or(Some(id)))
    }

    /// Removes the machine with `id`, then saves. The first of the others
    /// becomes the current one when it was the current one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Write`] for a failed write.
    pub fn remove(&mut self, id: u64) -> Result<(), StoreError> {
        self.ensure_loaded();
        let mut machines = self.machines.clone();
        machines.retain(|m| m.id != id);
        if machines.len() == self.machines.len() {
            return Ok(());
        }
        let current = self
            .current
            .filter(|c| *c != id)
            .or_else(|| machines.first().map(|m| m.id));
        self.commit(machines, current)
    }

    /// A fresh id for a new machine, also different from the ids of the
    /// machines this version does not read.
    #[must_use]
    pub fn new_id(&self) -> u64 {
        let unread = self.unread.iter().filter_map(storage::unread_id);
        let used: std::collections::BTreeSet<u64> =
            self.machines.iter().map(|m| m.id).chain(unread).collect();
        let next = used.last().map_or(1, |last| last.saturating_add(1));
        if next <= storage::MAX_ID {
            return next;
        }
        // The last id is taken: the first free one.
        (1..=storage::MAX_ID)
            .find(|id| !used.contains(id))
            .unwrap_or(next)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
