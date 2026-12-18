// SPDX-License-Identifier: AGPL-3.0-or-later

//! Entry points: native window and web canvas.

// Hide the console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    use ricuci_app::{RicuciApp, StartOptions, i18n::tr};

    env_logger::init();

    // Slice F parses `--dev`, `--bench [file]` and the file to open
    // (docs/plans/P4-specs/files.md).
    let smoke = std::env::args().skip(1).any(|arg| arg == "--smoke");
    let options = StartOptions {
        smoke_frames: smoke.then_some(RicuciApp::SMOKE_FRAMES),
        ..StartOptions::default()
    };

    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(tr("app.title"))
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };

    eframe::run_native(
        tr("app.title"),
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(RicuciApp::new(
                &cc.egui_ctx,
                options,
                cc.wgpu_render_state.as_ref(),
            )))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast as _;
    use ricuci_app::{RicuciApp, StartOptions, i18n::tr};

    /// Id of the canvas in `web/index.html`.
    const CANVAS_ID: &str = "ricuci_canvas";

    eframe::WebLogger::init(log::LevelFilter::Info).ok();

    wasm_bindgen_futures::spawn_local(async {
        let Some(document) = eframe::web_sys::window().and_then(|w| w.document()) else {
            log::error!("no document");
            return;
        };
        let Some(canvas) = document
            .get_element_by_id(CANVAS_ID)
            .and_then(|el| el.dyn_into::<eframe::web_sys::HtmlCanvasElement>().ok())
        else {
            log::error!("canvas #{CANVAS_ID} not found");
            return;
        };

        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| {
                    Ok(Box::new(RicuciApp::new(
                        &cc.egui_ctx,
                        StartOptions::default(),
                        cc.wgpu_render_state.as_ref(),
                    )))
                }),
            )
            .await;

        // Hand over from the HTML loading text to the app.
        if let Some(loading) = document.get_element_by_id("ricuci_loading") {
            match &result {
                Ok(()) => loading.remove(),
                Err(_) => loading.set_text_content(Some(tr("web.start_failed"))),
            }
        }
        if let Err(err) = result {
            log::error!("failed to start: {err:?}");
        }
    });
}
