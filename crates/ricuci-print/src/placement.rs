// SPDX-License-Identifier: AGPL-3.0-or-later

//! The 1:1 placement print (ADR 0024, point 6).
//!
//! Every length on the page is the real one. The printable area is the page
//! less 8 mm; its foot holds the control segment, the captions and the colour
//! sequence, and the rest is the *field* of the design.
//!
//! - One copy: the needle centre is at the centre of the page, 12 mm up.
//! - Four copies: the field in quarters, a needle centre in the middle of
//!   each. A design that does not fit a quarter prints as one copy; a hoop
//!   that does not fit is left out.
//! - A design (or hoop) that leaves the field takes the fewest sheets, each a
//!   window of the field's size, with [`TILE_OVERLAP_MM`] in common. The same
//!   crosses print on both sheets at the corners of the common strip.

use crate::draw::{
    Bounds, INK, MUTED, Run, Style, WHITE, block_color, bounds, circle, clip, contains, line, rect,
    runs, solid, union,
};
use crate::{
    Align, CONTROL_SEGMENT_MM, FontRole, Item, MAX_PAGES, Paper, PathEl, PlacementInput,
    PrintError, Rgb, Sheet, SheetPage, Stroke, TILE_OVERLAP_MM,
};

/// Margin of the printable area.
const MARGIN: f64 = 8.0;
/// Margin of the texts of the foot.
const SIDE: f64 = 15.0;
/// Height of the foot with one row of colours, from the page's edge.
const FOOT: f64 = 39.0;
/// The needle centre is this much above the centre of the page.
const RAISE: f64 = 12.0;
/// Width of a colour of the sequence, and height of a row.
const SWATCH: [f64; 2] = [11.0, 5.5];
/// Most rows of the colour sequence.
const SWATCH_ROWS: usize = 12;
/// Left end of the colour sequence, right of the control segment.
const SWATCH_LEFT: f64 = 80.0;
/// Half a join cross.
const CROSS: f64 = 3.0;

const AXIS: Stroke = Stroke {
    rgb: 0x9A_9C_A1,
    width_mm: 0.25,
    dash_mm: Some([3.0, 1.5]),
};
const HOOP: Stroke = Stroke {
    rgb: 0xC8_86_1F,
    width_mm: 0.35,
    dash_mm: Some([2.0, 1.5]),
};
const NEEDLE: Rgb = 0xE5_48_2D;
const STITCH_GREY: Rgb = 0x8A_8A_8A;

const UP: Style = Style::new(FontRole::Body, 10.0, INK);
const NEEDLE_LABEL: Style = Style::new(FontRole::Mono, 7.5, NEEDLE);
const CONTROL: Style = Style::new(FontRole::Mono, 8.0, INK);
const CAPTION: Style = Style::new(FontRole::Body, 12.0, INK);
const DETAIL: Style = Style::new(FontRole::Mono, 7.5, MUTED);
const ADVICE: Style = Style::new(FontRole::Body, 8.5, INK);

/// What is drawn around the needle centre, mm, y down.
struct Template {
    /// Polylines with their stroke.
    lines: Vec<(Vec<[f64; 2]>, Stroke)>,
    /// Box of the lines.
    design: Option<Bounds>,
    /// The hoop's field.
    hoop: Option<Bounds>,
}

impl Template {
    fn new(input: &PlacementInput, runs: Vec<Run>) -> Result<Self, PrintError> {
        let o = &input.options;
        let lines: Vec<_> = if o.outline_only && !input.outlines.is_empty() {
            input
                .outlines
                .iter()
                .filter(|ring| ring.len() > 1)
                .map(|ring| {
                    let points = ring.iter().chain(ring.first());
                    (points.map(|p| [p[0], -p[1]]).collect(), solid(INK, 0.25))
                })
                .collect()
        } else {
            runs.into_iter()
                .map(|run| {
                    let stroke = if o.outline_only {
                        solid(STITCH_GREY, 0.2)
                    } else {
                        solid(block_color(&input.block_colors, run.block), 0.35)
                    };
                    (run.points, stroke)
                })
                .collect()
        };
        let finite = |p: &[f64; 2]| p[0].is_finite() && p[1].is_finite();
        if !lines.iter().all(|l| l.0.iter().all(finite)) {
            return Err(PrintError::NonFinite);
        }
        let hoop = match input.hoop_mm.filter(|_| o.hoop) {
            Some(size) if !finite(&size) => return Err(PrintError::NonFinite),
            Some([w, h]) if w > 0.0 && h > 0.0 => Some([-w / 2.0, -h / 2.0, w / 2.0, h / 2.0]),
            _ => None,
        };
        Ok(Self {
            design: bounds(lines.iter().flat_map(|l| &l.0)),
            lines,
            hoop,
        })
    }
}

fn shift(b: Bounds, by: [f64; 2]) -> Bounds {
    [b[0] + by[0], b[1] + by[1], b[2] + by[0], b[3] + by[1]]
}

fn fits(field: Bounds, content: Option<Bounds>, centre: [f64; 2]) -> bool {
    content.is_none_or(|b| contains(field, shift(b, centre)))
}

fn inside(window: Bounds, p: [f64; 2]) -> bool {
    contains(window, [p[0], p[1], p[0], p[1]])
}

/// Draws the template with its needle centre at `centre`, within `window`.
fn draw(
    items: &mut Vec<Item>,
    input: &PlacementInput,
    template: &Template,
    centre: [f64; 2],
    window: Bounds,
    tiled: bool,
) {
    let o = &input.options;
    let [cx, cy] = centre;
    if o.axes {
        if cy >= window[1] && cy <= window[3] {
            items.push(line([window[0], cy], [window[2], cy], AXIS));
        }
        if cx >= window[0] && cx <= window[2] {
            items.push(line([cx, window[1]], [cx, window[3]], AXIS));
        }
    }
    if let Some(hoop) = template.hoop {
        let b = shift(hoop, centre);
        if contains(window, b) {
            items.push(rect(
                [b[0], b[1]],
                [b[2] - b[0], b[3] - b[1]],
                None,
                Some(HOOP),
            ));
        } else {
            let ring = [
                [b[0], b[1]],
                [b[2], b[1]],
                [b[2], b[3]],
                [b[0], b[3]],
                [b[0], b[1]],
            ];
            for points in clip(&ring, window) {
                items.push(Item::Polyline {
                    points,
                    stroke: HOOP,
                });
            }
        }
    }
    for (points, stroke) in &template.lines {
        let placed: Vec<_> = points.iter().map(|p| [cx + p[0], cy + p[1]]).collect();
        for points in clip(&placed, window) {
            items.push(Item::Polyline {
                points,
                stroke: *stroke,
            });
        }
    }
    if inside(window, centre) {
        // A white edge keeps the mark readable on dense stitches.
        for (color, extra) in [(WHITE, 0.8), (NEEDLE, 0.0)] {
            let reach = 4.0 + extra / 2.0;
            items.push(Item::Path {
                path: vec![
                    PathEl::MoveTo([cx - reach, cy]),
                    PathEl::LineTo([cx + reach, cy]),
                    PathEl::MoveTo([cx, cy - reach]),
                    PathEl::LineTo([cx, cy + reach]),
                ],
                fill: None,
                stroke: Some(solid(color, 0.5 + extra)),
            });
            items.push(circle(centre, 1.6, None, Some(solid(color, 0.4 + extra))));
        }
        if o.labels {
            let text = input.labels.needle_center.as_str();
            let width = NEEDLE_LABEL.width(text);
            // On the side with room: the centre may be near a sheet's edge.
            let (x, align, room) = if cx + 4.0 + width <= window[2] {
                (cx + 4.0, Align::Left, width)
            } else {
                (cx - 4.0, Align::Right, cx - 4.0 - window[0])
            };
            let text = NEEDLE_LABEL.fit(text, room.max(0.0));
            let width = NEEDLE_LABEL.width(&text);
            let left = if align == Align::Left { x } else { x - width };
            if !text.is_empty() {
                items.push(rect(
                    [left - 0.6, cy - 5.6],
                    [width + 1.2, 3.5],
                    Some(WHITE),
                    None,
                ));
            }
            items.push(NEEDLE_LABEL.text([x, cy - 3.0], align, text));
        }
    }
    if o.labels {
        up_label(items, input, template, centre, window, tiled);
    }
}

/// «▲ ALTO» above the design, or at the top of each sheet when there are
/// several. The app's fonts lack the triangle, so it is a path.
fn up_label(
    items: &mut Vec<Item>,
    input: &PlacementInput,
    template: &Template,
    centre: [f64; 2],
    window: Bounds,
    tiled: bool,
) {
    let label = input.labels.up.trim();
    let (arrow, word) = match label.strip_prefix('▲') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, label),
    };
    if label.is_empty() {
        return;
    }
    let highest = window[1] + 4.5;
    let (x, y) = if tiled {
        (f64::midpoint(window[0], window[2]), highest)
    } else {
        let mut y = centre[1] + template.design.map_or(-8.0, |b| b[1]).min(-8.0) - 4.0;
        // Not across the edge of the hoop.
        if let Some(hoop) = template.hoop {
            let edge = centre[1] + hoop[1];
            if edge > y - 4.5 && edge < y + 2.0 {
                y = edge - 2.0;
            }
        }
        (centre[0], y.max(highest))
    };
    let text = UP.fit(word, window[2] - window[0] - 10.0);
    let lead = if arrow { 4.2 } else { 0.0 };
    let width = lead + UP.width(&text);
    let left = x - width / 2.0;
    // The label sits on the axis: a white ground keeps it readable.
    items.push(rect(
        [left - 1.0, y - 3.4],
        [width + 2.0, 4.6],
        Some(WHITE),
        None,
    ));
    if arrow {
        items.push(Item::Path {
            path: vec![
                PathEl::MoveTo([left, y]),
                PathEl::LineTo([left + 3.0, y]),
                PathEl::LineTo([left + 1.5, y - 2.6]),
                PathEl::Close,
            ],
            fill: Some(INK),
            stroke: None,
        });
    }
    items.push(UP.text([left + lead, y], Align::Left, text));
}

fn swatches_per_row(size: [f64; 2]) -> usize {
    ((size[0] - SIDE - SWATCH_LEFT) / SWATCH[0])
        .floor()
        .max(1.0) as usize
}

fn paper_text(paper: Paper) -> &'static str {
    match paper {
        Paper::A4 => "A4 · 210 × 297 MM",
        Paper::Letter => "LETTER · 216 × 279 MM",
    }
}

/// The foot of a page: control segment, colours, captions, paper.
fn foot(
    items: &mut Vec<Item>,
    input: &PlacementInput,
    size: [f64; 2],
    colors: &[(usize, Rgb)],
    page: Option<(usize, usize)>,
) {
    let [w, h] = size;
    let l = &input.labels;
    let right = w - SIDE;
    let base = h - 26.0;
    if input.options.ruler {
        let (a, b) = (SIDE, SIDE + CONTROL_SEGMENT_MM);
        let ink = solid(INK, 0.35);
        // The segment alone in its path, so that its length can be read
        // back from the file; the ticks are separate.
        items.push(line([a, base], [b, base], ink));
        for i in 0..=5 {
            let x = a + 10.0 * f64::from(i);
            let tick = if i == 0 || i == 5 { 2.0 } else { 1.0 };
            items.push(line([x, base - tick], [x, base + tick], ink));
        }
        let text = CONTROL.fit(&l.control, SWATCH_LEFT - SIDE);
        items.push(CONTROL.text([f64::midpoint(a, b), base - 3.2], Align::Center, text));
    }
    let per_row = swatches_per_row(size);
    let rows = colors.len().div_ceil(per_row);
    for (i, (block, rgb)) in colors.iter().enumerate() {
        let x = SWATCH_LEFT + SWATCH[0] * (i % per_row) as f64;
        let y = base - SWATCH[1] * (rows - 1 - i / per_row) as f64;
        items.push(rect(
            [x, y - 3.0],
            [4.0, 4.0],
            Some(*rgb),
            Some(solid(INK, 0.15)),
        ));
        let number = format!("{:02}", block + 1);
        items.push(DETAIL.text([x + 4.8, y], Align::Left, number));
    }
    // Right column: advice, paper, sheet number.
    let half = (w - 2.0 * SIDE) / 2.0;
    let mut column = 0.0f64;
    let paper = l
        .paper_line
        .replace("{paper}", paper_text(input.options.paper));
    let number = page.map(|(n, count)| {
        l.page
            .replace("{page}", &n.to_string())
            .replace("{pages}", &count.to_string())
    });
    for (style, text, y) in [
        (ADVICE, l.print_at_100.as_str(), h - 19.0),
        (DETAIL, paper.as_str(), h - 15.0),
        (DETAIL, number.as_deref().unwrap_or_default(), h - 11.0),
    ] {
        let text = style.fit(text, half);
        column = column.max(style.width(&text));
        if !text.is_empty() {
            items.push(style.text([right, y], Align::Right, text));
        }
    }
    if input.options.labels {
        let room = w - 2.0 * SIDE - column - 6.0;
        for (style, text, y) in [
            (CAPTION, &input.caption[0], h - 16.0),
            (DETAIL, &input.caption[1], h - 11.0),
        ] {
            let text = style.fit(text, room);
            items.push(style.text([SIDE, y], Align::Left, text));
        }
    }
}

/// Windows of `step + overlap` that cover `from..to`: how many, and where
/// the first starts so that they are centred on it.
fn windows(from: f64, to: f64, window: f64) -> (f64, f64) {
    let step = window - TILE_OVERLAP_MM;
    let count = ((to - from - TILE_OVERLAP_MM - 1e-6) / step)
        .ceil()
        .max(1.0);
    let total = count * step + TILE_OVERLAP_MM;
    (count, f64::midpoint(from, to) - total / 2.0)
}

/// Crosses at the corners of the strips that this sheet shares with its
/// neighbours, given which sides have one: left, top, right, bottom.
fn join_marks(items: &mut Vec<Item>, field: Bounds, sides: [bool; 4]) {
    let [x0, y0, x1, y1] = field;
    let t = TILE_OVERLAP_MM;
    let mut marks: Vec<[f64; 2]> = Vec::new();
    for (side, corners) in sides.into_iter().zip([
        [[x0, y0], [x0 + t, y0], [x0, y1], [x0 + t, y1]],
        [[x0, y0], [x0, y0 + t], [x1, y0], [x1, y0 + t]],
        [[x1 - t, y0], [x1, y0], [x1 - t, y1], [x1, y1]],
        [[x0, y1 - t], [x0, y1], [x1, y1 - t], [x1, y1]],
    ]) {
        for corner in corners {
            if side && !marks.contains(&corner) {
                marks.push(corner);
            }
        }
    }
    for [x, y] in marks {
        items.push(Item::Path {
            path: vec![
                PathEl::MoveTo([x - CROSS, y]),
                PathEl::LineTo([x + CROSS, y]),
                PathEl::MoveTo([x, y - CROSS]),
                PathEl::LineTo([x, y + CROSS]),
            ],
            fill: None,
            stroke: Some(solid(INK, 0.2)),
        });
    }
}

/// See [`crate::placement_sheet`].
pub fn layout(input: &PlacementInput) -> Result<Sheet, PrintError> {
    let size = input.options.paper.size_mm();
    let runs = runs(&input.design)?;
    let mut colors: Vec<(usize, Rgb)> = Vec::new();
    if input.options.colors {
        for run in &runs {
            if colors.last().is_none_or(|c| c.0 != run.block) {
                colors.push((run.block, block_color(&input.block_colors, run.block)));
            }
        }
        colors.truncate(swatches_per_row(size) * SWATCH_ROWS);
    }
    let rows = colors.len().div_ceil(swatches_per_row(size)).max(1);
    let foot_height = FOOT + SWATCH[1] * (rows - 1) as f64;
    let field = [MARGIN, MARGIN, size[0] - MARGIN, size[1] - foot_height];

    let mut template = Template::new(input, runs)?;
    let mut pages: Vec<Vec<Item>> = Vec::new();

    let middle = [
        f64::midpoint(field[0], field[2]),
        f64::midpoint(field[1], field[3]),
    ];
    let quarters = [
        [field[0], field[1], middle[0], middle[1]],
        [middle[0], field[1], field[2], middle[1]],
        [field[0], middle[1], middle[0], field[3]],
        [middle[0], middle[1], field[2], field[3]],
    ]
    .map(|q| [q[0] + 1.0, q[1] + 1.0, q[2] - 1.0, q[3] - 1.0]);
    let centre_of = |q: Bounds| [f64::midpoint(q[0], q[2]), f64::midpoint(q[1], q[3])];
    let single = [size[0] / 2.0, size[1] / 2.0 - RAISE];
    let content = union(template.design, template.hoop);

    if input.options.copies == 4 && fits(quarters[0], template.design, centre_of(quarters[0])) {
        if !fits(quarters[0], template.hoop, centre_of(quarters[0])) {
            template.hoop = None;
        }
        let mut items = Vec::new();
        for quarter in quarters {
            draw(
                &mut items,
                input,
                &template,
                centre_of(quarter),
                quarter,
                false,
            );
        }
        pages.push(items);
    } else if let Some(content) = content.filter(|_| !fits(field, content, single)) {
        let (columns, left) = windows(content[0], content[2], field[2] - field[0]);
        let (rows, top) = windows(content[1], content[3], field[3] - field[1]);
        // Compared as `f64`: the counts of a huge content do not fit an
        // integer.
        if columns * rows > MAX_PAGES as f64 {
            return Err(PrintError::TooManyPages);
        }
        let (columns, rows) = (columns as usize, rows as usize);
        for row in 0..rows {
            for column in 0..columns {
                let step = |window: f64, i: usize| (window - TILE_OVERLAP_MM) * i as f64;
                let centre = [
                    field[0] - left - step(field[2] - field[0], column),
                    field[1] - top - step(field[3] - field[1], row),
                ];
                let mut items = Vec::new();
                let tiled = columns * rows > 1;
                draw(&mut items, input, &template, centre, field, tiled);
                let sides = [column > 0, row > 0, column + 1 < columns, row + 1 < rows];
                join_marks(&mut items, field, sides);
                pages.push(items);
            }
        }
    } else {
        let mut items = Vec::new();
        draw(&mut items, input, &template, single, field, false);
        pages.push(items);
    }

    let count = pages.len();
    Ok(Sheet {
        title: input.caption[0].clone(),
        pages: pages
            .into_iter()
            .enumerate()
            .map(|(i, mut items)| {
                let number = (count > 1).then_some((i + 1, count));
                foot(&mut items, input, size, &colors, number);
                SheetPage {
                    size_mm: size,
                    items,
                }
            })
            .collect(),
    })
}
