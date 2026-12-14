// SPDX-License-Identifier: AGPL-3.0-or-later

//! The application state and the root of the interface.

use eframe::egui;

use crate::fonts;
use crate::i18n::tr;

/// Options read once at start-up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartOptions {
    /// Close the window after this many frames. Used by `cargo xtask smoke`.
    /// `None` runs normally.
    pub smoke_frames: Option<u32>,
}

/// The whole application.
#[derive(Debug)]
pub struct RicuciApp {
    smoke_frames_left: Option<u32>,
}

impl RicuciApp {
    /// Frames shown by `ricuci-app --smoke` before the window closes.
    pub const SMOKE_FRAMES: u32 = 120;

    /// Creates the application and installs fonts and style on `ctx`.
    #[must_use]
    pub fn new(ctx: &egui::Context, options: StartOptions) -> Self {
        fonts::install_fonts(ctx);
        Self {
            smoke_frames_left: options.smoke_frames,
        }
    }

    /// Draws the whole interface into `ui`. Tests call this through
    /// `egui_kittest`.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(tr("app.title"));
        });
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

impl eframe::App for RicuciApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.smoke_tick(ui.ctx());
        self.show(ui);
    }
}
