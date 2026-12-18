// SPDX-License-Identifier: AGPL-3.0-or-later

//! The open design: a machine file read with `ricuci-formats`, its mesh and its
//! hoop (ADR 0011, ADR 0012).
//!
//! Opening and saving work on bytes: the dialogs, the drag and drop and the
//! download live in `files.rs`, which differs between desktop and browser.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ricuci_doc::machine::{Command, MachineDesign};
use ricuci_formats::{
    Format, MAX_INPUT_LEN, READABLE, ReadError, TrimMode, WriteError, WriteOptions, Written,
};

use crate::mesh::{self, StitchMesh};

/// Smallest side of the hoop chosen for a design, in millimetres.
pub const MIN_HOOP_MM: f64 = 100.0;
/// Free border added around a design that does not fit the hoop of its file,
/// in millimetres (half on each side).
pub const HOOP_MARGIN_MM: f64 = 10.0;
/// The hoop sides are rounded up to a multiple of this, in millimetres.
pub const HOOP_STEP_MM: f64 = 10.0;

/// Source of the generation numbers: each new design gets the next one.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// A design ready to be shown and saved.
#[derive(Debug, Clone)]
pub struct LoadedDesign {
    /// Name of the file it came from, with its extension.
    pub file_name: String,
    /// Format it was read from; `None` for a design made in the app (the
    /// synthetic design of the measurement).
    pub format: Option<Format>,
    /// The records as read.
    pub design: MachineDesign,
    /// The mesh for the GPU, shared with the paint callback.
    pub mesh: Arc<StitchMesh>,
    /// Width and height of the hoop, in millimetres, centred on the origin.
    pub hoop_mm: [f64; 2],
    /// Changes with every design: the renderer uploads the mesh again when it
    /// sees a new value.
    pub generation: u64,
}

impl LoadedDesign {
    /// Builds the mesh and chooses the hoop of `design`.
    #[must_use]
    pub fn from_design(file_name: &str, format: Option<Format>, design: MachineDesign) -> Self {
        let mesh = Arc::new(mesh::build(&design));
        let hoop_mm = hoop_for(&design);
        Self {
            file_name: file_name.to_owned(),
            format,
            design,
            mesh,
            hoop_mm,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        }
    }
}

/// Why a file did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OpenError {
    /// Neither the extension nor the content says which format it is.
    UnknownFormat,
    /// Larger than [`ricuci_formats::MAX_INPUT_LEN`].
    TooLarge,
    /// The reader refused the content.
    Read(ReadError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFormat => f.write_str("unknown file format"),
            Self::TooLarge => f.write_str("the file is too large"),
            Self::Read(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Reads a machine file.
///
/// The format comes from the extension of `file_name`, then from the content
/// ([`ricuci_formats::detect`]).
///
/// # Errors
///
/// [`OpenError`] when the format is unknown, the file is too large or the
/// reader refuses it.
pub fn open(file_name: &str, bytes: &[u8]) -> Result<LoadedDesign, OpenError> {
    if bytes.len() > MAX_INPUT_LEN {
        return Err(OpenError::TooLarge);
    }
    let from_extension = file_name
        .rsplit_once('.')
        .and_then(|(_, ext)| Format::from_name(ext))
        .filter(|format| READABLE.contains(format));
    let format = match from_extension.or_else(|| ricuci_formats::detect(bytes)) {
        Some(format) => format,
        None => return Err(OpenError::UnknownFormat),
    };
    let design = ricuci_formats::read(format, bytes).map_err(OpenError::Read)?;
    Ok(LoadedDesign::from_design(file_name, Some(format), design))
}

/// Writes `design` in `format`.
///
/// `name` is the label stored in the formats that have one; `date` is the UTC
/// date `YYYYMMDDHHmmss` that JEF stores.
///
/// # Errors
///
/// The [`WriteError`] of `ricuci_formats::write`.
pub fn save(
    design: &LoadedDesign,
    format: Format,
    name: &str,
    date: &str,
) -> Result<Written, WriteError> {
    ricuci_formats::write(
        format,
        &design.design,
        &WriteOptions {
            label: Some(name.to_owned()),
            date: Some(date.to_owned()),
            hoop: None,
            trims: TrimMode::default(),
        },
    )
}

/// The hoop of a design, in millimetres (ADR 0012, point 5).
///
/// - The hoop of the file, when every record fits in it.
/// - Otherwise, for each axis: twice the largest distance from the centre,
///   plus [`HOOP_MARGIN_MM`], rounded up to [`HOOP_STEP_MM`], at least
///   [`MIN_HOOP_MM`].
#[must_use]
pub fn hoop_for(design: &MachineDesign) -> [f64; 2] {
    let mut reach = [0.0f64; 2];
    for r in design.records.iter().filter(|r| r.command != Command::End) {
        let p = mesh::to_mm(r);
        reach[0] = reach[0].max(p[0].abs());
        reach[1] = reach[1].max(p[1].abs());
    }
    if let Some(hoop) = &design.hoop {
        let size = [f64::from(hoop.width) / 10.0, f64::from(hoop.height) / 10.0];
        if size[0] > 0.0 && size[1] > 0.0 && reach[0] * 2.0 <= size[0] && reach[1] * 2.0 <= size[1]
        {
            return size;
        }
    }
    reach.map(|r| {
        let side = ((r * 2.0 + HOOP_MARGIN_MM) / HOOP_STEP_MM).ceil() * HOOP_STEP_MM;
        side.max(MIN_HOOP_MM)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::machine::{Hoop, Record};

    fn stitches(points: &[(f64, f64)]) -> MachineDesign {
        MachineDesign {
            records: points
                .iter()
                .map(|&(x, y)| Record::new(x, y, Command::Stitch))
                .collect(),
            ..MachineDesign::default()
        }
    }

    #[test]
    fn a_small_design_gets_the_smallest_hoop() {
        assert_eq!(
            hoop_for(&stitches(&[(-100.0, 50.0), (100.0, -50.0)])),
            [100.0, 100.0]
        );
        assert_eq!(hoop_for(&MachineDesign::default()), [100.0, 100.0]);
    }

    #[test]
    fn a_large_design_gets_a_rounded_hoop_with_a_margin() {
        // 61 mm from the centre on x: 122 + 10 = 132, rounded up to 140.
        // 40 mm on y: 80 + 10 = 90, at least 100.
        assert_eq!(
            hoop_for(&stitches(&[(610.0, 0.0), (0.0, -400.0)])),
            [140.0, 100.0]
        );
    }

    #[test]
    fn the_hoop_of_the_file_wins_when_the_design_fits() {
        let mut design = stitches(&[(600.0, 800.0)]);
        design.hoop = Some(Hoop {
            width: 1300,
            height: 1800,
            name: None,
        });
        assert_eq!(hoop_for(&design), [130.0, 180.0]);
        design
            .records
            .push(Record::new(700.0, 0.0, Command::Stitch));
        assert_eq!(hoop_for(&design), [150.0, 170.0]);
    }

    #[test]
    fn every_design_gets_a_new_generation() {
        let a = LoadedDesign::from_design("a.dst", Some(Format::Dst), stitches(&[(0.0, 0.0)]));
        let b = LoadedDesign::from_design("a.dst", Some(Format::Dst), stitches(&[(0.0, 0.0)]));
        assert_ne!(a.generation, b.generation);
        assert_eq!(a.hoop_mm, [100.0, 100.0]);
    }
}
