// SPDX-License-Identifier: AGPL-3.0-or-later

//! Advance widths of the app's fonts, in thousandths of an em.
//!
//! The layouts receive no font (their inputs hold only texts), yet they wrap
//! and shorten lines. These tables hold the advances of the OFL fonts the app
//! embeds; `tests::tables_match_the_fonts` checks them against the files.
//! `to_pdf` measures with the real font, so the alignment never depends on
//! them.

use crate::FontRole;

/// Advance of every glyph of IBM Plex Mono.
const MONO: u16 = 600;
/// First character of the dense tables.
const FIRST: u32 = 0x20;

/// Instrument Sans Regular, U+0020 to U+017F; 0 when the font lacks the character.
#[rustfmt::skip]
const BODY: [u16; 352] = [
    200, 273, 384, 716, 608, 786, 755, 232, 406, 406, 408, 531, 255, 506, 255, 443,
    666, 391, 545, 574, 600, 574, 599, 532, 582, 610, 255, 255, 531, 531, 531, 567,
    853, 728, 636, 741, 752, 638, 602, 765, 736, 254, 455, 692, 588, 906, 736, 786,
    656, 787, 656, 608, 648, 712, 728, 1089, 688, 676, 623, 406, 443, 406, 531, 426,
    354, 533, 606, 533, 606, 564, 354, 606, 599, 240, 240, 535, 240, 922, 599, 584,
    606, 606, 375, 473, 377, 589, 523, 767, 551, 523, 496, 406, 242, 406, 531, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    200, 273, 533, 588, 0, 616, 0, 498, 441, 850, 371, 494, 0, 0, 850, 411,
    386, 0, 0, 0, 354, 0, 711, 103, 301, 0, 414, 494, 0, 0, 0, 567,
    728, 728, 728, 728, 728, 728, 936, 741, 638, 638, 638, 638, 254, 254, 254, 254,
    752, 736, 786, 786, 786, 786, 786, 531, 786, 712, 712, 712, 712, 676, 656, 612,
    533, 533, 533, 533, 533, 533, 865, 533, 564, 564, 564, 564, 240, 240, 240, 240,
    592, 599, 584, 584, 584, 584, 584, 531, 584, 589, 589, 589, 589, 523, 606, 523,
    728, 533, 728, 533, 728, 533, 741, 533, 0, 0, 741, 533, 741, 533, 752, 651,
    752, 606, 638, 564, 0, 0, 638, 564, 638, 564, 638, 564, 0, 0, 765, 606,
    765, 606, 765, 606, 0, 0, 736, 599, 0, 0, 254, 240, 0, 0, 254, 240,
    254, 240, 709, 477, 0, 0, 692, 535, 0, 588, 240, 588, 240, 588, 285, 0,
    0, 588, 260, 736, 599, 736, 599, 736, 599, 0, 736, 599, 786, 584, 0, 0,
    786, 584, 1064, 946, 656, 375, 656, 375, 656, 375, 608, 473, 0, 0, 608, 473,
    608, 473, 0, 0, 648, 377, 0, 0, 0, 0, 712, 589, 712, 589, 712, 589,
    712, 589, 712, 589, 1089, 767, 676, 523, 676, 623, 496, 623, 496, 623, 496, 0,
];
/// Instrument Sans Regular, characters beyond U+017F, sorted.
#[rustfmt::skip]
const BODY_MORE: [(u32, u16); 24] = [
    (0x0218, 608), (0x0219, 473), (0x021A, 648), (0x021B, 377), (0x2013, 586), (0x2014, 886),
    (0x2018, 255), (0x2019, 255), (0x201A, 248), (0x201C, 409), (0x201D, 409), (0x201E, 398),
    (0x2022, 306), (0x2026, 655), (0x2030, 842), (0x2039, 334), (0x203A, 334), (0x20AC, 701),
    (0x2122, 850), (0x2190, 850), (0x2191, 780), (0x2192, 850), (0x2193, 780), (0x2212, 531),
];

/// Instrument Serif Regular, U+0020 to U+017F; 0 when the font lacks the character.
#[rustfmt::skip]
const TITLE: [u16; 352] = [
    170, 237, 371, 635, 417, 590, 579, 233, 340, 340, 444, 531, 217, 430, 213, 258,
    460, 249, 404, 371, 393, 382, 404, 364, 433, 402, 213, 217, 531, 531, 531, 317,
    660, 457, 478, 480, 530, 453, 408, 521, 546, 249, 249, 496, 413, 665, 540, 540,
    466, 540, 513, 407, 461, 536, 457, 651, 546, 477, 427, 325, 258, 325, 433, 376,
    354, 399, 443, 339, 457, 355, 288, 402, 470, 223, 215, 451, 220, 704, 470, 408,
    444, 442, 318, 308, 259, 454, 393, 597, 385, 401, 353, 318, 252, 318, 531, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    170, 237, 339, 520, 0, 513, 0, 376, 409, 830, 364, 412, 0, 0, 830, 411,
    426, 0, 0, 0, 354, 0, 516, 105, 301, 0, 368, 412, 0, 0, 0, 317,
    457, 457, 457, 457, 457, 457, 778, 480, 453, 453, 453, 453, 249, 249, 249, 249,
    530, 540, 540, 540, 540, 540, 540, 531, 540, 536, 536, 536, 536, 477, 466, 443,
    399, 399, 399, 399, 399, 399, 573, 339, 355, 355, 355, 355, 223, 223, 223, 223,
    404, 470, 408, 408, 408, 408, 408, 531, 408, 454, 454, 454, 454, 401, 444, 401,
    457, 399, 457, 399, 457, 399, 480, 339, 0, 0, 480, 339, 480, 339, 530, 516,
    530, 457, 453, 355, 0, 0, 453, 355, 453, 355, 453, 355, 0, 0, 521, 402,
    521, 402, 521, 402, 0, 0, 546, 470, 0, 0, 249, 223, 0, 0, 249, 223,
    249, 223, 498, 438, 0, 0, 496, 451, 0, 413, 220, 413, 220, 413, 287, 0,
    0, 413, 279, 540, 470, 540, 470, 540, 470, 0, 540, 460, 540, 408, 0, 0,
    540, 408, 753, 639, 513, 318, 513, 318, 513, 318, 407, 308, 0, 0, 407, 308,
    407, 308, 0, 0, 461, 259, 0, 0, 0, 0, 536, 454, 536, 454, 536, 454,
    536, 454, 536, 454, 651, 597, 477, 401, 477, 427, 353, 427, 353, 427, 353, 0,
];
/// Instrument Serif Regular, characters beyond U+017F, sorted.
#[rustfmt::skip]
const TITLE_MORE: [(u32, u16); 20] = [
    (0x0218, 407), (0x0219, 308), (0x021A, 461), (0x021B, 259), (0x2013, 510), (0x2014, 720),
    (0x2018, 166), (0x2019, 166), (0x201A, 166), (0x201C, 316), (0x201D, 316), (0x201E, 316),
    (0x2022, 301), (0x2026, 533), (0x2030, 784), (0x2039, 262), (0x203A, 262), (0x20AC, 495),
    (0x2122, 571), (0x2212, 531),
];

fn lookup(table: &[u16], more: &[(u32, u16)], ch: char) -> Option<u16> {
    let code = u32::from(ch);
    if let Some(i) = code.checked_sub(FIRST)
        && let Some(&w) = table.get(i as usize)
    {
        return (w > 0).then_some(w);
    }
    more.binary_search_by_key(&code, |e| e.0)
        .ok()
        .and_then(|i| more.get(i))
        .map(|e| e.1)
}

/// Advance of `ch`, thousandths of an em; a character the font lacks counts
/// as the `?` (or the space) that `to_pdf` prints for it.
fn advance(font: FontRole, ch: char) -> u16 {
    let (table, more): (&[u16], &[(u32, u16)]) = match font {
        FontRole::Body => (&BODY, &BODY_MORE),
        FontRole::Title => (&TITLE, &TITLE_MORE),
        FontRole::Mono => return MONO,
    };
    lookup(table, more, ch)
        .or_else(|| lookup(table, more, crate::pdf::substitute(ch)))
        .unwrap_or(MONO)
}

/// Width of `text`, mm.
pub fn width_mm(text: &str, font: FontRole, size_pt: f64) -> f64 {
    let units: u64 = text.chars().map(|c| u64::from(advance(font, c))).sum();
    units as f64 / 1000.0 * size_pt / crate::PT_PER_MM
}

#[cfg(test)]
mod tests {
    use super::*;
    use skrifa::MetadataProvider as _;
    use skrifa::instance::{LocationRef, Size};

    #[test]
    fn tables_match_the_fonts() {
        let fonts: [(FontRole, &[u8]); 3] = [
            (
                FontRole::Body,
                include_bytes!("../../ricuci-app/assets/fonts/InstrumentSans-Regular.ttf"),
            ),
            (
                FontRole::Title,
                include_bytes!("../../ricuci-text/fonts/InstrumentSerif-Regular.ttf"),
            ),
            (
                FontRole::Mono,
                include_bytes!("../../ricuci-text/fonts/IBMPlexMono-Regular.ttf"),
            ),
        ];
        for (role, bytes) in fonts {
            let font = skrifa::FontRef::new(bytes).unwrap();
            let map = font.charmap();
            let metrics = font.glyph_metrics(Size::new(1000.0), LocationRef::default());
            let codes = (0x20..0x180).chain(BODY_MORE.iter().map(|e| e.0));
            for ch in codes.filter_map(char::from_u32) {
                let glyph = map
                    .map(ch)
                    .or_else(|| map.map(crate::pdf::substitute(ch)))
                    .unwrap();
                let real = metrics.advance_width(glyph).unwrap();
                assert!(
                    (real - f32::from(advance(role, ch))).abs() < 0.01,
                    "{role:?} {ch:?}"
                );
            }
        }
    }
}
