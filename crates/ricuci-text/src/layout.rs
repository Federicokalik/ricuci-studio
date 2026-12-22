// SPDX-License-Identifier: AGPL-3.0-or-later

//! A text as glyph outlines in millimetres (ADR 0019, points 3–6).
//!
//! The frame of a layout:
//! - millimetres, y up;
//! - a line or an arc has the middle of its baseline at the origin; a
//!   monogram has the middle of the baseline of its middle letter there;
//! - the document places the layout with the object's origin and angle.

use std::f64::consts::PI;

use ricuci_geom::{Path, Vec2, sin_cos_deg};
use skrifa::GlyphId;

use crate::kern::Kerning;
use crate::outline::{Face, point_count};
use crate::{
    Font, LAYOUT_BASE_WORK, MAX_LAYOUT_POINTS, MAX_TEXT_CHARS, MONOGRAM_CENTRE_SCALE, TextError,
};

/// Below this absolute curvature a text is a straight line.
const MIN_CURVATURE: f64 = 1e-9;

/// Gap between the letters of a monogram, besides the spacing, as a part of
/// the height of the side letters.
const MONOGRAM_GAP: f64 = 0.1;

/// Advance of white space in a font without a space glyph, em.
const FALLBACK_SPACE_EM: f64 = 0.25;

/// How the glyphs are placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextLayout {
    /// One line, straight or on an arc.
    Line {
        /// −1.0 to +1.0. 0 is straight. The text follows an arc of
        /// 360° × |curvature|; positive bends upwards (the text on top of a
        /// circle), negative downwards (the text under a circle, still read
        /// left to right). ±1.0 is a whole circle. Every glyph is rotated on
        /// the tangent at the middle of its advance, not bent.
        curvature: f64,
    },
    /// Three initials: first name, surname, second name. The middle one is
    /// [`crate::MONOGRAM_CENTRE_SCALE`] times taller; the side ones sit on the
    /// same baseline, centred on the middle one.
    Monogram,
}

/// What to lay out.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutSpec {
    /// The text; at most [`crate::MAX_TEXT_CHARS`] characters. A monogram
    /// uses the first three characters that are not white space.
    pub text: String,
    /// Capital height, mm: the top of the outline of «H» above the baseline
    /// (without «H», OS/2 `sCapHeight`; without it, 0.7 em). ADR 0019, point 4.
    pub height_mm: f64,
    /// Space added after every glyph, mm; may be negative.
    pub spacing_mm: f64,
    /// Pair kerning from the font's GPOS (pair adjustment, formats 1 and 2)
    /// or `kern` table. A table that does not read gives no kerning, not an
    /// error.
    pub kerning: bool,
    /// Line, arc or monogram.
    pub layout: TextLayout,
}

/// One glyph of a layout.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// The character.
    pub ch: char,
    /// Position of the character in [`LayoutSpec::text`], counted in `char`s.
    pub index: usize,
    /// Closed outlines, mm, in the layout frame. Fill rule: non-zero (the
    /// winding of the font). Quadratic curves are converted to cubics.
    pub rings: Vec<Path>,
    /// Rotation of the letter in the layout frame, degrees counter-clockwise:
    /// 0 on a straight line and in a monogram, the tangent at the middle of
    /// its advance on an arc.
    pub angle_deg: f64,
}

/// The result of [`layout`].
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Glyphs with outlines, in writing order. White space gives no glyph
    /// but moves the next one.
    pub glyphs: Vec<PlacedGlyph>,
    /// Characters of the text the font does not have, in order, without
    /// repetitions. They are skipped (ADR 0019, point 6).
    pub missing: Vec<char>,
}

/// Work of a point of the layout, scaled and placed.
const POINT_WORK: u64 = 4;

/// Lays out `spec` with `font`.
///
/// # Errors
///
/// [`TextError::InvalidParameter`] for a height that is not finite and
/// positive, a spacing or curvature out of range; [`TextError::TooLarge`]
/// over [`crate::MAX_TEXT_CHARS`], [`crate::MAX_GLYPH_POINTS`] or
/// [`crate::MAX_LAYOUT_POINTS`], or past [`crate::MAX_LAYOUT_WORK`];
/// [`TextError::Malformed`] for a glyph that does not read.
pub fn layout(font: &Font, spec: &LayoutSpec) -> Result<Layout, TextError> {
    layout_with_work(font, spec).0
}

/// As [`layout`], with the work it took, an error included: at most
/// [`crate::MAX_LAYOUT_WORK`] units of a few nanoseconds each. The work
/// depends on the font and on `spec` only (ADR 0018).
pub fn layout_with_work(font: &Font, spec: &LayoutSpec) -> (Result<Layout, TextError>, u64) {
    if let Err(error) = check(spec) {
        return (Err(error), 0);
    }
    match Face::new(font.bytes()) {
        Ok(face) => {
            let placed = place(&face, spec);
            (placed, face.work())
        }
        Err(error) => (Err(error), LAYOUT_BASE_WORK),
    }
}

/// The parameters are in range.
fn check(spec: &LayoutSpec) -> Result<(), TextError> {
    if !(spec.height_mm.is_finite() && spec.height_mm > 0.0) {
        return Err(TextError::InvalidParameter { name: "height_mm" });
    }
    if !spec.spacing_mm.is_finite() {
        return Err(TextError::InvalidParameter { name: "spacing_mm" });
    }
    if let TextLayout::Line { curvature } = spec.layout
        && !(-1.0..=1.0).contains(&curvature)
    {
        return Err(TextError::InvalidParameter { name: "curvature" });
    }
    if spec.text.chars().nth(MAX_TEXT_CHARS).is_some() {
        return Err(TextError::TooLarge);
    }
    Ok(())
}

fn place(face: &Face<'_>, spec: &LayoutSpec) -> Result<Layout, TextError> {
    face.charge(LAYOUT_BASE_WORK)?;
    let mut setter = Setter {
        scale: spec.height_mm / face.cap_height()?,
        face,
        points: 0,
        out: Layout {
            glyphs: Vec::new(),
            missing: Vec::new(),
        },
    };
    match spec.layout {
        TextLayout::Line { curvature } => setter.line(spec, curvature)?,
        TextLayout::Monogram => setter.monogram(spec)?,
    }
    Ok(setter.out)
}

/// A character with its glyph; `glyph` is `None` for white space the font
/// does not map.
struct Letter {
    index: usize,
    ch: char,
    glyph: Option<GlyphId>,
    /// Left end of the advance, mm from the start of the line.
    x: f64,
    /// Advance without kerning and spacing, mm.
    advance: f64,
}

/// A layout in progress.
struct Setter<'a> {
    face: &'a Face<'a>,
    /// Millimetres per font unit.
    scale: f64,
    points: usize,
    out: Layout,
}

impl Setter<'_> {
    /// The glyph of a character; notes the missing ones and gives `None` for
    /// them. White space is never missing.
    fn letter(&mut self, index: usize, ch: char) -> Result<Option<Letter>, TextError> {
        let mut glyph = self.face.glyph(ch);
        if glyph.is_none() {
            if !ch.is_whitespace() {
                if !self.out.missing.contains(&ch) {
                    self.out.missing.push(ch);
                }
                return Ok(None);
            }
            glyph = self.face.glyph(' ');
        }
        let units = match glyph {
            Some(id) => self.face.advance(id)?,
            None => self.face.units_per_em * FALLBACK_SPACE_EM,
        };
        Ok(Some(Letter {
            index,
            ch,
            glyph,
            x: 0.0,
            advance: units * self.scale,
        }))
    }

    /// Adds the outlines of a letter: scaled, then moved by `place` from the
    /// letter's own frame (left end of the advance, baseline) to the layout;
    /// `angle_deg` is the rotation of `place`.
    fn add(
        &mut self,
        letter: &Letter,
        scale: f64,
        angle_deg: f64,
        place: impl Fn(Vec2) -> Vec2,
    ) -> Result<(), TextError> {
        let Some(glyph) = letter.glyph.filter(|_| !letter.ch.is_whitespace()) else {
            return Ok(());
        };
        let rings = self.face.rings(glyph)?;
        if rings.is_empty() {
            return Ok(());
        }
        let points = point_count(&rings);
        self.face.charge(POINT_WORK * points as u64)?;
        self.points += points;
        if self.points > MAX_LAYOUT_POINTS {
            return Err(TextError::TooLarge);
        }
        let rings: Vec<Path> = rings.iter().map(|r| r.map(|p| place(p * scale))).collect();
        // Only a height or a spacing near the limits of `f64` gets here.
        if !rings.iter().all(Path::is_finite) {
            return Err(TextError::InvalidParameter { name: "height_mm" });
        }
        self.out.glyphs.push(PlacedGlyph {
            ch: letter.ch,
            index: letter.index,
            rings,
            angle_deg,
        });
        Ok(())
    }

    fn line(&mut self, spec: &LayoutSpec, curvature: f64) -> Result<(), TextError> {
        let mut letters: Vec<Letter> = Vec::new();
        for (index, ch) in spec.text.chars().enumerate() {
            letters.extend(self.letter(index, ch)?);
        }
        let kerning = if spec.kerning {
            Kerning::new(&self.face.font)
        } else {
            Kerning::None
        };
        self.face.charge(kerning.setup_work())?;
        // End of the last advance; the spacing goes between two letters.
        let mut length = 0.0;
        let mut previous: Option<GlyphId> = None;
        for (i, letter) in letters.iter_mut().enumerate() {
            if i > 0 {
                length += spec.spacing_mm;
            }
            if let (Some(left), Some(right)) = (previous, letter.glyph) {
                self.face.charge(kerning.pair_work())?;
                length += kerning.pair(left, right) * self.scale;
            }
            letter.x = length;
            length += letter.advance;
            previous = letter.glyph;
        }

        let half = length / 2.0;
        let scale = self.scale;
        // A negative spacing can leave no length to bend.
        if curvature.abs() < MIN_CURVATURE || length <= 0.0 {
            for letter in &letters {
                let shift = Vec2::new(letter.x - half, 0.0);
                self.add(letter, scale, 0.0, |p| p + shift)?;
            }
            return Ok(());
        }
        let turn = curvature.abs();
        let radius = length / (2.0 * PI * turn);
        // +1: centre below the text, letters turned clockwise to the right.
        let side = if curvature > 0.0 { 1.0 } else { -1.0 };
        for letter in &letters {
            let middle = letter.advance / 2.0;
            let s = letter.x + middle - half;
            // θ = s / R, in degrees.
            let theta = 360.0 * turn * (s / length);
            let (sin, cos) = sin_cos_deg(theta);
            let at = Vec2::new(radius * sin, side * (radius * cos - radius));
            self.add(letter, scale, -side * theta, |p| {
                (p - Vec2::new(middle, 0.0)).rotated(-side * sin, cos) + at
            })?;
        }
        Ok(())
    }

    fn monogram(&mut self, spec: &LayoutSpec) -> Result<(), TextError> {
        let initials: Vec<(usize, char)> = spec
            .text
            .chars()
            .enumerate()
            .filter(|(_, ch)| !ch.is_whitespace())
            .take(3)
            .collect();
        // One initial alone is the middle one. A missing initial keeps its
        // place, so the others do not change role.
        let first = if initials.len() == 1 { 1 } else { 0 };
        let mut places: [Option<Letter>; 3] = [None, None, None];
        for (place, (index, ch)) in places[first..].iter_mut().zip(initials) {
            *place = self.letter(index, ch)?;
        }
        let [left, middle, right] = places;
        let centre_scale = self.scale * MONOGRAM_CENTRE_SCALE;
        let half = middle
            .as_ref()
            .map_or(0.0, |l| l.advance * MONOGRAM_CENTRE_SCALE / 2.0);
        let gap = spec.spacing_mm + spec.height_mm * MONOGRAM_GAP;
        let side_scale = self.scale;
        if let Some(l) = left {
            let shift = Vec2::new(-half - gap - l.advance, 0.0);
            self.add(&l, side_scale, 0.0, |p| p + shift)?;
        }
        if let Some(l) = middle {
            self.add(&l, centre_scale, 0.0, |p| p + Vec2::new(-half, 0.0))?;
        }
        if let Some(l) = right {
            let shift = Vec2::new(half + gap, 0.0);
            self.add(&l, side_scale, 0.0, |p| p + shift)?;
        }
        Ok(())
    }
}

/// The characters of `text` that `font` does not have, in order, without
/// repetitions. White space is never missing.
#[must_use]
pub fn missing(font: &Font, text: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for ch in text.chars() {
        if !ch.is_whitespace() && !font.has_glyph(ch) && !out.contains(&ch) {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BuiltinFont;

    fn spec(text: &str, layout: TextLayout) -> LayoutSpec {
        LayoutSpec {
            text: text.into(),
            height_mm: 10.0,
            spacing_mm: 0.0,
            kerning: false,
            layout,
        }
    }

    fn line(text: &str, curvature: f64) -> LayoutSpec {
        spec(text, TextLayout::Line { curvature })
    }

    /// Extent of a glyph along x, mm.
    #[test]
    fn letters_turn_with_the_arc_only() {
        let font = Font::builtin(BuiltinFont::BebasNeue).unwrap();
        for straight in [line("OOO", 0.0), spec("ABC", TextLayout::Monogram)] {
            let l = layout(&font, &straight).unwrap();
            assert!(l.glyphs.iter().all(|g| g.angle_deg == 0.0));
        }
        let up = layout(&font, &line("OOO", 0.5)).unwrap().glyphs;
        // Clockwise to the right of the middle, on top of the circle.
        assert!((up[0].angle_deg - 60.0).abs() < 1e-9);
        assert!(up[1].angle_deg.abs() < 1e-9);
        assert!((up[2].angle_deg + 60.0).abs() < 1e-9);
        let down = layout(&font, &line("OOO", -0.5)).unwrap().glyphs;
        assert!((down[0].angle_deg + 60.0).abs() < 1e-9);
    }

    fn span(glyph: &PlacedGlyph) -> (f64, f64) {
        glyph
            .rings
            .iter()
            .flat_map(crate::outline::flatten)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
                (a.min(p.x), b.max(p.x))
            })
    }

    fn start(layout: &Layout, i: usize) -> Vec2 {
        layout.glyphs[i].rings[0].start
    }

    fn close(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1e-9
    }

    #[test]
    fn spacing_goes_between_letters_and_the_line_stays_centred() {
        let font = Font::builtin(BuiltinFont::IbmPlexMono).unwrap();
        let tight = layout(&font, &line("HHH", 0.0)).unwrap();
        let mut wide = line("HHH", 0.0);
        wide.spacing_mm = 2.0;
        let wide = layout(&font, &wide).unwrap();
        for (i, shift) in [-2.0, 0.0, 2.0].into_iter().enumerate() {
            let moved = start(&tight, i) + Vec2::new(shift, 0.0);
            assert!(close(start(&wide, i), moved), "{i}");
        }
        let (a, b) = span(&tight.glyphs[1]);
        assert!((a + b).abs() < 1e-9, "the middle letter is on the origin");
    }

    #[test]
    fn a_whole_circle_turns_each_letter_by_its_share() {
        let font = Font::builtin(BuiltinFont::IbmPlexMono).unwrap();
        // Four equal advances: centres at -135, -45, 45 and 135 degrees.
        let one = layout(&font, &line("H", 0.0)).unwrap();
        let face = Face::new(font.bytes()).unwrap();
        let advance = face.advance(face.glyph('H').unwrap()).unwrap();
        let length = 4.0 * advance * 10.0 / face.cap_height().unwrap();
        let radius = length / (2.0 * PI);
        for side in [1.0, -1.0] {
            let ring = layout(&font, &line("HHHH", side)).unwrap();
            for (i, deg) in [-135.0, -45.0, 45.0, 135.0].into_iter().enumerate() {
                let (sin, cos) = sin_cos_deg(deg);
                let base = Vec2::new(radius * sin, side * radius * (cos - 1.0));
                let expected = start(&one, 0).rotated(-side * sin, cos) + base;
                assert!(close(start(&ring, i), expected), "{side} {i}");
            }
        }
    }

    #[test]
    fn a_text_without_length_stays_on_a_line() {
        let font = Font::builtin(BuiltinFont::IbmPlexMono).unwrap();
        let mut tight = line("HH", 0.5);
        tight.spacing_mm = -50.0;
        let out = layout(&font, &tight).unwrap();
        assert!((start(&out, 0).y - start(&out, 1).y).abs() < 1e-9);
        for text in ["", "  \t\n"] {
            let out = layout(&font, &line(text, 0.5)).unwrap();
            assert!(out.glyphs.is_empty() && out.missing.is_empty());
        }
    }

    #[test]
    fn monogram_places() {
        let font = Font::builtin(BuiltinFont::IbmPlexMono).unwrap();
        let mono = |text: &str| layout(&font, &spec(text, TextLayout::Monogram)).unwrap();
        let three = mono(" H HHO");
        let indices: Vec<_> = three.glyphs.iter().map(|g| g.index).collect();
        assert_eq!(indices, vec![1, 3, 4]);
        // Symmetric around the middle letter.
        let (left, middle, right) = (
            span(&three.glyphs[0]),
            span(&three.glyphs[1]),
            span(&three.glyphs[2]),
        );
        assert!((left.0 + right.1).abs() < 1e-9 && (middle.0 + middle.1).abs() < 1e-9);
        assert!(left.1 < middle.0);
        // One initial is the middle one; a missing one keeps its place.
        assert_eq!(mono("H").glyphs[0].rings, three.glyphs[1].rings);
        let gap = mono("\u{4e00}HH");
        assert_eq!(gap.missing, vec!['\u{4e00}']);
        assert_eq!(gap.glyphs[1].rings, three.glyphs[2].rings);
    }

    #[test]
    fn sizes_out_of_the_range_of_numbers_are_refused() {
        let font = Font::builtin(BuiltinFont::IbmPlexMono).unwrap();
        let mut huge = line("HH", 0.0);
        huge.height_mm = f64::MAX;
        assert!(matches!(
            layout(&font, &huge),
            Err(TextError::InvalidParameter { .. })
        ));
    }
}
