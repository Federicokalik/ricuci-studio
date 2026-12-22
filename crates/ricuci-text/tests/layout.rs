// SPDX-License-Identifier: AGPL-3.0-or-later

//! P7 slice T (ADR 0019): layout of the built-in fonts, limits, bad fonts,
//! the Google Fonts list. Written in W0 and ignored until the slice lands.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use ricuci_text::catalog::{self, Integrity, SourceId};
use ricuci_text::{
    BuiltinFont, Font, Layout, LayoutSpec, MAX_TEXT_CHARS, Seg, TextError, TextLayout, layout,
    missing,
};

fn spec(text: &str, height_mm: f64, curvature: f64) -> LayoutSpec {
    LayoutSpec {
        text: text.into(),
        height_mm,
        spacing_mm: 0.0,
        kerning: true,
        layout: TextLayout::Line { curvature },
    }
}

/// FNV-1a over the bits of every point of every ring, in order.
fn hash(l: &Layout) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut put = |v: f64| {
        for b in v.to_bits().to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for g in &l.glyphs {
        for ring in &g.rings {
            put(ring.start.x);
            put(ring.start.y);
            for seg in &ring.segs {
                match *seg {
                    Seg::Line(p) => {
                        put(p.x);
                        put(p.y);
                    }
                    Seg::Cubic(a, b, c) => {
                        for p in [a, b, c] {
                            put(p.x);
                            put(p.y);
                        }
                    }
                }
            }
        }
    }
    h
}

fn bounds(l: &Layout) -> (f64, f64, f64, f64) {
    let mut b = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for g in &l.glyphs {
        for ring in &g.rings {
            for p in std::iter::once(ring.start).chain(ring.segs.iter().map(Seg::end)) {
                b = (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y));
            }
        }
    }
    b
}

/// The layout of «Giulia & Marco», 18 mm, arc 35 %, per built-in font, in
/// the order of `BuiltinFont::ALL`. Slice T writes the values after two
/// equal runs; they change only on purpose.
const GIULIA_E_MARCO: [u64; 6] = [0; 6];

#[test]
#[ignore = "P7 T"]
fn every_builtin_font_lays_out_the_same_bits_every_time() {
    for (font, expected) in BuiltinFont::ALL.into_iter().zip(GIULIA_E_MARCO) {
        let f = Font::builtin(font).unwrap();
        let a = layout(&f, &spec("Giulia & Marco", 18.0, 0.35)).unwrap();
        let b = layout(&f, &spec("Giulia & Marco", 18.0, 0.35)).unwrap();
        assert_eq!(a, b, "{font:?}");
        assert_eq!(a.glyphs.len(), 12, "{font:?}: spaces give no glyph");
        assert_eq!(hash(&a), expected, "{font:?}");
    }
}

#[test]
#[ignore = "P7 T"]
fn the_height_is_the_capital_height() {
    for font in BuiltinFont::ALL {
        let f = Font::builtin(font).unwrap();
        let l = layout(&f, &spec("H", 20.0, 0.0)).unwrap();
        let (_, min_y, _, max_y) = bounds(&l);
        assert!(
            (max_y - min_y - 20.0).abs() < 0.1,
            "{font:?}: {}",
            max_y - min_y
        );
        assert!(min_y.abs() < 0.1, "{font:?}: on the baseline");
    }
}

#[test]
#[ignore = "P7 T"]
fn an_arc_bends_the_line_and_a_whole_circle_closes() {
    let f = Font::builtin(BuiltinFont::IbmPlexMono).unwrap();
    let straight = layout(&f, &spec("IIIIIIII", 10.0, 0.0)).unwrap();
    let up = layout(&f, &spec("IIIIIIII", 10.0, 0.5)).unwrap();
    let down = layout(&f, &spec("IIIIIIII", 10.0, -0.5)).unwrap();
    // The ends of an upward arc are lower than its middle, and the other way.
    let first_y = |l: &Layout| l.glyphs[0].rings[0].start.y;
    let middle_y = |l: &Layout| l.glyphs[4].rings[0].start.y;
    assert!((first_y(&straight) - middle_y(&straight)).abs() < 1e-9);
    assert!(first_y(&up) < middle_y(&up));
    assert!(first_y(&down) > middle_y(&down));
}

#[test]
#[ignore = "P7 T"]
fn kerning_brings_a_and_v_closer() {
    let f = Font::builtin(BuiltinFont::PlayfairDisplay).unwrap();
    let with = layout(&f, &spec("AV", 20.0, 0.0)).unwrap();
    let mut no = spec("AV", 20.0, 0.0);
    no.kerning = false;
    let without = layout(&f, &no).unwrap();
    let width = |l: &Layout| {
        let (a, _, b, _) = bounds(l);
        b - a
    };
    assert!(width(&with) < width(&without));
}

#[test]
#[ignore = "P7 T"]
fn missing_characters_are_skipped_and_listed() {
    let f = Font::builtin(BuiltinFont::BebasNeue).unwrap();
    assert_eq!(missing(&f, "AΩBΩ"), vec!['Ω']);
    let l = layout(&f, &spec("AΩB", 10.0, 0.0)).unwrap();
    assert_eq!(l.missing, vec!['Ω']);
    assert_eq!(l.glyphs.len(), 2);
    assert_eq!(l.glyphs[1].index, 2);
}

#[test]
#[ignore = "P7 T"]
fn a_monogram_has_a_taller_middle_letter() {
    let f = Font::builtin(BuiltinFont::PlayfairDisplay).unwrap();
    let mut s = spec("G M R", 10.0, 0.0);
    s.layout = TextLayout::Monogram;
    let l = layout(&f, &s).unwrap();
    assert_eq!(l.glyphs.len(), 3);
    let height = |i: usize| {
        let one = Layout {
            glyphs: vec![l.glyphs[i].clone()],
            missing: Vec::new(),
        };
        let (_, a, _, b) = bounds(&one);
        b - a
    };
    assert!(height(1) > 1.3 * height(0));
}

#[test]
#[ignore = "P7 T"]
fn parameters_and_limits_are_checked() {
    let f = Font::builtin(BuiltinFont::Caveat).unwrap();
    let long = "a".repeat(MAX_TEXT_CHARS + 1);
    assert_eq!(
        layout(&f, &spec(&long, 10.0, 0.0)).err(),
        Some(TextError::TooLarge)
    );
    for bad in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
        assert!(matches!(
            layout(&f, &spec("A", bad, 0.0)),
            Err(TextError::InvalidParameter { .. })
        ));
    }
    assert!(matches!(
        layout(&f, &spec("A", 10.0, 1.5)),
        Err(TextError::InvalidParameter { .. })
    ));
}

#[test]
#[ignore = "P7 T"]
fn broken_fonts_give_errors_not_panics() {
    // Truncations and fixed-seed byte changes of every built-in font.
    let mut seed: u64 = 0x5EED_F0E7;
    for font in BuiltinFont::ALL {
        let bytes = font.bytes();
        for cut in [0, 12, 100, bytes.len() / 3, bytes.len() - 1] {
            let _ = Font::from_bytes(Arc::from(&bytes[..cut]));
        }
        for _ in 0..50 {
            let mut changed = bytes.to_vec();
            for _ in 0..8 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let at = (seed >> 33) as usize % changed.len();
                changed[at] = (seed >> 13) as u8;
            }
            if let Ok(f) = Font::from_bytes(Arc::from(changed)) {
                let _ = layout(&f, &spec("Giulia & Marco", 18.0, 0.35));
            }
        }
    }
}

#[test]
#[ignore = "P7 T"]
fn the_google_fonts_list_reads_and_checks_its_files() {
    let list = catalog::google_fonts().unwrap();
    assert!(list.len() > 1800, "{}", list.len());
    let caveat = list.iter().find(|e| e.family == "Caveat").unwrap();
    assert_eq!(caveat.source, SourceId::GoogleFonts);
    let file = catalog::google_fonts_file(caveat).unwrap();
    assert!(catalog::allowed_url(SourceId::GoogleFonts, &file.url));
    assert!(file.url.contains(catalog::GOOGLE_FONTS_COMMIT));
    assert!(matches!(file.integrity, Integrity::GitBlob { .. }));
    // The shipped Caveat is the same file, at the same commit.
    catalog::verify(&file, BuiltinFont::Caveat.bytes()).unwrap();
    let mut changed = BuiltinFont::Caveat.bytes().to_vec();
    changed[1000] ^= 1;
    assert_eq!(catalog::verify(&file, &changed), Err(TextError::Integrity));
    let found = catalog::search(&list, "cavé", None);
    assert!(found.iter().any(|e| e.family == "Caveat"));
}
