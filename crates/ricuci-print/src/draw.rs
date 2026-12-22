// SPDX-License-Identifier: AGPL-3.0-or-later

//! What both layouts share: colours, item builders, text fitting, and the
//! stitches of a machine design as polylines.

use ricuci_doc::machine::{Command, MachineDesign};

use crate::metrics::width_mm;
use crate::{Align, FontRole, Item, PathEl, PrintError, Rgb, Stroke};

/// Main text.
pub const INK: Rgb = 0x17_15_0F;
/// Labels and secondary text.
pub const MUTED: Rgb = 0x5A_57_4F;
/// Panels.
pub const PANEL: Rgb = 0xF4_F1_EA;
/// Hairlines.
pub const RULE: Rgb = 0xD5_D0_C4;
/// Paper.
pub const WHITE: Rgb = 0xFF_FF_FF;

/// A solid stroke.
pub const fn solid(rgb: Rgb, width_mm: f64) -> Stroke {
    Stroke {
        rgb,
        width_mm,
        dash_mm: None,
    }
}

/// A stroked segment.
pub fn line(a: [f64; 2], b: [f64; 2], stroke: Stroke) -> Item {
    Item::Path {
        path: vec![PathEl::MoveTo(a), PathEl::LineTo(b)],
        fill: None,
        stroke: Some(stroke),
    }
}

/// An axis-aligned rectangle.
pub fn rect(min: [f64; 2], size: [f64; 2], fill: Option<Rgb>, stroke: Option<Stroke>) -> Item {
    let max = [min[0] + size[0], min[1] + size[1]];
    Item::Path {
        path: vec![
            PathEl::MoveTo(min),
            PathEl::LineTo([max[0], min[1]]),
            PathEl::LineTo(max),
            PathEl::LineTo([min[0], max[1]]),
            PathEl::Close,
        ],
        fill,
        stroke,
    }
}

/// A circle, as four cubics.
pub fn circle(c: [f64; 2], r: f64, fill: Option<Rgb>, stroke: Option<Stroke>) -> Item {
    let k = r * 0.552_284_75;
    let p = |x: f64, y: f64| [c[0] + x, c[1] + y];
    Item::Path {
        path: vec![
            PathEl::MoveTo(p(r, 0.0)),
            PathEl::CubicTo(p(r, k), p(k, r), p(0.0, r)),
            PathEl::CubicTo(p(-k, r), p(-r, k), p(-r, 0.0)),
            PathEl::CubicTo(p(-r, -k), p(-k, -r), p(0.0, -r)),
            PathEl::CubicTo(p(k, -r), p(r, -k), p(r, 0.0)),
            PathEl::Close,
        ],
        fill,
        stroke,
    }
}

/// Font, size and colour of a text.
#[derive(Clone, Copy)]
pub struct Style {
    pub font: FontRole,
    pub size_pt: f64,
    pub rgb: Rgb,
}

impl Style {
    pub const fn new(font: FontRole, size_pt: f64, rgb: Rgb) -> Self {
        Self { font, size_pt, rgb }
    }

    pub fn width(self, text: &str) -> f64 {
        width_mm(text, self.font, self.size_pt)
    }

    pub fn text(self, at: [f64; 2], align: Align, text: impl Into<String>) -> Item {
        Item::Text {
            at,
            size_pt: self.size_pt,
            font: self.font,
            rgb: self.rgb,
            align,
            text: text.into(),
        }
    }

    /// `text` on one line of at most `max` mm, cut with «…» when longer.
    pub fn fit(self, text: &str, max: f64) -> String {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.width(&text) <= max {
            return text;
        }
        let room = max - self.width("…");
        let mut out = String::new();
        let mut used = 0.0;
        let mut buffer = [0u8; 4];
        for ch in text.chars() {
            used += self.width(ch.encode_utf8(&mut buffer));
            if used > room {
                break;
            }
            out.push(ch);
        }
        out.truncate(out.trim_end().len());
        out.push('…');
        out
    }

    /// `text` on lines of at most `max` mm, broken between words; a word
    /// longer than a line breaks where it must. Line breaks stay.
    pub fn wrap(self, text: &str, max: f64) -> Vec<String> {
        let space = self.width(" ");
        let mut lines = Vec::new();
        for paragraph in text.trim_end().lines() {
            let mut line = String::new();
            let mut used = 0.0;
            for word in paragraph.split_whitespace() {
                let width = self.width(word);
                if !line.is_empty() {
                    if used + space + width <= max {
                        line.push(' ');
                        line.push_str(word);
                        used += space + width;
                        continue;
                    }
                    lines.push(std::mem::take(&mut line));
                }
                if width <= max {
                    line.push_str(word);
                    used = width;
                    continue;
                }
                used = 0.0;
                let mut buffer = [0u8; 4];
                for ch in word.chars() {
                    let w = self.width(ch.encode_utf8(&mut buffer));
                    if used + w > max && !line.is_empty() {
                        lines.push(std::mem::take(&mut line));
                        used = 0.0;
                    }
                    line.push(ch);
                    used += w;
                }
            }
            lines.push(line);
        }
        lines
    }
}

/// An integer with `.` between the thousands, as the app shows it.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

/// A box `[min_x, min_y, max_x, max_y]`.
pub type Bounds = [f64; 4];

/// The box around `points`.
pub fn bounds<'a>(points: impl IntoIterator<Item = &'a [f64; 2]>) -> Option<Bounds> {
    points.into_iter().fold(None, |b, [x, y]| {
        Some(b.map_or([*x, *y, *x, *y], |[x0, y0, x1, y1]: Bounds| {
            [x0.min(*x), y0.min(*y), x1.max(*x), y1.max(*y)]
        }))
    })
}

/// The box around both.
pub fn union(a: Option<Bounds>, b: Option<Bounds>) -> Option<Bounds> {
    match (a, b) {
        (Some(a), Some(b)) => Some([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]),
        (a, b) => a.or(b),
    }
}

/// Connected stitches of one colour block.
pub struct Run {
    /// Index of the colour block.
    pub block: usize,
    /// Needle points, mm from the origin of the design, y down.
    pub points: Vec<[f64; 2]>,
}

/// The visible thread of `design`: a segment joins two consecutive stitches,
/// as in the app's canvas; a jump, a trim, a stop or a colour change starts a
/// new run.
///
/// # Errors
///
/// [`PrintError::NonFinite`] for a coordinate that is not finite.
pub fn runs(design: &MachineDesign) -> Result<Vec<Run>, PrintError> {
    let mut out: Vec<Run> = Vec::new();
    let mut block = 0;
    let mut points = Vec::new();
    for record in &design.records {
        if !(record.x.is_finite() && record.y.is_finite()) {
            return Err(PrintError::NonFinite);
        }
        if record.command == Command::Stitch {
            points.push([record.x / 10.0, record.y / 10.0]);
            continue;
        }
        if points.len() > 1 {
            out.push(Run {
                block,
                points: std::mem::take(&mut points),
            });
        }
        points.clear();
        if record.command == Command::ColorChange {
            block += 1;
        }
    }
    if points.len() > 1 {
        out.push(Run { block, points });
    }
    Ok(out)
}

/// Colour of a block, from `colors` or from the fallback palette.
pub fn block_color(colors: &[Rgb], block: usize) -> Rgb {
    colors
        .get(block)
        .copied()
        .unwrap_or_else(|| ricuci_doc::FALLBACK_PALETTE[block % ricuci_doc::FALLBACK_PALETTE.len()])
}

/// The part of the segment `a`–`b` inside `window` (Liang–Barsky).
fn clip_segment(a: [f64; 2], b: [f64; 2], window: Bounds) -> Option<[[f64; 2]; 2]> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for axis in 0..2 {
        for (delta, gap) in [
            (-d[axis], a[axis] - window[axis]),
            (d[axis], window[axis + 2] - a[axis]),
        ] {
            if delta == 0.0 {
                if gap < 0.0 {
                    return None;
                }
            } else if delta < 0.0 {
                t0 = t0.max(gap / delta);
            } else {
                t1 = t1.min(gap / delta);
            }
        }
    }
    let at = |t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
    (t0 < t1).then(|| {
        [
            if t0 > 0.0 { at(t0) } else { a },
            if t1 < 1.0 { at(t1) } else { b },
        ]
    })
}

/// Whether `inner` lies in `outer`, with a tolerance far below the printer's.
pub fn contains(outer: Bounds, inner: Bounds) -> bool {
    const EPS: f64 = 1e-6;
    inner[0] >= outer[0] - EPS
        && inner[1] >= outer[1] - EPS
        && inner[2] <= outer[2] + EPS
        && inner[3] <= outer[3] + EPS
}

/// The pieces of the polyline `points` inside `window`.
pub fn clip(points: &[[f64; 2]], window: Bounds) -> Vec<Vec<[f64; 2]>> {
    match bounds(points) {
        None => return Vec::new(),
        Some(b) if contains(window, b) => return vec![points.to_vec()],
        Some(_) => {}
    }
    let mut out: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut connected = false;
    for pair in points.windows(2) {
        let Some([a, b]) = clip_segment(pair[0], pair[1], window) else {
            connected = false;
            continue;
        };
        match out.last_mut() {
            Some(piece) if connected && a == pair[0] => piece.push(b),
            _ => out.push(vec![a, b]),
        }
        connected = b == pair[1];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::machine::Record;

    const BODY: Style = Style::new(FontRole::Body, 10.0, INK);

    #[test]
    fn wrap_keeps_every_word_and_the_width() {
        let text = "Intelaia al centro, segno a 65 mm dal bordo.\n\nTaglia i salti. \
                    Unaparolalunghissimasenzaspazichenonentrainunarigadaquarantamillimetri";
        let lines = BODY.wrap(text, 40.0);
        assert!(lines.iter().all(|l| BODY.width(l) <= 40.0), "{lines:?}");
        assert!(lines.iter().any(String::is_empty), "the empty line stays");
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        assert_eq!(squash(&lines.concat()), squash(text));
    }

    #[test]
    fn fit_cuts_with_an_ellipsis() {
        assert_eq!(BODY.fit("Rosa\tantico", 80.0), "Rosa antico");
        let cut = BODY.fit(&"rosa ".repeat(40), 30.0);
        assert!(cut.ends_with('…') && BODY.width(&cut) <= 30.0, "{cut}");
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(864), "864");
        assert_eq!(grouped(11_864), "11.864");
        assert_eq!(grouped(1_234_567), "1.234.567");
    }

    #[test]
    fn runs_break_at_jumps_and_colours() {
        use Command::{ColorChange, Jump, Stitch};
        let records = [
            (0.0, Stitch),
            (10.0, Stitch),
            (50.0, Jump),
            (50.0, Stitch),
            (60.0, Stitch),
            (60.0, ColorChange),
            (60.0, Stitch),
            (70.0, Stitch),
        ];
        let design = MachineDesign {
            records: records
                .iter()
                .map(|&(x, c)| Record::new(x, 0.0, c))
                .collect(),
            ..MachineDesign::default()
        };
        let runs = runs(&design).unwrap();
        let shape: Vec<_> = runs.iter().map(|r| (r.block, r.points.len())).collect();
        assert_eq!(shape, [(0, 2), (0, 2), (1, 2)]);
        assert_eq!(runs[1].points, [[5.0, 0.0], [6.0, 0.0]]);
    }

    #[test]
    fn clip_cuts_at_the_window() {
        let window = [0.0, 0.0, 10.0, 10.0];
        let zigzag = [
            [-5.0, 5.0],
            [5.0, 5.0],
            [15.0, 5.0],
            [15.0, 8.0],
            [5.0, 8.0],
        ];
        assert_eq!(
            clip(&zigzag, window),
            [
                vec![[0.0, 5.0], [5.0, 5.0], [10.0, 5.0]],
                vec![[10.0, 8.0], [5.0, 8.0]]
            ]
        );
        assert!(clip(&[[20.0, 0.0], [20.0, 9.0]], window).is_empty());
    }
}
