// SPDX-License-Identifier: AGPL-3.0-or-later

//! Batch conversion in the app (ADR 0027): names of the written files, the
//! report, writing into a folder (desktop) and one ZIP (browser).
//!
//! Module rules:
//! - the conversion of one file is [`ricuci_formats::batch::convert`], run
//!   off the interface thread ([`ricuci_jobs::Job::Convert`]);
//! - names follow `{name}_{target}.{ext}` with the rules of the sent files
//!   (200 bytes, reserved names, no paths) and are unique without regard to
//!   case and Unicode form; no file is ever replaced without the user's
//!   confirmation;
//! - the report has one row per input file.
//!
//! W0 contract of P9: the bodies are slice U4.

use std::path::Path;

use ricuci_formats::batch::{FileReport, Target};

/// A file to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// File name, without folders.
    pub name: String,
    /// Content.
    pub bytes: Vec<u8>,
}

/// Why the files could not be written into a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteFolderError {
    /// These files are already in the folder; nothing was written.
    Exists(Vec<String>),
    /// The folder is missing or cannot be written; the files written before
    /// the error.
    Write(Vec<String>),
}

/// The files to write for `reports`, in input order, with unique names.
#[must_use]
pub fn output_files(reports: &[FileReport], targets: &[Target]) -> Vec<Named> {
    let _ = (reports, targets);
    Vec::new()
}

/// The report as CSV: a header and one row per input file (name, format
/// read, size, stitches, outcome, notes, files written).
#[must_use]
pub fn report_csv(reports: &[FileReport], targets: &[Target]) -> String {
    let _ = (reports, targets);
    String::new()
}

/// Writes `files` into `folder` atomically. Returns the names written.
///
/// # Errors
///
/// [`WriteFolderError::Exists`] when a file is already there and `replace`
/// is false, [`WriteFolderError::Write`] when the disk refuses.
pub fn write_folder(
    files: &[Named],
    folder: &Path,
    replace: bool,
) -> Result<Vec<String>, WriteFolderError> {
    let _ = (files, folder, replace);
    Ok(Vec::new())
}

/// One ZIP with `files` and the report `csv`.
#[must_use]
pub fn zip(files: &[Named], csv: &str) -> Vec<u8> {
    let _ = (files, csv);
    Vec::new()
}
