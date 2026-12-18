// SPDX-License-Identifier: AGPL-3.0-or-later

//! The application state and the root of the interface.
//!
//! A top bar with the document name and the theme switch, the hoop in the
//! middle with zoom and pan and the open design, and a status bar with the size
//! of the hoop, the pointer position and the zoom.

use std::path::PathBuf;

use eframe::egui::{self, Align, FontFamily, FontId, Layout, Margin, Pos2, Rect, RichText, Vec2};
use eframe::egui_wgpu::RenderState;

use crate::bench::{BenchOptions, BenchRun};
use crate::bench_design;
use crate::camera::ZOOM_STEP;
use crate::canvas::{self, CanvasState, Scene};
use crate::document::{self, LoadedDesign, OpenError};
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::render;
use crate::theme::{self, Palette};
use crate::view::ViewMode;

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

/// The whole application.
#[derive(Debug)]
pub struct RicuciApp {
    smoke_frames_left: Option<u32>,
    canvas: CanvasState,
    design: Option<LoadedDesign>,
    dev: bool,
    /// CPU time of the previous frame, from eframe (`None` in the tests).
    cpu_s: Option<f32>,
    document_name: String,
    cursor_mm: Option<Vec2>,
    /// The last rectangle of the canvas, for the shortcuts of the status bar.
    viewport: Rect,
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
        let design = options.bench.as_ref().and_then(|bench| {
            options.open_path.is_none().then(|| {
                let count = format::count(bench.stitches);
                LoadedDesign::from_design(
                    &tr_args("dev.synthetic_name", &[("count", &count)]),
                    None,
                    bench_design::synthetic(bench.stitches),
                )
            })
        });
        canvas.bench = options.bench.clone().map(BenchRun::new);
        Self {
            smoke_frames_left: options.smoke_frames,
            canvas,
            design,
            dev: options.dev || cfg!(debug_assertions),
            cpu_s: None,
            document_name: tr("header.untitled").to_owned(),
            cursor_mm: None,
            viewport: Rect::from_min_size(Pos2::ZERO, Vec2::ZERO),
        }
    }

    /// The open design, if any.
    #[must_use]
    pub fn design(&self) -> Option<&LoadedDesign> {
        self.design.as_ref()
    }

    /// The view of the stitches.
    #[must_use]
    pub fn view(&self) -> ViewMode {
        self.canvas.view
    }

    /// Opens a machine file from its bytes, as the dialog and the drag and drop
    /// do.
    ///
    /// # Errors
    ///
    /// The [`OpenError`] of [`document::open`]; the open design stays.
    pub fn open_bytes(&mut self, file_name: &str, bytes: &[u8]) -> Result<(), OpenError> {
        let loaded = document::open(file_name, bytes)?;
        self.set_design(loaded);
        Ok(())
    }

    /// Shows `loaded`: the document takes the name of the file without its
    /// extension, and the view frames the new hoop.
    fn set_design(&mut self, loaded: LoadedDesign) {
        let stem = loaded
            .file_name
            .rsplit_once('.')
            .map_or(loaded.file_name.as_str(), |(stem, _)| stem);
        if !stem.is_empty() {
            stem.clone_into(&mut self.document_name);
        }
        self.canvas.fit_pending = true;
        self.canvas.frame_stats.clear();
        self.design = Some(loaded);
    }

    /// Width and height of the hoop in millimetres: the one of the open design,
    /// or the default.
    #[must_use]
    pub fn hoop_mm(&self) -> [f64; 2] {
        self.design
            .as_ref()
            .map_or(canvas::DEFAULT_HOOP_MM, |d| d.hoop_mm)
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

        egui::Panel::top("top_bar")
            .frame(theme::bar_frame(&palette))
            .show(ui, |ui| self.top_bar(ui, &palette));

        egui::Panel::bottom("status_bar")
            .frame(theme::bar_frame(&palette))
            .show(ui, |ui| self.status_bar(ui, &palette));

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(palette.stage))
            .show(ui, |ui| {
                let scene = Scene {
                    hoop_mm: self.hoop_mm(),
                    design: self.design.as_ref(),
                    dev: self.dev,
                    cpu_s: self.cpu_s,
                };
                let output = canvas::show(ui, &mut self.canvas, &scene);
                self.viewport = output.viewport;
                self.cursor_mm = output.cursor_mm;
                self.handle_shortcuts(ui.ctx());
            });
    }

    /// The title, the document name and the theme switch.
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

    /// Ctrl + 0 frames the hoop, Ctrl + «+» and Ctrl + «−» zoom by a step.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (fit, zoom_in, zoom_out) = ctx.input(|i| {
            let shortcut = i.modifiers.command || i.modifiers.ctrl;
            (
                shortcut && i.key_pressed(egui::Key::Num0),
                shortcut && i.key_pressed(egui::Key::Plus),
                shortcut && i.key_pressed(egui::Key::Minus),
            )
        });

        if fit {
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
        self.canvas
            .camera
            .fit(hoop, self.viewport, canvas::FIT_MARGIN_PT);
    }

    /// Zooms by `factor` around the centre of the canvas.
    fn zoom_about_center(&mut self, factor: f32) {
        if self.viewport.width() < 1.0 || self.viewport.height() < 1.0 {
            return;
        }
        self.canvas
            .camera
            .zoom_about(factor, self.viewport.center(), self.viewport);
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
}
