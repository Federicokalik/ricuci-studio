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
//!   [`MAX_MACHINES`] machines, texts within [`MAX_NAME_BYTES`], hoops within
//!   1–2000 mm, speed within 100–2000 stitches per minute, a format the
//!   preset writes; anything else drops that machine, never a panic. A file
//!   that does not parse is kept aside (`machines.json.bad`) and the store
//!   starts empty.
//! - Writes are atomic ([`crate::files::write_atomic`]).
//! - [`MachineStore::session`] keeps everything in memory: tests and a
//!   system without a data folder.

use ricuci_formats::Format;

/// Most machines in the store.
pub const MAX_MACHINES: usize = 32;
/// Largest store file, bytes.
pub const MAX_STORE_BYTES: usize = 256 * 1024;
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
    loaded: bool,
    session: bool,
}

impl MachineStore {
    /// A store in memory only, with `machines`.
    #[must_use]
    pub fn session(machines: Vec<MachineProfile>) -> Self {
        let current = machines.first().map(|m| m.id);
        Self {
            machines,
            current,
            loaded: true,
            session: true,
        }
    }

    /// Loads the store on first use (module rules).
    pub fn ensure_loaded(&mut self) {
        // W0 placeholder of the P8 contracts: slice I reads the file.
        self.loaded = true;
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

    /// Chooses the machine with `id`.
    pub fn set_current(&mut self, id: u64) {
        if self.machines.iter().any(|m| m.id == id) {
            self.current = Some(id);
        }
    }

    /// Adds `profile` (a new id) or replaces the one with its id, then saves.
    ///
    /// # Errors
    ///
    /// [`StoreError`] for a full store, an invalid field or a failed write.
    pub fn upsert(&mut self, profile: MachineProfile) -> Result<(), StoreError> {
        // W0 placeholder of the P8 contracts: slice I validates and saves.
        let _ = (profile, self.session);
        Err(StoreError::Write)
    }

    /// Removes the machine with `id`, then saves.
    ///
    /// # Errors
    ///
    /// [`StoreError::Write`] for a failed write.
    pub fn remove(&mut self, id: u64) -> Result<(), StoreError> {
        // W0 placeholder of the P8 contracts: slice I saves.
        let _ = id;
        Err(StoreError::Write)
    }

    /// A fresh id for a new machine.
    #[must_use]
    pub fn new_id(&self) -> u64 {
        self.machines
            .iter()
            .map(|m| m.id)
            .max()
            .map_or(1, |m| m + 1)
    }
}
