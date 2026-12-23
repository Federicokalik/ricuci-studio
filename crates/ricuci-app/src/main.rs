// SPDX-License-Identifier: AGPL-3.0-or-later

//! Entry points: native window and web canvas.

// Hide the console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    use eframe::wgpu;
    use ricuci_app::{RicuciApp, StartOptions, i18n::tr};

    env_logger::init();

    let options = StartOptions::from_args(std::env::args_os().skip(1));
    let bench = options.bench.is_some();

    let mut native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(tr("app.title"))
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };
    if bench {
        // The measurement runs without vsync (ADR 0012, point 7).
        native_options.wgpu_options.surface.present_mode = wgpu::PresentMode::AutoNoVsync;
    }

    eframe::run_native(
        tr("app.title"),
        native_options,
        Box::new(move |cc| {
            let mut app = RicuciApp::new(&cc.egui_ctx, options, cc.wgpu_render_state.as_ref());
            // The user's machines, for the header (P8). Only the real app
            // reads them at start: tests never touch the data folder.
            app.machines.ensure_loaded();
            app.start_with_saved_settings(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast as _;
    use ricuci_app::app::parse_query;
    use ricuci_app::{RicuciApp, StartOptions, i18n::tr};

    /// Id of the canvas in `web/index.html`.
    const CANVAS_ID: &str = "ricuci_canvas";

    eframe::WebLogger::init(log::LevelFilter::Info).ok();

    let search = eframe::web_sys::window()
        .and_then(|window| window.location().search().ok())
        .unwrap_or_default();
    let query = parse_query(&search);
    let options = StartOptions::from_query(&search);

    let mut web_options = eframe::WebOptions::default();
    if query.gl
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) =
            &mut web_options.wgpu_options.wgpu_setup
    {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::GL;
    }

    wasm_bindgen_futures::spawn_local(async move {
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
                web_options,
                Box::new(move |cc| {
                    let mut app =
                        RicuciApp::new(&cc.egui_ctx, options, cc.wgpu_render_state.as_ref());
                    app.machines.ensure_loaded();
                    app.start_with_saved_settings(&cc.egui_ctx);
                    Ok(Box::new(app))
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
