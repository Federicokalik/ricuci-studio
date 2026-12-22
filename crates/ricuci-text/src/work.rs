// SPDX-License-Identifier: AGPL-3.0-or-later

//! Work of a glyph before it is drawn (ADR 0018, ADR 0019, point 2).
//!
//! `skrifa` stops a charstring after 1 000 000 operations and a composite
//! glyph after 2048 components, and drops the segments of zero length before
//! the pen: a glyph can cost milliseconds and give the pen nothing. The work
//! is counted here first, with the same rules on every platform, and a glyph
//! over [`MAX_GLYPH_WORK`] is refused before it is drawn.
//!
//! A unit is about a step of the charstring interpreter, a few nanoseconds.

use std::cell::Cell;

use skrifa::outline::OutlineGlyphFormat;
use skrifa::raw::model::Error;
use skrifa::raw::ps::cff::index::Index;
use skrifa::raw::ps::cff::{CffFontRef, dict};
use skrifa::raw::ps::charstring::{self, CharstringContext, CharstringKind, NullSink};
use skrifa::raw::tables::glyf::{Glyf, Glyph};
use skrifa::raw::tables::loca::Loca;
use skrifa::raw::{TableProvider as _, types::Fixed};
use skrifa::{FontRef, GlyphId};

use crate::TextError;

/// Most work of one glyph. A glyph of [`crate::MAX_GLYPH_POINTS`] points
/// takes less than half of it.
pub(crate) const MAX_GLYPH_WORK: u64 = 500_000;

/// Largest top or private DICT of a CFF font, bytes: they are read again for
/// every layout or glyph. Real ones have a few hundred; 16 KiB ones cost a
/// quarter of a millisecond per glyph (security review of the P7).
const MAX_DICT_BYTES: usize = 1024;

/// Work of any glyph, for the tables read to find it.
const GLYPH: u64 = 200;

/// Work of a point and of a component of a TrueType glyph.
const POINT: u64 = 4;
const COMPONENT: u64 = 64;

/// Work of a byte of a charstring: read here, then by `skrifa`.
const BYTE: u64 = 2;

/// Work of the operators that take more than a step: `roll` moves a stack of
/// up to 513 numbers, `sqrt` iterates.
const ROLL: u64 = 2 * 513;
const SQRT: u64 = 128;

/// Counts the work of the glyphs of a font.
pub(crate) enum Meter<'a> {
    /// `glyf` outlines.
    Glyf(Option<(Glyf<'a>, Loca<'a>)>),
    /// `CFF ` or `CFF2` outlines; `None` when they do not read.
    Cff(Option<CffMeter<'a>>),
}

pub(crate) struct CffMeter<'a> {
    font: CffFontRef<'a>,
    is_cff2: bool,
    /// Work of one `blend`: every region reads every axis.
    blend: u64,
    /// Work of the DICTs read again for every glyph: the top DICT and the
    /// largest private DICT, [`BYTE`] for each byte.
    dicts: u64,
}

impl<'a> Meter<'a> {
    pub(crate) fn new(font: &FontRef<'a>, format: OutlineGlyphFormat) -> Self {
        match format {
            OutlineGlyphFormat::Cff | OutlineGlyphFormat::Cff2 => {
                Self::Cff(CffMeter::new(font, format == OutlineGlyphFormat::Cff2))
            }
            _ => Self::Glyf(font.glyf().ok().zip(font.loca(None).ok())),
        }
    }

    /// The parts of the font read again for every layout and glyph are
    /// small. Reads all of them: once per font.
    pub(crate) fn check_font(&self, font: &FontRef<'a>) -> Result<(), TextError> {
        match self {
            Self::Cff(Some(meter)) => check_dicts(font, meter.is_cff2),
            _ => Ok(()),
        }
    }

    /// The work of `glyph`, at most `limit`.
    pub(crate) fn glyph(&self, glyph: GlyphId, limit: u64) -> Result<u64, TextError> {
        let limit = limit.min(MAX_GLYPH_WORK);
        let tally = Tally {
            left: Cell::new(limit),
        };
        let dicts = match self {
            Self::Cff(Some(meter)) => meter.dicts,
            _ => 0,
        };
        tally
            .charge(GLYPH.saturating_add(dicts))
            .map_err(|_| TextError::TooLarge)?;
        // Any other error is for `skrifa` to report: it stops there too.
        let over = match self {
            Self::Glyf(Some((glyf, loca))) => {
                matches!(components(glyf, loca, glyph, 0, &tally), Err(Spent))
            }
            Self::Cff(Some(meter)) => meter.run(glyph, &tally),
            Self::Glyf(None) | Self::Cff(None) => return Err(TextError::Malformed),
        };
        if over {
            return Err(TextError::TooLarge);
        }
        Ok(limit - tally.left.get())
    }
}

/// The work left is not enough.
struct Spent;

/// Work left to a glyph.
struct Tally {
    left: Cell<u64>,
}

impl Tally {
    fn charge(&self, units: u64) -> Result<(), Spent> {
        if let Some(left) = self.left.get().checked_sub(units) {
            self.left.set(left);
            Ok(())
        } else {
            self.left.set(0);
            Err(Spent)
        }
    }
}

/// Charges the points and the components of a TrueType glyph.
fn components(
    glyf: &Glyf<'_>,
    loca: &Loca<'_>,
    glyph: GlyphId,
    depth: usize,
    tally: &Tally,
) -> Result<(), Spent> {
    tally.charge(COMPONENT)?;
    if depth > skrifa::raw::limits::MAX_RECURSION_DEPTH {
        return Ok(());
    }
    match loca.get_glyf(glyph, glyf) {
        Ok(Some(Glyph::Simple(simple))) => tally.charge(POINT * simple.num_points() as u64),
        Ok(Some(Glyph::Composite(composite))) => {
            for component in composite.components() {
                components(glyf, loca, component.glyph, depth + 1, tally)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The bytes of the CFF table and of its top DICT.
fn top_dict<'a>(font: &FontRef<'a>, is_cff2: bool) -> Option<(&'a [u8], &'a [u8])> {
    if is_cff2 {
        let table = font.cff2().ok()?;
        Some((table.offset_data().as_bytes(), table.top_dict_data()))
    } else {
        let table = font.cff().ok()?;
        let dict = table.top_dicts().get(0)?;
        Some((table.offset_data().as_bytes(), dict))
    }
}

/// Bytes of the top DICT and of the largest private DICT (of the font or of
/// a font of its `FDArray`); `None` when they do not read.
fn dict_bytes(font: &FontRef<'_>, is_cff2: bool) -> Option<usize> {
    let (data, top) = top_dict(font, is_cff2)?;
    let private = |dict: &[u8]| {
        dict::entries(dict, None)
            .filter_map(Result::ok)
            .map(|entry| match entry {
                dict::Entry::PrivateDictRange(range) => range.len(),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    };
    let mut largest = private(top);
    for entry in dict::entries(top, None).filter_map(Result::ok) {
        let dict::Entry::FdArrayOffset(offset) = entry else {
            continue;
        };
        let Some(fonts) = data
            .get(offset..)
            .and_then(|data| Index::new(data, is_cff2).ok())
        else {
            continue;
        };
        for k in 0..fonts.count() as usize {
            if let Some(dict) = fonts.get(k) {
                largest = largest.max(private(dict));
            }
        }
    }
    Some(top.len().saturating_add(largest))
}

fn check_dicts(font: &FontRef<'_>, is_cff2: bool) -> Result<(), TextError> {
    let (data, top) = top_dict(font, is_cff2).ok_or(TextError::Malformed)?;
    if top.len() > MAX_DICT_BYTES {
        return Err(TextError::TooLarge);
    }
    let small = |entry: &dict::Entry| match entry {
        dict::Entry::PrivateDictRange(range) => range.len() <= MAX_DICT_BYTES,
        _ => true,
    };
    for entry in dict::entries(top, None).filter_map(Result::ok) {
        if !small(&entry) {
            return Err(TextError::TooLarge);
        }
        let dict::Entry::FdArrayOffset(offset) = entry else {
            continue;
        };
        let Some(fonts) = data
            .get(offset..)
            .and_then(|data| Index::new(data, is_cff2).ok())
        else {
            continue;
        };
        for k in 0..fonts.count() as usize {
            let Some(dict) = fonts.get(k) else {
                continue;
            };
            if dict.len() > MAX_DICT_BYTES
                || !dict::entries(dict, None)
                    .filter_map(Result::ok)
                    .all(|entry| small(&entry))
            {
                return Err(TextError::TooLarge);
            }
        }
    }
    Ok(())
}

impl<'a> CffMeter<'a> {
    fn new(font: &FontRef<'a>, is_cff2: bool) -> Option<Self> {
        let dict_bytes_of = dict_bytes(font, is_cff2);
        let (data, _) = top_dict(font, is_cff2)?;
        let upem = Some(i32::from(font.head().ok()?.units_per_em()));
        let font = if is_cff2 {
            CffFontRef::new_cff2(data, upem)
        } else {
            CffFontRef::new_cff(data, 0, upem)
        }
        .ok()?;
        let blend = font
            .var_store()
            .and_then(|store| store.variation_region_list().ok())
            .map_or(0, |regions| {
                u64::from(regions.region_count()) * u64::from(regions.axis_count())
            });
        let dicts = (BYTE as usize)
            .saturating_mul(dict_bytes_of.unwrap_or(MAX_DICT_BYTES.saturating_mul(2)))
            as u64;
        Some(Self {
            font,
            is_cff2,
            blend,
            dicts,
        })
    }

    /// Runs the charstring of `glyph` without drawing; `true` when it takes
    /// more than `tally` has.
    fn run(&self, glyph: GlyphId, tally: &Tally) -> bool {
        let font = &self.font;
        let index = font.subfont_index(glyph).unwrap_or(0);
        let Ok(subfont) = font.subfont(index, &[]) else {
            return false;
        };
        let subrs = match subfont.subrs_offset() {
            0 => Index::Empty,
            offset => match font
                .data()
                .get(offset as usize..)
                .and_then(|data| Index::new(data, self.is_cff2).ok())
            {
                Some(subrs) => subrs,
                None => return false,
            },
        };
        let context = Counted {
            inner: (font.data(), font.charstrings(), font.global_subrs(), &subrs),
            glyphs: u64::from(font.num_glyphs()),
            blend: self.blend,
            tally,
            over: Cell::new(false),
        };
        let Some(data) = font.charstrings().get(glyph.to_u32() as usize) else {
            return false;
        };
        if context.read(data).is_err() {
            return true;
        }
        let blend = font.var_store().and_then(|store| {
            skrifa::raw::ps::cff::blend::BlendState::new(store.clone(), &[], subfont.vs_index())
                .ok()
        });
        // An error of the charstring itself is for `skrifa` to report.
        let _ = charstring::evaluate(&context, blend, data, &mut NullSink);
        context.over.get()
    }
}

/// The context of a CFF charstring, charging each part before it runs.
struct Counted<'a, 'b> {
    inner: (&'a [u8], &'a Index<'b>, &'a Index<'b>, &'a Index<'b>),
    glyphs: u64,
    blend: u64,
    tally: &'a Tally,
    over: Cell<bool>,
}

impl Counted<'_, '_> {
    fn charge(&self, units: u64) -> Result<(), Error> {
        self.tally.charge(units).map_err(|Spent| {
            self.over.set(true);
            Error::LimitExceeded
        })
    }

    /// Charges the bytes of a charstring. The operators that cost more are
    /// found by their bytes, without decoding: a number that looks like one
    /// is charged too.
    fn read(&self, data: &[u8]) -> Result<(), Error> {
        self.charge(BYTE * data.len() as u64)?;
        let count = |pair: [u8; 2]| data.windows(2).filter(|w| *w == pair).count() as u64;
        self.charge(count([12, 30]) * ROLL + count([12, 26]) * SQRT)?;
        if self.blend > 0 {
            let blends = data.iter().filter(|b| **b == 16).count() as u64;
            self.charge(blends.saturating_add(1).saturating_mul(self.blend))?;
        }
        Ok(())
    }
}

impl CharstringContext for Counted<'_, '_> {
    fn kind(&self) -> CharstringKind {
        self.inner.kind()
    }

    fn seac_components(&self, base: i32, accent: i32) -> Result<[&[u8]; 2], Error> {
        // The search of the two glyphs by name reads the whole charset.
        self.charge(2 * self.glyphs)?;
        let parts = self.inner.seac_components(base, accent)?;
        self.read(parts[0])?;
        self.read(parts[1])?;
        Ok(parts)
    }

    fn global_subr(&self, index: i32) -> Result<&[u8], Error> {
        let data = self.inner.global_subr(index)?;
        self.read(data)?;
        Ok(data)
    }

    fn subr(&self, index: i32) -> Result<&[u8], Error> {
        let data = self.inner.subr(index)?;
        self.read(data)?;
        Ok(data)
    }

    fn weight_vector(&self) -> &[Fixed] {
        self.inner.weight_vector()
    }
}
