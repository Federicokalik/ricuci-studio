// SPDX-License-Identifier: AGPL-3.0-or-later

//! The hoop: the stage around it, the field, the rounded frame, the grid, the
//! marks at the centre and the stitches of the open design.
//!
//! The hoop has the size of the [`Scene`], [`DEFAULT_HOOP_MM`] without a design,
//! with the origin at its centre. The grid lives inside the field only: a line
//! every [`GRID_FINE_MM`] in `line` and every [`GRID_COARSE_MM`] in `line2`; the
//! fine lines go away when they would sit closer than [`GRID_MIN_SPACING_PT`].
//!
//! Order of drawing: stage, field, grid, field border, rounded frame, centre
//! marks, the stitches (the wgpu paint callback clipped to the viewport) and
//! the controls above them: the Vista switch at the top centre and, in
//! development mode, the frame counter at the top right.
//!
//! [`RicuciApp`](crate::RicuciApp) owns the [`CanvasState`] and the
//! [`Editor`] and passes them with the [`Scene`] at every frame. The tools of
//! the editor (P5) work on the [`Editor`] here.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Key, Margin, Modifiers, Order,
    PointerButton, Pos2, Rect, RichText, Role, Sense, Shadow, Stroke, StrokeKind, Vec2, WidgetInfo,
};

use crate::bench::BenchRun;
use crate::camera::Camera;
use crate::density;
use crate::editor::{Editor, Tool, overlay, tools};
use crate::format;
use crate::frame_stats::FrameStats;
use crate::i18n::{tr, tr_args};
use crate::panels::check;
use crate::render::{self, FrameOptions, GlassBackdrop, StitchCallback};
use crate::theme::{self, Palette};
use crate::view::ViewMode;

/// Width and height of the hoop without a design, in millimetres.
pub const DEFAULT_HOOP_MM: [f64; 2] = [100.0, 100.0];
/// Distance of the rounded frame from the field, in millimetres.
pub const FRAME_MM: f32 = 5.0;
/// Step of the fine grid, in millimetres.
pub const GRID_FINE_MM: f32 = 2.5;
/// Step of the coarse grid, in millimetres.
pub const GRID_COARSE_MM: f32 = 10.0;
/// The fine grid stays away when its lines are closer than this, in points.
pub const GRID_MIN_SPACING_PT: f32 = 6.0;
/// Empty border left around the hoop when it is framed to the viewport.
pub const FIT_MARGIN_PT: f32 = 24.0;
/// Length of the two marks at the centre, in millimetres.
const CENTRE_MARK_MM: f32 = 3.0;
/// Distance of the overlay controls from the canvas border, in points.
const OVERLAY_MARGIN_PT: f32 = 12.0;
/// Period of the zoom oscillation of the benchmark, in seconds.
const BENCH_ZOOM_PERIOD_S: f64 = 3.0;
/// Period of the orbit of the benchmark camera, in seconds.
const BENCH_ORBIT_PERIOD_S: f64 = 4.0;

/// State of the canvas that lives across frames.
#[derive(Debug)]
pub struct CanvasState {
    /// Where the view looks.
    pub camera: Camera,
    /// How the stitches are drawn.
    pub view: ViewMode,
    /// Frame the hoop in the viewport at the next frame.
    pub fit_pending: bool,
    /// The viewport and the camera of the last automatic fit, while the user
    /// has not moved the view: a viewport that changes size (the first
    /// frames of the web page, a resized window) is framed again.
    auto_fit: Option<(egui::Vec2, Camera)>,
    /// Frame times for the counter.
    pub frame_stats: FrameStats,
    /// Whether the frame counter is shown (development mode only).
    pub show_counter: bool,
    /// The measurement in progress, if any.
    pub bench: Option<BenchRun>,
    /// State of the canvas tools across frames.
    pub(crate) tools: tools::ToolState,
    /// Geometry of the density map for the current generation.
    pub(crate) density_cache: density::MapCache,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            camera: Camera::new(),
            view: ViewMode::default(),
            fit_pending: true,
            auto_fit: None,
            frame_stats: FrameStats::new(),
            show_counter: true,
            bench: None,
            tools: tools::ToolState::default(),
            density_cache: density::MapCache::default(),
        }
    }
}

/// How the canvas draws this frame, besides the document.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scene {
    /// Development mode: frame counter and continuous repaint.
    pub dev: bool,
    /// CPU time of the previous frame in seconds, from eframe, if known.
    pub cpu_s: Option<f32>,
    /// The floating panels need the blurred canvas behind them (ADR 0015,
    /// point 2).
    pub glass: bool,
    /// The Trama playhead: instances before it are sewn, the others are drawn
    /// faded. `None` draws every instance sewn.
    pub playhead: Option<u32>,
    /// The part of the screen the floating panels leave free, in screen
    /// points. The overlays of the canvas and «Adatta» use it; `None` is the
    /// whole canvas.
    pub free: Option<Rect>,
    /// Draw the density map above the hoop.
    pub density: bool,
    /// Draw the numbered issue markers above the hoop.
    pub show_issues: bool,
    /// Draw the grid of the field (setting «Griglia», ADR 0025, point 4).
    pub show_grid: bool,
    /// Fabric under the stitches in the Realistica view (ADR 0023, point 5);
    /// `None` keeps the plain field.
    pub fabric: Option<ricuci_doc::Fabric>,
}

/// The field of a hoop of `hoop_mm` in model millimetres.
#[must_use]
pub fn hoop_rect(hoop_mm: [f64; 2]) -> Rect {
    Rect::from_center_size(Pos2::ZERO, Vec2::new(hoop_mm[0] as f32, hoop_mm[1] as f32))
}

/// What «Adatta» frames: the field plus the rounded frame around it.
#[must_use]
pub fn fit_rect(hoop_mm: [f64; 2]) -> Rect {
    hoop_rect(hoop_mm).expand(FRAME_MM)
}

/// Accessible name of the canvas: «Telaio vuoto, 100 × 100 mm».
#[must_use]
pub fn canvas_label(hoop_mm: [f64; 2]) -> String {
    tr_args(
        "hoop.canvas_label",
        &[
            ("width", &format::length(hoop_mm[0])),
            ("height", &format::length(hoop_mm[1])),
        ],
    )
}

/// Accessible name of the canvas with a design:
/// «Telaio 100 × 100 mm, ricamo.dst, 50.000 punti».
fn canvas_label_design(hoop_mm: [f64; 2], file_name: &str, stitches: usize) -> String {
    let width = format::length(hoop_mm[0]);
    let height = format::length(hoop_mm[1]);
    let count = format::count(stitches);
    tr_args(
        "hoop.canvas_label_design",
        &[
            ("width", &width),
            ("height", &height),
            ("file", file_name),
            ("stitches", &count),
        ],
    )
}

/// The text of the accessible canvas name with the object counts.
fn canvas_label_with_objects(editor: &Editor, hoop_mm: [f64; 2], stitches: usize) -> String {
    let count = editor.document().objects.len().to_string();
    let objects = if count == "1" {
        tr_args("object.count_one", &[("count", &count)])
    } else {
        tr_args("object.count_many", &[("count", &count)])
    };
    let selected_count = editor.selection().len().to_string();
    let selected = if selected_count == "1" {
        tr_args("object.selected_one", &[("count", &selected_count)])
    } else {
        tr_args("object.selected_many", &[("count", &selected_count)])
    };
    if editor.file_name().is_empty() {
        let width = format::length(hoop_mm[0]);
        let height = format::length(hoop_mm[1]);
        let points = format::count(stitches);
        tr_args(
            "object.canvas_label",
            &[
                ("width", &width),
                ("height", &height),
                ("stitches", &points),
                ("objects", &objects),
                ("selected", &selected),
            ],
        )
    } else {
        let base = canvas_label_design(hoop_mm, editor.file_name(), stitches);
        tr_args(
            "object.canvas_label_file",
            &[
                ("base", &base),
                ("objects", &objects),
                ("selected", &selected),
            ],
        )
    }
}

/// The text of the frame counter: «60 fps · 16,7 ms · CPU 2,5 ms».
fn frame_counter_text(stats: &FrameStats) -> String {
    let fps = stats
        .mean_fps()
        .map_or_else(|| "\u{2014}".to_owned(), |v| format::number(v, 0));
    let p95 = stats
        .p95_frame_ms()
        .map_or_else(|| "\u{2014}".to_owned(), |v| format::number(v, 1));
    let cpu = stats
        .cpu_ms()
        .map_or_else(|| "\u{2014}".to_owned(), |v| format::number(v, 1));
    tr_args(
        "dev.frame_counter",
        &[("fps", &fps), ("p95", &p95), ("cpu", &cpu)],
    )
}

/// What the canvas did this frame.
pub struct CanvasOutput {
    /// The rectangle the canvas filled, in screen points.
    pub viewport: Rect,
    /// The pointer position on the hoop, in millimetres, or `None` outside it.
    pub cursor_mm: Option<Vec2>,
    /// The interaction of the canvas.
    pub response: egui::Response,
    /// The user clicked the «Densità» chip this frame.
    pub toggle_density: bool,
}

/// Draws the hoop and handles wheel, pinch and drag on it.
///
/// When `state.fit_pending` is set, the hoop is framed in the viewport first;
/// the application asks for it on the first frame, when a design opens and when
/// the user presses «Adatta».
pub fn show(
    ui: &mut egui::Ui,
    state: &mut CanvasState,
    editor: &mut Editor,
    scene: &Scene,
) -> CanvasOutput {
    let palette = theme::palette_of(ui);
    let hoop_mm = editor.hoop_mm();
    let mesh = Arc::clone(editor.mesh());
    let size = ui.available_size();
    let (viewport, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let time = ui.input(|i| i.time);

    let free = free_area(viewport, scene.free);
    let refit = state
        .auto_fit
        .is_some_and(|(size, camera)| size != viewport.size() && camera == state.camera);
    if std::mem::take(&mut state.fit_pending) || refit {
        state
            .camera
            .fit_in(fit_rect(hoop_mm), viewport, free, FIT_MARGIN_PT);
        state.auto_fit = Some((viewport.size(), state.camera));
    } else if state
        .auto_fit
        .is_some_and(|(_, camera)| camera != state.camera)
    {
        // The user moved the view: it stays where they put it.
        state.auto_fit = None;
    }

    // Before painting, so that the frame shows the view the input just asked for.
    let pan_tool = editor.tool == Tool::Pan;
    interact(
        ui,
        &mut state.camera,
        &response,
        viewport,
        smooth_zoom(ui),
        pan_tool,
    );
    // The smooth zoom of the wheel, the buttons and «Adatta».
    if state.camera.step(time) {
        ui.ctx().request_repaint();
    }

    // 1, 2, 3 switch the view unless a text field has the focus.
    if state.bench.is_none() && !ui.ctx().egui_wants_keyboard_input() {
        for view in ViewMode::ALL {
            if ui.input(|i| i.key_pressed(view.key())) {
                state.view = view;
            }
        }
    }

    // Ctrl + Shift + F shows and hides the frame counter.
    if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::F)) {
        state.show_counter = !state.show_counter;
    }

    // Advance the automatic measurement, if any, before painting this frame.
    if let Some(bench) = state.bench.as_mut() {
        let stitches = if mesh.instances.is_empty() {
            bench.options().stitches
        } else {
            mesh.stats.stitches
        };
        let step = bench.advance(time, scene.cpu_s, stitches, render::backend_name());
        if state.view != step.view {
            state.frame_stats.clear();
        }
        state.view = step.view;
        state.show_counter = true;
        apply_bench_camera(&mut state.camera, step.view_time, viewport, hoop_mm);
        if !step.finished {
            ui.ctx().request_repaint();
        } else if !cfg!(target_arch = "wasm32") {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    let counter_visible = state.show_counter && (scene.dev || state.bench.is_some());
    if counter_visible {
        state.frame_stats.push(time, scene.cpu_s);
        if state.bench.is_some() || scene.cpu_s.is_some() {
            // Every frame, so that the counter measures what the screen can
            // show. `cpu_s` is only known under eframe: the interface tests,
            // which wait for the app to stop repainting, keep the slower pace.
            ui.ctx().request_repaint();
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    let pin_clicked = scene.show_issues
        && editor.tool == Tool::Select
        && response.clicked_by(PointerButton::Primary)
        && response.interact_pointer_pos().is_some_and(|pos| {
            !check::on_handle(editor, &state.camera, viewport, pos)
                && check::click_pin(editor, &state.camera, viewport, pos)
        });
    if !pin_clicked {
        tools::interact(
            ui,
            editor,
            &state.camera,
            viewport,
            &response,
            &mut state.tools,
        );
    }

    if scene.density {
        state.density_cache.sync(editor);
    }

    {
        let painter = ui.painter_at(viewport);
        // The fabric shows in the Realistica view only: Punti and Contorni
        // keep the plain field.
        let fabric = if state.view == ViewMode::Realistic {
            scene.fabric
        } else {
            None
        };
        if fabric.is_some() {
            // The callback paints the fabric and, above it, the softer grid;
            // the border, the frame and the centre marks stay above both.
            paint_base(&painter, &state.camera, viewport, hoop_mm, &palette);
        } else {
            paint(
                &painter,
                &state.camera,
                viewport,
                hoop_mm,
                &palette,
                scene.show_grid,
            );
        }

        if !mesh.instances.is_empty() || scene.glass || fabric.is_some() {
            let callback = StitchCallback::new(
                editor.generation(),
                Arc::clone(&mesh),
                state.view,
                &state.camera,
                viewport,
                ui.ctx().pixels_per_point(),
                palette.ink2,
                &FrameOptions {
                    glass: scene.glass.then(|| GlassBackdrop {
                        hoop_mm: [hoop_mm[0] as f32, hoop_mm[1] as f32],
                        stage: palette.stage,
                        field: palette.panel_solid,
                        line: palette.line,
                        line2: palette.line2,
                        fabric,
                    }),
                    playhead: scene.playhead,
                    fabric: fabric.map(|fabric| render::FabricLayer {
                        fabric,
                        hoop_mm: [hoop_mm[0] as f32, hoop_mm[1] as f32],
                        line: palette.line,
                        line2: palette.line2,
                    }),
                },
            );
            painter.add(egui::Shape::Callback(
                eframe::egui_wgpu::Callback::new_paint_callback(viewport, callback),
            ));
        }
        if fabric.is_some() {
            paint_frame_and_marks(&painter, &state.camera, viewport, hoop_mm, &palette);
        }

        if scene.density {
            density::paint_cells(
                &painter,
                state.density_cache.cells(),
                &state.camera,
                viewport,
                &palette,
            );
        }
        if scene.show_issues {
            check::paint_issues(&painter, editor, &state.camera, viewport, &palette);
        }

        overlay::paint(
            &painter,
            editor,
            &state.camera,
            viewport,
            &state.tools,
            &palette,
            state.view,
        );
    }

    // Controls above the stitches.
    let (chosen, toggle_density) = view_switch(ui.ctx(), state.view, free, &palette, scene.density);
    if let Some(view) = chosen
        && state.bench.is_none()
    {
        state.view = view;
    }
    if counter_visible {
        frame_counter(ui.ctx(), &state.frame_stats, free, &palette);
    }
    // The legend of the density map makes the view switch taller: the hint
    // moves down by the height of the legend.
    let hud_area = if scene.density {
        Rect::from_min_max(
            Pos2::new(free.min.x, free.min.y + DENSITY_LEGEND_PT),
            free.max,
        )
    } else {
        free
    };
    overlay::show_hud(
        ui.ctx(),
        editor,
        &state.camera,
        viewport,
        hud_area,
        &state.tools,
        &palette,
    );

    let cursor_mm = response
        .hover_pos()
        .or_else(|| {
            ui.input(|i| i.pointer.hover_pos())
                .filter(|p| viewport.contains(*p))
        })
        .map(|pos| state.camera.to_model(pos, viewport))
        .filter(|model| hoop_rect(hoop_mm).contains(Pos2::new(model.x, model.y)));

    let label = if editor.document().objects.is_empty() {
        canvas_label(hoop_mm)
    } else {
        canvas_label_with_objects(editor, hoop_mm, mesh.stats.stitches)
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, label.clone()));

    CanvasOutput {
        viewport,
        cursor_mm,
        response,
        toggle_density,
    }
}

/// Moves the camera along the fixed benchmark path at `view_time` seconds
/// since the start of the view: zoom between «Adatta» and four times «Adatta»,
/// centre orbiting the centre of the design on a quarter of the hoop.
fn apply_bench_camera(camera: &mut Camera, view_time: f64, viewport: Rect, hoop_mm: [f64; 2]) {
    let mut fit = Camera::new();
    fit.fit(fit_rect(hoop_mm), viewport, FIT_MARGIN_PT);
    let fit_zoom = fit.zoom();

    let t = if view_time.is_finite() {
        view_time
    } else {
        0.0
    };
    let zoom_phase = std::f64::consts::TAU * t / BENCH_ZOOM_PERIOD_S;
    let zoom_factor = (2.5 - 1.5 * zoom_phase.cos()) as f32;
    let orbit = std::f64::consts::TAU * t / BENCH_ORBIT_PERIOD_S;

    // The design is centred in its hoop: the orbit goes round the origin.
    let rx = (hoop_mm[0] * 0.25) as f32;
    let ry = (hoop_mm[1] * 0.25) as f32;
    let center = Vec2::new(rx * orbit.cos() as f32, ry * orbit.sin() as f32);

    camera.set_zoom(fit_zoom * zoom_factor);
    camera.set_center(center);
}

/// The part of `viewport` that `free` leaves visible; the whole viewport when
/// `free` is `None` or too small to hold the overlays.
#[must_use]
pub fn free_area(viewport: Rect, free: Option<Rect>) -> Rect {
    match free.map(|f| f.intersect(viewport)) {
        Some(area) if area.width() >= 160.0 && area.height() >= 120.0 => area,
        _ => viewport,
    }
}

/// Height the legend of the density map adds under the view switch, pt.
const DENSITY_LEGEND_PT: f32 = 30.0;

/// The segmented switch of the three views, the «Densità» chip and its
/// legend, at the top centre of the canvas. Returns the view chosen and
/// whether the density chip was clicked.
fn view_switch(
    ctx: &egui::Context,
    current: ViewMode,
    viewport: Rect,
    p: &Palette,
    density_active: bool,
) -> (Option<ViewMode>, bool) {
    let mut chosen = None;
    let mut toggle_density = false;
    let pos = Pos2::new(viewport.center().x, viewport.top() + OVERLAY_MARGIN_PT);
    egui::Area::new(egui::Id::unique("ricuci_view_switch"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .pivot(Align2::CENTER_TOP)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.panel)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(CornerRadius::same(12))
                .shadow(Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 0,
                    color: Color32::from_black_alpha(30),
                })
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for view in ViewMode::ALL {
                                let selected = view == current;
                                let button = theme::small_button(view.label()).selected(selected);
                                let response =
                                    ui.add(button).accessible_name(view.accessible_name());
                                if response.clicked() {
                                    chosen = Some(view);
                                }
                            }
                            ui.add_space(2.0);
                            toggle_density |= density::chip(ui, density_active);
                        });
                        if density_active {
                            ui.add_space(4.0);
                            density::legend(ui, p);
                        }
                    });
                });
        });
    (chosen, toggle_density)
}

/// The frame counter at the top right of the canvas.
fn frame_counter(ctx: &egui::Context, stats: &FrameStats, viewport: Rect, p: &Palette) {
    let text = frame_counter_text(stats);
    let pos = Pos2::new(
        viewport.right() - OVERLAY_MARGIN_PT,
        viewport.top() + OVERLAY_MARGIN_PT,
    );
    egui::Area::new(egui::Id::unique("ricuci_frame_counter"))
        .order(Order::Foreground)
        .fixed_pos(pos)
        .pivot(Align2::RIGHT_TOP)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(p.panel)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(CornerRadius::same(theme::FIELD_RADIUS))
                .inner_margin(Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    let text = RichText::new(text)
                        .font(FontId::new(11.0, FontFamily::Monospace))
                        .color(p.ink);
                    let response = ui.add(egui::Label::new(text).selectable(false).extend());
                    let name = tr("dev.frame_counter_name");
                    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
                    response.accessible_name(name);
                });
        });
}

/// Screen rectangle of the hoop field, in points.
fn field_rect(camera: &Camera, viewport: Rect, hoop_mm: [f64; 2]) -> Rect {
    let hoop = hoop_rect(hoop_mm);
    Rect::from_two_pos(
        camera.to_screen(hoop.min.to_vec2(), viewport),
        camera.to_screen(hoop.max.to_vec2(), viewport),
    )
}

/// Paints the stage, the field, the frame, the grid and the centre marks.
fn paint(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    hoop_mm: [f64; 2],
    p: &Palette,
    grid: bool,
) {
    paint_base(painter, camera, viewport, hoop_mm, p);

    if grid {
        let hoop = hoop_rect(hoop_mm);
        let field = field_rect(camera, viewport, hoop_mm);
        paint_grid(painter, camera, viewport, hoop, field, p);
    }

    paint_frame_and_marks(painter, camera, viewport, hoop_mm, p);
}

/// Paints the stage and the field, under the fabric and the stitches.
fn paint_base(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    hoop_mm: [f64; 2],
    p: &Palette,
) {
    painter.rect_filled(viewport, 0, p.stage);

    let field = field_rect(camera, viewport, hoop_mm);
    painter.rect_filled(field, 0, p.panel_solid);
}

/// Paints the field border, the rounded frame and the centre marks, above the
/// fabric and the stitches.
fn paint_frame_and_marks(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    hoop_mm: [f64; 2],
    p: &Palette,
) {
    let field = field_rect(camera, viewport, hoop_mm);
    painter.rect_stroke(field, 0, Stroke::new(1.0, p.ink3), StrokeKind::Inside);

    let margin = FRAME_MM * camera.points_per_mm();
    let frame = field.expand(margin);
    painter.rect_stroke(
        frame,
        frame_radius(margin),
        Stroke::new(1.2, p.ink2),
        StrokeKind::Outside,
    );

    paint_centre_marks(painter, camera, viewport, p);
}

/// The radius of the frame around the field: 60 % of the margin, between 2 and
/// 40 points, so that it stays rounded at every zoom.
fn frame_radius(margin: f32) -> CornerRadius {
    let radius = (margin * 0.6).round().clamp(2.0, 40.0);
    CornerRadius::same(radius as u8)
}

/// Most grid lines drawn on one axis in a frame. With the zoom limits the
/// visible lines stay well under it; it guards against an absurd hoop.
const MAX_GRID_LINES: i32 = 2_000;

/// The grid inside `field`, the screen rectangle of `hoop` (model mm). Only
/// the lines inside the viewport are drawn: the work depends on the screen,
/// not on the size of the hoop.
fn paint_grid(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    hoop: Rect,
    field: Rect,
    p: &Palette,
) {
    let points_per_mm = camera.points_per_mm();
    let fine = Stroke::new(1.0, p.line);
    let coarse = Stroke::new(1.0, p.line2);
    let show_fine = fine_grid_visible(points_per_mm);

    // The model rectangle on screen (y up in the model).
    let a = camera.to_model(viewport.min, viewport);
    let b = camera.to_model(viewport.max, viewport);
    let visible = [
        (
            Axis::X,
            a.x.min(b.x).max(hoop.min.x),
            a.x.max(b.x).min(hoop.max.x),
        ),
        (
            Axis::Y,
            a.y.min(b.y).max(hoop.min.y),
            a.y.max(b.y).min(hoop.max.y),
        ),
    ];
    for (axis, lo, hi) in visible {
        // Also skips NaN bounds from a degenerate camera.
        if lo
            .partial_cmp(&hi)
            .is_none_or(|o| o == std::cmp::Ordering::Greater)
        {
            continue;
        }
        let first = (lo / GRID_FINE_MM).ceil() as i32;
        let last = (hi / GRID_FINE_MM).floor() as i32;
        if last.saturating_sub(first) > MAX_GRID_LINES {
            continue;
        }
        for step in first..=last {
            // Every fourth fine line is a coarse one, in its own colour.
            let stroke = if step % 4 == 0 {
                coarse
            } else if show_fine {
                fine
            } else {
                continue;
            };
            let mm = step as f32 * GRID_FINE_MM;
            line_at(painter, camera, viewport, field, axis, mm, stroke);
        }
    }
}

/// The axis a grid line crosses.
#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

/// One grid line at `mm` from the centre: vertical for [`Axis::X`],
/// horizontal for [`Axis::Y`].
fn line_at(
    painter: &egui::Painter,
    camera: &Camera,
    viewport: Rect,
    field: Rect,
    axis: Axis,
    mm: f32,
    stroke: Stroke,
) {
    match axis {
        Axis::X => {
            let x = camera.to_screen(Vec2::new(mm, 0.0), viewport).x;
            painter.line_segment(
                [Pos2::new(x, field.min.y), Pos2::new(x, field.max.y)],
                stroke,
            );
        }
        Axis::Y => {
            let y = camera.to_screen(Vec2::new(0.0, mm), viewport).y;
            painter.line_segment(
                [Pos2::new(field.min.x, y), Pos2::new(field.max.x, y)],
                stroke,
            );
        }
    }
}

/// A short cross at the centre of the hoop, in the accent colour.
fn paint_centre_marks(painter: &egui::Painter, camera: &Camera, viewport: Rect, p: &Palette) {
    let centre = camera.to_screen(Vec2::ZERO, viewport);
    let arm = 0.5 * CENTRE_MARK_MM * camera.points_per_mm();
    let stroke = Stroke::new(1.0, p.acc);
    painter.line_segment(
        [centre - Vec2::new(arm, 0.0), centre + Vec2::new(arm, 0.0)],
        stroke,
    );
    painter.line_segment(
        [centre - Vec2::new(0.0, arm), centre + Vec2::new(0.0, arm)],
        stroke,
    );
}

/// Ctrl + wheel and pinch zoom about the pointer, the wheel and a drag pan.
/// `true` when zoom steps are eased: egui's `animation_time` is zero in the
/// interface tests and when the user asks for less motion.
#[must_use]
pub fn smooth_zoom(ui: &egui::Ui) -> bool {
    ui.style().animation_time > 0.0
}

fn interact(
    ui: &egui::Ui,
    camera: &mut Camera,
    response: &egui::Response,
    viewport: Rect,
    smooth: bool,
    pan_tool: bool,
) {
    let (zoom_delta, scroll, space_down) = ui.input(|i| {
        (
            i.zoom_delta(),
            i.smooth_scroll_delta,
            i.key_down(egui::Key::Space),
        )
    });

    // egui already spreads a wheel step over a few frames; the camera follows
    // the sum, so steps that come while it moves add up smoothly.
    if (zoom_delta - 1.0).abs() > f32::EPSILON {
        let anchor = response.hover_pos().unwrap_or_else(|| viewport.center());
        if smooth {
            camera.zoom_about_smooth(zoom_delta, anchor, viewport);
        } else {
            camera.zoom_about(zoom_delta, anchor, viewport);
        }
    }

    if scroll != Vec2::ZERO && response.hovered() {
        camera.pan_by(scroll);
    }

    let panning = response.dragged_by(PointerButton::Middle)
        || ((space_down || pan_tool) && response.dragged_by(PointerButton::Primary));
    if panning {
        camera.pan_by(response.drag_delta());
    }
    // Let go while moving: the view glides on and slows down.
    let released = response.drag_stopped_by(PointerButton::Middle)
        || ((space_down || pan_tool) && response.drag_stopped_by(PointerButton::Primary));
    if smooth && released {
        let velocity = ui.input(|i| i.pointer.velocity());
        camera.fling(velocity);
    }
}

/// `true` when the fine grid is dense enough to be drawn at `points_per_mm`.
#[must_use]
pub fn fine_grid_visible(points_per_mm: f32) -> bool {
    GRID_FINE_MM * points_per_mm >= GRID_MIN_SPACING_PT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hoop_is_centred_on_the_origin() {
        let hoop = hoop_rect(DEFAULT_HOOP_MM);
        assert_eq!(hoop.width(), 100.0);
        assert_eq!(hoop.height(), 100.0);
        assert_eq!(hoop.center(), Pos2::ZERO);
        assert_eq!(hoop.min, Pos2::new(-50.0, -50.0));
        assert_eq!(hoop.max, Pos2::new(50.0, 50.0));
        let tall = hoop_rect([130.0, 180.0]);
        assert_eq!(tall.min, Pos2::new(-65.0, -90.0));
    }

    #[test]
    fn the_canvas_label_gives_the_hoop_size() {
        assert_eq!(
            canvas_label([130.0, 180.0]),
            "Telaio vuoto, 130 \u{d7} 180 mm"
        );
    }

    #[test]
    fn the_canvas_label_with_a_design_gives_file_and_stitches() {
        assert_eq!(
            canvas_label_design([100.0, 100.0], "prova.dst", 50_000),
            "Telaio 100 \u{d7} 100 mm, prova.dst, 50.000 punti"
        );
    }

    #[test]
    fn the_counter_text_uses_italian_numbers_and_dashes_without_data() {
        let empty = FrameStats::new();
        assert_eq!(
            frame_counter_text(&empty),
            "\u{2014} fps \u{b7} \u{2014} ms \u{b7} CPU \u{2014} ms"
        );

        let mut stats = FrameStats::new();
        for i in 0..=20 {
            stats.push(f64::from(i) * 0.020, Some(0.0025));
        }
        assert_eq!(
            frame_counter_text(&stats),
            "50 fps \u{b7} 20,0 ms \u{b7} CPU 2,5 ms"
        );
    }

    #[test]
    fn fit_keeps_the_frame_inside_the_viewport() {
        let viewport = Rect::from_min_size(Pos2::new(0.0, 60.0), Vec2::new(1280.0, 700.0));
        let mut camera = Camera::new();
        camera.fit(fit_rect(DEFAULT_HOOP_MM), viewport, FIT_MARGIN_PT);

        let hoop = hoop_rect(DEFAULT_HOOP_MM);
        let field = Rect::from_two_pos(
            camera.to_screen(hoop.min.to_vec2(), viewport),
            camera.to_screen(hoop.max.to_vec2(), viewport),
        );
        let frame = field.expand(FRAME_MM * camera.points_per_mm());
        assert!(
            viewport.shrink(FIT_MARGIN_PT - 0.01).contains_rect(frame),
            "frame {frame:?} outside {viewport:?}"
        );
    }

    #[test]
    fn a_huge_hoop_draws_only_the_visible_lines() {
        let ctx = egui::Context::default();
        let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 800.0));
        let mut camera = Camera::new();
        camera.set_zoom(1.0);
        let hoop = hoop_rect([10_000_000.0, 10_000_000.0]);
        let field = Rect::from_two_pos(
            camera.to_screen(hoop.min.to_vec2(), viewport),
            camera.to_screen(hoop.max.to_vec2(), viewport),
        );
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter_at(viewport);
            paint_grid(&painter, &camera, viewport, hoop, field, &theme::LIGHT);
        });
        let shapes = output.shapes.len();
        let mut textures = output.textures_delta;
        textures.clear();
        // About 1000 / 9.4 + 800 / 9.4 fine lines at 100 %, not millions.
        assert!(shapes < 400, "{shapes} shapes");
    }

    #[test]
    fn fine_grid_disappears_when_too_dense() {
        // 2.5 mm at 6 pt apart is the threshold.
        assert!(fine_grid_visible(2.4));
        assert!(!fine_grid_visible(2.0));
    }

    #[test]
    fn the_frame_radius_stays_readable() {
        assert_eq!(frame_radius(1.0).nw as f32, 2.0);
        assert!(frame_radius(1000.0).nw as f32 <= 40.0);
    }
}
