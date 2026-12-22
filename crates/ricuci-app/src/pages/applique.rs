// SPDX-License-Identifier: AGPL-3.0-or-later

//! Guided appliqué (ADR 0020, mockup `Applique.dc.html`): shape (the selected
//! closed shape or a preset), method, border, width, fabric preview, automatic
//! stops, the passes step by step, cut shape export.
//!
//! The work of a frame follows the rules of [`super::lettering`]: the preview
//! is made once per change and waits for a pause while the width of a heavy
//! border moves; the fabric and the stitches are one mesh ([`Drawn`]), made
//! again only when what it shows changes; the state keeps what is heavy
//! behind an [`Arc`].

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::epaint::Tessellator;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin,
    Mesh, Modifiers, Painter, Pos2, Rect, Response, RichText, Role, Sense, Shape as EguiShape,
    Stroke, StrokeKind, Ui, Vec2 as ScreenVec2, WidgetInfo,
};
use ricuci_doc::machine::Command as MachineCommand;
use ricuci_doc::text::glyph_shapes;
use ricuci_doc::{
    AppliqueBorder, AppliqueMethod, AppliqueParams, Bounds, BuiltinFont, Command, CommandKind,
    Contour, ContourRole, Document, Font, Object, ObjectBody, ObjectId, Shape, StitchCache,
    StitchSpec, Thread, Vec2,
};

use crate::app::RicuciApp;
use crate::files;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::icons::{self, data, extra};
use crate::pages::Page;
use crate::pages::lettering::{
    HEAVY_STITCHES, PAUSE_S, PreviewMap, ScreenLines, stroke_lines, thin_lines,
};
use crate::panels::{check, widgets};
use crate::theme::{self, Palette};

const HEADER_HEIGHT: f32 = 52.0;
const LEFT_WIDTH: f32 = 320.0;
const RIGHT_WIDTH: f32 = 360.0;
const BORDER_MIN_MM: f64 = 1.0;
const BORDER_MAX_MM: f64 = 6.0;
const BORDER_STEP_MM: f64 = 0.5;
const STITCHES_PER_MINUTE: f64 = 700.0;
/// Largest number of segments one pass keeps on the screen.
const MAX_PASS_SEGMENTS: usize = 25_000;
/// Largest number of dashes of the outline of the shape; past it, solid.
const MAX_DASHES: f32 = 4_000.0;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_applique_state")
}

/// The shape source chosen in the left column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShapeSource {
    Selected,
    Heart,
    Star,
    Circle,
    Letter,
}

/// Fabric shown in the preview only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fabric {
    Pois,
    Checks,
    Jeans,
    Solid,
}

/// Snapshot of the selected closed shape captured when the page opens.
#[derive(Clone, Debug)]
struct SelectedShape {
    id: ObjectId,
    index: usize,
    shape: Shape,
    contours: Vec<Contour>,
}

/// One pass of true stitches, ready to be drawn in the preview.
#[derive(Clone, Debug, Default)]
struct PassDraw {
    lines: Vec<Vec<Vec2>>,
    stitches: usize,
}

/// What a step is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepKind {
    Place,
    Lay,
    Tack,
    Trim,
    Border,
}

impl StepKind {
    fn is_stop(self) -> bool {
        matches!(self, Self::Lay | Self::Trim)
    }
}

/// One step of the sequence, with its true stitch count.
#[derive(Clone, Debug)]
struct StepOut {
    kind: StepKind,
    pass: Option<usize>,
    stitches: usize,
}

/// The appliqué preview and its statistics.
#[derive(Clone, Debug, Default)]
struct Preview {
    object: Option<Object>,
    passes: Vec<PassDraw>,
    steps: Vec<StepOut>,
    total_stitches: usize,
    stop_count: usize,
    minutes: usize,
    valid: bool,
    rings: Vec<Vec<Vec2>>,
    bounds_mm: Option<Bounds>,
}

/// What the mesh of the hoop was made from, besides the preview.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DrawnKey {
    map: PreviewMap,
    pixels_per_point: f32,
    step: usize,
    fabric: Fabric,
    /// The colours of the palette it uses.
    colors: [Color32; 4],
}

/// The shape, the fabric and the stitches of a step on the screen.
#[derive(Clone, Debug)]
struct Drawn {
    key: DrawnKey,
    mesh: Arc<Mesh>,
}

/// Persistent state of the page between frames.
#[derive(Clone, Debug)]
struct State {
    last_frame: u64,
    selected: Option<SelectedShape>,
    shape: ShapeSource,
    letter: String,
    method: AppliqueMethod,
    border: AppliqueBorder,
    border_width: f64,
    fabric: Fabric,
    stops: bool,
    step: usize,
    dirty: bool,
    /// Time of the last change of the border width that the preview has not
    /// followed yet.
    pending: Option<f64>,
    preview: Arc<Preview>,
    drawn: Option<Drawn>,
    /// The stitches of the preview thinned to the screen, by pass, and where
    /// they go.
    thinned: Option<(PreviewMap, f32, Arc<Vec<ScreenLines>>)>,
}

impl State {
    fn fresh(editor: &crate::editor::Editor) -> Self {
        let selected = capture_selected(editor);
        let shape = if selected.is_some() {
            ShapeSource::Selected
        } else {
            ShapeSource::Heart
        };
        let mut state = Self {
            last_frame: 0,
            selected,
            shape,
            letter: "A".to_owned(),
            method: AppliqueMethod::TrimInHoop,
            border: AppliqueBorder::Satin,
            border_width: 3.0,
            fabric: Fabric::Pois,
            stops: true,
            step: 0,
            dirty: true,
            pending: None,
            preview: Arc::default(),
            drawn: None,
            thinned: None,
        };
        state.rebuild();
        state
    }

    fn rebuild(&mut self) {
        let preview = build_preview(self);
        let max = preview.steps.len().saturating_sub(1);
        self.step = self.step.min(max);
        self.preview = Arc::new(preview);
        self.drawn = None;
        self.thinned = None;
        self.dirty = false;
        self.pending = None;
    }

    /// Makes the preview follow the changes; a new border width on a heavy
    /// preview waits for a pause.
    fn sync(&mut self, ctx: &egui::Context) {
        let wait = self
            .pending
            .map(|since| since + PAUSE_S - ctx.input(|input| input.time));
        match wait {
            Some(wait) if wait > 0.0 && !self.dirty => {
                ctx.request_repaint_after(Duration::from_secs_f64(wait));
            }
            Some(_) => self.rebuild(),
            None if self.dirty || self.preview.steps.is_empty() => self.rebuild(),
            None => {}
        }
    }

    /// Makes the preview now if a change is waiting: before it is used.
    fn settle(&mut self) {
        if self.dirty || self.pending.is_some() {
            self.rebuild();
        }
    }
}

/// A snapshot of the single selected closed shape, when it can become an
/// appliqué (closed, no added contours, no linked knockouts).
fn capture_selected(editor: &crate::editor::Editor) -> Option<SelectedShape> {
    let selection = editor.selection();
    if selection.len() != 1 {
        return None;
    }
    let id = selection[0];
    let doc = editor.document();
    let index = doc.index_of(id)?;
    let object = doc.object(id)?;
    let ObjectBody::Shape {
        shape,
        contours,
        knockouts,
        ..
    } = &object.body
    else {
        return None;
    };
    if !shape.closed
        || shape.to_path().is_none()
        || !knockouts.is_empty()
        || contours.iter().any(|c| c.role == ContourRole::Add)
    {
        return None;
    }
    Some(SelectedShape {
        id,
        index,
        shape: shape.clone(),
        contours: contours.clone(),
    })
}

fn params_for(state: &State) -> AppliqueParams {
    AppliqueParams {
        method: state.method,
        border: state.border,
        border_width: state.border_width,
        auto_stops: state.stops,
        ..AppliqueParams::default()
    }
}

/// Geometry of the chosen shape in model millimetres, y up; presets are
/// centred on the hoop centre.
fn geometry_for(state: &State) -> Option<(Shape, Vec<Contour>)> {
    match state.shape {
        ShapeSource::Selected => {
            let selected = state.selected.as_ref()?;
            Some((selected.shape.clone(), selected.contours.clone()))
        }
        ShapeSource::Heart => Some(centered(Shape::heart(Vec2::ZERO, 25.0, 22.5), Vec::new())),
        ShapeSource::Star => Some(centered(
            Shape::star(Vec2::ZERO, 25.0, 24.0, 5, 0.42),
            Vec::new(),
        )),
        ShapeSource::Circle => Some(centered(Shape::ellipse(Vec2::ZERO, 24.0, 24.0), Vec::new())),
        ShapeSource::Letter => {
            let ch = state.letter.trim().chars().next()?;
            let font = Font::builtin(BuiltinFont::BebasNeue).ok()?;
            let (shape, contours) = glyph_shapes(&font, ch, 42.0).into_iter().next()?;
            Some(centered(shape, contours))
        }
    }
}

fn centered(mut shape: Shape, mut contours: Vec<Contour>) -> (Shape, Vec<Contour>) {
    let Some(path) = shape.to_path() else {
        return (shape, contours);
    };
    let Some(vertices) = ricuci_doc::flatten(&path, 0.05) else {
        return (shape, contours);
    };
    let Some(first) = vertices.first() else {
        return (shape, contours);
    };
    let mut bounds = Bounds::point(first.point);
    for vertex in &vertices {
        bounds = bounds.including(vertex.point);
    }
    let center = bounds.center();
    for node in &mut shape.nodes {
        node.pos -= center;
    }
    for contour in &mut contours {
        for node in &mut contour.shape.nodes {
            node.pos -= center;
        }
    }
    (shape, contours)
}

fn build_object(
    state: &State,
    id: ObjectId,
    name: String,
    thread: Option<Thread>,
) -> Option<Object> {
    let (shape, contours) = geometry_for(state)?;
    Some(Object {
        id,
        name,
        thread,
        body: ObjectBody::Shape {
            shape,
            stitch: StitchSpec::Applique(params_for(state)),
            contours,
            knockouts: Vec::new(),
        },
    })
}

fn step_specs(method: AppliqueMethod) -> Vec<(StepKind, Option<usize>)> {
    match method {
        AppliqueMethod::TrimInHoop => vec![
            (StepKind::Place, Some(0)),
            (StepKind::Lay, None),
            (StepKind::Tack, Some(1)),
            (StepKind::Trim, None),
            (StepKind::Border, Some(2)),
        ],
        AppliqueMethod::PreCut => vec![
            (StepKind::Place, Some(0)),
            (StepKind::Lay, None),
            (StepKind::Tack, Some(1)),
            (StepKind::Border, Some(2)),
        ],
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

fn build_preview(state: &State) -> Preview {
    let specs = step_specs(state.method);
    let stop_count = specs.iter().filter(|(kind, _)| kind.is_stop()).count();
    let Some(object) = build_object(state, ObjectId(0), String::new(), None) else {
        return Preview {
            stop_count,
            steps: specs
                .into_iter()
                .map(|(kind, pass)| StepOut {
                    kind,
                    pass,
                    stitches: 0,
                })
                .collect(),
            ..Preview::default()
        };
    };

    let rings = rings_of(&object);
    let mut doc = Document::new();
    doc.objects.push(object.clone());
    doc.next_id = 1;
    let output = doc.to_machine(&mut StitchCache::new());

    let mut passes: Vec<PassDraw> = vec![PassDraw::default()];
    let mut previous_command: Option<MachineCommand> = None;
    let mut stitches_total = 0_usize;
    let mut valid = output.skipped.is_empty();
    for record in &output.design.records {
        let point = Vec2::new(record.x / 10.0, -record.y / 10.0);
        match record.command {
            MachineCommand::Stitch => {
                stitches_total = stitches_total.saturating_add(1);
                if let Some(pass) = passes.last_mut() {
                    pass.stitches = pass.stitches.saturating_add(1);
                    if previous_command == Some(MachineCommand::Stitch) {
                        if let Some(line) = pass.lines.last_mut() {
                            line.push(point);
                        } else {
                            pass.lines.push(vec![point]);
                        }
                    } else {
                        pass.lines.push(vec![point]);
                    }
                }
            }
            MachineCommand::Stop | MachineCommand::ColorChange => {
                passes.push(PassDraw::default());
            }
            MachineCommand::Jump | MachineCommand::Trim | MachineCommand::End => {}
        }
        previous_command = Some(record.command);
    }
    let expected_passes = if state.method == AppliqueMethod::TrimInHoop {
        3
    } else {
        2
    };
    if passes.len() != expected_passes || stitches_total == 0 {
        valid = false;
    }
    let steps: Vec<StepOut> = specs
        .into_iter()
        .map(|(kind, pass)| StepOut {
            kind,
            pass,
            stitches: pass
                .and_then(|i| passes.get(i))
                .map_or(0, |pass| pass.stitches),
        })
        .collect();
    let bounds_mm = preview_bounds(&rings, &passes);
    Preview {
        object: Some(object),
        passes,
        steps,
        total_stitches: stitches_total,
        stop_count,
        minutes: estimated_minutes(stitches_total),
        valid,
        rings,
        bounds_mm,
    }
}

fn rings_of(object: &Object) -> Vec<Vec<Vec2>> {
    let ObjectBody::Shape {
        shape, contours, ..
    } = &object.body
    else {
        return Vec::new();
    };
    let mut rings = Vec::new();
    for contour in std::iter::once(shape).chain(contours.iter().map(|c| &c.shape)) {
        let Some(mut points) = contour.outline(0.05) else {
            continue;
        };
        if points.len() >= 2 && points.first() == points.last() {
            points.pop();
        }
        if points.len() >= 3 {
            rings.push(points);
        }
    }
    rings
}

fn preview_bounds(rings: &[Vec<Vec2>], passes: &[PassDraw]) -> Option<Bounds> {
    let mut points = rings.iter().flat_map(|ring| ring.iter().copied()).chain(
        passes
            .iter()
            .flat_map(|pass| pass.lines.iter().flat_map(|line| line.iter().copied())),
    );
    let first = points.next()?;
    let mut bounds = Bounds::point(first);
    for point in points {
        bounds = bounds.including(point);
    }
    Some(bounds)
}

fn step_title(kind: StepKind, method: AppliqueMethod) -> &'static str {
    match kind {
        StepKind::Place => tr("applique.step_place_title"),
        StepKind::Lay => match method {
            AppliqueMethod::TrimInHoop => tr("applique.step_lay_trim_title"),
            AppliqueMethod::PreCut => tr("applique.step_lay_precut_title"),
        },
        StepKind::Tack => tr("applique.step_tack_title"),
        StepKind::Trim => tr("applique.step_trim_title"),
        StepKind::Border => tr("applique.step_border_title"),
    }
}

fn step_text(kind: StepKind, method: AppliqueMethod) -> &'static str {
    match kind {
        StepKind::Place => tr("applique.step_place_text"),
        StepKind::Lay => match method {
            AppliqueMethod::TrimInHoop => tr("applique.step_lay_trim_text"),
            AppliqueMethod::PreCut => tr("applique.step_lay_precut_text"),
        },
        StepKind::Tack => match method {
            AppliqueMethod::TrimInHoop => tr("applique.step_tack_trim_text"),
            AppliqueMethod::PreCut => tr("applique.step_tack_precut_text"),
        },
        StepKind::Trim => tr("applique.step_trim_text"),
        StepKind::Border => match method {
            AppliqueMethod::TrimInHoop => tr("applique.step_border_trim_text"),
            AppliqueMethod::PreCut => tr("applique.step_border_precut_text"),
        },
    }
}

fn stop_text(kind: StepKind, method: AppliqueMethod) -> &'static str {
    match kind {
        StepKind::Lay => match method {
            AppliqueMethod::TrimInHoop => tr("applique.stop_lay_trim"),
            AppliqueMethod::PreCut => tr("applique.stop_lay_precut"),
        },
        StepKind::Trim => tr("applique.stop_trim"),
        _ => "",
    }
}

fn step_meta(state: &State, step: &StepOut) -> String {
    match step.kind {
        StepKind::Place => tr_args(
            "applique.meta_place",
            &[("points", &format::count(step.stitches))],
        ),
        StepKind::Tack => tr_args(
            "applique.meta_tack",
            &[("points", &format::count(step.stitches))],
        ),
        StepKind::Border => tr_args(
            "applique.meta_border",
            &[("points", &format::count(step.stitches))],
        ),
        StepKind::Lay | StepKind::Trim => {
            if step.kind.is_stop() && !state.stops {
                tr("applique.meta_stop_manual").to_owned()
            } else {
                tr("applique.meta_stop").to_owned()
            }
        }
    }
}

fn cut_file_name(document_name: &str) -> String {
    let native = files::proposed_native_name(document_name);
    let stem = native.strip_suffix(".ric").unwrap_or(&native);
    format!("{stem}-taglio.svg")
}

fn prepare_cut_state(state: &State, document_name: &str) -> Option<(String, String)> {
    let object = build_object(state, ObjectId(0), String::new(), None)?;
    let svg = ricuci_doc::applique::cut_svg(&object)?;
    Some((cut_file_name(document_name), svg))
}

/// Prepares the cut shape of the appliqué in preparation on the page: the
/// file name (`<document>-taglio.svg`) and the SVG of `applique::cut_svg`.
/// `None` when the page is not open or the shape has no outline.
#[must_use]
pub fn prepare_cut_svg(ctx: &egui::Context, app: &RicuciApp) -> Option<(String, String)> {
    let state = ctx.data(|data| data.get_temp::<State>(state_id()))?;
    prepare_cut_state(&state, app.document_name())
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
    state.sync(&ctx);

    let mut header_action = None;
    egui::Panel::top("applique_header")
        .exact_size(HEADER_HEIGHT)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            header_contents(ui, app, &state, palette, &mut header_action);
        });

    egui::Panel::left("applique_left")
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
                .show(ui, |ui| left_contents(ui, &mut state, palette));
        });

    state.sync(&ctx);

    egui::Panel::right("applique_right")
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
            right_contents(ui, &mut state, palette);
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.stage))
        .show(ui, |ui| center_contents(ui, &mut state, palette));

    let mut leave = header_action == Some(HeaderAction::Cancel);
    let export = header_action == Some(HeaderAction::Export);
    let mut insert = header_action == Some(HeaderAction::Insert);
    if !app.palette.open {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            leave = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            insert = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft)) {
            state.step = state.step.saturating_sub(1);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight)) {
            let last = state.preview.steps.len().saturating_sub(1);
            state.step = state.step.saturating_add(1).min(last);
        }
    }

    if leave {
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }
    if export || insert {
        state.settle();
    }
    if export
        && state.preview.valid
        && let Some((name, svg)) = prepare_cut_state(&state, app.document_name())
    {
        app.save_cut_svg(&ctx, name, svg.into_bytes());
    }
    if insert && state.preview.valid && insert_into_drawing(app, &state) {
        ctx.data_mut(|data| data.remove::<State>(id));
        return;
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderAction {
    Cancel,
    Export,
    Insert,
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
    app: &mut RicuciApp,
    state: &State,
    p: &Palette,
    action: &mut Option<HeaderAction>,
) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let cancel = ui
            .add(theme::small_button(tr("applique.cancel")))
            .accessible_name(tr("applique.cancel"));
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
                RichText::new(tr("applique.title"))
                    .font(fonts::sans_medium(15.0))
                    .color(p.ink),
            )
            .selectable(false),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let can_insert = state.preview.valid;
            let can_export = state.preview.valid && state.preview.object.is_some();
            let insert = ui
                .add_enabled(can_insert, primary_button(p, tr("applique.insert")))
                .accessible_name(tr("applique.insert"));
            if insert.clicked() {
                *action = Some(HeaderAction::Insert);
            }
            let export = ui
                .add_enabled(can_export, theme::button(tr("applique.export")))
                .accessible_name(tr("applique.export"));
            if export.clicked() {
                *action = Some(HeaderAction::Export);
            }
        });
    });
}

fn section_label(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        )
        .selectable(false),
    );
}

fn left_contents(ui: &mut Ui, state: &mut State, p: &Palette) {
    ui.spacing_mut().item_spacing = ScreenVec2::new(8.0, 8.0);

    section_label(ui, p, tr("applique.section_shape"));
    let gap = 8.0;
    let cell = ((ui.available_width() - 3.0 * gap) / 4.0).max(40.0);
    let mut tiles: Vec<(ShapeSource, &'static str, &'static data::Icon)> = Vec::new();
    if state.selected.is_some() {
        tiles.push((
            ShapeSource::Selected,
            tr("applique.shape_selected"),
            &data::TOOL_SHAPES,
        ));
    }
    tiles.push((
        ShapeSource::Heart,
        tr("applique.shape_heart"),
        &extra::SHAPE_HEART,
    ));
    tiles.push((
        ShapeSource::Star,
        tr("applique.shape_star"),
        &extra::SHAPE_STAR,
    ));
    tiles.push((
        ShapeSource::Circle,
        tr("applique.shape_circle"),
        &extra::SHAPE_ELLIPSE,
    ));
    tiles.push((
        ShapeSource::Letter,
        tr("applique.shape_letter"),
        &data::LINK_TEXT,
    ));
    for row in tiles.chunks(4) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &(source, label, icon) in row {
                let selected = state.shape == source;
                let response = shape_tile(ui, p, label, icon, selected, cell);
                if response.clicked() && !selected {
                    state.shape = source;
                    state.dirty = true;
                }
            }
        });
    }

    if state.shape == ShapeSource::Letter {
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.letter)
                .char_limit(1)
                .desired_width(52.0)
                .hint_text("A"),
        );
        let response = response.accessible_name(tr("applique.letter_field"));
        if response.changed() {
            let cleaned: String = state
                .letter
                .chars()
                .filter(|c| !c.is_whitespace())
                .take(1)
                .collect::<String>()
                .to_uppercase()
                .chars()
                .take(1)
                .collect();
            if cleaned != state.letter {
                state.letter = cleaned;
            }
            state.dirty = true;
        }
    }

    ui.add_space(6.0);
    section_label(ui, p, tr("applique.section_method"));
    for method in [AppliqueMethod::TrimInHoop, AppliqueMethod::PreCut] {
        let (title, hint) = match method {
            AppliqueMethod::TrimInHoop => {
                (tr("applique.method_trim"), tr("applique.method_trim_hint"))
            }
            AppliqueMethod::PreCut => (
                tr("applique.method_precut"),
                tr("applique.method_precut_hint"),
            ),
        };
        let selected = state.method == method;
        if method_card(ui, p, title, hint, selected).clicked() && !selected {
            state.method = method;
            state.step = 0;
            state.dirty = true;
        }
    }

    ui.add_space(6.0);
    section_label(ui, p, tr("applique.section_border"));
    let border_gap = 4.0;
    let border_w = ((ui.available_width() - 2.0 * border_gap) / 3.0).max(40.0);
    let borders = [
        (AppliqueBorder::Satin, tr("applique.border_satin")),
        (AppliqueBorder::Blanket, tr("applique.border_blanket")),
        (AppliqueBorder::Zigzag, tr("applique.border_zigzag")),
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = border_gap;
        for (border, label) in borders {
            let selected = state.border == border;
            let response = ui
                .add_sized(
                    [border_w, 30.0],
                    theme::small_button(label).selected(selected),
                )
                .accessible_name(label);
            if response.clicked() && !selected {
                state.border = border;
                state.dirty = true;
            }
        }
    });

    let value = format::number(state.border_width, 1);
    let value_text = tr_args("applique.border_width_value", &[("value", &value)]);
    paint_label_row(ui, p, tr("applique.border_width"), &value_text);
    let width_label = tr("applique.border_width");
    let slider = ui
        .add(
            egui::Slider::new(&mut state.border_width, BORDER_MIN_MM..=BORDER_MAX_MM)
                .step_by(BORDER_STEP_MM)
                .show_value(false),
        )
        .accessible_name(width_label);
    if slider.changed() {
        let snapped = (state.border_width / BORDER_STEP_MM).round() * BORDER_STEP_MM;
        state.border_width = snapped.clamp(BORDER_MIN_MM, BORDER_MAX_MM);
        if state.preview.total_stitches > HEAVY_STITCHES {
            state.pending = Some(ui.input(|input| input.time));
        } else {
            state.dirty = true;
        }
    }

    ui.add_space(6.0);
    section_label(ui, p, tr("applique.section_fabric"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = ScreenVec2::new(6.0, 6.0);
        for fabric in [Fabric::Pois, Fabric::Checks, Fabric::Jeans, Fabric::Solid] {
            let label = match fabric {
                Fabric::Pois => tr("applique.fabric_pois"),
                Fabric::Checks => tr("applique.fabric_checks"),
                Fabric::Jeans => tr("applique.fabric_jeans"),
                Fabric::Solid => tr("applique.fabric_solid"),
            };
            let selected = state.fabric == fabric;
            let response = ui
                .add(theme::small_button(label).selected(selected))
                .accessible_name(label);
            if response.clicked() && !selected {
                state.fabric = fabric;
            }
        }
    });

    ui.add_space(8.0);
    let stop_label = tr("applique.stops");
    if widgets::switch_row(ui, p, stop_label, state.stops, true).clicked() {
        state.stops = !state.stops;
        state.dirty = true;
    }
    widgets::muted_text(ui, p, tr("applique.stops_hint"));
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

fn shape_tile(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    icon: &data::Icon,
    selected: bool,
    width: f32,
) -> Response {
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
    let color = if selected { p.acc } else { p.ink };
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.top() + 24.0),
        ScreenVec2::splat(26.0),
    );
    icons::paint(painter, icon_rect, icon, color);
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 11.0),
        Align2::CENTER_CENTER,
        label,
        FontId::new(9.5, FontFamily::Proportional),
        color,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    let response = response.accessible_name(label.to_owned());
    if selected {
        response
    } else {
        response.on_hover_text(label)
    }
}

fn method_card(ui: &mut Ui, p: &Palette, title: &str, hint: &str, selected: bool) -> Response {
    let width = ui.available_width().max(40.0);
    let (rect, response) = ui.allocate_exact_size(ScreenVec2::new(width, 68.0), Sense::click());
    let radius = CornerRadius::same(10);
    let (bg, border) = if selected {
        (p.sel, Stroke::new(1.5, p.acc))
    } else if response.hovered() {
        (p.panel_solid, Stroke::new(1.0, p.ink3))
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
        Pos2::new(rect.left() + 12.0, rect.top() + 9.0),
        Align2::LEFT_TOP,
        title,
        fonts::sans_medium(13.0),
        p.ink,
    );
    let galley = painter.layout(
        hint.to_owned(),
        FontId::new(12.0, FontFamily::Proportional),
        p.ink2,
        (width - 24.0).max(20.0),
    );
    painter.galley(
        Pos2::new(rect.left() + 12.0, rect.top() + 28.0),
        galley,
        p.ink2,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, title));
    let response = response.accessible_name(title.to_owned());
    response.on_hover_text(hint)
}

fn right_contents(ui: &mut Ui, state: &mut State, p: &Palette) {
    let total_steps = state.preview.steps.len();
    if total_steps == 0 {
        return;
    }
    let step = state.step.min(total_steps - 1);
    let Some(step_out) = state.preview.steps.get(step) else {
        return;
    };
    let title = step_title(step_out.kind, state.method);
    let text = step_text(step_out.kind, state.method);
    let count = tr_args(
        "applique.step_count",
        &[
            ("n", &(step + 1).to_string()),
            ("total", &total_steps.to_string()),
        ],
    );
    ui.add(
        egui::Label::new(
            RichText::new(count)
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        )
        .selectable(false),
    );
    ui.add(
        egui::Label::new(
            RichText::new(title)
                .font(fonts::sans_medium(20.0))
                .color(p.ink),
        )
        .selectable(false),
    );
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(FontId::new(12.5, FontFamily::Proportional))
                .color(p.ink2),
        )
        .wrap(),
    );
    ui.add_space(8.0);
    ui.separator();

    let footer_h = 36.0;
    let list_h = (ui.available_height() - footer_h).max(60.0);
    let mut clicked: Option<usize> = None;
    egui::ScrollArea::vertical()
        .max_height(list_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for index in 0..total_steps {
                let Some(row) = state.preview.steps.get(index) else {
                    continue;
                };
                let row_title = step_title(row.kind, state.method);
                let meta = step_meta(state, row);
                let response = step_row(
                    ui,
                    p,
                    index + 1,
                    row_title,
                    &meta,
                    RowStyle {
                        stop: row.kind.is_stop(),
                        current: index == step,
                        completed: index < step,
                    },
                );
                if response.clicked() {
                    clicked = Some(index);
                }
            }
        });
    if let Some(index) = clicked {
        state.step = index;
    }
    ui.separator();
    let stitches = format::count(state.preview.total_stitches);
    let stops = state.preview.stop_count.to_string();
    let minutes = state.preview.minutes.to_string();
    let totals = if state.preview.stop_count == 1 {
        tr_args(
            "applique.totals_one",
            &[("stitches", &stitches), ("minutes", &minutes)],
        )
    } else {
        tr_args(
            "applique.totals",
            &[
                ("stitches", &stitches),
                ("stops", &stops),
                ("minutes", &minutes),
            ],
        )
    };
    ui.add(
        egui::Label::new(
            RichText::new(totals)
                .font(FontId::new(10.5, FontFamily::Monospace))
                .color(p.ink2),
        )
        .selectable(false),
    );
}

#[derive(Clone, Copy)]
struct RowStyle {
    stop: bool,
    current: bool,
    completed: bool,
}

fn step_row(
    ui: &mut Ui,
    p: &Palette,
    number: usize,
    title: &str,
    meta: &str,
    style: RowStyle,
) -> Response {
    let RowStyle {
        stop,
        current,
        completed,
    } = style;
    let width = ui.available_width().max(40.0);
    let (rect, response) = ui.allocate_exact_size(ScreenVec2::new(width, 52.0), Sense::click());
    let radius = CornerRadius::same(10);
    if current {
        ui.painter().rect_filled(rect, radius, p.sel);
        ui.painter()
            .rect_stroke(rect, radius, Stroke::new(1.0, p.acc), StrokeKind::Inside);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, radius, p.bg2);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Outside,
        );
    }
    let painter = ui.painter();
    let circle_center = Pos2::new(rect.left() + 21.0, rect.top() + 24.0);
    let circle_color = if completed {
        p.ok
    } else if current {
        p.ink
    } else {
        p.line
    };
    let fg = if completed || current {
        p.panel_solid
    } else {
        p.ink2
    };
    painter.circle_filled(circle_center, 11.0, circle_color);
    painter.text(
        circle_center,
        Align2::CENTER_CENTER,
        number.to_string(),
        FontId::new(10.5, FontFamily::Monospace),
        fg,
    );
    let text_left = rect.left() + 40.0;
    let title_color = if current { p.ink } else { p.ink2 };
    let title_galley =
        painter.layout_no_wrap(title.to_owned(), fonts::sans_medium(13.0), title_color);
    painter.galley(
        Pos2::new(text_left, rect.top() + 8.0),
        title_galley.clone(),
        title_color,
    );
    if stop {
        let badge_text = tr("applique.badge_stop_lower");
        let font = fonts::sans_medium(9.5);
        let galley = painter.layout_no_wrap(badge_text.to_owned(), font, p.warn);
        let badge_w = galley.size().x + 12.0;
        let badge_rect = Rect::from_min_size(
            Pos2::new(text_left + title_galley.size().x + 8.0, rect.top() + 9.0),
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
    painter.text(
        Pos2::new(text_left, rect.top() + 33.0),
        Align2::LEFT_TOP,
        meta,
        FontId::new(10.5, FontFamily::Monospace),
        p.ink2,
    );
    let row_name = tr_args(
        "applique.step_row_name",
        &[("n", &number.to_string()), ("title", title), ("meta", meta)],
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, current, row_name.as_str()));
    response.accessible_name(row_name)
}

/// The outline of the shape, the fabric and the stitches of the step of
/// `key`, as one mesh.
fn step_mesh(ctx: &egui::Context, state: &mut State, key: &DrawnKey, p: &Palette) -> Mesh {
    let preview = Arc::clone(&state.preview);
    let mut mesh = Mesh::default();
    let Some(step_out) = preview.steps.get(key.step) else {
        return mesh;
    };
    let kind = step_out.kind;
    let map = &key.map;
    let mut layer = Layer::new(key.pixels_per_point);
    let rings_screen: Vec<Vec<Pos2>> = preview
        .rings
        .iter()
        .map(|ring| ring.iter().map(|&v| map.to_screen(v)).collect())
        .collect();
    paint_placeholder(&mut layer, &rings_screen, p);

    let show_loose = state.method == AppliqueMethod::TrimInHoop
        && matches!(kind, StepKind::Lay | StepKind::Tack);
    let show_trimmed = match state.method {
        AppliqueMethod::TrimInHoop => matches!(kind, StepKind::Trim | StepKind::Border),
        AppliqueMethod::PreCut => matches!(kind, StepKind::Lay | StepKind::Tack | StepKind::Border),
    };
    if preview.valid && !rings_screen.is_empty() {
        if show_loose {
            paint_loose_fabric(&mut layer, map, preview.bounds_mm, key.fabric, p);
        } else if show_trimmed {
            paint_trimmed_fabric(&mut layer, &rings_screen, key.fabric, map.scale);
        }
    }
    layer.finish(ctx, &mut mesh);

    if preview.valid {
        let passes = match &state.thinned {
            Some((at, scale, passes)) if at == map && *scale == key.pixels_per_point => {
                Arc::clone(passes)
            }
            _ => {
                let passes: Arc<Vec<ScreenLines>> = Arc::new(
                    preview
                        .passes
                        .iter()
                        .map(|pass| {
                            let lines = pass.lines.iter().map(Vec::as_slice);
                            thin_lines(lines, *map, key.pixels_per_point, MAX_PASS_SEGMENTS)
                        })
                        .collect(),
                );
                state.thinned = Some((*map, key.pixels_per_point, Arc::clone(&passes)));
                passes
            }
        };
        paint_stitches(ctx, &preview, &passes, key, step_out.pass, p, &mut mesh);
    }
    mesh
}

fn center_contents(ui: &mut Ui, state: &mut State, p: &Palette) {
    let rect = ui.available_rect_before_wrap();
    let total_steps = state.preview.steps.len();
    if total_steps == 0 {
        return;
    }
    let step = state.step.min(total_steps - 1);
    state.step = step;
    let Some(step_out) = state.preview.steps.get(step) else {
        return;
    };
    let kind = step_out.kind;
    let title = step_title(kind, state.method);
    let preview_label = tr_args(
        "applique.preview_name",
        &[("n", &(step + 1).to_string()), ("title", title)],
    );

    let bottom_h = 66.0;
    let view_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 20.0, rect.top() + 16.0),
        Pos2::new(rect.right() - 20.0, rect.bottom() - bottom_h),
    );
    let max_w = (view_rect.width() * 0.90).max(80.0);
    let max_h = (view_rect.height() * 0.92).max(80.0);
    let (hoop_w, hoop_h) = if max_w / max_h > 0.9 {
        (max_h * 0.9, max_h)
    } else {
        (max_w, max_w / 0.9)
    };
    let hoop_rect = Rect::from_center_size(view_rect.center(), ScreenVec2::new(hoop_w, hoop_h));
    let painter = ui.painter().clone();
    painter.rect_filled(hoop_rect, CornerRadius::same(28), p.panel_solid);
    paint_hoop_grid(&painter, hoop_rect, p);
    painter.rect_stroke(
        hoop_rect,
        CornerRadius::same(28),
        Stroke::new(1.0, p.line2),
        StrokeKind::Inside,
    );

    let map = preview_map(hoop_rect, state.preview.bounds_mm);
    let key = DrawnKey {
        map,
        pixels_per_point: painter.pixels_per_point(),
        step,
        fabric: state.fabric,
        colors: [p.acc, p.ink, p.ink2, p.ink3],
    };
    let mesh = match &state.drawn {
        Some(drawn) if drawn.key == key => Arc::clone(&drawn.mesh),
        _ => {
            let mesh = Arc::new(step_mesh(ui.ctx(), state, &key, p));
            state.drawn = Some(Drawn {
                key,
                mesh: Arc::clone(&mesh),
            });
            mesh
        }
    };
    painter.add(EguiShape::Mesh(mesh));
    if state.method == AppliqueMethod::TrimInHoop && kind == StepKind::Trim {
        paint_scissors(
            &painter,
            Pos2::new(hoop_rect.right() - 42.0, hoop_rect.top() + 42.0),
            p.ink,
        );
    }

    if !state.preview.valid {
        let message_rect = Rect::from_center_size(
            hoop_rect.center(),
            ScreenVec2::new((hoop_rect.width() * 0.8).max(120.0), 48.0),
        );
        ui.put(
            message_rect,
            egui::Label::new(
                RichText::new(tr("applique.invalid_shape"))
                    .font(FontId::new(13.0, FontFamily::Proportional))
                    .color(p.ink2),
            )
            .wrap(),
        );
    }

    let preview_response = ui.interact(
        hoop_rect,
        ui.scope_id().with("applique_preview"),
        Sense::hover(),
    );
    preview_response.widget_info(|| WidgetInfo::labeled(Role::Image, true, preview_label.as_str()));
    let _ = preview_response.accessible_name(preview_label);

    if kind.is_stop() && state.stops {
        let text = stop_text(kind, state.method);
        let max_width = (view_rect.width() - 80.0).max(240.0);
        let ctx = ui.ctx().clone();
        egui::Area::new(egui::Id::unique("applique_stop_banner"))
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(Pos2::new(hoop_rect.center().x, view_rect.top() + 10.0))
            .show(&ctx, |ui| {
                ui.set_max_width(max_width);
                Frame::NONE
                    .fill(p.panel_solid)
                    .stroke(Stroke::new(1.0, p.acc))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let _ = check::badge_widget(ui, tr("applique.badge_stop"), p.warn);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(text)
                                        .font(FontId::new(13.5, FontFamily::Proportional))
                                        .color(p.ink),
                                )
                                .wrap(),
                            );
                        });
                    });
            });
    }

    let controls = Rect::from_min_max(
        Pos2::new(rect.left() + 24.0, rect.bottom() - 52.0),
        Pos2::new(rect.right() - 24.0, rect.bottom() - 18.0),
    );
    let back_label = tr("applique.back");
    let next_label = if step + 1 < total_steps {
        tr("applique.next")
    } else {
        tr("applique.restart")
    };
    let back_w = button_width(&painter, back_label, 13.0).max(78.0);
    let next_w = button_width(&painter, next_label, 13.0).max(120.0);
    let back_rect = Rect::from_min_size(controls.left_top(), ScreenVec2::new(back_w, 34.0));
    let next_rect = Rect::from_min_size(
        Pos2::new(controls.right() - next_w, controls.top()),
        ScreenVec2::new(next_w, 34.0),
    );
    if ui
        .put(back_rect, theme::button(back_label))
        .on_hover_text(back_label)
        .clicked()
    {
        state.step = state.step.saturating_sub(1);
    }
    let next_clicked = ui
        .put(next_rect, primary_button(p, next_label))
        .on_hover_text(next_label)
        .clicked();
    if next_clicked {
        state.step = if step + 1 < total_steps { step + 1 } else { 0 };
    }

    let bar_left = back_rect.right() + 10.0;
    let bar_right = next_rect.left() - 10.0;
    let bar_width = (bar_right - bar_left).max(20.0);
    if total_steps > 0 {
        let gap = 4.0;
        let seg_w = ((bar_width - gap * (total_steps.saturating_sub(1)) as f32)
            / total_steps as f32)
            .max(4.0);
        for index in 0..total_steps {
            let Some(row) = state.preview.steps.get(index) else {
                continue;
            };
            let seg_x = bar_left + index as f32 * (seg_w + gap);
            let hit = Rect::from_min_size(
                Pos2::new(seg_x, controls.top()),
                ScreenVec2::new(seg_w, 34.0),
            );
            let response = ui.interact(
                hit,
                ui.scope_id().with(("applique_go", index)),
                Sense::click(),
            );
            let bar = Rect::from_center_size(
                Pos2::new(hit.center().x, hit.center().y),
                ScreenVec2::new(seg_w, 8.0),
            );
            let fill = if index <= step { p.acc } else { p.line2 };
            ui.painter().rect_filled(bar, CornerRadius::same(4), fill);
            if response.hovered() {
                ui.painter().rect_stroke(
                    bar.expand(1.0),
                    CornerRadius::same(5),
                    Stroke::new(1.0, p.ink3),
                    StrokeKind::Outside,
                );
            }
            if response.has_focus() {
                ui.painter().rect_stroke(
                    bar.expand(2.0),
                    CornerRadius::same(6),
                    Stroke::new(theme::FOCUS_WIDTH, p.acc),
                    StrokeKind::Outside,
                );
            }
            let go = tr_args(
                "applique.go_to",
                &[("title", step_title(row.kind, state.method))],
            );
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, index == step, go.as_str())
            });
            let response = response.accessible_name(go);
            if response.clicked() {
                state.step = index;
            }
        }
    }
}

fn button_width(painter: &Painter, text: &str, size: f32) -> f32 {
    let galley = painter.layout_no_wrap(text.to_owned(), fonts::sans_medium(size), Color32::WHITE);
    galley.size().x + 28.0
}

fn paint_hoop_grid(painter: &Painter, rect: Rect, p: &Palette) {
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
    let inner = hoop.shrink2(hoop.size() * ScreenVec2::new(0.09, 0.08));
    let scale = (inner.width() / (width * 1.55))
        .min(inner.height() / (height * 1.55))
        .max(0.1);
    PreviewMap {
        center: hoop.center(),
        mid: bounds.center(),
        scale,
    }
}

fn paint_placeholder(painter: &mut Layer, rings: &[Vec<Pos2>], p: &Palette) {
    let mut dashes = 0.0_f32;
    for ring in rings {
        if ring.len() < 2 {
            continue;
        }
        let mut path = ring.clone();
        if let Some(first) = ring.first() {
            path.push(*first);
        }
        let stroke = Stroke::new(1.4, p.ink3);
        let length: f32 = path.windows(2).map(|w| w[0].distance(w[1])).sum();
        dashes += length / 7.0;
        if dashes > MAX_DASHES {
            painter.add(EguiShape::line(path, stroke));
            continue;
        }
        for shape in EguiShape::dashed_line(&path, stroke, 4.0, 3.0) {
            painter.add(shape);
        }
    }
}

fn paint_scissors(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(2.4, color);
    let up = center + ScreenVec2::new(0.0, -24.0);
    let left = center + ScreenVec2::new(-24.0, 28.0);
    let right = center + ScreenVec2::new(24.0, 28.0);
    painter.line_segment([center, left], stroke);
    painter.line_segment([center, right], stroke);
    painter.circle_stroke(
        left + ScreenVec2::new(-4.0, 6.0),
        7.0,
        Stroke::new(2.2, color),
    );
    painter.circle_stroke(
        right + ScreenVec2::new(4.0, 6.0),
        7.0,
        Stroke::new(2.2, color),
    );
    painter.circle_filled(up, 1.5, color);
}

/// Adds the stitches of every pass to `mesh`: the passes up to the step, the
/// current one in evidence, the others faint. `passes` are their lines,
/// thinned to the screen.
fn paint_stitches(
    ctx: &egui::Context,
    preview: &Preview,
    passes: &[ScreenLines],
    key: &DrawnKey,
    current_pass: Option<usize>,
    p: &Palette,
    mesh: &mut Mesh,
) {
    let mut dots = Layer::new(key.pixels_per_point);
    for (index, (pass, lines)) in preview.passes.iter().zip(passes).enumerate() {
        let reached = preview
            .steps
            .iter()
            .position(|out| out.pass == Some(index))
            .is_some_and(|at| at <= key.step);
        // A stitch on its own is a dot, at most one in each point of screen.
        let mut seen = std::collections::HashSet::new();
        for line in &pass.lines {
            if let [point] = line.as_slice() {
                let pos = key.map.to_screen(*point);
                if seen.insert((pos.x.round() as i32, pos.y.round() as i32)) {
                    dots.circle_filled(pos, 1.5, p.ink2);
                }
            }
        }
        let faded = |color: Color32, alpha: u8| {
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
        };
        if current_pass == Some(index) {
            let halo = Stroke::new(4.0, faded(p.acc, 55));
            stroke_lines(ctx, lines, Some(halo), Stroke::new(1.7, p.acc), mesh);
        } else if reached {
            stroke_lines(ctx, lines, None, Stroke::new(1.1, faded(p.ink2, 225)), mesh);
        } else {
            stroke_lines(ctx, lines, None, Stroke::new(0.8, faded(p.ink3, 110)), mesh);
        }
    }
    dots.finish(ctx, mesh);
}

/// Shapes to turn into a mesh, with the calls of a painter.
struct Layer {
    shapes: Vec<EguiShape>,
    pixels_per_point: f32,
}

impl Layer {
    const fn new(pixels_per_point: f32) -> Self {
        Self {
            shapes: Vec::new(),
            pixels_per_point,
        }
    }

    fn add(&mut self, shape: EguiShape) {
        self.shapes.push(shape);
    }

    fn rect_filled(&mut self, rect: Rect, color: Color32) {
        self.add(EguiShape::rect_filled(rect, 0, color));
    }

    fn circle_filled(&mut self, center: Pos2, radius: f32, color: Color32) {
        self.add(EguiShape::circle_filled(center, radius, color));
    }

    fn line_segment(&mut self, points: [Pos2; 2], stroke: Stroke) {
        self.add(EguiShape::line_segment(points, stroke));
    }

    /// Adds the shapes to `mesh`, as egui would draw them.
    fn finish(self, ctx: &egui::Context, mesh: &mut Mesh) {
        let options = ctx.tessellation_options(|options| *options);
        // No text and no prepared discs: nothing reads the font texture.
        let mut tessellator = Tessellator::new(self.pixels_per_point, options, [1, 1], Vec::new());
        for shape in self.shapes {
            tessellator.tessellate_shape(shape, mesh);
        }
    }
}

/// The places where the horizontal lines cross some rings, kept by line: the
/// patterns of the fabric ask for many points on a few lines.
struct Crossings<'a> {
    rings: &'a [Vec<Pos2>],
    lines: HashMap<u32, Vec<f32>>,
}

impl<'a> Crossings<'a> {
    fn new(rings: &'a [Vec<Pos2>]) -> Self {
        Self {
            rings,
            lines: HashMap::new(),
        }
    }

    /// The crossings of the line at `y`, in order.
    fn at(&mut self, y: f32) -> &[f32] {
        let rings = self.rings;
        self.lines.entry(y.to_bits()).or_insert_with(|| {
            let mut xs = Vec::new();
            for ring in rings.iter().filter(|ring| ring.len() >= 3) {
                let next = ring.iter().cycle().skip(1);
                for (a, b) in ring.iter().zip(next) {
                    if (a.y > y) != (b.y > y) {
                        xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                    }
                }
            }
            xs.sort_by(f32::total_cmp);
            xs
        })
    }

    /// `point` is inside the rings, with the even-odd rule.
    fn inside(&mut self, point: Pos2) -> bool {
        let xs = self.at(point.y);
        (xs.len() - xs.partition_point(|&x| x <= point.x)) % 2 == 1
    }

    /// `point` and the four points at `radius` around it are inside.
    fn near_inside(&mut self, point: Pos2, radius: f32) -> bool {
        self.inside(point)
            && self.inside(point + ScreenVec2::new(radius, 0.0))
            && self.inside(point - ScreenVec2::new(radius, 0.0))
            && self.inside(point + ScreenVec2::new(0.0, radius))
            && self.inside(point - ScreenVec2::new(0.0, radius))
    }
}

fn fabric_colors(fabric: Fabric) -> (Color32, Color32) {
    match fabric {
        Fabric::Pois => (
            Color32::from_rgb(0x2E, 0x5F, 0xB8),
            Color32::from_rgb(0xF7, 0xF5, 0xEF),
        ),
        Fabric::Checks => (
            Color32::from_rgb(0xF7, 0xF5, 0xEF),
            Color32::from_rgb(0xC8, 0x32, 0x3A),
        ),
        Fabric::Jeans => (
            Color32::from_rgb(0x3B, 0x5A, 0x86),
            Color32::from_rgb(0x58, 0x78, 0xA6),
        ),
        Fabric::Solid => (
            Color32::from_rgb(0xE8, 0x73, 0x5F),
            Color32::from_rgb(0xF7, 0xF5, 0xEF),
        ),
    }
}

fn fill_evenodd(layer: &mut Layer, crossings: &mut Crossings<'_>, color: Color32) -> Option<Rect> {
    let all: Vec<Pos2> = crossings.rings.iter().flatten().copied().collect();
    if all.len() < 3 {
        return None;
    }
    let bounds = Rect::from_points(&all);
    let step = 2.0_f32;
    // Strips closer than half a pixel are one strip.
    let gap = 0.5 / layer.pixels_per_point.max(0.1);
    let mut y = bounds.top() + step * 0.5;
    while y < bounds.bottom() {
        let mut open: Option<(f32, f32)> = None;
        let mut fill = |(x0, x1): (f32, f32)| {
            layer.rect_filled(
                Rect::from_min_max(Pos2::new(x0, y - step * 0.5), Pos2::new(x1, y + step * 0.5)),
                color,
            );
        };
        for &[x0, x1] in crossings.at(y).as_chunks::<2>().0 {
            if x1 <= x0 {
                continue;
            }
            open = match open {
                Some((start, end)) if x0 - end < gap => Some((start, x1)),
                Some(strip) => {
                    fill(strip);
                    Some((x0, x1))
                }
                None => Some((x0, x1)),
            };
        }
        if let Some(strip) = open {
            fill(strip);
        }
        y += step;
    }
    Some(bounds)
}

fn paint_fabric_region(layer: &mut Layer, rings: &[Vec<Pos2>], fabric: Fabric, scale_mm: f32) {
    let (base, accent) = fabric_colors(fabric);
    let mut crossings = Crossings::new(rings);
    let Some(bounds) = fill_evenodd(layer, &mut crossings, base) else {
        return;
    };
    let spacing = |mm: f32| (mm * scale_mm).clamp(9.0, 46.0);
    match fabric {
        Fabric::Pois => {
            let step = spacing(4.5);
            let radius = step * 0.15;
            let mut row = 0;
            let mut y = bounds.top() + step * 0.5;
            while y < bounds.bottom() {
                let offset = if row % 2 == 0 { 0.0 } else { step * 0.5 };
                let mut x = bounds.left() + step * 0.5 + offset;
                while x < bounds.right() {
                    let point = Pos2::new(x, y);
                    if crossings.near_inside(point, radius) {
                        layer.circle_filled(point, radius, accent);
                    }
                    x += step;
                }
                y += step;
                row += 1;
            }
        }
        Fabric::Checks => {
            let step = spacing(4.0);
            let half = step * 0.5;
            let tint = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 115);
            for vertical in [true, false] {
                let mut row = 0;
                let mut y = bounds.top();
                while y < bounds.bottom() {
                    let mut col = 0;
                    let mut x = bounds.left();
                    while x < bounds.right() {
                        let draw = if vertical { col % 2 == 0 } else { row % 2 == 0 };
                        if draw {
                            let cell =
                                Rect::from_min_size(Pos2::new(x, y), ScreenVec2::splat(half));
                            if crossings.inside(cell.center())
                                && crossings.inside(cell.left_top())
                                && crossings.inside(cell.right_top())
                                && crossings.inside(cell.left_bottom())
                                && crossings.inside(cell.right_bottom())
                            {
                                layer.rect_filled(cell, tint);
                            }
                        }
                        x += half;
                        col += 1;
                    }
                    y += half;
                    row += 1;
                }
            }
        }
        Fabric::Jeans | Fabric::Solid => {
            let step = spacing(if fabric == Fabric::Jeans { 2.6 } else { 3.0 });
            let len = if fabric == Fabric::Jeans {
                step * 0.7
            } else {
                step * 0.9
            };
            let color = if fabric == Fabric::Jeans {
                accent
            } else {
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 34)
            };
            let stroke = Stroke::new(if fabric == Fabric::Jeans { 1.3 } else { 1.0 }, color);
            let mut y = bounds.top() + step * 0.5;
            while y < bounds.bottom() {
                let mut x = bounds.left() + step * 0.5;
                while x < bounds.right() {
                    let a = Pos2::new(x, y);
                    let b = if fabric == Fabric::Jeans {
                        Pos2::new(x + len, y + len)
                    } else {
                        Pos2::new(x + len, y)
                    };
                    if crossings.inside(a)
                        && crossings.inside(b)
                        && crossings.inside((a + b.to_vec2()) * 0.5)
                    {
                        layer.line_segment([a, b], stroke);
                    }
                    x += step;
                }
                y += step;
            }
        }
    }
}

fn paint_trimmed_fabric(layer: &mut Layer, rings: &[Vec<Pos2>], fabric: Fabric, scale_mm: f32) {
    let shadow = Color32::from_black_alpha(28);
    let shifted: Vec<Vec<Pos2>> = rings
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|p| *p + ScreenVec2::new(0.0, 2.0))
                .collect()
        })
        .collect();
    let _ = fill_evenodd(layer, &mut Crossings::new(&shifted), shadow);
    paint_fabric_region(layer, rings, fabric, scale_mm);
}

fn paint_loose_fabric(
    layer: &mut Layer,
    map: &PreviewMap,
    bounds: Option<Bounds>,
    fabric: Fabric,
    p: &Palette,
) {
    let Some(bounds) = bounds else {
        return;
    };
    let center = bounds.center();
    let half_w = bounds.width() / 2.0 + 12.0;
    let half_h = bounds.height() / 2.0 + 11.0;
    let angle = (-4.0_f64).to_radians();
    let (sin, cos) = angle.sin_cos();
    let corner = |sx: f64, sy: f64| {
        let x = sx * half_w;
        let y = sy * half_h;
        Vec2::new(center.x + x * cos - y * sin, center.y + x * sin + y * cos)
    };
    let rotated = vec![
        map.to_screen(corner(-1.0, -1.0)),
        map.to_screen(corner(1.0, -1.0)),
        map.to_screen(corner(1.0, 1.0)),
        map.to_screen(corner(-1.0, 1.0)),
    ];
    let shadow: Vec<Pos2> = rotated
        .iter()
        .map(|point| *point + ScreenVec2::new(0.0, 2.0))
        .collect();
    let shadow_color = Color32::from_rgba_unmultiplied(p.ink.r(), p.ink.g(), p.ink.b(), 30);
    layer.add(EguiShape::convex_polygon(
        shadow,
        shadow_color,
        Stroke::NONE,
    ));
    paint_fabric_region(layer, &[rotated], fabric, map.scale);
}

fn insert_into_drawing(app: &mut RicuciApp, state: &State) -> bool {
    let id = match app.editor().document().new_ids(1).into_iter().next() {
        Some(id) => id,
        None => return false,
    };
    let n = (id.0 + 1).to_string();
    let name = tr_args("applique.object_name", &[("n", &n)]);
    let thread = app.editor().new_thread.clone();
    let Some(object) = build_object(state, id, name, Some(thread)) else {
        return false;
    };
    let replace = if state.shape == ShapeSource::Selected {
        state.selected.as_ref().and_then(|selected| {
            let doc = app.editor().document();
            (doc.object(selected.id).is_some()).then(|| {
                (
                    selected.id,
                    doc.index_of(selected.id).unwrap_or(selected.index),
                )
            })
        })
    } else {
        None
    };
    let ok = match replace {
        Some((old_id, index)) => {
            let command = Command::Batch(vec![
                Command::RemoveObjects { ids: vec![old_id] },
                Command::AddObjects {
                    index,
                    objects: vec![object],
                },
            ]);
            app.execute_command(command, CommandKind::Add)
        }
        None => {
            let editor = app.editor_mut();
            let ok = editor.add_object(object).is_ok();
            if ok {
                let _ = editor.refresh();
            }
            ok
        }
    };
    if ok {
        app.editor_mut().set_selection(vec![id]);
        let _ = app.editor_mut().refresh();
        app.page = Page::Editor;
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_name_ends_with_taglio_svg() {
        assert_eq!(cut_file_name("Rosa canina"), "Rosa canina-taglio.svg");
        assert_eq!(cut_file_name("NUL"), "_NUL-taglio.svg");
    }

    #[test]
    fn estimated_minutes_follow_the_trama_rule() {
        assert_eq!(estimated_minutes(0), 0);
        assert_eq!(estimated_minutes(1), 1);
        assert_eq!(estimated_minutes(2730), 4);
    }
}
