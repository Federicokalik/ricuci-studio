// SPDX-License-Identifier: AGPL-3.0-or-later

//! The application state and the root of the interface.
//!
//! A top bar with the document name and the theme switch, the hoop in the
//! middle with zoom and pan and the open design, and a status bar with the size
//! of the hoop, the pointer position and the zoom.

use std::path::PathBuf;

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers,
    Order, Pos2, Rect, RichText, Role, Sense, Stroke, Vec2,
};
use eframe::egui_wgpu::RenderState;
use ricuci_doc::auto::AutoEffect;
use ricuci_doc::native::{self, NativeError, SaveMeta};
use ricuci_doc::{Command, CommandError, CommandKind, Object};
use ricuci_formats::{Format, ReadError, UnsupportedReason, WRITABLE, WarningCode, WriteError};

use crate::actions::{self, Action};
use crate::bench::{BenchOptions, BenchRun};
use crate::bench_design;
use crate::camera::ZOOM_STEP;
use crate::canvas::{self, CanvasState, Scene};
use crate::document::{self, OpenError};
use crate::editor::tools::AddNotice;
use crate::editor::{Editor, Mode, PanelStyle, Tool};
use crate::files::{self, FileError, FileEvent, FileFailure, Files};
use crate::fonts;
use crate::fonts_online::FontsOnline;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::icons::{self, data, extra};
use crate::jobs::{self, Runner};
use crate::pages::{self, Page};
use crate::palette::{self, PaletteState};
use crate::panels::check;
use crate::panels::layout::{self, RightTab};
use crate::render;
use crate::theme::{self, Palette};
use crate::threads;
use crate::trama::{self, TramaState};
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
    /// - `--density` measures with the density map on;
    /// - `--fabric <key>` measures with that fabric under the synthetic
    ///   design (`cotton`, `linen`, `denim`, `fleece`, `felt`, `terry`);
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
        let mut density = false;
        let mut fabric = None;
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            match arg.to_str() {
                Some("--smoke") => options.smoke_frames = Some(RicuciApp::SMOKE_FRAMES),
                Some("--dev") => options.dev = true,
                Some("--glass") => glass = true,
                Some("--density") => density = true,
                Some("--fabric") => {
                    // The key always follows the flag; an unknown one is
                    // ignored, never taken for the file to open.
                    if let Some(next) = args.get(i + 1)
                        && !is_flag(next)
                    {
                        fabric = next.to_str().and_then(ricuci_doc::Fabric::from_key);
                        i += 1;
                    }
                }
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
            bench.density = density;
            bench.fabric = fabric;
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
                density: query.density,
                fabric: query.fabric,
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
    /// Measure with the density map on (`?density`).
    pub density: bool,
    /// Use only the WebGL backend (`?gl`).
    pub gl: bool,
    /// Measure with a fabric (`?fabric=denim`).
    pub fabric: Option<ricuci_doc::Fabric>,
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
            "density" => query.density = true,
            "gl" => query.gl = true,
            other => {
                if let Some(key) = other.strip_prefix("fabric=") {
                    query.fabric = ricuci_doc::Fabric::from_key(key);
                }
            }
        }
    }
    query
}

/// An action a message at the bottom of the canvas offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MessageAction {
    /// Undo the step that showed the message.
    Undo,
}

/// A message shown at the bottom of the canvas.
#[derive(Debug, Clone)]
struct MessageState {
    text: String,
    warnings: Vec<String>,
    error: bool,
    shown_at: Option<f64>,
    action: Option<MessageAction>,
}

impl MessageState {
    fn new(text: String, error: bool, warnings: Vec<String>) -> Self {
        Self {
            text,
            warnings,
            error,
            shown_at: None,
            action: None,
        }
    }

    /// A message that offers «Annulla» and stays until it is used or closed.
    fn undo(text: String) -> Self {
        Self {
            text,
            warnings: Vec::new(),
            error: false,
            shown_at: None,
            action: Some(MessageAction::Undo),
        }
    }

    fn persistent(&self) -> bool {
        self.error || !self.warnings.is_empty() || self.action.is_some()
    }
}

/// What an unsaved-changes answer continues: after «Salva» or «Non salvare».
#[derive(Debug, Clone)]
enum PendingAction {
    /// Start a new document.
    New,
    /// Start a new document in a hoop (first start, Home).
    NewInHoop(ricuci_doc::HoopSize),
    /// Open the file dialog.
    Open,
    /// Open a file that was dropped on the window.
    Drop {
        name: String,
        bytes: Vec<u8>,
        path: Option<PathBuf>,
    },
    /// Close the window.
    Close,
}

/// Choice in the unsaved-changes modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnsavedChoice {
    Save,
    Discard,
    Cancel,
}

/// The whole application.
#[derive(Debug)]
pub struct RicuciApp {
    smoke_frames_left: Option<u32>,
    pub(crate) canvas: CanvasState,
    pub(crate) editor: Editor,
    trama: TramaState,
    panel_tab: RightTab,
    pub(crate) palette: PaletteState,
    pub(crate) clipboard: Vec<Object>,
    pub(crate) paste_count: u32,
    pub(crate) export_menu_open: bool,
    file_path: Option<PathBuf>,
    open_expected: bool,
    force_close: bool,
    unsaved: Option<PendingAction>,
    /// Frame in which the unsaved-changes dialog first showed: the click that
    /// opened it must not also close it as a click on the backdrop.
    unsaved_since: Option<u64>,
    save_then: Option<PendingAction>,
    #[cfg(not(target_arch = "wasm32"))]
    parent_installed: bool,
    pub(crate) theme_is_dark: bool,
    dev: bool,
    /// CPU time of the previous frame, from eframe (`None` in the tests).
    cpu_s: Option<f32>,
    document_name: String,
    cursor_mm: Option<Vec2>,
    /// The last rectangle of the canvas, for the shortcuts of the status bar.
    viewport: Rect,
    /// The part of the canvas the floating panels leave free; `None` when the
    /// panels are docked.
    free_area: Option<Rect>,
    /// Zoom steps are eased (see [`canvas::smooth_zoom`]).
    smooth_zoom: bool,
    /// The density map is shown on the hoop (state of the app, not the file).
    pub(crate) density_map: bool,
    /// Scroll the «Prima di ricamare» card of Simple into view at the next frame.
    check_reveal: bool,
    files: Files,
    message: Option<MessageState>,
    /// What the window shows: the editor or a page (P7).
    pub(crate) page: Page,
    /// The work off the interface thread (ADR 0029).
    pub jobs: Runner,
    /// Until when the status bar says that the browser worker is missing.
    worker_notice: Option<f64>,
    /// The fonts of the libraries and of the computer (ADR 0021).
    pub fonts_online: FontsOnline,
    /// The user's machines (ADR 0023, point 2), loaded on first use.
    pub machines: crate::machines::MachineStore,
    /// The production queue (ADR 0023, point 8), loaded on first use.
    pub queue: crate::queue::QueueStore,
    /// Sends to a USB key or a folder, off the interface thread.
    pub sender: crate::send::Sender,
    /// The division chosen on «Dividi su più telai» (ADR 0022): «Invia» and
    /// the work sheet use its parts; `None` sends the design whole.
    pub split: Option<ricuci_doc::split::SplitOptions>,
    /// The folder the last folder dialog gave, for the page that asked
    /// ([`Self::pick_folder`]); the page takes it.
    pub picked_folder: Option<PathBuf>,
    /// The files the last «Scegli i file» gave ([`Self::pick_files`]); the
    /// page that asked takes them.
    pub picked_files: Option<Vec<files::PickedFile>>,
    /// The user's settings (ADR 0025, point 4). In memory with the defaults
    /// until [`Self::start_with_saved_settings`] reads the saved ones: the
    /// interface tests never touch the data folder.
    pub settings: crate::settings::SettingsStore,
    /// An SVG import running on its thread (desktop).
    #[cfg(not(target_arch = "wasm32"))]
    svg_import: Option<PendingSvg>,
    /// The version history (ADR 0028). In memory until
    /// [`Self::start_with_saved_settings`].
    pub versions: crate::versions::VersionStore,
    /// When the last version was recorded: `ctx` time in seconds and the
    /// editor generation it saw.
    version_clock: (f64, u64),
    /// The Library of threads and designs (ADR 0026). In memory until
    /// [`Self::start_with_saved_settings`].
    pub library: crate::library::Library,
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
                    .map(|mut doc| {
                        doc.production.fabric = bench.fabric;
                        Editor::from_document(
                            doc,
                            tr_args("dev.synthetic_name", &[("count", &count)]),
                            None,
                        )
                    })
            })
            .unwrap_or_default();
        let mut editor = editor;
        editor.new_thread = threads::thread(0);
        if options.bench.as_ref().is_some_and(|b| b.glass) {
            editor.panels = PanelStyle::Floating;
        }
        canvas.bench = options.bench.clone().map(BenchRun::new);
        let mut app = Self {
            smoke_frames_left: options.smoke_frames,
            canvas,
            editor,
            trama: TramaState::default(),
            panel_tab: RightTab::default(),
            palette: PaletteState::default(),
            clipboard: Vec::new(),
            paste_count: 0,
            export_menu_open: false,
            file_path: None,
            open_expected: false,
            force_close: false,
            unsaved: None,
            unsaved_since: None,
            save_then: None,
            #[cfg(not(target_arch = "wasm32"))]
            parent_installed: false,
            theme_is_dark: false,
            dev: options.dev || cfg!(debug_assertions),
            cpu_s: None,
            document_name: tr("header.untitled").to_owned(),
            cursor_mm: None,
            viewport: Rect::from_min_size(Pos2::ZERO, Vec2::ZERO),
            free_area: None,
            smooth_zoom: true,
            density_map: options.bench.as_ref().is_some_and(|b| b.density),
            check_reveal: false,
            files: Files::new(),
            message: None,
            page: Page::Editor,
            jobs: Runner::new(),
            worker_notice: None,
            fonts_online: FontsOnline::new(),
            machines: crate::machines::MachineStore::default(),
            queue: crate::queue::QueueStore::default(),
            sender: crate::send::Sender::new(),
            split: None,
            picked_folder: None,
            picked_files: None,
            settings: crate::settings::SettingsStore::session(crate::settings::Settings::default()),
            #[cfg(not(target_arch = "wasm32"))]
            svg_import: None,
            versions: crate::versions::VersionStore::session(),
            version_clock: (0.0, 0),
            library: crate::library::Library::session(),
        };
        // The real app, which draws on wgpu; the interface tests start the
        // jobs themselves when they want them off the thread.
        if render.is_some() {
            app.jobs.start(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = options.open_path {
            let name = files::file_name_of_path(&path);
            match files::read_path(&path) {
                Ok(bytes) => {
                    let _ = app.open_from(&name, &bytes, Some(path));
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
        self.open_from(file_name, bytes, None)
    }

    fn open_from(
        &mut self,
        file_name: &str,
        bytes: &[u8],
        path: Option<PathBuf>,
    ) -> Result<(), OpenError> {
        let svg = ricuci_doc::svg::SvgOptions {
            palette: self.library.owned_colors(),
            ..ricuci_doc::svg::SvgOptions::default()
        };
        // An SVG import runs on its own thread with a large stack (ADR 0029,
        // review P9): the interface keeps drawing.
        #[cfg(not(target_arch = "wasm32"))]
        if document::looks_like_svg(file_name, bytes) {
            let (tx, rx) = std::sync::mpsc::channel();
            let name = file_name.to_owned();
            let data = bytes.to_vec();
            let options = svg.clone();
            let spawned = std::thread::Builder::new()
                .name("ricuci-svg".into())
                .stack_size(16 << 20)
                .spawn(move || {
                    let _ = tx.send(document::open_with(&name, &data, &options));
                });
            if spawned.is_ok() {
                self.svg_import = Some(PendingSvg {
                    name: file_name.to_owned(),
                    path,
                    rx,
                });
                let text = tr_args("message.importing_svg", &[("file", file_name)]);
                self.message = Some(MessageState::new(text, false, Vec::new()));
                return Ok(());
            }
        }
        let result = document::open_with(file_name, bytes, &svg);
        self.finish_open(file_name, result, path)
    }

    /// Takes the result of an SVG import running on its thread.
    fn poll_svg_import(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(pending) = self.svg_import.as_ref() else {
                return;
            };
            match pending.rx.try_recv() {
                Ok(result) => {
                    if let Some(pending) = self.svg_import.take() {
                        let _ = self.finish_open(&pending.name, result, pending.path);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if let Some(pending) = self.svg_import.take() {
                        self.show_open_failed(&pending.name, tr("error.other"));
                    }
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
    }

    /// Shows an opened file, or why it did not open.
    fn finish_open(
        &mut self,
        file_name: &str,
        result: Result<document::Opened, OpenError>,
        path: Option<PathBuf>,
    ) -> Result<(), OpenError> {
        match result {
            Ok(opened) => {
                let file = opened.file_name.clone();
                let native = opened.format.is_none() && !opened.imported;
                let imported = opened.imported;
                let svg_notes: Vec<String> =
                    opened.svg_warnings.iter().map(svg_warning_text).collect();
                let mut editor =
                    Editor::from_document(opened.document, opened.file_name, opened.format);
                editor.new_thread = threads::thread(0);
                // The downloaded and local fonts of its texts first: the
                // message counts their stitches too.
                self.fonts_online.load_cached(&mut editor);
                editor.set_check_in_job(self.jobs.is_started());
                editor.refresh();
                let stats = editor.mesh().stats;
                let stitches = format::counted(stats.stitches, format::Counted::Stitches);
                let colors = format::counted(stats.colors, format::Counted::Colors);
                if let Some(path) = &path {
                    self.remember_recent(path);
                }
                self.file_path = if native { path } else { None };
                self.set_design(editor);
                // The versions of an opened document start loading now.
                if let Some(id) = self.document_id().map(str::to_owned) {
                    self.versions.prefetch(&id);
                }
                let args = [
                    ("file", file.as_str()),
                    ("stitches", stitches.as_str()),
                    ("colors", colors.as_str()),
                ];
                let text = if imported {
                    tr_args("message.imported_svg", &args)
                } else {
                    tr_args("message.opened", &args)
                };
                self.message = Some(MessageState::new(text, false, svg_notes));
                Ok(())
            }
            Err(err) => {
                let reason = open_error_text(&err);
                self.show_open_failed(file_name, &reason);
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
    fn set_design(&mut self, mut editor: Editor) {
        // The choices of the interface stay with the user, not with the file.
        editor.mode = self.editor.mode;
        editor.panels = self.editor.panels;
        editor.shape_kind = self.editor.shape_kind;
        editor.polygon_sides = self.editor.polygon_sides;
        editor.smooth_curves = self.editor.smooth_curves;
        editor.new_thread = self.editor.new_thread.clone();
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

    /// A new empty document, keeping the mode and the panel style.
    fn new_document(&mut self) {
        self.new_document_in(None);
    }

    /// A new empty document, in `hoop` when given, with the editor defaults
    /// of the settings (automatic holes and merges).
    fn new_document_in(&mut self, hoop: Option<ricuci_doc::HoopSize>) {
        let mode = self.editor.mode;
        let panels = self.editor.panels;
        let defaults = self.settings.current().editor;
        let mut doc = ricuci_doc::Document::new();
        doc.settings.auto_holes = defaults.auto_holes;
        doc.settings.auto_merge = defaults.auto_merge;
        if let Some(hoop) = hoop {
            doc.hoop = hoop;
        }
        let mut editor = Editor::from_document(doc, String::new(), None);
        editor.mode = mode;
        editor.panels = panels;
        editor.new_thread = threads::thread(0);
        self.editor = editor;
        self.document_name = tr("header.untitled").to_owned();
        self.file_path = None;
        self.panel_tab = RightTab::Properties;
        self.check_reveal = false;
        self.canvas.fit_pending = true;
        self.canvas.frame_stats.clear();
        self.message = None;
    }

    pub(crate) fn request_new(&mut self, ctx: &egui::Context) {
        self.request_pending(PendingAction::New, ctx);
    }

    /// Starts a new design in `hoop` and shows the editor, after asking to
    /// save the open one when it changed (first start, Home).
    pub fn request_new_in_hoop(&mut self, ctx: &egui::Context, hoop: ricuci_doc::HoopSize) {
        self.page = Page::Editor;
        self.request_pending(PendingAction::NewInHoop(hoop), ctx);
    }

    /// Starts a new design in the largest hoop of the current machine, or in
    /// the default hoop without machines, and shows the editor («Disegna da
    /// zero»).
    pub fn request_new_design(&mut self, ctx: &egui::Context) {
        let hoop = self
            .machines
            .current()
            .and_then(|m| {
                m.hoops.iter().max_by(|a, b| {
                    (a.width_mm * a.height_mm).total_cmp(&(b.width_mm * b.height_mm))
                })
            })
            .map(|h| ricuci_doc::HoopSize {
                width_mm: h.width_mm,
                height_mm: h.height_mm,
                name: Some(h.name.clone()),
                declared: true,
            });
        self.page = Page::Editor;
        match hoop {
            Some(hoop) => self.request_pending(PendingAction::NewInHoop(hoop), ctx),
            None => self.request_pending(PendingAction::New, ctx),
        }
    }

    /// Opens the file at `path` (desktop) and shows the editor, after asking
    /// to save the open design when it changed. A file that does not read
    /// shows why.
    pub fn open_path(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        self.page = Page::Editor;
        let name = files::file_name_of_path(path);
        #[cfg(not(target_arch = "wasm32"))]
        match files::read_path(path) {
            Ok(bytes) => self.request_pending(
                PendingAction::Drop {
                    name,
                    bytes,
                    path: Some(path.to_path_buf()),
                },
                ctx,
            ),
            Err(error) => {
                let reason = file_error_text(error);
                self.show_open_failed(&name, reason);
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            self.show_open_failed(&name, tr("message.no_path_in_browser"));
        }
    }

    /// The id of the open document, made now when it has none; a new id has no
    /// versions yet, and the store knows it at once.
    fn ensure_id(&mut self) -> String {
        let had = self.document_id().is_some();
        let id = self.editor.ensure_document_id(new_document_id);
        if !had {
            self.versions.begin_new(&id);
        }
        id
    }

    /// The id of the open document, made on the first save or version.
    #[must_use]
    pub fn document_id(&self) -> Option<&str> {
        self.editor
            .document()
            .id
            .as_deref()
            .filter(|id| ricuci_doc::is_document_id(id))
    }

    /// Records the open document as a version (named or not, automatic or
    /// not). Returns its number.
    ///
    /// # Errors
    ///
    /// [`crate::versions::VersionStoreError`] when the store refuses it.
    pub fn record_version(
        &mut self,
        name: Option<&str>,
        auto: bool,
    ) -> Result<u64, crate::versions::VersionStoreError> {
        let id = self.ensure_id();
        self.editor.refresh();
        let bytes = native::save(
            self.editor.document(),
            &SaveMeta {
                saved_at: files::now_iso_utc(),
                app: env!("CARGO_PKG_VERSION").to_owned(),
            },
        )
        .map_err(|_| crate::versions::VersionStoreError::TooLarge)?;
        let summary = ricuci_doc::versions::summary(
            self.editor.document(),
            Some(&self.editor.output().design),
        );
        let seq =
            self.versions
                .record(&id, &bytes, name, auto, summary, files::now_unix_seconds())?;
        self.version_clock.1 = self.editor.generation();
        Ok(seq)
    }

    /// Restores version `seq` of the open document as one Annulla step,
    /// after recording the current state as a version (ADR 0028, point 5).
    ///
    /// # Errors
    ///
    /// [`crate::versions::VersionStoreError`] when the version does not read
    /// or the store refuses the version of the current state.
    pub fn restore_version(&mut self, seq: u64) -> Result<(), crate::versions::VersionStoreError> {
        use crate::versions::VersionStoreError;
        let id = self
            .document_id()
            .map(str::to_owned)
            .ok_or(VersionStoreError::NotFound)?;
        let bytes = self.versions.load(&id, seq)?;
        let mut restored = native::load(&bytes).map_err(|_| VersionStoreError::Corrupt)?;
        restored.id = Some(id);
        if self.editor.is_dirty() || self.editor.generation() != self.version_clock.1 {
            self.record_version(None, true)?;
        }
        if self.execute_command(
            Command::Restore {
                document: Box::new(restored),
            },
            CommandKind::Restore,
        ) {
            Ok(())
        } else {
            Err(VersionStoreError::Corrupt)
        }
    }

    /// An automatic version every [`crate::versions::AUTOSAVE_SECS`] while
    /// the design changes, when the setting is on.
    fn autosave(&mut self, ctx: &egui::Context) {
        self.versions.poll();
        let now = ctx.input(|i| i.time);
        let generation = self.editor.generation();
        let changed = self.editor.is_dirty() && generation != self.version_clock.1;
        if !changed {
            // The clock starts again from the first change.
            self.version_clock.0 = now;
            return;
        }
        if !self.settings.current().autosave || self.editor.document().objects.is_empty() {
            return;
        }
        if now - self.version_clock.0 >= crate::versions::AUTOSAVE_SECS {
            self.version_clock.0 = now;
            let _ = self.record_version(None, true);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
    }

    /// The page the window shows.
    #[must_use]
    pub fn page(&self) -> Page {
        self.page
    }

    /// Shows `page` (tests, the first start, the Home).
    pub fn open_page(&mut self, page: Page) {
        self.page = page;
    }

    /// The files opened or saved last, newest first (desktop paths).
    #[must_use]
    pub fn recent_files(&self) -> &[String] {
        &self.settings.current().recent_files
    }

    /// Puts `path` first among the recent files.
    fn remember_recent(&mut self, path: &std::path::Path) {
        let Some(text) = path.to_str().map(str::to_owned) else {
            return;
        };
        let _ = self.settings.update(|s| {
            s.recent_files.retain(|p| p != &text);
            s.recent_files.insert(0, text);
            s.recent_files.truncate(crate::settings::MAX_RECENT);
        });
    }

    pub(crate) fn request_open(&mut self, ctx: &egui::Context) {
        self.request_pending(PendingAction::Open, ctx);
    }

    fn request_pending(&mut self, pending: PendingAction, ctx: &egui::Context) {
        if self.editor.is_dirty() {
            self.unsaved = Some(pending);
        } else {
            self.resolve_pending(pending, ctx);
        }
    }

    fn resolve_pending(&mut self, pending: PendingAction, ctx: &egui::Context) {
        match pending {
            PendingAction::New => self.new_document(),
            PendingAction::NewInHoop(hoop) => self.new_document_in(Some(hoop)),
            PendingAction::Open => {
                self.open_expected = true;
                self.files.open(ctx);
            }
            PendingAction::Drop { name, bytes, path } => {
                let _ = self.open_from(&name, &bytes, path);
            }
            PendingAction::Close => {
                self.force_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Changes the interface mode; in Simple an Expert tool goes back to
    /// Seleziona and the Sequenza tab goes back to Proprietà.
    pub(crate) fn set_mode(&mut self, mode: Mode) {
        self.editor.mode = mode;
        if mode == Mode::Simple {
            if !self.editor.tool.available_in(mode) {
                self.editor.tool = Tool::Select;
            }
            self.panel_tab = RightTab::Properties;
        }
    }

    /// Saves the document as `.ric`: to its path when it has one and `save_as`
    /// is false, otherwise with the save dialog or a browser download.
    pub(crate) fn save_native(&mut self, ctx: &egui::Context, save_as: bool) {
        self.ensure_id();
        let bytes = native::save(
            self.editor.document(),
            &SaveMeta {
                saved_at: files::now_iso_utc(),
                app: env!("CARGO_PKG_VERSION").to_owned(),
            },
        );
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(_) => {
                self.show_save_native_failed(tr("error.native_invalid"));
                return;
            }
        };
        let existing = if save_as {
            None
        } else {
            self.file_path
                .clone()
                .filter(|path| files::has_native_extension(path))
        };
        match existing {
            Some(path) => {
                let name = if self.editor.file_name().is_empty() {
                    files::file_name_of_path(&path)
                } else {
                    self.editor.file_name().to_owned()
                };
                self.files.save_native_to(ctx, path, name, bytes);
            }
            None => {
                let name = files::proposed_native_name(&self.document_name);
                self.files.save_native(ctx, name, bytes);
            }
        }
    }

    pub(crate) fn execute_command(&mut self, command: Command, kind: CommandKind) -> bool {
        match self.editor.execute_as(command, kind) {
            Ok(()) => {
                self.clear_undo_notice();
                true
            }
            Err(err) => {
                self.show_command_error(&err);
                false
            }
        }
    }

    /// Tells the user that a change of the design failed, and why when the
    /// reason is theirs to fix (too many texts, ADR 0019).
    pub(crate) fn show_command_error(&mut self, err: &CommandError) {
        log::error!("command failed: {err}");
        let text = match err {
            CommandError::InvalidParameter("too many texts") => tr_args(
                "message.too_many_texts",
                &[
                    ("texts", &ricuci_doc::MAX_TEXTS.to_string()),
                    ("characters", &ricuci_doc::MAX_TEXT_CHARACTERS.to_string()),
                ],
            ),
            _ => tr("message.command_failed").to_owned(),
        };
        self.message = Some(MessageState::new(text, true, Vec::new()));
    }

    /// Saves the cut shape of an appliqué (the page «Appliqué guidato»).
    pub(crate) fn save_cut_svg(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        self.files.save_svg(ctx, file_name, bytes);
    }

    /// Saves a PDF sheet with the dialog (desktop) or as a download
    /// (browser): «Esporta PDF» of the P8 pages.
    pub fn save_pdf(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        self.files.save_pdf(ctx, file_name, bytes);
    }

    /// Opens the dialog for many files; the choice lands in
    /// [`Self::picked_files`] (P9, batch conversion).
    pub fn pick_files(&mut self, ctx: &egui::Context) {
        self.files.pick_files(ctx);
    }

    /// Saves a ZIP with the dialog (desktop) or as a download (browser).
    pub fn save_zip(&self, ctx: &egui::Context, file_name: String, bytes: Vec<u8>) {
        self.files.save_zip(ctx, file_name, bytes);
    }

    /// Opens the folder dialog (desktop); the choice lands in
    /// [`Self::picked_folder`].
    pub fn pick_folder(&mut self, ctx: &egui::Context) {
        self.files.pick_folder(ctx);
    }

    /// Shows `text` at the bottom of the window, as an error when `error`
    /// (pages of the P8: sent files, PDF to print).
    pub fn show_notice(&mut self, text: String, error: bool) {
        self.message = Some(MessageState::new(text, error, Vec::new()));
    }

    fn show_save_native_failed(&mut self, reason: &str) {
        let text = tr_args("message.save_native_failed", &[("reason", reason)]);
        self.message = Some(MessageState::new(text, true, Vec::new()));
    }

    fn show_unsaved_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        if self.unsaved.is_none() {
            self.unsaved_since = None;
            return;
        }
        let frame = ctx.cumulative_frame_nr();
        let first_frame = *self.unsaved_since.get_or_insert(frame) == frame;
        let mut choice: Option<UnsavedChoice> = None;
        let modal = egui::Modal::new(egui::Id::unique("unsaved_changes_modal"))
            .backdrop_color(Color32::from_black_alpha(90))
            .frame(
                Frame::NONE
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0, p.line2))
                    .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(tr("message.unsaved_title"))
                        .font(fonts::sans_medium(17.0))
                        .color(p.ink),
                );
                ui.add_space(8.0);
                ui.label(RichText::new(tr("message.unsaved_body")).color(p.ink2));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add(theme::button(tr("message.unsaved_save")))
                        .accessible_name(tr("message.unsaved_save_name"))
                        .clicked()
                    {
                        choice = Some(UnsavedChoice::Save);
                    }
                    if ui
                        .add(theme::button(tr("message.unsaved_discard")))
                        .accessible_name(tr("message.unsaved_discard"))
                        .clicked()
                    {
                        choice = Some(UnsavedChoice::Discard);
                    }
                    if ui
                        .add(theme::button(tr("message.unsaved_cancel")))
                        .accessible_name(tr("message.unsaved_cancel_name"))
                        .clicked()
                    {
                        choice = Some(UnsavedChoice::Cancel);
                    }
                });
            });
        let choice = choice
            .or_else(|| (!first_frame && modal.should_close()).then_some(UnsavedChoice::Cancel));
        match choice {
            Some(UnsavedChoice::Save) => {
                if let Some(pending) = self.unsaved.take() {
                    self.save_then = Some(pending);
                    self.save_native(ctx, false);
                }
            }
            Some(UnsavedChoice::Discard) => {
                if let Some(pending) = self.unsaved.take() {
                    self.resolve_pending(pending, ctx);
                }
            }
            Some(UnsavedChoice::Cancel) => {
                self.unsaved = None;
            }
            // No choice yet: the dialog stays open.
            None => {}
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        let requested = ctx.input(|i| i.viewport().close_requested());
        if !requested {
            return;
        }
        if self.force_close {
            return;
        }
        if self.editor.is_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.unsaved.is_none() {
                self.unsaved = Some(PendingAction::Close);
            }
        }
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

    /// The density map is on.
    #[must_use]
    pub fn density_map_active(&self) -> bool {
        self.density_map
    }

    /// Opens the sewing check: the Controllo tab in Expert, the «Prima di
    /// ricamare» card in Simple.
    pub(crate) fn open_check(&mut self) {
        if self.editor.mode == Mode::Expert {
            self.panel_tab = RightTab::Check;
        } else {
            self.panel_tab = RightTab::Properties;
            self.check_reveal = true;
        }
    }

    /// Turns the density map on or off.
    pub(crate) fn toggle_density_map(&mut self) {
        self.density_map = !self.density_map;
    }

    /// The name of the document, as typed in the top bar.
    #[must_use]
    pub fn document_name(&self) -> &str {
        &self.document_name
    }

    /// Reads the saved settings, applies them and chooses the first page: the
    /// first start when it was never done, otherwise the Home (ADR 0025,
    /// points 3 and 6). A file or a measurement given at start keeps the
    /// editor. Only the real app calls it.
    pub fn start_with_saved_settings(&mut self, ctx: &egui::Context) {
        let mut store = crate::settings::SettingsStore::default();
        store.ensure_loaded();
        self.settings = store;
        self.versions = crate::versions::VersionStore::platform();
        // The browser answers asynchronously: each answer asks for a frame.
        self.versions.set_context(ctx);
        self.library = crate::library::Library::platform(&self.settings.current().library_folders);
        self.apply_settings(ctx);
        let opened = self.file_path.is_some()
            || self.canvas.bench.is_some()
            || !self.editor.document().objects.is_empty();
        if self.page == Page::Editor && !opened {
            self.page = if self.settings.current().first_start_done {
                Page::Home
            } else {
                Page::FirstStart
            };
        }
    }

    /// Applies the settings to the interface: level, panels, theme, accent.
    pub fn apply_settings(&mut self, ctx: &egui::Context) {
        let settings = self.settings.current().clone();
        self.set_mode(settings.mode);
        self.editor.panels = settings.panels;
        ctx.set_theme(match settings.theme {
            crate::settings::ThemeChoice::System => egui::ThemePreference::System,
            crate::settings::ThemeChoice::Light => egui::ThemePreference::Light,
            crate::settings::ThemeChoice::Dark => egui::ThemePreference::Dark,
        });
        theme::set_accent(ctx, settings.accent);
    }

    /// Saves level, panels and theme when a toggle changed them. A refused
    /// write keeps the change on screen and tries again at the next change.
    fn sync_settings(&mut self, ctx: &egui::Context) {
        let theme = match ctx.options(|o| o.theme_preference) {
            egui::ThemePreference::System => crate::settings::ThemeChoice::System,
            egui::ThemePreference::Light => crate::settings::ThemeChoice::Light,
            egui::ThemePreference::Dark => crate::settings::ThemeChoice::Dark,
        };
        let current = self.settings.current();
        if current.mode == self.editor.mode
            && current.panels == self.editor.panels
            && current.theme == theme
        {
            return;
        }
        let (mode, panels) = (self.editor.mode, self.editor.panels);
        let _ = self.settings.update(|s| {
            s.mode = mode;
            s.panels = panels;
            s.theme = theme;
        });
    }

    /// Draws the whole interface into `ui`. Tests call this through
    /// `egui_kittest`.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.sync_settings(&ctx);
        self.poll_svg_import(&ctx);
        self.autosave(&ctx);
        self.library.poll(&ctx);
        let palette = theme::palette_of(ui);
        self.theme_is_dark = ctx.theme() == egui::Theme::Dark;
        self.smooth_zoom = canvas::smooth_zoom(ui);
        self.poll_files(&ctx);
        self.poll_dropped(&ctx);
        if let Some(font) = self.editor.take_redownload() {
            self.fonts_online.redownload(&font);
        }
        self.fonts_online.poll(&ctx, &mut self.editor);
        self.worker_notice = jobs::frame(&ctx, &mut self.jobs, self.worker_notice);
        jobs::check(&mut self.jobs, &mut self.editor);
        if self.page != Page::Editor {
            self.editor.note_issues_read();
        }

        match self.page {
            Page::Editor => {
                if self.editor.panels == PanelStyle::Docked {
                    self.show_docked(ui, &palette);
                } else {
                    self.show_floating(ui, &palette, &ctx);
                }
                if !self.palette.open && self.unsaved.is_none() && !self.fonts_online.is_open() {
                    self.handle_shortcuts(&ctx);
                }
            }
            Page::Lettering => pages::lettering::show(ui, self, &palette),
            Page::Applique => pages::applique::show(ui, self, &palette),
            Page::MultiHoop => pages::multi_hoop::show(ui, self, &palette),
            Page::Production => pages::production::show(ui, self, &palette),
            Page::Send => pages::send::show(ui, self, &palette),
            Page::Queue => pages::queue::show(ui, self, &palette),
            Page::Print => pages::print::show(ui, self, &palette),
            Page::Home => pages::home::show(ui, self, &palette),
            Page::FirstStart => pages::first_start::show(ui, self, &palette),
            Page::Library => pages::library::show(ui, self, &palette),
            Page::Convert => pages::convert::show(ui, self, &palette),
            Page::History => pages::history::show(ui, self, &palette),
            Page::Settings => pages::settings::show(ui, self, &palette),
        }
        if let Some(page) = self.editor.take_page_request() {
            self.page = page;
        }
        let entries = palette::entries(self);
        if let Some(action) = palette::show(&ctx, &mut self.palette, &entries) {
            action.run(self, &ctx);
        }
        if let Some(chosen) = self.fonts_online.show(&ctx, &palette) {
            self.editor.add_font(chosen.font);
        }
        self.show_unsaved_modal(&ctx, &palette);

        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            self.paint_drop_hint(&ctx, &palette);
        }
        self.show_message(&ctx, &palette);
        if self.editor.check_waits() {
            // The check of this frame's design leaves at the next one.
            ctx.request_repaint();
        }
    }

    fn draw_canvas(&mut self, ui: &mut egui::Ui) {
        self.editor.refresh();
        let defaults = self.settings.current().editor;
        let show_issues = defaults.show_issues
            && (self.editor.mode == Mode::Simple || self.panel_tab == RightTab::Check);
        let scene = Scene {
            dev: self.dev,
            cpu_s: self.cpu_s,
            glass: self.editor.panels == PanelStyle::Floating,
            playhead: self.trama.playhead(),
            free: self.free_area,
            density: self.density_map,
            show_issues,
            show_grid: defaults.show_grid,
            fabric: self.editor.document().production.fabric,
        };
        let output = canvas::show(ui, &mut self.canvas, &mut self.editor, &scene);
        if self.editor.take_open_text().is_some() {
            self.page = crate::pages::Page::Lettering;
        }
        self.viewport = output.viewport;
        self.cursor_mm = output.cursor_mm;
        if output.toggle_density {
            self.toggle_density_map();
        }
        if let Some(notice) = self.canvas.tools.take_notice() {
            self.show_add_notice(notice);
        }
    }

    /// Dismisses the notice with its «Annulla», if it is shown.
    pub(crate) fn clear_undo_notice(&mut self) {
        if self
            .message
            .as_ref()
            .is_some_and(|message| message.action.is_some())
        {
            self.message = None;
        }
    }

    /// Shows the notice of an automatic hole or merge; its «Annulla» undoes
    /// the addition.
    fn show_add_notice(&mut self, notice: AddNotice) {
        let text = match notice.effect {
            AutoEffect::Holes { under } => {
                let names = under
                    .iter()
                    .filter_map(|id| self.editor.document().object(*id))
                    .map(|object| format!("\u{ab}{}\u{bb}", object.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let overlap = format::number(self.editor.document().settings.overlap_mm, 1);
                tr_args(
                    "message.auto_holes",
                    &[("names", &names), ("overlap", &overlap)],
                )
            }
            AutoEffect::Merged { into } => {
                let name = self
                    .editor
                    .document()
                    .object(into)
                    .map_or_else(String::new, |object| object.name.clone());
                tr_args("message.auto_merge", &[("name", &name)])
            }
            AutoEffect::None => {
                self.clear_undo_notice();
                return;
            }
        };
        self.message = Some(MessageState::undo(text));
    }

    fn show_docked(&mut self, ui: &mut egui::Ui, p: &Palette) {
        self.free_area = None;
        egui::Panel::top("top_bar")
            .exact_size(layout::HEADER_HEIGHT)
            .resizable(false)
            .frame(shell_frame(p, Margin::symmetric(12, 8)))
            .show(ui, |ui| self.header_contents(ui, p));

        egui::Panel::bottom("status_bar")
            .exact_size(layout::STATUS_HEIGHT)
            .resizable(false)
            .frame(shell_frame(p, Margin::symmetric(14, 0)))
            .show(ui, |ui| self.status_bar_contents(ui, p));

        let tools_w = layout::tools_width(self.editor.mode);
        egui::Panel::left("tool_bar")
            .exact_size(tools_w)
            .resizable(false)
            .frame(shell_frame(p, Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                ui.set_width(tools_w);
                if let Some(page) = layout::tool_bar(ui, p, &mut self.editor) {
                    self.page = page;
                }
            });

        egui::Panel::right("right_panel")
            .exact_size(layout::RIGHT_WIDTH)
            .resizable(false)
            .frame(shell_frame(p, Margin::symmetric(8, 0)))
            .show(ui, |ui| {
                layout::right_panel(
                    ui,
                    p,
                    &mut self.panel_tab,
                    &mut self.editor,
                    &mut self.density_map,
                    &mut self.check_reveal,
                );
            });

        egui::Panel::bottom("trama_bar")
            .exact_size(layout::TRAMA_HEIGHT)
            .resizable(false)
            .frame(shell_frame(p, Margin::symmetric(16, 10)))
            .show(ui, |ui| {
                trama::show(ui, &mut self.trama, &mut self.editor);
            });

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(p.stage))
            .show(ui, |ui| self.draw_canvas(ui));
    }

    fn show_floating(&mut self, ui: &mut egui::Ui, p: &Palette, ctx: &egui::Context) {
        let window = ctx.content_rect();
        let tools_height =
            layout::tool_bar_height(self.editor.mode, self.editor.tool, self.editor.shape_kind);
        let rects = layout::floating_rects(window, self.editor.mode, tools_height);
        self.free_area = Some(Rect::from_min_max(
            egui::pos2(
                rects.status.left(),
                rects.status.bottom() + layout::FLOAT_MARGIN,
            ),
            egui::pos2(
                rects.status.right(),
                rects.trama.top() - layout::FLOAT_MARGIN,
            ),
        ));

        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(p.stage))
            .show(ui, |ui| self.draw_canvas(ui));

        // The header card.
        let rect = rects.header;
        egui::Area::new(egui::Id::unique("floating_header"))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                let painter = ui.painter().clone();
                layout::paint_card(&painter, rect, layout::FLOAT_HEADER_RADIUS, p);
                let _ = ui.interact(
                    rect,
                    egui::Id::unique("floating_header_blocker"),
                    Sense::click(),
                );
                Frame::NONE
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width((rect.width() - 20.0).max(0.0));
                        self.header_contents(ui, p);
                    });
            });

        // The tool bar card.
        let rect = rects.tools;
        egui::Area::new(egui::Id::unique("floating_tools"))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                let painter = ui.painter().clone();
                layout::paint_card(&painter, rect, layout::FLOAT_HEADER_RADIUS, p);
                let _ = ui.interact(
                    rect,
                    egui::Id::unique("floating_tools_blocker"),
                    Sense::click(),
                );
                ui.add_space(layout::TOOLS_PADDING);
                ui.set_width(rect.width());
                if let Some(page) = layout::tool_bar(ui, p, &mut self.editor) {
                    self.page = page;
                }
            });

        // The right panel card.
        let rect = rects.right;
        egui::Area::new(egui::Id::unique("floating_right"))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                let painter = ui.painter().clone();
                layout::paint_card(&painter, rect, layout::FLOAT_PANEL_RADIUS, p);
                let _ = ui.interact(
                    rect,
                    egui::Id::unique("floating_right_blocker"),
                    Sense::click(),
                );
                Frame::NONE
                    .inner_margin(Margin::symmetric(8, 0))
                    .show(ui, |ui| {
                        ui.set_width((rect.width() - 16.0).max(0.0));
                        ui.set_min_height(rect.height());
                        layout::right_panel(
                            ui,
                            p,
                            &mut self.panel_tab,
                            &mut self.editor,
                            &mut self.density_map,
                            &mut self.check_reveal,
                        );
                    });
            });

        // The Trama card.
        let rect = rects.trama;
        egui::Area::new(egui::Id::unique("floating_trama"))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                let painter = ui.painter().clone();
                layout::paint_card(&painter, rect, layout::FLOAT_PANEL_RADIUS, p);
                let _ = ui.interact(
                    rect,
                    egui::Id::unique("floating_trama_blocker"),
                    Sense::click(),
                );
                Frame::NONE
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_width((rect.width() - 32.0).max(0.0));
                        trama::show(ui, &mut self.trama, &mut self.editor);
                    });
            });

        // The status pill.
        let rect = rects.status;
        egui::Area::new(egui::Id::unique("floating_status"))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                let painter = ui.painter().clone();
                let radius = (rect.height() * 0.5).round().clamp(0.0, 255.0) as u8;
                layout::paint_card(&painter, rect, radius, p);
                let _ = ui.interact(
                    rect,
                    egui::Id::unique("floating_status_blocker"),
                    Sense::click(),
                );
                Frame::NONE
                    .inner_margin(Margin::symmetric(14, 1))
                    .show(ui, |ui| {
                        ui.set_width((rect.width() - 28.0).max(0.0));
                        self.status_bar_contents(ui, p);
                    });
            });
    }

    /// Reads the events of the file service and updates the interface.
    fn poll_files(&mut self, ctx: &egui::Context) {
        let events = self.files.poll();
        for event in events {
            match event {
                FileEvent::Opened { name, bytes, path } => {
                    if self.open_expected {
                        self.open_expected = false;
                        let _ = self.open_from(&name, &bytes, path);
                    } else if self.editor.is_dirty() {
                        self.unsaved = Some(PendingAction::Drop { name, bytes, path });
                    } else {
                        let _ = self.open_from(&name, &bytes, path);
                    }
                }
                FileEvent::Saved { name, warnings } => {
                    let warnings: Vec<String> = warnings
                        .into_iter()
                        .map(|code| warning_text(code).to_owned())
                        .collect();
                    let text = tr_args("message.saved", &[("file", &name)]);
                    self.message = Some(MessageState::new(text, false, warnings));
                }
                FileEvent::SavedNative { name, path } => {
                    self.editor.set_file_name(name.clone());
                    self.editor.mark_saved();
                    // Every save is a version (ADR 0028, point 3).
                    let _ = self.record_version(None, false);
                    if let Some(path) = &path {
                        self.remember_recent(path);
                    }
                    self.file_path = path;
                    if let Some((stem, _)) = name.rsplit_once('.')
                        && !stem.is_empty()
                    {
                        stem.clone_into(&mut self.document_name);
                    }
                    let text = tr_args("message.saved", &[("file", &name)]);
                    self.message = Some(MessageState::new(text, false, Vec::new()));
                    if let Some(pending) = self.save_then.take() {
                        self.resolve_pending(pending, ctx);
                    }
                }
                FileEvent::FolderPicked(path) => self.picked_folder = Some(path),
                FileEvent::FilesPicked(files) => self.picked_files = Some(files),
                FileEvent::Cancelled => {
                    self.open_expected = false;
                    self.save_then = None;
                }
                FileEvent::Failed(failure) => match failure {
                    FileFailure::Open { name, error } => {
                        self.open_expected = false;
                        let reason = file_error_text(error);
                        self.show_open_failed(&name, reason);
                    }
                    FileFailure::Save { format, error } => {
                        let reason = file_error_text(error);
                        self.show_save_failed(format, reason);
                    }
                    FileFailure::SaveNative { error } => {
                        self.save_then = None;
                        let reason = file_error_text(error);
                        self.show_save_native_failed(reason);
                    }
                    FileFailure::SaveCut { error }
                    | FileFailure::SavePdf { error }
                    | FileFailure::SaveZip { error } => {
                        self.show_save_native_failed(file_error_text(error));
                    }
                },
            }
        }
    }

    /// Hands the first dropped file to the file service.
    fn poll_dropped(&mut self, ctx: &egui::Context) {
        // The pages that take dropped files read them themselves (Converti):
        // only the editor and the Home open the first one (review P9).
        if !matches!(self.page, Page::Editor | Page::Home) {
            return;
        }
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
        let mut undo = false;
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
                            if message.persistent() {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if message.action == Some(MessageAction::Undo) {
                                        let label = tr("header.undo");
                                        if ui
                                            .add(theme::small_button(label))
                                            .accessible_name(label)
                                            .clicked()
                                        {
                                            undo = true;
                                        }
                                    }
                                    if ui.add(theme::small_button(tr("message.close"))).clicked() {
                                        close = true;
                                    }
                                });
                            }
                        });
                    });
            });
        if undo {
            let _ = self.editor.undo();
            self.message = None;
        } else if close {
            self.message = None;
        }
    }

    /// The title, the document name, the file buttons, Annulla and Ripeti,
    /// the mode and panel switches, Comandi and the theme.
    fn header_contents(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let ctx = ui.ctx().clone();
        let mut chosen_action: Option<Action> = None;
        let mut chosen_format: Option<Format> = None;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
            ui.label(
                RichText::new(tr("app.title"))
                    .font(fonts::serif(18.0))
                    .color(p.ink),
            );
            let field = egui::TextEdit::singleline(&mut self.document_name)
                .font(FontId::new(12.0, FontFamily::Monospace))
                .desired_width(130.0)
                .min_size(Vec2::new(130.0, 28.0))
                .margin(Margin::symmetric(7, 5));
            ui.add(field).accessible_name(tr("header.document_name"));

            if ui
                .add(theme::small_button(tr("file.new")))
                .accessible_name(tr("file.new"))
                .clicked()
            {
                chosen_action = Some(Action::New);
            }
            let open = ui
                .add(theme::small_button(tr("file.open")))
                .accessible_name(tr("file.open"));
            if open.on_hover_text(tr("file.open_name")).clicked() {
                chosen_action = Some(Action::Open);
            }
            if ui
                .add(theme::small_button(tr("file.save")))
                .accessible_name(tr("file.save"))
                .clicked()
            {
                chosen_action = Some(Action::Save);
            }

            let has_objects = !self.editor.document().objects.is_empty();
            let export = ui
                .add_enabled(has_objects, theme::small_button(tr("file.export")))
                .accessible_name(tr("file.export"));
            let export = export.on_hover_text(tr("file.export_name"));
            let request = if self.export_menu_open {
                self.export_menu_open = false;
                Some(egui::SetOpenCommand::Bool(true))
            } else if export.clicked() {
                Some(egui::SetOpenCommand::Toggle)
            } else {
                None
            };
            let _ = egui::Popup::menu(&export).open_memory(request).show(|ui| {
                for format in WRITABLE {
                    if ui
                        .add(theme::small_button(files::format_label(format)))
                        .clicked()
                    {
                        chosen_format = Some(format);
                        ui.close();
                    }
                }
            });

            self.history_buttons(ui, p, &mut chosen_action);

            let is_light = ctx.theme() == egui::Theme::Light;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                // «Invia» and the chip of the current machine (P8, mockup
                // `Main.dc.html`): both open «Invia alla macchina».
                let send = ui
                    .add_enabled(
                        has_objects,
                        egui::Button::new(RichText::new(tr("header.send")).color(Color32::WHITE))
                            .fill(p.acc)
                            .min_size(Vec2::new(0.0, 28.0)),
                    )
                    .accessible_name(tr("header.send"));
                let send = if has_objects {
                    send.on_hover_text(tr("header.send_hint"))
                } else {
                    send.on_disabled_hover_text(tr("command.reason_empty_design"))
                };
                if send.clicked() {
                    chosen_action = Some(Action::OpenSend);
                }
                if let Some(machine) = self.machines.current() {
                    // The largest hoop the machine owns (P9: a model brings
                    // all its hoops, smallest first).
                    let hoop = machine
                        .hoops
                        .iter()
                        .max_by(|a, b| {
                            (a.width_mm * a.height_mm).total_cmp(&(b.width_mm * b.height_mm))
                        })
                        .map(|h| {
                            format!(
                                "  {}\u{d7}{}",
                                format::length(h.width_mm),
                                format::length(h.height_mm)
                            )
                        })
                        .unwrap_or_default();
                    let brand = ricuci_formats::machines::preset(&machine.preset)
                        .map_or("", |preset| preset.brand);
                    // A model name already starts with its brand.
                    let label = if brand.is_empty() || machine.name.starts_with(brand) {
                        format!("{}{hoop}", machine.name)
                    } else {
                        format!("{brand} \u{b7} {}{hoop}", machine.name)
                    };
                    if ui
                        .add_enabled(has_objects, theme::small_button(&label))
                        .accessible_name(tr("header.machine"))
                        .on_hover_text(tr("header.machine"))
                        .clicked()
                    {
                        chosen_action = Some(Action::OpenSend);
                    }
                }
                ui.add_space(6.0);
                if icons::icon_button(
                    ui,
                    p,
                    &data::THEME_DARK,
                    tr("header.theme_dark"),
                    tr("header.theme_dark"),
                    Vec2::splat(28.0),
                    !is_light,
                    None,
                )
                .clicked()
                {
                    ctx.set_theme(egui::ThemePreference::Dark);
                }
                if icons::icon_button(
                    ui,
                    p,
                    &data::THEME_LIGHT,
                    tr("header.theme_light"),
                    tr("header.theme_light"),
                    Vec2::splat(28.0),
                    is_light,
                    None,
                )
                .clicked()
                {
                    ctx.set_theme(egui::ThemePreference::Light);
                }
                let floating = self.editor.panels == PanelStyle::Floating;
                if icons::icon_button(
                    ui,
                    p,
                    &data::PANELS_FLOATING,
                    tr("header.panels_floating"),
                    tr("header.panels_floating"),
                    Vec2::splat(28.0),
                    floating,
                    None,
                )
                .clicked()
                {
                    self.editor.panels = PanelStyle::Floating;
                }
                if icons::icon_button(
                    ui,
                    p,
                    &data::PANELS_DOCKED,
                    tr("header.panels_docked"),
                    tr("header.panels_docked"),
                    Vec2::splat(28.0),
                    !floating,
                    None,
                )
                .clicked()
                {
                    self.editor.panels = PanelStyle::Docked;
                }
                let commands = ui
                    .add(theme::small_button(tr("header.commands")))
                    .accessible_name(tr("header.commands"));
                if commands.on_hover_text(tr("header.commands_hint")).clicked() {
                    self.palette.open();
                }
                let expert = self.editor.mode == Mode::Expert;
                if ui
                    .add(theme::small_button(tr("header.mode_expert")).selected(expert))
                    .accessible_name(tr("header.mode_expert"))
                    .clicked()
                {
                    self.set_mode(Mode::Expert);
                }
                if ui
                    .add(theme::small_button(tr("header.mode_simple")).selected(!expert))
                    .accessible_name(tr("header.mode_simple"))
                    .clicked()
                {
                    self.set_mode(Mode::Simple);
                }
            });
        });
        if let Some(format) = chosen_format {
            self.start_save(&ctx, format);
        }
        if let Some(action) = chosen_action {
            action.run(self, &ctx);
        }
    }

    fn history_buttons(&mut self, ui: &mut egui::Ui, p: &Palette, chosen: &mut Option<Action>) {
        let undo_kind = self.editor.undo_kind();
        let undo_enabled = undo_kind.is_some();
        let undo_label = match undo_kind {
            Some(kind) => tr_args(
                "header.undo_step",
                &[("step", actions::undo_step_text(kind))],
            ),
            None => tr("header.undo").to_owned(),
        };
        ui.add_enabled_ui(undo_enabled, |ui| {
            if icons::icon_button(
                ui,
                p,
                &extra::UNDO,
                &undo_label,
                &undo_label,
                Vec2::splat(28.0),
                false,
                None,
            )
            .clicked()
            {
                *chosen = Some(Action::Undo);
            }
        });

        let redo_kind = self.editor.redo_kind();
        let redo_enabled = redo_kind.is_some();
        let redo_label = match redo_kind {
            Some(kind) => tr_args(
                "header.redo_step",
                &[("step", actions::undo_step_text(kind))],
            ),
            None => tr("header.redo").to_owned(),
        };
        ui.add_enabled_ui(redo_enabled, |ui| {
            if icons::icon_button(
                ui,
                p,
                &extra::REDO,
                &redo_label,
                &redo_label,
                Vec2::splat(28.0),
                false,
                None,
            )
            .clicked()
            {
                *chosen = Some(Action::Redo);
            }
        });
    }

    /// The size of the hoop, the pointer position, the unsaved dot and the
    /// zoom controls.
    fn status_bar_contents(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let mono = FontId::new(11.0, FontFamily::Monospace);
        ui.spacing_mut().button_padding = Vec2::new(6.0, 1.0);
        ui.spacing_mut().interact_size.y = 22.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let highest = check::highest_severity(self.editor.issues());
            let count = self.editor.issues().len();
            let state_text = if count == 0 {
                tr("check.ready").to_owned()
            } else {
                tr_args("status.issues", &[("n", &format::count(count))])
            };
            let color = check::semaphore_color(highest, p);
            let accessible = tr_args("status.check_name", &[("state", &state_text)]);
            if status_semaphore(ui, p, &state_text, color, &accessible).clicked() {
                self.open_check();
            }
            ui.label(
                RichText::new(hoop_size_text(self.hoop_mm()))
                    .font(mono.clone())
                    .color(p.ink2),
            );
            // The fabric of the simulation (P8, mockup `Main.dc.html`).
            if let Some(fabric) = self.editor.document().production.fabric {
                let text = tr_args(
                    "status.fabric",
                    &[("fabric", crate::panels::properties::fabric_name(fabric))],
                );
                ui.label(RichText::new(text).font(mono.clone()).color(p.ink2));
            }
            if !self.editor.document().objects.is_empty() {
                let stats = self.editor.mesh().stats;
                let stitches = format::counted(stats.stitches, format::Counted::Stitches);
                let colors = format::counted(stats.colors, format::Counted::Colors);
                let text = tr_args(
                    "status.design",
                    &[("stitches", &stitches), ("colors", &colors)],
                );
                ui.label(RichText::new(text).font(mono.clone()).color(p.ink2));
            }
            if let Some(cursor) = self.cursor_mm {
                ui.label(
                    RichText::new(cursor_text(cursor))
                        .font(mono.clone())
                        .color(p.ink2),
                );
            }
            if self.worker_notice.is_some() {
                ui.label(
                    RichText::new(tr("jobs.no_worker"))
                        .font(mono.clone())
                        .color(p.ink2),
                );
            }
            if self.editor.is_dirty() {
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.0, p.acc);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(Role::Image, true, tr("status.unsaved"))
                });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let fit = status_button(ui, tr("view.fit_label"), tr("view.fit"));
                if fit.clicked() {
                    self.fit();
                }

                let zoom_in = status_button(ui, tr("view.zoom_in_label"), tr("view.zoom_in"));
                if zoom_in.clicked() {
                    self.zoom_about_center(ZOOM_STEP);
                }

                let percent = tr_args(
                    "status.zoom",
                    &[("value", &format::percent(self.canvas.camera.zoom_percent()))],
                );
                ui.label(RichText::new(percent).font(mono.clone()).color(p.ink2));

                let zoom_out = status_button(ui, tr("view.zoom_out_label"), tr("view.zoom_out"));
                if zoom_out.clicked() {
                    self.zoom_about_center(1.0 / ZOOM_STEP);
                }
            });
        });
    }

    /// The global shortcuts, outside the text fields (ADR 0015, point 8).
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() {
            return;
        }
        let mut actions_to_run: Vec<Action> = Vec::new();
        ctx.input_mut(|i| {
            let cmd = Modifiers::COMMAND;
            let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;

            if i.consume_key(cmd_shift, Key::S) {
                actions_to_run.push(Action::SaveAs);
            }
            if i.consume_key(cmd_shift, Key::C) {
                actions_to_run.push(Action::OpenCheck);
            }
            if i.consume_key(cmd_shift, Key::Z) {
                actions_to_run.push(Action::Redo);
            }
            if i.consume_key(cmd, Key::Z) {
                actions_to_run.push(Action::Undo);
            }
            if i.consume_key(cmd, Key::Y) {
                actions_to_run.push(Action::Redo);
            }
            if i.consume_key(cmd, Key::N) {
                actions_to_run.push(Action::New);
            }
            if i.consume_key(cmd, Key::O) {
                actions_to_run.push(Action::Open);
            }
            if i.consume_key(cmd, Key::S) {
                actions_to_run.push(Action::Save);
            }
            if i.consume_key(cmd, Key::K) {
                actions_to_run.push(Action::Commands);
            }
            if i.consume_key(cmd, Key::D) {
                actions_to_run.push(Action::Duplicate);
            }
            if i.consume_key(cmd, Key::J) {
                actions_to_run.push(Action::Merge);
            }
            if i.consume_key(cmd, Key::C) {
                actions_to_run.push(Action::Copy);
            }
            if i.consume_key(cmd, Key::V) {
                actions_to_run.push(Action::Paste);
            }
            if i.consume_key(cmd, Key::A) {
                actions_to_run.push(Action::SelectAll);
            }
            if i.consume_key(cmd, Key::Num0) {
                actions_to_run.push(Action::Fit);
            }
            if i.consume_key(cmd, Key::Plus) {
                actions_to_run.push(Action::ZoomIn);
            }
            if i.consume_key(cmd, Key::Minus) {
                actions_to_run.push(Action::ZoomOut);
            }
            if i.consume_key(Modifiers::SHIFT, Key::E) {
                actions_to_run.push(Action::ToggleMode);
            }
            if i.consume_key(Modifiers::SHIFT, Key::T) {
                actions_to_run.push(Action::ToggleTheme);
            }
            if i.consume_key(Modifiers::SHIFT, Key::P) {
                actions_to_run.push(Action::TogglePanels);
            }

            if consume_plain(i, Key::Delete) | consume_plain(i, Key::Backspace) {
                actions_to_run.push(Action::Delete);
            }
            if consume_plain(i, Key::D) {
                actions_to_run.push(Action::ToggleDensity);
            }
            if consume_plain(i, Key::T) {
                actions_to_run.push(Action::OpenLettering);
            }
            if consume_plain(i, Key::P) {
                actions_to_run.push(Action::OpenApplique);
            }
            if consume_plain(i, Key::L) {
                actions_to_run.push(Action::OpenLibrary);
            }
            if i.consume_key(cmd, Key::Comma) {
                actions_to_run.push(Action::OpenSettings);
            }
            if consume_plain(i, Key::G) {
                actions_to_run.push(Action::OpenMultiHoop);
            }
            if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                actions_to_run.push(Action::OpenSend);
            }
            for (key, view) in [
                (Key::Num1, ViewMode::Realistic),
                (Key::Num2, ViewMode::Stitches),
                (Key::Num3, ViewMode::Outlines),
            ] {
                if consume_plain(i, key) {
                    actions_to_run.push(Action::View(view));
                }
            }
            for (key, tool) in [
                (Key::V, Tool::Select),
                (Key::H, Tool::Pan),
                (Key::A, Tool::Nodes),
                (Key::R, Tool::Line),
                (Key::S, Tool::Column),
                (Key::F, Tool::Fill),
                (Key::U, Tool::Shapes),
                (Key::M, Tool::Measure),
            ] {
                if consume_plain(i, key) && actions::tool_from_key(key) == Some(tool) {
                    actions_to_run.push(Action::Tool(tool));
                }
            }
        });
        for action in actions_to_run {
            action.run(self, ctx);
        }
    }

    /// Frames the hoop in the canvas, as «Adatta» and Ctrl + 0 do.
    pub(crate) fn fit(&mut self) {
        if self.viewport.width() < 1.0 || self.viewport.height() < 1.0 {
            self.canvas.fit_pending = true;
            return;
        }
        let hoop = canvas::fit_rect(self.hoop_mm());
        let free = canvas::free_area(self.viewport, self.free_area);
        let camera = &mut self.canvas.camera;
        if self.smooth_zoom {
            camera.fit_in_smooth(hoop, self.viewport, free, canvas::FIT_MARGIN_PT);
        } else {
            camera.fit_in(hoop, self.viewport, free, canvas::FIT_MARGIN_PT);
        }
    }

    /// Zooms by `factor` around the centre of the canvas.
    pub(crate) fn zoom_about_center(&mut self, factor: f32) {
        if self.viewport.width() < 1.0 || self.viewport.height() < 1.0 {
            return;
        }
        let anchor = canvas::free_area(self.viewport, self.free_area).center();
        let camera = &mut self.canvas.camera;
        if self.smooth_zoom {
            camera.zoom_about_smooth(factor, anchor, self.viewport);
        } else {
            camera.zoom_about(factor, anchor, self.viewport);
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

/// Small button of the status bar, short enough for its 28 px height.
fn status_button(ui: &mut egui::Ui, text: &str, accessible: &str) -> egui::Response {
    let response = ui.add(
        egui::Button::new(RichText::new(text).size(11.5))
            .min_size(Vec2::new(0.0, 22.0))
            .corner_radius(CornerRadius::same(theme::FIELD_RADIUS)),
    );
    response.accessible_name(accessible)
}

/// Semaphore of the sewing check in the status bar: a dot in `color` and
/// `text`, clickable with its own accessible name.
fn status_semaphore(
    ui: &mut egui::Ui,
    p: &Palette,
    text: &str,
    color: Color32,
    accessible: &str,
) -> egui::Response {
    let font = FontId::new(11.5, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let width = 15.0 + galley.size().x + 8.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(theme::FIELD_RADIUS), p.line);
    }
    painter.circle_filled(Pos2::new(rect.left() + 8.0, rect.center().y), 4.0, color);
    painter.galley(
        Pos2::new(rect.left() + 15.0, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(theme::FIELD_RADIUS),
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            egui::StrokeKind::Inside,
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, accessible));
    response
}

/// Panel frame of the shell: `panel` fill, a `line` border and `margin`.
fn shell_frame(p: &Palette, margin: Margin) -> Frame {
    Frame::NONE
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .inner_margin(margin)
}

/// Consumes a key press without Ctrl, Alt or Shift.
fn consume_plain(input: &mut egui::InputState, key: Key) -> bool {
    let before = input.events.len();
    input.events.retain(|event| {
        !matches!(
            event,
            egui::Event::Key {
                key: event_key,
                pressed: true,
                modifiers,
                ..
            } if *event_key == key
                && !modifiers.ctrl
                && !modifiers.command
                && !modifiers.alt
                && !modifiers.shift
        )
    });
    input.events.len() != before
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
fn open_error_text(err: &OpenError) -> String {
    match err {
        OpenError::UnknownFormat => tr("error.unknown_format").to_owned(),
        OpenError::TooLarge => tr("error.too_large").to_owned(),
        OpenError::DesignTooLarge => tr("error.design_too_large").to_owned(),
        OpenError::Read(read) => read_error_text(read).to_owned(),
        OpenError::Native(native) => native_error_text(native),
        OpenError::Svg(svg) => svg_error_text(svg).to_owned(),
        _ => tr("error.other").to_owned(),
    }
}

/// Italian text of an SVG import error (ADR 0030).
#[allow(unreachable_patterns)]
fn svg_error_text(err: &ricuci_doc::svg::SvgError) -> &'static str {
    use ricuci_doc::svg::SvgError;
    match err {
        SvgError::TooLarge => tr("error.svg_too_large"),
        SvgError::Parse(_) => tr("error.svg_unreadable"),
        SvgError::Empty => tr("error.svg_empty"),
        SvgError::TooMuchWork => tr("error.svg_too_much_work"),
        _ => tr("error.other"),
    }
}

/// Italian text of what an SVG import left out or changed (ADR 0030).
#[allow(unreachable_patterns)]
fn svg_warning_text(warning: &ricuci_doc::svg::SvgWarning) -> String {
    use ricuci_doc::svg::SvgWarning;
    let count = |n: &usize| n.to_string();
    match warning {
        SvgWarning::TextSkipped(n) => tr_args("svg.text_skipped", &[("n", &count(n))]),
        SvgWarning::ImageSkipped(n) => tr_args("svg.image_skipped", &[("n", &count(n))]),
        SvgWarning::TooManyElements(n) => tr_args("svg.too_many_elements", &[("n", &count(n))]),
        SvgWarning::ShapeSkipped(n) => tr_args("svg.shape_skipped", &[("n", &count(n))]),
        SvgWarning::PaintSimplified(n) => tr_args("svg.paint_simplified", &[("n", &count(n))]),
        SvgWarning::MarkersSkipped(n) => tr_args("svg.markers_skipped", &[("n", &count(n))]),
        SvgWarning::ShapeSimplified(n) => tr_args("svg.shape_simplified", &[("n", &count(n))]),
        _ => tr("error.other").to_owned(),
    }
}

/// Italian text of a native `.ric` file error (ADR 0014).
#[allow(unreachable_patterns)]
fn native_error_text(err: &NativeError) -> String {
    match err {
        NativeError::TooLarge => tr("error.native_too_large").to_owned(),
        NativeError::NotRicuci => tr("error.native_not_ricuci").to_owned(),
        NativeError::UnsupportedVersion(version) => tr_args(
            "error.native_unsupported_version",
            &[("version", &version.to_string())],
        ),
        NativeError::Malformed(_) => tr("error.native_malformed").to_owned(),
        NativeError::Invalid(_) => tr("error.native_invalid").to_owned(),
        _ => tr("error.other").to_owned(),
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

/// An SVG import running on its thread (desktop).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct PendingSvg {
    /// File name.
    name: String,
    /// Path on the desktop.
    path: Option<PathBuf>,
    /// The result of [`document::open_with`].
    rx: std::sync::mpsc::Receiver<Result<document::Opened, OpenError>>,
}

/// A new document id (ADR 0028, point 1): the SHA-256 of the time, the
/// process, a counter and, in the browser, `Math.random`. It only needs to be
/// unique on this computer; it is not a secret.
fn new_document_id() -> String {
    use sha2::{Digest, Sha256};
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut hash = Sha256::new();
    hash.update(
        COUNTER
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .to_le_bytes(),
    );
    hash.update(files::now_unix_seconds().to_le_bytes());
    #[cfg(not(target_arch = "wasm32"))]
    {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        hash.update(nanos.to_le_bytes());
        hash.update(std::process::id().to_le_bytes());
    }
    #[cfg(target_arch = "wasm32")]
    for _ in 0..4 {
        hash.update(js_sys::Math::random().to_le_bytes());
    }
    let digest = hash.finalize();
    let mut random = [0_u8; 16];
    random.copy_from_slice(&digest[..16]);
    ricuci_doc::document_id(random)
}

impl eframe::App for RicuciApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.cpu_s = frame.info().cpu_usage;
        #[cfg(not(target_arch = "wasm32"))]
        if !self.parent_installed
            && let Some(window) = frame.winit_window().cloned()
        {
            let attach: std::sync::Arc<files::ParentHook> =
                std::sync::Arc::new(move |dialog| dialog.set_parent(window.as_ref()));
            self.files.set_parent(std::sync::Arc::clone(&attach));
            self.fonts_online.set_parent(attach);
            self.parent_installed = true;
        }
        self.handle_close_request(ui.ctx());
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

        let fabric = StartOptions::from_args(["--bench", "--fabric", "denim"]);
        assert_eq!(
            fabric.bench.and_then(|b| b.fabric),
            Some(ricuci_doc::Fabric::Denim)
        );
        let unknown = StartOptions::from_args(["--bench", "--fabric", "silk", "a.pes"]);
        assert_eq!(unknown.bench.and_then(|b| b.fabric), None);
        assert_eq!(unknown.open_path, Some(PathBuf::from("a.pes")));
        assert_eq!(
            parse_query("?bench&fabric=felt").fabric,
            Some(ricuci_doc::Fabric::Felt)
        );
    }

    #[test]
    fn the_query_string_gives_the_browser_flags() {
        assert_eq!(parse_query(""), QueryOptions::default());
        assert_eq!(
            parse_query("?dev&bench&gl&glass&density"),
            QueryOptions {
                dev: true,
                bench: true,
                glass: true,
                density: true,
                gl: true,
                fabric: None,
            }
        );
        assert_eq!(
            parse_query("bench"),
            QueryOptions {
                dev: false,
                bench: true,
                glass: false,
                density: false,
                gl: false,
                fabric: None,
            }
        );
        assert_eq!(
            parse_query("?gl&unknown"),
            QueryOptions {
                dev: false,
                bench: false,
                glass: false,
                density: false,
                gl: true,
                fabric: None,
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
    fn every_native_error_has_its_italian_text() {
        assert_eq!(
            native_error_text(&NativeError::TooLarge),
            "il file supera i 64 MB."
        );
        assert_eq!(
            native_error_text(&NativeError::NotRicuci),
            "il file non è un disegno di Ricuci."
        );
        assert_eq!(
            native_error_text(&NativeError::UnsupportedVersion(2)),
            "il file è di una versione più recente di Ricuci (2)."
        );
        assert_eq!(
            native_error_text(&NativeError::Malformed("x".into())),
            "il file è danneggiato."
        );
        assert_eq!(
            native_error_text(&NativeError::Invalid("x".into())),
            "il file contiene dati che Ricuci non accetta."
        );
        assert_eq!(
            open_error_text(&OpenError::Native(NativeError::NotRicuci)),
            "il file non è un disegno di Ricuci."
        );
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
