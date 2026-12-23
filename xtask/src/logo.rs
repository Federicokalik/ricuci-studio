// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask logo`: the logo of the README in `docs/assets/`, for light and
//! dark backgrounds (ADR 0031).
//!
//! The mark is the red cross stitch of the app icon (`web/favicon.svg`). The
//! wordmark «Ricuci Studio» is set in Instrument Serif (OFL) by `ricuci-text`
//! and written as paths, so GitHub shows it without the font.

use std::fmt::Write as _;
use std::path::Path;

use ricuci_geom::{Path as GeomPath, Seg, Vec2};
use ricuci_text::{BuiltinFont, Font, LayoutSpec, TextLayout, layout};

/// The accent of the app (`#E5482D`).
const ACCENT: &str = "#E5482D";
/// `ink` of the light and dark themes of the app.
const INK_LIGHT: &str = "#17150F";
const INK_DARK: &str = "#F1EEE6";

/// Height of the drawing, in SVG units.
const HEIGHT: f64 = 64.0;
/// Capital height of the wordmark, in SVG units.
const CAP: f64 = 34.0;

/// `cargo xtask logo`.
///
/// # Errors
///
/// A message if the font does not load or a file cannot be written.
pub fn run(root: &Path) -> Result<(), String> {
    let dir = root.join("docs").join("assets");
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    let (path, width) = wordmark()?;
    for (name, ink) in [("logo-light.svg", INK_LIGHT), ("logo-dark.svg", INK_DARK)] {
        let file = dir.join(name);
        std::fs::write(&file, svg(&path, width, ink))
            .map_err(|err| format!("cannot write {}: {err}", file.display()))?;
        println!("logo: {}", file.display());
    }
    Ok(())
}

/// The wordmark as one SVG path (`d`), already placed after the mark, and the
/// width of the whole drawing.
fn wordmark() -> Result<(String, f64), String> {
    let font = Font::builtin(BuiltinFont::InstrumentSerif)
        .map_err(|err| format!("cannot load Instrument Serif: {err:?}"))?;
    let spec = LayoutSpec {
        text: "Ricuci Studio".to_owned(),
        height_mm: CAP,
        spacing_mm: 0.0,
        kerning: true,
        layout: TextLayout::Line { curvature: 0.0 },
    };
    let laid = layout(&font, &spec).map_err(|err| format!("cannot lay out: {err:?}"))?;
    let rings: Vec<&GeomPath> = laid.glyphs.iter().flat_map(|g| g.rings.iter()).collect();
    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    for ring in &rings {
        for p in points(ring) {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
        }
    }
    if !min_x.is_finite() {
        return Err("the wordmark has no outline".into());
    }
    // The text starts after the mark and a gap; the baseline sits so that the
    // capitals are centred on the mark.
    let left = HEIGHT + 16.0;
    let baseline = (HEIGHT + CAP) / 2.0;
    let place = |p: Vec2| Vec2::new(p.x - min_x + left, baseline - p.y);
    let mut d = String::new();
    for ring in rings {
        write_ring(&mut d, ring, place);
    }
    Ok((d, left + (max_x - min_x) + 4.0))
}

fn points(path: &GeomPath) -> impl Iterator<Item = Vec2> + '_ {
    std::iter::once(path.start).chain(path.segs.iter().flat_map(|seg| match *seg {
        Seg::Line(end) => vec![end],
        Seg::Cubic(a, b, end) => vec![a, b, end],
    }))
}

fn write_ring(d: &mut String, ring: &GeomPath, place: impl Fn(Vec2) -> Vec2) {
    let s = place(ring.start);
    let _ = write!(d, "M{} {}", num(s.x), num(s.y));
    for seg in &ring.segs {
        match *seg {
            Seg::Line(end) => {
                let e = place(end);
                let _ = write!(d, "L{} {}", num(e.x), num(e.y));
            }
            Seg::Cubic(a, b, end) => {
                let (a, b, e) = (place(a), place(b), place(end));
                let _ = write!(
                    d,
                    "C{} {} {} {} {} {}",
                    num(a.x),
                    num(a.y),
                    num(b.x),
                    num(b.y),
                    num(e.x),
                    num(e.y)
                );
            }
        }
    }
    if ring.closed {
        d.push('Z');
    }
}

/// Two decimals, without trailing zeros.
fn num(v: f64) -> String {
    let text = format!("{v:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

fn svg(path: &str, width: f64, ink: &str) -> String {
    // The cross of the app icon (32 units) scaled to the height of the logo.
    let k = HEIGHT / 32.0;
    let (a, b) = (8.0 * k, 24.0 * k);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" role=\"img\" aria-label=\"Ricuci Studio\">\n\
         <!-- SPDX-License-Identifier: AGPL-3.0-or-later. Made by `cargo xtask logo`; the wordmark is set in Instrument Serif (SIL OFL 1.1). -->\n\
         <g stroke=\"{ACCENT}\" stroke-width=\"{sw}\" stroke-linecap=\"round\">\
         <line x1=\"{a}\" y1=\"{a}\" x2=\"{b}\" y2=\"{b}\"/><line x1=\"{b}\" y1=\"{a}\" x2=\"{a}\" y2=\"{b}\"/></g>\n\
         <path fill=\"{ink}\" fill-rule=\"nonzero\" d=\"{path}\"/>\n\
         </svg>\n",
        w = num(width),
        h = num(HEIGHT),
        sw = num(4.0 * k),
        a = num(a),
        b = num(b),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(num(12.0), "12");
        assert_eq!(num(1.5), "1.5");
        assert_eq!(num(-0.001), "0");
    }

    #[test]
    fn the_wordmark_is_paths_only() {
        let (d, width) = wordmark().expect("wordmark");
        assert!(d.starts_with('M') && d.contains('Z'));
        assert!(width > HEIGHT * 3.0, "{width}");
        let text = svg(&d, width, INK_LIGHT);
        assert!(!text.contains("<text"));
    }
}
