// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machine embroidery formats for Ricuci Studio: 13 readers and 10 writers.
//!
//! The formats are a Rust port of the Ricuci converter v0.4.0
//! (`embroidery-converter-kit`, MIT, same author). That converter is the
//! oracle: the tests compare every read and every write with golden files
//! made by its pinned build (ADR 0005, ADR 0011). Some parts of the converter
//! are themselves ports of pyembroidery (MIT) and libembroidery (zlib); the
//! files that derive from them say so, and `NOTICE` keeps their notices.
//!
//! Rules:
//! - bytes in, values out: the caller reads and writes files (ADR 0004);
//! - coordinates are absolute, in 0.1 mm, y pointing down, as `f64`
//!   ([`ricuci_doc::machine`]); writers quantize;
//! - only IEEE-exact arithmetic (ADR 0010, `clippy.toml`); Python rounding is
//!   reproduced, JavaScript integer semantics too where they reach the bytes;
//! - no clock: the JEF date comes from [`WriteOptions::date`];
//! - input files are untrusted, in the browser too: a reader never panics,
//!   allocates no more than the input justifies and always makes progress.
//!
//! Warning and error texts are English, for logs. The app shows the user the
//! [`WarningCode`] or the error variant through its i18n keys.

use std::fmt;

pub use ricuci_doc::machine::{Command, DesignInfo, Extents, Hoop, MachineDesign, Record, Thread};

// Shared helpers with the semantics of the converter's TypeScript.
pub(crate) mod binary;

// Base modules of the port.
mod charts;
mod color;
mod embcompress;
mod encoder;
mod settings;
mod transforms;

pub mod geometry;
pub mod hoops;

// P8 (ADR 0023): machine presets per brand and the compatibility check.
pub mod batch;
pub mod compat;
pub mod machine_models;
pub mod machines;

// One module per format family (slices B1, B2, B3 and V).
mod dst;
mod exp;
mod hus;
mod hus_vip_body;
mod jef;
mod pcs;
mod pec;
mod pec_graphics;
mod pes;
mod pes_v11;
mod sew;
mod shv;
mod vip;
mod vp3;
mod xxx;
mod zhs;
mod zhs_codec;

#[cfg(test)]
mod oracle_tests;

/// Largest input a reader accepts, in bytes. Real machine files are far
/// smaller; the limit only stops absurd inputs.
pub const MAX_INPUT_LEN: usize = 16 * 1024 * 1024;

/// Most records a reader builds or a writer handles. Real designs have well
/// under a million; the limit keeps memory bounded, in the browser too.
pub const MAX_RECORDS: usize = 2_000_000;

/// Largest coordinate a writer accepts, in 0.1 mm (100 m). Beyond it a
/// writer would split one move into millions of steps.
pub const MAX_COORDINATE: f64 = 1_000_000.0;

/// A machine format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    /// Tajima DST.
    Dst,
    /// Melco EXP.
    Exp,
    /// Husqvarna Viking HUS.
    Hus,
    /// Janome JEF.
    Jef,
    /// Pfaff PCS.
    Pcs,
    /// Brother PEC.
    Pec,
    /// Brother PES.
    Pes,
    /// Janome SEW.
    Sew,
    /// Husqvarna Viking SHV.
    Shv,
    /// Pfaff VIP.
    Vip,
    /// Pfaff VP3.
    Vp3,
    /// Singer XXX.
    Xxx,
    /// Zeng Hsing ZHS.
    Zhs,
}

/// Readable formats, in the order of the converter.
pub const READABLE: [Format; 13] = [
    Format::Vip,
    Format::Zhs,
    Format::Dst,
    Format::Exp,
    Format::Jef,
    Format::Pec,
    Format::Pes,
    Format::Vp3,
    Format::Hus,
    Format::Xxx,
    Format::Sew,
    Format::Shv,
    Format::Pcs,
];

/// Writable formats, in the order of the converter.
pub const WRITABLE: [Format; 10] = [
    Format::Zhs,
    Format::Dst,
    Format::Exp,
    Format::Jef,
    Format::Pec,
    Format::Pes,
    Format::Vp3,
    Format::Hus,
    Format::Vip,
    Format::Xxx,
];

impl Format {
    /// File extension, lower case, without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Dst => "dst",
            Self::Exp => "exp",
            Self::Hus => "hus",
            Self::Jef => "jef",
            Self::Pcs => "pcs",
            Self::Pec => "pec",
            Self::Pes => "pes",
            Self::Sew => "sew",
            Self::Shv => "shv",
            Self::Vip => "vip",
            Self::Vp3 => "vp3",
            Self::Xxx => "xxx",
            Self::Zhs => "zhs",
        }
    }

    /// The format of an extension or a file name: `"pes"`, `".PES"` and
    /// `"design.pes"` all give [`Format::Pes`].
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let ext = name.rsplit_once('.').map_or(name, |(_, ext)| ext);
        READABLE
            .into_iter()
            .find(|f| f.extension().eq_ignore_ascii_case(ext))
    }

    /// Whether Ricuci can write this format.
    #[must_use]
    pub fn can_write(self) -> bool {
        WRITABLE.contains(&self)
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

/// The format of `data` from its signature, for the formats that have one
/// (VIP, ZHS, PEC, PES, VP3, checked in this order). The others are known
/// only by their extension.
#[must_use]
pub fn detect(data: &[u8]) -> Option<Format> {
    if vip::sniff(data) {
        Some(Format::Vip)
    } else if zhs::sniff(data) {
        Some(Format::Zhs)
    } else if pec::sniff(data) {
        Some(Format::Pec)
    } else if pes::sniff(data) {
        Some(Format::Pes)
    } else if vp3::sniff(data) {
        Some(Format::Vp3)
    } else {
        None
    }
}

/// Reads `data` as `format`.
///
/// # Errors
///
/// [`ReadError`] if the bytes are not a valid file of that format.
pub fn read(format: Format, data: &[u8]) -> Result<MachineDesign, ReadError> {
    if data.len() > MAX_INPUT_LEN {
        return Err(ReadError::TooLarge);
    }
    match format {
        Format::Dst => dst::read(data),
        Format::Exp => exp::read(data),
        Format::Hus => hus::read(data),
        Format::Jef => jef::read(data),
        Format::Pcs => pcs::read(data),
        Format::Pec => pec::read(data),
        Format::Pes => pes::read(data),
        Format::Sew => sew::read(data),
        Format::Shv => shv::read(data),
        Format::Vip => vip::read(data),
        Format::Vp3 => vp3::read(data),
        Format::Xxx => xxx::read(data),
        Format::Zhs => zhs::read(data),
    }
}

/// Writes `design` as `format`.
///
/// # Errors
///
/// [`WriteError`] if the format has no writer, an option is invalid, a
/// coordinate is not finite or the design does not fit the format.
pub fn write(
    format: Format,
    design: &MachineDesign,
    options: &WriteOptions,
) -> Result<Written, WriteError> {
    if design
        .records
        .iter()
        .any(|r| !r.x.is_finite() || !r.y.is_finite())
    {
        return Err(WriteError::NonFinite);
    }
    if design
        .records
        .iter()
        .any(|r| r.x.abs() > MAX_COORDINATE || r.y.abs() > MAX_COORDINATE)
    {
        return Err(WriteError::Unsupported(UnsupportedReason::TooLarge));
    }
    if design.records.len() > MAX_RECORDS {
        return Err(WriteError::Unsupported(UnsupportedReason::TooManyRecords));
    }
    if let Some(date) = &options.date
        && !(date.len() == 14 && date.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(WriteError::InvalidOption { name: "date" });
    }
    match format {
        Format::Dst => dst::write(design, options),
        Format::Exp => exp::write(design, options),
        Format::Hus => hus::write(design, options),
        Format::Jef => jef::write(design, options),
        Format::Pec => pec::write(design, options),
        Format::Pes => pes::write(design, options),
        Format::Vip => vip::write(design, options),
        Format::Vp3 => vp3::write(design, options),
        Format::Xxx => xxx::write(design, options),
        Format::Zhs => zhs::write(design, options),
        Format::Pcs | Format::Sew | Format::Shv => Err(WriteError::NotWritable(format)),
    }
}

/// Date written by the JEF writer when [`WriteOptions::date`] is `None`
/// (`YYYYMMDDHHmmss`). The core has no clock (ADR 0011); the app passes the
/// current UTC time.
pub const DEFAULT_DATE: &str = "20000101000000";

/// What to do with trims in formats that cannot store them (ZHS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrimMode {
    /// Drop the trims; the floating threads are cut by hand.
    #[default]
    Drop,
    /// Turn each trim inside a colour block into a machine stop.
    Pause,
}

/// Options of a writer. Each format uses only the fields it can store.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WriteOptions {
    /// Design name (DST, PEC, PES). `None` writes `Untitled`.
    pub label: Option<String>,
    /// Date as `YYYYMMDDHHmmss` (JEF). `None` writes [`DEFAULT_DATE`].
    pub date: Option<String>,
    /// Target hoop (PES, JEF, ZHS). `None` keeps the format default.
    pub hoop: Option<Hoop>,
    /// Trims in ZHS.
    pub trims: TrimMode,
}

/// Bytes of a written file, with what the writer had to change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Written {
    /// File content.
    pub bytes: Vec<u8>,
    /// Changes the format forced, in the order they happened.
    pub warnings: Vec<Warning>,
}

/// A change the writer made because the format cannot store the design as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// What happened; the app turns it into a message for the user.
    pub code: WarningCode,
    /// Details in English, for logs.
    pub message: String,
}

/// Kind of a [`Warning`], one per code of the converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WarningCode {
    /// A ZHS delta of ±63 was moved by one unit.
    Delta63Shifted,
    /// A ZHS header byte the writer cannot reproduce was set to zero.
    Metadata0x83Zeroed,
    /// More colour blocks than threads: a filler thread was added.
    FillerThread,
    /// Colours were replaced by the nearest colour of the format's chart.
    ColorQuantized,
    /// The design is larger than the chosen hoop.
    HoopFitExceeded,
    /// The format cannot declare the chosen hoop.
    HoopUnsupported,
    /// Trims were dropped.
    TrimDropped,
}

impl WarningCode {
    /// The code as the converter spells it, for example `TRIM_DROPPED`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delta63Shifted => "DELTA_63_SHIFTED",
            Self::Metadata0x83Zeroed => "METADATA_0X83_ZEROED",
            Self::FillerThread => "FILLER_THREAD",
            Self::ColorQuantized => "COLOR_QUANTIZED",
            Self::HoopFitExceeded => "HOOP_FIT_EXCEEDED",
            Self::HoopUnsupported => "HOOP_UNSUPPORTED",
            Self::TrimDropped => "TRIM_DROPPED",
        }
    }
}

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReadError {
    /// Ricuci has no reader for this format.
    NotReadable(Format),
    /// The signature is not the one of the format.
    BadSignature,
    /// The file ends before a required part.
    Truncated,
    /// A field has an impossible value.
    Corrupt {
        /// Which part, in English.
        what: &'static str,
    },
    /// The file is larger than the reader accepts.
    TooLarge,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotReadable(format) => write!(f, "no reader for the {format} format"),
            Self::BadSignature => f.write_str("the file signature does not match the format"),
            Self::Truncated => f.write_str("the file is truncated"),
            Self::Corrupt { what } => write!(f, "corrupt file: {what}"),
            Self::TooLarge => f.write_str("the file is too large"),
        }
    }
}

impl std::error::Error for ReadError {}

/// Why a design could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteError {
    /// Ricuci has no writer for this format.
    NotWritable(Format),
    /// The format cannot store this design.
    Unsupported(UnsupportedReason),
    /// An option has an invalid value.
    InvalidOption {
        /// Name of the field of [`WriteOptions`].
        name: &'static str,
    },
    /// A coordinate is NaN or infinite.
    NonFinite,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotWritable(format) => write!(f, "no writer for the {format} format"),
            Self::Unsupported(reason) => {
                write!(
                    f,
                    "the format cannot store this design ({})",
                    reason.as_str()
                )
            }
            Self::InvalidOption { name } => write!(f, "invalid writer option `{name}`"),
            Self::NonFinite => f.write_str("a coordinate is not a finite number"),
        }
    }
}

impl std::error::Error for WriteError {}

/// Why a format cannot store a design, one per reason of the converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UnsupportedReason {
    /// The design has no stitches.
    Empty,
    /// More than one colour.
    MultiColor,
    /// Trims.
    Trim,
    /// Jumps.
    Jump,
    /// Stops.
    Stop,
    /// A move longer than the format can encode.
    DeltaRange,
    /// More records than the format can count.
    TooManyRecords,
    /// The design is larger than the format can address.
    TooLarge,
}

impl UnsupportedReason {
    /// The reason as the converter spells it, for example `EMPTY`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "EMPTY",
            Self::MultiColor => "MULTI_COLOR",
            Self::Trim => "TRIM",
            Self::Jump => "JUMP",
            Self::Stop => "STOP",
            Self::DeltaRange => "DELTA_RANGE",
            Self::TooManyRecords => "TOO_MANY_RECORDS",
            Self::TooLarge => "TOO_LARGE",
        }
    }
}
