// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files on the desktop and in the browser: dialogs, drag and drop, download
//! (ADR 0012, point 6).
//!
//! [`Files`] owns a channel of [`FileEvent`]s. A dialog or a dropped file runs
//! on its own thread on the desktop and on `spawn_local` in the browser; the
//! application drains the channel at every frame and asks for a repaint when an
//! event arrives.

use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;
use ricuci_formats::{Format, MAX_INPUT_LEN, READABLE};

use crate::i18n::tr;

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
    },
    /// A file was saved on disk or downloaded.
    Saved {
        /// Name of the saved file.
        name: String,
    },
    /// The user closed the dialog without choosing a file.
    Cancelled,
    /// Opening or saving failed.
    Failed(FileFailure),
}

/// The file service owned by the application.
#[derive(Debug)]
pub struct Files {
    tx: Sender<FileEvent>,
    rx: Receiver<FileEvent>,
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
            #[cfg(target_arch = "wasm32")]
            last_url: std::cell::RefCell::new(None),
        }
    }

    /// Events that arrived since the last call.
    #[must_use]
    pub fn poll(&self) -> Vec<FileEvent> {
        self.rx.try_iter().collect()
    }

    /// Opens the file picker.
    pub fn open(&self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        self.open_desktop(ctx);
        #[cfg(target_arch = "wasm32")]
        self.open_browser(ctx);
    }

    /// Saves `bytes` in `format` under the proposed `file_name`.
    pub fn save(&self, ctx: &egui::Context, format: Format, file_name: String, bytes: Vec<u8>) {
        #[cfg(not(target_arch = "wasm32"))]
        self.save_desktop(ctx, format, file_name, bytes);
        #[cfg(target_arch = "wasm32")]
        self.save_browser(ctx, format, file_name, bytes);
    }

    /// Reads a file dropped on the window.
    pub fn dropped(&self, ctx: &egui::Context, file: egui::DroppedFileHandle) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let name = dropped_name(&file);
                let event = match read_path(file.path()) {
                    Ok(bytes) => FileEvent::Opened { name, bytes },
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
                let event = match file.bytes_async().await {
                    Ok(bytes) if bytes.len() > MAX_INPUT_LEN => {
                        FileEvent::Failed(FileFailure::Open {
                            name,
                            error: FileError::TooLarge,
                        })
                    }
                    Ok(bytes) => FileEvent::Opened { name, bytes },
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
        let ctx = ctx.clone();
        let filter_name = tr("file.filter_name").to_owned();
        let extensions: Vec<&'static str> = READABLE.iter().map(|f| f.extension()).collect();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .add_filter(filter_name, &extensions)
                .pick_file();
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(path) => {
                    let name = file_name_of_path(&path);
                    match read_path(&path) {
                        Ok(bytes) => FileEvent::Opened { name, bytes },
                        Err(error) => FileEvent::Failed(FileFailure::Open { name, error }),
                    }
                }
            };
            send(&tx, &ctx, event);
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn open_browser(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let filter_name = tr("file.filter_name").to_owned();
        let extensions: Vec<&'static str> = READABLE.iter().map(|f| f.extension()).collect();
        wasm_bindgen_futures::spawn_local(async move {
            let picked = rfd::AsyncFileDialog::new()
                .add_filter(filter_name, &extensions)
                .pick_file()
                .await;
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(handle) => {
                    let name = handle.file_name();
                    let bytes = handle.read().await;
                    if bytes.len() > MAX_INPUT_LEN {
                        FileEvent::Failed(FileFailure::Open {
                            name,
                            error: FileError::TooLarge,
                        })
                    } else {
                        FileEvent::Opened { name, bytes }
                    }
                }
            };
            send(&tx, &ctx, event);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_desktop(&self, ctx: &egui::Context, format: Format, file_name: String, bytes: Vec<u8>) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let filter_name = format_label(format);
        let extension = format.extension();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .add_filter(filter_name, &[extension])
                .set_file_name(&file_name)
                .save_file();
            let event = match picked {
                None => FileEvent::Cancelled,
                Some(path) => match std::fs::write(&path, &bytes) {
                    Ok(()) => FileEvent::Saved {
                        name: file_name_of_path(&path),
                    },
                    Err(_) => FileEvent::Failed(FileFailure::Save {
                        format,
                        error: FileError::DiskWrite,
                    }),
                },
            };
            send(&tx, &ctx, event);
        });
    }

    /// The browser saves by downloading, straight from the click on the format.
    ///
    /// No dialog: `rfd`'s browser dialog runs after the click has lost its
    /// user activation and then shows its own English prompt with an extra
    /// click. A download started inside the click needs none.
    #[cfg(target_arch = "wasm32")]
    fn save_browser(&self, ctx: &egui::Context, format: Format, file_name: String, bytes: Vec<u8>) {
        let event = match download(&file_name, &bytes) {
            Ok(url) => {
                // The previous object URL is no longer needed: its download
                // started a whole save ago.
                if let Some(old) = self.last_url.replace(Some(url)) {
                    let _ = web_sys::Url::revoke_object_url(&old);
                }
                FileEvent::Saved { name: file_name }
            }
            Err(()) => FileEvent::Failed(FileFailure::Save {
                format,
                error: FileError::DiskWrite,
            }),
        };
        send(&self.tx, ctx, event);
    }
}

/// Starts the download of `bytes` as `file_name` and returns the object URL,
/// to revoke later.
#[cfg(target_arch = "wasm32")]
fn download(file_name: &str, bytes: &[u8]) -> Result<String, ()> {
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
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn file_name_of_path(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Reads a file from disk, refusing files over [`MAX_INPUT_LEN`] before
/// reading them when the file system gives the size.
///
/// # Errors
///
/// [`FileError::TooLarge`] or [`FileError::DiskRead`].
#[cfg(not(target_arch = "wasm32"))]
pub fn read_path(path: &std::path::Path) -> Result<Vec<u8>, FileError> {
    if let Ok(metadata) = std::fs::metadata(path) {
        let limit = MAX_INPUT_LEN as u64;
        if metadata.len() > limit {
            return Err(FileError::TooLarge);
        }
    }
    let bytes = std::fs::read(path).map_err(|_| FileError::DiskRead)?;
    if bytes.len() > MAX_INPUT_LEN {
        return Err(FileError::TooLarge);
    }
    Ok(bytes)
}

/// Name of a format in the «Salva come…» menu: the extension in capitals.
#[must_use]
pub fn format_label(format: Format) -> String {
    format.extension().to_uppercase()
}

/// Proposed name of a saved file: the document name without the characters
/// Windows forbids and without the control characters, trimmed; nothing left
/// becomes `ricamo`, then the extension of `format`.
#[must_use]
pub fn proposed_file_name(document_name: &str, format: Format) -> String {
    let cleaned: String = document_name
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    let stem = cleaned.trim();
    let stem = if stem.is_empty() { "ricamo" } else { stem };
    format!("{stem}.{}", format.extension())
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
    stamp_from_unix_seconds(seconds)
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
    fn an_empty_name_becomes_ricamo() {
        assert_eq!(proposed_file_name("", Format::Dst), "ricamo.dst");
        assert_eq!(proposed_file_name("  \t\u{1}  ", Format::Vp3), "ricamo.vp3");
    }
}
