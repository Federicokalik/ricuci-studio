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
//!     lists it in [`SendError::Exists`] and nothing is written. An empty
//!     file is the leftover of a send that was cut short, not a design: it is
//!     replaced and not listed;
//!   - space: refused before writing when the free space of a drive is less
//!     than the bytes plus 64 KiB;
//!   - atomic write (temporary name, `sync_all`, rename, `sync_all` again
//!     under the final name), then the file is read back and compared byte by
//!     byte; a difference is [`SendError::Verify`]. The system may answer the
//!     read from its cache: the check is a best effort;
//!   - a destination that disappears (the key was pulled) is
//!     [`SendError::Missing`]; the files written before it are listed.
//! - **Background**: [`Sender`] runs the writes off the interface thread on
//!   the desktop and reports with [`SendEvent`], like [`crate::files::Files`];
//!   in the browser a download per file, one after the other.
//! - No network, ever: the Wi-Fi option is off with its reason (vision).

#[cfg(not(target_arch = "wasm32"))]
mod drives;
pub(crate) mod names;
#[cfg(not(target_arch = "wasm32"))]
mod write;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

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
/// browser. A disk without a label has its mount point as label. Every call
/// asks the system: not for every frame.
#[must_use]
pub fn drives() -> Vec<Drive> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        drives::list()
    }
    #[cfg(target_arch = "wasm32")]
    {
        Vec::new()
    }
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
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut written = Vec::with_capacity(files.len());
        write::run(files, destination, replace, &mut written)?;
        Ok(written)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (files, destination, replace);
        Err(SendError::Unsupported)
    }
}

/// Runs sends off the interface thread, one at a time.
#[derive(Debug, Default)]
pub struct Sender {
    /// The channel of the send that runs; [`Self::poll`] closes it.
    running: Option<Receiver<SendEvent>>,
    /// Object URLs of the last downloads, revoked at the next send.
    #[cfg(target_arch = "wasm32")]
    urls: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Sender {
    /// A sender with nothing running.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A send is running, or its result waits for [`Self::poll`].
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Starts sending `files`; nothing happens while a send runs.
    pub fn start(
        &mut self,
        ctx: &eframe::egui::Context,
        files: Vec<OutFile>,
        destination: Destination,
        replace: bool,
    ) {
        if self.is_busy() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.running = Some(rx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx = ctx.clone();
            // A thread that does not start drops `tx`: `poll` reports it.
            let _ = std::thread::Builder::new()
                .name("ricuci-send".to_owned())
                .spawn(move || {
                    let mut written = Vec::with_capacity(files.len());
                    let result = write::run(&files, &destination, replace, &mut written);
                    let _ = tx.send(finished(result, written));
                    ctx.request_repaint();
                });
        }
        #[cfg(target_arch = "wasm32")]
        {
            // The browser never replaces a download: it picks a free name.
            let _ = replace;
            self.start_downloads(ctx, files, &destination, tx);
        }
    }

    /// The events since the last call.
    pub fn poll(&mut self) -> Vec<SendEvent> {
        let Some(rx) = &self.running else {
            return Vec::new();
        };
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return Vec::new(),
            // The send ended without a word: never stay busy for ever.
            Err(TryRecvError::Disconnected) => SendEvent::Failed {
                error: SendError::Write(String::new()),
                written: Vec::new(),
            },
        };
        self.running = None;
        vec![event]
    }

    /// Downloads the files one after the other. The first starts inside the
    /// click; the others wait a moment, or some browsers keep only the last.
    #[cfg(target_arch = "wasm32")]
    fn start_downloads(
        &self,
        ctx: &eframe::egui::Context,
        files: Vec<OutFile>,
        destination: &Destination,
        tx: mpsc::Sender<SendEvent>,
    ) {
        for url in self.urls.take() {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
        let ctx = ctx.clone();
        let finish = move |result, written| {
            let _ = tx.send(finished(result, written));
            ctx.request_repaint();
        };
        let checked = if *destination == Destination::Download {
            names::check_names(&files)
        } else {
            Err(SendError::Unsupported)
        };
        if let Err(error) = checked {
            finish(Err(error), Vec::new());
            return;
        }
        let urls = std::rc::Rc::clone(&self.urls);
        let mut written = Vec::with_capacity(files.len());
        let download = move |file: OutFile| {
            let url = crate::files::download(&file.name, &file.bytes)
                .map_err(|()| SendError::Write(file.name.clone()))?;
            urls.borrow_mut().push(url);
            Ok(file.name)
        };
        let mut files = files.into_iter();
        if let Some(first) = files.next() {
            match download(first) {
                Ok(name) => written.push(name),
                Err(error) => {
                    finish(Err(error), written);
                    return;
                }
            }
        }
        wasm_bindgen_futures::spawn_local(async move {
            for file in files {
                pause().await;
                match download(file) {
                    Ok(name) => written.push(name),
                    Err(error) => {
                        finish(Err(error), written);
                        return;
                    }
                }
            }
            finish(Ok(()), written);
        });
    }
}

/// The event of a send that ended.
fn finished(result: Result<(), SendError>, written: Vec<String>) -> SendEvent {
    match result {
        Ok(()) => SendEvent::Done { names: written },
        Err(error) => SendEvent::Failed { error, written },
    }
}

/// Waits between two downloads.
#[cfg(target_arch = "wasm32")]
async fn pause() {
    const PAUSE_MS: i32 = 300;
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let waits = web_sys::window().is_some_and(|w| {
            w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, PAUSE_MS)
                .is_ok()
        });
        if !waits {
            let _ = resolve.call0(&eframe::wasm_bindgen::JsValue::NULL);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}
