// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files on the desktop and in the browser: dialogs, drag and drop, download
//! (ADR 0012, point 6).
//!
//! [`Files`] owns a channel of [`FileEvent`]s. A dialog or a dropped file runs
//! on its own thread on the desktop and on `spawn_local` in the browser; the
//! application drains the channel at every frame and asks for a repaint when an
//! event arrives.
//!
//! One dialog at a time: a second «Apri…» or «Salva come…» while a dialog is
//! open does nothing. Sizes are checked before reading wherever the platform
//! gives them, in the browser too.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;
use ricuci_formats::{Format, MAX_INPUT_LEN, READABLE, WarningCode};

use crate::i18n::tr;

/// Largest file the service reads: machine files are still limited by
/// [`MAX_INPUT_LEN`] when `document::open` parses them; `.ric` files have the
/// larger native limit (ADR 0014).
const MAX_READ_LEN: usize = if MAX_INPUT_LEN > ricuci_doc::native::MAX_FILE_BYTES {
    MAX_INPUT_LEN
} else {
    ricuci_doc::native::MAX_FILE_BYTES
};

/// Builds a native file dialog with the parent window attached.
#[cfg(not(target_arch = "wasm32"))]
pub type ParentHook = dyn Fn(rfd::FileDialog) -> rfd::FileDialog + Send + Sync;

/// Why a file operation failed before reaching the open or write code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileError {
    /// The file is larger than [`MAX_INPUT_LEN`] bytes.
    TooLarge,
    /// The platform could not read the file.
    DiskRead,
    /// The platform could not write the file.
    DiskWrite,
}

/// A failed dialog or drop, with the operation it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileFailure {
    /// Reading a picked or dropped file failed.
    Open {
        /// Name of the file, for the message.
        name: String,
        /// What went wrong.
        error: FileError,
    },
    /// Writing a saved file failed.
    Save {
        /// Format that was being written.
        format: Format,
        /// What went wrong.
        error: FileError,
    },
    /// Writing the native `.ric` file failed.
    SaveNative {
        /// What went wrong.
        error: FileError,
    },
    /// Writing the cut shape of an appliqué (SVG) failed.
    SaveCut {
        /// What went wrong.
        error: FileError,
    },
    /// Writing a PDF sheet failed (P8).
    SavePdf {
        /// What went wrong.
        error: FileError,
    },
    /// Writing a ZIP of converted files failed (P9).
    SaveZip {
        /// What went wrong.
        error: FileError,
    },
}

/// Most files one «Scegli i file» gives (P9, batch conversion).
pub const MAX_PICKED_FILES: usize = 500;

/// Most bytes one «Scegli i file» reads in all: the files after it come back
/// as [`FileError::TooLarge`] without being read.
pub const MAX_PICKED_BYTES: u64 = if cfg!(target_arch = "wasm32") {
    512 * 1024 * 1024
} else {
    1024 * 1024 * 1024
};

/// A file chosen with [`Files::pick_files`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    /// Name of the file.
    pub name: String,
    /// Its bytes, or why they could not be read.
    pub bytes: Result<Vec<u8>, FileError>,
    /// Path on the desktop.
    pub path: Option<PathBuf>,
}

/// Why «Stampa» could not show the PDF (P8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintFailure {
    /// The PDF could not be written to the folder of the prints, or the
    /// browser refused the new tab.
    Write,
    /// No program opened it.
    NoViewer,
}

/// Shows a PDF to print (ADR 0024, point 7). Desktop: the file gets a new
/// name in a folder only the user can open (`<data folder>/stampe/`) and opens
/// in the system viewer (`explorer.exe`, `open`, `xdg-open`, started without a
/// shell, the path as the only argument). Prints older than a day are removed.
/// Browser: a new tab with the PDF.
///
/// # Errors
///
/// [`PrintFailure`] when the file cannot be written or shown.
pub fn print_pdf(file_name: &str, bytes: &[u8]) -> Result<(), PrintFailure> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let folder = prints::folder().ok_or(PrintFailure::Write)?;
        let path = prints::write(&folder, file_name, bytes).map_err(|_| PrintFailure::Write)?;
        prints::open(&path)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = file_name;
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("application/pdf");
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
            .map_err(|_| PrintFailure::Write)?;
        let url =
            web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| PrintFailure::Write)?;
        let opened = web_sys::window()
            .and_then(|w| w.open_with_url_and_target(&url, "_blank").ok())
            .flatten();
        // The tab keeps its own copy: the URL is released once it loaded.
        match opened {
            Some(_) => Ok(()),
            None => {
                let _ = web_sys::Url::revoke_object_url(&url);
                Err(PrintFailure::NoViewer)
            }
        }
    }
}

/// What a dialog or a drop did, sent to the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileEvent {
    /// A file was read completely.
    Opened {
        /// Name of the file.
        name: String,
        /// Its bytes.
        bytes: Vec<u8>,
        /// Path on the desktop, when a dialog or a drop gave one.
        path: Option<PathBuf>,
    },
    /// A file was saved on disk or downloaded.
    Saved {
        /// Name of the saved file.
        name: String,
        /// What the writer had to change, to show with the message.
        warnings: Vec<WarningCode>,
    },
    /// A native `.ric` file was saved on disk or downloaded.
    SavedNative {
        /// Name of the saved file.
        name: String,
        /// Path on the desktop, when there is one.
        path: Option<PathBuf>,
    },
    /// The user closed the dialog without choosing a file.
    Cancelled,
    /// Opening or saving failed.
    Failed(FileFailure),
    /// A folder was chosen (desktop; P8, the destination of «Invia»).
    FolderPicked(PathBuf),
    /// Files were chosen with [`Files::pick_files`] (P9); at most
    /// [`MAX_PICKED_FILES`], the others are left out.
    FilesPicked(Vec<PickedFile>),
}

/// The file service owned by the application.
pub struct Files {
    tx: Sender<FileEvent>,
    rx: Receiver<FileEvent>,
    /// Set while a dialog is open.
    busy: Arc<AtomicBool>,
    /// Attaches the main window to the desktop file dialogs (ADR 0012).
    #[cfg(not(target_arch = "wasm32"))]
    parent: Option<Arc<ParentHook>>,
    /// Object URL of the last browser download, revoked at the next one.
    #[cfg(target_arch = "wasm32")]
    last_url: std::cell::RefCell<Option<String>>,
}

impl Files {
    /// Creates an empty service.
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            busy: Arc::new(AtomicBool::new(false)),
            #[cfg(not(target_arch = "wasm32"))]
            parent: None,
            #[cfg(target_arch = "wasm32")]
            last_url: std::cell::RefCell::new(None),
        }
    }

    /// Sets the parent window for the desktop dialogs.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_parent(&mut self, parent: Arc<ParentHook>) {
        self.parent = Some(parent);
    }

    /// Events that arrived since the last call.
    #[must_use]
    pub fn poll(&self) -> Vec<FileEvent> {
        self.rx.try_iter().collect()
    }

    /// `true` while a dialog is open.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Marks a dialog as open; `false` when one already is.
    fn begin(&self) -> bool {
        !self.busy.swap(true, Ordering::AcqRel)
    }

    /// Opens the file picker, unless a dialog is already open.
    pub fn open(&self, ctx: &egui::Context) {
        if !self.begin() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.open_desktop(ctx);
        #[cfg(target_arch = "wasm32")]
        self.open_browser(ctx);
    }

    /// Saves `bytes` in `format` under the proposed `file_name`; `warnings` go
    /// back with the event. Nothing happens while another dialog is open.
    pub fn save(
        &self,
        ctx: &egui::Context,
        format: Format,
        file_name: String,
        bytes: Vec<u8>,
        warnings: Vec<WarningCode>,
    ) {
        if !self.begin() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.save_desktop(ctx, format, file_name, bytes, warnings);
        #[cfg(target_arch = "wasm32")]
        self.save_browser(ctx, format, file_name, bytes, warnings);
    }

    /// Saves the native `.ric` file: asks for a path on the desktop, downloads
    /// it in the browser. Nothing happens while another dialog is open.
    pub fn save_native(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        if !self.begin() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.save_native_desktop(ctx, file_name, bytes);
        #[cfg(target_arch = "wasm32")]
        self.save_native_browser(ctx, file_name, bytes);
    }

    /// Saves the cut shape of an appliqué (an SVG document): asks for a path
    /// on the desktop, downloads it in the browser. Nothing happens while
    /// another dialog is open.
    pub fn save_svg(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        self.save_plain(
            ctx,
            file_name,
            bytes,
            (tr("applique.export_filter"), "svg"),
            |error| FileFailure::SaveCut { error },
        );
    }

    /// Saves a ZIP of converted files (P9): asks for a path on the desktop,
    /// downloads it in the browser.
    pub fn save_zip(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        self.save_plain(
            ctx,
            file_name,
            bytes,
            (tr("file.zip_filter"), "zip"),
            |error| FileFailure::SaveZip { error },
        );
    }

    /// Asks for many embroidery or `.ric` files (P9, batch conversion); each
    /// is read up to the size limit of an open file. Nothing happens while
    /// another dialog is open.
    pub fn pick_files(&self, ctx: &egui::Context) {
        if !self.begin() {
            return;
        }
        let tx = self.tx.clone();
        let busy = Arc::clone(&self.busy);
        let ctx = ctx.clone();
        let filter_name = tr("file.filter_name").to_owned();
        let extensions: Vec<&'static str> = ["ric", "svg"]
            .into_iter()
            .chain(READABLE.iter().map(|f| f.extension()))
            .collect();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let parent = self.parent.clone();
            std::thread::spawn(move || {
                let dialog = rfd::FileDialog::new().add_filter(filter_name, &extensions);
                let dialog = match &parent {
                    Some(attach) => attach(dialog),
                    None => dialog,
                };
                let event = match dialog.pick_files() {
                    None => FileEvent::Cancelled,
                    Some(paths) => {
                        let mut total: u64 = 0;
                        FileEvent::FilesPicked(
                            paths
                                .into_iter()
                                .take(MAX_PICKED_FILES)
                                .map(|path| {
                                    let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                                    let bytes = if total.saturating_add(size) > MAX_PICKED_BYTES {
                                        Err(FileError::TooLarge)
                                    } else {
                                        let read = read_path(&path);
                                        if let Ok(bytes) = &read {
                                            total = total.saturating_add(bytes.len() as u64);
                                        }
                                        read
                                    };
                                    PickedFile {
                                        name: file_name_of_path(&path),
                                        bytes,
                                        path: Some(path),
                                    }
                                })
                                .collect(),
                        )
                    }
                };
                busy.store(false, Ordering::Release);
                send(&tx, &ctx, event);
            });
        }
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let picked = rfd::AsyncFileDialog::new()
                .add_filter(filter_name, &extensions)
                .pick_files()
                .await;
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(handles) => {
                    let mut files = Vec::new();
                    let mut total: f64 = 0.0;
                    for handle in handles.into_iter().take(MAX_PICKED_FILES) {
                        let name = handle.file_name();
                        let size = handle.inner().size();
                        let bytes = if size > MAX_READ_LEN as f64
                            || total + size > MAX_PICKED_BYTES as f64
                        {
                            Err(FileError::TooLarge)
                        } else {
                            total += size;
                            let bytes = handle.read().await;
                            if bytes.len() > MAX_READ_LEN {
                                Err(FileError::TooLarge)
                            } else {
                                Ok(bytes)
                            }
                        };
                        files.push(PickedFile {
                            name,
                            bytes,
                            path: None,
                        });
                    }
                    FileEvent::FilesPicked(files)
                }
            };
            busy.store(false, Ordering::Release);
            send(&tx, &ctx, event);
        });
    }

    /// Asks for a folder on the desktop (P8: the destination of «Invia»);
    /// the answer comes back as [`FileEvent::FolderPicked`]. Nothing happens
    /// while another dialog is open, nor in the browser.
    pub fn pick_folder(&self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !self.begin() {
                return;
            }
            let tx = self.tx.clone();
            let busy = Arc::clone(&self.busy);
            let parent = self.parent.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let dialog = rfd::FileDialog::new();
                let dialog = match &parent {
                    Some(attach) => attach(dialog),
                    None => dialog,
                };
                let event = match dialog.pick_folder() {
                    None => FileEvent::Cancelled,
                    Some(path) => FileEvent::FolderPicked(path),
                };
                busy.store(false, Ordering::Release);
                send(&tx, &ctx, event);
            });
        }
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
    }

    /// Saves a PDF work sheet or placement print (P8, ADR 0024): asks for a
    /// path on the desktop, downloads it in the browser. Nothing happens
    /// while another dialog is open.
    pub fn save_pdf(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        self.save_plain(
            ctx,
            file_name,
            bytes,
            (tr("file.pdf_filter"), "pdf"),
            |error| FileFailure::SavePdf { error },
        );
    }

    /// A save with one filter: the dialog on the desktop, a download in the
    /// browser; `failure` names what failed.
    fn save_plain(
        &self,
        ctx: &egui::Context,
        file_name: String,
        bytes: Vec<u8>,
        filter: (&'static str, &'static str),
        failure: fn(FileError) -> FileFailure,
    ) {
        if !self.begin() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.tx.clone();
            let busy = Arc::clone(&self.busy);
            let parent = self.parent.clone();
            let ctx = ctx.clone();
            let (filter_name, extension) = filter;
            std::thread::spawn(move || {
                let dialog = rfd::FileDialog::new()
                    .add_filter(filter_name, &[extension])
                    .set_file_name(&file_name);
                let dialog = match &parent {
                    Some(attach) => attach(dialog),
                    None => dialog,
                };
                let event = match dialog.save_file() {
                    None => FileEvent::Cancelled,
                    Some(path) => match write_atomic(&path, &bytes) {
                        Ok(()) => FileEvent::Saved {
                            name: file_name_of_path(&path),
                            warnings: Vec::new(),
                        },
                        Err(error) => FileEvent::Failed(failure(error)),
                    },
                };
                busy.store(false, Ordering::Release);
                send(&tx, &ctx, event);
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = filter;
            let event = match download(&file_name, &bytes) {
                Ok(url) => {
                    if let Some(old) = self.last_url.replace(Some(url)) {
                        let _ = web_sys::Url::revoke_object_url(&old);
                    }
                    FileEvent::Saved {
                        name: file_name,
                        warnings: Vec::new(),
                    }
                }
                Err(()) => FileEvent::Failed(failure(FileError::DiskWrite)),
            };
            self.busy.store(false, Ordering::Release);
            send(&self.tx, ctx, event);
        }
    }

    /// Writes the native `.ric` file to an existing `path` on the desktop,
    /// without asking; in the browser it is a download. Nothing happens while
    /// another dialog is open.
    pub fn save_native_to(
        &self,
        ctx: &egui::Context,
        path: PathBuf,
        file_name: String,
        bytes: Vec<u8>,
    ) {
        if !self.begin() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.save_native_to_desktop(ctx, path, file_name, bytes);
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            self.save_native_browser(ctx, file_name, bytes);
        }
    }

    /// Reads a file dropped on the window.
    pub fn dropped(&self, ctx: &egui::Context, file: egui::DroppedFileHandle) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let name = dropped_name(&file);
                let path = file.path().to_path_buf();
                let event = match read_path(&path) {
                    Ok(bytes) => FileEvent::Opened {
                        name,
                        bytes,
                        path: Some(path),
                    },
                    Err(error) => FileEvent::Failed(FileFailure::Open { name, error }),
                };
                send(&tx, &ctx, event);
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let name = dropped_name(&file);
                // The browser gives the size: refuse before reading.
                if file
                    .web_file()
                    .is_some_and(|f| f.size() > MAX_READ_LEN as f64)
                {
                    let error = FileError::TooLarge;
                    send(
                        &tx,
                        &ctx,
                        FileEvent::Failed(FileFailure::Open { name, error }),
                    );
                    return;
                }
                let event = match file.bytes_async().await {
                    Ok(bytes) if bytes.len() > MAX_READ_LEN => {
                        FileEvent::Failed(FileFailure::Open {
                            name,
                            error: FileError::TooLarge,
                        })
                    }
                    Ok(bytes) => FileEvent::Opened {
                        name,
                        bytes,
                        path: None,
                    },
                    Err(_) => FileEvent::Failed(FileFailure::Open {
                        name,
                        error: FileError::DiskRead,
                    }),
                };
                send(&tx, &ctx, event);
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_desktop(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let busy = Arc::clone(&self.busy);
        let parent = self.parent.clone();
        let ctx = ctx.clone();
        let filter_name = tr("file.filter_name").to_owned();
        let extensions: Vec<&'static str> = ["ric", "svg"]
            .into_iter()
            .chain(READABLE.iter().map(|f| f.extension()))
            .collect();
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new().add_filter(filter_name, &extensions);
            let dialog = match &parent {
                Some(attach) => attach(dialog),
                None => dialog,
            };
            let picked = dialog.pick_file();
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(path) => {
                    let name = file_name_of_path(&path);
                    match read_path(&path) {
                        Ok(bytes) => FileEvent::Opened {
                            name,
                            bytes,
                            path: Some(path),
                        },
                        Err(error) => FileEvent::Failed(FileFailure::Open { name, error }),
                    }
                }
            };
            busy.store(false, Ordering::Release);
            send(&tx, &ctx, event);
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn open_browser(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let busy = Arc::clone(&self.busy);
        let ctx = ctx.clone();
        let filter_name = tr("file.filter_name").to_owned();
        let extensions: Vec<&'static str> = ["ric", "svg"]
            .into_iter()
            .chain(READABLE.iter().map(|f| f.extension()))
            .collect();
        wasm_bindgen_futures::spawn_local(async move {
            let picked = rfd::AsyncFileDialog::new()
                .add_filter(filter_name, &extensions)
                .pick_file()
                .await;
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(handle) => {
                    let name = handle.file_name();
                    // A picked handle is readable, so `inner` is the file;
                    // the browser gives its size before reading.
                    if handle.inner().size() > MAX_READ_LEN as f64 {
                        FileEvent::Failed(FileFailure::Open {
                            name,
                            error: FileError::TooLarge,
                        })
                    } else {
                        let bytes = handle.read().await;
                        if bytes.len() > MAX_READ_LEN {
                            FileEvent::Failed(FileFailure::Open {
                                name,
                                error: FileError::TooLarge,
                            })
                        } else {
                            FileEvent::Opened {
                                name,
                                bytes,
                                path: None,
                            }
                        }
                    }
                }
            };
            busy.store(false, Ordering::Release);
            send(&tx, &ctx, event);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_desktop(
        &self,
        ctx: &egui::Context,
        format: Format,
        file_name: String,
        bytes: Vec<u8>,
        warnings: Vec<WarningCode>,
    ) {
        let tx = self.tx.clone();
        let busy = Arc::clone(&self.busy);
        let parent = self.parent.clone();
        let ctx = ctx.clone();
        let filter_name = format_label(format);
        let extension = format.extension();
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new()
                .add_filter(filter_name, &[extension])
                .set_file_name(&file_name);
            let dialog = match &parent {
                Some(attach) => attach(dialog),
                None => dialog,
            };
            let picked = dialog.save_file();
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(path) => match write_atomic(&path, &bytes) {
                    Ok(()) => FileEvent::Saved {
                        name: file_name_of_path(&path),
                        warnings,
                    },
                    Err(error) => FileEvent::Failed(FileFailure::Save { format, error }),
                },
            };
            busy.store(false, Ordering::Release);
            send(&tx, &ctx, event);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_native_desktop(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        let tx = self.tx.clone();
        let busy = Arc::clone(&self.busy);
        let parent = self.parent.clone();
        let ctx = ctx.clone();
        let filter_name = tr("file.filter_native").to_owned();
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new()
                .add_filter(filter_name, &["ric"])
                .set_file_name(&file_name);
            let dialog = match &parent {
                Some(attach) => attach(dialog),
                None => dialog,
            };
            let picked = dialog.save_file();
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(path) => match write_atomic(&path, &bytes) {
                    Ok(()) => FileEvent::SavedNative {
                        name: file_name_of_path(&path),
                        path: Some(path),
                    },
                    Err(error) => FileEvent::Failed(FileFailure::SaveNative { error }),
                },
            };
            busy.store(false, Ordering::Release);
            send(&tx, &ctx, event);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_native_to_desktop(
        &self,
        ctx: &egui::Context,
        path: PathBuf,
        file_name: String,
        bytes: Vec<u8>,
    ) {
        let tx = self.tx.clone();
        let busy = Arc::clone(&self.busy);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let name = if file_name.is_empty() {
                file_name_of_path(&path)
            } else {
                file_name
            };
            let event = match write_atomic(&path, &bytes) {
                Ok(()) => FileEvent::SavedNative {
                    name,
                    path: Some(path),
                },
                Err(error) => FileEvent::Failed(FileFailure::SaveNative { error }),
            };
            busy.store(false, Ordering::Release);
            send(&tx, &ctx, event);
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn save_native_browser(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        let event = match download(&file_name, &bytes) {
            Ok(url) => {
                if let Some(old) = self.last_url.replace(Some(url)) {
                    let _ = web_sys::Url::revoke_object_url(&old);
                }
                FileEvent::SavedNative {
                    name: file_name,
                    path: None,
                }
            }
            Err(()) => FileEvent::Failed(FileFailure::SaveNative {
                error: FileError::DiskWrite,
            }),
        };
        self.busy.store(false, Ordering::Release);
        send(&self.tx, ctx, event);
    }

    /// The browser saves by downloading, straight from the click on the format.
    ///
    /// No dialog: `rfd`'s browser dialog runs after the click has lost its
    /// user activation and then shows its own English prompt with an extra
    /// click. A download started inside the click needs none.
    #[cfg(target_arch = "wasm32")]
    fn save_browser(
        &self,
        ctx: &egui::Context,
        format: Format,
        file_name: String,
        bytes: Vec<u8>,
        warnings: Vec<WarningCode>,
    ) {
        let event = match download(&file_name, &bytes) {
            Ok(url) => {
                // The previous object URL is no longer needed: its download
                // started a whole save ago.
                if let Some(old) = self.last_url.replace(Some(url)) {
                    let _ = web_sys::Url::revoke_object_url(&old);
                }
                FileEvent::Saved {
                    name: file_name,
                    warnings,
                }
            }
            Err(()) => FileEvent::Failed(FileFailure::Save {
                format,
                error: FileError::DiskWrite,
            }),
        };
        self.busy.store(false, Ordering::Release);
        send(&self.tx, ctx, event);
    }
}

/// Starts the download of `bytes` as `file_name` and returns the object URL,
/// to revoke later.
#[cfg(target_arch = "wasm32")]
pub(crate) fn download(file_name: &str, bytes: &[u8]) -> Result<String, ()> {
    use eframe::wasm_bindgen::JsCast as _;

    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/octet-stream");
    let blob =
        web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).map_err(|_| ())?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| ())?;
    let anchor = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.create_element("a").ok())
        .and_then(|e| e.dyn_into::<web_sys::HtmlAnchorElement>().ok())
        .ok_or(())?;
    anchor.set_href(&url);
    anchor.set_download(file_name);
    anchor.click();
    Ok(url)
}

impl Default for Files {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Files")
            .field("busy", &self.is_busy())
            .finish_non_exhaustive()
    }
}

/// Sends an event and wakes the application to read it.
fn send(tx: &Sender<FileEvent>, ctx: &egui::Context, event: FileEvent) {
    let _ = tx.send(event);
    ctx.request_repaint();
}

/// Name of a dropped file, from its path.
fn dropped_name(file: &egui::DroppedFileHandle) -> String {
    file.path()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Name of a file from its path, for messages.
#[must_use]
pub fn file_name_of_path(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Reads a regular file from disk, at most [`MAX_INPUT_LEN`] bytes.
///
/// The size comes from the open handle, so the check and the read see the
/// same file. Devices, pipes and folders are refused: their size says
/// nothing about what a read returns.
///
/// # Errors
///
/// [`FileError::TooLarge`] or [`FileError::DiskRead`].
#[cfg(not(target_arch = "wasm32"))]
pub fn read_path(path: &std::path::Path) -> Result<Vec<u8>, FileError> {
    use std::io::Read as _;

    // A FIFO or a device would block the open itself: only regular files
    // are opened (review P9). The handle is checked again after the open.
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(FileError::DiskRead);
    }
    let file = std::fs::File::open(path).map_err(|_| FileError::DiskRead)?;
    let metadata = file.metadata().map_err(|_| FileError::DiskRead)?;
    if !metadata.is_file() {
        return Err(FileError::DiskRead);
    }
    let limit = MAX_READ_LEN as u64;
    if metadata.len() > limit {
        return Err(FileError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FileError::DiskRead)?;
    if bytes.len() > MAX_READ_LEN {
        return Err(FileError::TooLarge);
    }
    Ok(bytes)
}

/// Writes `bytes` to a new temporary file next to `path`, down to the disk,
/// then renames it over `path`: a failed write leaves an existing file as it
/// was, and no temporary file.
///
/// # Errors
///
/// [`FileError::DiskWrite`].
#[cfg(not(target_arch = "wasm32"))]
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<(), FileError> {
    use std::io::Write as _;

    let (temporary, mut file) = create_temporary(path).map_err(|_| FileError::DiskWrite)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    // Windows does not rename an open file.
    drop(file);
    if written
        .and_then(|()| std::fs::rename(&temporary, path))
        .is_err()
    {
        let _ = std::fs::remove_file(&temporary);
        return Err(FileError::DiskWrite);
    }
    // The new name is in the folder, which has its own cache on Unix. Not
    // every file system can sync a folder, and the file is already in place.
    #[cfg(unix)]
    if let Some(folder) = path.parent() {
        let folder = if folder.as_os_str().is_empty() {
            std::path::Path::new(".")
        } else {
            folder
        };
        let _ = std::fs::File::open(folder).and_then(|f| f.sync_all());
    }
    Ok(())
}

/// Creates `.<name>.<pid>.<counter>.ricuci-tmp` next to `path`. `create_new`
/// never follows a link and never takes a file that is already there.
#[cfg(not(target_arch = "wasm32"))]
fn create_temporary(path: &std::path::Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::io::{Error, ErrorKind};
    use std::sync::atomic::AtomicU64;

    /// Names tried when a crash left files with the same process id.
    const ATTEMPTS: usize = 100;
    /// A longer name is cut here, to stay within the 255 bytes of the disks.
    const MAX_NAME_CHARS: usize = 50;
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let name = path
        .file_name()
        .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?
        .to_string_lossy();
    let name: String = name.chars().take(MAX_NAME_CHARS).collect();
    let pid = std::process::id();
    for _ in 0..ATTEMPTS {
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_file_name(format!(".{name}.{pid}.{counter}.ricuci-tmp"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// The PDFs of «Stampa» on the desktop.
#[cfg(not(target_arch = "wasm32"))]
mod prints {
    use std::fs::{self, OpenOptions};
    use std::io::{self, ErrorKind, Write as _};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Duration;

    use super::{PrintFailure, clean_stem};

    /// How long a print stays in the folder.
    const KEEP: Duration = Duration::from_secs(24 * 60 * 60);
    /// Most prints with the same name in the folder.
    const MAX_COPIES: u32 = 9999;

    /// Where the prints go; `None` when no folder is only the user's.
    pub(super) fn folder() -> Option<PathBuf> {
        let private = if cfg!(any(target_os = "windows", target_os = "macos")) {
            // The temporary folder of these systems belongs to the user.
            Some(std::env::temp_dir())
        } else {
            std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        };
        choose_folder(crate::fonts_online::cache::data_dir(), private)
    }

    /// `stampe` in the data folder, or a folder of ours in `private` when
    /// that is an absolute path.
    pub(super) fn choose_folder(
        data: Option<PathBuf>,
        private: Option<PathBuf>,
    ) -> Option<PathBuf> {
        data.map(|folder| folder.join("stampe")).or_else(|| {
            private
                .filter(|folder| folder.is_absolute())
                .map(|folder| folder.join("ricuci-stampe"))
        })
    }

    /// Writes a print under a name not used yet, so a viewer that keeps an
    /// earlier one open does not matter. Removes the old prints.
    pub(super) fn write(folder: &Path, file_name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        create_private(folder)?;
        remove_old(folder);
        // `explorer.exe` reads a comma as the end of an argument.
        let stem = file_name.trim_end_matches(".pdf").replace([',', ';'], " ");
        let stem = clean_stem(&stem);
        for copy in 1..=MAX_COPIES {
            let path = folder.join(format!("{stem} {copy}.pdf"));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = match options.open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let result = file.write_all(bytes);
            drop(file);
            if let Err(e) = result {
                let _ = fs::remove_file(&path);
                return Err(e);
            }
            return Ok(path);
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    /// Creates `folder` for the user only. A link in its place is refused.
    fn create_private(folder: &Path) -> io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(folder)?;
        let metadata = fs::symlink_metadata(folder)?;
        if !metadata.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            // Fails on a folder of another user.
            if metadata.permissions().mode() & 0o077 != 0 {
                fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
            }
        }
        Ok(())
    }

    /// Removes the prints older than [`KEEP`]: regular files with a name
    /// [`write`] gives. One that does not go away stays for the next time.
    fn remove_old(folder: &Path) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            // The metadata of an entry does not follow links.
            let old = entry.metadata().is_ok_and(|m| {
                m.is_file()
                    && m.modified()
                        .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > KEEP))
            });
            if old && entry.file_name().to_str().is_some_and(is_print_name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// `true` for `<name> <n>.pdf` as [`write`] makes it.
    pub(super) fn is_print_name(name: &str) -> bool {
        name.strip_suffix(".pdf")
            .and_then(|name| name.rsplit_once(' '))
            .is_some_and(|(stem, copy)| {
                !stem.contains([',', ';'])
                    && clean_stem(stem) == stem
                    && copy
                        .parse::<u32>()
                        .is_ok_and(|n| (1..=MAX_COPIES).contains(&n) && n.to_string() == copy)
            })
    }

    /// Opens `path` in the system viewer, without waiting for it.
    pub(super) fn open(path: &Path) -> Result<(), PrintFailure> {
        let viewer = if cfg!(target_os = "windows") {
            explorer(std::env::var_os("SystemRoot").map(PathBuf::from))
                .ok_or(PrintFailure::NoViewer)?
        } else if cfg!(target_os = "macos") {
            PathBuf::from("open")
        } else {
            PathBuf::from("xdg-open")
        };
        let mut child = Command::new(viewer)
            .arg(path)
            .spawn()
            .map_err(|_| PrintFailure::NoViewer)?;
        // Unix keeps a process that ended until someone waits for it.
        let _ = std::thread::Builder::new()
            .name("ricuci-viewer".to_owned())
            .spawn(move || child.wait());
        Ok(())
    }

    /// `explorer.exe` by its full path: a name alone is also searched in
    /// other folders.
    pub(super) fn explorer(system_root: Option<PathBuf>) -> Option<PathBuf> {
        system_root
            .filter(|root| root.is_absolute())
            .map(|root| root.join("explorer.exe"))
    }
}

/// Name of a format in the «Salva come…» menu: the extension in capitals.
#[must_use]
pub fn format_label(format: Format) -> String {
    format.extension().to_uppercase()
}

/// Longest stem of a proposed file name, in characters.
pub const MAX_STEM_CHARS: usize = 120;
/// Longest name before the extension, bytes: USB keys (FAT, exFAT) and
/// most file systems take 255, and the send refuses names over 200 (P8).
pub const MAX_STEM_BYTES: usize = 180;

/// Proposed name of a saved file, then the extension of `format`:
///
/// - the document name without the characters Windows forbids, the control
///   characters and the invisible ones (a direction mark can make a name
///   read backwards);
/// - trimmed, also of trailing dots, and cut at [`MAX_STEM_CHARS`] and
///   [`MAX_STEM_BYTES`], on a character boundary;
/// - a name Windows reserves for a device (`CON`, `NUL`, `COM1`, …) gets a
///   `_` in front;
/// - nothing left becomes `ricamo`.
#[must_use]
pub fn proposed_file_name(document_name: &str, format: Format) -> String {
    format!("{}.{}", clean_stem(document_name), format.extension())
}

/// Proposed name of a native `.ric` file: the document name made safe, with
/// the `ric` extension.
#[must_use]
pub fn proposed_native_name(document_name: &str) -> String {
    format!("{}.ric", clean_stem(document_name))
}

fn clean_stem(document_name: &str) -> String {
    let cleaned: String = document_name
        .chars()
        .filter(|c| !is_forbidden_in_name(*c))
        .take(MAX_STEM_CHARS)
        .scan(0usize, |bytes, c| {
            *bytes += c.len_utf8();
            (*bytes <= MAX_STEM_BYTES).then_some(c)
        })
        .collect();
    let stem = cleaned.trim().trim_end_matches(['.', ' ']);
    let stem = if stem.is_empty() { "ricamo" } else { stem };
    let reserved = is_reserved_name(stem);
    format!("{}{stem}", if reserved { "_" } else { "" })
}

/// `true` when `path` has the `.ric` extension, in any case.
#[must_use]
pub fn has_native_extension(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ric"))
}

/// Control characters, what Windows forbids (the separators and `:`, which
/// opens a drive or a hidden stream), and the invisible characters: direction
/// marks, zero-width characters, line and paragraph separators. The one rule
/// for the proposed names and for the send.
pub(crate) fn is_forbidden_in_name(c: char) -> bool {
    c.is_control()
        || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        || matches!(
            c,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

/// `true` for the names Windows keeps for devices, with or without an
/// extension, in any case. The one rule for the proposed names and for the
/// send.
pub(crate) fn is_reserved_name(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    base.strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|port| {
            let mut chars = port.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
                && chars.next().is_none()
        })
}

/// UTC date as `YYYYMMDDHHmmss` (the date JEF stores) from Unix seconds.
#[must_use]
pub fn stamp_from_unix_seconds(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = time / 3_600;
    let minute = (time % 3_600) / 60;
    let second = time % 60;
    format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}")
}

/// Civil date `(year, month, day)` of `days` since 1970-01-01 (Howard
/// Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Current UTC time as `YYYYMMDDHHmmss`.
#[must_use]
pub fn now_stamp() -> String {
    stamp_from_unix_seconds(now_unix_seconds())
}

/// UTC date as ISO 8601 (`2026-12-19T10:30:00Z`) from Unix seconds; the
/// `saved_at` of the `.ric` file (ADR 0014).
#[must_use]
pub fn iso_from_unix_seconds(seconds: i64) -> String {
    let stamp = stamp_from_unix_seconds(seconds);
    format!(
        "{}-{}-{}T{}:{}:{}Z",
        &stamp[0..4],
        &stamp[4..6],
        &stamp[6..8],
        &stamp[8..10],
        &stamp[10..12],
        &stamp[12..14]
    )
}

/// Current UTC time as ISO 8601 (`2026-12-19T10:30:00Z`).
#[must_use]
pub fn now_iso_utc() -> String {
    iso_from_unix_seconds(now_unix_seconds())
}

/// Current UTC time, seconds since 1970.
#[must_use]
pub fn now_unix_seconds() -> i64 {
    #[cfg(not(target_arch = "wasm32"))]
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        });
    #[cfg(target_arch = "wasm32")]
    let seconds = eframe::web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0, |performance| {
            let millis = performance.time_origin() + performance.now();
            let seconds = (millis / 1_000.0).floor();
            if seconds.is_finite() && seconds >= 0.0 {
                #[allow(clippy::cast_possible_truncation)]
                let out = seconds as i64;
                out
            } else {
                0
            }
        });
    seconds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_read_in_capitals() {
        assert_eq!(format_label(Format::Pes), "PES");
        assert_eq!(format_label(Format::Vp3), "VP3");
    }

    #[test]
    fn the_epoch_is_a_valid_jef_date() {
        assert_eq!(stamp_from_unix_seconds(0), "19700101000000");
    }

    #[test]
    fn a_date_of_2026_is_written_in_utc() {
        // 2026-12-18 12:34:56 UTC.
        assert_eq!(stamp_from_unix_seconds(1_797_597_296), "20261218123456");
    }

    #[test]
    fn a_leap_day_is_written() {
        // 2024-02-29 00:00:00 UTC.
        assert_eq!(stamp_from_unix_seconds(1_709_164_800), "20240229000000");
    }

    #[test]
    fn a_date_before_the_epoch_stays_valid() {
        // One day before 1970-01-01.
        assert_eq!(stamp_from_unix_seconds(-86_400), "19691231000000");
    }

    #[test]
    fn the_iso_date_of_the_native_file_is_in_utc() {
        assert_eq!(iso_from_unix_seconds(0), "1970-01-01T00:00:00Z");
        // 2026-12-18 12:34:56 UTC.
        assert_eq!(iso_from_unix_seconds(1_797_597_296), "2026-12-18T12:34:56Z");
        assert_eq!(now_iso_utc().len(), 20);
        assert!(now_iso_utc().ends_with('Z'));
    }

    #[test]
    fn the_proposed_name_drops_forbidden_characters_and_trims() {
        assert_eq!(
            proposed_file_name("  a<b>c:d\"e/f\\g|h?i*j\u{7}  ", Format::Pes),
            "abcdefghij.pes"
        );
        assert_eq!(
            proposed_file_name("  Unicorno  ", Format::Jef),
            "Unicorno.jef"
        );
    }

    #[test]
    fn reserved_names_direction_marks_and_long_names_are_made_safe() {
        assert_eq!(proposed_file_name("NUL", Format::Pes), "_NUL.pes");
        assert_eq!(proposed_file_name("com1", Format::Dst), "_com1.dst");
        assert_eq!(proposed_file_name("con.txt", Format::Dst), "_con.txt.dst");
        assert_eq!(proposed_file_name("Console", Format::Dst), "Console.dst");
        assert_eq!(
            proposed_file_name("gpj.\u{202E}evil", Format::Pes),
            "gpj.evil.pes"
        );
        assert_eq!(proposed_file_name("fine. . ", Format::Jef), "fine.jef");
        let long = proposed_file_name(&"x".repeat(500), Format::Pes);
        assert_eq!(long.chars().count(), MAX_STEM_CHARS + 4);
        let wide = proposed_file_name(&"\u{1F9F5}".repeat(120), Format::Pes);
        assert!(wide.len() <= MAX_STEM_BYTES + 4, "{}", wide.len());
        assert!(wide.ends_with(".pes"));
    }

    #[test]
    fn invisible_characters_are_dropped() {
        for c in [
            '\u{061C}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{2028}',
            '\u{2029}', '\u{202A}', '\u{202E}', '\u{2066}', '\u{2069}', '\u{FEFF}',
        ] {
            assert_eq!(
                proposed_file_name(&format!("Ro{c}sa"), Format::Pes),
                "Rosa.pes",
                "{c:?}"
            );
        }
        // A device name hidden behind one is still found.
        assert_eq!(proposed_file_name("NU\u{200B}L", Format::Pes), "_NUL.pes");
        assert_eq!(proposed_file_name("COM¹", Format::Pes), "_COM¹.pes");
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn temp_folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ricuci-files-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn names_in(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_failed_atomic_write_leaves_no_temporary_file() {
        let dir = temp_folder("atomic");
        // A folder with something inside is never replaced by a file.
        std::fs::create_dir_all(dir.join("taken/user")).unwrap();
        assert_eq!(
            write_atomic(&dir.join("taken"), b"x"),
            Err(FileError::DiskWrite)
        );
        assert_eq!(names_in(&dir), ["taken"]);
        assert_eq!(
            write_atomic(&dir.join("missing/a"), b"x"),
            Err(FileError::DiskWrite)
        );
        // The longest name a disk takes has room for its temporary file.
        let long = "x".repeat(200);
        write_atomic(&dir.join(&long), b"x").unwrap();
        assert_eq!(names_in(&dir), ["taken", &long]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn two_temporary_files_of_a_path_are_different() {
        let dir = temp_folder("temporary");
        let (first, _) = create_temporary(&dir.join("a.ric")).unwrap();
        let (second, _) = create_temporary(&dir.join("a.ric")).unwrap();
        assert_ne!(first, second);
        for path in [first, second] {
            let name = file_name_of_path(&path);
            let start = format!(".a.ric.{}.", std::process::id());
            assert!(name.starts_with(&start), "{name}");
            assert!(name.ends_with(".ricuci-tmp"), "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn every_print_is_a_new_file() {
        let dir = temp_folder("prints").join("data/stampe");
        let first = prints::write(&dir, "Rosa, blu; 1.pdf", b"one").unwrap();
        // A viewer keeps the first one open.
        let open = std::fs::File::open(&first).unwrap();
        let second = prints::write(&dir, "Rosa, blu; 1.pdf", b"two").unwrap();
        drop(open);
        assert_eq!(names_in(&dir), ["Rosa  blu  1 1.pdf", "Rosa  blu  1 2.pdf"]);
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        for path in [&first, &second] {
            assert!(prints::is_print_name(&file_name_of_path(path)));
        }
        let device = prints::write(&dir, "NUL,.pdf", b"").unwrap();
        assert_eq!(file_name_of_path(&device), "_NUL 1.pdf");
        std::fs::remove_dir_all(dir.join("../..")).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_our_old_prints_are_removed() {
        use std::time::{Duration, SystemTime};

        let dir = temp_folder("old-prints");
        let hours = |n: u64| SystemTime::now() - Duration::from_secs(n * 3600);
        for (name, time) in [
            ("Rosa 1.pdf", hours(25)),
            ("Rosa 2.pdf", hours(23)),
            ("Fattura.pdf", hours(99)),
            ("Rosa 01.pdf", hours(99)),
            ("Rosa 1.txt", hours(99)),
        ] {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_modified(time).unwrap();
        }
        std::fs::create_dir(dir.join("Cartella 1.pdf")).unwrap();
        prints::write(&dir, "Viola.pdf", b"x").unwrap();
        assert_eq!(
            names_in(&dir),
            [
                "Cartella 1.pdf",
                "Fattura.pdf",
                "Rosa 01.pdf",
                "Rosa 1.txt",
                "Rosa 2.pdf",
                "Viola 1.pdf"
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn prints_go_only_to_a_folder_of_the_user() {
        let root = std::env::temp_dir();
        assert_eq!(
            prints::choose_folder(Some(root.join("data")), Some(root.clone())),
            Some(root.join("data/stampe"))
        );
        assert_eq!(
            prints::choose_folder(None, Some(root.clone())),
            Some(root.join("ricuci-stampe"))
        );
        assert_eq!(prints::choose_folder(None, Some("run".into())), None);
        assert_eq!(prints::choose_folder(None, None), None);

        assert_eq!(
            prints::explorer(Some(root.clone())),
            Some(root.join("explorer.exe"))
        );
        assert_eq!(prints::explorer(Some("Windows".into())), None);
        assert_eq!(prints::explorer(None), None);
    }

    #[cfg(unix)]
    #[test]
    fn prints_are_private_and_never_go_through_a_link() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = temp_folder("private");
        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        for folder in [open.clone(), dir.join("new")] {
            let path = prints::write(&folder, "a.pdf", b"x").unwrap();
            assert_eq!(mode(&folder), 0o700);
            assert_eq!(mode(&path), 0o600);
        }
        symlink(&open, dir.join("link")).unwrap();
        assert!(prints::write(&dir.join("link"), "a.pdf", b"x").is_err());
        assert_eq!(names_in(&open), ["a 1.pdf"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reading_refuses_folders_and_large_files_and_saving_replaces() {
        let dir = std::env::temp_dir().join(format!("ricuci-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_path(&dir), Err(FileError::DiskRead));

        let target = dir.join("a.dst");
        write_atomic(&target, b"first").unwrap();
        write_atomic(&target, b"second").unwrap();
        assert_eq!(read_path(&target).unwrap(), b"second");
        assert_eq!(names_in(&dir), ["a.dst"]);

        let big = dir.join("big.dst");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(MAX_READ_LEN as u64 + 1).unwrap();
        drop(file);
        assert_eq!(read_path(&big), Err(FileError::TooLarge));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_empty_name_becomes_ricamo() {
        assert_eq!(proposed_file_name("", Format::Dst), "ricamo.dst");
        assert_eq!(proposed_file_name("  \t\u{1}  ", Format::Vp3), "ricamo.vp3");
        assert_eq!(proposed_native_name("Rosa canina"), "Rosa canina.ric");
        assert_eq!(proposed_native_name("NUL"), "_NUL.ric");
        assert!(has_native_extension(std::path::Path::new("a.RIC")));
        assert!(!has_native_extension(std::path::Path::new("a.pes")));
    }
}
