// SPDX-License-Identifier: AGPL-3.0-or-later

//! Opening and exporting (ADR 0012, ADR 0013, ADR 0014).
//!
//! A machine file becomes a document of stitch blocks
//! (`Document::from_machine`); a `.ric` file is the document itself
//! (`ricuci_doc::native`). Exporting writes the machine design of the editor
//! with `ricuci-formats`.
//!
//! Opening and exporting work on bytes: the dialogs, the drag and drop and the
//! download live in `files.rs`, which differs between desktop and browser.

use std::fmt;

use ricuci_doc::machine::{Command, MachineDesign};
use ricuci_doc::native::{self, NativeError};
use ricuci_doc::{Document, MachineOutput};
use ricuci_formats::{
    Format, MAX_INPUT_LEN, READABLE, ReadError, TrimMode, WriteError, WriteOptions, Written,
};

use crate::i18n::tr_args;
use crate::mesh;

/// Extension of the native file (ADR 0014).
pub const NATIVE_EXTENSION: &str = "ric";

/// Largest side of a design the app opens, in millimetres (10 m). Real
/// designs are under half a metre; the limit keeps the hoop, the grid and the
/// GPU work bounded.
pub const MAX_DESIGN_MM: f64 = 10_000.0;

/// A file read into a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    /// Name of the file, with its extension.
    pub file_name: String,
    /// The machine format it was read from; `None` for a `.ric` file or an
    /// imported SVG.
    pub format: Option<Format>,
    /// The document.
    pub document: Document,
    /// An SVG drawing imported into a new document (ADR 0030): saving never
    /// writes over the original file.
    pub imported: bool,
    /// What the SVG import could not bring as it is.
    pub svg_warnings: Vec<ricuci_doc::svg::SvgWarning>,
}

/// Why a file did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OpenError {
    /// Neither the extension nor the content says which format it is.
    UnknownFormat,
    /// Larger than [`ricuci_formats::MAX_INPUT_LEN`].
    TooLarge,
    /// More than [`ricuci_formats::MAX_RECORDS`] records, a side longer than
    /// [`MAX_DESIGN_MM`], or beyond the limits of the document.
    DesignTooLarge,
    /// The reader refused the content.
    Read(ReadError),
    /// The `.ric` file could not be read.
    Native(NativeError),
    /// The SVG drawing could not be imported (ADR 0030).
    Svg(ricuci_doc::svg::SvgError),
}

/// The file looks like an SVG drawing: `.svg` extension, or XML text with an
/// `<svg` element near the start.
#[must_use]
pub fn looks_like_svg(file_name: &str, bytes: &[u8]) -> bool {
    let extension = file_name.rsplit_once('.').map(|(_, ext)| ext);
    if extension.is_some_and(|ext| ext.eq_ignore_ascii_case("svg")) {
        return true;
    }
    let head = &bytes[..bytes.len().min(4096)];
    let start = head
        .strip_prefix(b"\xEF\xBB\xBF".as_slice())
        .unwrap_or(head);
    start.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<')
        && head.windows(4).any(|w| w.eq_ignore_ascii_case(b"<svg"))
}

/// A new document with the drawing of the SVG file `bytes`, in a hoop that
/// holds it.
fn open_svg(
    file_name: &str,
    bytes: &[u8],
    options: &ricuci_doc::svg::SvgOptions,
) -> Result<Opened, OpenError> {
    let imported = ricuci_doc::svg::import(bytes, options).map_err(OpenError::Svg)?;
    let (width, height) = imported.size_mm;
    if !(width.is_finite() && height.is_finite()) || width > MAX_DESIGN_MM || height > MAX_DESIGN_MM
    {
        return Err(OpenError::DesignTooLarge);
    }
    let mut document = Document::new();
    // The import numbers its objects from 1.
    document.next_id = 1;
    let side = |s: f64| (((s + 10.0) / 10.0).ceil() * 10.0).max(100.0);
    document.hoop.width_mm = side(width);
    document.hoop.height_mm = side(height);
    document.hoop.declared = false;
    ricuci_doc::Command::AddObjects {
        index: 0,
        objects: imported.objects,
    }
    .apply(&mut document)
    .map_err(|_| OpenError::DesignTooLarge)?;
    Ok(Opened {
        file_name: file_name.to_owned(),
        format: None,
        document,
        imported: true,
        svg_warnings: imported.warnings,
    })
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFormat => f.write_str("unknown file format"),
            Self::TooLarge => f.write_str("the file is too large"),
            Self::DesignTooLarge => f.write_str("the design is too large to show"),
            Self::Read(err) => write!(f, "{err}"),
            Self::Native(err) => write!(f, "{err}"),
            Self::Svg(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// The name of the `n`-th stitch block of an opened file, from 1.
#[must_use]
pub fn block_name(n: usize) -> String {
    tr_args("object.block_name", &[("n", &n.to_string())])
}

/// Reads a `.ric` file or a machine file.
///
/// The `.ric` extension, or content that starts with `{`, opens the native
/// file. Otherwise the format comes from the extension of `file_name`, then
/// from the content ([`ricuci_formats::detect`]).
///
/// # Errors
///
/// [`OpenError`] when the format is unknown, the file is too large or the
/// reader refuses it.
pub fn open(file_name: &str, bytes: &[u8]) -> Result<Opened, OpenError> {
    open_with(file_name, bytes, &ricuci_doc::svg::SvgOptions::default())
}

/// [`open`], with the options of an SVG import (the threads to choose from).
///
/// # Errors
///
/// As [`open`], and [`OpenError::Svg`] for an SVG that does not import.
pub fn open_with(
    file_name: &str,
    bytes: &[u8],
    svg: &ricuci_doc::svg::SvgOptions,
) -> Result<Opened, OpenError> {
    let extension = file_name.rsplit_once('.').map(|(_, ext)| ext);
    let native = extension.is_some_and(|ext| ext.eq_ignore_ascii_case(NATIVE_EXTENSION))
        || bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{');
    if native {
        let document = native::load(bytes).map_err(OpenError::Native)?;
        return Ok(Opened {
            file_name: file_name.to_owned(),
            format: None,
            document,
            imported: false,
            svg_warnings: Vec::new(),
        });
    }
    if looks_like_svg(file_name, bytes) {
        return open_svg(file_name, bytes, svg);
    }

    if bytes.len() > MAX_INPUT_LEN {
        return Err(OpenError::TooLarge);
    }
    let from_extension = extension
        .and_then(Format::from_name)
        .filter(|format| READABLE.contains(format));
    let format = match from_extension.or_else(|| ricuci_formats::detect(bytes)) {
        Some(format) => format,
        None => return Err(OpenError::UnknownFormat),
    };
    let design = ricuci_formats::read(format, bytes).map_err(OpenError::Read)?;
    if design.records.len() > ricuci_formats::MAX_RECORDS {
        return Err(OpenError::DesignTooLarge);
    }
    if let Some(b) = bounds_mm(&design)
        && (b[2] - b[0] > MAX_DESIGN_MM || b[3] - b[1] > MAX_DESIGN_MM)
    {
        return Err(OpenError::DesignTooLarge);
    }
    let document =
        Document::from_machine(&design, block_name).map_err(|_| OpenError::DesignTooLarge)?;
    Ok(Opened {
        file_name: file_name.to_owned(),
        format: Some(format),
        document,
        imported: false,
        svg_warnings: Vec::new(),
    })
}

/// Writes the machine design of `output` in `format`.
///
/// `name` is the label stored in the formats that have one; `date` is the UTC
/// date `YYYYMMDDHHmmss` that JEF stores.
///
/// # Errors
///
/// The [`WriteError`] of `ricuci_formats::write`.
pub fn export(
    output: &MachineOutput,
    format: Format,
    name: &str,
    date: &str,
) -> Result<Written, WriteError> {
    ricuci_formats::write(
        format,
        &output.design,
        &WriteOptions {
            label: Some(name.to_owned()),
            date: Some(date.to_owned()),
            hoop: None,
            trims: TrimMode::default(),
        },
    )
}

/// `[min_x, min_y, max_x, max_y]` of the records in model millimetres (y up),
/// `End` excluded; `None` without records.
#[must_use]
pub fn bounds_mm(design: &MachineDesign) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    for r in design.records.iter().filter(|r| r.command != Command::End) {
        let p = mesh::to_mm(r);
        let b = bounds.get_or_insert([p[0], p[1], p[0], p[1]]);
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    bounds
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::machine::Record;

    #[test]
    fn bounds_are_in_millimetres_with_y_up() {
        let design = MachineDesign {
            records: vec![
                Record::new(100.0, 200.0, Command::Stitch),
                Record::new(500.0, 800.0, Command::Stitch),
                Record::new(9_000.0, 9_000.0, Command::End),
            ],
            ..MachineDesign::default()
        };
        assert_eq!(bounds_mm(&design), Some([10.0, -80.0, 50.0, -20.0]));
        assert_eq!(bounds_mm(&MachineDesign::default()), None);
    }

    #[test]
    fn the_native_file_is_recognised_by_name_or_content() {
        // The reader of `.ric` arrives with the P5 slice D2: until then the
        // error says so, and the content never reaches a machine reader.
        assert!(matches!(
            open("a.ric", b"not json"),
            Err(OpenError::Native(_))
        ));
        assert!(matches!(
            open("a.bin", b"  {\"format\":\"ricuci\"}"),
            Err(OpenError::Native(_))
        ));
    }
}
