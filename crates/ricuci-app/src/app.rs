// SPDX-License-Identifier: AGPL-3.0-or-later

//! The application state and the root of the interface.
//!
//! A top bar with the document name and the theme switch, the hoop in the
//! middle with zoom and pan and the open design, and a status bar with the size
//! of the hoop, the pointer position and the zoom.

use std::path::PathBuf;

use eframe::egui::{self, Align, FontFamily, FontId, Layout, Margin, Pos2, Rect, RichText, Vec2};
use eframe::egui_wgpu::RenderState;
use ricuci_formats::{Format, ReadError, UnsupportedReason, WRITABLE, WarningCode, WriteError};

use crate::bench::{BenchOptions, BenchRun};
use crate::bench_design;
use crate::camera::ZOOM_STEP;
use crate::canvas::{self, CanvasState, Scene};
use crate::document::{self, OpenError};
use crate::editor::Editor;
use crate::files::{self, FileError, FileEvent, FileFailure, Files};
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::render;
use crate::theme::{self, Palette};
use crate::view::ViewMode;

/// Time after which a message without errors and warnings disappears, in
/// seconds of `egui::InputState::time`.
const MESSAGE_TIMEOUT_S: f64 = 8.0;

/// Options read once at start-up.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartOptions {
    /// Close the window after this many frames. Used by `cargo xtask smoke`.
    /// `None` runs normally.
    pub smoke_frames: Option<u32>,
    /// Development mode: frame counter and continuous repaint (`--dev`,
    /// `?dev`, or a debug build).
    pub dev: bool,
    /// Measure the frame rate and report it (`--bench`, `?bench`).
    pub bench: Option<BenchOptions>,
    /// File to open at start-up (desktop: the first free argument).
    pub open_path: Option<PathBuf>,
}

impl StartOptions {
    /// Parses the command line arguments of the desktop app.
    ///
    /// - `--smoke` closes the window after [`RicuciApp::SMOKE_FRAMES`] frames;
    /// - `--dev` turns development mode on;
    /// - `--bench` measures the frame rate, optionally of the file that
    ///   follows it when that argument does not start with `--`;
    /// - `--glass` measures with the floating glass panels;
    /// - the first free argument is the file to open.
    #[must_use]
    ///
    /// Arguments are `OsString`s: a file name that is not valid Unicode still
    /// opens (`std::env::args` would panic on it).
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<std::ffi::OsString>,
    {
        let args: Vec<std::ffi::OsString> = args.into_iter().map(Into::into).collect();
        let is_flag = |arg: &std::ffi::OsString| arg.to_str().is_some_and(|a| a.starts_with("--"));
        let mut options = Self::default();
        let mut glass = false;
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            match arg.to_str() {
                Some("--smoke") => options.smoke_frames = Some(RicuciApp::SMOKE_FRAMES),
                Some("--dev") => options.dev = true,
                Some("--glass") => glass = true,
                Some("--bench") => {
                    options.bench = Some(BenchOptions::default());
                    if let Some(next) = args.get(i + 1)
                        && !is_flag(next)
                    {
                        options.open_path = Some(PathBuf::from(next));
                        i += 1;
                    }
                }
                _ if is_flag(arg) => {}
                _ => {
                    if options.open_path.is_none() {
                        options.open_path = Some(PathBuf::from(arg));
                    }
                }
            }
            i += 1;
        }
        if let Some(bench) = options.bench.as_mut() {
            bench.glass = glass;
        }
        options
    }

    /// Parses the query string of the browser URL (`?dev&bench&glass&gl`);
    /// `gl` is returned by [`parse_query`] and stays out of [`StartOptions`].
    #[must_use]
    pub fn from_query(search: &str) -> Self {
        let query = parse_query(search);
        Self {
            smoke_frames: None,
            dev: query.dev,
            bench: query.bench.then(|| BenchOptions {
                glass: query.glass,
                ..BenchOptions::default()
            }),
            open_path: None,
        }
    }
}

/// Flags read from the browser query string.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueryOptions {
    /// Development mode (`?dev`).
    pub dev: bool,
    /// Frame-rate measurement (`?bench`).
    pub bench: bool,
    /// Measure with the floating glass panels (`?glass`).
    pub glass: bool,
    /// Use only the WebGL backend (`?gl`).
    pub gl: bool,
}

/// Parses a browser query string such as `?dev&bench&gl`.
#[must_use]
pub fn parse_query(search: &str) -> QueryOptions {
    let mut query = QueryOptions::default();
    let body = search.strip_prefix('?').unwrap_or(search);
    for part in body.split('&') {
        match part.trim() {
            "dev" => query.dev = true,
            "bench" => query.bench = true,
            "glass" => query.glass = true,
            "gl" => query.gl = true,
            _ => {}
        }
    }
    query
}

/// A message shown at the bottom of the canvas.
#[derive(Debug, Clone)]
struct MessageState {
    text: String,
    warnings: Vec<String>,
    error: bool,
    shown_at: Option<f64>,
}

impl MessageState {
    fn new(text: String, error: bool, warnings: Vec<String>) -> Self {
        Self {
            text,
            warnings,
            error,
            shown_at: None,
        }
    }

    fn persistent(&self) -> bool {
        self.error || !self.warnings.is_empty()
    }
}

/// The whole application.
#[derive(Debug)]
pub struct RicuciApp {
    smoke_frames_left: Option<u32>,
    canvas: CanvasState,
    editor: Editor,
    dev: bool,
    /// CPU time of the previous frame, from eframe (`None` in the tests).
    cpu_s: Option<f32>,
    document_name: String,
    cursor_mm: Option<Vec2>,
    /// The last rectangle of the canvas, for the shortcuts of the status bar.
    viewport: Rect,
    /// Zoom steps are eased (see [`canvas::smooth_zoom`]).
    smooth_zoom: bool,
    files: Files,
    message: Option<MessageState>,
}

impl RicuciApp {
    /// Frames shown by `ricuci-app --smoke` before the window closes.
    pub const SMOKE_FRAMES: u32 = 120;

    /// Installs fonts, colours and measurements on `ctx`.
    ///
    /// [`RicuciApp::new`] calls it; the interface tests call it on the context of
    /// their harness, which they only get after it is built.
    pub fn install(ctx: &egui::Context) {
        fonts::install_fonts(ctx);
        theme::install(ctx);
        // Ctrl + «+», Ctrl + «−» and Ctrl + 0 zoom the hoop, not the whole
        // interface: egui's own keyboard zoom would take the same keys.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        // The first theme is the one of the system; the top bar switches it.
        ctx.set_theme(egui::ThemePreference::System);
    }

    /// Creates the application and installs fonts and style on `ctx`.
    ///
    /// `render` is the wgpu state of eframe; the stitch renderer installs its
    /// pipeline there. Interface tests pass `None`: the canvas then draws the
    /// hoop without stitches.
    #[must_use]
    pub fn new(ctx: &egui::Context, options: StartOptions, render: Option<&RenderState>) -> Self {
        Self::install(ctx);
        if let Some(render) = render {
            render::install(render);
        }
        let mut canvas = CanvasState::default();
        // The measurement draws the synthetic design unless a file is given.
        let editor = options
            .bench
            .as_ref()
            .filter(|_| options.open_path.is_none())
            .and_then(|bench| {
                let count = format::count(bench.stitches);
                let design = bench_design::synthetic(bench.stitches);
                ricuci_doc::Document::from_machine(&design, document::block_name)
                    .ok()
                    .map(|doc| {
                        Editor::from_document(
                            doc,
                            tr_args("dev.synthetic_name", &[("count", &count)]),
                            None,
                        )
                    })
            })
            .unwrap_or_default();
        let mut editor = editor;
        if options.bench.as_ref().is_some_and(|b| b.glass) {
            editor.panels = crate::editor::PanelStyle::Floating;
        }
        canvas.bench = options.bench.clone().map(BenchRun::new);
        #[allow(unused_mut)]
        let mut app = Self {
            smoke_frames_left: options.smoke_frames,
            canvas,
            editor,
            dev: options.dev || cfg!(debug_assertions),
            cpu_s: None,
            document_name: tr("header.untitled").to_owned(),
            cursor_mm: None,
            viewport: Rect::from_min_size(Pos2::ZERO, Vec2::ZERO),
            smooth_zoom: true,
            files: Files::new(),
            message: None,
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = options.open_path {
            let name = files::file_name_of_path(&path);
            match files::read_path(&path) {
                Ok(bytes) => {
                    let _ = app.open_bytes(&name, &bytes);
                }
                Err(error) => {
                    let reason = file_error_text(error);
                    app.show_open_failed(&name, reason);
                }
            }
        }
        app
    }

    /// The editor with the open document.
    #[must_use]
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// The editor, to change the document from the tests.
    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    /// The view of the stitches.
    #[must_use]
    pub fn view(&self) -> ViewMode {
        self.canvas.view
    }

    /// Opens a `.ric` or machine file from its bytes, as the dialog and the
    /// drag and drop do.
    ///
    /// # Errors
    ///
    /// The [`OpenError`] of [`document::open`]; the open design stays.
    pub fn open_bytes(&mut self, file_name: &str, bytes: &[u8]) -> Result<(), OpenError> {
        match document::open(file_name, bytes) {
            Ok(opened) => {
                let file = opened.file_name.clone();
                let editor =
                    Editor::from_document(opened.document, opened.file_name, opened.format);
                let stats = editor.mesh().stats;
                let stitches = format::count(stats.stitches);
                let colors = stats.colors.to_string();
                self.set_design(editor);
                let text = tr_args(
                    "message.opened",
                    &[
                        ("file", &file),
                        ("stitches", &stitches),
                        ("colors", &colors),
                    ],
                );
                self.message = Some(MessageState::new(text, false, Vec::new()));
                Ok(())
            }
            Err(err) => {
                let reason = open_error_text(&err);
                self.show_open_failed(file_name, reason);
                Err(err)
            }
        }
    }

    /// Shows the message of a file that could not be opened.
    fn show_open_failed(&mut self, file_name: &str, reason: &str) {
        let text = tr_args(
            "message.open_failed",
            &[("file", file_name), ("reason", reason)],
        );
        self.message = Some(MessageState::new(text, true, Vec::new()));
    }

    /// Shows `editor`: the document takes the name of the file without its
    /// extension, and the view frames the new hoop.
    fn set_design(&mut self, editor: Editor) {
        let file_name = editor.file_name();
        let stem = file_name
            .rsplit_once('.')
            .map_or(file_name, |(stem, _)| stem);
        if !stem.is_empty() {
            stem.clone_into(&mut self.document_name);
        }
        self.canvas.fit_pending = true;
        self.canvas.frame_stats.clear();
        self.editor = editor;
    }

    /// Width and height of the hoop in millimetres.
    #[must_use]
    pub fn hoop_mm(&self) -> [f64; 2] {
        self.editor.hoop_mm()
    }

    /// The zoom in percent of the real size.
    #[must_use]
    pub fn zoom_percent(&self) -> f32 {
        self.canvas.camera.zoom_percent()
    }

    /// The name of the document, as typed in the top bar.
    #[must_use]
    pub fn document_name(&self) -> &str {
        &self.document_name
    }

    /// Draws the whole interface into `ui`. Tests call this through
    /// `egui_kittest`.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let palette = theme::palette_of(ui);
        self.smooth_zoom = canvas::smooth_zoom(ui);
        self.poll_files();
        self.poll_dropped(ui.ctx());

        egui::Panel::top("top_bar")
            .frame(theme::bar_frame(&palette))
            .show(ui, |ui| self.top_bar(ui, &palette));

        egui::Panel::bottom("status_bar")
            .frame(theme::bar_frame(&palette))
            .show(ui, |ui| self.status_bar(ui, &palette));

        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(palette.stage))
            .show(ui, |ui| {
                self.editor.refresh();
                let scene = Scene {
                    dev: self.dev,
                    cpu_s: self.cpu_s,
                    glass: self.editor.panels == crate::editor::PanelStyle::Floating,
                    playhead: None,
                };
                let output = canvas::show(ui, &mut self.canvas, &mut self.editor, &scene);
                self.viewport = output.viewport;
                self.cursor_mm = output.cursor_mm;
                self.handle_shortcuts(ui.ctx());
            });

        if hovering {
            self.paint_drop_hint(ui.ctx(), &palette);
        }
        self.show_message(ui.ctx(), &palette);
    }

    /// Reads the events of the file service and updates the interface.
    fn poll_files(&mut self) {
        let events = self.files.poll();
        for event in events {
            match event {
                FileEvent::Opened { name, bytes } => {
                    let _ = self.open_bytes(&name, &bytes);
                }
                FileEvent::Saved { name, warnings } => {
                    let warnings: Vec<String> = warnings
                        .into_iter()
                        .map(|code| warning_text(code).to_owned())
                        .collect();
                    let text = tr_args("message.saved", &[("file", &name)]);
                    self.message = Some(MessageState::new(text, false, warnings));
                }
                FileEvent::Cancelled => {}
                FileEvent::Failed(failure) => match failure {
                    FileFailure::Open { name, error } => {
                        let reason = file_error_text(error);
                        self.show_open_failed(&name, reason);
                    }
                    FileFailure::Save { format, error } => {
                        let reason = file_error_text(error);
                        self.show_save_failed(format, reason);
                    }
                },
            }
        }
    }

    /// Hands the first dropped file to the file service.
    fn poll_dropped(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.first().cloned());
        if let Some(file) = dropped {
            self.files.dropped(ctx, file);
        }
    }

    /// Computes the bytes of `format` and starts the save dialog.
    fn start_save(&mut self, ctx: &egui::Context, format: Format) {
        if self.editor.document().objects.is_empty() {
            return;
        }
        let label = self.document_name.clone();
        let date = files::now_stamp();
        match document::export(self.editor.output(), format, &label, &date) {
            Ok(written) => {
                let warnings = written.warnings.into_iter().map(|w| w.code).collect();
                let file_name = files::proposed_file_name(&self.document_name, format);
                self.files
                    .save(ctx, format, file_name, written.bytes, warnings);
            }
            Err(err) => {
                let reason = write_error_text(&err);
                self.show_save_failed(format, reason);
            }
        }
    }

    /// Shows the message of a failed save.
    fn show_save_failed(&mut self, format: Format, reason: &str) {
        let format_name = files::format_label(format);
        let text = tr_args(
            "message.save_failed",
            &[("format", &format_name), ("reason", reason)],
        );
        self.message = Some(MessageState::new(text, true, Vec::new()));
    }

    /// Paints the veil and the hint while a file is dragged over the window.
    fn paint_drop_hint(&self, ctx: &egui::Context, p: &Palette) {
        let viewport = self.viewport;
        let veil =
            egui::Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), 190);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop_veil"),
        ));
        painter.rect_filled(viewport, 0.0, veil);
        egui::Area::new(egui::Id::unique("drop_hint"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(viewport.center())
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(p.panel)
                    .stroke(egui::Stroke::new(1.0, p.line2))
                    .corner_radius(egui::CornerRadius::same(theme::CARD_RADIUS))
                    .inner_margin(Margin::symmetric(18, 12))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(tr("file.drop_hint"))
                                .font(fonts::sans_medium(15.0))
                                .color(p.ink),
                        );
                    });
            });
    }

    /// Draws the current message at the bottom of the canvas and dismisses it
    /// when it is not persistent and its time is over.
    fn show_message(&mut self, ctx: &egui::Context, p: &Palette) {
        let now = ctx.input(|i| i.time);
        let viewport = self.viewport;
        let Some(message) = self.message.as_mut() else {
            return;
        };
        let shown_at = *message.shown_at.get_or_insert(now);
        if !message.persistent() && now - shown_at >= MESSAGE_TIMEOUT_S {
            self.message = None;
            return;
        }
        let mut close = false;
        egui::Area::new(egui::Id::unique("status_message"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(viewport.center().x, viewport.max.y - 16.0))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(p.panel)
                    .stroke(egui::Stroke::new(1.0, p.line2))
                    .corner_radius(egui::CornerRadius::same(theme::CARD_RADIUS))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            let color = if message.error { p.err } else { p.ink };
                            // One line per sentence: the area at the bottom of the
                            // canvas would otherwise wrap them in a narrow column.
                            ui.add(
                                egui::Label::new(RichText::new(message.text.as_str()).color(color))
                                    .extend(),
                            );
                            for line in &message.warnings {
                                ui.add(
                                    egui::Label::new(RichText::new(line.as_str()).color(p.ink))
                                        .extend(),
                                );
                            }
                            if message.persistent()
                                && ui.add(theme::small_button(tr("message.close"))).clicked()
                            {
                                close = true;
                            }
                        });
                    });
            });
        if close {
            self.message = None;
        }
    }

    /// The title, the document name, the file buttons and the theme switch.
    fn top_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            ui.label(
                RichText::new(tr("app.title"))
                    .font(fonts::serif(20.0))
                    .color(p.ink),
            );
            ui.add_space(18.0);

            let field = egui::TextEdit::singleline(&mut self.document_name)
                .font(FontId::new(12.0, FontFamily::Monospace))
                .desired_width(240.0)
                .min_size(Vec2::new(240.0, theme::FIELD_HEIGHT))
                .margin(Margin::symmetric(9, 7));
            ui.add(field).accessible_name(tr("header.document_name"));

            ui.add_space(8.0);
            let open = ui
                .add(theme::button(tr("file.open")))
                .accessible_name(tr("file.open_name"));
            if open.clicked() {
                self.files.open(ui.ctx());
            }

            let mut chosen: Option<Format> = None;
            let has_objects = !self.editor.document().objects.is_empty();
            ui.add_enabled_ui(has_objects, |ui| {
                let (response, _) = egui::containers::menu::MenuButton::from_button(theme::button(
                    tr("file.save_as"),
                ))
                .ui(ui, |ui| {
                    for format in WRITABLE {
                        if ui
                            .add(theme::small_button(files::format_label(format)))
                            .clicked()
                        {
                            chosen = Some(format);
                            ui.close();
                        }
                    }
                });
                response.accessible_name(tr("file.save_as_name"));
            });
            if let Some(format) = chosen {
                self.start_save(ui.ctx(), format);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.theme_switch(ui);
            });
        });
    }

    /// The segmented switch between the light and the dark theme.
    fn theme_switch(&mut self, ui: &mut egui::Ui) {
        let theme = ui.ctx().theme();
        let is_light = theme == egui::Theme::Light;

        // Right to left: dark first, so light is drawn on the left.
        if ui
            .add(theme::button(tr("header.theme_dark")).selected(!is_light))
            .clicked()
        {
            ui.ctx().set_theme(egui::ThemePreference::Dark);
        }
        if ui
            .add(theme::button(tr("header.theme_light")).selected(is_light))
            .clicked()
        {
            ui.ctx().set_theme(egui::ThemePreference::Light);
        }
    }

    /// The size of the hoop, the pointer position and the zoom controls.
    fn status_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mono = FontId::new(11.0, FontFamily::Monospace);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(hoop_size_text(self.hoop_mm()))
                    .font(mono.clone())
                    .color(p.ink2),
            );
            if !self.editor.document().objects.is_empty() {
                let stats = self.editor.mesh().stats;
                let stitches = format::count(stats.stitches);
                let colors = stats.colors.to_string();
                let text = tr_args(
                    "status.design",
                    &[("stitches", &stitches), ("colors", &colors)],
                );
                ui.add_space(10.0);
                ui.label(RichText::new(text).font(mono.clone()).color(p.ink2));
            }
            if let Some(cursor) = self.cursor_mm {
                ui.add_space(10.0);
                ui.label(
                    RichText::new(cursor_text(cursor))
                        .font(mono.clone())
                        .color(p.ink2),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let fit = ui
                    .add(theme::small_button(tr("view.fit_label")))
                    .accessible_name(tr("view.fit"));
                if fit.clicked() {
                    self.fit();
                }

                let zoom_in = ui
                    .add(theme::small_button(tr("view.zoom_in_label")))
                    .accessible_name(tr("view.zoom_in"));
                if zoom_in.clicked() {
                    self.zoom_about_center(ZOOM_STEP);
                }

                let percent = tr_args(
                    "status.zoom",
                    &[("value", &format::percent(self.canvas.camera.zoom_percent()))],
                );
                ui.label(RichText::new(percent).font(mono.clone()).color(p.ink2));

                let zoom_out = ui
                    .add(theme::small_button(tr("view.zoom_out_label")))
                    .accessible_name(tr("view.zoom_out"));
                if zoom_out.clicked() {
                    self.zoom_about_center(1.0 / ZOOM_STEP);
                }
            });
        });
    }

    /// Ctrl + 0 frames the hoop, Ctrl + «+» and Ctrl + «−» zoom by a step,
    /// Ctrl + O opens a file.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (open, fit, zoom_in, zoom_out) = ctx.input(|i| {
            let shortcut = i.modifiers.command || i.modifiers.ctrl;
            // Ctrl + O once per press: a held key repeats, and each repeat
            // would ask for another dialog.
            let open = i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::O,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } if modifiers.command || modifiers.ctrl
                )
            });
            (
                open,
                shortcut && i.key_pressed(egui::Key::Num0),
                shortcut && i.key_pressed(egui::Key::Plus),
                shortcut && i.key_pressed(egui::Key::Minus),
            )
        });

        if open {
            self.files.open(ctx);
        } else if fit {
            self.fit();
        } else if zoom_in {
            self.zoom_about_center(ZOOM_STEP);
        } else if zoom_out {
            self.zoom_about_center(1.0 / ZOOM_STEP);
        }
    }

    /// Frames the hoop in the canvas, as «Adatta» and Ctrl + 0 do.
    fn fit(&mut self) {
        if self.viewport.width() < 1.0 || self.viewport.height() < 1.0 {
            self.canvas.fit_pending = true;
            return;
        }
        let hoop = canvas::fit_rect(self.hoop_mm());
        let camera = &mut self.canvas.camera;
        if self.smooth_zoom {
            camera.fit_smooth(hoop, self.viewport, canvas::FIT_MARGIN_PT);
        } else {
            camera.fit(hoop, self.viewport, canvas::FIT_MARGIN_PT);
        }
    }

    /// Zooms by `factor` around the centre of the canvas.
    fn zoom_about_center(&mut self, factor: f32) {
        if self.viewport.width() < 1.0 || self.viewport.height() < 1.0 {
            return;
        }
        let camera = &mut self.canvas.camera;
        if self.smooth_zoom {
            camera.zoom_about_smooth(factor, self.viewport.center(), self.viewport);
        } else {
            camera.zoom_about(factor, self.viewport.center(), self.viewport);
        }
    }

    fn smoke_tick(&mut self, ctx: &egui::Context) {
        if let Some(left) = self.smoke_frames_left.as_mut() {
            if *left == 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                *left -= 1;
                ctx.request_repaint();
            }
        }
    }
}

/// «Telaio 100 × 100 mm».
fn hoop_size_text(hoop_mm: [f64; 2]) -> String {
    tr_args(
        "status.hoop_size",
        &[
            ("width", &format::length(hoop_mm[0])),
            ("height", &format::length(hoop_mm[1])),
        ],
    )
}

/// «X 12,5 mm · Y −3,0 mm».
fn cursor_text(cursor: Vec2) -> String {
    tr_args(
        "status.cursor",
        &[
            ("x", &format::coordinate(f64::from(cursor.x))),
            ("y", &format::coordinate(f64::from(cursor.y))),
        ],
    )
}

/// Italian text of a writer warning code.
fn warning_text(code: WarningCode) -> &'static str {
    match code {
        WarningCode::Delta63Shifted => tr("warning.delta_63_shifted"),
        WarningCode::Metadata0x83Zeroed => tr("warning.metadata_0x83_zeroed"),
        WarningCode::FillerThread => tr("warning.filler_thread"),
        WarningCode::ColorQuantized => tr("warning.color_quantized"),
        WarningCode::HoopFitExceeded => tr("warning.hoop_fit_exceeded"),
        WarningCode::HoopUnsupported => tr("warning.hoop_unsupported"),
        WarningCode::TrimDropped => tr("warning.trim_dropped"),
        _ => tr("warning.other"),
    }
}

/// Italian text of an error that stopped a file from opening.
#[allow(unreachable_patterns)]
fn open_error_text(err: &OpenError) -> &'static str {
    match err {
        OpenError::UnknownFormat => tr("error.unknown_format"),
        OpenError::TooLarge => tr("error.too_large"),
        OpenError::DesignTooLarge => tr("error.design_too_large"),
        OpenError::Read(read) => read_error_text(read),
        _ => tr("error.other"),
    }
}

/// Italian text of a reader error.
fn read_error_text(err: &ReadError) -> &'static str {
    match err {
        ReadError::NotReadable(_) => tr("error.not_readable"),
        ReadError::BadSignature => tr("error.bad_signature"),
        ReadError::Truncated => tr("error.truncated"),
        ReadError::Corrupt { .. } => tr("error.corrupt"),
        ReadError::TooLarge => tr("error.too_large"),
        _ => tr("error.other"),
    }
}

/// Italian text of a writer error.
fn write_error_text(err: &WriteError) -> &'static str {
    match err {
        WriteError::NotWritable(_) => tr("error.not_writable"),
        WriteError::Unsupported(reason) => unsupported_text(*reason),
        WriteError::InvalidOption { .. } => tr("error.invalid_option"),
        WriteError::NonFinite => tr("error.non_finite"),
        _ => tr("error.other"),
    }
}

/// Italian text of a reason a format cannot store the design.
fn unsupported_text(reason: UnsupportedReason) -> &'static str {
    match reason {
        UnsupportedReason::Empty => tr("error.unsupported_empty"),
        UnsupportedReason::MultiColor => tr("error.unsupported_multi_color"),
        UnsupportedReason::Trim => tr("error.unsupported_trim"),
        UnsupportedReason::Jump => tr("error.unsupported_jump"),
        UnsupportedReason::Stop => tr("error.unsupported_stop"),
        UnsupportedReason::DeltaRange => tr("error.unsupported_delta_range"),
        UnsupportedReason::TooManyRecords => tr("error.unsupported_too_many_records"),
        UnsupportedReason::TooLarge => tr("error.unsupported_too_large"),
        _ => tr("error.other"),
    }
}

/// Italian text of a disk or size failure of the file service.
fn file_error_text(err: FileError) -> &'static str {
    match err {
        FileError::TooLarge => tr("error.too_large"),
        FileError::DiskRead => tr("error.disk_read"),
        FileError::DiskWrite => tr("error.disk_write"),
    }
}

impl eframe::App for RicuciApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.cpu_s = frame.info().cpu_usage;
        self.smoke_tick(ui.ctx());
        self.show(ui);
    }

    /// The token `bg` of the current theme. eframe's default is a dark grey
    /// that shows through the translucent borders of the bars.
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        background(visuals).to_normalized_gamma_f32()
    }
}

/// The background token of the theme of `visuals`.
fn background(visuals: &egui::Visuals) -> egui::Color32 {
    let theme = if visuals.dark_mode {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    theme::palette(theme).bg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_background_is_the_bg_token() {
        assert_eq!(
            background(&theme::visuals(egui::Theme::Light)),
            theme::LIGHT.bg
        );
        assert_eq!(
            background(&theme::visuals(egui::Theme::Dark)),
            theme::DARK.bg
        );
    }

    #[test]
    fn the_hoop_size_is_written_with_its_unit() {
        assert_eq!(
            hoop_size_text(canvas::DEFAULT_HOOP_MM),
            "Telaio 100 \u{d7} 100 mm"
        );
        assert_eq!(hoop_size_text([130.0, 180.0]), "Telaio 130 \u{d7} 180 mm");
    }

    #[test]
    fn coordinates_use_a_comma_and_the_minus_sign() {
        assert_eq!(
            cursor_text(Vec2::new(12.5, -3.0)),
            "X 12,5 mm \u{b7} Y \u{2212}3,0 mm"
        );
    }

    #[test]
    fn start_options_read_the_desktop_arguments() {
        let defaults = StartOptions::from_args(Vec::<String>::new());
        assert_eq!(defaults, StartOptions::default());

        let smoke = StartOptions::from_args(["--smoke"]);
        assert_eq!(smoke.smoke_frames, Some(RicuciApp::SMOKE_FRAMES));
        assert!(!smoke.dev);
        assert_eq!(smoke.bench, None);
        assert_eq!(smoke.open_path, None);

        let dev = StartOptions::from_args(["--dev"]);
        assert!(dev.dev);

        let bench = StartOptions::from_args(["--bench"]);
        assert_eq!(bench.bench, Some(BenchOptions::default()));
        assert_eq!(bench.open_path, None);

        let bench_file = StartOptions::from_args(["--bench", "lobster.pes"]);
        assert_eq!(bench_file.bench, Some(BenchOptions::default()));
        assert_eq!(bench_file.open_path, Some(PathBuf::from("lobster.pes")));

        let file = StartOptions::from_args(["lobster.pes", "--dev", "other.dst"]);
        assert!(file.dev);
        assert_eq!(file.open_path, Some(PathBuf::from("lobster.pes")));

        let flag_after_bench = StartOptions::from_args(["--bench", "--dev"]);
        assert!(flag_after_bench.dev);
        assert_eq!(flag_after_bench.open_path, None);
    }

    #[test]
    fn the_query_string_gives_the_browser_flags() {
        assert_eq!(parse_query(""), QueryOptions::default());
        assert_eq!(
            parse_query("?dev&bench&gl&glass"),
            QueryOptions {
                dev: true,
                bench: true,
                glass: true,
                gl: true,
            }
        );
        assert_eq!(
            parse_query("bench"),
            QueryOptions {
                dev: false,
                bench: true,
                glass: false,
                gl: false,
            }
        );
        assert_eq!(
            parse_query("?gl&unknown"),
            QueryOptions {
                dev: false,
                bench: false,
                glass: false,
                gl: true,
            }
        );
    }

    #[test]
    fn start_options_come_from_the_query_string() {
        let options = StartOptions::from_query("?dev&bench&gl");
        assert!(options.dev);
        assert_eq!(options.bench, Some(BenchOptions::default()));
        assert_eq!(options.smoke_frames, None);
        assert_eq!(options.open_path, None);
        assert_eq!(StartOptions::from_query("?gl"), StartOptions::default());
    }

    #[test]
    fn every_writer_warning_has_its_italian_text() {
        let cases = [
            (
                WarningCode::Delta63Shifted,
                "Un punto si è spostato di 0,1 mm: ZHS non può scrivere quella distanza.",
            ),
            (
                WarningCode::Metadata0x83Zeroed,
                "Un dato dell'intestazione ZHS è stato azzerato.",
            ),
            (
                WarningCode::FillerThread,
                "Ci sono più blocchi colore che fili: è stato aggiunto un filo.",
            ),
            (
                WarningCode::ColorQuantized,
                "I colori sono diventati i più vicini della tabella fili del formato.",
            ),
            (
                WarningCode::HoopFitExceeded,
                "Il disegno è più grande del telaio del formato.",
            ),
            (
                WarningCode::HoopUnsupported,
                "Il formato non può indicare questo telaio.",
            ),
            (
                WarningCode::TrimDropped,
                "Il formato non registra i tagli: sono stati tolti.",
            ),
        ];
        for (code, expected) in cases {
            assert_eq!(warning_text(code), expected, "{code:?}");
        }
        assert_eq!(
            warning_text(WarningCode::TrimDropped),
            tr("warning.trim_dropped")
        );
    }

    #[test]
    fn every_open_error_has_its_italian_text() {
        assert_eq!(
            open_error_text(&OpenError::UnknownFormat),
            "non riconosco il formato del file."
        );
        assert_eq!(
            open_error_text(&OpenError::TooLarge),
            "il file supera i 16 MB."
        );

        let read_cases = [
            (
                ReadError::NotReadable(Format::Dst),
                "Ricuci non legge questo formato.",
            ),
            (
                ReadError::BadSignature,
                "il contenuto non corrisponde al formato.",
            ),
            (ReadError::Truncated, "il file è incompleto."),
            (
                ReadError::Corrupt { what: "test" },
                "il file è danneggiato.",
            ),
            (ReadError::TooLarge, "il file supera i 16 MB."),
        ];
        for (err, expected) in read_cases {
            let text = open_error_text(&OpenError::Read(err.clone()));
            assert_eq!(text, expected, "{err:?}");
            assert_eq!(read_error_text(&err), expected, "{err:?}");
        }
    }

    #[test]
    fn every_write_error_has_its_italian_text() {
        let cases = [
            (
                WriteError::NotWritable(Format::Pcs),
                "Ricuci non scrive questo formato.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::Empty),
                "il disegno non ha punti.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::MultiColor),
                "il formato ammette un solo colore.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::Trim),
                "il formato non ammette tagli.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::Jump),
                "il formato non ammette salti.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::Stop),
                "il formato non ammette soste.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::DeltaRange),
                "uno spostamento è più lungo di quanto il formato possa scrivere.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::TooManyRecords),
                "il disegno ha più punti di quanti il formato ne conti.",
            ),
            (
                WriteError::Unsupported(UnsupportedReason::TooLarge),
                "il disegno è più grande di quanto il formato possa scrivere.",
            ),
            (
                WriteError::InvalidOption { name: "date" },
                "un'opzione di salvataggio non è valida.",
            ),
            (
                WriteError::NonFinite,
                "il disegno ha coordinate non valide.",
            ),
        ];
        for (err, expected) in cases {
            assert_eq!(write_error_text(&err), expected, "{err:?}");
        }
    }

    #[test]
    fn every_file_error_has_its_italian_text() {
        assert_eq!(
            file_error_text(FileError::TooLarge),
            "il file supera i 16 MB."
        );
        assert_eq!(
            file_error_text(FileError::DiskRead),
            "non riesco a leggere il file dal disco."
        );
        assert_eq!(
            file_error_text(FileError::DiskWrite),
            "non riesco a scrivere il file sul disco."
        );
    }
}
