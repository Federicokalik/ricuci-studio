// SPDX-License-Identifier: AGPL-3.0-or-later

//! First start (mockup PrimoAvvio.dc.html): machine, level, look, folder of
//! the designs (ADR 0025, points 3–4). Slice U1.
//!
//! Four numbered steps (machine, level, look, folder) followed by the «Fine»
//! summary. Every step can be skipped: «Salta» saves only `first_start_done`
//! and opens the Home. Choices are previewed through an in-memory copy of the
//! settings and saved to the real store only by «Inizia a ricamare».

use std::sync::{Arc, Mutex};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Pos2,
    Rect, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use ricuci_doc::{Document, HoopSize};
use ricuci_formats::machine_models::{MACHINE_MODELS, MachineModel, ModelStatus};

use crate::app::RicuciApp;
use crate::editor::{Mode, PanelStyle};
use crate::files;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::machines::MachineProfile;
use crate::pages::Page;
use crate::settings::{ACCENTS, Settings, SettingsError, SettingsStore, ThemeChoice};
#[cfg(not(target_arch = "wasm32"))]
use crate::settings::{MAX_FOLDER_BYTES, MAX_LIBRARY_FOLDERS};
use crate::theme::{self, DARK, LIGHT, Palette};

/// Index of the summary step («Fine»).
const SUMMARY_STEP: usize = 4;
/// Number of numbered steps.
const NUMBERED_STEPS: usize = 4;
/// Width of the left navigation, points.
const NAV_WIDTH: f32 = 280.0;
/// Height of the footer, points.
const FOOTER_HEIGHT: f32 = 68.0;
/// Maximum height of the model list, points.
const MODELS_MAX_HEIGHT: f32 = 280.0;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_first_start_state")
}

/// What the page remembers between frames.
#[derive(Clone)]
struct State {
    last_frame: u64,
    step: usize,
    brand: Option<&'static str>,
    query: String,
    model: Option<&'static str>,
    draft: Settings,
    /// The real settings store while the preview copy lives in `app.settings`.
    real: Arc<Mutex<Option<SettingsStore>>>,
    error: Option<String>,
    /// Give the search field focus when the machine step opens.
    focus_search: bool,
}

impl State {
    fn new(settings: Settings, real: SettingsStore) -> Self {
        Self {
            last_frame: 0,
            step: 0,
            brand: brands().first().copied(),
            query: String::new(),
            model: None,
            draft: settings,
            real: Arc::new(Mutex::new(Some(real))),
            error: None,
            focus_search: true,
        }
    }
}

fn lock_real(
    real: &Mutex<Option<SettingsStore>>,
) -> std::sync::MutexGuard<'_, Option<SettingsStore>> {
    match real.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    }
}

/// Takes the real store out and leaves a session copy of the draft in place.
fn begin_preview(app: &mut RicuciApp) -> State {
    let draft = app.settings.current().clone();
    let preview = SettingsStore::session(draft.clone());
    let real = std::mem::replace(&mut app.settings, preview);
    State::new(draft, real)
}

/// The brands of the checked models, most models first (ties keep the order
/// of the generated table).
fn brands() -> &'static [&'static str] {
    static BRANDS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    BRANDS.get_or_init(|| {
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        for model in MACHINE_MODELS {
            if let Some((_, count)) = counts.iter_mut().find(|(brand, _)| *brand == model.brand) {
                *count += 1;
            } else {
                counts.push((model.brand, 1));
            }
        }
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        counts.into_iter().map(|(brand, _)| brand).collect()
    })
}

fn selected_model(id: Option<&'static str>) -> Option<&'static MachineModel> {
    let id = id?;
    MACHINE_MODELS.iter().find(|model| model.id == id)
}

fn color_of(rgb: u32) -> Color32 {
    Color32::from_rgb(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

fn accent_name(index: usize) -> &'static str {
    match index {
        0 => tr("first_start.accent_red"),
        1 => tr("first_start.accent_blue"),
        2 => tr("first_start.accent_green"),
        3 => tr("first_start.accent_violet"),
        _ => tr("first_start.accent_amber"),
    }
}

fn theme_label(theme: ThemeChoice) -> &'static str {
    match theme {
        ThemeChoice::System => tr("first_start.theme_system"),
        ThemeChoice::Light => tr("first_start.theme_light"),
        ThemeChoice::Dark => tr("first_start.theme_dark"),
    }
}

fn panel_label(panels: PanelStyle) -> &'static str {
    match panels {
        PanelStyle::Docked => tr("first_start.panels_docked"),
        PanelStyle::Floating => tr("first_start.panels_floating"),
    }
}

fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Simple => tr("header.mode_simple"),
        Mode::Expert => tr("header.mode_expert"),
    }
}

fn hoop_size_text(width_mm: f64, height_mm: f64) -> String {
    tr_args(
        "machines.hoop_size",
        &[
            ("width", &format::length(width_mm)),
            ("height", &format::length(height_mm)),
        ],
    )
}

fn model_meta(model: &MachineModel) -> String {
    let format_label = files::format_label(model.format);
    let hoop = model.largest_hoop().map_or_else(
        || tr("first_start.none").to_owned(),
        |h| hoop_size_text(f64::from(h.width) / 10.0, f64::from(h.height) / 10.0),
    );
    tr_args(
        "first_start.model_meta",
        &[("format", &format_label), ("hoop", &hoop)],
    )
}

fn privacy_text() -> &'static str {
    #[cfg(target_arch = "wasm32")]
    {
        tr("first_start.privacy_browser")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        tr("first_start.privacy_desktop")
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn add_folder(folders: &mut Vec<String>, path: &std::path::Path) {
    let text = path.to_string_lossy().into_owned();
    if text.trim().is_empty() || text.len() > MAX_FOLDER_BYTES || text.chars().any(char::is_control)
    {
        return;
    }
    folders.retain(|folder| folder != &text);
    if folders.len() >= MAX_LIBRARY_FOLDERS {
        folders.remove(0);
    }
    folders.push(text);
}

/// What the page asked for in this frame.
enum Action {
    PickBrand(&'static str),
    PickModel(&'static str),
    NoMachine,
    Back,
    Next,
    Skip,
    Finish,
    PickMode(Mode),
    PickTheme(ThemeChoice),
    PickPanels(PanelStyle),
    PickAccent(u32),
    #[cfg(not(target_arch = "wasm32"))]
    PickFolder,
}

/// Shows the page.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let id = state_id();
    app.machines.ensure_loaded();

    let mut state = match ctx.data(|data| data.get_temp::<State>(id)) {
        Some(state) if state.last_frame != 0 && frame <= state.last_frame.saturating_add(1) => {
            state
        }
        Some(state) => {
            // The page was left some other way: put the real settings back.
            if let Some(real) = lock_real(&state.real).take() {
                app.settings = real;
            }
            begin_preview(app)
        }
        None => begin_preview(app),
    };
    state.last_frame = frame;

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = app.picked_folder.take() {
        add_folder(&mut state.draft.library_folders, &path);
        state.error = None;
    }

    // Preview the choices on the interface with the in-memory copy.
    app.settings = SettingsStore::session(state.draft.clone());
    app.apply_settings(&ctx);

    let mut actions = Vec::new();
    draw_page(ui, palette, &mut state, &mut actions);

    let mut changed = false;
    let mut left = false;
    for action in actions {
        if !matches!(action, Action::Finish | Action::Skip) {
            state.error = None;
        }
        match action {
            Action::PickBrand(brand) => {
                // The model list is right under the chips: typing can go on.
                state.focus_search = true;
                if state.brand != Some(brand) {
                    state.brand = Some(brand);
                    state.model = None;
                    changed = true;
                }
            }
            Action::PickModel(model) => {
                state.model = Some(model);
                changed = true;
            }
            Action::NoMachine => {
                state.model = None;
                state.step = (state.step + 1).min(SUMMARY_STEP);
                state.focus_search = false;
                changed = true;
            }
            Action::Back => {
                state.step = state.step.saturating_sub(1);
                state.focus_search = state.step == 0;
                changed = true;
            }
            Action::Next => {
                state.step = (state.step + 1).min(SUMMARY_STEP);
                state.focus_search = state.step == 0;
                changed = true;
            }
            Action::PickMode(mode) => {
                state.draft.mode = mode;
                changed = true;
            }
            Action::PickTheme(theme) => {
                state.draft.theme = theme;
                changed = true;
            }
            Action::PickPanels(panels) => {
                state.draft.panels = panels;
                changed = true;
            }
            Action::PickAccent(accent) => {
                state.draft.accent = accent;
                changed = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::PickFolder => {
                app.pick_folder(&ctx);
            }
            Action::Skip => {
                if skip(app, &ctx, &mut state) {
                    left = true;
                    break;
                }
            }
            Action::Finish => {
                if finish(app, &ctx, &mut state) {
                    left = true;
                    break;
                }
            }
        }
    }

    if left {
        ctx.data_mut(|data| data.remove::<State>(id));
        return;
    }
    if changed {
        app.settings = SettingsStore::session(state.draft.clone());
        app.apply_settings(&ctx);
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

fn fail(ctx: &egui::Context, state: &mut State, text: String) -> bool {
    state.error = Some(text);
    ctx.request_repaint();
    false
}

/// «Salta»: only `first_start_done`, nothing else changes, then the Home.
fn skip(app: &mut RicuciApp, ctx: &egui::Context, state: &mut State) -> bool {
    let mut guard = lock_real(&state.real);
    let result = match guard.as_mut() {
        Some(real) => real.update(|s| s.first_start_done = true),
        None => Err(SettingsError::Write),
    };
    match result {
        Ok(()) => {
            if let Some(real) = guard.take() {
                app.settings = real;
                app.apply_settings(ctx);
            }
            drop(guard);
            app.open_page(Page::Home);
            true
        }
        Err(_) => {
            drop(guard);
            fail(ctx, state, tr("first_start.error_settings").to_owned())
        }
    }
}

/// «Inizia a ricamare»: machine of the chosen model, settings, new design.
fn finish(app: &mut RicuciApp, ctx: &egui::Context, state: &mut State) -> bool {
    let model = selected_model(state.model);
    if let Some(model) = model {
        let id = app.machines.new_id();
        let Some(profile) = MachineProfile::from_model(id, model) else {
            return fail(ctx, state, tr("first_start.error_model").to_owned());
        };
        if app.machines.upsert(profile).is_err() {
            return fail(ctx, state, tr("first_start.error_machine").to_owned());
        }
        app.machines.set_current(id);
    }

    let mut guard = lock_real(&state.real);
    let result = match guard.as_mut() {
        Some(real) => {
            let draft = &state.draft;
            real.update(|s| {
                s.first_start_done = true;
                s.mode = draft.mode;
                s.theme = draft.theme;
                s.panels = draft.panels;
                s.accent = draft.accent;
                s.library_folders.clone_from(&draft.library_folders);
            })
        }
        None => Err(SettingsError::Write),
    };
    match result {
        Ok(()) => {
            if let Some(real) = guard.take() {
                app.settings = real;
                app.apply_settings(ctx);
            }
            drop(guard);
            let hoop = model.and_then(MachineModel::largest_hoop).map_or_else(
                || Document::new().hoop,
                |hoop| HoopSize {
                    width_mm: f64::from(hoop.width) / 10.0,
                    height_mm: f64::from(hoop.height) / 10.0,
                    name: Some(hoop.name.to_owned()),
                    declared: true,
                },
            );
            app.request_new_in_hoop(ctx, hoop);
            true
        }
        Err(_) => {
            drop(guard);
            fail(ctx, state, tr("first_start.error_settings").to_owned())
        }
    }
}

fn draw_page(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    ui.painter().rect_filled(
        Rect::from_min_size(Pos2::ZERO, ui.available_size()),
        CornerRadius::ZERO,
        palette.bg,
    );

    egui::Panel::left("first_start_nav")
        .exact_size(NAV_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.bg2)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(24, 28)),
        )
        .show(ui, |ui| {
            ui.set_width((NAV_WIDTH - 48.0).max(40.0));
            ui.add(
                egui::Label::new(
                    RichText::new(tr("app.title"))
                        .font(fonts::sans_medium(16.0))
                        .color(palette.ink),
                )
                .selectable(false),
            );
            ui.add_space(22.0);
            let steps = [
                tr("first_start.step_machine"),
                tr("first_start.step_level"),
                tr("first_start.step_look"),
                tr("first_start.step_folder"),
            ];
            for (index, label) in steps.iter().enumerate() {
                step_row(ui, palette, index, state.step, label);
            }
        });

    egui::Panel::bottom("first_start_footer")
        .exact_size(FOOTER_HEIGHT)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel_solid)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(40, 14)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if state.step > 0 {
                    let label = tr("first_start.back");
                    if ui
                        .add(theme::button(label))
                        .accessible_name(label)
                        .clicked()
                    {
                        actions.push(Action::Back);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let next_label = if state.step == SUMMARY_STEP {
                        tr("first_start.finish")
                    } else {
                        tr("first_start.next")
                    };
                    if ui
                        .add(primary_button(palette, next_label))
                        .accessible_name(next_label)
                        .clicked()
                    {
                        actions.push(if state.step == SUMMARY_STEP {
                            Action::Finish
                        } else {
                            Action::Next
                        });
                    }
                    let skip_label = tr("first_start.skip");
                    if ui
                        .add(ghost_button(palette, skip_label))
                        .accessible_name(skip_label)
                        .clicked()
                    {
                        actions.push(Action::Skip);
                    }
                });
            });
        });

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.panel_solid))
        .show(ui, |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(40.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(privacy_text())
                            .font(fonts::mono_medium(10.5))
                            .color(palette.ink2),
                    )
                    .selectable(false),
                );
            });
            ui.add_space(8.0);
            ScrollArea::vertical()
                .id_salt("first_start_body")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_space(40.0);
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 40.0).max(320.0));
                            if let Some(error) = state.error.clone() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(error)
                                            .font(fonts::sans_medium(12.5))
                                            .color(palette.err),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(10.0);
                            }
                            match state.step {
                                0 => draw_machine(ui, palette, state, actions),
                                1 => draw_level(ui, palette, state, actions),
                                2 => draw_look(ui, palette, state, actions),
                                3 => draw_folder(ui, palette, state, actions),
                                _ => draw_summary(ui, palette, state),
                            }
                            ui.add_space(24.0);
                        });
                    });
                });
        });
}

fn step_row(ui: &mut Ui, palette: &Palette, index: usize, current: usize, label: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 6.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(42.0, 32.0), Sense::hover());
        let center = Pos2::new(rect.left() + 11.0, rect.center().y);
        let done = index < current || current == SUMMARY_STEP;
        let active = index == current;
        let fill = if done {
            palette.ok
        } else if active {
            palette.ink
        } else {
            palette.line2
        };
        ui.painter().circle_filled(center, 11.0, fill);
        if done {
            let stroke = Stroke::new(1.8, palette.panel_solid);
            ui.painter().line_segment(
                [
                    Pos2::new(center.x - 4.5, center.y),
                    Pos2::new(center.x - 1.0, center.y + 3.8),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    Pos2::new(center.x - 1.0, center.y + 3.8),
                    Pos2::new(center.x + 5.0, center.y - 3.6),
                ],
                stroke,
            );
        } else {
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                format!("{}", index + 1),
                fonts::mono_medium(10.5),
                if active {
                    palette.panel_solid
                } else {
                    palette.ink2
                },
            );
        }
        ui.add(
            egui::Label::new(
                RichText::new(label)
                    .font(if active {
                        fonts::sans_medium(13.5)
                    } else {
                        FontId::new(13.5, FontFamily::Proportional)
                    })
                    .color(if active { palette.ink } else { palette.ink2 }),
            )
            .selectable(false),
        );
    });
}

fn heading(ui: &mut Ui, palette: &Palette, caption: &str, title: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(caption)
                .font(fonts::mono_medium(10.5))
                .color(palette.ink2),
        )
        .selectable(false),
    );
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            RichText::new(title)
                .font(fonts::sans_medium(28.0))
                .color(palette.ink),
        )
        .selectable(false),
    );
    ui.add_space(16.0);
}

fn section_label(ui: &mut Ui, palette: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(fonts::mono_medium(10.5))
                .color(palette.ink2),
        )
        .selectable(false),
    );
}

fn primary_button(palette: &Palette, label: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_owned())
            .font(fonts::sans_medium(13.0))
            .color(palette.panel),
    )
    .fill(palette.ink)
    .min_size(Vec2::new(0.0, 40.0))
    .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
}

fn ghost_button(palette: &Palette, label: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_owned())
            .font(fonts::sans_medium(13.0))
            .color(palette.ink),
    )
    .fill(Color32::TRANSPARENT)
    .stroke(Stroke::NONE)
    .min_size(Vec2::new(0.0, 40.0))
    .corner_radius(CornerRadius::same(theme::BUTTON_RADIUS))
}

fn draw_machine(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    heading(
        ui,
        palette,
        &tr_args(
            "first_start.caption_step",
            &[("n", "1"), ("total", &NUMBERED_STEPS.to_string())],
        ),
        tr("first_start.title_machine"),
    );

    section_label(ui, palette, tr("first_start.step_machine"));
    ui.add_space(6.0);
    let selected_brand = state.brand;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        for &brand in brands() {
            let selected = selected_brand == Some(brand);
            let response = ui
                .add(
                    egui::Button::new(
                        RichText::new(brand)
                            .font(fonts::sans_medium(12.5))
                            .color(if selected { palette.ink } else { palette.ink2 }),
                    )
                    .selected(selected)
                    .fill(if selected { palette.sel } else { palette.panel })
                    .min_size(Vec2::new(0.0, 34.0))
                    .corner_radius(CornerRadius::same(9)),
                )
                .accessible_name(brand);
            if response.clicked() {
                actions.push(Action::PickBrand(brand));
            }
        }
    });
    ui.add_space(12.0);

    let search_label = tr("first_start.search");
    let field = egui::TextEdit::singleline(&mut state.query)
        .id(egui::Id::unique("first_start_search"))
        .font(FontId::new(13.0, FontFamily::Proportional))
        .text_color(palette.ink)
        .hint_text(RichText::new(search_label).color(palette.ink3))
        .margin(Margin::symmetric(10, 7))
        .desired_width(380.0);
    let search_response = ui.add(field).accessible_name(search_label);
    if state.focus_search {
        search_response.request_focus();
        state.focus_search = false;
    }
    ui.add_space(8.0);

    let query = state.query.trim().to_lowercase();
    let models: Vec<&'static MachineModel> = MACHINE_MODELS
        .iter()
        .filter(|model| selected_brand.is_none_or(|brand| model.brand == brand))
        .filter(|model| query.is_empty() || model.label.to_lowercase().contains(&query))
        .collect();

    // Inside the scrolling body the list would shrink to egui's smallest
    // scrolled height (live run of P9): it keeps its own height.
    ScrollArea::vertical()
        .id_salt("first_start_models")
        .max_height(MODELS_MAX_HEIGHT)
        .min_scrolled_height(MODELS_MAX_HEIGHT)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if models.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("first_start.no_results"))
                            .font(FontId::new(12.5, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
                return;
            }
            for model in models {
                let selected = state.model == Some(model.id);
                let response = model_row(ui, palette, model, selected);
                if response.clicked() {
                    actions.push(Action::PickModel(model.id));
                }
            }
        });

    if let Some(model) = selected_model(state.model) {
        ui.add_space(12.0);
        let largest = model.largest_hoop();
        Frame::NONE
            .fill(palette.bg2)
            .stroke(Stroke::new(1.0, palette.line))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 32.0).max(120.0));
                ui.add(
                    egui::Label::new(
                        RichText::new(tr_args(
                            "first_start.largest_hoop",
                            &[("brand", model.brand)],
                        ))
                        .font(fonts::sans_medium(14.0))
                        .color(palette.ink),
                    )
                    .selectable(false),
                );
                if let Some(hoop) = largest {
                    let size =
                        hoop_size_text(f64::from(hoop.width) / 10.0, f64::from(hoop.height) / 10.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr_args(
                                "first_start.hoop_value",
                                &[("size", &size), ("name", hoop.name)],
                            ))
                            .font(FontId::new(12.0, FontFamily::Monospace))
                            .color(palette.ink2),
                        )
                        .wrap(),
                    );
                }
            });
    }

    ui.add_space(12.0);
    let no_machine = tr("first_start.no_machine");
    if ui
        .add(theme::button(no_machine))
        .accessible_name(no_machine)
        .clicked()
    {
        actions.push(Action::NoMachine);
    }
}

fn model_row(
    ui: &mut Ui,
    palette: &Palette,
    model: &'static MachineModel,
    selected: bool,
) -> egui::Response {
    let width = ui.available_width().max(160.0);
    let note = model.status != ModelStatus::Confirmed;
    let height = if note { 54.0 } else { 42.0 };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let radius = CornerRadius::same(10);
    let fill = if selected {
        palette.sel
    } else if response.hovered() {
        palette.bg2
    } else {
        palette.panel
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        if selected {
            Stroke::new(1.5, palette.acc)
        } else {
            Stroke::new(1.0, palette.line)
        },
        StrokeKind::Inside,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    let left = rect.left() + 12.0;
    let label_y = if note {
        rect.top() + 18.0
    } else {
        rect.center().y
    };
    ui.painter().text(
        Pos2::new(left, label_y),
        Align2::LEFT_CENTER,
        model.label,
        fonts::sans_medium(13.5),
        palette.ink,
    );
    if note {
        let note_text = tr("first_start.one_source");
        ui.painter().text(
            Pos2::new(left, rect.top() + 38.0),
            Align2::LEFT_CENTER,
            note_text,
            FontId::new(11.0, FontFamily::Proportional),
            palette.warn,
        );
        let note_rect = Rect::from_min_max(
            Pos2::new(left, rect.top() + 28.0),
            Pos2::new(left + 220.0, rect.bottom() - 2.0),
        );
        let note_response = ui.interact(
            note_rect,
            ui.scope_id().with(("first_start_model_note", model.id)),
            Sense::hover(),
        );
        note_response.widget_info(|| WidgetInfo::labeled(Role::Label, true, note_text));
    }
    let meta = model_meta(model);
    let right = if selected {
        rect.right() - 32.0
    } else {
        rect.right() - 12.0
    };
    ui.painter().text(
        Pos2::new(right, label_y),
        Align2::RIGHT_CENTER,
        meta,
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    if selected {
        let center = Pos2::new(rect.right() - 17.0, label_y);
        let stroke = Stroke::new(1.8, palette.ink);
        ui.painter().line_segment(
            [
                Pos2::new(center.x - 4.0, center.y),
                Pos2::new(center.x - 1.0, center.y + 3.4),
            ],
            stroke,
        );
        ui.painter().line_segment(
            [
                Pos2::new(center.x - 1.0, center.y + 3.4),
                Pos2::new(center.x + 4.5, center.y - 3.2),
            ],
            stroke,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, model.label));
    response.accessible_name(model.label)
}

fn draw_level(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    heading(
        ui,
        palette,
        &tr_args(
            "first_start.caption_step",
            &[("n", "2"), ("total", &NUMBERED_STEPS.to_string())],
        ),
        tr("first_start.title_level"),
    );
    let width = ((ui.available_width() - 14.0) / 2.0).max(180.0);
    let simple = tr("header.mode_simple");
    let expert = tr("header.mode_expert");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let response = option_card(
            ui,
            palette,
            width,
            150.0,
            simple,
            tr("first_start.level_simple_desc"),
            state.draft.mode == Mode::Simple,
        );
        if response.clicked() {
            actions.push(Action::PickMode(Mode::Simple));
        }
        let response = option_card(
            ui,
            palette,
            width,
            150.0,
            expert,
            tr("first_start.level_expert_desc"),
            state.draft.mode == Mode::Expert,
        );
        if response.clicked() {
            actions.push(Action::PickMode(Mode::Expert));
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn option_card(
    ui: &mut Ui,
    palette: &Palette,
    width: f32,
    height: f32,
    title: &str,
    description: &str,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let radius = CornerRadius::same(theme::CARD_RADIUS);
    let fill = if selected {
        palette.sel
    } else if response.hovered() {
        palette.bg2
    } else {
        palette.panel
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        if selected {
            Stroke::new(1.5, palette.ink)
        } else {
            Stroke::new(1.0, palette.line)
        },
        StrokeKind::Inside,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    let inner = rect.shrink(16.0);
    ui.painter().text(
        Pos2::new(inner.left(), inner.top() + 8.0),
        Align2::LEFT_CENTER,
        title,
        fonts::sans_medium(16.0),
        palette.ink,
    );
    let galley = ui.painter().layout(
        description.to_owned(),
        FontId::new(12.5, FontFamily::Proportional),
        palette.ink2,
        inner.width(),
    );
    ui.painter().galley(
        Pos2::new(inner.left(), inner.top() + 26.0),
        galley,
        palette.ink2,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, title));
    response.accessible_name(title.to_owned())
}

fn draw_look(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    heading(
        ui,
        palette,
        &tr_args(
            "first_start.caption_step",
            &[("n", "3"), ("total", &NUMBERED_STEPS.to_string())],
        ),
        tr("first_start.title_look"),
    );

    section_label(ui, palette, tr("first_start.label_theme"));
    ui.add_space(6.0);
    let width = ((ui.available_width() - 20.0) / 3.0).max(120.0);
    let themes = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        for choice in themes {
            let response = theme_card(ui, palette, width, choice, state.draft.theme == choice);
            if response.clicked() {
                actions.push(Action::PickTheme(choice));
            }
        }
    });

    ui.add_space(16.0);
    section_label(ui, palette, tr("first_start.label_panels"));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for panels in [PanelStyle::Docked, PanelStyle::Floating] {
            let label = panel_label(panels);
            let selected = state.draft.panels == panels;
            let response = ui
                .add(
                    egui::Button::new(
                        RichText::new(label)
                            .font(FontId::new(12.5, FontFamily::Proportional))
                            .color(if selected { palette.ink } else { palette.ink2 }),
                    )
                    .selected(selected)
                    .fill(if selected { palette.sel } else { palette.panel })
                    .min_size(Vec2::new(150.0, 34.0))
                    .corner_radius(CornerRadius::same(8)),
                )
                .accessible_name(label);
            if response.clicked() {
                actions.push(Action::PickPanels(panels));
            }
        }
    });

    ui.add_space(16.0);
    section_label(ui, palette, tr("first_start.label_accent"));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (index, &accent) in ACCENTS.iter().enumerate() {
            let selected = state.draft.accent == accent;
            let name = accent_name(index);
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
            let center = rect.center();
            if selected {
                ui.painter()
                    .circle_stroke(center, 18.0, Stroke::new(2.0, palette.ink));
            } else if response.hovered() {
                ui.painter()
                    .circle_stroke(center, 18.0, Stroke::new(1.0, palette.ink3));
            }
            ui.painter().circle_filled(center, 13.5, color_of(accent));
            if response.has_focus() {
                ui.painter().circle_stroke(
                    center,
                    20.0,
                    Stroke::new(theme::FOCUS_WIDTH, palette.acc),
                );
            }
            response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
            let response = response.accessible_name(name.to_owned());
            if response.clicked() {
                actions.push(Action::PickAccent(accent));
            }
        }
    });
}

fn theme_card(
    ui: &mut Ui,
    palette: &Palette,
    width: f32,
    choice: ThemeChoice,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 104.0), Sense::click());
    let radius = CornerRadius::same(12);
    let fill = if selected {
        palette.sel
    } else if response.hovered() {
        palette.bg2
    } else {
        palette.panel
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        if selected {
            Stroke::new(1.5, palette.ink)
        } else {
            Stroke::new(1.0, palette.line)
        },
        StrokeKind::Inside,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    let preview = Rect::from_min_size(
        Pos2::new(rect.left() + 10.0, rect.top() + 10.0),
        Vec2::new((rect.width() - 20.0).max(20.0), 56.0),
    );
    match choice {
        ThemeChoice::Light => {
            ui.painter()
                .rect_filled(preview, CornerRadius::same(8), LIGHT.bg);
            ui.painter().rect_stroke(
                preview,
                CornerRadius::same(8),
                Stroke::new(1.0, palette.line),
                StrokeKind::Inside,
            );
        }
        ThemeChoice::Dark => {
            ui.painter()
                .rect_filled(preview, CornerRadius::same(8), DARK.bg);
            ui.painter().rect_stroke(
                preview,
                CornerRadius::same(8),
                Stroke::new(1.0, palette.line),
                StrokeKind::Inside,
            );
        }
        ThemeChoice::System => {
            let half =
                Rect::from_min_max(preview.min, Pos2::new(preview.center().x, preview.max.y));
            let rest =
                Rect::from_min_max(Pos2::new(preview.center().x, preview.min.y), preview.max);
            ui.painter().rect_filled(
                half,
                CornerRadius {
                    nw: 8,
                    sw: 8,
                    ne: 0,
                    se: 0,
                },
                LIGHT.bg,
            );
            ui.painter().rect_filled(
                rest,
                CornerRadius {
                    nw: 0,
                    sw: 0,
                    ne: 8,
                    se: 8,
                },
                DARK.bg,
            );
            ui.painter().rect_stroke(
                preview,
                CornerRadius::same(8),
                Stroke::new(1.0, palette.line),
                StrokeKind::Inside,
            );
        }
    }
    let label = theme_label(choice);
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.bottom() - 14.0),
        Align2::LEFT_CENTER,
        label,
        fonts::sans_medium(13.0),
        palette.ink,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    response.accessible_name(label.to_owned())
}

fn draw_folder(ui: &mut Ui, palette: &Palette, state: &mut State, actions: &mut Vec<Action>) {
    heading(
        ui,
        palette,
        &tr_args(
            "first_start.caption_step",
            &[("n", "4"), ("total", &NUMBERED_STEPS.to_string())],
        ),
        tr("first_start.title_folder"),
    );

    #[cfg(not(target_arch = "wasm32"))]
    {
        let folder = state.draft.library_folders.last().cloned();
        Frame::NONE
            .fill(palette.bg2)
            .stroke(Stroke::new(1.0, palette.line))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 32.0).max(160.0));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    match &folder {
                        Some(path) => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(path)
                                        .font(FontId::new(12.0, FontFamily::Monospace))
                                        .color(palette.ink),
                                )
                                .wrap(),
                            );
                        }
                        None => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tr("first_start.folder_none"))
                                        .font(FontId::new(12.5, FontFamily::Proportional))
                                        .color(palette.ink2),
                                )
                                .wrap(),
                            );
                        }
                    }
                });
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("first_start.folder_note"))
                            .font(FontId::new(12.0, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
            });
        ui.add_space(12.0);
        let label = if folder.is_some() {
            tr("first_start.change_folder")
        } else {
            tr("first_start.choose_folder")
        };
        if ui
            .add(theme::button(label))
            .accessible_name(label)
            .clicked()
        {
            actions.push(Action::PickFolder);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = actions;
        let _ = state;
        Frame::NONE
            .fill(palette.bg2)
            .stroke(Stroke::new(1.0, palette.line))
            .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("first_start.browser_folder"))
                            .font(FontId::new(12.5, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .wrap(),
                );
            });
    }
}

fn draw_summary(ui: &mut Ui, palette: &Palette, state: &State) {
    heading(
        ui,
        palette,
        tr("first_start.caption_done"),
        tr("first_start.title_done"),
    );
    let model = selected_model(state.model);
    let machine_text = match model {
        Some(model) => model.label.to_owned(),
        None => tr("first_start.no_machine_value").to_owned(),
    };
    let format_text = model.map_or_else(
        || tr("first_start.none").to_owned(),
        |model| files::format_label(model.format),
    );
    let level_text = mode_label(state.draft.mode);
    let look_text = tr_args(
        "first_start.summary_look_value",
        &[
            ("theme", theme_label(state.draft.theme)),
            ("panels", panel_label(state.draft.panels)),
        ],
    );
    #[cfg(not(target_arch = "wasm32"))]
    let folder_text = state
        .draft
        .library_folders
        .last()
        .cloned()
        .unwrap_or_else(|| tr("first_start.folder_none").to_owned());
    #[cfg(target_arch = "wasm32")]
    let folder_text = tr("first_start.browser_folder").to_owned();

    let rows = [
        (tr("first_start.summary_machine"), machine_text),
        (tr("first_start.summary_format"), format_text),
        (tr("first_start.summary_level"), level_text.to_owned()),
        (tr("first_start.summary_look"), look_text),
        (tr("first_start.summary_folder"), folder_text),
    ];
    egui::Grid::new("first_start_summary")
        .num_columns(2)
        .spacing([28.0, 12.0])
        .show(ui, |ui| {
            for (key, value) in rows {
                ui.add(
                    egui::Label::new(
                        RichText::new(key)
                            .font(FontId::new(13.0, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .selectable(false),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(value)
                            .font(fonts::sans_medium(13.5))
                            .color(palette.ink),
                    )
                    .wrap(),
                );
                ui.end_row();
            }
        });
}
