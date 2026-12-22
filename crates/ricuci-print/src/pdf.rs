// SPDX-License-Identifier: AGPL-3.0-or-later

//! The PDF writer (ADR 0024, points 2 to 4).
//!
//! Objects, in file order: the content stream of each page, the fonts (font
//! file, descriptor, CID font, Type 0 font, `ToUnicode` map), the pages, the
//! page tree, the information dictionary and the catalogue. Coordinates are
//! written in points, rounded to 0.001 pt (0.00035 mm), without a page
//! transform. The `/ID` is a digest of every byte before the trailer.

use std::collections::BTreeMap;

use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::types::{
    CidFontType, FontFlags, LineCapStyle, LineJoinStyle, SystemInfo, UnicodeCmap,
};
use pdf_writer::{Content, Filter, Finish as _, Name, Pdf, Rect, Ref, Str, TextStr};
use skrifa::charmap::Charmap;
use skrifa::instance::{LocationRef, Size};
use skrifa::metrics::{GlyphMetrics, Metrics};
use skrifa::raw::TableProvider as _;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider as _};

use crate::{
    Align, FontRole, Item, MAX_PAGES, PT_PER_MM, PathEl, PrintError, Rgb, Sheet, SheetFonts,
    SheetPage, Stroke,
};

/// Fixed deflate level: the bytes of a PDF depend on it. Level 6 takes more
/// than twice the time for files about as large.
const DEFLATE_LEVEL: u8 = 4;
/// Most points of one stroke operator; a longer polyline goes on in another.
const POLYLINE_CHUNK: usize = 2000;
/// Name of the character maps and of their collection.
const IDENTITY: SystemInfo<'static> = SystemInfo {
    registry: Str(b"Adobe"),
    ordering: Str(b"Identity"),
    supplement: 0,
};

/// What prints for a character the font lacks: a space for white space and
/// control characters, `?` for the rest.
pub fn substitute(ch: char) -> char {
    if ch.is_whitespace() || ch.is_control() {
        ' '
    } else {
        '?'
    }
}

/// A finite number rounded to 0.001.
fn num(v: f64) -> Result<f32, PrintError> {
    let r = ((v * 1000.0).round() / 1000.0) as f32;
    if r.is_finite() {
        Ok(r)
    } else {
        Err(PrintError::NonFinite)
    }
}

/// A length in millimetres as points.
fn pt(mm: f64) -> Result<f32, PrintError> {
    num(mm * PT_PER_MM)
}

fn rgb(color: Rgb) -> [f32; 3] {
    [16, 8, 0].map(|shift| {
        let v = f64::from((color >> shift) & 0xFF) / 255.0;
        ((v * 10_000.0).round() / 10_000.0) as f32
    })
}

/// FNV-1a, 128 bits.
fn fnv1a_128(bytes: &[u8]) -> [u8; 16] {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    bytes
        .iter()
        .fold(OFFSET, |h, b| (h ^ u128::from(*b)).wrapping_mul(PRIME))
        .to_be_bytes()
}

/// A font in use.
struct Font<'a> {
    role: FontRole,
    bytes: &'a [u8],
    name: String,
    charmap: Charmap<'a>,
    glyphs: GlyphMetrics<'a>,
    metrics: Metrics,
    /// Glyphs shown, each with its character.
    used: BTreeMap<u16, char>,
}

impl<'a> Font<'a> {
    fn load(role: FontRole, bytes: &'a [u8]) -> Result<Self, PrintError> {
        let bad = || PrintError::Font(role);
        let font = FontRef::new(bytes).map_err(|_| bad())?;
        // `FontFile2` carries the file as it is: every table must be there.
        let whole = font
            .table_directory()
            .table_records()
            .iter()
            .all(|t| u64::from(t.offset()) + u64::from(t.length()) <= bytes.len() as u64);
        let readable = font.head().is_ok()
            && font.hhea().is_ok()
            && font.hmtx().is_ok()
            && font.maxp().is_ok()
            && font.loca(None).is_ok()
            && font.glyf().is_ok();
        let metrics = font.metrics(Size::new(1000.0), LocationRef::default());
        let charmap = font.charmap();
        if !whole || !readable || !charmap.has_map() || metrics.units_per_em < 16 {
            return Err(bad());
        }
        let mut name: String = font
            .localized_strings(StringId::POSTSCRIPT_NAME)
            .english_or_first()
            .map(|s| {
                s.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .take(63)
                    .collect()
            })
            .unwrap_or_default();
        if name.is_empty() {
            name = format!("Ricuci{role:?}");
        }
        Ok(Self {
            role,
            bytes,
            name,
            charmap,
            glyphs: font.glyph_metrics(Size::new(1000.0), LocationRef::default()),
            metrics,
            used: BTreeMap::new(),
        })
    }

    /// Glyph of `ch` and the character it stands for.
    fn glyph(&self, ch: char) -> (u16, char) {
        let find = |c: char| {
            let id = self.charmap.map(c)?;
            Some((u16::try_from(id.to_u32()).ok()?, c))
        };
        find(ch)
            .or_else(|| find(substitute(ch)))
            .unwrap_or((0, substitute(ch)))
    }

    /// Advance, thousandths of an em.
    fn advance(&self, glyph: u16) -> f32 {
        self.glyphs.advance_width(glyph.into()).unwrap_or(0.0)
    }

    /// The glyphs of `text` as Identity-H codes, and its width in
    /// thousandths of an em.
    fn encode(&mut self, text: &str) -> (Vec<u8>, f64) {
        let mut codes = Vec::with_capacity(text.len() * 2);
        let mut width = 0.0;
        for ch in text.chars() {
            let (glyph, shown) = self.glyph(ch);
            self.used.entry(glyph).or_insert(shown);
            codes.extend_from_slice(&glyph.to_be_bytes());
            width += f64::from(self.advance(glyph));
        }
        (codes, width)
    }

    fn write(&self, pdf: &mut Pdf, first: i32) {
        let [file, descriptor, cid, cmap, type0] = font_refs(first);
        let name = Name(self.name.as_bytes());

        let data = compress_to_vec_zlib(self.bytes, DEFLATE_LEVEL);
        let mut stream = pdf.stream(file, &data);
        stream.filter(Filter::FlateDecode);
        stream.pair(
            Name(b"Length1"),
            i32::try_from(self.bytes.len()).unwrap_or(i32::MAX),
        );
        stream.finish();

        let m = &self.metrics;
        let mut flags = FontFlags::SYMBOLIC;
        match self.role {
            FontRole::Body => {}
            FontRole::Title => flags |= FontFlags::SERIF,
            FontRole::Mono => flags |= FontFlags::FIXED_PITCH,
        }
        let bbox = m.bounds.unwrap_or_default();
        pdf.font_descriptor(descriptor)
            .name(name)
            .flags(flags)
            .bbox(Rect::new(bbox.x_min, bbox.y_min, bbox.x_max, bbox.y_max))
            .italic_angle(m.italic_angle)
            .ascent(m.ascent)
            .descent(m.descent)
            .cap_height(m.cap_height.unwrap_or(m.ascent))
            .stem_v(80.0)
            .font_file2(file);

        let mut font = pdf.cid_font(cid);
        font.subtype(CidFontType::Type2)
            .base_font(name)
            .system_info(IDENTITY)
            .font_descriptor(descriptor)
            .cid_to_gid_map_predefined(Name(b"Identity"));
        let mut widths = font.widths();
        // Runs of consecutive glyphs share one entry.
        let mut run: Vec<f32> = Vec::new();
        let mut start = 0u16;
        for &glyph in self.used.keys() {
            if usize::from(glyph) != usize::from(start) + run.len() && !run.is_empty() {
                widths.consecutive(start, run.drain(..));
            }
            if run.is_empty() {
                start = glyph;
            }
            run.push(self.advance(glyph));
        }
        if !run.is_empty() {
            widths.consecutive(start, run);
        }
        widths.finish();
        font.finish();

        let mut map = UnicodeCmap::new(Name(b"Ricuci-UCS"), IDENTITY);
        for (&glyph, &ch) in &self.used {
            map.pair(glyph, ch);
        }
        let data = compress_to_vec_zlib(map.finish().as_slice(), DEFLATE_LEVEL);
        pdf.stream(cmap, &data).filter(Filter::FlateDecode);

        pdf.type0_font(type0)
            .base_font(name)
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(cmap);
    }
}

/// References of a font: file, descriptor, CID font, `ToUnicode`, Type 0.
fn font_refs(first: i32) -> [Ref; 5] {
    [0, 1, 2, 3, 4].map(|i| Ref::new(first + i))
}

/// The fonts, each read when a text first uses it.
struct Fonts<'a> {
    sources: [(FontRole, &'a [u8], Name<'static>); 3],
    loaded: [Option<Font<'a>>; 3],
}

impl<'a> Fonts<'a> {
    fn new(fonts: &SheetFonts<'a>) -> Self {
        Self {
            sources: [
                (FontRole::Body, fonts.body, Name(b"F0")),
                (FontRole::Title, fonts.title, Name(b"F1")),
                (FontRole::Mono, fonts.mono, Name(b"F2")),
            ],
            loaded: [None, None, None],
        }
    }

    fn get(&mut self, role: FontRole) -> Result<(&mut Font<'a>, Name<'static>), PrintError> {
        let i = match role {
            FontRole::Body => 0,
            FontRole::Title => 1,
            FontRole::Mono => 2,
        };
        let (_, bytes, name) = self.sources[i];
        let slot = &mut self.loaded[i];
        if slot.is_none() {
            *slot = Some(Font::load(role, bytes)?);
        }
        slot.as_mut()
            .map(|font| (font, name))
            .ok_or(PrintError::Font(role))
    }

    /// The fonts in use, with their resource names.
    fn used(&self) -> impl Iterator<Item = (&Font<'a>, Name<'static>)> {
        self.loaded
            .iter()
            .zip(&self.sources)
            .filter_map(|(font, source)| font.as_ref().map(|f| (f, source.2)))
    }
}

/// The content stream of a page, with the graphics state already set so that
/// it is written only when it changes.
struct Canvas {
    content: Content,
    height: f64,
    fill: Option<Rgb>,
    stroke: Option<Rgb>,
    width: Option<f32>,
    dash: Option<[f32; 2]>,
    round: bool,
}

impl Canvas {
    fn new(height: f64) -> Self {
        Self {
            content: Content::new(),
            height,
            fill: None,
            stroke: None,
            width: None,
            dash: None,
            round: false,
        }
    }

    fn point(&self, p: [f64; 2]) -> Result<[f32; 2], PrintError> {
        Ok([pt(p[0])?, pt(self.height - p[1])?])
    }

    fn set_fill(&mut self, color: Rgb) {
        if self.fill != Some(color) {
            let [r, g, b] = rgb(color);
            self.content.set_fill_rgb(r, g, b);
            self.fill = Some(color);
        }
    }

    /// `round`: round caps and joins, for thread; otherwise a line ends
    /// exactly at its end point.
    fn set_stroke(&mut self, stroke: &Stroke, round: bool) -> Result<(), PrintError> {
        if self.stroke != Some(stroke.rgb) {
            let [r, g, b] = rgb(stroke.rgb);
            self.content.set_stroke_rgb(r, g, b);
            self.stroke = Some(stroke.rgb);
        }
        let width = pt(stroke.width_mm)?.max(0.0);
        if self.width != Some(width) {
            self.content.set_line_width(width);
            self.width = Some(width);
        }
        let dash = match stroke.dash_mm {
            Some([on, off]) => {
                let d = [pt(on)?.max(0.0), pt(off)?.max(0.0)];
                // A dash array of zeros is not valid.
                (d[0] > 0.0 && d[1] > 0.0).then_some(d)
            }
            None => None,
        };
        if self.dash != dash {
            match dash {
                Some(d) => self.content.set_dash_pattern(d, 0.0),
                None => self.content.set_dash_pattern([], 0.0),
            };
            self.dash = dash;
        }
        if self.round != round {
            let (cap, join) = if round {
                (LineCapStyle::RoundCap, LineJoinStyle::RoundJoin)
            } else {
                (LineCapStyle::ButtCap, LineJoinStyle::MiterJoin)
            };
            self.content.set_line_cap(cap).set_line_join(join);
            self.round = round;
        }
        Ok(())
    }

    fn path(
        &mut self,
        path: &[PathEl],
        fill: Option<Rgb>,
        stroke: Option<&Stroke>,
    ) -> Result<(), PrintError> {
        if path.is_empty() || (fill.is_none() && stroke.is_none()) {
            return Ok(());
        }
        if let Some(color) = fill {
            self.set_fill(color);
        }
        if let Some(stroke) = stroke {
            self.set_stroke(stroke, false)?;
        }
        // A subpath must start with `m`, whatever the caller sent.
        let mut open = false;
        for el in path {
            match *el {
                PathEl::MoveTo(p) => {
                    let [x, y] = self.point(p)?;
                    self.content.move_to(x, y);
                    open = true;
                }
                PathEl::LineTo(p) => {
                    let [x, y] = self.point(p)?;
                    if open {
                        self.content.line_to(x, y);
                    } else {
                        self.content.move_to(x, y);
                        open = true;
                    }
                }
                PathEl::CubicTo(a, b, c) => {
                    let [a, b, c] = [self.point(a)?, self.point(b)?, self.point(c)?];
                    if !open {
                        self.content.move_to(a[0], a[1]);
                        open = true;
                    }
                    self.content.cubic_to(a[0], a[1], b[0], b[1], c[0], c[1]);
                }
                PathEl::Close => {
                    if open {
                        self.content.close_path();
                    }
                }
            }
        }
        match (open, fill.is_some(), stroke.is_some()) {
            (false, ..) => {}
            (true, true, true) => {
                self.content.fill_nonzero_and_stroke();
            }
            (true, true, false) => {
                self.content.fill_nonzero();
            }
            (true, false, _) => {
                self.content.stroke();
            }
        }
        Ok(())
    }

    fn polyline(&mut self, points: &[[f64; 2]], stroke: &Stroke) -> Result<(), PrintError> {
        if points.len() < 2 {
            // Nothing to draw, but a bad number is still an error.
            for p in points {
                self.point(*p)?;
            }
            return Ok(());
        }
        self.set_stroke(stroke, stroke.dash_mm.is_none())?;
        let mut from = 0;
        while from + 1 < points.len() {
            let to = (from + POLYLINE_CHUNK).min(points.len() - 1);
            for (i, p) in points[from..=to].iter().enumerate() {
                let [x, y] = self.point(*p)?;
                if i == 0 {
                    self.content.move_to(x, y);
                } else {
                    self.content.line_to(x, y);
                }
            }
            self.content.stroke();
            from = to;
        }
        Ok(())
    }

    fn item(&mut self, item: &Item, fonts: &mut Fonts<'_>) -> Result<(), PrintError> {
        match item {
            Item::Path { path, fill, stroke } => self.path(path, *fill, stroke.as_ref()),
            Item::Polyline { points, stroke } => self.polyline(points, stroke),
            Item::Text {
                at,
                size_pt,
                font,
                rgb,
                align,
                text,
            } => {
                let size = num(*size_pt)?;
                self.point(*at)?;
                if text.is_empty() || size <= 0.0 {
                    return Ok(());
                }
                let (font, name) = fonts.get(*font)?;
                let (codes, width) = font.encode(text);
                let width_mm = width / 1000.0 * f64::from(size) / PT_PER_MM;
                let left = match align {
                    Align::Left => at[0],
                    Align::Center => at[0] - width_mm / 2.0,
                    Align::Right => at[0] - width_mm,
                };
                let [x, y] = self.point([left, at[1]])?;
                self.set_fill(*rgb);
                self.content
                    .begin_text()
                    .set_font(name, size)
                    .next_line(x, y)
                    .show(Str(&codes))
                    .end_text();
                Ok(())
            }
        }
    }
}

fn page_content(page: &SheetPage, fonts: &mut Fonts<'_>) -> Result<Vec<u8>, PrintError> {
    let mut canvas = Canvas::new(page.size_mm[1]);
    for item in &page.items {
        canvas.item(item, fonts)?;
    }
    Ok(compress_to_vec_zlib(
        canvas.content.finish().as_slice(),
        DEFLATE_LEVEL,
    ))
}

/// See [`crate::to_pdf`].
pub fn write(sheet: &Sheet, fonts: &SheetFonts<'_>) -> Result<Vec<u8>, PrintError> {
    if sheet.pages.len() > MAX_PAGES {
        return Err(PrintError::TooManyPages);
    }
    let [catalog, tree, info] = [1, 2, 3].map(Ref::new);
    let mut next = 4;
    let mut fonts = Fonts::new(fonts);
    let mut pdf = Pdf::new();

    let mut pages = Vec::with_capacity(sheet.pages.len());
    for page in &sheet.pages {
        let size = [pt(page.size_mm[0])?, pt(page.size_mm[1])?];
        let content = page_content(page, &mut fonts)?;
        let (id, stream) = (Ref::new(next), Ref::new(next + 1));
        next += 2;
        pdf.stream(stream, &content).filter(Filter::FlateDecode);
        pages.push((id, stream, size));
    }

    let mut resources = Vec::new();
    for (font, name) in fonts.used() {
        font.write(&mut pdf, next);
        resources.push((name, font_refs(next)[4]));
        next += 5;
    }

    for (id, stream, size) in &pages {
        let mut page = pdf.page(*id);
        page.media_box(Rect::new(0.0, 0.0, size[0], size[1]))
            .parent(tree)
            .contents(*stream);
        let mut dict = page.resources();
        if !resources.is_empty() {
            dict.fonts().pairs(resources.iter().copied());
        }
    }
    pdf.pages(tree)
        .kids(pages.iter().map(|p| p.0))
        .count(i32::try_from(pages.len()).unwrap_or(i32::MAX));
    pdf.document_info(info)
        .title(TextStr(&sheet.title))
        .producer(TextStr("Ricuci Studio"));
    let mut root = pdf.catalog(catalog);
    root.pages(tree);
    root.viewer_preferences()
        .pair(Name(b"PrintScaling"), Name(b"None"));
    root.finish();

    let id = fnv1a_128(pdf.as_bytes()).to_vec();
    pdf.set_file_id((id.clone(), id));
    Ok(pdf.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_128_known_values() {
        // Reference values of the FNV specification.
        assert_eq!(
            fnv1a_128(b""),
            0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128.to_be_bytes()
        );
        assert_eq!(
            fnv1a_128(b"a"),
            0xd228_cb69_6f1a_8caf_7891_2b70_4e4a_8964_u128.to_be_bytes()
        );
    }

    #[test]
    fn numbers_round_and_reject_non_finite() {
        assert_eq!(num(1.23456), Ok(1.235));
        assert_eq!(num(f64::NAN), Err(PrintError::NonFinite));
        assert_eq!(num(1e300), Err(PrintError::NonFinite));
    }
}
