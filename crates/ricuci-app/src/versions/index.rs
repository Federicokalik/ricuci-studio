// SPDX-License-Identifier: AGPL-3.0-or-later

//! Saved form of the version index (ADR 0028, point 8).
//!
//! `index.json` holds the format version and one metadata entry per version:
//! number, UTC time, optional name, automatic flag, summary, snapshot size and
//! SHA-256 of the `.ric` bytes in lowercase hexadecimal. Reading is untrusted
//! input: entries out of the limits are not read and are kept as they are, so
//! that a newer version or a repair writes them back.

use ricuci_doc::versions::{self, Summary, VersionMeta};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::VersionInfo;

/// Current version of `index.json`.
pub(super) const FORMAT: u32 = 1;
/// Largest `index.json` read, bytes.
pub(super) const MAX_INDEX_BYTES: usize = 1024 * 1024;
/// Largest snapshot file accepted, bytes. Deflate of a `.ric` file at most
/// [`versions::MAX_RESTORED_BYTES`] can grow a little.
pub(super) const MAX_SNAPSHOT_BYTES: usize = versions::MAX_RESTORED_BYTES + 256 * 1024;
/// Largest sequence number: every JSON reader keeps it exact.
pub(super) const MAX_SEQ: u64 = 1 << 53;
/// Largest time accepted, UTC seconds: 9999-12-31T23:59:59Z.
const MAX_TIME: i64 = 253_402_300_799;
/// Most entries kept unread in one index.
const MAX_KEPT: usize = 1000;
/// Largest object count in a summary.
const MAX_OBJECTS: usize = 10_000_000;
/// Largest stitch count in a summary.
const MAX_STITCHES: usize = 100_000_000;
/// Largest colour count in a summary.
const MAX_COLORS: usize = 1_000_000;

/// The valid entries and the raw ones of an index.
pub(super) struct Decoded {
    /// Metadata read and within the limits.
    pub(super) entries: Vec<VersionInfo>,
    /// Entries that could not be read, written back as they are.
    pub(super) kept: Vec<Value>,
}

#[derive(Deserialize)]
struct LooseIndex {
    #[serde(default)]
    format: Value,
    versions: Vec<Value>,
}

#[derive(Deserialize)]
struct SavedVersionIn {
    seq: u64,
    time: i64,
    #[serde(default)]
    name: Option<String>,
    auto: bool,
    summary: SavedSummaryIn,
    bytes: u64,
    digest: String,
}

#[derive(Deserialize)]
struct SavedSummaryIn {
    objects: usize,
    stitches: usize,
    colors: usize,
}

#[derive(Serialize)]
struct SavedIndex<'a> {
    format: u32,
    versions: Vec<Entry<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Entry<'a> {
    Read(SavedVersion<'a>),
    Kept(&'a Value),
}

#[derive(Serialize)]
struct SavedVersion<'a> {
    seq: u64,
    time: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    auto: bool,
    summary: SavedSummary,
    bytes: u64,
    digest: String,
}

#[derive(Serialize)]
struct SavedSummary {
    objects: usize,
    stitches: usize,
    colors: usize,
}

/// `digest` in lowercase hexadecimal, 64 digits.
pub(super) fn digest_hex(digest: &[u8; 32]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The SHA-256 of 64 lowercase hexadecimal digits.
fn parse_digest(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        out[i] = u8::try_from(high * 16 + low).ok()?;
    }
    Some(out)
}

impl SavedVersionIn {
    /// Validates the entry; `None` when any field is out of its limits.
    fn into_info(self) -> Option<VersionInfo> {
        if !(1..=MAX_SEQ).contains(&self.seq) {
            return None;
        }
        if !(0..=MAX_TIME).contains(&self.time) {
            return None;
        }
        if self
            .name
            .as_deref()
            .is_some_and(|name| !super::name_ok(name))
        {
            return None;
        }
        if self.bytes == 0 || self.bytes > MAX_SNAPSHOT_BYTES as u64 {
            return None;
        }
        let summary = self.summary;
        if summary.objects > MAX_OBJECTS
            || summary.stitches > MAX_STITCHES
            || summary.colors > MAX_COLORS
        {
            return None;
        }
        let digest = parse_digest(&self.digest)?;
        Some(VersionInfo {
            meta: VersionMeta {
                seq: self.seq,
                time: self.time,
                name: self.name,
                auto: self.auto,
                summary: Summary {
                    objects: summary.objects,
                    stitches: summary.stitches,
                    colors: summary.colors,
                },
                bytes: self.bytes,
            },
            digest,
        })
    }
}

/// Reads the saved index; `None` when the text is not an index at all.
pub(super) fn decode(text: &str) -> Option<Decoded> {
    if text.len() > MAX_INDEX_BYTES {
        return None;
    }
    let store: LooseIndex = serde_json::from_str(text).ok()?;
    if store.format.as_u64() != Some(u64::from(FORMAT)) {
        return None;
    }
    let mut entries: Vec<VersionInfo> = Vec::new();
    let mut kept = Vec::new();
    for value in store.versions {
        let info = serde_json::from_value::<SavedVersionIn>(value.clone())
            .ok()
            .and_then(SavedVersionIn::into_info)
            .filter(|info| {
                entries.len() < versions::MAX_VERSIONS
                    && !entries.iter().any(|e| e.meta.seq == info.meta.seq)
            });
        match info {
            Some(info) => entries.push(info),
            None if kept.len() < MAX_KEPT => kept.push(value),
            None => {}
        }
    }
    Some(Decoded { entries, kept })
}

/// The sequence number of an unread entry, when it has a usable one.
pub(super) fn kept_seq(value: &Value) -> Option<u64> {
    value
        .get("seq")?
        .as_u64()
        .filter(|seq| (1..=MAX_SEQ).contains(seq))
}

/// The text of the index with `entries` and the unread `kept` values after
/// them; `None` only if serialisation fails.
pub(super) fn encode(entries: &[VersionInfo], kept: &[Value]) -> Option<String> {
    let versions = entries
        .iter()
        .map(|info| {
            Entry::Read(SavedVersion {
                seq: info.meta.seq,
                time: info.meta.time,
                name: info.meta.name.as_deref(),
                auto: info.meta.auto,
                summary: SavedSummary {
                    objects: info.meta.summary.objects,
                    stitches: info.meta.summary.stitches,
                    colors: info.meta.summary.colors,
                },
                bytes: info.meta.bytes,
                digest: digest_hex(&info.digest),
            })
        })
        .chain(kept.iter().map(Entry::Kept))
        .collect();
    serde_json::to_string(&SavedIndex {
        format: FORMAT,
        versions,
    })
    .ok()
}

/// `true` when `text` is a valid index with `FORMAT`; used in tests.
#[cfg(test)]
pub(super) fn valid(text: &str) -> bool {
    decode(text).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(seq: u64) -> VersionInfo {
        VersionInfo {
            meta: VersionMeta {
                seq,
                time: 1_000,
                name: Some("Prima".into()),
                auto: false,
                summary: Summary {
                    objects: 2,
                    stitches: 10,
                    colors: 1,
                },
                bytes: 100,
            },
            digest: [0xAB; 32],
        }
    }

    #[test]
    fn an_index_round_trips() {
        let entries = vec![info(1), info(2)];
        let text = encode(&entries, &[]).unwrap();
        assert!(valid(&text));
        let decoded = decode(&text).unwrap();
        assert_eq!(decoded.entries, entries);
        assert!(decoded.kept.is_empty());
        assert!(text.contains(&digest_hex(&[0xAB; 32])));
        assert!(text.contains("\"format\":1"));
    }

    #[test]
    fn unread_entries_stay_after_the_others() {
        let raw = r#"{"format":1,"versions":[
            {"seq":1,"time":1000,"name":"Prima","auto":false,
             "summary":{"objects":2,"stitches":10,"colors":1},
             "bytes":100,"digest":"abababababababababababababababababababababababababababababababab"},
            {"seq":"x","time":-1,"future":true},
            {"seq":2,"time":1000,"auto":true,"summary":{"objects":0,"stitches":0,"colors":0},
             "bytes":1,"digest":"not-a-digest"}
        ]}"#;
        let decoded = decode(raw).unwrap();
        assert_eq!(decoded.entries.len(), 1);
        assert_eq!(decoded.kept.len(), 2);
        assert_eq!(decoded.kept[0]["future"], true);
        let text = encode(&decoded.entries, &decoded.kept).unwrap();
        assert!(text.contains("\"future\":true"));
        assert!(text.contains("\"digest\":\"not-a-digest\""));
    }

    #[test]
    fn a_foreign_format_is_not_an_index() {
        assert!(decode(r#"{"format":2,"versions":[]}"#).is_none());
        assert!(decode(r#"{"versions":[]}"#).is_none());
        assert!(decode("not json").is_none());
    }

    #[test]
    fn out_of_limit_entries_are_not_read() {
        let raw = r#"{"format":1,"versions":[
            {"seq":0,"time":1000,"auto":true,"summary":{"objects":0,"stitches":0,"colors":0},
             "bytes":1,"digest":"abababababababababababababababababababababababababababababababab"},
            {"seq":1,"time":-5,"auto":true,"summary":{"objects":0,"stitches":0,"colors":0},
             "bytes":1,"digest":"abababababababababababababababababababababababababababababababab"},
            {"seq":2,"time":1000,"name":"nome\u0007","auto":true,
             "summary":{"objects":0,"stitches":0,"colors":0},
             "bytes":1,"digest":"abababababababababababababababababababababababababababababababab"},
            {"seq":3,"time":1000,"auto":true,"summary":{"objects":0,"stitches":0,"colors":0},
             "bytes":999999999999,"digest":"abababababababababababababababababababababababababababababababab"}
        ]}"#;
        let decoded = decode(raw).unwrap();
        assert!(decoded.entries.is_empty());
        assert_eq!(decoded.kept.len(), 4);
    }
}
