// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pair kerning (ADR 0019, point 5): the `kern` feature of GPOS, lookup type
//! 2, formats 1 and 2, also behind an extension lookup; otherwise the `kern`
//! table, format 0. A table that does not read gives no kerning.
//!
//! The tables are untrusted: the number of lookups and subtables visited is
//! capped, and the work is charged to the layout ([`Kerning::pair_work`]), so
//! a hostile font cannot make a layout slow.

use skrifa::raw::TableProvider as _;
use skrifa::raw::tables::gpos::{Gpos, PairPos, PositionSubtables};
use skrifa::raw::tables::kern::{Subtable, Subtable0, SubtableKind};
use skrifa::{FontRef, GlyphId, Tag};

/// Most lookups or subtables read; real fonts have far fewer.
const MAX_SUBTABLES: usize = 4096;

/// Work of a subtable read for a pair: a few binary searches.
const SUBTABLE_WORK: u64 = 32;

/// Scripts whose `kern` feature is used, in order of preference.
const SCRIPTS: [[u8; 4]; 2] = [*b"latn", *b"DFLT"];

/// The kerning of a font.
pub(crate) enum Kerning<'a> {
    /// No kerning, or none that reads.
    None,
    /// GPOS pair subtables, grouped by lookup, in lookup order.
    Gpos(Vec<Vec<PairPos<'a>>>),
    /// `kern` format 0 subtables, with their override flag.
    Table(Vec<(Subtable0<'a>, bool)>),
}

impl<'a> Kerning<'a> {
    pub(crate) fn new(font: &FontRef<'a>) -> Self {
        // A GPOS without a `kern` feature leaves the `kern` table in charge,
        // as in the common shapers.
        if let Some(lookups) = font.gpos().ok().and_then(|t| gpos_lookups(&t)) {
            return Self::Gpos(lookups);
        }
        let tables = kern_subtables(font);
        if tables.is_empty() {
            Self::None
        } else {
            Self::Table(tables)
        }
    }

    /// Subtables read for a pair, at most.
    fn subtables(&self) -> u64 {
        match self {
            Self::None => 0,
            Self::Gpos(lookups) => lookups.iter().map(|l| l.len() as u64).sum(),
            Self::Table(tables) => tables.len() as u64,
        }
    }

    /// Work of [`Self::new`].
    pub(crate) fn setup_work(&self) -> u64 {
        self.subtables() * SUBTABLE_WORK
    }

    /// Work of [`Self::pair`], at most.
    pub(crate) fn pair_work(&self) -> u64 {
        self.subtables() * SUBTABLE_WORK
    }

    /// Change of the advance of `left` before `right`, font units.
    pub(crate) fn pair(&self, left: GlyphId, right: GlyphId) -> f64 {
        match self {
            Self::None => 0.0,
            Self::Gpos(lookups) => lookups
                .iter()
                // Only the first subtable that knows the pair applies.
                .filter_map(|subtables| subtables.iter().find_map(|t| gpos_pair(t, left, right)))
                .map(f64::from)
                .sum(),
            Self::Table(tables) => {
                let mut sum = 0.0;
                for (table, replace) in tables {
                    if let Some(value) = table.kerning(left, right) {
                        let value = f64::from(value);
                        sum = if *replace { value } else { sum + value };
                    }
                }
                sum
            }
        }
    }
}

/// The pair lookups of the `kern` feature; `None` when there are none.
fn gpos_lookups<'a>(gpos: &Gpos<'a>) -> Option<Vec<Vec<PairPos<'a>>>> {
    let indices = SCRIPTS.iter().find_map(|tag| script_lookups(gpos, *tag))?;
    let list = gpos.lookup_list().ok()?.lookups();
    let mut budget = MAX_SUBTABLES;
    let mut out = Vec::new();
    for index in indices {
        let Some(PositionSubtables::Pair(subtables)) = list
            .get(usize::from(index))
            .ok()
            .and_then(|lookup| lookup.subtables().ok())
        else {
            continue;
        };
        budget = budget.checked_sub(subtables.len())?;
        let pairs: Vec<PairPos<'a>> = subtables.iter().filter_map(Result::ok).collect();
        if !pairs.is_empty() {
            out.push(pairs);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Lookup indices of the `kern` feature of a script (default language),
/// ascending and without repetitions; `None` when there are none.
fn script_lookups(gpos: &Gpos<'_>, script: [u8; 4]) -> Option<Vec<u16>> {
    let kern = Tag::new(b"kern");
    let script = Tag::new(&script);
    let scripts = gpos.script_list().ok()?;
    let record = scripts
        .script_records()
        .iter()
        .find(|r| r.script_tag() == script)?;
    let language = record
        .script(scripts.offset_data())
        .ok()?
        .default_lang_sys()?
        .ok()?;
    let features = gpos.feature_list().ok()?;
    let records = features.feature_records();
    let mut out: Vec<u16> = Vec::new();
    for index in language.feature_indices() {
        let Some(record) = records.get(usize::from(index.get())) else {
            continue;
        };
        if record.feature_tag() != kern {
            continue;
        }
        let Ok(feature) = record.feature(features.offset_data()) else {
            continue;
        };
        out.extend(feature.lookup_list_indices().iter().map(|i| i.get()));
        if out.len() > MAX_SUBTABLES {
            return None;
        }
    }
    out.sort_unstable();
    out.dedup();
    (!out.is_empty()).then_some(out)
}

/// The value of a pair in one subtable; `None` when the subtable does not
/// know the pair and the next one is tried.
fn gpos_pair(table: &PairPos<'_>, left: GlyphId, right: GlyphId) -> Option<i16> {
    let value = match table {
        PairPos::Format1(t) => {
            let index = t.coverage().ok()?.get(left)?;
            let set = t.pair_sets().get(usize::try_from(index).ok()?).ok()?;
            let right = right.try_into().ok()?;
            *set.find_pair_value_record(right)?.value_record1()
        }
        PairPos::Format2(t) => {
            t.coverage().ok()?.get(left)?;
            let class1 = u16::try_from(t.class_def1().ok()?.get(left)).ok()?;
            let class2 = u16::try_from(t.class_def2().ok()?.get(right)).ok()?;
            t.class_value_records().get(class1, class2)?[0]
        }
        _ => return None,
    };
    Some(value.x_advance().unwrap_or(0))
}

/// The horizontal format 0 subtables of the `kern` table.
fn kern_subtables<'a>(font: &FontRef<'a>) -> Vec<(Subtable0<'a>, bool)> {
    let Ok(kern) = font.kern() else {
        return Vec::new();
    };
    kern.subtables()
        .take(MAX_SUBTABLES)
        .filter_map(Result::ok)
        .filter(|t| t.is_horizontal() && !t.is_cross_stream() && !t.is_variable())
        .filter_map(|t| {
            // OpenType coverage bits: 1 = minimum values, 3 = override.
            let coverage = match &t {
                Subtable::Ot(t) => t.coverage(),
                Subtable::Aat(_) => 0,
            };
            if coverage & 0b10 != 0 {
                return None;
            }
            match t.kind() {
                Ok(SubtableKind::Format0(table)) => Some((table, coverage & 0b1000 != 0)),
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BuiltinFont;
    use skrifa::MetadataProvider as _;

    /// The font with only the tables `keep` accepts, plus `extra`.
    fn rebuild(
        bytes: &[u8],
        keep: impl Fn(&[u8]) -> bool,
        extra: Option<(&[u8; 4], Vec<u8>)>,
    ) -> Vec<u8> {
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let count = usize::from(u16::from_be_bytes(bytes[4..6].try_into().unwrap()));
        let mut tables: Vec<(Vec<u8>, Vec<u8>)> = (0..count)
            .map(|i| 12 + 16 * i)
            .filter(|at| keep(&bytes[*at..at + 4]))
            .map(|at| {
                let start = word(at + 8);
                let data = bytes[start..start + word(at + 12)].to_vec();
                (bytes[at..at + 4].to_vec(), data)
            })
            .collect();
        tables.extend(extra.map(|(tag, data)| (tag.to_vec(), data)));
        tables.sort();
        let mut head = bytes[..4].to_vec();
        head.extend((tables.len() as u16).to_be_bytes());
        head.extend([0; 6]);
        let mut body = Vec::new();
        let base = 12 + 16 * tables.len();
        for (tag, data) in tables {
            head.extend(&tag);
            head.extend([0; 4]);
            head.extend(((base + body.len()) as u32).to_be_bytes());
            head.extend((data.len() as u32).to_be_bytes());
            body.extend(&data);
            body.resize(body.len().next_multiple_of(4), 0);
        }
        head.extend(body);
        head
    }

    /// An OpenType `kern` table with one pair per format 0 subtable.
    fn kern_table(left: GlyphId, right: GlyphId, subtables: &[(u16, i16)]) -> Vec<u8> {
        let mut words = vec![0, subtables.len() as u16];
        for (coverage, value) in subtables {
            words.extend([0, 20, *coverage, 1, 6, 0, 0]);
            words.extend([left.to_u32() as u16, right.to_u32() as u16, *value as u16]);
        }
        words.into_iter().flat_map(u16::to_be_bytes).collect()
    }

    fn pair(bytes: &[u8], left: char, right: char) -> f64 {
        let font = FontRef::new(bytes).unwrap();
        let glyph = |c| font.charmap().map(c).unwrap();
        Kerning::new(&font).pair(glyph(left), glyph(right))
    }

    #[test]
    fn gpos_kerns_a_v_and_leaves_h_h() {
        for font in [BuiltinFont::PlayfairDisplay, BuiltinFont::BebasNeue] {
            assert!(pair(font.bytes(), 'A', 'V') < 0.0, "{font:?}");
            assert_eq!(pair(font.bytes(), 'H', 'H'), 0.0, "{font:?}");
        }
    }

    #[test]
    fn the_kern_table_is_used_without_gpos() {
        let bytes = BuiltinFont::PlayfairDisplay.bytes();
        let font = FontRef::new(bytes).unwrap();
        let glyph = |c| font.charmap().map(c).unwrap();
        let no_gpos = |t: &[u8]| t != b"GPOS" && t != b"kern";
        let with = |subtables: &[(u16, i16)]| {
            let table = kern_table(glyph('A'), glyph('V'), subtables);
            rebuild(bytes, no_gpos, Some((b"kern", table)))
        };
        assert_eq!(pair(&with(&[(1, -50)]), 'A', 'V'), -50.0);
        assert_eq!(pair(&with(&[(1, -50)]), 'V', 'A'), 0.0);
        // Two subtables add up; an override replaces; vertical, minimum and
        // cross-stream values are left out.
        assert_eq!(pair(&with(&[(1, -50), (1, -7)]), 'A', 'V'), -57.0);
        assert_eq!(pair(&with(&[(1, -50), (9, -7)]), 'A', 'V'), -7.0);
        assert_eq!(pair(&with(&[(0, -50), (3, -7), (5, -9)]), 'A', 'V'), 0.0);
        // Neither table: no kerning, no error.
        assert_eq!(pair(&rebuild(bytes, no_gpos, None), 'A', 'V'), 0.0);
        // A GPOS that does not read leaves the `kern` table in charge.
        let mut broken = with(&[(1, -50)]);
        broken = rebuild(&broken, |_| true, Some((b"GPOS", vec![0xff; 3])));
        assert_eq!(pair(&broken, 'A', 'V'), -50.0);
    }
}
