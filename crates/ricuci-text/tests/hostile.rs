// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fonts whose glyphs cost much more than their size (security review of the
//! P7): refused before they are drawn, with the work counted.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::time::Instant;

use common::{Hostile, hostile_font, hostile_text};
use ricuci_text::{
    BuiltinFont, Font, LayoutSpec, MAX_LAYOUT_WORK, TextError, TextLayout, layout_with_work,
};

fn spec(text: String) -> LayoutSpec {
    LayoutSpec {
        text,
        height_mm: 10.0,
        spacing_mm: 0.0,
        kerning: true,
        layout: TextLayout::Line { curvature: 0.0 },
    }
}

#[test]
fn a_glyph_that_draws_nothing_for_long_is_refused() {
    for kind in [Hostile::ZeroLines, Hostile::Rolls] {
        let font = Font::from_bytes(Arc::from(hostile_font(kind, 200))).unwrap();
        // The font reads: its ordinary letter is laid out.
        let (plain, _) = layout_with_work(&font, &spec("HHH".into()));
        assert_eq!(plain.unwrap().glyphs.len(), 3);
        let start = Instant::now();
        let (result, work) = layout_with_work(&font, &spec(hostile_text(200)));
        let elapsed = start.elapsed();
        eprintln!("{kind:?}: {elapsed:?}, {work} units");
        assert_eq!(result.unwrap_err(), TextError::TooLarge);
        assert!(work <= MAX_LAYOUT_WORK);
        if !cfg!(debug_assertions) {
            assert!(elapsed.as_millis() < 50, "{kind:?}: {elapsed:?}");
        }
    }
}

/// The work of a layout is a small part of the limit, and a letter that
/// comes back costs only its points.
#[test]
fn an_ordinary_text_takes_little_work() {
    for font in BuiltinFont::ALL {
        let read = Font::builtin(font).unwrap();
        let letters = "Sphinx of black quartz, judge my vow. 0123456789 ÀÈÌÒÙ";
        let long: String = letters.chars().cycle().take(200).collect();
        let (once, work) = layout_with_work(&read, &spec(letters.into()));
        let (full, more) = layout_with_work(&read, &spec(long));
        assert!(once.is_ok() && full.is_ok());
        eprintln!("{font:?}: {work} and {more} units");
        assert!(more < MAX_LAYOUT_WORK / 10, "{font:?}: {more}");
        assert!(more < 4 * work, "{font:?}: {work} {more}");
    }
}

/// A private DICT is read again for every glyph: one over 1 KiB is refused
/// when the font is read (security review of the P7, second round).
#[test]
fn a_font_with_a_huge_private_dict_is_refused() {
    let bytes = hostile_font(Hostile::BigPrivateDict, 1);
    assert_eq!(
        Font::from_bytes(Arc::from(bytes)).err(),
        Some(TextError::TooLarge)
    );
}
