// SPDX-License-Identifier: AGPL-3.0-or-later

//! The native `.ric` file (ADR 0014): JSON UTF-8 with `serde_json`.
//!
//! # Contract
//!
//! - Envelope: `{"format":"ricuci","version":1,"saved_at":…,"app":…,
//!   "document":{…}}`, compact, with a final newline.
//! - The file types are private mirrors of the model (`…File` structs with
//!   `serde` derives), so the model does not depend on `serde` and the file
//!   can change version on its own.
//! - Same document and same [`SaveMeta`], same bytes. `load(save(doc))`
//!   equals `doc`; `save(load(bytes))` gives `bytes` back for a file this
//!   version wrote.
//! - `f64` are written in the shortest form that reads back equal, and read
//!   back bit for bit (`float_roundtrip`). `-0.0` stays `-0.0`.
//! - Reading is untrusted input: size limit first, then JSON, then the limits
//!   of ADR 0013 and the ranges of the engine parameters. Unknown fields are
//!   ignored. No panic on any input.

use std::fmt;

use crate::document::Document;

/// Current major version of the format.
pub const VERSION: u32 = 1;

/// Largest file [`load`] reads, bytes.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;

/// What the app writes into the envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveMeta {
    /// Save time, UTC, ISO 8601 (`2026-12-19T10:30:00Z`). The app reads the
    /// clock; this crate does not.
    pub saved_at: String,
    /// Version of the app, for example `0.1.0`.
    pub app: String,
}

/// Why a file could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NativeError {
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge,
    /// Not JSON, or JSON of another program (`format` is not `"ricuci"`).
    NotRicuci,
    /// A major version this app does not read.
    UnsupportedVersion(u32),
    /// The JSON does not match the format: the message of the parser, with
    /// line and column.
    Malformed(String),
    /// The content breaks a limit or a range; the reason, in English.
    Invalid(String),
    /// Not written yet (P5 contract skeleton).
    NotImplemented,
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the file is too large"),
            Self::NotRicuci => f.write_str("not a Ricuci file"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported file version {v}"),
            Self::Malformed(m) => write!(f, "malformed file: {m}"),
            Self::Invalid(m) => write!(f, "invalid file: {m}"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for NativeError {}

/// The bytes of the `.ric` file of `doc`.
#[must_use]
pub fn save(doc: &Document, meta: &SaveMeta) -> Vec<u8> {
    let _ = (doc, meta);
    Vec::new()
}

/// The document of a `.ric` file.
///
/// # Errors
///
/// [`NativeError`] for a file that is too large, not ours, of another major
/// version, malformed, or beyond the limits.
pub fn load(bytes: &[u8]) -> Result<Document, NativeError> {
    let _ = bytes;
    Err(NativeError::NotImplemented)
}
