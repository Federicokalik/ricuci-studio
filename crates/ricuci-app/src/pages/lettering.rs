// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lettering and monograms (ADR 0019, mockup `Lettering.dc.html`): text, font
//! with the minimum height of the font and its warning, curvature, spacing,
//! stitch type, thread and options; monogram with three initials and a frame.
//! The preview draws the true stitches of a temporary document with the text.
//!
//! # Work of a frame
//!
//! - The preview is made once per change. While a key or a slider changes the
//!   text, the page shows the outline of the letters, which is quick to make;
//!   the stitches follow [`PAUSE_S`] after the last change.
//! - What is on the screen is one mesh ([`Drawn`]), made again only when the
//!   preview, its place or its colours change, with the lines thinned to the
//!   screen ([`thin_lines`]). The Appliqué page draws its stitches the same
//!   way.
//! - The state lives in the memory of egui, which clones it at every frame:
//!   what is heavy is behind an [`Arc`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::epaint::{PathStroke, tessellator::Path as StrokePath};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin,
    Mesh, Modifiers, Order, Painter, Pos2, Rect, Response, RichText, Role, Sense,
    Shape as EguiShape, Stroke, StrokeKind, Ui, Vec2 as ScreenVec2, WidgetInfo,
};
use ricuci_doc::auto;
use ricuci_doc::machine::Command as MachineCommand;
use ricuci_doc::{
    Bounds, BuiltinFont, Command, CommandKind, Document, FillParams, Font, FontRef, Object,
    ObjectBody, ObjectId, Placement, RunningParams, SatinFillParams, SatinParams, Shape,
    StitchCache, StitchSpec, TextLayout, TextObject, TextSpec, TextStitch, Thread, Vec2,
};
use ricuci_text::{Category, LayoutSpec, layout as text_layout, missing as missing_glyphs};

use crate::app::RicuciApp;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::pages::Page;
use crate::panels::{check, widgets};
use crate::theme::{self, Palette};

const HEADER_HEIGHT: f32 = 52.0;
const LEFT_WIDTH: f32 = 320.0;
const RIGHT_WIDTH: f32 = 320.0;
const STITCHES_PER_MINUTE: f64 = 700.0;
const HEIGHT_MIN_MM: f64 = 4.0;
const HEIGHT_MAX_MM: f64 = 60.0;
const HEIGHT_STEP_MM: f64 = 0.5;
const CURVATURE_MIN: f64 = -100.0;
const CURVATURE_MAX: f64 = 100.0;
const SPACING_MIN_MM: f64 = -6.0;
const SPACING_MAX_MM: f64 = 20.0;
const SPACING_STEP_MM: f64 = 0.5;
const FRAME_SATIN_WIDTH_MM: f64 = 2.5;
/// Time without changes before the stitches of the preview are made, seconds.
pub(super) const PAUSE_S: f64 = 0.15;
/// Stitches above which a click too waits for [`PAUSE_S`].
pub(super) const HEAVY_STITCHES: usize = 20_000;
/// Largest number of segments the lines of a preview keep on the screen.
const MAX_SCREEN_SEGMENTS: usize = 40_000;
/// Tolerance of the first thinning of the lines of a preview, pixels.
const THIN_PX: f32 = 0.25;

/// The eight thread colours of the mockup.
const COLORS: [u32; 8] = [
    0x00F7_F5EF,
    0x0014_1414,
    0x001F_2E5A,
    0x008E_2235,
    0x00B9_975B,
    0x002F_5A34,
    0x00D8_738D,
    0x009A_9CA1,
];

fn color_name(index: usize) -> &'static str {
    match index {
        0 => tr("lettering.color_white"),
        1 => tr("lettering.color_black"),
        2 => tr("lettering.color_night_blue"),
        3 => tr("lettering.color_bordeaux"),
        4 => tr("lettering.color_gold"),
        5 => tr("lettering.color_forest_green"),
        6 => tr("lettering.color_old_rose"),
        _ => tr("lettering.color_silver"),
    }
}

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_lettering_state")
}

/// The two tabs of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Monogram,
}

/// Frame of a monogram (`ricuci-doc` shapes around the letters).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameKind {
    None,
    Oval,
    Diamond,
    Shield,
    Leaves,
}

/// Stitch type of the letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StitchChoice {
    Satin,
    Fill,
    Running,
}

/// Thread colour chosen on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorChoice {
    Swatch(usize),
    Current,
}

/// One entry of the font list: the six built-in fonts and the user's fonts.
#[derive(Clone, Debug)]
struct FontEntry {
    reference: FontRef,
    family: String,
    style: String,
    min_mm: Option<f64>,
    max_mm: Option<f64>,
}

impl FontEntry {
    fn label(&self) -> String {
        format!("{} \u{b7} {}", self.family, self.style)
    }

    fn range_text(&self) -> String {
        match (self.min_mm, self.max_mm) {
            (Some(min), Some(max)) => tr_args(
                "lettering.font_range",
                &[("min", &format::length(min)), ("max", &format::length(max))],
            ),
            _ => String::new(),
        }
    }
}

/// Lines of a preview on the screen, thinned.
#[derive(Clone, Debug, Default)]
pub(super) struct ScreenLines {
    runs: Vec<Vec<Pos2>>,
    segments: usize,
}

/// Thins one polyline to the screen: points along a straight run, within
/// `tolerance` of it, and points closer than twice that are dropped. The run
/// ends where the line turns or comes back.
fn thin_line(points: impl Iterator<Item = Pos2>, tolerance: f32, out: &mut Vec<Pos2>) {
    let cross = |a: ScreenVec2, b: ScreenVec2| a.x * b.y - a.y * b.x;
    let near = tolerance * 2.0;
    out.clear();
    // The last point read, not kept yet; its distance from the last point
    // kept; the directions that pass near every point since that one.
    let mut last: Option<Pos2> = None;
    let mut reach = 0.0_f32;
    let mut sector: Option<(ScreenVec2, ScreenVec2)> = None;
    for point in points {
        let Some(&anchor) = out.last() else {
            out.push(point);
            continue;
        };
        let from = point - anchor;
        let distance = from.length();
        if sector.is_none() && distance < near {
            last = Some(point);
            continue;
        }
        let straight = sector.is_none_or(|(low, high)| {
            distance >= reach - tolerance
                && distance >= near
                && cross(low, from) >= 0.0
                && cross(from, high) >= 0.0
        });
        let from = if straight {
            from
        } else {
            let kept = last.unwrap_or(anchor);
            out.push(kept);
            sector = None;
            reach = 0.0;
            point - kept
        };
        last = Some(point);
        let distance = from.length();
        if distance < near {
            continue;
        }
        reach = reach.max(distance);
        let side = ScreenVec2::new(-from.y, from.x) * (tolerance / distance);
        let (low, high) = (from - side, from + side);
        sector = Some(match sector {
            None => (low, high),
            Some((l, h)) => (
                if cross(l, low) > 0.0 { low } else { l },
                if cross(high, h) > 0.0 { high } else { h },
            ),
        });
    }
    if let Some(point) = last {
        out.push(point);
    }
}

/// `lines` on the screen, thinned to a quarter of a pixel; when more than
/// `max` segments are left, those that would cover one already drawn go too,
/// with a coarser and coarser tolerance until they fit.
pub(super) fn thin_lines<'a>(
    lines: impl Iterator<Item = &'a [Vec2]>,
    map: PreviewMap,
    pixels_per_point: f32,
    max: usize,
) -> ScreenLines {
    let pixel = 1.0 / pixels_per_point.max(0.1);
    let mut tolerance = THIN_PX * pixel;
    let mut kept = Vec::new();
    let mut result = ScreenLines::default();
    for line in lines {
        thin_line(line.iter().map(|&p| map.to_screen(p)), tolerance, &mut kept);
        if kept.len() >= 2 {
            result.segments += kept.len() - 1;
            result.runs.push(kept.clone());
        }
    }
    // Each round halves the detail: a handful reaches the size of the hoop.
    for _ in 0..12 {
        if result.segments <= max {
            break;
        }
        result = without_repeats(&result, tolerance * 2.0);
        if result.segments <= max {
            break;
        }
        tolerance *= 2.0;
        let mut coarser = ScreenLines::default();
        for run in &result.runs {
            thin_line(run.iter().copied(), tolerance, &mut kept);
            if kept.len() >= 2 {
                coarser.segments += kept.len() - 1;
                coarser.runs.push(kept.clone());
            }
        }
        result = coarser;
    }
    result
}

/// `lines` without the segments whose ends fall in the same cells, of side
/// `cell`, as those of a segment before.
fn without_repeats(lines: &ScreenLines, cell: f32) -> ScreenLines {
    let key = |p: Pos2| ((p.x / cell).round() as i32, (p.y / cell).round() as i32);
    let mut seen = HashSet::with_capacity(lines.segments.min(1 << 18));
    let mut out = ScreenLines::default();
    for run in &lines.runs {
        let mut current: Vec<Pos2> = Vec::new();
        for pair in run.windows(2) {
            let (a, b) = (key(pair[0]), key(pair[1]));
            if a != b && seen.insert((a.min(b), a.max(b))) {
                if current.is_empty() {
                    current.push(pair[0]);
                }
                current.push(pair[1]);
                out.segments += 1;
            } else if !current.is_empty() {
                out.runs.push(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            out.runs.push(current);
        }
    }
    out
}

/// Adds `lines` to `mesh`, once with the wide `halo` below and once with
/// `core`. The halo stays out when the lines are so dense that they hide it:
/// one stroke per stitch then.
pub(super) fn stroke_lines(
    ctx: &egui::Context,
    lines: &ScreenLines,
    halo: Option<Stroke>,
    core: Stroke,
    mesh: &mut Mesh,
) {
    // Read first: the context is locked while its options are read.
    let pixels_per_point = ctx.pixels_per_point();
    let feathering = ctx.tessellation_options(|options| {
        if options.feathering {
            options.feathering_size_in_pixels / pixels_per_point
        } else {
            0.0
        }
    });
    let halo = halo
        .filter(|_| lines.segments <= MAX_SCREEN_SEGMENTS / 4)
        .map(PathStroke::from);
    let core = PathStroke::from(core);
    let mut path = StrokePath::default();
    for run in &lines.runs {
        path.clear();
        path.add_open_points(run);
        if let Some(halo) = &halo {
            path.stroke_open(feathering, halo, mesh);
        }
        path.stroke_open(feathering, &core, mesh);
    }
}

/// What the preview mesh was made from, besides the preview.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DrawnKey {
    map: PreviewMap,
    pixels_per_point: f32,
    halo: Color32,
    core: Color32,
}

/// The mesh of the preview on the screen.
#[derive(Clone, Debug)]
struct Drawn {
    key: DrawnKey,
    mesh: Arc<Mesh>,
}

/// Stitches and statistics of the preview, built once per change.
#[derive(Clone, Debug, Default)]
struct Preview {
    /// The stitches, or the outline of the letters while the text changes.
    lines: Vec<Vec<Vec2>>,
    bounds: Option<Bounds>,
    stitches: usize,
    minutes: usize,
    missing: Vec<char>,
    font_missing: bool,
    empty: bool,
}

/// Persistent state of the page between frames.
#[derive(Clone, Debug)]
struct State {
    last_frame: u64,
    /// The text being edited; `None` for a new text.
    target: Option<ObjectId>,
    kind: Kind,
    text: String,
    initials: [String; 3],
    font: FontRef,
    height_mm: f64,
    curvature: f64,
    spacing_mm: f64,
    stitch: StitchChoice,
    satin: SatinFillParams,
    fill: FillParams,
    running: RunningParams,
    underlay: bool,
    kerning: bool,
    tie_letters: bool,
    color: ColorChoice,
    original_thread: Option<Thread>,
    color_changed: bool,
    frame: FrameKind,
    /// The preview has to follow a click.
    dirty: bool,
    /// The preview has to follow a key or a slider.
    typing: bool,
    /// Time of the last change whose stitches are still to be made: the
    /// preview shows the outline of the letters.
    pending: Option<f64>,
    preview: Arc<Preview>,
    drawn: Option<Drawn>,
    /// Built glyph outlines of the family names in the font list, by font.
    samples: Arc<HashMap<FontRef, Vec<Vec<Vec2>>>>,
}

impl State {
    fn defaults(font: BuiltinFont) -> Self {
        Self {
            last_frame: 0,
            target: None,
            kind: Kind::Text,
            text: "Giulia & Marco".to_owned(),
            initials: ["G".to_owned(), "M".to_owned(), "R".to_owned()],
            font: FontRef::Builtin(font),
            height_mm: 18.0,
            curvature: 0.35,
            spacing_mm: 0.0,
            stitch: StitchChoice::Satin,
            satin: SatinFillParams::default(),
            fill: FillParams::default(),
            running: RunningParams::default(),
            underlay: true,
            kerning: true,
            tie_letters: true,
            color: ColorChoice::Swatch(2),
            original_thread: None,
            color_changed: false,
            frame: FrameKind::Oval,
            dirty: true,
            typing: false,
            pending: None,
            preview: Arc::default(),
            drawn: None,
            samples: Arc::default(),
        }
    }

    fn fresh(editor: &crate::editor::Editor) -> Self {
        let selected = capture_selected(editor);
        let mut state = Self::defaults(BuiltinFont::Pacifico);
        if let Some((id, text, thread)) = selected {
            state.target = Some(id);
            state.kind = match text.spec.layout {
                TextLayout::Line { .. } => Kind::Text,
                TextLayout::Monogram => Kind::Monogram,
            };
            state.text = text.spec.text.clone();
            state.initials = [String::new(), String::new(), String::new()];
            for (slot, ch) in state
                .initials
                .iter_mut()
                .zip(text.spec.text.chars().filter(|c| !c.is_whitespace()))
            {
                *slot = ch.to_uppercase().collect();
            }
            state.font = text.spec.font.clone();
            state.height_mm = text.spec.height_mm;
            state.curvature = match text.spec.layout {
                TextLayout::Line { curvature } => curvature,
                TextLayout::Monogram => 0.0,
            };
            state.spacing_mm = text.spec.spacing_mm;
            state.kerning = text.spec.kerning;
            state.tie_letters = text.spec.tie_letters;
            match text.stitch {
                TextStitch::Satin(params) => {
                    state.stitch = StitchChoice::Satin;
                    state.satin = params;
                    state.underlay = params.underlay;
                }
                TextStitch::Fill(params) => {
                    state.stitch = StitchChoice::Fill;
                    state.fill = params;
                    state.underlay = params.underlay;
                }
                TextStitch::Running(params) => {
                    state.stitch = StitchChoice::Running;
                    state.running = params;
                    state.underlay = true;
                }
            }
            state.original_thread = thread.clone();
            state.color = match thread {
                Some(ref thread) => {
                    let rgb = thread.rgb & 0x00FF_FFFF;
                    match COLORS.iter().position(|hex| *hex == rgb) {
                        Some(index) => ColorChoice::Swatch(index),
                        None if Some(thread) == Some(&editor.new_thread) => ColorChoice::Current,
                        None => ColorChoice::Current,
                    }
                }
                None => ColorChoice::Current,
            };
            state.frame = FrameKind::None;
        }
        state
    }

    fn spec(&self) -> TextSpec {
        let layout = match self.kind {
            Kind::Text => TextLayout::Line {
                curvature: if self.curvature.is_finite() {
                    self.curvature.clamp(-1.0, 1.0)
                } else {
                    0.0
                },
            },
            Kind::Monogram => TextLayout::Monogram,
        };
        let text = match self.kind {
            Kind::Text => self.text.clone(),
            Kind::Monogram => self.initials_text(),
        };
        TextSpec {
            text,
            font: self.font.clone(),
            height_mm: self.height_mm.clamp(HEIGHT_MIN_MM, HEIGHT_MAX_MM),
            spacing_mm: self.spacing_mm.clamp(SPACING_MIN_MM, SPACING_MAX_MM),
            kerning: self.kerning,
            layout,
            tie_letters: self.tie_letters,
        }
    }

    fn initials_text(&self) -> String {
        self.initials
            .iter()
            .flat_map(|field| field.chars().filter(|c| !c.is_whitespace()).take(1))
            .flat_map(|c| c.to_uppercase())
            .collect()
    }

    fn stitch(&self) -> TextStitch {
        match self.stitch {
            StitchChoice::Satin => TextStitch::Satin(SatinFillParams {
                underlay: self.underlay,
                ..self.satin
            }),
            StitchChoice::Fill => TextStitch::Fill(FillParams {
                underlay: self.underlay,
                ..self.fill
            }),
            StitchChoice::Running => TextStitch::Running(self.running),
        }
    }

    fn thread(&self, editor: &crate::editor::Editor) -> Option<Thread> {
        if self.target.is_some() && !self.color_changed {
            return self.original_thread.clone();
        }
        Some(match self.color {
            ColorChoice::Current => editor.new_thread.clone(),
            ColorChoice::Swatch(index) => {
                let rgb = COLORS.get(index).copied().unwrap_or(COLORS[2]);
                Thread::rgb(rgb)
            }
        })
    }

    /// Makes the preview follow the changes since the last call (module
    /// documentation). The stitches that waited for a pause are made only
    /// with `settle`, once the fields of the frame had their say: a key may
    /// come in the very frame the pause ends.
    fn sync(&mut self, ctx: &egui::Context, editor: &crate::editor::Editor, settle: bool) {
        let now = ctx.input(|input| input.time);
        let changed = self.dirty || self.typing;
        if self.typing || (self.dirty && self.preview.stitches > HEAVY_STITCHES) {
            self.pending = Some(now);
        } else if self.dirty {
            self.pending = None;
        }
        self.dirty = false;
        self.typing = false;
        let wait = self.pending.map(|since| since + PAUSE_S - now);
        match wait {
            Some(wait) if wait > 0.0 => {
                if changed {
                    self.show_preview(build_outline_preview(self, editor));
                }
                ctx.request_repaint_after(Duration::from_secs_f64(wait));
            }
            Some(_) if settle => {
                self.pending = None;
                self.show_preview(build_preview(self, editor));
            }
            None if changed => self.show_preview(build_preview(self, editor)),
            _ => {}
        }
    }

    fn show_preview(&mut self, preview: Preview) {
        self.preview = Arc::new(preview);
        self.drawn = None;
    }
}

fn capture_selected(
    editor: &crate::editor::Editor,
) -> Option<(ObjectId, TextObject, Option<Thread>)> {
    let selection = editor.selection();
    let [id] = selection else {
        return None;
    };
    let object = editor.document().object(*id)?;
    let ObjectBody::Text(text) = &object.body else {
        return None;
    };
    Some((*id, text.clone(), object.thread.clone()))
}

fn style_label(font: BuiltinFont) -> &'static str {
    match font {
        BuiltinFont::BebasNeue => tr("lettering.style_bebas"),
        BuiltinFont::Pacifico => tr("lettering.style_pacifico"),
        BuiltinFont::InstrumentSerif => tr("lettering.style_instrument"),
        BuiltinFont::PlayfairDisplay => tr("lettering.style_playfair"),
        BuiltinFont::Caveat => tr("lettering.style_caveat"),
        BuiltinFont::IbmPlexMono => tr("lettering.style_mono"),
    }
}

fn category_label(category: Option<Category>) -> &'static str {
    match category {
        Some(Category::Sans) => tr("fonts.kind_sans"),
        Some(Category::Serif) => tr("fonts.kind_serif"),
        Some(Category::Handwriting) => tr("fonts.kind_handwriting"),
        Some(Category::Display) => tr("fonts.kind_display"),
        Some(Category::Monospace) => tr("fonts.kind_monospace"),
        None => tr("lettering.style_computer"),
    }
}

fn family_of(font_ref: &FontRef) -> String {
    match font_ref {
        FontRef::Builtin(font) => font.info().family,
        FontRef::Library { family, .. } | FontRef::Local { family, .. } => family.clone(),
    }
}

fn font_entries(app: &mut RicuciApp, selected: &FontRef) -> Vec<FontEntry> {
    let mut entries = Vec::new();
    for font in BuiltinFont::ALL {
        let info = font.info();
        entries.push(FontEntry {
            reference: FontRef::Builtin(font),
            family: info.family,
            style: style_label(font).to_owned(),
            min_mm: Some(info.min_height_mm),
            max_mm: Some(info.max_height_mm),
        });
    }
    for cached in app.fonts_online.user_fonts() {
        let reference = cached.reference.clone();
        if entries.iter().any(|entry| entry.reference == reference) {
            continue;
        }
        let family = cached.family().to_owned();
        let available = app.editor().fonts().get(&reference);
        let (style, min_mm, max_mm) = match available {
            Some(font) => {
                let info = font.info();
                (
                    category_label(info.category).to_owned(),
                    Some(info.min_height_mm),
                    Some(info.max_height_mm),
                )
            }
            None => (tr("lettering.font_unavailable").to_owned(), None, None),
        };
        entries.push(FontEntry {
            reference,
            family,
            style,
            min_mm,
            max_mm,
        });
    }
    if !entries.iter().any(|entry| &entry.reference == selected) {
        let family = family_of(selected);
        let available = app.editor().fonts().get(selected);
        let (style, min_mm, max_mm) = match available {
            Some(font) => {
                let info = font.info();
                (
                    category_label(info.category).to_owned(),
                    Some(info.min_height_mm),
                    Some(info.max_height_mm),
                )
            }
            None => (tr("lettering.font_unavailable").to_owned(), None, None),
        };
        entries.push(FontEntry {
            reference: selected.clone(),
            family,
            style,
            min_mm,
            max_mm,
        });
    }
    entries
}

/// Flattened outlines of `text` in the layout frame, mm (y up).
fn outline_rings(
    font: &Font,
    text: &str,
    height_mm: f64,
    spacing_mm: f64,
    kerning: bool,
    layout: TextLayout,
) -> Vec<Vec<Vec2>> {
    let spec = LayoutSpec {
        text: text.to_owned(),
        height_mm,
        spacing_mm,
        kerning,
        layout,
    };
    let Ok(placed) = text_layout(font, &spec) else {
        return Vec::new();
    };
    let mut rings = Vec::new();
    for glyph in placed.glyphs {
        for path in glyph.rings {
            let Some(vertices) = ricuci_doc::flatten(&path, 0.05) else {
                continue;
            };
            let mut points: Vec<Vec2> = vertices.into_iter().map(|v| v.point).collect();
            if points.len() >= 2 && points.first() == points.last() {
                points.pop();
            }
            if points.len() >= 3 {
                rings.push(points);
            }
        }
    }
    rings
}

fn sample_rings(font: &Font, family: &str) -> Vec<Vec<Vec2>> {
    outline_rings(
        font,
        family,
        10.0,
        0.0,
        true,
        TextLayout::Line { curvature: 0.0 },
    )
}

fn rings_bounds(rings: &[Vec<Vec2>]) -> Option<Bounds> {
    let mut bounds: Option<Bounds> = None;
    for ring in rings {
        for &point in ring {
            bounds = Some(match bounds {
                Some(b) => b.including(point),
                None => Bounds::point(point),
            });
        }
    }
    bounds
}

fn monogram_rings(font: Option<&Font>, spec: &TextSpec) -> Vec<Vec<Vec2>> {
    font.map(|font| {
        outline_rings(
            font,
            &spec.text,
            spec.height_mm,
            spec.spacing_mm,
            spec.kerning,
            TextLayout::Monogram,
        )
    })
    .unwrap_or_default()
}

/// Whether every point of `rings` lies inside the closed `outline` and at
/// least `clearance` mm from it.
fn frame_clears(outline: &[Vec2], rings: &[Vec<Vec2>], clearance: f64) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let edges = || {
        outline
            .iter()
            .zip(outline.iter().cycle().skip(1))
            .take(outline.len())
    };
    rings.iter().flatten().all(|&point| {
        let mut inside = false;
        for (&a, &b) in edges() {
            if (a.y > point.y) != (b.y > point.y)
                && point.x < a.x + (point.y - a.y) / (b.y - a.y) * (b.x - a.x)
            {
                inside = !inside;
            }
            let ab = b - a;
            let length = ab.x * ab.x + ab.y * ab.y;
            let t = if length > 0.0 {
                (((point - a).x * ab.x + (point - a).y * ab.y) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = point - (a + ab * t);
            if d.x * d.x + d.y * d.y < clearance * clearance {
                return false;
            }
        }
        inside
    })
}

/// The smallest scale from 1 to 2.5 at which the frame `make(scale)` keeps
/// every point of `rings` at least `clearance` mm inside it: the frame
/// keeps its proportions and grows until the letters fit. A fixed margin
/// cuts through the outer letters of a diamond or a shield, whose sides
/// slant in; a frame around the corners of the box is far too big for
/// script letters, which leave the corners empty.
fn frame_scale(rings: &[Vec<Vec2>], clearance: f64, make: impl Fn(f64) -> Shape) -> f64 {
    const MOST: f64 = 2.5;
    let clears = |scale: f64| {
        make(scale)
            .outline(0.1)
            .is_some_and(|outline| frame_clears(&outline, rings, clearance))
    };
    if rings.is_empty() || clears(1.0) {
        return 1.0;
    }
    if !clears(MOST) {
        return MOST;
    }
    let (mut low, mut high) = (1.0, MOST);
    // Ten halvings: within 0.15 % of the smallest scale.
    for _ in 0..10 {
        let mid = (low + high) / 2.0;
        if clears(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    high
}

fn fallback_monogram_bounds(height_mm: f64) -> Bounds {
    let half_width = height_mm * 1.15;
    Bounds {
        min: Vec2::new(-half_width, 0.0),
        max: Vec2::new(half_width, height_mm * 1.4),
    }
}

fn frame_satin() -> StitchSpec {
    StitchSpec::Satin(SatinParams {
        width: FRAME_SATIN_WIDTH_MM,
        ..SatinParams::default()
    })
}

fn frame_running() -> StitchSpec {
    StitchSpec::Running(RunningParams::default())
}

fn frame_shapes(state: &State, spec: &TextSpec, font: Option<&Font>) -> Vec<(Shape, StitchSpec)> {
    if state.kind != Kind::Monogram || state.target.is_some() {
        return Vec::new();
    }
    let rings = monogram_rings(font, spec);
    let bounds = rings_bounds(&rings).unwrap_or_else(|| fallback_monogram_bounds(spec.height_mm));
    let center = bounds.center();
    let half_w = bounds.width() / 2.0;
    let half_h = bounds.height() / 2.0;
    // Half the satin of the frame plus 2 mm of fabric.
    let clearance = FRAME_SATIN_WIDTH_MM / 2.0 + 2.0;
    match state.frame {
        FrameKind::None => Vec::new(),
        FrameKind::Oval => {
            let (a, b) = (half_w + 6.0, half_h + 5.0);
            let scale = frame_scale(&rings, clearance, |k| Shape::ellipse(center, a * k, b * k));
            vec![(Shape::ellipse(center, a * scale, b * scale), frame_satin())]
        }
        FrameKind::Diamond => {
            let (a, b) = (half_w + clearance, half_h + clearance);
            let scale = frame_scale(&rings, clearance, |k| {
                Shape::polygon(center, a * k, b * k, 4)
            });
            vec![(
                Shape::polygon(center, a * scale, b * scale, 4),
                frame_satin(),
            )]
        }
        FrameKind::Shield => {
            let (a, b) = (half_w + 7.0, half_h + 7.0);
            let scale = frame_scale(&rings, clearance, |k| Shape::shield(center, a * k, b * k));
            vec![(Shape::shield(center, a * scale, b * scale), frame_satin())]
        }
        FrameKind::Leaves => Shape::laurel(center, half_w + 9.0, half_h + 8.0)
            .into_iter()
            .map(|shape| (shape, frame_running()))
            .collect(),
    }
}

fn estimated_minutes(stitches: usize) -> usize {
    if stitches == 0 {
        return 0;
    }
    let minutes = (stitches as f64 / STITCHES_PER_MINUTE).round();
    if minutes.is_finite() && minutes >= 1.0 {
        minutes as usize
    } else {
        1
    }
}

/// The temporary document of the preview, and what the page says about it.
struct Draft {
    doc: Document,
    cache: StitchCache,
    missing: Vec<char>,
    font_missing: bool,
    empty: bool,
}

fn draft(state: &State, editor: &crate::editor::Editor) -> Draft {
    let spec = state.spec();
    let stitch = state.stitch();
    let font = editor.fonts().get(&spec.font);
    let font_missing = font.is_none();
    let missing = match font {
        Some(font) => missing_glyphs(font, &spec.text),
        None => Vec::new(),
    };
    let empty = spec.text.trim().is_empty();
    let frames = frame_shapes(state, &spec, font);
    let mut doc = Document::new();
    let text_id = ObjectId(1);
    doc.objects.push(Object {
        id: text_id,
        name: String::new(),
        thread: None,
        body: ObjectBody::Text(TextObject {
            spec: spec.clone(),
            stitch,
            placement: Placement {
                origin: Vec2::ZERO,
                angle_deg: 0.0,
            },
        }),
    });
    for (index, (shape, stitch)) in frames.iter().enumerate() {
        doc.objects.push(Object {
            id: ObjectId(2 + index as u64),
            name: String::new(),
            thread: None,
            body: ObjectBody::Shape {
                shape: shape.clone(),
                stitch: *stitch,
                contours: Vec::new(),
                knockouts: Vec::new(),
            },
        });
    }
    let mut cache = StitchCache::new();
    if !matches!(spec.font, FontRef::Builtin(_))
        && let Some(font) = font
    {
        cache.add_font(font.clone());
    }
    Draft {
        doc,
        cache,
        missing,
        font_missing,
        empty,
    }
}

/// The preview while the text changes: the outlines of the letters and of the
/// frame, without stitches; the count stays the one of the last stitches.
fn build_outline_preview(state: &State, editor: &crate::editor::Editor) -> Preview {
    let Draft {
        doc,
        mut cache,
        missing,
        font_missing,
        empty,
    } = draft(state, editor);
    // An addition lays out the texts of the document first; a block without
    // stitches asks for nothing else.
    let nothing = Object {
        id: ObjectId(0),
        name: String::new(),
        thread: None,
        body: ObjectBody::StitchBlock {
            points: Vec::new(),
            color_change_at: None,
        },
    };
    let _ = auto::on_add(&doc, doc.objects.len(), nothing, &mut cache);
    let mut lines = Vec::new();
    for object in &doc.objects {
        match &object.body {
            ObjectBody::Shape { shape, .. } => lines.extend(shape.outline(0.05)),
            _ => lines.extend(cache.text_rings(object).into_iter().map(|mut ring| {
                ring.extend(ring.first().copied());
                ring
            })),
        }
    }
    let ids: Vec<ObjectId> = doc.objects.iter().map(|object| object.id).collect();
    Preview {
        bounds: doc.bounds_of_with(&cache, &ids),
        lines,
        stitches: state.preview.stitches,
        minutes: state.preview.minutes,
        missing,
        font_missing,
        empty,
    }
}

fn build_preview(state: &State, editor: &crate::editor::Editor) -> Preview {
    let Draft {
        doc,
        mut cache,
        missing,
        font_missing,
        empty,
    } = draft(state, editor);
    let ids: Vec<ObjectId> = doc.objects.iter().map(|object| object.id).collect();
    let output = doc.to_machine(&mut cache);

    let mut lines: Vec<Vec<Vec2>> = Vec::new();
    let mut current: Vec<Vec2> = Vec::new();
    let mut stitches = 0usize;
    let mut previous_stitch = false;
    for record in &output.design.records {
        match record.command {
            MachineCommand::Stitch => {
                stitches = stitches.saturating_add(1);
                let point = Vec2::new(record.x / 10.0, -record.y / 10.0);
                if previous_stitch && !current.is_empty() {
                    current.push(point);
                } else {
                    if current.len() >= 2 {
                        lines.push(std::mem::take(&mut current));
                    } else {
                        current.clear();
                    }
                    current.push(point);
                }
                previous_stitch = true;
            }
            MachineCommand::Jump
            | MachineCommand::Trim
            | MachineCommand::Stop
            | MachineCommand::ColorChange
            | MachineCommand::End => {
                if current.len() >= 2 {
                    lines.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
                previous_stitch = false;
            }
        }
    }
    if current.len() >= 2 {
        lines.push(current);
    }

    let mut bounds = doc.bounds_of_with(&cache, &ids);
    if bounds.is_none() {
        let mut points = lines.iter().flat_map(|line| line.iter().copied());
        if let Some(first) = points.next() {
            let mut b = Bounds::point(first);
            for point in points {
                b = b.including(point);
            }
            bounds = Some(b);
        }
    }
    Preview {
        lines,
        bounds,
        stitches,
        minutes: estimated_minutes(stitches),
        missing,
        font_missing,
        empty,
    }
}

/// Draws the page.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_else(|| State::fresh(app.editor()));
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        state = State::fresh(app.editor());
    }
    state.last_frame = frame;
    let typing_before = ctx.egui_wants_keyboard_input();
    // The downloaded and local fonts of earlier sessions, for the list.
    app.fonts_online.load_user_fonts(&mut app.editor);
    if let Some(chosen) = app.fonts_online.take_chosen()
        && state.font != chosen
    {
        state.font = chosen;
        state.dirty = true;
    }
    if state.preview.font_missing && app.editor().fonts().get(&state.font).is_some() {
        state.dirty = true;
    }

    let entries = font_entries(app, &state.font);
    let current_entry = entries
        .iter()
        .find(|entry| entry.reference == state.font)
        .cloned();
    let min_height = current_entry
        .as_ref()
        .and_then(|entry| entry.min_mm)
        .filter(|_| !state.preview.font_missing);
    let style_lower = current_entry
        .as_ref()
        .map_or_else(|| family_of(&state.font), |entry| entry.style.clone())
        .to_lowercase();

    state.sync(&ctx, app.editor(), false);

    let mut header_action: Option<HeaderAction> = None;
    let mut chosen_kind: Option<Kind> = None;
    egui::Panel::top("lettering_header")
        .exact_size(HEADER_HEIGHT)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            header_contents(
                ui,
                app,
                &state,
                palette,
                &mut header_action,
                &mut chosen_kind,
            );
        });
    if let Some(kind) = chosen_kind
        && state.kind != kind
    {
        state.kind = kind;
        state.dirty = true;
    }
    state.sync(&ctx, app.editor(), false);

    egui::Panel::left("lettering_left")
        .exact_size(LEFT_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(20, 16)),
        )
        .show(ui, |ui| {
            ui.set_width((LEFT_WIDTH - 40.0).max(40.0));
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    left_contents(ui, app, &mut state, palette, &entries)
                });
        });
    state.sync(&ctx, app.editor(), false);

    egui::Panel::right("lettering_right")
        .exact_size(RIGHT_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(20, 16)),
        )
        .show(ui, |ui| {
            ui.set_width((RIGHT_WIDTH - 40.0).max(40.0));
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| right_contents(ui, app, &mut state, palette));
        });
    state.sync(&ctx, app.editor(), true);

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.stage))
        .show(ui, |ui| {
            center_contents(ui, &mut state, app.editor(), palette)
        });

    banners(&ctx, app, &mut state, palette, min_height, &style_lower);
    state.sync(&ctx, app.editor(), false);

    let mut leave = header_action == Some(HeaderAction::Cancel);
    let mut primary = header_action == Some(HeaderAction::Primary);
    if !app.palette.open && !app.fonts_online.is_open() {
        if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
            leave = true;
        }
        if !typing_before && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter)) {
            primary = true;
        }
    }

    if leave {
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }
    if primary {
        let ok = if state.target.is_some() {
            apply_text(app, &state)
        } else {
            insert_into_drawing(app, &state)
        };
        if ok {
            ctx.data_mut(|data| data.remove::<State>(id));
            app.page = Page::Editor;
            return;
        }
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderAction {
    Cancel,
    Primary,
}

fn primary_button(palette: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text.to_owned())
            .font(fonts::sans_medium(13.0))
            .color(palette.panel),
    )
    .fill(palette.ink)
    .min_size(ScreenVec2::new(0.0, theme::BUTTON_HEIGHT))
    .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
}

fn header_contents(
    ui: &mut Ui,
    app: &RicuciApp,
    state: &State,
    p: &Palette,
    action: &mut Option<HeaderAction>,
    chosen_kind: &mut Option<Kind>,
) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let cancel_label = tr("lettering.cancel");
        let cancel = ui
            .add(theme::small_button(cancel_label))
            .accessible_name(cancel_label)
            .on_hover_text(tr("page.back"));
        if cancel.clicked() {
            *action = Some(HeaderAction::Cancel);
        }
        ui.add(
            egui::Label::new(
                RichText::new(app.document_name())
                    .font(FontId::new(12.5, FontFamily::Proportional))
                    .color(p.ink2),
            )
            .selectable(false),
        );
        ui.add(egui::Label::new(RichText::new("/").color(p.ink3)).selectable(false));
        ui.add(
            egui::Label::new(
                RichText::new(tr("lettering.title"))
                    .font(fonts::sans_medium(15.0))
                    .color(p.ink),
            )
            .selectable(false),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let primary_label = if state.target.is_some() {
                tr("lettering.apply")
            } else {
                tr("lettering.insert")
            };
            let can_commit = !state.preview.empty;
            let primary = ui
                .add_enabled(can_commit, primary_button(p, primary_label))
                .accessible_name(primary_label);
            if primary.clicked() && can_commit {
                *action = Some(HeaderAction::Primary);
            }
            ui.add_space(4.0);
            for (kind, label) in [
                (Kind::Text, tr("lettering.tab_text")),
                (Kind::Monogram, tr("lettering.tab_monogram")),
            ] {
                let selected = state.kind == kind;
                let response = ui
                    .add_sized([96.0, 30.0], theme::small_button(label).selected(selected))
                    .accessible_name(label);
                if response.clicked() && !selected {
                    *chosen_kind = Some(kind);
                }
            }
        });
    });
}

fn section_label(ui: &mut Ui, p: &Palette, text: &str) {
    // Painted caption: the field below keeps the accessible name.
    let width = ui.available_width().max(20.0);
    let (rect, _) = ui.allocate_exact_size(ScreenVec2::new(width, 16.0), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        text,
        fonts::sans_medium(10.5),
        p.ink2,
    );
}

fn paint_caption(painter: &Painter, pos: Pos2, text: &str, color: Color32, align: Align2) {
    painter.text(pos, align, text, fonts::sans_medium(10.5), color);
}

fn left_contents(
    ui: &mut Ui,
    app: &mut RicuciApp,
    state: &mut State,
    p: &Palette,
    entries: &[FontEntry],
) {
    ui.spacing_mut().item_spacing = ScreenVec2::new(8.0, 8.0);
    match state.kind {
        Kind::Text => {
            section_label(ui, p, tr("lettering.text_label"));
            let response = ui.add(
                egui::TextEdit::singleline(&mut state.text)
                    .char_limit(200)
                    .desired_width(ui.available_width())
                    .font(FontId::new(16.0, FontFamily::Proportional))
                    .margin(Margin::symmetric(10, 9)),
            );
            let response = response.accessible_name(tr("lettering.text_field"));
            if response.changed() {
                state.typing = true;
            }
        }
        Kind::Monogram => {
            section_label(ui, p, tr("lettering.initials_label"));
            let labels = [
                tr("lettering.initial_first"),
                tr("lettering.initial_last"),
                tr("lettering.initial_second"),
            ];
            let width = ((ui.available_width() - 16.0) / 3.0).max(40.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (index, label) in labels.iter().enumerate() {
                    ui.allocate_ui_with_layout(
                        ScreenVec2::new(width, 62.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width);
                            paint_caption(
                                ui.painter(),
                                Pos2::new(ui.cursor().left(), ui.cursor().top() + 8.0),
                                label,
                                p.ink2,
                                Align2::LEFT_CENTER,
                            );
                            ui.add_space(14.0);
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut state.initials[index])
                                    .char_limit(1)
                                    .align(Align2::CENTER_CENTER)
                                    .desired_width(width)
                                    .font(fonts::sans_medium(18.0))
                                    .margin(Margin::symmetric(6, 8)),
                            );
                            let response = response.accessible_name(label.to_string());
                            if response.changed() {
                                let cleaned: String = state.initials[index]
                                    .chars()
                                    .filter(|c| !c.is_whitespace())
                                    .take(1)
                                    .flat_map(|c| c.to_uppercase())
                                    .take(1)
                                    .collect();
                                if cleaned != state.initials[index] {
                                    state.initials[index] = cleaned;
                                }
                                state.typing = true;
                            }
                        },
                    );
                }
            });
            if state.target.is_none() {
                section_label(ui, p, tr("lettering.frame_label"));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = ScreenVec2::new(6.0, 6.0);
                    for (frame, label) in [
                        (FrameKind::None, tr("lettering.frame_none")),
                        (FrameKind::Oval, tr("lettering.frame_oval")),
                        (FrameKind::Diamond, tr("lettering.frame_diamond")),
                        (FrameKind::Shield, tr("lettering.frame_shield")),
                        (FrameKind::Leaves, tr("lettering.frame_leaves")),
                    ] {
                        let selected = state.frame == frame;
                        let response = ui
                            .add(theme::small_button(label).selected(selected))
                            .accessible_name(label);
                        if response.clicked() && !selected {
                            state.frame = frame;
                            state.dirty = true;
                        }
                    }
                });
            }
        }
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        section_label(ui, p, tr("lettering.font_label"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(tr("lettering.recommended_height"))
                        .font(FontId::new(10.0, FontFamily::Monospace))
                        .color(p.ink2),
                )
                .selectable(false),
            );
        });
    });

    let selected_font = state.font.clone();
    let height = state.height_mm;
    let warn_enabled = state.kind == Kind::Text;
    for entry in entries {
        let selected = entry.reference == selected_font;
        let warn = warn_enabled && entry.min_mm.is_some_and(|min| height < min - 1e-9);
        let font = app.editor().fonts().get(&entry.reference);
        if let Some(font) = font
            && !state.samples.contains_key(&entry.reference)
        {
            let rings = sample_rings(font, &entry.family);
            Arc::make_mut(&mut state.samples).insert(entry.reference.clone(), rings);
        }
        let sample = state.samples.get(&entry.reference).map(Vec::as_slice);
        let response = font_row(ui, p, entry, selected, warn, sample);
        if response.clicked() && !selected {
            state.font = entry.reference.clone();
            state.dirty = true;
        }
    }

    let more_label = tr("lettering.more_fonts");
    let more = ui
        .add(theme::small_button(more_label))
        .accessible_name(more_label);
    if more.clicked() {
        app.fonts_online.open_dialog();
    }
}

fn font_row(
    ui: &mut Ui,
    p: &Palette,
    entry: &FontEntry,
    selected: bool,
    warn: bool,
    sample: Option<&[Vec<Vec2>]>,
) -> Response {
    let width = ui.available_width().max(40.0);
    let (rect, response) = ui.allocate_exact_size(ScreenVec2::new(width, 62.0), Sense::click());
    let radius = CornerRadius::same(10);
    let (bg, border) = if selected {
        (p.sel, Stroke::new(1.5, p.acc))
    } else if response.hovered() {
        (p.bg2, Stroke::new(1.0, p.ink3))
    } else {
        (p.panel_solid, Stroke::new(1.0, p.line2))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, bg);
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Outside,
        );
    }
    let sample_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 10.0, rect.top() + 7.0),
        Pos2::new(rect.right() - 72.0, rect.top() + 32.0),
    );
    match sample {
        Some(rings) if rings_bounds(rings).is_some() => {
            paint_sample(painter, &sample_rect, rings, p.ink);
        }
        _ => {
            painter.text(
                Pos2::new(sample_rect.left(), sample_rect.center().y),
                Align2::LEFT_CENTER,
                entry.family.as_str(),
                fonts::sans_medium(13.0),
                p.ink3,
            );
        }
    }
    let range = entry.range_text();
    if !range.is_empty() {
        painter.text(
            Pos2::new(rect.right() - 10.0, rect.top() + 12.0),
            Align2::RIGHT_CENTER,
            range,
            FontId::new(10.5, FontFamily::Monospace),
            p.ink2,
        );
    }
    let meta = entry.label();
    painter.text(
        Pos2::new(rect.left() + 10.0, rect.bottom() - 15.0),
        Align2::LEFT_CENTER,
        meta.as_str(),
        FontId::new(11.5, FontFamily::Proportional),
        p.ink2,
    );
    if warn {
        let badge = tr("lettering.too_small_badge");
        let galley = painter.layout_no_wrap(badge.to_owned(), fonts::sans_medium(9.5), p.warn);
        let badge_w = galley.size().x + 12.0;
        let badge_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 10.0 - badge_w, rect.bottom() - 24.0),
            ScreenVec2::new(badge_w, 16.0),
        );
        painter.rect_filled(
            badge_rect,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(p.warn.r(), p.warn.g(), p.warn.b(), 30),
        );
        painter.galley(
            Pos2::new(badge_rect.left() + 6.0, badge_rect.top() + 1.5),
            galley,
            p.warn,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, meta.as_str()));
    response.accessible_name(meta)
}

fn paint_sample(painter: &Painter, rect: &Rect, rings: &[Vec<Vec2>], color: Color32) {
    let Some(bounds) = rings_bounds(rings) else {
        return;
    };
    let width = bounds.width().max(1e-6) as f32;
    let height = bounds.height().max(1e-6) as f32;
    let scale = (rect.width() / width)
        .min(rect.height() / height)
        .max(0.001);
    // The centre of the sample lands on the vertical centre of `rect`, its
    // left edge on the left of `rect`.
    let origin = Pos2::new(rect.left() + width * scale * 0.5, rect.center().y);
    let center = bounds.center();
    for ring in rings {
        if ring.len() < 2 {
            continue;
        }
        let mut points: Vec<Pos2> = ring
            .iter()
            .map(|&point| {
                Pos2::new(
                    origin.x + (point.x - center.x) as f32 * scale,
                    origin.y - (point.y - center.y) as f32 * scale,
                )
            })
            .collect();
        if let (Some(first), Some(last)) = (points.first().copied(), points.last().copied())
            && first != last
        {
            points.push(first);
        }
        painter.add(EguiShape::line(points, Stroke::new(1.25, color)));
    }
}

fn paint_label_row(ui: &mut Ui, p: &Palette, left: &str, right: &str) {
    let width = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(ScreenVec2::new(width, 18.0), Sense::hover());
    let painter = ui.painter();
    painter.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        left,
        FontId::new(12.0, FontFamily::Proportional),
        p.ink2,
    );
    painter.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        right,
        FontId::new(12.0, FontFamily::Monospace),
        p.ink2,
    );
}

fn signed(value: f64, decimals: usize) -> String {
    let text = format::number(value, decimals);
    if value > 0.0 {
        format!("+{text}")
    } else {
        text
    }
}

fn right_contents(ui: &mut Ui, app: &mut RicuciApp, state: &mut State, p: &Palette) {
    ui.spacing_mut().item_spacing = ScreenVec2::new(8.0, 8.0);

    let show_curvature = state.kind == Kind::Text;
    // Height.
    let height_text = tr_args(
        "lettering.height_value",
        &[("value", &format::length(state.height_mm))],
    );
    paint_label_row(ui, p, tr("lettering.height"), &height_text);
    let height_label = tr("lettering.height");
    let mut height = state.height_mm;
    let response = ui
        .add(
            egui::Slider::new(&mut height, HEIGHT_MIN_MM..=HEIGHT_MAX_MM)
                .step_by(HEIGHT_STEP_MM)
                .show_value(false),
        )
        .accessible_name(height_label);
    if response.changed() {
        state.height_mm = (height / HEIGHT_STEP_MM).round() * HEIGHT_STEP_MM;
        state.height_mm = state.height_mm.clamp(HEIGHT_MIN_MM, HEIGHT_MAX_MM);
        state.typing = true;
    }

    if show_curvature {
        ui.add_space(4.0);
        let mut percent = state.curvature * 100.0;
        let curvature_text = tr_args(
            "lettering.curvature_value",
            &[("value", &signed(percent, 0))],
        );
        paint_label_row(ui, p, tr("lettering.curvature"), &curvature_text);
        let curvature_label = tr("lettering.curvature");
        let response = ui
            .add(
                egui::Slider::new(&mut percent, CURVATURE_MIN..=CURVATURE_MAX)
                    .step_by(1.0)
                    .show_value(false),
            )
            .accessible_name(curvature_label);
        if response.changed() {
            state.curvature = (percent.round() / 100.0).clamp(-1.0, 1.0);
            state.typing = true;
        }
    }

    ui.add_space(4.0);
    let spacing_text = signed(state.spacing_mm, 1);
    let spacing_text = spacing_text
        .strip_suffix(",0")
        .unwrap_or(&spacing_text)
        .to_owned();
    paint_label_row(ui, p, tr("lettering.spacing"), &spacing_text);
    let spacing_label = tr("lettering.spacing");
    let mut spacing = state.spacing_mm;
    let response = ui
        .add(
            egui::Slider::new(&mut spacing, SPACING_MIN_MM..=SPACING_MAX_MM)
                .step_by(SPACING_STEP_MM)
                .show_value(false),
        )
        .accessible_name(spacing_label);
    if response.changed() {
        state.spacing_mm = (spacing / SPACING_STEP_MM).round() * SPACING_STEP_MM;
        state.spacing_mm = state.spacing_mm.clamp(SPACING_MIN_MM, SPACING_MAX_MM);
        state.typing = true;
    }

    if show_curvature {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = ScreenVec2::new(6.0, 6.0);
            for (label, curvature) in [
                (tr("lettering.preset_straight"), 0.0),
                (tr("lettering.preset_arc"), 0.35),
                (tr("lettering.preset_arc_down"), -0.35),
                (tr("lettering.preset_circle"), 1.0),
            ] {
                let response = ui.add(theme::small_button(label)).accessible_name(label);
                if response.clicked() {
                    state.curvature = curvature;
                    state.dirty = true;
                }
            }
        });
    }

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);

    // Stitch type.
    section_label(ui, p, tr("lettering.stitch_label"));
    let gap = 8.0;
    let tile_w = ((ui.available_width() - 2.0 * gap) / 3.0).max(40.0);
    let thread_color = widgets::thread_color(state.thread(app.editor()).as_ref());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (choice, label) in [
            (StitchChoice::Satin, tr("lettering.stitch_satin")),
            (StitchChoice::Fill, tr("lettering.stitch_fill")),
            (StitchChoice::Running, tr("lettering.stitch_run")),
        ] {
            let selected = state.stitch == choice;
            if stitch_tile(ui, p, label, selected, thread_color, tile_w).clicked() && !selected {
                state.stitch = choice;
                state.dirty = true;
            }
        }
    });
    let hint = match state.stitch {
        StitchChoice::Satin => tr("lettering.stitch_satin_hint"),
        StitchChoice::Fill => tr("lettering.stitch_fill_hint"),
        StitchChoice::Running => tr("lettering.stitch_run_hint"),
    };
    widgets::muted_text(ui, p, hint);

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);

    // Thread.
    section_label(ui, p, tr("lettering.thread_label"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = ScreenVec2::new(9.0, 9.0);
        for (index, rgb) in COLORS.iter().enumerate() {
            let name = color_name(index);
            let selected = state.color == ColorChoice::Swatch(index);
            if widgets::swatch_button(ui, p, *rgb, name, selected, ScreenVec2::splat(28.0))
                .clicked()
            {
                state.color = ColorChoice::Swatch(index);
                state.color_changed = true;
            }
        }
        let current = &app.editor().new_thread;
        let current_rgb = current.rgb & 0x00FF_FFFF;
        let name = tr("lettering.color_current");
        let selected = state.color == ColorChoice::Current;
        if widgets::swatch_button(ui, p, current_rgb, name, selected, ScreenVec2::splat(28.0))
            .on_hover_text(format!(
                "{}: {}",
                name,
                widgets::thread_display_name(Some(current))
            ))
            .clicked()
        {
            state.color = ColorChoice::Current;
            state.color_changed = true;
        }
    });

    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);

    // Options.
    let options = [
        (
            tr("lettering.opt_kern"),
            tr("lettering.opt_kern_hint"),
            &mut state.kerning as &mut bool,
        ),
        (
            tr("lettering.opt_under"),
            tr("lettering.opt_under_hint"),
            &mut state.underlay,
        ),
        (
            tr("lettering.opt_tie"),
            tr("lettering.opt_tie_hint"),
            &mut state.tie_letters,
        ),
    ];
    for (label, hint, value) in options {
        if widgets::switch_row(ui, p, label, *value, true).clicked() {
            *value = !*value;
            state.dirty = true;
        }
        widgets::muted_text(ui, p, hint);
        ui.add_space(2.0);
    }
}

fn stitch_tile(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    selected: bool,
    thread_color: Color32,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(ScreenVec2::new(width, 58.0), Sense::click());
    let radius = CornerRadius::same(10);
    let (bg, border) = if selected {
        (p.sel, Stroke::new(1.5, p.acc))
    } else if response.hovered() {
        (p.bg2, Stroke::new(1.0, p.ink3))
    } else {
        (p.panel_solid, Stroke::new(1.0, p.line2))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, bg);
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Outside,
        );
    }
    painter.text(
        Pos2::new(rect.center().x, rect.top() + 20.0),
        Align2::CENTER_CENTER,
        "A",
        fonts::serif(22.0),
        thread_color,
    );
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 11.0),
        Align2::CENTER_CENTER,
        label,
        FontId::new(11.5, FontFamily::Proportional),
        if selected { p.ink } else { p.ink2 },
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    response.accessible_name(label.to_owned())
}

/// Where a preview goes on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PreviewMap {
    /// Where `mid` goes.
    pub(super) center: Pos2,
    pub(super) mid: Vec2,
    /// Points per millimetre.
    pub(super) scale: f32,
}

impl PreviewMap {
    pub(super) fn to_screen(self, point: Vec2) -> Pos2 {
        Pos2::new(
            self.center.x + (point.x - self.mid.x) as f32 * self.scale,
            self.center.y - (point.y - self.mid.y) as f32 * self.scale,
        )
    }
}

fn preview_map(hoop: Rect, bounds: Option<Bounds>) -> PreviewMap {
    let Some(bounds) = bounds else {
        return PreviewMap {
            center: hoop.center(),
            mid: Vec2::ZERO,
            scale: 4.0,
        };
    };
    let width = bounds.width().max(1.0) as f32;
    let height = bounds.height().max(1.0) as f32;
    let inner = hoop.shrink2(hoop.size() * ScreenVec2::new(0.10, 0.10));
    let scale = (inner.width() / (width * 1.15))
        .min(inner.height() / (height * 1.25))
        .max(0.05);
    PreviewMap {
        center: hoop.center(),
        mid: bounds.center(),
        scale,
    }
}

fn center_contents(ui: &mut Ui, state: &mut State, editor: &crate::editor::Editor, p: &Palette) {
    let rect = ui.available_rect_before_wrap();
    let bottom_reserve = 64.0;
    let view = Rect::from_min_max(
        Pos2::new(rect.left() + 20.0, rect.top() + 20.0),
        Pos2::new(rect.right() - 20.0, rect.bottom() - bottom_reserve),
    );
    let max_h = (view.height() * 0.94).max(120.0);
    let max_w = (view.width() * 0.86).max(120.0);
    let ratio = 422.0 / 572.0;
    let (hoop_w, hoop_h) = if max_w / max_h > ratio {
        (max_h * ratio, max_h)
    } else {
        (max_w, max_w / ratio)
    };
    let hoop = Rect::from_center_size(view.center(), ScreenVec2::new(hoop_w, hoop_h));
    let painter = ui.painter().clone();
    painter.rect_filled(hoop, CornerRadius::same(28), p.panel_solid);
    paint_hoop_linen(&painter, hoop, p);
    painter.rect_stroke(
        hoop,
        CornerRadius::same(28),
        Stroke::new(1.0, p.line2),
        StrokeKind::Inside,
    );

    let map = preview_map(hoop, state.preview.bounds);
    let thread = state.thread(editor);
    let color = widgets::thread_color(thread.as_ref());
    let key = DrawnKey {
        map,
        pixels_per_point: painter.pixels_per_point(),
        halo: Color32::from_rgba_unmultiplied(p.ink3.r(), p.ink3.g(), p.ink3.b(), 60),
        core: color,
    };
    let mesh = match &state.drawn {
        Some(drawn) if drawn.key == key => Arc::clone(&drawn.mesh),
        _ => {
            let lines = thin_lines(
                state.preview.lines.iter().map(Vec::as_slice),
                map,
                key.pixels_per_point,
                MAX_SCREEN_SEGMENTS,
            );
            let mut mesh = Mesh::default();
            let halo = Stroke::new(2.2, key.halo);
            stroke_lines(
                ui.ctx(),
                &lines,
                Some(halo),
                Stroke::new(1.3, key.core),
                &mut mesh,
            );
            let mesh = Arc::new(mesh);
            state.drawn = Some(Drawn {
                key,
                mesh: Arc::clone(&mesh),
            });
            mesh
        }
    };
    painter.add(EguiShape::Mesh(mesh));

    if state.preview.empty {
        painter.text(
            hoop.center(),
            Align2::CENTER_CENTER,
            tr("lettering.preview_empty"),
            FontId::new(13.0, FontFamily::Proportional),
            p.ink2,
        );
    }

    // Height bracket on the right of the preview.
    if let Some(bounds) = state.preview.bounds {
        let top = map.to_screen(Vec2::new(bounds.max.x, bounds.max.y));
        let bottom = map.to_screen(Vec2::new(bounds.max.x, bounds.min.y));
        let x = (hoop.right() - 18.0)
            .min(top.x + 26.0)
            .max(hoop.left() + 20.0);
        let stroke = Stroke::new(1.2, p.acc);
        painter.line_segment([Pos2::new(x, top.y), Pos2::new(x, bottom.y)], stroke);
        for y in [top.y, bottom.y] {
            painter.line_segment([Pos2::new(x - 5.0, y), Pos2::new(x + 5.0, y)], stroke);
        }
        let mid = Pos2::new(x + 8.0, (top.y + bottom.y) / 2.0);
        let text = tr_args(
            "lettering.height_value",
            &[("value", &format::length(state.height_mm))],
        );
        let galley = painter.layout_no_wrap(text, FontId::new(10.5, FontFamily::Monospace), p.ink);
        let label_rect = Rect::from_center_size(
            mid + ScreenVec2::new(galley.size().x * 0.5 + 8.0, 0.0),
            ScreenVec2::new(galley.size().x + 16.0, 20.0),
        );
        painter.rect_filled(label_rect, CornerRadius::same(10), p.panel_solid);
        painter.rect_stroke(
            label_rect,
            CornerRadius::same(10),
            Stroke::new(1.0, p.line),
            StrokeKind::Inside,
        );
        let label_pos = Pos2::new(label_rect.left() + 8.0, label_rect.top() + 4.0);
        painter.galley(label_pos, galley, p.ink);
    }

    let preview_response = ui.interact(
        hoop,
        ui.scope_id().with("lettering_preview"),
        Sense::hover(),
    );
    preview_response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Image,
            true,
            tr_args(
                "lettering.preview_name",
                &[("height", &format::length(state.height_mm))],
            ),
        )
    });

    // Statistics pill at the bottom left.
    let points = format::count(state.preview.stitches);
    let points_text = tr_args("lettering.stat_points", &[("points", &points)]);
    let (width_value, height_value) = state.preview.bounds.map_or_else(
        || (String::from("0"), String::from("0")),
        |bounds| {
            (
                format::length(bounds.width()),
                format::length(bounds.height()),
            )
        },
    );
    let size_text = tr_args(
        "lettering.stat_size",
        &[("width", &width_value), ("height", &height_value)],
    );
    let minutes = state.preview.minutes.to_string();
    let minutes_text = tr_args("lettering.stat_minutes", &[("minutes", &minutes)]);
    let mut summary = format!("{points_text}   \u{b7}   {size_text}   \u{b7}   {minutes_text}");
    // The preview is fitted to the view, not to scale: say it when the text
    // does not fit the hoop of the design.
    let hoop_size = &editor.document().hoop;
    let too_big = state.preview.bounds.is_some_and(|bounds| {
        bounds.width() > hoop_size.width_mm || bounds.height() > hoop_size.height_mm
    });
    if too_big {
        let warning = tr_args(
            "lettering.stat_too_big",
            &[
                ("width", &format::length(hoop_size.width_mm)),
                ("height", &format::length(hoop_size.height_mm)),
            ],
        );
        summary = format!("{summary}   \u{b7}   {warning}");
    }
    let summary_color = if too_big { p.warn } else { p.ink2 };
    let pill = Rect::from_min_size(
        Pos2::new(rect.left() + 16.0, rect.bottom() - 46.0),
        ScreenVec2::new(
            painter
                .layout_no_wrap(
                    summary.clone(),
                    FontId::new(11.0, FontFamily::Monospace),
                    summary_color,
                )
                .size()
                .x
                + 28.0,
            28.0,
        ),
    );
    painter.rect_filled(pill, CornerRadius::same(14), p.panel);
    painter.rect_stroke(
        pill,
        CornerRadius::same(14),
        Stroke::new(1.0, p.line),
        StrokeKind::Inside,
    );
    painter.text(
        pill.left_center() + ScreenVec2::new(14.0, 0.0),
        Align2::LEFT_CENTER,
        summary.as_str(),
        FontId::new(11.0, FontFamily::Monospace),
        summary_color,
    );
    let pill_response = ui.interact(pill, ui.scope_id().with("lettering_stats"), Sense::hover());
    pill_response.widget_info(|| WidgetInfo::labeled(Role::Label, true, summary.as_str()));
    let _ = pill_response.accessible_name(summary);
}

fn paint_hoop_linen(painter: &Painter, rect: Rect, p: &Palette) {
    let inner = rect.shrink(14.0);
    let step = 18.0;
    let mut x = inner.left();
    while x <= inner.right() {
        painter.line_segment(
            [Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())],
            Stroke::new(1.0, p.line),
        );
        x += step;
    }
    let mut y = inner.top();
    while y <= inner.bottom() {
        painter.line_segment(
            [Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)],
            Stroke::new(1.0, p.line),
        );
        y += step;
    }
    let dashed = Stroke::new(1.0, p.line2);
    for shape in EguiShape::dashed_line(
        &[
            inner.left_top(),
            inner.right_top(),
            inner.right_bottom(),
            inner.left_bottom(),
            inner.left_top(),
        ],
        dashed,
        4.0,
        4.0,
    ) {
        painter.add(shape);
    }
}

fn banners(
    ctx: &egui::Context,
    app: &mut RicuciApp,
    state: &mut State,
    p: &Palette,
    min_height: Option<f64>,
    style_lower: &str,
) {
    let too_small =
        state.kind == Kind::Text && min_height.is_some_and(|min| state.height_mm < min - 1e-9);
    let font_missing = state.preview.font_missing;
    let missing = !state.preview.missing.is_empty();
    if !too_small && !font_missing && !missing {
        return;
    }
    let content = ctx.content_rect();
    let mut set_height: Option<f64> = None;
    let mut redownload = false;
    egui::Area::new(egui::Id::unique("lettering_banners"))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(Pos2::new(content.center().x, HEADER_HEIGHT + 14.0))
        .show(ctx, |ui| {
            ui.set_max_width(580.0);
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if too_small && let Some(min) = min_height {
                    let min_text = format::length(min);
                    let warning = tr_args(
                        "lettering.warning_too_small",
                        &[("min", &min_text), ("style", style_lower)],
                    );
                    Frame::NONE
                        .fill(p.panel_solid)
                        .stroke(Stroke::new(1.0, p.warn))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let _ =
                                    check::badge_widget(ui, tr("lettering.warning_badge"), p.warn);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(warning.as_str())
                                            .font(FontId::new(13.0, FontFamily::Proportional))
                                            .color(p.ink),
                                    )
                                    .wrap(),
                                );
                                let button_label =
                                    tr_args("lettering.to_min", &[("min", &min_text)]);
                                let button = ui
                                    .add(theme::small_button(button_label.as_str()))
                                    .accessible_name(button_label.as_str());
                                if button.clicked() {
                                    set_height = Some(min);
                                }
                            });
                        });
                }
                if font_missing {
                    Frame::NONE
                        .fill(p.panel_solid)
                        .stroke(Stroke::new(1.0, p.err))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(tr("lettering.font_missing"))
                                            .font(FontId::new(13.0, FontFamily::Proportional))
                                            .color(p.ink),
                                    )
                                    .wrap(),
                                );
                                if matches!(state.font, FontRef::Library { .. }) {
                                    let label = tr("lettering.redownload");
                                    if ui
                                        .add(theme::small_button(label))
                                        .accessible_name(label)
                                        .clicked()
                                    {
                                        redownload = true;
                                    }
                                }
                            });
                        });
                }
                if missing {
                    let chars = state
                        .preview
                        .missing
                        .iter()
                        .map(char::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    let text = tr_args("lettering.missing_glyphs", &[("chars", &chars)]);
                    Frame::NONE
                        .fill(p.panel_solid)
                        .stroke(Stroke::new(1.0, p.warn))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text.as_str())
                                        .font(FontId::new(13.0, FontFamily::Proportional))
                                        .color(p.ink),
                                )
                                .wrap(),
                            );
                        });
                }
            });
        });
    if let Some(min) = set_height {
        state.height_mm = min.clamp(HEIGHT_MIN_MM, HEIGHT_MAX_MM);
        state.dirty = true;
    }
    if redownload {
        app.fonts_online.redownload(&state.font);
    }
}

fn shifted_shape(mut shape: Shape, delta: Vec2) -> Shape {
    for node in &mut shape.nodes {
        node.pos += delta;
    }
    shape
}

fn text_object(
    state: &State,
    id: ObjectId,
    name: String,
    thread: Option<Thread>,
    origin: Vec2,
) -> Object {
    Object {
        id,
        name,
        thread,
        body: ObjectBody::Text(TextObject {
            spec: state.spec(),
            stitch: state.stitch(),
            placement: Placement {
                origin,
                angle_deg: 0.0,
            },
        }),
    }
}

fn apply_text(app: &mut RicuciApp, state: &State) -> bool {
    let Some(id) = state.target else {
        return false;
    };
    let old_thread = {
        let Some(object) = app.editor().document().object(id) else {
            return false;
        };
        if !matches!(object.body, ObjectBody::Text(_)) {
            return false;
        }
        object.thread.clone()
    };
    let spec = state.spec();
    let stitch = state.stitch();
    let thread = state.thread(app.editor());
    let command = if old_thread != thread {
        let mut commands = vec![Command::SetText { id, spec, stitch }];
        if let Some(thread) = thread {
            commands.push(Command::SetThread {
                ids: vec![id],
                thread,
            });
        } else {
            return false;
        }
        Command::Batch(commands)
    } else {
        Command::SetText { id, spec, stitch }
    };
    let ok = app.execute_command(command, CommandKind::Text);
    if ok {
        let editor = app.editor_mut();
        editor.set_selection(vec![id]);
        let _ = editor.refresh();
    }
    ok
}

fn insert_into_drawing(app: &mut RicuciApp, state: &State) -> bool {
    let spec = state.spec();
    let font = app.editor().fonts().get(&spec.font);
    let frames = frame_shapes(state, &spec, font);
    let count = 1 + frames.len();
    let ids = app.editor().document().new_ids(count);
    if ids.len() != count {
        return false;
    }
    let Some(&text_id) = ids.first() else {
        return false;
    };
    let n = (text_id.0 + 1).to_string();
    let base_name = match state.kind {
        Kind::Text => tr_args("lettering.object_text", &[("n", &n)]),
        Kind::Monogram => tr_args("lettering.object_monogram", &[("n", &n)]),
    };
    let thread = state
        .thread(app.editor())
        .unwrap_or_else(|| app.editor().new_thread.clone());
    let delta = state
        .preview
        .bounds
        .map_or(Vec2::ZERO, |bounds| -bounds.center());
    let text = text_object(
        state,
        text_id,
        base_name.clone(),
        Some(thread.clone()),
        delta,
    );

    if frames.is_empty() {
        return match app.editor_mut().add_object(text) {
            Ok(_) => {
                let editor = app.editor_mut();
                editor.set_selection(vec![text_id]);
                let _ = editor.refresh();
                true
            }
            Err(err) => {
                app.show_command_error(&err);
                false
            }
        };
    }

    let mut objects = vec![text];
    for (index, (shape, stitch)) in frames.into_iter().enumerate() {
        let Some(&id) = ids.get(index + 1) else {
            return false;
        };
        let frame_n = (index + 1).to_string();
        let name = tr_args(
            "lettering.frame_object",
            &[("name", &base_name), ("n", &frame_n)],
        );
        objects.push(Object {
            id,
            name,
            thread: Some(thread.clone()),
            body: ObjectBody::Shape {
                shape: shifted_shape(shape, delta),
                stitch,
                contours: Vec::new(),
                knockouts: Vec::new(),
            },
        });
    }

    match app.editor_mut().add_objects(objects) {
        Ok(()) => {
            app.clear_undo_notice();
            let editor = app.editor_mut();
            editor.set_selection(ids);
            let _ = editor.refresh();
            true
        }
        Err(err) => {
            app.show_command_error(&err);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thin(points: &[(f32, f32)]) -> Vec<Pos2> {
        let mut out = Vec::new();
        let points = points.iter().map(|&(x, y)| Pos2::new(x, y));
        thin_line(points, 0.25, &mut out);
        out
    }

    #[test]
    fn the_frames_keep_clear_of_the_initials_in_every_font() {
        let clearance = FRAME_SATIN_WIDTH_MM / 2.0 + 2.0;
        for builtin in BuiltinFont::ALL {
            let font = Font::builtin(builtin).expect("built-in font");
            let mut state = State::defaults(builtin);
            state.kind = Kind::Monogram;
            let spec = state.spec();
            let rings = monogram_rings(Some(&font), &spec);
            let bounds = rings_bounds(&rings).expect("initials");
            for frame in [FrameKind::Oval, FrameKind::Diamond, FrameKind::Shield] {
                state.frame = frame;
                let shapes = frame_shapes(&state, &spec, Some(&font));
                let outline = shapes[0].0.outline(0.1).expect("frame outline");
                assert!(
                    frame_clears(&outline, &rings, clearance - 0.05),
                    "{builtin:?} {frame:?} cuts the letters"
                );
                // Never beyond the frame around the corners of the box,
                // twice its size.
                let frame_bounds = rings_bounds(&[outline]).expect("bounds");
                assert!(
                    frame_bounds.width() <= 2.0 * (bounds.width() + 2.0 * clearance) + 1e-9,
                    "{builtin:?} {frame:?}: {} mm wide",
                    frame_bounds.width()
                );
            }
        }
    }

    #[test]
    fn a_straight_row_keeps_its_ends_only() {
        let row: Vec<(f32, f32)> = (0..500).map(|i| (i as f32 * 0.3, 7.0)).collect();
        assert_eq!(
            thin(&row),
            [Pos2::new(0.0, 7.0), Pos2::new(499.0 * 0.3, 7.0)]
        );
    }

    #[test]
    fn turns_and_ways_back_stay() {
        let points = [(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (2.0, 0.0), (2.0, 9.0)];
        let expected = [(0.0, 0.0), (10.0, 0.0), (2.0, 0.0), (2.0, 9.0)];
        assert_eq!(thin(&points), expected.map(|(x, y)| Pos2::new(x, y)));
        assert_eq!(thin(&[(1.0, 1.0)]).len(), 1);
        assert!(thin(&[]).is_empty());
    }

    #[test]
    fn a_curve_stays_within_the_tolerance() {
        let circle: Vec<(f32, f32)> = (0..=4000)
            .map(|i| (i as f32 / 4000.0 * std::f32::consts::TAU).sin_cos())
            .map(|(sin, cos)| (cos * 100.0, sin * 100.0))
            .collect();
        let kept = thin(&circle);
        assert!(kept.len() < 200, "{}", kept.len());
        for pair in kept.windows(2) {
            let middle = pair[0] + (pair[1] - pair[0]) * 0.5;
            assert!((middle.to_vec2().length() - 100.0).abs() < 0.6);
        }
    }

    #[test]
    fn dense_lines_fit_the_screen_and_still_cover_it() {
        // 4000 rows on 100 mm, each back and forth between the sides.
        let rows: Vec<Vec2> = (0..4000)
            .flat_map(|i| {
                let y = f64::from(i) * 0.025;
                let x = if i % 2 == 0 { 0.0 } else { 100.0 };
                [Vec2::new(x, y), Vec2::new(100.0 - x, y)]
            })
            .collect();
        let map = PreviewMap {
            center: Pos2::ZERO,
            mid: Vec2::ZERO,
            scale: 2.0,
        };
        let all = thin_lines([rows.as_slice()].into_iter(), map, 1.0, 100_000);
        assert!(all.segments >= 4000);
        let few = thin_lines([rows.as_slice()].into_iter(), map, 1.0, 1000);
        assert!(few.segments <= 1000, "{}", few.segments);
        // No gap of more than two pixels between the rows that are left.
        let mut ys: Vec<f32> = few.runs.iter().flatten().map(|p| p.y).collect();
        ys.sort_by(f32::total_cmp);
        assert!(ys.windows(2).all(|w| w[1] - w[0] <= 2.0));
        assert!(ys[0] <= -198.0 && ys[ys.len() - 1] >= -1.0);
    }
}
