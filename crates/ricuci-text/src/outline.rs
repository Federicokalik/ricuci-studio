// SPDX-License-Identifier: AGPL-3.0-or-later

//! Glyph outlines in font units (ADR 0019, point 3): no hinting, unscaled
//! size, default instance, y up.
//!
//! TrueType coordinates arrive as `f32` values that hold integers or halves,
//! CFF ones as 16.16 fixed-point numbers: the conversion to `f64` is exact.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use ricuci_geom::{Path, Seg, Vec2};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlineGlyphFormat, OutlinePen};
use skrifa::raw::TableProvider as _;
use skrifa::{FontRef, GlyphId, MetadataProvider as _, OutlineGlyphCollection, Tag};

use crate::work::Meter;
use crate::{MAX_GLYPH_POINTS, MAX_LAYOUT_WORK, TextError};

/// Outline tables, in order of preference.
const FORMATS: [([u8; 4], OutlineGlyphFormat); 3] = [
    (*b"glyf", OutlineGlyphFormat::Glyf),
    (*b"CFF2", OutlineGlyphFormat::Cff2),
    (*b"CFF ", OutlineGlyphFormat::Cff),
];

/// Capital height without «H» and without `sCapHeight`, in em.
const FALLBACK_CAP_EM: f64 = 0.7;

/// The parts of a font that a layout reads.
pub(crate) struct Face<'a> {
    pub(crate) font: FontRef<'a>,
    outlines: OutlineGlyphCollection<'a>,
    charmap: skrifa::charmap::Charmap<'a>,
    metrics: skrifa::metrics::GlyphMetrics<'a>,
    pub(crate) units_per_em: f64,
    meter: Meter<'a>,
    /// The outlines made so far: a letter that comes back costs nothing.
    drawn: RefCell<HashMap<GlyphId, Drawn>>,
    /// Work done with this face ([`crate::layout_with_work`]).
    work: Cell<u64>,
}

/// The rings of a glyph, or why it has none.
type Drawn = Result<Rc<[Path]>, TextError>;

impl<'a> Face<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Result<Self, TextError> {
        let font = FontRef::new(bytes).map_err(|_| TextError::Malformed)?;
        let present = |tag: &[u8; 4]| font.table_data(Tag::new(tag)).is_some();
        if !FORMATS.iter().any(|(tag, _)| present(tag)) {
            return Err(TextError::NoOutlines);
        }
        // The table is chosen here, not by `skrifa`: its default order starts
        // with `VARC`, whose transforms use the platform sine and cosine.
        let (outlines, format) = FORMATS
            .iter()
            .filter(|(tag, _)| present(tag))
            .find_map(|(_, format)| {
                Some((
                    OutlineGlyphCollection::with_format(&font, *format)?,
                    *format,
                ))
            })
            .ok_or(TextError::Malformed)?;
        let units_per_em = font
            .head()
            .map_err(|_| TextError::Malformed)?
            .units_per_em();
        if units_per_em == 0 {
            return Err(TextError::Malformed);
        }
        Ok(Self {
            charmap: font.charmap(),
            metrics: font.glyph_metrics(Size::unscaled(), LocationRef::default()),
            outlines,
            units_per_em: f64::from(units_per_em),
            meter: Meter::new(&font, format),
            drawn: RefCell::default(),
            work: Cell::new(0),
            font,
        })
    }

    /// Refuses a font whose tables are slow to read for every layout.
    pub(crate) fn check_font(&self) -> Result<(), TextError> {
        self.meter.check_font(&self.font)
    }

    /// Work done so far.
    pub(crate) fn work(&self) -> u64 {
        self.work.get()
    }

    /// Adds `units` of work.
    pub(crate) fn charge(&self, units: u64) -> Result<(), TextError> {
        let work = self.work.get().saturating_add(units);
        self.work.set(work.min(MAX_LAYOUT_WORK));
        if work > MAX_LAYOUT_WORK {
            return Err(TextError::TooLarge);
        }
        Ok(())
    }

    pub(crate) fn glyph(&self, ch: char) -> Option<GlyphId> {
        self.charmap.map(ch)
    }

    /// Advance width, font units.
    pub(crate) fn advance(&self, glyph: GlyphId) -> Result<f64, TextError> {
        self.metrics
            .advance_width(glyph)
            .map(f64::from)
            .ok_or(TextError::Malformed)
    }

    /// Closed rings of a glyph, font units; drawn once.
    pub(crate) fn rings(&self, glyph: GlyphId) -> Drawn {
        if let Some(drawn) = self.drawn.borrow().get(&glyph) {
            return drawn.clone();
        }
        let drawn = self.draw(glyph).map(Rc::from);
        self.drawn.borrow_mut().insert(glyph, drawn.clone());
        drawn
    }

    fn draw(&self, glyph: GlyphId) -> Result<Vec<Path>, TextError> {
        let left = MAX_LAYOUT_WORK - self.work.get();
        match self.meter.glyph(glyph, left) {
            Ok(work) => self.charge(work)?,
            Err(error) => {
                // Refused after at most this work.
                self.work
                    .set(self.work.get() + left.min(crate::work::MAX_GLYPH_WORK));
                return Err(error);
            }
        }
        let outline = self.outlines.get(glyph).ok_or(TextError::Malformed)?;
        let mut pen = RingPen::default();
        outline
            .draw(
                DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                &mut pen,
            )
            .map_err(|_| TextError::Malformed)?;
        pen.finish()
    }

    /// Capital height, font units; always positive (ADR 0019, point 4): the
    /// top of «H» above the baseline, otherwise `sCapHeight`, otherwise a
    /// part of the em.
    pub(crate) fn cap_height(&self) -> Result<f64, TextError> {
        if let Some(glyph) = self.glyph('H') {
            let rings = self.rings(glyph)?;
            let top = rings
                .iter()
                .flat_map(flatten)
                .fold(0.0_f64, |top, p| top.max(p.y));
            if top > 0.0 {
                return Ok(top);
            }
        }
        if let Some(height) = self.font.os2().ok().and_then(|t| t.s_cap_height())
            && height > 0
        {
            return Ok(f64::from(height));
        }
        Ok(self.units_per_em * FALLBACK_CAP_EM)
    }
}

/// Number of points a ring stores: the measure of [`MAX_GLYPH_POINTS`].
pub(crate) fn point_count(rings: &[Path]) -> usize {
    let seg = |s: &Seg| match s {
        Seg::Line(_) => 1,
        Seg::Cubic(..) => 3,
    };
    rings
        .iter()
        .map(|r| 1 + r.segs.iter().map(seg).sum::<usize>())
        .sum()
}

/// Chords per curve of [`flatten`].
const FLATTEN_STEPS: u32 = 16;

/// The ring as a polygon with a fixed number of chords per curve: enough to
/// measure a glyph (height, strokes), not used for the outlines of a layout.
pub(crate) fn flatten(ring: &Path) -> Vec<Vec2> {
    let mut out = vec![ring.start];
    let mut from = ring.start;
    for seg in &ring.segs {
        if let Seg::Cubic(c1, c2, to) = *seg {
            for i in 1..FLATTEN_STEPS {
                let t = f64::from(i) / f64::from(FLATTEN_STEPS);
                let (a, b, c) = (from.lerp(c1, t), c1.lerp(c2, t), c2.lerp(to, t));
                out.push(a.lerp(b, t).lerp(b.lerp(c, t), t));
            }
        }
        from = seg.end();
        out.push(from);
    }
    out
}

/// Collects closed rings and stops storing at [`MAX_GLYPH_POINTS`], counted
/// on the calls: a repeated point is not stored, but counts.
#[derive(Default)]
struct RingPen {
    rings: Vec<Path>,
    current: Option<Path>,
    at: Vec2,
    points: usize,
}

impl RingPen {
    fn push(&mut self, points: usize, seg: Seg) {
        self.points += points;
        if self.points <= MAX_GLYPH_POINTS
            && let Some(ring) = &mut self.current
        {
            ring.segs.push(seg);
        }
        self.at = seg.end();
    }

    fn end_ring(&mut self) {
        // A ring without segments encloses nothing.
        if let Some(ring) = self.current.take()
            && !ring.segs.is_empty()
        {
            self.rings.push(ring);
        }
    }

    fn finish(mut self) -> Result<Vec<Path>, TextError> {
        self.end_ring();
        if self.points > MAX_GLYPH_POINTS {
            return Err(TextError::TooLarge);
        }
        if !self.rings.iter().all(Path::is_finite) {
            return Err(TextError::Malformed);
        }
        Ok(self.rings)
    }
}

fn vec(x: f32, y: f32) -> Vec2 {
    Vec2::new(f64::from(x), f64::from(y))
}

impl OutlinePen for RingPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.end_ring();
        self.points += 1;
        self.at = vec(x, y);
        self.current = Some(Path {
            start: self.at,
            segs: Vec::new(),
            closed: true,
        });
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = vec(x, y);
        // Repeated points add nothing and would be extra nodes.
        if to == self.at {
            self.points += 1;
        } else {
            self.push(1, Seg::Line(to));
        }
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (from, q, to) = (self.at, vec(cx, cy), vec(x, y));
        let c1 = from + (q - from) * (2.0 / 3.0);
        let c2 = to + (q - to) * (2.0 / 3.0);
        self.push(3, Seg::Cubic(c1, c2, to));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.push(3, Seg::Cubic(vec(cx0, cy0), vec(cx1, cy1), vec(x, y)));
    }

    fn close(&mut self) {
        self.end_ring();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quadratic_becomes_the_same_cubic() {
        let mut pen = RingPen::default();
        pen.move_to(0.0, 0.0);
        pen.quad_to(3.0, 6.0, 6.0, 0.0);
        pen.line_to(6.0, 0.0);
        pen.close();
        let rings = pen.finish().unwrap();
        assert_eq!(rings.len(), 1);
        assert!(rings[0].closed);
        assert_eq!(
            rings[0].segs,
            vec![Seg::Cubic(
                Vec2::new(2.0, 4.0),
                Vec2::new(4.0, 4.0),
                Vec2::new(6.0, 0.0)
            )]
        );
        assert_eq!(point_count(&rings), 4);
    }

    #[test]
    fn repeated_points_count_for_the_limit() {
        for (calls, expected) in [
            (MAX_GLYPH_POINTS - 1, None),
            (MAX_GLYPH_POINTS, Some(TextError::TooLarge)),
        ] {
            let mut pen = RingPen::default();
            pen.move_to(0.0, 0.0);
            for _ in 0..calls {
                pen.line_to(0.0, 0.0);
            }
            pen.close();
            assert_eq!(pen.finish().err(), expected);
        }
    }

    #[test]
    fn a_glyph_over_the_point_limit_is_refused() {
        let mut pen = RingPen::default();
        pen.move_to(0.0, 0.0);
        for i in 0..MAX_GLYPH_POINTS {
            pen.line_to((i % 2) as f32 + 1.0, 0.0);
        }
        pen.close();
        assert_eq!(pen.finish().err(), Some(TextError::TooLarge));
    }
}
