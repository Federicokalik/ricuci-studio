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

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeSet;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use ricuci_formats::batch::{FileReport, Note, Outcome, Output, Target};
use ricuci_formats::{ReadError, UnsupportedReason, WRITABLE, WarningCode, WriteError};

use crate::files::{MAX_PICKED_FILES, proposed_file_name};
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::send::names::{is_safe_name, same_file_key};

/// Longest file name, bytes (the same rule as the sent files).
const MAX_FILE_NAME_BYTES: usize = 200;

/// Most bytes of produced files held for one conversion, all together:
/// 2 GiB on the desktop, 256 MiB in the browser (review P9, G1). The desktop
/// with a chosen folder writes each report as it arrives and frees its bytes.
pub const MAX_OUTPUT_BYTES: u64 = if cfg!(target_arch = "wasm32") {
    256 * 1024 * 1024
} else {
    2 * 1024 * 1024 * 1024
};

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

/// Why a ZIP could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipError {
    /// More entries than [`MAX_PICKED_FILES`] times the writable formats.
    TooManyEntries(usize),
    /// The archive would need ZIP64 (beyond 4 GiB or 65 535 entries).
    TooLarge,
    /// The files to compress together are beyond [`MAX_OUTPUT_BYTES`].
    OverBudget(u64),
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyEntries(count) => write!(f, "too many entries for one ZIP: {count}"),
            Self::TooLarge => f.write_str("the ZIP would need ZIP64 (beyond 4 GiB)"),
            Self::OverBudget(bytes) => write!(f, "the ZIP input is over the budget: {bytes} bytes"),
        }
    }
}

impl std::error::Error for ZipError {}

/// One output file borrowed from its report, without copying its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile<'a> {
    /// Index of the report in `reports`.
    pub report: usize,
    /// Index of the output in `report.outputs`.
    pub output: usize,
    /// Unique file name.
    pub name: String,
    /// Content, borrowed.
    pub bytes: &'a [u8],
}

/// The files to write for `reports`, in input order, with unique names,
/// borrowing the bytes of the reports (review P9, G1).
#[must_use]
pub fn output_plan<'a>(reports: &'a [FileReport], targets: &[Target]) -> Vec<PlannedFile<'a>> {
    let mut allocator = NameAllocator::default();
    let mut plan = Vec::new();
    for (report_index, report) in reports.iter().enumerate() {
        for (output_index, output) in report.outputs.iter().enumerate() {
            let name = allocator.allocate(&report.name, output, targets);
            plan.push(PlannedFile {
                report: report_index,
                output: output_index,
                name,
                bytes: output.bytes.as_slice(),
            });
        }
    }
    plan
}

/// The files to write for `reports`, in input order, with unique names.
/// Kept for the contract of the DoD test; the page uses [`output_plan`].
#[must_use]
pub fn output_files(reports: &[FileReport], targets: &[Target]) -> Vec<Named> {
    output_plan(reports, targets)
        .into_iter()
        .map(|file| Named {
            name: file.name,
            bytes: file.bytes.to_vec(),
        })
        .collect()
}

/// Gives unique names in O(n): one next counter for each base name.
#[derive(Debug, Default)]
pub struct NameAllocator {
    used: HashSet<String>,
    next: HashMap<String, usize>,
}

impl NameAllocator {
    /// A new allocator with no name taken.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The next free name for `input_name` written for `output`, following
    /// the targets for the label and the format.
    pub fn allocate(&mut self, input_name: &str, output: &Output, targets: &[Target]) -> String {
        let stem = input_stem(input_name);
        let format = targets
            .get(output.target)
            .map_or(output.format, |target| target.format());
        let label = targets.get(output.target).map_or_else(
            || output.format.extension().to_owned(),
            |target| match target {
                Target::Machine { name, .. } if !name.trim().is_empty() => name.trim().to_owned(),
                Target::Machine { format, .. } | Target::Format(format) => {
                    format.extension().to_owned()
                }
            },
        );
        let base = proposed_file_name(&format!("{stem}_{label}"), format);
        let base_key = same_file_key(&base);
        let mut copy = self.next.get(&base_key).copied().unwrap_or(1).max(1);
        loop {
            let candidate = fit_name(&base, format.extension(), (copy > 1).then_some(copy));
            let key = same_file_key(&candidate);
            if self.used.insert(key) {
                self.next.insert(base_key, copy + 1);
                return candidate;
            }
            copy += 1;
        }
    }
}

/// The report as CSV: a header and one row per input file (name, format
/// read, size, stitches, outcome, notes, files written). UTF-8 with BOM for
/// Excel, RFC 4180 quoting, CRLF line endings.
#[must_use]
pub fn report_csv(reports: &[FileReport], targets: &[Target]) -> String {
    let mut allocator = NameAllocator::new();
    let mut out = String::new();
    out.push('\u{feff}');
    let header = [
        tr("convert.csv_file"),
        tr("convert.csv_format"),
        tr("convert.csv_size"),
        tr("convert.csv_stitches"),
        tr("convert.csv_outcome"),
        tr("convert.csv_notes"),
        tr("convert.csv_written"),
    ];
    write_csv_row(&mut out, &header);
    for report in reports {
        let names: Vec<String> = report
            .outputs
            .iter()
            .map(|output| allocator.allocate(&report.name, output, targets))
            .collect();
        let row = CsvReportRow {
            report,
            names: &names,
            statuses: &[],
            memory_skipped: false,
            disk_note: None,
        };
        write_report_row(&mut out, &row, targets);
    }
    out
}

/// How one planned file ended up when writing into a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    /// Written.
    Written,
    /// Not written: a file with that name was already there.
    SkippedExists,
    /// Not written: the disk refused.
    Failed,
    /// Not written: the user did not confirm the replacement.
    Canceled,
}

/// Italian text of a [`FileStatus`].
#[must_use]
pub fn status_text(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Written => tr("convert.file_written"),
        FileStatus::SkippedExists => tr("convert.file_skipped_exists"),
        FileStatus::Failed => tr("convert.file_failed"),
        FileStatus::Canceled => tr("convert.file_canceled"),
    }
}

/// One row of the CSV report made by the page: the report, its planned
/// names, what really happened to them, and whether it was skipped for the
/// memory limit.
pub struct CsvReportRow<'a> {
    /// The report.
    pub report: &'a FileReport,
    /// Names planned for its outputs.
    pub names: &'a [String],
    /// What happened to each name.
    pub statuses: &'a [FileStatus],
    /// It was skipped because the outputs went over the budget.
    pub memory_skipped: bool,
    /// What happened to the input file on the disk, already in Italian.
    pub disk_note: Option<&'a str>,
}

/// The CSV report with the outcome of the writes (review P9, m6): every
/// field is neutralized against spreadsheet formulas (review P9, m1).
#[must_use]
pub fn report_csv_rows(rows: &[CsvReportRow<'_>], targets: &[Target]) -> String {
    let mut out = String::new();
    out.push('\u{feff}');
    let header = [
        tr("convert.csv_file"),
        tr("convert.csv_format"),
        tr("convert.csv_size"),
        tr("convert.csv_stitches"),
        tr("convert.csv_outcome"),
        tr("convert.csv_notes"),
        tr("convert.csv_written"),
    ];
    write_csv_row(&mut out, &header);
    for row in rows {
        write_report_row(&mut out, row, targets);
    }
    out
}

fn write_report_row(out: &mut String, row: &CsvReportRow<'_>, targets: &[Target]) {
    let CsvReportRow {
        report,
        names,
        statuses,
        memory_skipped,
        disk_note,
    } = *row;
    let format_read = report
        .from
        .map(|f| f.extension().to_uppercase())
        .unwrap_or_default();
    let size = match report.size {
        Some((width, height)) => tr_args(
            "convert.csv_size_value",
            &[
                ("width", &format::length(f64::from(width) / 10.0)),
                ("height", &format::length(f64::from(height) / 10.0)),
            ],
        ),
        None => String::new(),
    };
    let stitches = report.stitches.to_string();
    let outcome = if memory_skipped {
        tr("convert.outcome_memory").to_owned()
    } else {
        outcome_text(report.outcome).to_owned()
    };
    let mut notes = notes_text(report, targets);
    let limit = memory_skipped.then(|| tr("convert.note_memory_limit"));
    for note in [disk_note, limit].into_iter().flatten() {
        if !notes.is_empty() {
            notes.push_str(" · ");
        }
        notes.push_str(note);
    }
    let written = if statuses.is_empty() {
        names.join(", ")
    } else {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let status = statuses.get(index).copied().unwrap_or(FileStatus::Canceled);
                format!("{name} ({})", status_text(status))
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    write_csv_row(
        out,
        &[
            &report.name,
            &format_read,
            &size,
            &stitches,
            &outcome,
            &notes,
            &written,
        ],
    );
}

/// Appends one RFC 4180 row to `out`. A cell that starts with a character a
/// spreadsheet may take for a formula gets an apostrophe in front (review
/// P9, m1).
fn write_csv_row(out: &mut String, fields: &[&str]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let guarded = field.starts_with(['=', '+', '-', '@', '\t', '\r']);
        let quote = guarded
            || field.contains([',', '"', '\r', '\n'])
            || field.starts_with(' ')
            || field.ends_with(' ');
        if quote {
            out.push('"');
            if guarded {
                out.push('\'');
            }
            for c in field.chars() {
                if c == '"' {
                    out.push('"');
                }
                out.push(c);
            }
            out.push('"');
        } else {
            out.push_str(field);
        }
    }
    out.push_str("\r\n");
}

/// The name without extension and without folders.
fn input_stem(name: &str) -> &str {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let stem = match file.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => stem,
        _ => file,
    };
    if stem.is_empty() { "ricamo" } else { stem }
}

/// `base` (already cleaned by [`proposed_file_name`]) with the optional copy
/// suffix ` (n)` before the extension, cut to fit [`MAX_FILE_NAME_BYTES`].
fn fit_name(base: &str, extension: &str, copy: Option<usize>) -> String {
    let suffix = format!(".{extension}");
    let (stem, ext) = base
        .strip_suffix(&suffix)
        .map_or((base, extension), |stem| (stem, extension));
    let tail = match copy {
        Some(copy) if copy > 1 => format!(" ({copy})"),
        _ => String::new(),
    };
    let ext_part_len = ext.len() + 1;
    let max_stem = MAX_FILE_NAME_BYTES.saturating_sub(ext_part_len + tail.len());
    let mut cut = stem;
    while cut.len() > max_stem {
        let mut chars = cut.chars();
        let _ = chars.next_back();
        cut = chars.as_str();
    }
    let cut = cut.trim_end_matches([' ', '.']);
    let candidate = format!("{cut}{tail}.{ext}");
    if is_safe_name(&candidate) {
        candidate
    } else {
        let fallback = format!("ricamo{tail}.{ext}");
        if is_safe_name(&fallback) {
            fallback
        } else {
            "ricamo.ricamo".to_owned()
        }
    }
}

/// Italian outcome of a report.
#[must_use]
pub fn outcome_text(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Done => tr("convert.outcome_done"),
        Outcome::Changed => tr("convert.outcome_changed"),
        Outcome::PartlySkipped => tr("convert.outcome_partly"),
        Outcome::Unreadable => tr("convert.outcome_unreadable"),
        Outcome::NeedsSplit => tr("convert.outcome_split"),
    }
}

/// Italian text of one note.
#[must_use]
pub fn note_text(note: &Note, targets: &[Target]) -> String {
    match note {
        Note::Read(error) => read_error_text(error).to_owned(),
        Note::Scaled { target, percent } => tr_args(
            "convert.note_scaled",
            &[
                ("percent", &percent.to_string()),
                ("target", &target_label(targets, *target)),
            ],
        ),
        Note::ColorsReplaced { target, count } => {
            let target = target_label(targets, *target);
            if *count == 1 {
                tr_args("convert.note_color_replaced", &[("target", &target)])
            } else {
                tr_args(
                    "convert.note_colors_replaced",
                    &[("count", &count.to_string()), ("target", &target)],
                )
            }
        }
        Note::FitsTurned { target } => tr_args(
            "convert.note_fits_turned",
            &[("target", &target_label(targets, *target))],
        ),
        Note::TooLarge { target } => tr_args(
            "convert.note_too_large",
            &[("target", &target_label(targets, *target))],
        ),
        Note::NoColors { target } => tr_args(
            "convert.note_no_colors",
            &[("target", &target_label(targets, *target))],
        ),
        Note::OwnedSkipped { owned } => tr_args(
            "convert.note_owned_skipped",
            &[("owned", &owned.to_string())],
        ),
        Note::Warning { target, code } => tr_args(
            "convert.note_warning",
            &[
                ("target", &target_label(targets, *target)),
                ("message", warning_text(*code)),
            ],
        ),
        Note::Write { target, error } => tr_args(
            "convert.note_write",
            &[
                ("target", &target_label(targets, *target)),
                ("reason", write_error_text(error)),
            ],
        ),
        _ => tr("convert.note_other").to_owned(),
    }
}

/// The notes of a report joined for the table and the CSV.
#[must_use]
pub fn notes_text(report: &FileReport, targets: &[Target]) -> String {
    report
        .notes
        .iter()
        .map(|note| note_text(note, targets))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Italian name of the target `index`.
fn target_label(targets: &[Target], index: usize) -> String {
    targets.get(index).map_or_else(
        || "-".to_owned(),
        |target| match target {
            Target::Machine { name, .. } if !name.trim().is_empty() => name.trim().to_owned(),
            Target::Machine { format, .. } | Target::Format(format) => {
                format.extension().to_uppercase()
            }
        },
    )
}

/// Italian text of a read error.
#[must_use]
pub fn read_error_text(error: &ReadError) -> &'static str {
    match error {
        ReadError::NotReadable(_) => tr("error.not_readable"),
        ReadError::BadSignature => tr("error.bad_signature"),
        ReadError::Truncated => tr("error.truncated"),
        ReadError::Corrupt { .. } => tr("error.corrupt"),
        ReadError::TooLarge => tr("error.too_large"),
        _ => tr("error.other"),
    }
}

/// Italian text of a writer warning.
#[must_use]
pub fn warning_text(code: WarningCode) -> &'static str {
    match code {
        WarningCode::Delta63Shifted => tr("warning.delta_63_shifted"),
        WarningCode::Metadata0x83Zeroed => tr("warning.metadata_0x83_zeroed"),
        WarningCode::FillerThread => tr("warning.filler_thread"),
        WarningCode::ColorQuantized => tr("warning.color_quantized"),
        WarningCode::HoopFitExceeded => tr("warning.hoop_fit_exceeded"),
        WarningCode::HoopUnsupported => tr("warning.hoop_unsupported"),
        WarningCode::TrimDropped => tr("warning.trim_dropped"),
        _ => tr("warning.other"),
    }
}

/// Italian text of a writer error.
#[must_use]
pub fn write_error_text(error: &WriteError) -> &'static str {
    match error {
        WriteError::NotWritable(_) => tr("error.not_writable"),
        WriteError::Unsupported(reason) => match reason {
            UnsupportedReason::Empty => tr("error.unsupported_empty"),
            UnsupportedReason::MultiColor => tr("error.unsupported_multi_color"),
            UnsupportedReason::Trim => tr("error.unsupported_trim"),
            UnsupportedReason::Jump => tr("error.unsupported_jump"),
            UnsupportedReason::Stop => tr("error.unsupported_stop"),
            UnsupportedReason::DeltaRange => tr("error.unsupported_delta_range"),
            UnsupportedReason::TooManyRecords => tr("error.unsupported_too_many_records"),
            UnsupportedReason::TooLarge => tr("error.unsupported_too_large"),
            _ => tr("error.other"),
        },
        WriteError::InvalidOption { .. } => tr("error.invalid_option"),
        WriteError::NonFinite => tr("error.non_finite"),
        _ => tr("error.other"),
    }
}

/// One file of a batch write, with the bytes the page holds for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingFile {
    /// File name, without folders.
    pub name: String,
    /// Content.
    pub bytes: Vec<u8>,
    /// The user confirmed replacing a file with this name.
    pub replace: bool,
}

/// What a batch write did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchOutcome {
    /// These files are already in the folder and were not confirmed: nothing
    /// was written.
    NeedsConfirm(Vec<String>),
    /// One status for each file, in order.
    Done(Vec<FileStatus>),
}

/// Why creating a new file failed.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewFileError {
    Exists,
    Failed,
}

/// Writes `bytes` to a new temporary file next to `name`, then commits it
/// without ever replacing an existing name (review P9, m2): `hard_link`
/// fails with `AlreadyExists` if the name is taken; where hard links are not
/// available (FAT, exFAT), `create_new` writes the final name directly.
#[cfg(not(target_arch = "wasm32"))]
fn create_no_replace(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), NewFileError> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dest = folder.join(name);
    let short: String = name.chars().take(40).collect();
    let mut temporary = None;
    for _ in 0..100 {
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!(
            ".{short}.{}.{counter}.ricuci-conv-tmp",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                let result = file.write_all(bytes).and_then(|()| file.sync_all());
                drop(file);
                if result.is_err() {
                    let _ = std::fs::remove_file(&path);
                    return Err(NewFileError::Failed);
                }
                temporary = Some(path);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(NewFileError::Failed),
        }
    }
    let Some(temporary) = temporary else {
        return Err(NewFileError::Failed);
    };
    match std::fs::hard_link(&temporary, &dest) {
        Ok(()) => {
            let _ = std::fs::remove_file(&temporary);
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&temporary);
            Err(NewFileError::Exists)
        }
        Err(_) => {
            let _ = std::fs::remove_file(&temporary);
            // FAT and exFAT have no hard links: create the final name only
            // when it is free, write it and sync it.
            let mut file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&dest)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    return Err(NewFileError::Exists);
                }
                Err(_) => return Err(NewFileError::Failed),
            };
            let result = file.write_all(bytes).and_then(|()| file.sync_all());
            drop(file);
            if result.is_err() {
                let _ = std::fs::remove_file(&dest);
                return Err(NewFileError::Failed);
            }
            Ok(())
        }
    }
}

/// Writes a batch of files into `folder` off the caller's thread, returning
/// one [`FileStatus`] for each file.
///
/// With `skip_existing`, a file already there is left alone
/// ([`FileStatus::SkippedExists`]). Otherwise, if any file not confirmed with
/// [`PendingFile::replace`] already exists, nothing is written and the names
/// come back in [`BatchOutcome::NeedsConfirm`]; a confirmed name is replaced,
/// and only that name (review P9, m2).
#[must_use]
pub fn write_batch(
    files: &mut [PendingFile],
    folder: &Path,
    skip_existing: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> BatchOutcome {
    #[cfg(target_arch = "wasm32")]
    {
        let count = files.len();
        let _ = (folder, skip_existing, cancel);
        BatchOutcome::Done(vec![FileStatus::Failed; count])
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::Ordering;
        let failed = || BatchOutcome::Done(vec![FileStatus::Failed; files.len()]);
        if cancel.load(Ordering::Relaxed) {
            return BatchOutcome::Done(vec![FileStatus::Canceled; files.len()]);
        }
        match std::fs::symlink_metadata(folder) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            _ => return failed(),
        }
        let mut seen = BTreeSet::new();
        for file in files.iter() {
            if !is_safe_name(&file.name) || !seen.insert(same_file_key(&file.name)) {
                return failed();
            }
        }
        let existing: BTreeSet<String> = match std::fs::read_dir(folder) {
            Ok(read) => read
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .map(|name| same_file_key(&name))
                .collect(),
            Err(_) => return failed(),
        };
        if !skip_existing {
            let clashes: Vec<String> = files
                .iter()
                .filter(|file| !file.replace && existing.contains(&same_file_key(&file.name)))
                .map(|file| file.name.clone())
                .collect();
            if !clashes.is_empty() {
                return BatchOutcome::NeedsConfirm(clashes);
            }
        }
        let mut statuses = Vec::with_capacity(files.len());
        for file in files.iter() {
            if cancel.load(Ordering::Relaxed) {
                statuses.push(FileStatus::Canceled);
                continue;
            }
            let path = folder.join(&file.name);
            let status = if file.replace {
                if crate::files::write_atomic(&path, &file.bytes).is_ok() {
                    FileStatus::Written
                } else {
                    FileStatus::Failed
                }
            } else {
                match create_no_replace(folder, &file.name, &file.bytes) {
                    Ok(()) => FileStatus::Written,
                    Err(NewFileError::Exists) => FileStatus::SkippedExists,
                    Err(NewFileError::Failed) => FileStatus::Failed,
                }
            };
            statuses.push(status);
        }
        BatchOutcome::Done(statuses)
    }
}

/// Writes `files` into `folder` atomically. Returns the names written.
///
/// All names are checked first: an existing file (same name without regard to
/// case or Unicode form) gives [`WriteFolderError::Exists`] and nothing is
/// written unless `replace` is true.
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
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (files, folder, replace);
        Err(WriteFolderError::Write(Vec::new()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut pending: Vec<PendingFile> = files
            .iter()
            .map(|file| PendingFile {
                name: file.name.clone(),
                bytes: file.bytes.clone(),
                replace,
            })
            .collect();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        match write_batch(&mut pending, folder, false, &cancel) {
            BatchOutcome::NeedsConfirm(names) => Err(WriteFolderError::Exists(names)),
            BatchOutcome::Done(statuses) => {
                let written: Vec<String> = files
                    .iter()
                    .zip(statuses.iter())
                    .filter(|(_, status)| **status == FileStatus::Written)
                    .map(|(file, _)| file.name.clone())
                    .collect();
                if statuses.iter().all(|status| *status == FileStatus::Written) {
                    Ok(written)
                } else {
                    Err(WriteFolderError::Write(written))
                }
            }
        }
    }
}

/// Most entries in one ZIP: [`MAX_PICKED_FILES`] times the writable formats,
/// plus the report.
fn max_zip_entries() -> usize {
    MAX_PICKED_FILES
        .saturating_mul(WRITABLE.len())
        .saturating_add(1)
}

/// Checks the files of a ZIP by their `sizes` before compressing any of them
/// (review P9, G1).
///
/// # Errors
///
/// [`ZipError::TooManyEntries`] beyond [`MAX_PICKED_FILES`] times the
/// writable formats, [`ZipError::OverBudget`] beyond `limit` bytes.
pub fn check_zip_input(sizes: impl IntoIterator<Item = u64>, limit: u64) -> Result<(), ZipError> {
    let (mut count, mut total) = (1_usize, 0_u64);
    for size in sizes {
        count += 1;
        total = total.saturating_add(size);
    }
    if count > max_zip_entries() {
        return Err(ZipError::TooManyEntries(count));
    }
    if total > limit {
        return Err(ZipError::OverBudget(total));
    }
    Ok(())
}

/// Builds one ZIP an entry at a time, so the browser can compress a file per
/// frame (review P9, m10) and the total size is checked before compressing
/// (review P9, G1).
#[derive(Debug)]
pub struct ZipBuilder {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
    input_bytes: u64,
    max_input: u64,
}

impl ZipBuilder {
    /// A builder that refuses inputs over [`MAX_OUTPUT_BYTES`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_limit(MAX_OUTPUT_BYTES)
    }

    /// A builder with a chosen total input limit, for tests.
    #[must_use]
    pub fn with_limit(max_input: u64) -> Self {
        Self {
            out: Vec::new(),
            central: Vec::new(),
            count: 0,
            input_bytes: 0,
            max_input,
        }
    }

    /// Adds one entry (deflated, UTF-8 name with bit 11, CRC-32).
    ///
    /// # Errors
    ///
    /// [`ZipError::OverBudget`] when the total input passes the limit,
    /// [`ZipError::TooManyEntries`] or [`ZipError::TooLarge`] beyond the ZIP
    /// limits.
    pub fn add_entry(&mut self, name: &str, data: &[u8]) -> Result<(), ZipError> {
        if usize::from(self.count) >= max_zip_entries() {
            return Err(ZipError::TooManyEntries(
                usize::from(self.count).saturating_add(1),
            ));
        }
        if self.count == u16::MAX {
            return Err(ZipError::TooLarge);
        }
        let total_input = self
            .input_bytes
            .checked_add(data.len() as u64)
            .ok_or(ZipError::TooLarge)?;
        if total_input > self.max_input {
            return Err(ZipError::OverBudget(total_input));
        }
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| ZipError::TooLarge)?;
        let size = u32::try_from(data.len()).map_err(|_| ZipError::TooLarge)?;
        let local_offset = u32::try_from(self.out.len()).map_err(|_| ZipError::TooLarge)?;
        let crc = crc32(data);
        let compressed = miniz_oxide::deflate::compress_to_vec(data, 6);
        let compressed_size = u32::try_from(compressed.len()).map_err(|_| ZipError::TooLarge)?;
        let record = 30_u64
            .checked_add(u64::from(name_len))
            .and_then(|n| n.checked_add(u64::from(compressed_size)))
            .ok_or(ZipError::TooLarge)?;
        let new_len = u64::try_from(self.out.len())
            .ok()
            .and_then(|len| len.checked_add(record))
            .ok_or(ZipError::TooLarge)?;
        if new_len > u64::from(u32::MAX) {
            return Err(ZipError::TooLarge);
        }
        // Local file header.
        self.out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        self.out.extend_from_slice(&20_u16.to_le_bytes());
        self.out.extend_from_slice(&0x0800_u16.to_le_bytes());
        self.out.extend_from_slice(&8_u16.to_le_bytes());
        self.out.extend_from_slice(&0_u16.to_le_bytes());
        self.out.extend_from_slice(&0x0021_u16.to_le_bytes());
        self.out.extend_from_slice(&crc.to_le_bytes());
        self.out.extend_from_slice(&compressed_size.to_le_bytes());
        self.out.extend_from_slice(&size.to_le_bytes());
        self.out.extend_from_slice(&name_len.to_le_bytes());
        self.out.extend_from_slice(&0_u16.to_le_bytes());
        self.out.extend_from_slice(name_bytes);
        self.out.extend_from_slice(&compressed);
        // Central directory record.
        self.central
            .extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        self.central.extend_from_slice(&20_u16.to_le_bytes());
        self.central.extend_from_slice(&20_u16.to_le_bytes());
        self.central.extend_from_slice(&0x0800_u16.to_le_bytes());
        self.central.extend_from_slice(&8_u16.to_le_bytes());
        self.central.extend_from_slice(&0_u16.to_le_bytes());
        self.central.extend_from_slice(&0x0021_u16.to_le_bytes());
        self.central.extend_from_slice(&crc.to_le_bytes());
        self.central
            .extend_from_slice(&compressed_size.to_le_bytes());
        self.central.extend_from_slice(&size.to_le_bytes());
        self.central.extend_from_slice(&name_len.to_le_bytes());
        self.central.extend_from_slice(&0_u16.to_le_bytes());
        self.central.extend_from_slice(&0_u16.to_le_bytes());
        self.central.extend_from_slice(&0_u16.to_le_bytes());
        self.central.extend_from_slice(&0_u16.to_le_bytes());
        self.central.extend_from_slice(&0_u32.to_le_bytes());
        self.central.extend_from_slice(&local_offset.to_le_bytes());
        self.central.extend_from_slice(name_bytes);
        self.count += 1;
        self.input_bytes = total_input;
        Ok(())
    }

    /// Adds the report `csv` and closes the archive.
    ///
    /// # Errors
    ///
    /// As [`Self::add_entry`], and [`ZipError::TooLarge`] if the total
    /// archive would pass 4 GiB.
    pub fn finish(mut self, csv: &str) -> Result<Vec<u8>, ZipError> {
        self.add_entry("rapporto.csv", csv.as_bytes())?;
        let central_offset = u64::try_from(self.out.len()).map_err(|_| ZipError::TooLarge)?;
        let central_size = u64::try_from(self.central.len()).map_err(|_| ZipError::TooLarge)?;
        let total_size = central_offset
            .checked_add(central_size)
            .and_then(|n| n.checked_add(22))
            .ok_or(ZipError::TooLarge)?;
        if total_size > u64::from(u32::MAX) {
            return Err(ZipError::TooLarge);
        }
        let mut out = self.out;
        out.extend_from_slice(&self.central);
        out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&self.count.to_le_bytes());
        out.extend_from_slice(&self.count.to_le_bytes());
        out.extend_from_slice(
            &u32::try_from(central_size)
                .map_err(|_| ZipError::TooLarge)?
                .to_le_bytes(),
        );
        out.extend_from_slice(
            &u32::try_from(central_offset)
                .map_err(|_| ZipError::TooLarge)?
                .to_le_bytes(),
        );
        out.extend_from_slice(&0_u16.to_le_bytes());
        Ok(out)
    }
}

impl Default for ZipBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// One ZIP with `files` and the report `csv`. Returns an empty vector when
/// the archive is beyond the limits (use [`zip_checked`] for the reason).
#[must_use]
pub fn zip(files: &[Named], csv: &str) -> Vec<u8> {
    match zip_checked(files, csv) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::error!("ZIP not made: {error}");
            Vec::new()
        }
    }
}

/// One ZIP with `files` and the report `csv`: deflate, CRC-32, UTF-8 names
/// with bit 11 of the flags. No ZIP64. The sizes are summed before
/// compressing (review P9, G1).
///
/// # Errors
///
/// [`ZipError::TooManyEntries`] beyond [`MAX_PICKED_FILES`] times the
/// writable formats, [`ZipError::OverBudget`] beyond [`MAX_OUTPUT_BYTES`],
/// [`ZipError::TooLarge`] beyond 4 GiB.
pub fn zip_checked(files: &[Named], csv: &str) -> Result<Vec<u8>, ZipError> {
    zip_checked_with_limit(files, csv, MAX_OUTPUT_BYTES)
}

fn zip_checked_with_limit(files: &[Named], csv: &str, limit: u64) -> Result<Vec<u8>, ZipError> {
    let max_files = MAX_PICKED_FILES.saturating_mul(WRITABLE.len());
    if files.len() > max_files {
        return Err(ZipError::TooManyEntries(files.len().saturating_add(1)));
    }
    let total = files.iter().fold(csv.len() as u64, |sum, file| {
        sum.saturating_add(file.bytes.len() as u64)
    });
    if total > limit {
        return Err(ZipError::OverBudget(total));
    }
    let mut builder = ZipBuilder::with_limit(limit);
    for file in files {
        builder.add_entry(&file.name, &file.bytes)?;
    }
    builder.finish(csv)
}

/// Table of CRC-32 (IEEE 802.3, the one ZIP uses).
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0_u32; 256];
    let mut index = 0_usize;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

/// CRC-32 (IEEE 802.3, the one ZIP uses).
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        let index = ((crc ^ u32::from(byte)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[index];
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_formats::Format;
    use ricuci_formats::batch::{Options, convert};
    use ricuci_formats::{
        Command, Hoop, MachineDesign, Record, Thread, WriteOptions, detect, write,
    };
    use std::collections::BTreeSet;

    fn small_file() -> Vec<u8> {
        let (width, height) = (20_i32, 10_i32);
        let (x, y) = (width * 5, height * 5);
        let corners = [(-x, -y), (x, -y), (x, y), (-x, y), (-x, -y)];
        let mut records = vec![Record::new(f64::from(-x), f64::from(-y), Command::Jump)];
        for side in corners.windows(2) {
            let ((ax, ay), (bx, by)) = (side[0], side[1]);
            let steps = ((bx - ax).abs() + (by - ay).abs()) / 20;
            for i in 1..=steps {
                records.push(Record::new(
                    f64::from(ax + (bx - ax) * i / steps),
                    f64::from(ay + (by - ay) * i / steps),
                    Command::Stitch,
                ));
            }
        }
        let design = MachineDesign {
            records,
            threads: vec![Thread::rgb(0x00E5_482D)],
            ..MachineDesign::default()
        };
        write(Format::Dst, &design, &WriteOptions::default())
            .unwrap()
            .bytes
    }

    fn report(name: &str, target: &Target) -> FileReport {
        convert(
            &small_file(),
            name,
            std::slice::from_ref(target),
            &Options::default(),
        )
    }

    #[test]
    fn duplicate_names_get_a_number_and_stay_unique() {
        let target = Target::Machine {
            name: "Brother Laboratorio".into(),
            format: Format::Pes,
            hoops: vec![Hoop {
                width: 1300,
                height: 1800,
                name: None,
            }],
        };
        let reports = vec![
            report("Rosa.dst", &target),
            report("rosa.dst", &target),
            report("Rosa.dst", &target),
        ];
        let files = output_files(&reports, std::slice::from_ref(&target));
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].name, "Rosa_Brother Laboratorio.pes");
        assert_eq!(files[1].name, "rosa_Brother Laboratorio (2).pes");
        assert_eq!(files[2].name, "Rosa_Brother Laboratorio (3).pes");
        let keys: BTreeSet<String> = files.iter().map(|f| same_file_key(&f.name)).collect();
        assert_eq!(keys.len(), 3);
    }

    #[test]
    fn names_are_safe_reserved_short_and_without_paths() {
        let target = Target::Format(Format::Dst);
        let long = format!("{}.dst", "x".repeat(400));
        let reports = vec![
            report("CON.dst", &target),
            report("../fuori.dst", &target),
            report(&long, &target),
            report(&format!("{}.dst", "\u{1F9F5}".repeat(100)), &target),
        ];
        let files = output_files(&reports, std::slice::from_ref(&target));
        assert_eq!(files.len(), 4);
        for file in &files {
            assert!(is_safe_name(&file.name), "{}", file.name);
            assert!(
                file.name.len() <= MAX_FILE_NAME_BYTES,
                "{}",
                file.name.len()
            );
            assert!(!file.name.contains(['/', '\\']), "{}", file.name);
            assert!(file.name.ends_with(".dst"), "{}", file.name);
        }
        assert_eq!(files[0].name, "CON_dst.dst");
    }

    #[test]
    fn csv_quotes_commas_and_quotes_and_starts_with_bom() {
        let target = Target::Format(Format::Dst);
        let mut first = report("Ro,sa \"x\".dst", &target);
        first.outcome = Outcome::PartlySkipped;
        first.notes = vec![Note::TooLarge { target: 0 }];
        let broken = convert(
            b"non un ricamo",
            "rotto.dst",
            std::slice::from_ref(&target),
            &Options::default(),
        );
        let csv = report_csv(&[first, broken], std::slice::from_ref(&target));
        assert!(csv.starts_with('\u{feff}'));
        assert!(csv.contains("\"Ro,sa \"\"x\"\".dst\""), "{csv}");
        assert!(csv.contains("Saltato in parte"));
        assert!(csv.contains("Non leggibile"));
        assert_eq!(csv.lines().filter(|l| !l.trim().is_empty()).count(), 3);
        // Every row has the same number of fields (7): commas inside quotes
        // do not count.
        for line in csv.lines().skip(1) {
            assert_eq!(count_csv_fields(line), 7, "{line}");
        }
    }

    fn count_csv_fields(line: &str) -> usize {
        let mut fields = 1;
        let mut in_quotes = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' if in_quotes && chars.peek() == Some(&'"') => {
                    let _ = chars.next();
                }
                '"' => in_quotes = !in_quotes,
                ',' if !in_quotes => fields += 1,
                _ => {}
            }
        }
        fields
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn zip_reads_back_with_a_minimal_reader() {
        let files = vec![
            Named {
                name: "Rosa_pes.pes".into(),
                bytes: b"primo file con strati ripetuti ripetuti ripetuti".to_vec(),
            },
            Named {
                name: "è 漢.dst".into(),
                bytes: small_file(),
            },
        ];
        let csv = report_csv(&[], &[]);
        let archive = zip(&files, &csv);
        let parsed = read_zip(&archive).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].0, "Rosa_pes.pes");
        assert_eq!(parsed[0].1, files[0].bytes);
        assert_eq!(parsed[1].0, "è 漢.dst");
        assert_eq!(parsed[1].1, files[1].bytes);
        assert_eq!(parsed[2].0, "rapporto.csv");
        assert_eq!(parsed[2].1, csv.as_bytes());
    }

    /// A reader of ZIP just for the tests: local headers, CRC, flags and
    /// method. Returns `(name, inflated bytes)` in order.
    fn read_zip(archive: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
        let end = archive
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .ok_or("no EOCD")?;
        let entries = u16::from_le_bytes([archive[end + 10], archive[end + 11]]);
        let mut pos = 0_usize;
        let mut out = Vec::new();
        for _ in 0..entries {
            if archive.get(pos..pos + 4) != Some(b"PK\x03\x04") {
                return Err("no local header".into());
            }
            let flags = u16::from_le_bytes([archive[pos + 6], archive[pos + 7]]);
            let method = u16::from_le_bytes([archive[pos + 8], archive[pos + 9]]);
            if flags & 0x0800 == 0 || method != 8 {
                return Err(format!("flags {flags:04x}, method {method}"));
            }
            let crc = u32::from_le_bytes([
                archive[pos + 14],
                archive[pos + 15],
                archive[pos + 16],
                archive[pos + 17],
            ]);
            let compressed_size = u32::from_le_bytes([
                archive[pos + 18],
                archive[pos + 19],
                archive[pos + 20],
                archive[pos + 21],
            ]) as usize;
            let size = u32::from_le_bytes([
                archive[pos + 22],
                archive[pos + 23],
                archive[pos + 24],
                archive[pos + 25],
            ]) as usize;
            let name_len = u16::from_le_bytes([archive[pos + 26], archive[pos + 27]]) as usize;
            let extra_len = u16::from_le_bytes([archive[pos + 28], archive[pos + 29]]) as usize;
            let name_start = pos + 30;
            let name = std::str::from_utf8(&archive[name_start..name_start + name_len])
                .map_err(|_| "name not UTF-8")?
                .to_owned();
            let data_start = name_start + name_len + extra_len;
            let compressed = &archive[data_start..data_start + compressed_size];
            let data = miniz_oxide::inflate::decompress_to_vec(compressed)
                .map_err(|_| "inflate failed")?;
            if data.len() != size || crc32(&data) != crc {
                return Err("size or CRC differs".into());
            }
            out.push((name, data));
            pos = data_start + compressed_size;
        }
        Ok(out)
    }

    #[test]
    fn zip_refuses_too_many_entries() {
        let files: Vec<Named> = (0..=MAX_PICKED_FILES * WRITABLE.len())
            .map(|i| Named {
                name: format!("f{i}.dst"),
                bytes: Vec::new(),
            })
            .collect();
        assert!(matches!(
            zip_checked(&files, ""),
            Err(ZipError::TooManyEntries(_))
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn write_folder_never_replaces_without_permission() {
        let dir = std::env::temp_dir().join(format!("ricuci-convert-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let first = Named {
            name: "uno.dst".into(),
            bytes: b"primo".to_vec(),
        };
        let second = Named {
            name: "due.dst".into(),
            bytes: b"secondo".to_vec(),
        };
        assert_eq!(
            write_folder(std::slice::from_ref(&first), &dir, false),
            Ok(vec!["uno.dst".to_owned()])
        );
        assert_eq!(
            write_folder(&[first.clone(), second.clone()], &dir, false),
            Err(WriteFolderError::Exists(vec!["uno.dst".to_owned()]))
        );
        // Nothing written: the second file is not there.
        assert!(!dir.join("due.dst").exists());
        assert_eq!(std::fs::read(dir.join("uno.dst")).unwrap(), b"primo");
        // With permission the content changes.
        let changed = Named {
            name: "uno.dst".into(),
            bytes: b"cambiato".to_vec(),
        };
        assert_eq!(
            write_folder(&[changed, second], &dir, true),
            Ok(vec!["uno.dst".to_owned(), "due.dst".to_owned()])
        );
        assert_eq!(std::fs::read(dir.join("uno.dst")).unwrap(), b"cambiato");
        // A missing folder is an error.
        assert!(matches!(
            write_folder(&[first], &dir.join("missing"), false),
            Err(WriteFolderError::Write(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_readable_file_is_written_and_named_with_its_target() {
        let target = Target::Format(Format::Pes);
        let reports = vec![report("Rosa.dst", &target)];
        let files = output_files(&reports, std::slice::from_ref(&target));
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "Rosa_pes.pes");
        assert_eq!(detect(&files[0].bytes), Some(Format::Pes));
    }

    #[test]
    fn csv_neutralizes_formulas_in_every_cell() {
        let mut out = String::new();
        write_csv_row(
            &mut out,
            &["=1+1", "+cmd", "-2", "@SUM", "\tlead", "\rlead"],
        );
        assert!(out.contains("\"'=1+1\""), "{out}");
        assert!(out.contains("\"'+cmd\""), "{out}");
        assert!(out.contains("\"'-2\""), "{out}");
        assert!(out.contains("\"'@SUM\""), "{out}");
        assert!(out.contains("\"'\tlead\""), "{out}");
        assert!(out.contains("\"'\rlead\""), "{out}");
        let mut target = Target::Format(Format::Dst);
        let mut rep = report("=HYPERLINK(1).dst", &target);
        rep.name = "=HYPERLINK(1).dst".into();
        let csv = report_csv(&[rep], std::slice::from_ref(&target));
        assert!(csv.contains("\"'=HYPERLINK(1).dst\""), "{csv}");
        target = Target::Format(Format::Dst);
        let _ = target;
    }

    #[test]
    fn csv_rows_say_what_was_written_skipped_or_outside_memory() {
        let target = Target::Format(Format::Dst);
        let mut rep = report("Rosa.dst", &target);
        rep.outcome = Outcome::Done;
        let names = vec!["Rosa_dst.dst".to_owned(), "Rosa_dst (2).dst".to_owned()];
        let statuses = vec![FileStatus::Written, FileStatus::SkippedExists];
        let mem = FileReport {
            name: "Mega.dst".into(),
            from: Some(Format::Dst),
            size: None,
            stitches: 0,
            outcome: Outcome::Unreadable,
            notes: Vec::new(),
            outputs: Vec::new(),
        };
        let rows = [
            CsvReportRow {
                report: &rep,
                names: &names,
                statuses: &statuses,
                memory_skipped: false,
                disk_note: None,
            },
            CsvReportRow {
                report: &mem,
                names: &[],
                statuses: &[],
                memory_skipped: true,
                disk_note: None,
            },
        ];
        let csv = report_csv_rows(&rows, std::slice::from_ref(&target));
        assert!(csv.contains("Rosa_dst.dst (scritto)"), "{csv}");
        assert!(
            csv.contains("Rosa_dst (2).dst (saltato: esisteva)"),
            "{csv}"
        );
        assert!(csv.contains("Saltato: limite di memoria"), "{csv}");
    }

    #[test]
    fn owned_skipped_has_a_clear_note() {
        let note = Note::OwnedSkipped { owned: 1234 };
        let text = note_text(&note, &[]);
        assert!(text.contains("1234"), "{text}");
        assert!(text.contains("fili"), "{text}");
    }

    #[test]
    fn zip_refuses_over_the_input_limit_before_compressing() {
        let files = vec![Named {
            name: "a.dst".into(),
            bytes: vec![1_u8; 100],
        }];
        let result = zip_checked_with_limit(&files, "", 99);
        assert_eq!(result, Err(ZipError::OverBudget(100)));
        // Exactly at the limit works.
        assert!(zip_checked_with_limit(&files, "", 100).is_ok());
        let mut builder = ZipBuilder::with_limit(50);
        assert!(matches!(
            builder.add_entry("a.dst", &[0_u8; 51]),
            Err(ZipError::OverBudget(51))
        ));
    }

    #[test]
    fn zip_builder_adds_entries_one_at_a_time() {
        let mut builder = ZipBuilder::new();
        builder.add_entry("uno.dst", b"primo").unwrap();
        builder.add_entry("due.dst", b"secondo").unwrap();
        let archive = builder.finish("file,valore\r\n").unwrap();
        let parsed = read_zip(&archive).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], ("uno.dst".into(), b"primo".to_vec()));
        assert_eq!(parsed[2].0, "rapporto.csv");
    }

    #[test]
    fn names_of_many_equal_files_stay_fast_and_unique() {
        let target = Target::Format(Format::Dst);
        let one = report("design.dst", &target);
        let reports = vec![one; 500];
        let started = std::time::Instant::now();
        let plan = output_plan(&reports, std::slice::from_ref(&target));
        let elapsed = started.elapsed();
        assert_eq!(plan.len(), 500);
        let keys: HashSet<String> = plan.iter().map(|f| same_file_key(&f.name)).collect();
        assert_eq!(keys.len(), 500);
        assert_eq!(plan[0].name, "design_dst.dst");
        assert_eq!(plan[499].name, "design_dst (500).dst");
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "names took {elapsed:?}"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_lines)]
    #[test]
    fn write_batch_skips_or_confirms_and_replaces_only_confirmed_names() {
        let dir = std::env::temp_dir().join(format!("ricuci-convert-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("uno.dst"), b"vecchio").unwrap();

        let mut files = vec![
            PendingFile {
                name: "uno.dst".into(),
                bytes: b"nuovo".to_vec(),
                replace: false,
            },
            PendingFile {
                name: "due.dst".into(),
                bytes: b"altro".to_vec(),
                replace: false,
            },
        ];
        let cancel = std::sync::atomic::AtomicBool::new(false);
        match write_batch(&mut files, &dir, false, &cancel) {
            BatchOutcome::NeedsConfirm(names) => assert_eq!(names, vec!["uno.dst"]),
            other => panic!("{other:?}"),
        }
        assert!(!dir.join("due.dst").exists());
        assert_eq!(std::fs::read(dir.join("uno.dst")).unwrap(), b"vecchio");

        // Skip mode leaves the existing file and writes the new one.
        match write_batch(&mut files, &dir, true, &cancel) {
            BatchOutcome::Done(statuses) => assert_eq!(
                statuses,
                vec![FileStatus::SkippedExists, FileStatus::Written]
            ),
            other => panic!("{other:?}"),
        }
        assert_eq!(std::fs::read(dir.join("uno.dst")).unwrap(), b"vecchio");
        assert_eq!(std::fs::read(dir.join("due.dst")).unwrap(), b"altro");

        // Only the confirmed name is replaced; a file that appeared after the
        // confirmation is skipped, never replaced.
        std::fs::write(dir.join("due.dst"), b"comparso").unwrap();
        files[0].replace = true;
        files[1].replace = false;
        match write_batch(&mut files, &dir, false, &cancel) {
            BatchOutcome::NeedsConfirm(names) => assert_eq!(names, vec!["due.dst"]),
            other => panic!("{other:?}"),
        }
        files[1].replace = false;
        // Simulate the batch where the confirmed item is only `uno.dst`,
        // while `due.dst` is brand new again.
        let mut only_confirmed = vec![
            PendingFile {
                name: "uno.dst".into(),
                bytes: b"nuovo".to_vec(),
                replace: true,
            },
            PendingFile {
                name: "due.dst".into(),
                bytes: b"nuovo2".to_vec(),
                replace: false,
            },
        ];
        // `due.dst` exists and is not confirmed: NeedsConfirm, nothing written.
        match write_batch(&mut only_confirmed, &dir, false, &cancel) {
            BatchOutcome::NeedsConfirm(names) => assert_eq!(names, vec!["due.dst"]),
            other => panic!("{other:?}"),
        }
        assert_eq!(std::fs::read(dir.join("uno.dst")).unwrap(), b"vecchio");
        assert_eq!(std::fs::read(dir.join("due.dst")).unwrap(), b"comparso");

        // Confirmed `uno.dst` and `due.dst` removed before writing: both write.
        let _ = std::fs::remove_file(dir.join("due.dst"));
        only_confirmed[0].replace = true;
        match write_batch(&mut only_confirmed, &dir, false, &cancel) {
            BatchOutcome::Done(statuses) => {
                assert!(statuses.iter().all(|s| *s == FileStatus::Written))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(std::fs::read(dir.join("uno.dst")).unwrap(), b"nuovo");
        assert_eq!(std::fs::read(dir.join("due.dst")).unwrap(), b"nuovo2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_name_is_never_replaced_atomically() {
        let dir =
            std::env::temp_dir().join(format!("ricuci-convert-newfile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(create_no_replace(&dir, "a.dst", b"uno"), Ok(()));
        assert_eq!(
            create_no_replace(&dir, "a.dst", b"due"),
            Err(NewFileError::Exists)
        );
        assert_eq!(std::fs::read(dir.join("a.dst")).unwrap(), b"uno");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zip_is_refused_by_sizes_and_count_before_compressing() {
        assert_eq!(check_zip_input([4, 6], 10), Ok(()));
        assert_eq!(check_zip_input([4, 7], 10), Err(ZipError::OverBudget(11)));
        assert_eq!(
            check_zip_input([u64::MAX, 1], 10),
            Err(ZipError::OverBudget(u64::MAX))
        );
        let many = MAX_PICKED_FILES * WRITABLE.len() + 1;
        assert!(matches!(
            check_zip_input(std::iter::repeat_n(0, many), 10),
            Err(ZipError::TooManyEntries(_))
        ));
    }
}
