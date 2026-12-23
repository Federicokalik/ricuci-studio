// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask logo`: the logo of the README in `docs/assets/`, for light and
//! dark backgrounds (ADR 0031).
//!
//! The mark is the icon of Ricuci, the converter of the same author: a rounded
//! tile with a running thread and a cross stitch, here in the colours of
//! Ricuci Studio (accent thread, paper cross, dark ink tile). It is also the
//! favicon of the web build (`web/favicon.svg`). The wordmark «Ricuci Studio»
//! is set in Instrument Serif (OFL) by `ricuci-text` and written as paths, so
//! GitHub shows it without the font.

use std::fmt::Write as _;
use std::path::Path;

use ricuci_geom::{Path as GeomPath, Seg, Vec2};
use ricuci_text::{BuiltinFont, Font, LayoutSpec, TextLayout, layout};

/// The accent of the app (`#E5482D`).
const ACCENT: &str = "#E5482D";
/// `ink` of the light and dark themes of the app.
const INK_LIGHT: &str = "#17150F";
const INK_DARK: &str = "#F1EEE6";
/// Background of the dark theme: the tile of the mark.
const TILE: &str = "#121210";

/// The mark in a 1024-unit square, measured on the icon of Ricuci: the tile
/// (corner radius 176), the thread (width 75, round ends) and the cross (two
/// strokes of width 52).
const MARK: &str = "<rect width=\"1024\" height=\"1024\" rx=\"176\" fill=\"{TILE}\"{EDGE}/>\
<path d=\"{THREAD}\" \
fill=\"none\" stroke=\"{ACCENT}\" stroke-width=\"75\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\
<g stroke=\"{PAPER}\" stroke-width=\"52\" stroke-linecap=\"round\">\
<line x1=\"672\" y1=\"244\" x2=\"798\" y2=\"370\"/><line x1=\"798\" y1=\"244\" x2=\"672\" y2=\"370\"/></g>";

/// The running thread of the mark.
const THREAD: &str = "M119 672C175 605 225 578 270 578C343 578 417 672 490 672C580 672 700 486 830 486C855 486 885 492 905 500";

/// The mark with its colours. On a dark page the tile gets a thin edge, or it
/// would melt into the background.
fn mark(edge: bool) -> String {
    let edge = if edge {
        " stroke=\"#3A3833\" stroke-width=\"24\""
    } else {
        ""
    };
    MARK.replace("{THREAD}", THREAD)
        .replace("{TILE}", TILE)
        .replace("{EDGE}", edge)
        .replace("{ACCENT}", ACCENT)
        .replace("{PAPER}", INK_DARK)
}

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
    for (name, ink) in [
        ("wordmark-light.svg", INK_LIGHT),
        ("wordmark-dark.svg", INK_DARK),
    ] {
        let file = dir.join(name);
        std::fs::write(&file, wordmark_svg(&path, width, ink))
            .map_err(|err| format!("cannot write {}: {err}", file.display()))?;
        println!("logo: {}", file.display());
    }
    let patch = dir.join("logo-patch.svg");
    std::fs::write(&patch, patch_svg())
        .map_err(|err| format!("cannot write {}: {err}", patch.display()))?;
    println!("logo: {}", patch.display());
    let favicon = root.join("web").join("favicon.svg");
    std::fs::write(&favicon, favicon_svg())
        .map_err(|err| format!("cannot write {}: {err}", favicon.display()))?;
    println!("logo: {}", favicon.display());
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
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" role=\"img\" aria-label=\"Ricuci Studio\">\n\
         <!-- SPDX-License-Identifier: AGPL-3.0-or-later. Made by `cargo xtask logo`; the wordmark is set in Instrument Serif (SIL OFL 1.1). -->\n\
         <g transform=\"scale({k})\">{mark}</g>\n\
         <path fill=\"{ink}\" fill-rule=\"nonzero\" d=\"{path}\"/>\n\
         </svg>\n",
        w = num(width),
        h = num(HEIGHT),
        k = HEIGHT / 1024.0,
        mark = mark(ink == INK_DARK),
    )
}

/// The wordmark alone, for a page that shows the mark another way: the
/// README shows it embroidered (`logo-patch.png`).
fn wordmark_svg(path: &str, width: f64, ink: &str) -> String {
    // The text starts at `HEIGHT + 16`; keep 4 units before it.
    let left = HEIGHT + 12.0;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{x} 0 {w} {h}\" width=\"{w}\" height=\"{h}\" role=\"img\" aria-label=\"Ricuci Studio\">\n\
         <!-- SPDX-License-Identifier: AGPL-3.0-or-later. Made by `cargo xtask logo`; the wordmark is set in Instrument Serif (SIL OFL 1.1). -->\n\
         <path fill=\"{ink}\" fill-rule=\"nonzero\" d=\"{path}\"/>\n\
         </svg>\n",
        x = num(left),
        w = num(width - left),
        h = num(HEIGHT),
    )
}

/// The mark as a 60 mm patch to open in Ricuci Studio: a filled tile with a
/// satin border, the thread and the cross as satin columns. Its rendering on
/// denim, in the realistic view, is `logo-patch.png`.
fn patch_svg() -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"60mm\" height=\"60mm\" viewBox=\"0 0 1024 1024\">\n\
         <!-- SPDX-License-Identifier: AGPL-3.0-or-later. Made by `cargo xtask logo`; open it in Ricuci Studio. -->\n\
         <rect x=\"24\" y=\"24\" width=\"976\" height=\"976\" rx=\"160\" fill=\"{TILE}\"/>\n\
         <path d=\"{THREAD}\" fill=\"none\" stroke=\"{ACCENT}\" stroke-width=\"75\" stroke-linecap=\"round\"/>\n\
         <line x1=\"672\" y1=\"244\" x2=\"798\" y2=\"370\" stroke=\"{INK_DARK}\" stroke-width=\"52\" stroke-linecap=\"round\"/>\n\
         <line x1=\"798\" y1=\"244\" x2=\"672\" y2=\"370\" stroke=\"{INK_DARK}\" stroke-width=\"52\" stroke-linecap=\"round\"/>\n\
         <rect x=\"24\" y=\"24\" width=\"976\" height=\"976\" rx=\"160\" fill=\"none\" stroke=\"#3A3833\" stroke-width=\"48\"/>\n\
         </svg>\n"
    )
}

/// The mark alone, for the browser tab.
fn favicon_svg() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- SPDX-License-Identifier: AGPL-3.0-or-later. Made by `cargo xtask logo`. -->\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1024 1024\" width=\"32\" height=\"32\">\n\
         {mark}\n\
         </svg>\n",
        mark = mark(false),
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
        assert!(text.contains(ACCENT) && text.contains(TILE));
        assert!(!favicon_svg().contains('{'));
        assert!(!patch_svg().contains('{') && patch_svg().contains("60mm"));
        assert!(!wordmark_svg(&d, width, INK_DARK).contains("<g"));
    }
}
