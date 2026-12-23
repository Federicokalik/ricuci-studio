// SPDX-License-Identifier: AGPL-3.0-or-later

//! Versions of a document (ADR 0028).
//!
//! Content (W0 contract; slice V implements it):
//! - [`snapshot`] and [`restore`]: a whole `.ric` file (ADR 0014),
//!   compressed with deflate, and back, with a limit on the inflated size;
//! - [`summary`]: objects, stitches and colours of a version, for the list;
//! - [`diff`]: what changed between two documents, as [`Change`]s;
//! - [`retain`]: which versions to keep (point 5), a pure function of the
//!   list and the time.
//!
//! Rules: no I/O, no clock (the caller gives the time, UTC seconds);
//! deterministic; a snapshot is untrusted data when it is read back.

use crate::machine::MachineDesign;
use crate::object::ObjectId;
use crate::{Document, native};
use std::fmt;

/// Largest inflated snapshot, bytes: the limit of a `.ric` file.
pub const MAX_RESTORED_BYTES: usize = native::MAX_FILE_BYTES;
/// Every automatic version is kept for this long, seconds (point 5).
pub const KEEP_ALL_SECS: i64 = 24 * 3600;
/// After [`KEEP_ALL_SECS`], one automatic version a day until this age, seconds.
pub const DAILY_UNTIL_SECS: i64 = 30 * 24 * 3600;
/// Then one automatic version a week.
pub const WEEK_SECS: i64 = 7 * 24 * 3600;
/// Most versions of a document.
pub const MAX_VERSIONS: usize = 200;
/// Most bytes of the snapshots of a document.
pub const MAX_VERSION_BYTES: u64 = 500 * 1024 * 1024;
/// Longest name of a version, bytes.
pub const MAX_NAME_BYTES: usize = 200;

/// Counts shown next to a version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Summary {
    /// Objects of the document.
    pub objects: usize,
    /// Stitches of the stitched design (0 when not stitched).
    pub stitches: usize,
    /// Colour blocks of the stitched design.
    pub colors: usize,
}

/// A version in the list of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionMeta {
    /// Sequence number, growing, unique in the document.
    pub seq: u64,
    /// When it was made, UTC seconds since 1970.
    pub time: i64,
    /// Name given by the user.
    pub name: Option<String>,
    /// Made by the automatic save, or before a restore.
    pub auto: bool,
    /// Counts.
    pub summary: Summary,
    /// Size of the snapshot, bytes.
    pub bytes: u64,
}

/// Why a snapshot cannot be read back.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VersionError {
    /// The inflated snapshot is larger than [`MAX_RESTORED_BYTES`].
    TooLarge,
    /// The bytes are not a snapshot.
    Corrupt,
    /// Placeholder of the P9 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the version is too large"),
            Self::Corrupt => f.write_str("the version is damaged"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for VersionError {}

/// The snapshot of the `.ric` bytes `ric`.
#[must_use]
pub fn snapshot(ric: &[u8]) -> Vec<u8> {
    // W0 skeleton (slice V).
    let _ = ric;
    Vec::new()
}

/// The `.ric` bytes of a snapshot.
///
/// # Errors
///
/// [`VersionError`] for bytes that are not a snapshot or inflate beyond
/// [`MAX_RESTORED_BYTES`].
pub fn restore(snapshot: &[u8]) -> Result<Vec<u8>, VersionError> {
    // W0 skeleton (slice V).
    let _ = snapshot;
    Err(VersionError::NotImplemented)
}

/// The counts of `doc`, with its stitched design when there is one.
#[must_use]
pub fn summary(doc: &Document, design: Option<&MachineDesign>) -> Summary {
    // W0 skeleton (slice V).
    let _ = (doc, design);
    Summary::default()
}

/// One difference between two documents, for the history page.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Change {
    /// An object only in the newer document.
    Added {
        /// Object.
        id: ObjectId,
        /// Its name.
        name: String,
    },
    /// An object only in the older document.
    Removed {
        /// Object.
        id: ObjectId,
        /// Its name.
        name: String,
    },
    /// Nodes, contours or placement changed.
    Geometry {
        /// Object.
        id: ObjectId,
        /// Its name in the newer document.
        name: String,
    },
    /// Stitch type or parameters changed.
    Stitch {
        /// Object.
        id: ObjectId,
        /// Its name in the newer document.
        name: String,
    },
    /// The thread colour changed.
    Color {
        /// Object.
        id: ObjectId,
        /// Its name in the newer document.
        name: String,
        /// Older colour, `0xRRGGBB`.
        from: Option<u32>,
        /// Newer colour.
        to: Option<u32>,
    },
    /// The object was renamed.
    Renamed {
        /// Object.
        id: ObjectId,
        /// Older name.
        from: String,
        /// Newer name.
        to: String,
    },
    /// The sewing order of the common objects changed.
    Order,
    /// The hoop changed, mm.
    Hoop {
        /// Older width and height.
        from: (f64, f64),
        /// Newer width and height.
        to: (f64, f64),
    },
    /// Stitch count of the stitched designs.
    Stitches {
        /// Older.
        from: usize,
        /// Newer.
        to: usize,
    },
    /// Colour changes of the stitched designs.
    ColorChanges {
        /// Older.
        from: usize,
        /// Newer.
        to: usize,
    },
    /// Trims of the stitched designs.
    Trims {
        /// Older.
        from: usize,
        /// Newer.
        to: usize,
    },
}

/// What changed from `old` to `new`: objects in the newer sewing order, then
/// removed objects in the older order, then order, hoop and the counts of the
/// stitched designs when both are given.
#[must_use]
pub fn diff(
    old: &Document,
    new: &Document,
    old_design: Option<&MachineDesign>,
    new_design: Option<&MachineDesign>,
) -> Vec<Change> {
    // W0 skeleton (slice V).
    let _ = (old, new, old_design, new_design);
    Vec::new()
}

/// Which of `versions` (any order) to keep at `now` (UTC seconds), as
/// flags in the same order: point 5 of ADR 0028, then [`MAX_VERSIONS`] and
/// [`MAX_VERSION_BYTES`], dropping the oldest automatic versions first.
/// Named versions are always kept.
#[must_use]
pub fn retain(versions: &[VersionMeta], now: i64) -> Vec<bool> {
    // W0 skeleton (slice V).
    let _ = now;
    vec![true; versions.len()]
}
