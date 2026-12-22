// SPDX-License-Identifier: AGPL-3.0-or-later

//! Sending files to the machine (ADR 0023, point 7). Sensitive area: the
//! coordinator decides, a Claude worker writes it, an independent review
//! reads it.
//!
//! # Contract (W0 of the P8; slice I writes the bodies)
//!
//! - **Drives** ([`drives`], desktop only): the removable disks `sysinfo`
//!   lists, mounted and writable, with label, mount point and free space.
//!   Never a fixed disk, never the system disk. The browser has none.
//! - **Destinations**: a drive, a folder, or a download (the browser).
//! - **Writing** ([`write_files`]), for each file in order:
//!   - the name is [`crate::files::proposed_file_name`]-safe: no separator,
//!     no reserved name, no control character; the path stays inside the
//!     destination (checked after joining);
//!   - an existing file is never replaced unless `replace` is set: the result
//!     lists it in [`SendError::Exists`] and nothing is written;
//!   - space: refused before writing when the free space of a drive is less
//!     than the bytes plus 64 KiB;
//!   - atomic write (temporary name, `sync_all`, rename), then the file is
//!     read back and compared byte by byte; a difference is
//!     [`SendError::Verify`];
//!   - a destination that disappears (the key was pulled) is
//!     [`SendError::Missing`]; the files written before it are listed.
//! - **Background**: [`Sender`] runs the writes off the interface thread on
//!   the desktop and reports with [`SendEvent`], like [`crate::files::Files`];
//!   in the browser a download per file, one after the other.
//! - No network, ever: the Wi-Fi option is off with its reason (vision).

use std::path::PathBuf;

use ricuci_doc::{Hoop, MachineOutput};
use ricuci_formats::{Format, TrimMode, WriteError, WriteOptions};

/// Free space a write leaves on a drive, at least, bytes.
pub const SPACE_MARGIN: u64 = 64 * 1024;

/// A removable disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    /// Where it is mounted, for example `E:\` or `/media/ana/RICUCI`.
    pub mount: PathBuf,
    /// Volume label, possibly empty.
    pub label: String,
    /// Free space, bytes.
    pub free_bytes: u64,
    /// Size, bytes.
    pub total_bytes: u64,
}

/// Where the files go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// A removable disk, by mount point.
    Drive(PathBuf),
    /// A folder on the desktop.
    Folder(PathBuf),
    /// Downloads of the browser.
    Download,
}

/// One file to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutFile {
    /// File name, without folder.
    pub name: String,
    /// Content.
    pub bytes: Vec<u8>,
}

/// Why a send stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// These files are already there; nothing was written.
    Exists(Vec<String>),
    /// The destination is not there (a pulled key, a removed folder).
    Missing,
    /// Not enough free space: bytes needed and free.
    NoSpace {
        /// Bytes the files need, with the margin.
        needed: u64,
        /// Free bytes.
        free: u64,
    },
    /// A file name is not safe.
    BadName(String),
    /// The disk refused the write.
    Write(String),
    /// A file read back differs from what was written.
    Verify(String),
    /// The destination does not exist on this platform.
    Unsupported,
}

/// What the background send reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendEvent {
    /// Every file is written and verified.
    Done {
        /// The names, as written.
        names: Vec<String>,
    },
    /// The send stopped; `written` lists the files already there.
    Failed {
        /// Why.
        error: SendError,
        /// Files written and verified before the error.
        written: Vec<String>,
    },
}

/// The file of `output` for a machine in `format`: the name proposed from
/// `design_name` with the format's extension, and the bytes of the writer
/// with the machine's `hoop` (ADR 0023, point 7). `date` is
/// `YYYYMMDDHHmmss`, UTC.
///
/// # Errors
///
/// The [`WriteError`] of the writer.
pub fn machine_file(
    output: &MachineOutput,
    design_name: &str,
    date: &str,
    format: Format,
    hoop: Option<&Hoop>,
) -> Result<OutFile, WriteError> {
    let written = ricuci_formats::write(
        format,
        &output.design,
        &WriteOptions {
            label: Some(design_name.to_owned()),
            date: Some(date.to_owned()),
            hoop: hoop.cloned(),
            trims: TrimMode::default(),
        },
    )?;
    Ok(OutFile {
        name: crate::files::proposed_file_name(design_name, format),
        bytes: written.bytes,
    })
}

/// The removable disks on this computer (module rules); empty in the
/// browser.
#[must_use]
pub fn drives() -> Vec<Drive> {
    // W0 placeholder of the P8 contracts: slice I lists them with sysinfo.
    Vec::new()
}

/// Writes `files` to `destination` (module rules), blocking. In the browser
/// use [`Sender`].
///
/// # Errors
///
/// [`SendError`], with nothing written for [`SendError::Exists`],
/// [`SendError::NoSpace`] and [`SendError::BadName`].
pub fn write_files(
    files: &[OutFile],
    destination: &Destination,
    replace: bool,
) -> Result<Vec<String>, SendError> {
    // W0 placeholder of the P8 contracts: slice I writes the body.
    let _ = (files, destination, replace);
    Err(SendError::Unsupported)
}

/// Runs sends off the interface thread, one at a time.
#[derive(Debug, Default)]
pub struct Sender {
    busy: bool,
}

impl Sender {
    /// A sender with nothing running.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A send is running.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Starts sending `files`; nothing happens while a send runs.
    pub fn start(
        &mut self,
        ctx: &eframe::egui::Context,
        files: Vec<OutFile>,
        destination: Destination,
        replace: bool,
    ) {
        // W0 placeholder of the P8 contracts: slice I writes the body.
        let _ = (ctx, files, destination, replace);
    }

    /// The events since the last call.
    pub fn poll(&mut self) -> Vec<SendEvent> {
        // W0 placeholder of the P8 contracts: slice I writes the body.
        Vec::new()
    }
}
