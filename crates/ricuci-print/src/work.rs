// SPDX-License-Identifier: AGPL-3.0-or-later

//! The work sheet (ADR 0024, point 5).
//!
//! Portrait page, 14 mm margins. The head, the title and the specs stand
//! beside the thumbnail; the thread table, the notes and the parts follow, on
//! as many pages as they need.

use ricuci_doc::MachineDesign;

use crate::draw::{
    INK, MUTED, PANEL, RULE, Style, block_color, bounds, circle, grouped, line, rect, runs, solid,
};
use crate::{
    Align, FontRole, Item, MAX_PAGES, PartSection, PrintError, Rgb, Sheet, SheetPage, ThreadRow,
    WorkSheetInput,
};

const MARGIN: f64 = 14.0;
/// Space kept for the page number above the bottom margin.
const FOOTER: f64 = 6.0;
/// Side of the thumbnail of the design.
const THUMB: f64 = 60.0;
/// Side of the thumbnail of a part.
const PART_THUMB: f64 = 46.0;
/// Space between a thumbnail and the text beside it.
const GUTTER: f64 = 8.0;
/// Space between two sections.
const SECTION: f64 = 8.0;
/// Line spacing of running text.
const LEADING: f64 = 5.0;
/// Height of a row of the thread table.
const ROW: f64 = 7.0;
/// Inner margin of the notes panel.
const PAD: f64 = 4.0;
/// Most lines of the value of a spec.
const SPEC_LINES: usize = 4;

const LABEL: Style = Style::new(FontRole::Mono, 7.0, MUTED);
const VALUE: Style = Style::new(FontRole::Body, 10.0, INK);
const DATA: Style = Style::new(FontRole::Mono, 9.0, INK);
const SUBTITLE: Style = Style::new(FontRole::Mono, 8.5, MUTED);
const HEADING: Style = Style::new(FontRole::Title, 16.0, INK);

/// Pages filled from top to bottom.
struct Flow {
    size: [f64; 2],
    done: Vec<SheetPage>,
    items: Vec<Item>,
    y: f64,
}

impl Flow {
    fn new(size: [f64; 2]) -> Self {
        Self {
            size,
            done: Vec::new(),
            items: Vec::new(),
            y: MARGIN,
        }
    }

    /// Width between the margins.
    fn width(&self) -> f64 {
        self.size[0] - 2.0 * MARGIN
    }

    fn right(&self) -> f64 {
        self.size[0] - MARGIN
    }

    /// Lowest y of the content.
    fn bottom(&self) -> f64 {
        self.size[1] - MARGIN - FOOTER
    }

    fn close_page(&mut self) {
        self.done.push(SheetPage {
            size_mm: self.size,
            items: std::mem::take(&mut self.items),
        });
        self.y = MARGIN;
    }

    fn break_page(&mut self) -> Result<(), PrintError> {
        self.close_page();
        // The page that starts now counts too.
        if self.done.len() >= MAX_PAGES {
            return Err(PrintError::TooManyPages);
        }
        Ok(())
    }

    /// Goes to a new page unless `height` fits below.
    fn need(&mut self, height: f64) -> Result<bool, PrintError> {
        if self.y + height <= self.bottom() || self.y <= MARGIN {
            return Ok(false);
        }
        self.break_page()?;
        Ok(true)
    }

    fn finish(mut self, title: &str, footer: &str) -> Sheet {
        self.close_page();
        let pages = self.done.len();
        for (i, page) in self.done.iter_mut().enumerate() {
            let text = footer
                .replace("{page}", &(i + 1).to_string())
                .replace("{pages}", &pages.to_string());
            let at = [self.size[0] - MARGIN, self.size[1] - MARGIN];
            let text = LABEL.fit(&text, self.size[0] - 2.0 * MARGIN);
            page.items.push(LABEL.text(at, Align::Right, text));
        }
        Sheet {
            title: title.to_owned(),
            pages: self.done,
        }
    }
}

/// The stitches of `design` in a square panel, as large as they fit.
fn thumbnail(
    items: &mut Vec<Item>,
    design: &MachineDesign,
    colors: &[Rgb],
    min: [f64; 2],
    side: f64,
) -> Result<(), PrintError> {
    items.push(rect(min, [side, side], Some(PANEL), None));
    let runs = runs(design)?;
    let Some([x0, y0, x1, y1]) = bounds(runs.iter().flat_map(|r| &r.points)) else {
        return Ok(());
    };
    let extent = (x1 - x0).max(y1 - y0);
    let room = side - 2.0 * PAD;
    let scale = if extent > 0.0 { room / extent } else { 1.0 };
    let middle = [f64::midpoint(x0, x1), f64::midpoint(y0, y1)];
    let centre = [min[0] + side / 2.0, min[1] + side / 2.0];
    let width = (0.4 * scale).clamp(0.08, 0.4);
    for run in runs {
        items.push(Item::Polyline {
            points: run
                .points
                .iter()
                .map(|p| {
                    [
                        centre[0] + (p[0] - middle[0]) * scale,
                        centre[1] + (p[1] - middle[1]) * scale,
                    ]
                })
                .collect(),
            stroke: solid(block_color(colors, run.block), width),
        });
    }
    Ok(())
}

fn header(flow: &mut Flow, input: &WorkSheetInput) -> Result<(), PrintError> {
    let column = flow.width() - THUMB - GUTTER;
    let min = [flow.right() - THUMB, MARGIN];
    thumbnail(
        &mut flow.items,
        &input.design,
        &input.block_colors,
        min,
        THUMB,
    )?;
    let head = LABEL.fit(&input.labels.head.to_uppercase(), column);
    flow.items
        .push(LABEL.text([MARGIN, MARGIN + 2.5], Align::Left, head));
    let title = [28.0, 23.0, 18.0]
        .map(|size| Style::new(FontRole::Title, size, INK))
        .into_iter()
        .find(|s| s.width(&input.name) <= column)
        .unwrap_or(Style::new(FontRole::Title, 18.0, INK));
    flow.items.push(title.text(
        [MARGIN, MARGIN + 13.5],
        Align::Left,
        title.fit(&input.name, column),
    ));
    flow.items.push(SUBTITLE.text(
        [MARGIN, MARGIN + 19.5],
        Align::Left,
        SUBTITLE.fit(&input.subtitle, column),
    ));
    flow.y = MARGIN + 28.0;
    specs(flow, &input.specs, column)?;
    // On the first page the thumbnail may end lower than the specs.
    if flow.done.is_empty() {
        flow.y = flow.y.max(MARGIN + THUMB);
    }
    flow.y += SECTION;
    Ok(())
}

/// The label and value pairs, two per row.
fn specs(flow: &mut Flow, specs: &[(String, String)], width: f64) -> Result<(), PrintError> {
    let gap = 5.0;
    let column = (width - gap) / 2.0;
    for row in specs.chunks(2) {
        let cells: Vec<(String, Vec<String>)> = row
            .iter()
            .map(|(label, value)| {
                let mut lines = VALUE.wrap(value, column);
                if lines.len() > SPEC_LINES {
                    let rest = lines.split_off(SPEC_LINES - 1).join(" ");
                    lines.push(VALUE.fit(&rest, column));
                }
                (LABEL.fit(&label.to_uppercase(), column), lines)
            })
            .collect();
        let lines = cells.iter().map(|c| c.1.len()).max().unwrap_or(1).max(1);
        let height = 5.0 + 4.5 * lines as f64;
        flow.need(height)?;
        for (i, (label, lines)) in cells.into_iter().enumerate() {
            let x = MARGIN + (column + gap) * i as f64;
            flow.items
                .push(LABEL.text([x, flow.y + 2.5], Align::Left, label));
            for (k, text) in lines.into_iter().enumerate() {
                let y = flow.y + 7.0 + 4.5 * k as f64;
                flow.items.push(VALUE.text([x, y], Align::Left, text));
            }
        }
        flow.y += height;
    }
    Ok(())
}

/// Left edge of the name and of the code, right edge of stitches and metres.
fn columns(flow: &Flow) -> [f64; 4] {
    let right = flow.right();
    [MARGIN + 11.0, right - 82.0, right - 22.0, right]
}

fn table_head(flow: &mut Flow, input: &WorkSheetInput) {
    let [name, code, stitches, meters] = columns(flow);
    let l = &input.labels;
    let y = flow.y + 3.5;
    for (x, align, text, max) in [
        (MARGIN, Align::Left, &l.number, 9.0),
        (name, Align::Left, &l.thread, code - name - 2.0),
        (code, Align::Left, &l.code, 34.0),
        (stitches, Align::Right, &l.stitches, 22.0),
        (meters, Align::Right, &l.meters, 20.0),
    ] {
        let text = LABEL.fit(&text.to_uppercase(), max);
        flow.items.push(LABEL.text([x, y], align, text));
    }
    let y = flow.y + 5.5;
    flow.items
        .push(line([MARGIN, y], [flow.right(), y], solid(INK, 0.3)));
    flow.y += 5.5;
}

fn table_row(flow: &mut Flow, n: usize, row: &ThreadRow) -> Result<(), PrintError> {
    if !row.meters.is_finite() {
        return Err(PrintError::NonFinite);
    }
    let [name, code, stitches, meters] = columns(flow);
    let y = flow.y + 4.6;
    let dot = [name + 1.8, flow.y + ROW / 2.0];
    let items = &mut flow.items;
    items.push(DATA.text([MARGIN, y], Align::Left, format!("{n:02}")));
    items.push(circle(
        dot,
        1.8,
        Some(row.rgb),
        // A light thread needs an edge on white paper.
        Some(solid(MUTED, 0.12)),
    ));
    let text = VALUE.fit(&row.name, code - name - 8.0);
    items.push(VALUE.text([name + 6.0, y], Align::Left, text));
    items.push(DATA.text([code, y], Align::Left, DATA.fit(&row.code, 34.0)));
    items.push(DATA.text([stitches, y], Align::Right, grouped(row.stitches)));
    let text = DATA.fit(&format!("{:.1}", row.meters).replace('.', ","), 20.0);
    items.push(DATA.text([meters, y], Align::Right, text));
    let y = flow.y + ROW;
    let right = flow.right();
    flow.items
        .push(line([MARGIN, y], [right, y], solid(RULE, 0.15)));
    flow.y = y;
    Ok(())
}

fn threads(flow: &mut Flow, input: &WorkSheetInput) -> Result<(), PrintError> {
    if input.threads.is_empty() {
        return Ok(());
    }
    flow.need(5.5 + ROW)?;
    table_head(flow, input);
    for (i, row) in input.threads.iter().enumerate() {
        if flow.need(ROW)? {
            table_head(flow, input);
        }
        table_row(flow, i + 1, row)?;
    }
    flow.y += SECTION;
    Ok(())
}

fn notes(flow: &mut Flow, input: &WorkSheetInput) -> Result<(), PrintError> {
    if input.notes.trim().is_empty() {
        return Ok(());
    }
    let width = flow.width();
    let lines = VALUE.wrap(&input.notes, width - 2.0 * PAD);
    let mut rest = lines.as_slice();
    let mut head = 5.0;
    while !rest.is_empty() {
        // The heading never stands alone at the foot of a page.
        flow.need(2.0 * PAD + head + LEADING * rest.len().min(2) as f64)?;
        let room = flow.bottom() - flow.y - 2.0 * PAD - head;
        let count = ((room / LEADING).floor().max(1.0) as usize).min(rest.len());
        let (now, later) = rest.split_at(count);
        let height = 2.0 * PAD + head + LEADING * count as f64;
        flow.items
            .push(rect([MARGIN, flow.y], [width, height], Some(PANEL), None));
        let x = MARGIN + PAD;
        if head > 0.0 {
            let text = LABEL.fit(&input.labels.notes, width - 2.0 * PAD);
            flow.items
                .push(LABEL.text([x, flow.y + PAD + 2.0], Align::Left, text));
        }
        for (k, text) in now.iter().enumerate() {
            let y = flow.y + PAD + head + 3.6 + LEADING * k as f64;
            flow.items
                .push(VALUE.text([x, y], Align::Left, text.as_str()));
        }
        flow.y += height;
        head = 0.0;
        rest = later;
    }
    flow.y += SECTION;
    Ok(())
}

fn part(
    flow: &mut Flow,
    input: &WorkSheetInput,
    index: usize,
    part: &PartSection,
) -> Result<(), PrintError> {
    let head = 9.0;
    flow.need(head + PART_THUMB)?;
    let text = input
        .labels
        .part
        .replace("{n}", &(index + 1).to_string())
        .replace("{count}", &input.parts.len().to_string());
    let text = HEADING.fit(&text, flow.width());
    flow.items
        .push(HEADING.text([MARGIN, flow.y + 5.0], Align::Left, text));
    let top = flow.y + head;
    thumbnail(
        &mut flow.items,
        &part.design,
        &input.block_colors,
        [MARGIN, top],
        PART_THUMB,
    )?;
    let x = MARGIN + PART_THUMB + GUTTER;
    let page = flow.done.len();
    flow.y = top;
    for text in VALUE.wrap(&part.instruction, flow.right() - x) {
        flow.need(LEADING)?;
        flow.items
            .push(VALUE.text([x, flow.y + 3.6], Align::Left, text));
        flow.y += LEADING;
    }
    if flow.done.len() == page {
        flow.y = flow.y.max(top + PART_THUMB);
    }
    flow.y += SECTION;
    Ok(())
}

/// See [`crate::work_sheet`].
pub fn layout(input: &WorkSheetInput) -> Result<Sheet, PrintError> {
    let mut flow = Flow::new(input.paper.size_mm());
    header(&mut flow, input)?;
    threads(&mut flow, input)?;
    notes(&mut flow, input)?;
    for (i, section) in input.parts.iter().enumerate() {
        part(&mut flow, input, i, section)?;
    }
    Ok(flow.finish(&input.name, &input.labels.page))
}
