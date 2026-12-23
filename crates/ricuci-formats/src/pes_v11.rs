// SPDX-License-Identifier: AGPL-3.0-or-later

//! PES v11 (`#PES0110`) header: design texts and thread palette, and the
//! match between palette threads and PEC colour blocks.
//! Source: `spec/formats/pes-v11-objects.md` §1–2 and
//! `spec/formats/pes-objects-primitives.md` §1 (clean room, ADR 0002); the
//! converter v0.4.0 has no v11 branch (ADR 0005).
//!
//! The PES reader calls it for `#PES0110` files:
//! 1. `header(data)`; on error the reader behaves like the converter;
//! 2. `info` goes into `MachineDesign::info`;
//! 3. `assign(&header, pec_colour_bytes)`: when `Some`, those threads replace
//!    the PEC chart threads, before the duplicate-colour rule.
//!
//! Choices where the spec is silent:
//! - the five design texts are short strings without a declared encoding:
//!   UTF-8 when valid, otherwise one character per byte (Latin-1);
//! - a Brother chart thread (kind 10) takes the chart name of its PEC slot as
//!   description, because its name field holds the slot number;
//! - the hoop stays unknown: the spec does not say where v11 stores it.

use crate::binary::ByteReader;
use crate::charts::pec::PEC_THREADS;
use crate::color::{color_distance_red_mean, find_nearest_color_index};
use crate::{DesignInfo, ReadError, Thread};

/// Signature of a PES v11 file.
const SIGNATURE: &[u8; 8] = b"#PES0110";

/// Longest archive string accepted in the palette, in UTF-16 units.
const MAX_STRING_UNITS: usize = 1024;

/// Thread kinds of spec §2.
const KIND_BROTHER_CHART: u32 = 10;
const KIND_APPLIQUE: u32 = 2;

/// One thread of the v11 palette, with its kind (spec §2: 10 Brother chart,
/// 1 and 0 other brands, 2 appliqué pseudo-thread).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaletteThread {
    /// The thread as the design shows it.
    pub thread: Thread,
    /// Kind field of the record.
    pub kind: u32,
    /// PEC colour slot of the thread (spec §2).
    pub slot: usize,
}

/// What the v11 header holds before the objects.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct V11Header {
    /// Name, category, author, keywords and comments.
    pub info: DesignInfo,
    /// Thread palette; empty when the file has none or when pattern tables
    /// come first (not specified yet).
    pub palette: Vec<PaletteThread>,
}

fn truncated() -> ReadError {
    ReadError::Truncated
}

/// Short string (spec §1): `u8` length, then the bytes.
fn short_string(r: &mut ByteReader<'_>) -> Result<Option<String>, ReadError> {
    let len = usize::from(r.u8().ok_or_else(truncated)?);
    if r.remaining() < len {
        return Err(truncated());
    }
    let bytes = r.slice(len);
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    Ok(if text.is_empty() { None } else { Some(text) })
}

/// Archive string (primitives §1): `u8 0xFF`, `u16 0xFFFE`, a length with
/// escapes (`0xFF` → `u16`, `0xFFFF` → `u32`), then UTF-16LE code units.
fn archive_string(r: &mut ByteReader<'_>) -> Result<Option<String>, ReadError> {
    let corrupt = || ReadError::Corrupt {
        what: "PES v11 string",
    };
    if r.u8().ok_or_else(truncated)? != 0xff {
        return Err(corrupt());
    }
    if r.u16le().ok_or_else(truncated)? != 0xfffe {
        return Err(corrupt());
    }
    let mut len = usize::from(r.u8().ok_or_else(truncated)?);
    if len == 0xff {
        len = usize::from(r.u16le().ok_or_else(truncated)?);
        if len == 0xffff {
            len = usize::try_from(r.u32le().ok_or_else(truncated)?).map_err(|_| corrupt())?;
        }
    }
    // Thread texts are short; a longer string is not a thread record.
    if len > MAX_STRING_UNITS {
        return Err(corrupt());
    }
    let bytes = len.checked_mul(2).ok_or(ReadError::TooLarge)?;
    if r.remaining() < bytes {
        return Err(truncated());
    }
    let units: Vec<u16> = r
        .slice(bytes)
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16_lossy(&units);
    Ok(if text.is_empty() { None } else { Some(text) })
}

/// PEC slot of a palette thread (spec §2): kind 10 → the number in the name
/// field; kind 2 → code − 38; otherwise the nearest PEC colour.
fn slot_of(kind: u32, catalog: Option<&str>, name: Option<&str>, rgb: u32) -> usize {
    let number = |s: Option<&str>| s.and_then(|s| s.trim().parse::<usize>().ok());
    let by_kind = match kind {
        KIND_BROTHER_CHART => number(name),
        KIND_APPLIQUE => number(catalog).and_then(|code| code.checked_sub(38)),
        _ => None,
    };
    by_kind
        .or_else(|| find_nearest_color_index(rgb, &PEC_THREADS))
        .unwrap_or(0)
}

/// Reads the header of a `#PES0110` file.
pub(crate) fn header(data: &[u8]) -> Result<V11Header, ReadError> {
    if !data.starts_with(SIGNATURE) {
        return Err(ReadError::BadSignature);
    }
    let mut r = ByteReader::new(data);
    // Signature, PEC offset (u32), u16 and two ASCII bytes (spec §1).
    r.seek(16);
    let info = DesignInfo {
        name: short_string(&mut r)?,
        category: short_string(&mut r)?,
        author: short_string(&mut r)?,
        keywords: short_string(&mut r)?,
        comments: short_string(&mut r)?,
    };
    r.skip(14); // 7 × u16, design page size among them
    short_string(&mut r)?; // hoop name
    r.skip(46);
    short_string(&mut r)?; // template image path
    r.skip(34); // image placement
    let fills = r.u16le().ok_or_else(truncated)?;
    let motifs = r.u16le().ok_or_else(truncated)?;
    let feathers = r.u16le().ok_or_else(truncated)?;
    let count = r.u16le().ok_or_else(truncated)?;
    let mut palette = Vec::new();
    // With pattern tables the threads come later, at an offset the spec does
    // not give yet: no palette.
    if fills == 0 && motifs == 0 && feathers == 0 {
        for _ in 0..count {
            let catalog = archive_string(&mut r)?;
            let red = r.u8().ok_or_else(truncated)?;
            let green = r.u8().ok_or_else(truncated)?;
            let blue = r.u8().ok_or_else(truncated)?;
            r.u8().ok_or_else(truncated)?;
            let kind = r.u32le().ok_or_else(truncated)?;
            let name = archive_string(&mut r)?;
            let brand = archive_string(&mut r)?;
            let chart = archive_string(&mut r)?;
            let rgb = u32::from_be_bytes([0, red, green, blue]);
            let slot = slot_of(kind, catalog.as_deref(), name.as_deref(), rgb);
            let description = if kind == KIND_BROTHER_CHART {
                PEC_THREADS
                    .get(slot)
                    .copied()
                    .flatten()
                    .map(|t| t.description.to_owned())
                    .or(name)
            } else {
                name
            };
            palette.push(PaletteThread {
                thread: Thread {
                    rgb,
                    catalog,
                    description,
                    brand,
                    chart,
                },
                kind,
                slot,
            });
        }
    }
    Ok(V11Header { info, palette })
}

/// One thread per PEC colour byte of `pec_slots`, by the rule of spec §2;
/// `None` when the palette is empty.
///
/// For each block: a slot seen before reuses its thread; otherwise the first
/// unused palette thread on that slot; otherwise the palette thread closest
/// in colour to the PEC slot.
pub(crate) fn assign(header: &V11Header, pec_slots: &[u8]) -> Option<Vec<Thread>> {
    if header.palette.is_empty() {
        return None;
    }
    let mut used = vec![false; header.palette.len()];
    let mut by_slot: Vec<(u8, usize)> = Vec::new();
    let mut out = Vec::with_capacity(pec_slots.len());
    for &slot in pec_slots {
        let pick = if let Some(&(_, i)) = by_slot.iter().find(|(s, _)| *s == slot) {
            i
        } else {
            let claimed = header
                .palette
                .iter()
                .enumerate()
                .position(|(i, p)| p.slot == usize::from(slot) && !used[i]);
            let i = claimed.unwrap_or_else(|| closest(header, slot));
            used[i] = true;
            by_slot.push((slot, i));
            i
        };
        out.push(header.palette[pick].thread.clone());
    }
    Some(out)
}

/// Index of the palette thread closest in colour to PEC slot `slot`; the
/// first one among equals, and the first thread for an empty slot.
fn closest(header: &V11Header, slot: u8) -> usize {
    let Some(target) = PEC_THREADS.get(usize::from(slot)).copied().flatten() else {
        return 0;
    };
    let rgb = |c: u32| ((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let (tr, tg, tb) = rgb(target.rgb);
    let mut best = 0;
    let mut best_distance = i32::MAX;
    for (i, p) in header.palette.iter().enumerate() {
        let (r, g, b) = rgb(p.thread.rgb);
        let d = color_distance_red_mean(tr, tg, tb, r, g, b);
        if d < best_distance {
            best = i;
            best_distance = d;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pe11")
    }

    /// The private samples are not in the public repository (ADR 0031): the
    /// tests that read them skip, with a note.
    fn samples_here() -> bool {
        let here = samples_dir().is_dir();
        if !here {
            eprintln!("samples/pe11 is missing (private, ADR 0031): this check is skipped");
        }
        here
    }

    fn sample(name: &str) -> Vec<u8> {
        std::fs::read(samples_dir().join(name)).unwrap()
    }

    fn catalogs(threads: &[Thread]) -> Vec<&str> {
        threads
            .iter()
            .filter_map(|t| t.catalog.as_deref())
            .collect()
    }

    #[test]
    fn reads_the_design_texts() {
        if !samples_here() {
            return;
        }
        let h = header(&sample("01-meta.pes")).unwrap();
        assert_eq!(h.info.name.as_deref(), Some("TEST"));
        assert_eq!(h.info.category.as_deref(), Some("CAT"));
        assert_eq!(h.info.author.as_deref(), Some("AUT"));
        assert_eq!(h.info.keywords.as_deref(), Some("KEY"));
        assert_eq!(h.info.comments.as_deref(), Some("COM"));
        assert!(h.palette.is_empty());
        assert_eq!(assign(&h, &[]), None);
    }

    #[test]
    fn palette_threads_get_their_pec_slots() {
        if !samples_here() {
            return;
        }
        let h = header(&sample("10-rect-fill.pes")).unwrap();
        let slots: Vec<usize> = h.palette.iter().map(|p| p.slot).collect();
        assert_eq!(slots, vec![13, 5, 14]);
        let first = &h.palette[0].thread;
        assert_eq!(first.rgb, 0xfff00c);
        assert_eq!(first.catalog.as_deref(), Some("0608"));
        assert_eq!(first.description.as_deref(), Some("Sunshine"));
        assert_eq!(first.brand.as_deref(), Some("ISACORD"));
        assert_eq!(first.chart, None);
        let threads = assign(&h, &[13]).unwrap();
        assert_eq!(catalogs(&threads), vec!["0608"]);
    }

    #[test]
    fn unclaimed_slots_take_the_closest_colour() {
        if !samples_here() {
            return;
        }
        // Line objects sew on PEC slot 56 (Moss Green); no thread claims it.
        let h = header(&sample("19-rect-line-run.pes")).unwrap();
        let threads = assign(&h, &[56]).unwrap();
        assert_eq!(catalogs(&threads), vec!["5415"]);
    }

    #[test]
    fn brother_chart_and_applique_threads() {
        if !samples_here() {
            return;
        }
        let text = header(&sample("34-text-on-path.pes")).unwrap();
        let threads = assign(&text, &[20, 13, 56]).unwrap();
        assert_eq!(catalogs(&threads), vec!["900", "0608", "5415"]);
        assert_eq!(threads[0].description.as_deref(), Some("Black"));
        assert_eq!(threads[0].brand.as_deref(), Some("EMBROIDERY"));

        let applique = header(&sample("46-applique.pes")).unwrap();
        let threads = assign(&applique, &[13, 62, 63, 64]).unwrap();
        assert_eq!(catalogs(&threads), vec!["0608", "100", "101", "102"]);
        assert_eq!(threads[1].description, None);
        // A repeated slot reuses its thread.
        let threads = assign(&applique, &[13, 62, 13]).unwrap();
        assert_eq!(catalogs(&threads), vec!["0608", "100", "0608"]);
    }

    #[test]
    fn pattern_tables_hide_the_palette() {
        if !samples_here() {
            return;
        }
        for name in ["43-prog-fill.pes", "44-motif-fill.pes"] {
            let h = header(&sample(name)).unwrap();
            assert!(h.palette.is_empty(), "{name}");
        }
    }

    #[test]
    fn other_files_and_truncations_are_errors_not_panics() {
        if !samples_here() {
            return;
        }
        assert_eq!(header(b"#PES0100xxxx"), Err(ReadError::BadSignature));
        let data = sample("46-applique.pes");
        for len in 0..data.len().min(2048) {
            let _ = header(&data[..len]);
        }
    }
}
