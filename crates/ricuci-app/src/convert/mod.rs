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

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use ricuci_formats::batch::{FileReport, Note, Outcome, Target};
use ricuci_formats::{ReadError, UnsupportedReason, WRITABLE, WarningCode, WriteError};

use crate::files::{MAX_PICKED_FILES, proposed_file_name};
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::send::names::{is_safe_name, same_file_key};

/// Longest file name, bytes (the same rule as the sent files).
const MAX_FILE_NAME_BYTES: usize = 200;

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
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyEntries(count) => write!(f, "too many entries for one ZIP: {count}"),
            Self::TooLarge => f.write_str("the ZIP would need ZIP64 (beyond 4 GiB)"),
        }
    }
}

impl std::error::Error for ZipError {}

/// The files to write for `reports`, in input order, with unique names.
#[must_use]
pub fn output_files(reports: &[FileReport], targets: &[Target]) -> Vec<Named> {
    let plan = naming_plan(reports, targets);
    let mut files = Vec::new();
    for (report, names) in reports.iter().zip(plan) {
        for (output, name) in report.outputs.iter().zip(names) {
            files.push(Named {
                name,
                bytes: output.bytes.clone(),
            });
        }
    }
    files
}

/// The report as CSV: a header and one row per input file (name, format
/// read, size, stitches, outcome, notes, files written). UTF-8 with BOM for
/// Excel, RFC 4180 quoting, CRLF line endings.
#[must_use]
pub fn report_csv(reports: &[FileReport], targets: &[Target]) -> String {
    let plan = naming_plan(reports, targets);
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
    for (report, names) in reports.iter().zip(plan) {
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
            None => "-".to_owned(),
        };
        let stitches = report.stitches.to_string();
        let outcome = outcome_text(report.outcome).to_owned();
        let notes = notes_text(report, targets);
        let written = names.join(", ");
        write_csv_row(
            &mut out,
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
    out
}

/// Appends one RFC 4180 row to `out`.
fn write_csv_row(out: &mut String, fields: &[&str]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let quote = field.contains([',', '"', '\r', '\n'])
            || field.starts_with(' ')
            || field.ends_with(' ');
        if quote {
            out.push('"');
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

/// File names for the outputs of every report: the outer vector follows
/// `reports`, the inner one follows `report.outputs`.
fn naming_plan(reports: &[FileReport], targets: &[Target]) -> Vec<Vec<String>> {
    let mut used = BTreeSet::new();
    let mut plan = Vec::with_capacity(reports.len());
    for report in reports {
        let stem = input_stem(&report.name);
        let mut names = Vec::with_capacity(report.outputs.len());
        for output in &report.outputs {
            let format = targets
                .get(output.target)
                .map_or(output.format, |target| target.format());
            let label = targets.get(output.target).map_or_else(
                || output.format.extension().to_owned(),
                |target| match target {
                    Target::Machine { name, .. } if !name.trim().is_empty() => {
                        name.trim().to_owned()
                    }
                    Target::Machine { format, .. } | Target::Format(format) => {
                        format.extension().to_owned()
                    }
                },
            );
            let base = proposed_file_name(&format!("{stem}_{label}"), format);
            let mut copy = 1_usize;
            let mut candidate = fit_name(&base, format.extension(), None);
            while used.contains(&same_file_key(&candidate)) {
                copy += 1;
                candidate = fit_name(&base, format.extension(), Some(copy));
            }
            used.insert(same_file_key(&candidate));
            names.push(candidate);
        }
        plan.push(names);
    }
    plan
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
        let metadata =
            std::fs::symlink_metadata(folder).map_err(|_| WriteFolderError::Write(Vec::new()))?;
        if !metadata.is_dir() {
            return Err(WriteFolderError::Write(Vec::new()));
        }
        let mut seen = BTreeSet::new();
        for file in files {
            if !is_safe_name(&file.name) || !seen.insert(same_file_key(&file.name)) {
                return Err(WriteFolderError::Write(Vec::new()));
            }
        }
        if !replace {
            let existing: BTreeSet<String> = std::fs::read_dir(folder)
                .map_err(|_| WriteFolderError::Write(Vec::new()))?
                .filter_map(Result::ok)
                .filter_map(|entry| entry.file_name().into_string().ok())
                .map(|name| same_file_key(&name))
                .collect();
            let clashes: Vec<String> = files
                .iter()
                .filter(|file| existing.contains(&same_file_key(&file.name)))
                .map(|file| file.name.clone())
                .collect();
            if !clashes.is_empty() {
                return Err(WriteFolderError::Exists(clashes));
            }
        }
        let mut written = Vec::with_capacity(files.len());
        for file in files {
            let path = folder.join(&file.name);
            if crate::files::write_atomic(&path, &file.bytes).is_err() {
                return Err(WriteFolderError::Write(written));
            }
            written.push(file.name.clone());
        }
        Ok(written)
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
/// with bit 11 of the flags. No ZIP64.
///
/// # Errors
///
/// [`ZipError::TooManyEntries`] beyond [`MAX_PICKED_FILES`] times the
/// writable formats, [`ZipError::TooLarge`] beyond 4 GiB.
pub fn zip_checked(files: &[Named], csv: &str) -> Result<Vec<u8>, ZipError> {
    let max_files = MAX_PICKED_FILES.saturating_mul(WRITABLE.len());
    if files.len() > max_files {
        return Err(ZipError::TooManyEntries(files.len().saturating_add(1)));
    }
    let entries: Vec<(&str, &[u8])> = files
        .iter()
        .map(|file| (file.name.as_str(), file.bytes.as_slice()))
        .chain(std::iter::once(("rapporto.csv", csv.as_bytes())))
        .collect();
    if entries.len() > usize::from(u16::MAX) {
        return Err(ZipError::TooLarge);
    }
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    let mut count: u16 = 0;
    let mut total: u64 = 0;
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| ZipError::TooLarge)?;
        let size = u32::try_from(data.len()).map_err(|_| ZipError::TooLarge)?;
        let crc = crc32(data);
        let compressed = miniz_oxide::deflate::compress_to_vec(data, 6);
        let compressed_size = u32::try_from(compressed.len()).map_err(|_| ZipError::TooLarge)?;
        let local_offset = u32::try_from(total).map_err(|_| ZipError::TooLarge)?;
        let record = 30_u64
            .checked_add(u64::from(name_len))
            .and_then(|n| n.checked_add(u64::from(compressed_size)))
            .ok_or(ZipError::TooLarge)?;
        total = total.checked_add(record).ok_or(ZipError::TooLarge)?;
        if total > u64::from(u32::MAX) {
            return Err(ZipError::TooLarge);
        }
        // Local file header.
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&0x0800_u16.to_le_bytes());
        out.extend_from_slice(&8_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0x0021_u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&compressed_size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&compressed);

        // Central directory record.
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0x0800_u16.to_le_bytes());
        central.extend_from_slice(&8_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0x0021_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&compressed_size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
        count = count.checked_add(1).ok_or(ZipError::TooLarge)?;
    }
    let central_offset = u64::try_from(out.len()).map_err(|_| ZipError::TooLarge)?;
    let central_size = u64::try_from(central.len()).map_err(|_| ZipError::TooLarge)?;
    let total_size = central_offset
        .checked_add(central_size)
        .and_then(|n| n.checked_add(22))
        .ok_or(ZipError::TooLarge)?;
    if total_size > u64::from(u32::MAX) {
        return Err(ZipError::TooLarge);
    }
    out.extend_from_slice(&central);
    // End of central directory.
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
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
}
