// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Library of threads and designs (ADR 0026).
//!
//! Module rules:
//! - **threads**: the shipped catalogues ([`ricuci_threads::CATALOGS`]), the
//!   catalogues the user imports (`.gpl`, CSV, with the limits of
//!   `ricuci-threads`) and «Il mio cassetto»: the threads the user owns,
//!   with quantity, «quasi finito» and the shopping list. Conversion and
//!   checks prefer the owned threads ([`Library::owned_colors`]);
//! - **designs**: on the desktop the folders of the settings
//!   (`library_folders`) are read where they are, never moved or changed;
//!   the scan runs off the interface thread, does not follow links, has
//!   limits of depth, files and bytes; index and thumbnails live in
//!   `<data folder>/libreria/`. In the browser the files the user adds are
//!   copied into IndexedDB;
//! - everything saved is read as untrusted data: limits, unknown fields
//!   kept, a text that does not read set aside, never overwritten;
//! - [`Library::session`] keeps everything in memory: interface tests and a
//!   system without a data folder. The places on disk and in the browser,
//!   the scan and the page are slice U2.

/// The Library: owned threads, imported catalogues, designs.
#[derive(Debug, Default)]
pub struct Library {
    revision: u64,
}

impl Library {
    /// A Library in memory only.
    #[must_use]
    pub fn session() -> Self {
        Self::default()
    }

    /// The Library of the data folder (desktop) or of the browser, reading
    /// the design folders `folders`. Until slice U2 it stays in memory.
    #[must_use]
    pub fn platform(folders: &[String]) -> Self {
        let _ = folders;
        Self::session()
    }

    /// Background scans and browser requests: call every frame.
    pub fn poll(&mut self, ctx: &eframe::egui::Context) {
        let _ = ctx;
    }

    /// Changes whenever the Library changes: pages cache on it.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The colours of the threads the user owns (`0xRRGGBB`), for the
    /// conversion and the checks; empty when the drawer is empty.
    #[must_use]
    pub fn owned_colors(&self) -> Vec<u32> {
        Vec::new()
    }
}
