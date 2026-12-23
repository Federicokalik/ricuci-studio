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

use crate::machine::{Command as MachineCommand, MachineDesign};
use crate::object::ObjectBody;
use crate::object::ObjectId;
use crate::{Document, native};
use std::collections::{BTreeMap, BTreeSet};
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
    let mut out = Vec::new();
    out.extend_from_slice(b"RVS1");
    out.extend_from_slice(&(ric.len() as u64).to_le_bytes());
    out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(ric, 6));
    out
}

/// The `.ric` bytes of a snapshot.
///
/// # Errors
///
/// [`VersionError`] for bytes that are not a snapshot or inflate beyond
/// [`MAX_RESTORED_BYTES`].
pub fn restore(snapshot: &[u8]) -> Result<Vec<u8>, VersionError> {
    if snapshot.len() < 12 || &snapshot[..4] != b"RVS1" {
        return Err(VersionError::Corrupt);
    }
    let mut length = [0; 8];
    length.copy_from_slice(&snapshot[4..12]);
    let length = u64::from_le_bytes(length);
    if length > MAX_RESTORED_BYTES as u64 {
        return Err(VersionError::TooLarge);
    }
    let length = length as usize;
    let bytes = miniz_oxide::inflate::decompress_to_vec_with_limit(&snapshot[12..], length)
        .map_err(|_| VersionError::Corrupt)?;
    if bytes.len() != length {
        return Err(VersionError::Corrupt);
    }
    Ok(bytes)
}

/// The counts of `doc`, with its stitched design when there is one.
#[must_use]
pub fn summary(doc: &Document, design: Option<&MachineDesign>) -> Summary {
    Summary {
        objects: doc.objects.len(),
        stitches: design.map_or(0, |d| count(d, MachineCommand::Stitch)),
        colors: design.map_or(0, |d| {
            if d.records.iter().any(|r| r.command != MachineCommand::End) {
                count(d, MachineCommand::ColorChange) + 1
            } else {
                0
            }
        }),
    }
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
    let old_by_id: BTreeMap<_, _> = old.objects.iter().map(|o| (o.id, o)).collect();
    let new_ids: BTreeSet<_> = new.objects.iter().map(|o| o.id).collect();
    let mut changes = Vec::new();
    for object in &new.objects {
        let Some(previous) = old_by_id.get(&object.id) else {
            changes.push(Change::Added {
                id: object.id,
                name: object.name.clone(),
            });
            continue;
        };
        if previous.name != object.name {
            changes.push(Change::Renamed {
                id: object.id,
                from: previous.name.clone(),
                to: object.name.clone(),
            });
        }
        let from = previous.thread.as_ref().map(|t| t.rgb);
        let to = object.thread.as_ref().map(|t| t.rgb);
        if from != to {
            changes.push(Change::Color {
                id: object.id,
                name: object.name.clone(),
                from,
                to,
            });
        }
        let (stitch, geometry) = body_changes(&previous.body, &object.body);
        if stitch {
            changes.push(Change::Stitch {
                id: object.id,
                name: object.name.clone(),
            });
        }
        if geometry {
            changes.push(Change::Geometry {
                id: object.id,
                name: object.name.clone(),
            });
        }
    }
    for object in &old.objects {
        if !new_ids.contains(&object.id) {
            changes.push(Change::Removed {
                id: object.id,
                name: object.name.clone(),
            });
        }
    }
    let old_order: Vec<_> = old
        .objects
        .iter()
        .filter(|o| new_ids.contains(&o.id))
        .map(|o| o.id)
        .collect();
    let new_order: Vec<_> = new
        .objects
        .iter()
        .filter(|o| old_by_id.contains_key(&o.id))
        .map(|o| o.id)
        .collect();
    if old_order != new_order {
        changes.push(Change::Order);
    }
    if old.hoop != new.hoop {
        changes.push(Change::Hoop {
            from: (old.hoop.width_mm, old.hoop.height_mm),
            to: (new.hoop.width_mm, new.hoop.height_mm),
        });
    }
    if let (Some(a), Some(b)) = (old_design, new_design) {
        for (command, make) in [
            (
                MachineCommand::Stitch,
                (|from, to| Change::Stitches { from, to }) as fn(usize, usize) -> Change,
            ),
            (
                MachineCommand::ColorChange,
                (|from, to| Change::ColorChanges { from, to }) as fn(usize, usize) -> Change,
            ),
            (
                MachineCommand::Trim,
                (|from, to| Change::Trims { from, to }) as fn(usize, usize) -> Change,
            ),
        ] {
            let (from, to) = (count(a, command), count(b, command));
            if from != to {
                changes.push(make(from, to));
            }
        }
    }
    changes
}

/// Which of `versions` (any order) to keep at `now` (UTC seconds), as
/// flags in the same order: point 5 of ADR 0028, then [`MAX_VERSIONS`] and
/// [`MAX_VERSION_BYTES`], dropping the oldest automatic versions first.
/// Named versions are always kept.
#[must_use]
pub fn retain(versions: &[VersionMeta], now: i64) -> Vec<bool> {
    let mut keep = vec![false; versions.len()];
    let mut buckets = BTreeMap::new();
    for (i, version) in versions.iter().enumerate() {
        if version.name.is_some()
            || !version.auto
            || version.time > now
            || now.saturating_sub(version.time) < KEEP_ALL_SECS
        {
            keep[i] = true;
        } else {
            let age = now.saturating_sub(version.time);
            let key = if age < DAILY_UNTIL_SECS {
                (0, version.time.div_euclid(24 * 3600))
            } else {
                (1, version.time.div_euclid(WEEK_SECS))
            };
            let entry = buckets.entry(key).or_insert(i);
            if (version.time, version.seq, i)
                > (versions[*entry].time, versions[*entry].seq, *entry)
            {
                *entry = i;
            }
        }
    }
    for i in buckets.into_values() {
        keep[i] = true;
    }
    let mut total_count = 0usize;
    let mut total_bytes = 0u128;
    let mut removable = Vec::new();
    for (i, version) in versions.iter().enumerate() {
        if keep[i] {
            total_count += 1;
            total_bytes += u128::from(version.bytes);
            if version.auto && version.name.is_none() {
                removable.push(i);
            }
        }
    }
    removable.sort_unstable_by_key(|&i| (versions[i].time, versions[i].seq, i));
    for i in removable {
        if total_count <= MAX_VERSIONS && total_bytes <= u128::from(MAX_VERSION_BYTES) {
            break;
        }
        keep[i] = false;
        total_count -= 1;
        total_bytes -= u128::from(versions[i].bytes);
    }
    keep
}

fn count(design: &MachineDesign, command: MachineCommand) -> usize {
    design
        .records
        .iter()
        .filter(|r| r.command == command)
        .count()
}

fn body_changes(a: &ObjectBody, b: &ObjectBody) -> (bool, bool) {
    match (a, b) {
        (
            ObjectBody::Shape {
                shape: sa,
                stitch: ta,
                contours: ca,
                knockouts: ka,
            },
            ObjectBody::Shape {
                shape: sb,
                stitch: tb,
                contours: cb,
                knockouts: kb,
            },
        ) => (ta != tb, sa != sb || ca != cb || ka != kb),
        (
            ObjectBody::StitchBlock {
                points: pa,
                color_change_at: ca,
            },
            ObjectBody::StitchBlock {
                points: pb,
                color_change_at: cb,
            },
        ) => (false, pa != pb || ca != cb),
        (ObjectBody::Text(a), ObjectBody::Text(b)) => (
            a.stitch != b.stitch,
            a.spec != b.spec || a.placement != b.placement,
        ),
        _ => (true, true),
    }
}
