// SPDX-License-Identifier: AGPL-3.0-or-later

//! Library of threads and designs (mockup Libreria.dc.html, ADR 0026).
//!
//! Two tabs: **Fili** (catalogues, search, equivalents, «Il mio cassetto» and
//! its shopping list, catalogue import) and **Disegni** (desktop folders or
//! browser copies, search and filters, detail with the user's machines,
//! «Apri» and «Converti»).
//!
//! The page is a pure view over [`crate::library::Library`]. What is heavy is
//! cached in the page state: the images of the thumbnails, the equivalents
//! of the selected thread (computed once per selected thread and catalogue
//! revision, never every frame) and the compatibility of the selected design
//! with the user's machines.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Pos2, Rect, Response,
    RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
    WidgetInfo,
};
use ricuci_doc::MachineDesign;
use ricuci_formats::compat::compatibility;
use ricuci_formats::{Hoop, READABLE, TrimMode, WriteOptions};
use ricuci_threads::{CATALOGS, CatalogView, ImportError, Match, equivalents};

use crate::app::RicuciApp;
use crate::files;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::library::{
    CatalogRef, DesignEntry, DesignFormat, Library, LibraryError, MAX_SCAN_FILES, OwnedThread,
    ThreadFilter, ThreadHit,
};
use crate::machines::MachineProfile;
use crate::pages::Page;
use crate::panels::widgets;
use crate::theme::{self, Palette};

/// Most thread cards drawn in one frame.
const THREAD_LIMIT: usize = 160;
/// Most design cards drawn in one frame.
const DESIGN_LIMIT: usize = 200;
/// Width of the left column, points.
const LEFT_WIDTH: f32 = 268.0;
/// Width of the detail column, points.
const RIGHT_WIDTH: f32 = 340.0;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_library_state")
}

/// The tab shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    /// Threads and catalogues.
    #[default]
    Threads,
    /// Designs.
    Designs,
}

/// Where the thread list takes its threads from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ThreadSource {
    /// Every shipped and imported catalogue.
    #[default]
    All,
    /// «Il mio cassetto».
    Drawer,
    /// One catalogue.
    Catalog(CatalogRef),
}

/// One equivalent row ready to draw.
#[derive(Clone, Debug, PartialEq)]
struct EquivRow {
    brand: String,
    line: String,
    code: String,
    name: String,
    rgb: u32,
    quality: Match,
    delta: f64,
}

/// The cached equivalents of one thread.
#[derive(Clone, Debug)]
struct EquivCache {
    catalog_revision: u64,
    hit: ThreadHit,
    rows: Arc<Vec<EquivRow>>,
}

/// One row of «Sulle tue macchine».
#[derive(Clone, Debug, PartialEq, Eq)]
struct MachineFitRow {
    name: String,
    fits: bool,
}

/// The cached compatibility of the selected design.
#[derive(Clone, Debug)]
struct FitsCache {
    design_revision: u64,
    design_id: String,
    machines_key: String,
    rows: Arc<Vec<MachineFitRow>>,
}

/// Persistent state of the page between frames.
#[derive(Clone)]
struct State {
    tab: Tab,
    search: String,
    source: ThreadSource,
    only_owned: bool,
    selected_thread: Option<ThreadHit>,
    selected_owned: Option<String>,
    equiv: Option<EquivCache>,
    import_message: Option<(String, bool)>,
    shopping_input: String,
    design_folder: Option<String>,
    format_filter: Option<DesignFormat>,
    fits_only: bool,
    selected_design: Option<String>,
    textures: HashMap<String, TextureHandle>,
    textures_revision: u64,
    fits: Option<FitsCache>,
    fits_all: HashMap<String, bool>,
    fits_all_key: String,
    #[cfg(target_arch = "wasm32")]
    pending_open: Option<(String, String)>,
}

impl State {
    fn fresh() -> Self {
        Self {
            tab: Tab::Threads,
            search: String::new(),
            source: ThreadSource::All,
            only_owned: false,
            selected_thread: None,
            selected_owned: None,
            equiv: None,
            import_message: None,
            shopping_input: String::new(),
            design_folder: None,
            format_filter: None,
            fits_only: false,
            selected_design: None,
            textures: HashMap::new(),
            textures_revision: 0,
            fits: None,
            fits_all: HashMap::new(),
            fits_all_key: String::new(),
            #[cfg(target_arch = "wasm32")]
            pending_open: None,
        }
    }
}

/// What a click asks for; applied after the frame is drawn.
#[allow(dead_code)]
enum Action {
    SetTab(Tab),
    SetSource(ThreadSource),
    SelectThread(ThreadHit),
    SelectOwned(Option<String>),
    AddToDrawer {
        catalog: String,
        code: String,
        name: String,
        rgb: u32,
    },
    RemoveFromDrawer {
        catalog: String,
        code: String,
        rgb: u32,
    },
    SetQuantity {
        catalog: String,
        code: String,
        rgb: u32,
        quantity: u32,
    },
    SetAlmost {
        catalog: String,
        code: String,
        rgb: u32,
        value: bool,
    },
    AddShopping,
    RemoveShopping(usize),
    CopyShopping,
    ImportCatalog,
    RemoveCatalog(String),
    PickFolder,
    Rescan,
    PickDesigns,
    SelectDesign(String),
    RemoveDesign(String),
    OpenDesign(String),
    Convert,
}

fn import_error_text(error: &ImportError) -> String {
    match error {
        ImportError::TooLarge => tr("library.import_error_too_large").to_owned(),
        ImportError::NotText => tr("library.import_error_not_text").to_owned(),
        ImportError::Empty => tr("library.import_error_empty").to_owned(),
        ImportError::TooManyEntries => tr("library.import_error_too_many").to_owned(),
        ImportError::BadLine(line) => {
            tr_args("library.import_error_bad_line", &[("n", &line.to_string())])
        }
        _ => tr("library.import_error_generic").to_owned(),
    }
}

fn library_error_text(error: &LibraryError) -> String {
    match error {
        LibraryError::Full => tr("library.error_full").to_owned(),
        LibraryError::Invalid(_) => tr("library.import_error_generic").to_owned(),
        LibraryError::Write => tr("library.error_write").to_owned(),
        LibraryError::Import(import) => import_error_text(import),
    }
}

fn match_key(quality: Match) -> &'static str {
    match quality {
        Match::Equal => tr("library.match_equal"),
        Match::Near => tr("library.match_near"),
        Match::Far => tr("library.match_far"),
    }
}

fn thread_item_label(code: &str, name: &str) -> String {
    if code.is_empty() {
        name.to_owned()
    } else if name.is_empty() {
        code.to_owned()
    } else {
        tr_args("library.thread_item", &[("code", code), ("name", name)])
    }
}

fn design_item_label(entry: &DesignEntry) -> String {
    tr_args(
        "library.design_item",
        &[
            ("name", &entry.name),
            ("format", &format_label(entry.format)),
        ],
    )
}

fn format_label(format: DesignFormat) -> String {
    format.extension().to_ascii_uppercase()
}

fn color_of(rgb: u32) -> Color32 {
    Color32::from_rgb(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

fn hex_text(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0x00FF_FFFF)
}

fn folder_label(folder: &str) -> String {
    let name = files::file_name_of_path(Path::new(folder));
    if name.is_empty() {
        folder.to_owned()
    } else {
        name
    }
}

fn machines_signature(machines: &[MachineProfile]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for machine in machines {
        let _ = write!(out, "{}|{:?}|", machine.id, machine.format);
        for hoop in &machine.hoops {
            let _ = writeln!(out, "{}x{};", hoop.width_mm, hoop.height_mm);
        }
        out.push('\n');
    }
    out
}

fn tenths(mm: f64) -> u32 {
    let value = if mm.is_finite() { mm.max(0.0) } else { 0.0 };
    (value * 10.0).round().clamp(0.0, f64::from(u32::MAX)) as u32
}

fn machine_fits(design: &MachineDesign, machine: &MachineProfile) -> bool {
    if machine.hoops.is_empty() {
        return false;
    }
    for owned in &machine.hoops {
        let hoop = Hoop {
            width: tenths(owned.width_mm),
            height: tenths(owned.height_mm),
            name: (!owned.name.trim().is_empty()).then(|| owned.name.clone()),
        };
        let options = WriteOptions {
            label: None,
            date: None,
            hoop: Some(hoop.clone()),
            trims: TrimMode::default(),
        };
        if compatibility(design, machine.format, Some(&hoop), &options).can_send() {
            return true;
        }
    }
    false
}

fn compute_machine_fits(
    library: &Library,
    design_id: &str,
    machines: &[MachineProfile],
) -> Arc<Vec<MachineFitRow>> {
    let design = library.design_machine(design_id);
    let rows = machines
        .iter()
        .map(|machine| MachineFitRow {
            name: machine.name.clone(),
            fits: design
                .as_ref()
                .is_some_and(|design| machine_fits(design, machine)),
        })
        .collect();
    Arc::new(rows)
}

fn design_fits_any(
    library: &Library,
    id: &str,
    machines: &[MachineProfile],
    cache: &mut HashMap<String, bool>,
) -> bool {
    if let Some(value) = cache.get(id) {
        return *value;
    }
    let fits = library
        .design_machine(id)
        .is_some_and(|design| machines.iter().any(|m| machine_fits(&design, m)));
    cache.insert(id.to_owned(), fits);
    fits
}

fn compute_equivalents(library: &Library, hit: ThreadHit) -> Vec<EquivRow> {
    let Some(entry) = library.entry(hit.catalog, hit.entry) else {
        return Vec::new();
    };
    let Some(info) = library.catalog_info(hit.catalog) else {
        return Vec::new();
    };
    let mut views: Vec<&dyn CatalogView> = Vec::new();
    let mut refs: Vec<CatalogRef> = Vec::new();
    for (index, catalog) in CATALOGS.iter().enumerate() {
        if !catalog.brand.eq_ignore_ascii_case(&info.brand) {
            views.push(catalog);
            refs.push(CatalogRef::Shipped(index));
        }
    }
    for (index, catalog) in library.user_catalogs().iter().enumerate() {
        if !catalog.name.eq_ignore_ascii_case(&info.brand) {
            views.push(catalog);
            refs.push(CatalogRef::User(index));
        }
    }
    let found = equivalents(entry.rgb, &views, 1);
    let mut candidates = Vec::new();
    for equivalent in found {
        let Some(reference) = refs.get(equivalent.catalog).copied() else {
            continue;
        };
        let Some(catalog) = library.catalog_info(reference) else {
            continue;
        };
        let Some(thread) = library.entry(reference, equivalent.entry) else {
            continue;
        };
        candidates.push(EquivRow {
            brand: catalog.brand,
            line: catalog.line,
            code: thread.code.to_owned(),
            name: thread.name.to_owned(),
            rgb: thread.rgb,
            quality: equivalent.quality,
            delta: equivalent.delta,
        });
    }
    candidates.sort_by(|a, b| a.delta.total_cmp(&b.delta));
    let mut brands = HashSet::new();
    let mut rows = Vec::new();
    for candidate in candidates {
        if brands.insert(candidate.brand.clone()) {
            rows.push(candidate);
        }
    }
    rows
}

fn section_caption(ui: &mut Ui, palette: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text.to_owned())
                .font(fonts::sans_medium(10.5))
                .color(palette.ink2),
        )
        .selectable(false),
    );
}

fn side_frame(palette: &Palette) -> Frame {
    Frame::NONE
        .fill(palette.panel)
        .stroke(Stroke::new(1.0, palette.line))
        .inner_margin(Margin::symmetric(12, 14))
}

fn toolbar_frame(palette: &Palette) -> Frame {
    Frame::NONE
        .fill(palette.panel)
        .stroke(Stroke::new(1.0, palette.line))
        .inner_margin(Margin::symmetric(16, 10))
}

/// A tab button of the header.
fn tab_button(ui: &mut Ui, palette: &Palette, label: &str, selected: bool) -> Response {
    let text = RichText::new(label.to_owned())
        .font(fonts::sans_medium(13.0))
        .color(if selected { palette.ink } else { palette.ink2 });
    let button = egui::Button::new(text)
        .fill(if selected {
            palette.sel
        } else {
            palette.panel_solid
        })
        .stroke(Stroke::new(
            1.0,
            if selected { palette.acc } else { palette.line2 },
        ))
        .min_size(Vec2::new(110.0, theme::SMALL_BUTTON_HEIGHT))
        .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS));
    let response = ui.add(button);
    let response = response.accessible_name(label.to_owned());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    response
}

fn primary_button(palette: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text.to_owned())
            .font(fonts::sans_medium(13.0))
            .color(palette.panel),
    )
    .fill(palette.ink)
    .min_size(Vec2::new(0.0, theme::BUTTON_HEIGHT))
    .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
}

/// A catalogue row of the left column, with an optional second line.
fn row_button(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    count: Option<&str>,
    sub: Option<&str>,
    selected: bool,
    accessible: &str,
) -> Response {
    let width = ui.available_width().max(40.0);
    let height = if sub.is_some() { 46.0 } else { 38.0 };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(9), palette.sel);
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(9), palette.bg2);
    }
    let clip = painter.with_clip_rect(rect.shrink2(Vec2::new(8.0, 0.0)));
    let label_y = if sub.is_some() {
        rect.top() + 13.0
    } else {
        rect.center().y
    };
    let label_right = if count.is_some() { 42.0 } else { 0.0 };
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.to_owned(),
        fonts::sans_medium(12.5),
        palette.ink,
    );
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((rect.width() - 16.0 - label_right).max(20.0));
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    clip.galley(
        Pos2::new(rect.left() + 8.0, label_y - galley.size().y * 0.5),
        galley,
        palette.ink,
    );
    if let Some(count) = count {
        clip.text(
            Pos2::new(rect.right() - 8.0, label_y),
            Align2::RIGHT_CENTER,
            count,
            fonts::mono_medium(10.5),
            palette.ink2,
        );
    }
    if let Some(sub) = sub {
        let mut job = egui::text::LayoutJob::simple_singleline(
            sub.to_owned(),
            FontId::new(10.5, FontFamily::Proportional),
            palette.ink2,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 16.0).max(20.0));
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        clip.galley(
            Pos2::new(rect.left() + 8.0, rect.top() + 31.0 - galley.size().y * 0.5),
            galley,
            palette.ink2,
        );
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Inside,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, accessible));
    response
}

fn owned_marker(
    painter: &egui::Painter,
    palette: &Palette,
    rect: Rect,
    almost_finished: bool,
    quantity: u32,
) {
    let color = if almost_finished {
        palette.warn
    } else if quantity > 1 {
        palette.ok
    } else {
        palette.warn
    };
    let center = Pos2::new(rect.right() - 13.0, rect.bottom() - 13.0);
    painter.circle_filled(center, 7.0, color);
    painter.text(
        center,
        Align2::CENTER_CENTER,
        quantity.to_string(),
        fonts::mono_medium(8.5),
        palette.panel_solid,
    );
}

/// A round swatch with a code and a name under it.
#[allow(clippy::too_many_arguments)]
fn thread_card(
    ui: &mut Ui,
    palette: &Palette,
    code: &str,
    name: &str,
    rgb: u32,
    selected: bool,
    owned: Option<(u32, bool)>,
    accessible: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(78.0, 98.0), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(10), palette.sel);
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.5, palette.ink),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, CornerRadius::same(10), palette.bg2);
    }
    let center = Pos2::new(rect.center().x, rect.top() + 34.0);
    let radius = 24.0;
    painter.circle_filled(center, radius, color_of(rgb));
    painter.circle_stroke(center, radius, Stroke::new(1.0, palette.line2));
    if let Some((quantity, almost)) = owned {
        owned_marker(painter, palette, rect, almost, quantity);
    }
    let clip = painter.with_clip_rect(rect.shrink2(Vec2::new(3.0, 0.0)));
    let mut code_job = egui::text::LayoutJob::simple_singleline(
        code.to_owned(),
        fonts::mono_medium(10.5),
        palette.ink,
    );
    code_job.wrap = egui::text::TextWrapping::truncate_at_width(72.0);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(code_job));
    clip.galley(
        Pos2::new(rect.center().x - galley.size().x * 0.5, rect.top() + 68.0),
        galley,
        palette.ink,
    );
    let mut name_job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::new(10.5, FontFamily::Proportional),
        palette.ink2,
    );
    name_job.wrap = egui::text::TextWrapping::truncate_at_width(72.0);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(name_job));
    clip.galley(
        Pos2::new(rect.center().x - galley.size().x * 0.5, rect.top() + 82.0),
        galley,
        palette.ink2,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Inside,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, accessible));
    response
}

/// A simple labelled value row of the design detail.
fn detail_row(ui: &mut Ui, palette: &Palette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [104.0, 18.0],
            egui::Label::new(RichText::new(label).color(palette.ink2)).selectable(false),
        );
        ui.label(
            RichText::new(value)
                .font(FontId::new(12.5, FontFamily::Monospace))
                .color(palette.ink),
        );
    });
}

fn import_message(app: &RicuciApp, result: Result<String, LibraryError>) -> (String, bool) {
    match result {
        Ok(name) => {
            let len = app
                .library
                .user_catalogs()
                .iter()
                .find(|catalog| catalog.name == name)
                .map_or(0, |catalog| catalog.entries.len());
            let text = tr_args(
                "library.import_done",
                &[("name", &name), ("n", &format::count(len))],
            );
            (text, false)
        }
        Err(error) => (library_error_text(&error), true),
    }
}

fn add_folder(app: &mut RicuciApp, path: &Path, state: &mut State) {
    let text = path.to_string_lossy().into_owned();
    if text.trim().is_empty() {
        return;
    }
    let update = app.settings.update(|settings| {
        if !settings
            .library_folders
            .iter()
            .any(|folder| folder == &text)
        {
            settings.library_folders.push(text.clone());
        }
    });
    match update {
        Ok(()) => {
            let folders = app.settings.current().library_folders.clone();
            app.library.set_folders(&folders);
            state.design_folder = None;
            state.fits_all.clear();
        }
        Err(_) => app.show_notice(tr("library.error_folder").to_owned(), true),
    }
}

/// Shows the page.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_else(State::fresh);
    app.machines.ensure_loaded();
    if let Some(result) = app.library.take_import_result() {
        state.import_message = Some(import_message(app, result));
    }
    if let Some(path) = app.picked_folder.take() {
        add_folder(app, &path, &mut state);
    }
    let design_revision = app.library.design_revision();
    if state.textures_revision != design_revision {
        state.textures.clear();
        state.textures_revision = design_revision;
    }
    #[cfg(target_arch = "wasm32")]
    if let Some((open_id, name)) = state.pending_open.clone()
        && let Some(bytes) = app.library.design_bytes(&open_id)
    {
        state.pending_open = None;
        if app.open_bytes(&name, &bytes).is_ok() {
            app.open_page(Page::Editor);
            ctx.data_mut(|data| data.remove::<State>(id));
            return;
        }
    }
    #[cfg(target_arch = "wasm32")]
    if state.tab == Tab::Designs
        && let Some(selected) = state.selected_design.clone()
        && app.library.design(&selected).is_some()
        && app.library.design_bytes(&selected).is_none()
    {
        app.library.request_design_bytes(&selected, &ctx);
    }

    let mut actions: Vec<Action> = Vec::new();
    let leave = super::page_header(
        ui,
        app,
        palette,
        "library_header",
        tr("page.library"),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if tab_button(
                ui,
                palette,
                tr("library.tab_designs"),
                state.tab == Tab::Designs,
            )
            .clicked()
            {
                actions.push(Action::SetTab(Tab::Designs));
            }
            if tab_button(
                ui,
                palette,
                tr("library.tab_threads"),
                state.tab == Tab::Threads,
            )
            .clicked()
            {
                actions.push(Action::SetTab(Tab::Threads));
            }
        },
    );
    if leave {
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }

    {
        let app_ref: &RicuciApp = app;
        match state.tab {
            Tab::Threads => threads_view(ui, app_ref, palette, &mut state, &mut actions),
            Tab::Designs => designs_view(ui, app_ref, palette, &mut state, &mut actions),
        }
    }

    for action in actions {
        apply_action(action, app, &mut state, &ctx);
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

fn apply_action(action: Action, app: &mut RicuciApp, state: &mut State, ctx: &egui::Context) {
    match action {
        Action::SetTab(tab) => {
            state.tab = tab;
            state.search.clear();
        }
        Action::SetSource(source) => {
            state.source = source;
            state.selected_thread = None;
            state.selected_owned = None;
        }
        Action::SelectThread(hit) => state.selected_thread = Some(hit),
        Action::SelectOwned(key) => state.selected_owned = key,
        Action::AddToDrawer {
            catalog,
            code,
            name,
            rgb,
        } => {
            if let Err(error) = app.library.add_to_drawer(&catalog, &code, &name, rgb) {
                app.show_notice(library_error_text(&error), true);
            }
        }
        Action::RemoveFromDrawer { catalog, code, rgb } => {
            if let Err(error) = app.library.remove_from_drawer(&catalog, &code, rgb) {
                app.show_notice(library_error_text(&error), true);
            }
            state.selected_owned = None;
        }
        Action::SetQuantity {
            catalog,
            code,
            rgb,
            quantity,
        } => {
            if let Err(error) = app.library.set_quantity(&catalog, &code, rgb, quantity) {
                app.show_notice(library_error_text(&error), true);
            }
            if quantity == 0 {
                state.selected_owned = None;
            }
        }
        Action::SetAlmost {
            catalog,
            code,
            rgb,
            value,
        } => {
            if let Err(error) = app.library.set_almost_finished(&catalog, &code, rgb, value) {
                app.show_notice(library_error_text(&error), true);
            }
        }
        Action::AddShopping => {
            let text = state.shopping_input.trim().to_owned();
            if !text.is_empty() {
                match app.library.add_shopping_item(&text) {
                    Ok(()) => state.shopping_input.clear(),
                    Err(error) => app.show_notice(library_error_text(&error), true),
                }
            }
        }
        Action::RemoveShopping(index) => {
            if let Err(error) = app.library.remove_shopping_item(index) {
                app.show_notice(library_error_text(&error), true);
            }
        }
        Action::CopyShopping => {
            ctx.copy_text(app.library.shopping_text());
            app.show_notice(tr("library.shopping_copied").to_owned(), false);
        }
        Action::ImportCatalog => app.library.pick_catalog_file(ctx),
        Action::RemoveCatalog(name) => {
            if let Err(error) = app.library.remove_catalog(&name) {
                app.show_notice(library_error_text(&error), true);
            }
            if matches!(state.source, ThreadSource::Catalog(CatalogRef::User(_))) {
                state.source = ThreadSource::All;
            }
            state.selected_thread = None;
        }
        Action::PickFolder => app.pick_folder(ctx),
        Action::Rescan => {
            state.fits_all.clear();
            app.library.rescan();
        }
        Action::PickDesigns => app.library.pick_design_files(ctx),
        Action::SelectDesign(id) => state.selected_design = Some(id),
        Action::RemoveDesign(id) => {
            if let Err(error) = app.library.remove_design(&id) {
                app.show_notice(library_error_text(&error), true);
            }
            if state.selected_design.as_deref() == Some(id.as_str()) {
                state.selected_design = None;
            }
        }
        Action::OpenDesign(id) => {
            let Some(entry) = app.library.design(&id).cloned() else {
                return;
            };
            #[cfg(not(target_arch = "wasm32"))]
            {
                let path = entry.path.clone().unwrap_or_else(|| entry.id.clone());
                app.open_path(ctx, Path::new(&path));
            }
            #[cfg(target_arch = "wasm32")]
            {
                if let Some(bytes) = app.library.design_bytes(&entry.id) {
                    if app.open_bytes(&entry.file_name, &bytes).is_ok() {
                        app.open_page(Page::Editor);
                    }
                } else {
                    state.pending_open = Some((entry.id.clone(), entry.file_name.clone()));
                    app.library.request_design_bytes(&entry.id, ctx);
                }
            }
        }
        Action::Convert => app.open_page(Page::Convert),
    }
}

fn threads_view(
    ui: &mut Ui,
    app: &RicuciApp,
    palette: &Palette,
    state: &mut State,
    actions: &mut Vec<Action>,
) {
    let library = &app.library;
    egui::Panel::top("library_threads_toolbar")
        .frame(toolbar_frame(palette))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let hint = tr("library.search_threads");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut state.search)
                        .hint_text(hint)
                        .desired_width(320.0),
                );
                let response = response.accessible_name(hint);
                let _ = response;
                let mut only = state.only_owned;
                if ui.checkbox(&mut only, tr("library.only_owned")).changed() {
                    state.only_owned = only;
                    state.selected_thread = None;
                }
                widgets::muted_text(ui, palette, tr("library.approx_note"));
            });
        });

    egui::Panel::left("library_threads_left")
        .exact_size(LEFT_WIDTH)
        .resizable(false)
        .frame(side_frame(palette))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("library_catalogs")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let all_label = tr("library.all_catalogs");
                    if row_button(
                        ui,
                        palette,
                        all_label,
                        Some(&format::count(
                            CATALOGS.iter().map(|c| c.entries.len()).sum::<usize>()
                                + library
                                    .user_catalogs()
                                    .iter()
                                    .map(|c| c.entries.len())
                                    .sum::<usize>(),
                        )),
                        None,
                        state.source == ThreadSource::All,
                        all_label,
                    )
                    .clicked()
                    {
                        actions.push(Action::SetSource(ThreadSource::All));
                    }
                    ui.add_space(4.0);
                    section_caption(ui, palette, tr("library.yours"));
                    let drawer_label = tr("library.drawer");
                    if row_button(
                        ui,
                        palette,
                        drawer_label,
                        Some(&format::count(library.owned().len())),
                        None,
                        state.source == ThreadSource::Drawer,
                        drawer_label,
                    )
                    .clicked()
                    {
                        actions.push(Action::SetSource(ThreadSource::Drawer));
                    }
                    ui.add_space(6.0);
                    section_caption(ui, palette, tr("library.catalogs"));
                    for (index, catalog) in CATALOGS.iter().enumerate() {
                        let reference = CatalogRef::Shipped(index);
                        let label = if catalog.line.is_empty() {
                            catalog.brand.to_owned()
                        } else {
                            format!("{} · {}", catalog.brand, catalog.line)
                        };
                        let sub = tr_args(
                            "library.catalog_source",
                            &[
                                ("source", catalog.source.name),
                                ("licence", catalog.source.licence),
                            ],
                        );
                        if row_button(
                            ui,
                            palette,
                            &label,
                            Some(&format::count(catalog.entries.len())),
                            Some(&sub),
                            state.source == ThreadSource::Catalog(reference),
                            &label,
                        )
                        .clicked()
                        {
                            actions.push(Action::SetSource(ThreadSource::Catalog(reference)));
                        }
                    }
                    for (index, catalog) in library.user_catalogs().iter().enumerate() {
                        let reference = CatalogRef::User(index);
                        if row_button(
                            ui,
                            palette,
                            &catalog.name,
                            Some(&format::count(catalog.entries.len())),
                            Some(tr("library.imported_by_you")),
                            state.source == ThreadSource::Catalog(reference),
                            &catalog.name,
                        )
                        .clicked()
                        {
                            actions.push(Action::SetSource(ThreadSource::Catalog(reference)));
                        }
                        let remove =
                            tr_args("library.remove_catalog_name", &[("name", &catalog.name)]);
                        let remove_text = tr("library.remove_catalog");
                        if ui
                            .add(theme::small_button(remove_text))
                            .accessible_name(remove)
                            .clicked()
                        {
                            actions.push(Action::RemoveCatalog(catalog.name.clone()));
                        }
                    }
                    ui.add_space(10.0);
                    let import_label = tr("library.import_catalog");
                    if ui
                        .add(
                            theme::button(import_label)
                                .min_size(Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT)),
                        )
                        .accessible_name(import_label)
                        .clicked()
                    {
                        actions.push(Action::ImportCatalog);
                    }
                    if let Some((message, error)) = &state.import_message {
                        ui.add_space(6.0);
                        if *error {
                            widgets::error_box(ui, palette, message);
                        } else {
                            widgets::muted_text(ui, palette, message);
                        }
                    }
                });
        });

    // The hits of the current source and search.
    let query = state.search.clone();
    let lower = query.trim().to_lowercase();
    let drawer_source = state.source == ThreadSource::Drawer;
    let mut owned_hits: Vec<usize> = Vec::new();
    let mut search_result = crate::library::SearchResult::default();
    if drawer_source {
        for (index, owned) in library.owned().iter().enumerate() {
            if lower.is_empty()
                || owned.code.to_lowercase().contains(&lower)
                || owned.name.to_lowercase().contains(&lower)
                || owned.catalog.to_lowercase().contains(&lower)
            {
                owned_hits.push(index);
            }
        }
        let valid = state
            .selected_owned
            .as_deref()
            .and_then(|key| library.owned().iter().find(|o| o.key() == key));
        if valid.is_none() {
            state.selected_owned = owned_hits
                .first()
                .and_then(|i| library.owned().get(*i))
                .map(OwnedThread::key);
        }
    } else {
        let filter = ThreadFilter {
            catalog: match state.source {
                ThreadSource::Catalog(reference) => Some(reference),
                _ => None,
            },
            only_owned: state.only_owned,
        };
        search_result = library.search_threads(&query, filter, THREAD_LIMIT);
        let valid = state
            .selected_thread
            .and_then(|hit| library.entry(hit.catalog, hit.entry).map(|_| hit));
        state.selected_thread = valid.or_else(|| search_result.hits.first().copied());
    }
    let selected_thread = state.selected_thread;
    let selected_owned_key = state.selected_owned.clone();

    egui::Panel::right("library_threads_right")
        .exact_size(RIGHT_WIDTH)
        .resizable(false)
        .frame(side_frame(palette))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("library_thread_detail")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if drawer_source {
                        drawer_panel(
                            ui,
                            library,
                            palette,
                            state,
                            selected_owned_key.as_deref(),
                            actions,
                        );
                    } else if let Some(hit) = selected_thread {
                        thread_detail(ui, library, palette, state, hit, actions);
                    }
                });
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.bg))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("library_threads_grid")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if drawer_source {
                        widgets::muted_text(
                            ui,
                            palette,
                            &tr_args(
                                "library.threads_count",
                                &[
                                    ("shown", &format::count(owned_hits.len().min(THREAD_LIMIT))),
                                    ("total", &format::count(owned_hits.len())),
                                ],
                            ),
                        );
                        if owned_hits.is_empty() {
                            widgets::muted_text(ui, palette, tr("library.drawer_empty"));
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                            for index in owned_hits.iter().take(THREAD_LIMIT) {
                                let Some(owned) = library.owned().get(*index) else {
                                    continue;
                                };
                                let key = owned.key();
                                let label = thread_item_label(&owned.code, &owned.name);
                                let selected = selected_owned_key.as_deref() == Some(&key);
                                if thread_card(
                                    ui,
                                    palette,
                                    &owned.code,
                                    &owned.name,
                                    owned.rgb,
                                    selected,
                                    Some((owned.quantity, owned.almost_finished)),
                                    &label,
                                )
                                .clicked()
                                {
                                    actions.push(Action::SelectOwned(Some(key)));
                                }
                            }
                        });
                    } else {
                        widgets::muted_text(
                            ui,
                            palette,
                            &tr_args(
                                "library.threads_count",
                                &[
                                    ("shown", &format::count(search_result.hits.len())),
                                    ("total", &format::count(search_result.total)),
                                ],
                            ),
                        );
                        if search_result.hits.is_empty() {
                            widgets::muted_text(ui, palette, tr("library.no_threads"));
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                            for hit in &search_result.hits {
                                let Some(entry) = library.entry(hit.catalog, hit.entry) else {
                                    continue;
                                };
                                let label = thread_item_label(entry.code, entry.name);
                                let selected = selected_thread == Some(*hit);
                                let owned = library
                                    .catalog_id(hit.catalog)
                                    .and_then(|id| library.owned_thread(id, entry.code, entry.rgb))
                                    .map(|o| (o.quantity, o.almost_finished));
                                if thread_card(
                                    ui, palette, entry.code, entry.name, entry.rgb, selected,
                                    owned, &label,
                                )
                                .clicked()
                                {
                                    actions.push(Action::SelectThread(*hit));
                                }
                            }
                        });
                    }
                });
        });
    let _ = (selected_owned_key, selected_thread);
}

fn thread_detail(
    ui: &mut Ui,
    library: &Library,
    palette: &Palette,
    state: &mut State,
    hit: ThreadHit,
    actions: &mut Vec<Action>,
) {
    let Some(entry) = library.entry(hit.catalog, hit.entry) else {
        return;
    };
    let Some(info) = library.catalog_info(hit.catalog) else {
        return;
    };
    let code = entry.code.to_owned();
    let name = entry.name.to_owned();
    let rgb = entry.rgb;
    let catalog_id = library.catalog_id(hit.catalog).unwrap_or("").to_owned();
    let owned = library.owned_thread(&catalog_id, &code, rgb).cloned();

    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(theme::FIELD_RADIUS), color_of(rgb));
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.bottom() - 16.0),
        Align2::LEFT_CENTER,
        hex_text(rgb),
        fonts::mono_medium(11.0),
        Color32::WHITE,
    );
    ui.add_space(10.0);
    widgets::caption(
        ui,
        palette,
        &if info.line.is_empty() {
            info.brand.clone()
        } else {
            format!("{} · {}", info.brand, info.line)
        },
    );
    ui.label(
        RichText::new(if name.is_empty() {
            code.clone()
        } else {
            name.clone()
        })
        .font(fonts::sans_medium(20.0))
        .color(palette.ink),
    );
    widgets::muted_text(
        ui,
        palette,
        &if info.line.is_empty() {
            code.clone()
        } else {
            format!("{} · {}", code, info.line)
        },
    );
    ui.add_space(10.0);
    match &owned {
        Some(thread) => {
            section_caption(ui, palette, tr("library.in_drawer"));
            quantity_controls(
                ui,
                palette,
                &catalog_id,
                &code,
                rgb,
                thread.quantity,
                thread.almost_finished,
                actions,
            );
            let remove_label = tr("library.remove_from_drawer");
            if ui
                .add(theme::small_button(remove_label))
                .accessible_name(remove_label)
                .clicked()
            {
                actions.push(Action::RemoveFromDrawer {
                    catalog: catalog_id.clone(),
                    code: code.clone(),
                    rgb,
                });
            }
        }
        None => {
            let label = tr("library.add_to_drawer");
            if ui
                .add(
                    theme::button(label)
                        .min_size(Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT)),
                )
                .accessible_name(label)
                .clicked()
            {
                actions.push(Action::AddToDrawer {
                    catalog: catalog_id.clone(),
                    code: code.clone(),
                    name: name.clone(),
                    rgb,
                });
            }
        }
    }
    ui.add_space(14.0);
    section_caption(ui, palette, tr("library.equivalents"));
    let catalog_revision = library.catalogs_revision();
    let cached = state
        .equiv
        .as_ref()
        .is_some_and(|cache| cache.catalog_revision == catalog_revision && cache.hit == hit);
    if !cached {
        let rows = Arc::new(compute_equivalents(library, hit));
        state.equiv = Some(EquivCache {
            catalog_revision,
            hit,
            rows,
        });
    }
    let rows = state
        .equiv
        .as_ref()
        .map(|cache| Arc::clone(&cache.rows))
        .unwrap_or_default();
    if rows.is_empty() {
        widgets::muted_text(ui, palette, tr("library.equivalents_none"));
    }
    for row in rows.iter() {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
        let swatch = Rect::from_min_size(
            Pos2::new(rect.left(), rect.center().y - 11.0),
            Vec2::splat(22.0),
        );
        ui.painter()
            .rect_filled(swatch, CornerRadius::same(4), color_of(row.rgb));
        let brand_code = if row.code.is_empty() {
            row.brand.clone()
        } else {
            format!("{} {}", row.brand, row.code)
        };
        let clip = ui.painter().with_clip_rect(rect);
        clip.text(
            Pos2::new(swatch.right() + 8.0, rect.top() + 10.0),
            Align2::LEFT_CENTER,
            &brand_code,
            fonts::sans_medium(12.0),
            palette.ink,
        );
        clip.text(
            Pos2::new(swatch.right() + 8.0, rect.top() + 24.0),
            Align2::LEFT_CENTER,
            &row.name,
            FontId::new(11.0, FontFamily::Proportional),
            palette.ink2,
        );
        let (badge_color, fill) = match row.quality {
            Match::Equal => (palette.ok, palette.ok),
            Match::Near => (palette.ink2, palette.line2),
            Match::Far => (palette.warn, palette.warn),
        };
        let badge_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 32.0, rect.center().y),
            Vec2::new(58.0, 20.0),
        );
        ui.painter()
            .rect_filled(badge_rect, CornerRadius::same(10), palette.panel_solid);
        ui.painter().rect_stroke(
            badge_rect,
            CornerRadius::same(10),
            Stroke::new(1.0, fill),
            StrokeKind::Inside,
        );
        ui.painter().text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            match_key(row.quality),
            fonts::sans_medium(10.5),
            badge_color,
        );
        // The badge text is also an accessible label for tests and readers.
        let badge = ui.allocate_rect(badge_rect, Sense::hover());
        badge.widget_info(|| WidgetInfo::labeled(Role::Label, true, match_key(row.quality)));
    }
    widgets::muted_text(ui, palette, tr("library.equivalents_note"));
    ui.add_space(10.0);
    widgets::muted_text(ui, palette, tr("library.drawer_note"));
}

#[allow(clippy::too_many_arguments)]
fn quantity_controls(
    ui: &mut Ui,
    palette: &Palette,
    catalog: &str,
    code: &str,
    rgb: u32,
    quantity: u32,
    almost_finished: bool,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(tr("library.quantity")).color(palette.ink2));
        let minus_label = tr("library.qty_minus");
        if ui
            .add(theme::small_button("−"))
            .accessible_name(minus_label)
            .clicked()
            && quantity > 0
        {
            actions.push(Action::SetQuantity {
                catalog: catalog.to_owned(),
                code: code.to_owned(),
                rgb,
                quantity: quantity.saturating_sub(1),
            });
        }
        ui.label(
            RichText::new(quantity.to_string())
                .font(fonts::mono_medium(12.5))
                .color(palette.ink),
        );
        let plus_label = tr("library.qty_plus");
        if ui
            .add(theme::small_button("+"))
            .accessible_name(plus_label)
            .clicked()
        {
            actions.push(Action::SetQuantity {
                catalog: catalog.to_owned(),
                code: code.to_owned(),
                rgb,
                quantity: quantity.saturating_add(1),
            });
        }
    });
    let label = tr("library.almost_finished");
    if widgets::switch_row(ui, palette, label, almost_finished, true).clicked() {
        actions.push(Action::SetAlmost {
            catalog: catalog.to_owned(),
            code: code.to_owned(),
            rgb,
            value: !almost_finished,
        });
    }
}

fn drawer_panel(
    ui: &mut Ui,
    library: &Library,
    palette: &Palette,
    state: &mut State,
    selected_key: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let selected = selected_key.and_then(|key| library.owned().iter().find(|o| o.key() == key));
    if let Some(owned) = selected {
        section_caption(ui, palette, &owned.catalog);
        ui.label(
            RichText::new(if owned.name.is_empty() {
                owned.code.clone()
            } else {
                owned.name.clone()
            })
            .font(fonts::sans_medium(18.0))
            .color(palette.ink),
        );
        widgets::muted_text(
            ui,
            palette,
            &format!("{} · {}", owned.code, hex_text(owned.rgb)),
        );
        ui.add_space(8.0);
        quantity_controls(
            ui,
            palette,
            &owned.catalog,
            &owned.code,
            owned.rgb,
            owned.quantity,
            owned.almost_finished,
            actions,
        );
        let remove = tr("library.remove_from_drawer");
        if ui
            .add(theme::small_button(remove))
            .accessible_name(remove)
            .clicked()
        {
            actions.push(Action::RemoveFromDrawer {
                catalog: owned.catalog.clone(),
                code: owned.code.clone(),
                rgb: owned.rgb,
            });
        }
        ui.add_space(12.0);
    } else {
        widgets::muted_text(ui, palette, tr("library.drawer_empty"));
        ui.add_space(12.0);
    }
    ui.separator();
    section_caption(ui, palette, tr("library.shopping_list"));
    let items = library.shopping_list();
    if items.is_empty() {
        widgets::muted_text(ui, palette, tr("library.shopping_empty"));
    }
    for item in &items {
        ui.horizontal(|ui| {
            if item.almost_finished {
                ui.label(
                    RichText::new(tr("library.almost_finished"))
                        .font(fonts::sans_medium(10.5))
                        .color(palette.warn),
                );
            }
            ui.label(RichText::new(&item.text).color(palette.ink));
            if let Some(index) = item.manual_index {
                let remove = tr_args("library.shopping_remove_name", &[("text", &item.text)]);
                if ui
                    .add(theme::small_button("×"))
                    .accessible_name(remove)
                    .clicked()
                {
                    actions.push(Action::RemoveShopping(index));
                }
            }
        });
    }
    ui.add_space(6.0);
    let field_label = tr("library.shopping_field");
    let response = ui.add(
        egui::TextEdit::singleline(&mut state.shopping_input)
            .hint_text(field_label)
            .desired_width(ui.available_width()),
    );
    let response = response.accessible_name(field_label);
    let _ = response;
    ui.horizontal(|ui| {
        let add = tr("library.shopping_add");
        if ui
            .add(theme::small_button(add))
            .accessible_name(add)
            .clicked()
        {
            actions.push(Action::AddShopping);
        }
        let copy = tr("library.shopping_copy");
        if ui
            .add(theme::small_button(copy))
            .accessible_name(copy)
            .clicked()
        {
            actions.push(Action::CopyShopping);
        }
    });
}

fn designs_view(
    ui: &mut Ui,
    app: &RicuciApp,
    palette: &Palette,
    state: &mut State,
    actions: &mut Vec<Action>,
) {
    let library = &app.library;
    let machines = app.machines.machines();
    let machines_key = machines_signature(machines);
    if state.fits_all_key != machines_key {
        state.fits_all_key = machines_key.clone();
        state.fits_all.clear();
        state.fits = None;
    }
    egui::Panel::top("library_designs_toolbar")
        .frame(toolbar_frame(palette))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let hint = tr("library.search_designs");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut state.search)
                        .hint_text(hint)
                        .desired_width(280.0),
                );
                let response = response.accessible_name(hint);
                let _ = response;
                let selected_text = match state.format_filter {
                    None => tr("library.all_formats").to_owned(),
                    Some(format) => format_label(format),
                };
                let filter_label = tr("library.filter_format");
                ui.label(RichText::new(filter_label).color(palette.ink2));
                let combo = egui::ComboBox::from_id_salt("library_format_filter")
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.format_filter,
                            None,
                            tr("library.all_formats"),
                        );
                        ui.selectable_value(
                            &mut state.format_filter,
                            Some(DesignFormat::Native),
                            format_label(DesignFormat::Native),
                        );
                        for format in READABLE {
                            let value = DesignFormat::Machine(format);
                            ui.selectable_value(
                                &mut state.format_filter,
                                Some(value),
                                format_label(value),
                            );
                        }
                    });
                let _ = combo.response.accessible_name(filter_label.to_owned());
                ui.checkbox(&mut state.fits_only, tr("library.fits_machine"));
            });
        });

    egui::Panel::left("library_designs_left")
        .exact_size(LEFT_WIDTH)
        .resizable(false)
        .frame(side_frame(palette))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("library_folders")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_caption(ui, palette, tr("library.folders"));
                    let all_label = tr("library.all_folders");
                    if row_button(
                        ui,
                        palette,
                        all_label,
                        Some(&format::count(library.designs().len())),
                        None,
                        state.design_folder.is_none(),
                        all_label,
                    )
                    .clicked()
                    {
                        state.design_folder = None;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    for folder in library.folders() {
                        let count = library
                            .designs()
                            .iter()
                            .filter(|entry| entry.folder == *folder)
                            .count();
                        let label = folder_label(folder);
                        if row_button(
                            ui,
                            palette,
                            &label,
                            Some(&format::count(count)),
                            None,
                            state.design_folder.as_deref() == Some(folder.as_str()),
                            &label,
                        )
                        .clicked()
                        {
                            state.design_folder = Some(folder.clone());
                        }
                    }
                    if library.folders().is_empty() && !cfg!(target_arch = "wasm32") {
                        widgets::muted_text(ui, palette, tr("library.folders_empty"));
                    }
                    ui.add_space(8.0);
                    if library.is_scanning() {
                        let progress = library.scan_progress();
                        widgets::muted_text(
                            ui,
                            palette,
                            &tr_args(
                                "library.scan_progress",
                                &[
                                    ("scanned", &format::count(progress.scanned)),
                                    ("found", &format::count(progress.found)),
                                ],
                            ),
                        );
                    } else if library.scan_progress().truncated {
                        widgets::muted_text(
                            ui,
                            palette,
                            &tr_args(
                                "library.scan_truncated",
                                &[("limit", &format::count(MAX_SCAN_FILES))],
                            ),
                        );
                    }
                    ui.add_space(6.0);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let add = tr("library.add_folder");
                        if ui
                            .add(
                                theme::button(add).min_size(Vec2::new(
                                    ui.available_width(),
                                    theme::BUTTON_HEIGHT,
                                )),
                            )
                            .accessible_name(add)
                            .clicked()
                        {
                            actions.push(Action::PickFolder);
                        }
                        let refresh = tr("library.refresh");
                        if ui
                            .add(theme::small_button(refresh).min_size(Vec2::new(
                                ui.available_width(),
                                theme::SMALL_BUTTON_HEIGHT,
                            )))
                            .accessible_name(refresh)
                            .clicked()
                        {
                            actions.push(Action::Rescan);
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let add = tr("library.add_files");
                        if ui
                            .add(
                                theme::button(add).min_size(Vec2::new(
                                    ui.available_width(),
                                    theme::BUTTON_HEIGHT,
                                )),
                            )
                            .accessible_name(add)
                            .clicked()
                        {
                            actions.push(Action::PickDesigns);
                        }
                        widgets::muted_text(ui, palette, tr("library.browser_note"));
                    }
                });
        });

    // Which designs pass the search and filters.
    let query = state.search.trim().to_lowercase();
    let folder_filter = state.design_folder.clone();
    let format_filter = state.format_filter;
    let fits_only = state.fits_only;
    let mut shown: Vec<usize> = Vec::new();
    let mut total = 0usize;
    let mut fits_cache = std::mem::take(&mut state.fits_all);
    for (index, entry) in library.designs().iter().enumerate() {
        if let Some(folder) = &folder_filter
            && &entry.folder != folder
        {
            continue;
        }
        if let Some(format) = format_filter
            && entry.format != format
        {
            continue;
        }
        if !query.is_empty()
            && !entry.name.to_lowercase().contains(&query)
            && !entry.file_name.to_lowercase().contains(&query)
        {
            continue;
        }
        if fits_only && !design_fits_any(library, &entry.id, machines, &mut fits_cache) {
            continue;
        }
        total += 1;
        if shown.len() < DESIGN_LIMIT {
            shown.push(index);
        }
    }
    state.fits_all = fits_cache;
    if let Some(selected) = &state.selected_design
        && library.design(selected).is_none()
    {
        state.selected_design = None;
    }
    if state.selected_design.is_none()
        && let Some(index) = shown.first()
        && let Some(entry) = library.designs().get(*index)
    {
        state.selected_design = Some(entry.id.clone());
    }
    let selected_id = state.selected_design.clone();

    egui::Panel::right("library_designs_right")
        .exact_size(RIGHT_WIDTH)
        .resizable(false)
        .frame(side_frame(palette))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("library_design_detail")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let Some(entry) = selected_id.as_deref().and_then(|id| library.design(id))
                    else {
                        widgets::muted_text(ui, palette, tr("library.designs_empty"));
                        return;
                    };
                    let folder_text = if entry.folder.is_empty() {
                        tr("library.added_files").to_owned()
                    } else {
                        folder_label(&entry.folder)
                    };
                    section_caption(ui, palette, &folder_text);
                    ui.label(
                        RichText::new(&entry.name)
                            .font(fonts::sans_medium(20.0))
                            .color(palette.ink),
                    );
                    ui.add_space(8.0);
                    detail_row(ui, palette, tr("library.detail_size"), &entry.size_text());
                    detail_row(
                        ui,
                        palette,
                        tr("library.detail_stitches"),
                        &format::count(entry.stitches),
                    );
                    detail_row(
                        ui,
                        palette,
                        tr("library.detail_colors"),
                        &format::count(entry.colors.len()),
                    );
                    detail_row(
                        ui,
                        palette,
                        tr("library.detail_file"),
                        &format_label(entry.format),
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for rgb in &entry.colors {
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(3), color_of(*rgb));
                        }
                    });
                    ui.add_space(12.0);
                    section_caption(ui, palette, tr("library.detail_machines"));
                    let design_revision = library.design_revision();
                    let cache_ok = state.fits.as_ref().is_some_and(|cache| {
                        cache.design_revision == design_revision
                            && cache.design_id == entry.id
                            && cache.machines_key == machines_key
                    });
                    if !cache_ok {
                        let rows = compute_machine_fits(library, &entry.id, machines);
                        state.fits = Some(FitsCache {
                            design_revision,
                            design_id: entry.id.clone(),
                            machines_key: machines_key.clone(),
                            rows,
                        });
                    }
                    let rows = state
                        .fits
                        .as_ref()
                        .map(|cache| Arc::clone(&cache.rows))
                        .unwrap_or_default();
                    if machines.is_empty() {
                        widgets::muted_text(ui, palette, tr("library.detail_no_machines"));
                    }
                    for row in rows.iter() {
                        let (rect, row_response) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 24.0),
                            Sense::hover(),
                        );
                        let color = if row.fits { palette.ok } else { palette.warn };
                        ui.painter().circle_filled(
                            Pos2::new(rect.left() + 5.0, rect.center().y),
                            4.0,
                            color,
                        );
                        let note = if row.fits {
                            tr("library.machine_fits")
                        } else {
                            tr("library.machine_reduce")
                        };
                        let clip = ui.painter().with_clip_rect(rect);
                        clip.text(
                            Pos2::new(rect.left() + 16.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &row.name,
                            FontId::new(12.5, FontFamily::Proportional),
                            palette.ink,
                        );
                        clip.text(
                            Pos2::new(rect.right() - 2.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            note,
                            fonts::mono_medium(10.5),
                            palette.ink2,
                        );
                        let accessible = format!("{} · {}", row.name, note);
                        row_response
                            .widget_info(|| WidgetInfo::labeled(Role::Label, true, &accessible));
                        let _ = row_response.accessible_name(accessible);
                    }
                    ui.add_space(14.0);
                    #[cfg(target_arch = "wasm32")]
                    {
                        let remove = tr("library.remove_design");
                        if ui
                            .add(theme::small_button(remove))
                            .accessible_name(remove)
                            .clicked()
                        {
                            actions.push(Action::RemoveDesign(entry.id.clone()));
                        }
                        ui.add_space(6.0);
                    }
                    let convert = tr("library.convert");
                    if ui
                        .add(
                            theme::button(convert)
                                .min_size(Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT)),
                        )
                        .accessible_name(convert)
                        .clicked()
                    {
                        actions.push(Action::Convert);
                    }
                    ui.add_space(6.0);
                    let open = tr("library.open");
                    if ui
                        .add(
                            primary_button(palette, open)
                                .min_size(Vec2::new(ui.available_width(), theme::BUTTON_HEIGHT)),
                        )
                        .accessible_name(open)
                        .clicked()
                    {
                        actions.push(Action::OpenDesign(entry.id.clone()));
                    }
                });
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.bg))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("library_designs_grid")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(8.0);
                    widgets::muted_text(
                        ui,
                        palette,
                        &tr_args(
                            "library.designs_count",
                            &[
                                ("shown", &format::count(shown.len())),
                                ("total", &format::count(total)),
                            ],
                        ),
                    );
                    if shown.is_empty() {
                        widgets::muted_text(ui, palette, tr("library.designs_empty"));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                        for index in &shown {
                            let Some(entry) = library.designs().get(*index) else {
                                continue;
                            };
                            let label = design_item_label(entry);
                            let selected = selected_id.as_deref() == Some(entry.id.as_str());
                            if design_card(ui, palette, state, entry, selected, &label).clicked() {
                                actions.push(Action::SelectDesign(entry.id.clone()));
                            }
                        }
                    });
                });
        });
}

fn design_card(
    ui: &mut Ui,
    palette: &Palette,
    state: &mut State,
    entry: &DesignEntry,
    selected: bool,
    accessible: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(176.0, 192.0), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), palette.panel);
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(
            if selected { 1.6 } else { 1.0 },
            if selected { palette.ink } else { palette.line },
        ),
        StrokeKind::Inside,
    );
    if response.hovered() && !selected {
        painter.rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(1.0, palette.ink3),
            StrokeKind::Inside,
        );
    }
    let inner = rect.shrink(10.0);
    let thumb_rect = Rect::from_min_size(inner.min, Vec2::new(inner.width(), 112.0));
    painter.rect_filled(thumb_rect, CornerRadius::same(9), palette.bg2);
    let texture = if let Some(texture) = state.textures.get(&entry.id) {
        Some(texture.clone())
    } else if let Some(thumb) = &entry.thumbnail {
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [usize::from(thumb.width), usize::from(thumb.height)],
            &thumb.rgba,
        );
        let texture = ui.ctx().load_texture(
            format!("library-thumb-{}", entry.id),
            image,
            TextureOptions::NEAREST,
        );
        state.textures.insert(entry.id.clone(), texture.clone());
        Some(texture)
    } else {
        None
    };
    if let Some(texture) = texture {
        let side = (thumb_rect.width().min(thumb_rect.height()) - 12.0).max(16.0);
        let image_rect = Rect::from_center_size(thumb_rect.center(), Vec2::splat(side));
        ui.painter().image(
            texture.id(),
            image_rect,
            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    let clip = painter.with_clip_rect(inner);
    let mut name_job = egui::text::LayoutJob::simple_singleline(
        entry.name.clone(),
        fonts::sans_medium(13.0),
        palette.ink,
    );
    name_job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(name_job));
    clip.galley(
        Pos2::new(inner.left(), thumb_rect.bottom() + 8.0),
        galley,
        palette.ink,
    );
    clip.text(
        Pos2::new(inner.left(), rect.bottom() - 16.0),
        Align2::LEFT_CENTER,
        entry.size_text(),
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    let format_text = format_label(entry.format);
    let badge_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 30.0, rect.bottom() - 16.0),
        Vec2::new(36.0, 18.0),
    );
    painter.rect_filled(badge_rect, CornerRadius::same(6), palette.panel_solid);
    painter.rect_stroke(
        badge_rect,
        CornerRadius::same(6),
        Stroke::new(1.0, palette.line2),
        StrokeKind::Inside,
    );
    painter.text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        format_text,
        fonts::mono_medium(9.5),
        palette.ink2,
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Inside,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, accessible));
    response
}
