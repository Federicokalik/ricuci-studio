// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings (mockup `Impostazioni.dc.html`, ADR 0025, point 5): sections on
//! the left, their controls on the right, search on top.
//!
//! Every choice is written at once through [`SettingsStore::update`] and
//! applied with [`RicuciApp::apply_settings`]. A failed write leaves the
//! settings as they were and shows a message, so the controls return to the
//! old choice on the next frame.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin,
    Response, RichText, Role, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, WidgetInfo,
};

use crate::actions::Action;
use crate::app::RicuciApp;
use crate::editor::{Mode, PanelStyle};
use crate::fonts;
use crate::i18n::{tr, tr_args};
use crate::pages::{self, Page};
use crate::palette::normalize;
use crate::settings::{ACCENTS, Settings, SettingsError, ThemeChoice};
use crate::theme::{self, Palette};

const NAV_WIDTH: f32 = 260.0;
const CONTENT_MAX_WIDTH: f32 = 760.0;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_settings_state")
}

/// A section of the left navigation.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Section {
    /// Level, theme, panels, accent, automatic save.
    #[default]
    General,
    /// Defaults of the editor and fixed units and language.
    Editor,
    /// Folders of the Library (desktop) or the browser note.
    Library,
    /// Read-only list of the shortcuts.
    Shortcuts,
    /// Link to «Le mie macchine».
    Machines,
    /// Recent files (desktop).
    Recent,
    /// Redo of the first start.
    FirstStart,
    /// Version, licence and source code (AGPL-3.0, ADR 0007 and ADR 0031).
    About,
}

#[cfg(not(target_arch = "wasm32"))]
const SECTIONS: [Section; 8] = [
    Section::General,
    Section::Editor,
    Section::Library,
    Section::Shortcuts,
    Section::Machines,
    Section::Recent,
    Section::FirstStart,
    Section::About,
];

#[cfg(target_arch = "wasm32")]
const SECTIONS: [Section; 7] = [
    Section::General,
    Section::Editor,
    Section::Library,
    Section::Shortcuts,
    Section::Machines,
    Section::FirstStart,
    Section::About,
];

/// Persistent state of the page between frames.
#[derive(Clone, Debug, Default)]
struct State {
    last_frame: u64,
    section: Section,
    search: String,
    shortcut_search: String,
    confirm_first_start: bool,
}

impl State {
    fn fresh() -> Self {
        Self {
            last_frame: 0,
            section: Section::General,
            search: String::new(),
            shortcut_search: String::new(),
            confirm_first_start: false,
        }
    }
}

/// What an interaction of the page asks to do.
enum Change {
    Mode(Mode),
    Theme(ThemeChoice),
    Panels(PanelStyle),
    Accent(u32),
    Autosave(bool),
    Grid(bool),
    Issues(bool),
    AutoHoles(bool),
    AutoMerge(bool),
    #[cfg(not(target_arch = "wasm32"))]
    PickFolder,
    #[cfg(not(target_arch = "wasm32"))]
    RemoveFolder(String),
    #[cfg(not(target_arch = "wasm32"))]
    ClearRecent,
    AskFirstStart,
    OpenPage(Page),
}

/// Outcome of the confirmation for «Rifai il primo avvio».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfirmChoice {
    Yes,
    No,
}

/// Shows the page; Esc and «Torna al disegno» close it.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_else(State::fresh);
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        // The page was left some other way: start again clean.
        state = State::fresh();
    }
    state.last_frame = frame;

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = app.picked_folder.take() {
        add_library_folder(app, &ctx, &path);
    }

    let leave = pages::page_header(
        ui,
        app,
        palette,
        "settings_header",
        tr("page.settings"),
        |_| {},
    );
    if leave {
        if state.confirm_first_start {
            // Esc closes the confirmation before the page.
            state.confirm_first_start = false;
        } else {
            ctx.data_mut(|data| data.remove::<State>(id));
            app.page = Page::Editor;
            return;
        }
    }

    egui::Panel::left("settings_nav")
        .exact_size(NAV_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(10, 14)),
        )
        .show(ui, |ui| {
            ui.set_width((NAV_WIDTH - 20.0).max(80.0));
            nav_contents(ui, palette, &mut state);
        });

    let mut change = None;
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.bg))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    Frame::NONE
                        .inner_margin(Margin {
                            left: 48,
                            right: 48,
                            top: 32,
                            bottom: 40,
                        })
                        .show(ui, |ui| {
                            ui.set_max_width(CONTENT_MAX_WIDTH);
                            ui.spacing_mut().item_spacing.y = 0.0;
                            change = content(ui, palette, app, &mut state);
                        });
                });
        });

    if let Some(change) = change {
        match change {
            Change::AskFirstStart => {
                state.confirm_first_start = true;
            }
            Change::OpenPage(page) => {
                ctx.data_mut(|data| data.remove::<State>(id));
                app.open_page(page);
                return;
            }
            #[cfg(not(target_arch = "wasm32"))]
            Change::PickFolder => app.pick_folder(&ctx),
            Change::Mode(mode) => {
                commit(app, &ctx, |s| s.mode = mode);
            }
            Change::Theme(theme) => {
                commit(app, &ctx, |s| s.theme = theme);
            }
            Change::Panels(panels) => {
                commit(app, &ctx, |s| s.panels = panels);
            }
            Change::Accent(accent) => {
                commit(app, &ctx, |s| s.accent = accent);
            }
            Change::Autosave(autosave) => {
                commit(app, &ctx, |s| s.autosave = autosave);
            }
            Change::Grid(show) => {
                commit(app, &ctx, |s| s.editor.show_grid = show);
            }
            Change::Issues(show) => {
                commit(app, &ctx, |s| s.editor.show_issues = show);
            }
            Change::AutoHoles(on) => {
                commit(app, &ctx, |s| s.editor.auto_holes = on);
            }
            Change::AutoMerge(on) => {
                commit(app, &ctx, |s| s.editor.auto_merge = on);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Change::RemoveFolder(folder) => {
                commit(app, &ctx, |s| {
                    s.library_folders.retain(|f| f != &folder);
                });
            }
            #[cfg(not(target_arch = "wasm32"))]
            Change::ClearRecent => {
                commit(app, &ctx, |s| s.recent_files.clear());
            }
        }
    }

    if state.confirm_first_start {
        match confirm_modal(&ctx, palette) {
            Some(ConfirmChoice::Yes) => {
                state.confirm_first_start = false;
                if commit(app, &ctx, |s| s.first_start_done = false) {
                    ctx.data_mut(|data| data.remove::<State>(id));
                    app.open_page(Page::FirstStart);
                    return;
                }
            }
            Some(ConfirmChoice::No) => {
                state.confirm_first_start = false;
            }
            None => {}
        }
    }

    ctx.data_mut(|data| data.insert_temp(id, state));
}

/// Saves one change and applies the interface settings again. A refused write
/// shows a message and keeps the old settings.
fn commit(app: &mut RicuciApp, ctx: &egui::Context, change: impl FnOnce(&mut Settings)) -> bool {
    match app.settings.update(change) {
        Ok(()) => {
            app.apply_settings(ctx);
            true
        }
        Err(error) => {
            let text = match error {
                SettingsError::Write => tr("settings.error_write"),
                SettingsError::Invalid(_) => tr("settings.error_invalid"),
            };
            app.show_notice(text.to_owned(), true);
            false
        }
    }
}

/// Adds the folder of the folder dialog to the Library list, if it is new
/// and the list has room.
#[cfg(not(target_arch = "wasm32"))]
fn add_library_folder(app: &mut RicuciApp, ctx: &egui::Context, path: &std::path::Path) {
    let folder = path.to_string_lossy().into_owned();
    if folder.trim().is_empty() {
        return;
    }
    let (exists, full) = {
        let current = app.settings.current();
        (
            current.library_folders.iter().any(|f| f == &folder),
            current.library_folders.len() >= crate::settings::MAX_LIBRARY_FOLDERS,
        )
    };
    if exists {
        return;
    }
    if full {
        let max = crate::settings::MAX_LIBRARY_FOLDERS.to_string();
        let text = tr_args("settings.library_full", &[("max", &max)]);
        app.show_notice(text, true);
        return;
    }
    commit(app, ctx, |s| s.library_folders.push(folder));
}

fn section_title(section: Section) -> &'static str {
    match section {
        Section::General => tr("settings.section_general"),
        Section::Editor => tr("settings.section_editor"),
        Section::Library => tr("settings.section_library"),
        Section::Shortcuts => tr("settings.section_shortcuts"),
        Section::Machines => tr("settings.section_machines"),
        Section::Recent => tr("settings.section_recent"),
        Section::FirstStart => tr("settings.section_first_start"),
        Section::About => tr("settings.section_about"),
    }
}

/// Lowercase text without accents; the empty query matches everything.
fn text_matches(query: &str, texts: &[&str]) -> bool {
    let needle = normalize(query.trim());
    if needle.is_empty() {
        return true;
    }
    texts.iter().any(|text| normalize(text).contains(&needle))
}

fn visible(filter: Option<&str>, texts: &[&str]) -> bool {
    filter.is_none_or(|query| text_matches(query, texts))
}

fn section_matches(section: Section, query: &str) -> bool {
    match section {
        Section::General => text_matches(
            query,
            &[
                tr("settings.level"),
                tr("settings.level_hint"),
                tr("settings.simple"),
                tr("settings.expert"),
                tr("settings.theme"),
                tr("settings.theme_system"),
                tr("settings.theme_light"),
                tr("settings.theme_dark"),
                tr("settings.panels"),
                tr("settings.panels_docked"),
                tr("settings.panels_floating"),
                tr("settings.accent"),
                tr("settings.accent_ricuci"),
                tr("settings.accent_blue"),
                tr("settings.accent_green"),
                tr("settings.accent_purple"),
                tr("settings.accent_amber"),
                tr("settings.autosave"),
            ],
        ),
        Section::Editor => text_matches(
            query,
            &[
                tr("settings.grid"),
                tr("settings.issues"),
                tr("settings.auto_holes"),
                tr("settings.auto_merge"),
                tr("settings.units"),
                tr("settings.unit_mm"),
                tr("settings.language"),
                tr("settings.language_it"),
                tr("settings.future"),
            ],
        ),
        Section::Library => text_matches(
            query,
            &[
                tr("settings.library_folders"),
                tr("settings.library_empty"),
                tr("settings.library_browser"),
                tr("settings.add_folder"),
                tr("settings.remove_folder"),
                tr("settings.library_full"),
            ],
        ),
        Section::Shortcuts => false,
        Section::Machines => text_matches(
            query,
            &[tr("settings.machines_body"), tr("settings.machines_open")],
        ),
        Section::Recent => text_matches(
            query,
            &[
                tr("settings.recent_clear"),
                tr("settings.recent_empty"),
                tr("settings.recent_note"),
            ],
        ),
        Section::FirstStart => text_matches(query, &[tr("settings.first_start_redo")]),
        Section::About => text_matches(
            query,
            &[tr("settings.about_licence"), tr("settings.about_source")],
        ),
    }
}

fn nav_contents(ui: &mut Ui, p: &Palette, state: &mut State) {
    let width = ui.available_width().max(80.0);
    let field = TextEdit::singleline(&mut state.search)
        .font(FontId::new(13.0, FontFamily::Proportional))
        .text_color(p.ink)
        .hint_text(RichText::new(tr("settings.search")).color(p.ink3))
        .margin(Margin::symmetric(9, 6))
        .desired_width(width);
    let search = ui.add(field);
    search.accessible_name(tr("settings.search"));
    ui.add_space(12.0);
    let selected_section = state.section;
    let searching = !state.search.trim().is_empty();
    for section in SECTIONS {
        let selected = !searching && section == selected_section;
        if nav_button(ui, p, section_title(section), selected).clicked() {
            state.section = section;
            state.search.clear();
            if section != Section::Shortcuts {
                state.shortcut_search.clear();
            }
        }
        ui.add_space(2.0);
    }
}

fn nav_button(ui: &mut Ui, p: &Palette, label: &str, selected: bool) -> Response {
    let width = ui.available_width().max(40.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::click());
    let bg = if selected {
        p.sel
    } else if response.hovered() {
        p.bg2
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), bg);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(-1.0),
            CornerRadius::same(9),
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Inside,
        );
    }
    painter.text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        fonts::sans_medium(13.5),
        if selected { p.acc } else { p.ink2 },
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    response.accessible_name(label.to_owned())
}

fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(fonts::sans_medium(26.0))
                .color(p.ink),
        )
        .selectable(false),
    );
    ui.add_space(12.0);
}

fn content(ui: &mut Ui, p: &Palette, app: &RicuciApp, state: &mut State) -> Option<Change> {
    let settings = app.settings.current().clone();
    if state.search.trim().is_empty() {
        let section = state.section;
        heading(ui, p, section_title(section));
        return section_body(ui, p, app, &settings, state, section, None);
    }
    let query = state.search.clone();
    let mut any = false;
    let mut change = None;
    for section in SECTIONS {
        if section == Section::Shortcuts || !section_matches(section, &query) {
            continue;
        }
        any = true;
        heading(ui, p, section_title(section));
        let next = section_body(ui, p, app, &settings, state, section, Some(query.as_str()));
        if change.is_none() {
            change = next;
        }
        ui.add_space(18.0);
    }
    if !any {
        ui.add(
            egui::Label::new(RichText::new(tr("settings.no_results")).color(p.ink2))
                .selectable(false),
        );
    }
    change
}

fn section_body(
    ui: &mut Ui,
    p: &Palette,
    app: &RicuciApp,
    settings: &Settings,
    state: &mut State,
    section: Section,
    filter: Option<&str>,
) -> Option<Change> {
    match section {
        Section::General => general_section(ui, p, settings, filter),
        Section::Editor => editor_section(ui, p, settings, filter),
        Section::Library => library_section(ui, p, settings, filter),
        Section::Shortcuts => shortcuts_section(ui, p, app, state),
        Section::Machines => machines_section(ui, p, filter),
        Section::Recent => recent_section(ui, p, settings, filter),
        Section::FirstStart => first_start_section(ui, p, filter),
        Section::About => {
            about_section(ui, p, filter);
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Widgets of the page
// ---------------------------------------------------------------------------

/// A row with a label and an optional hint on the left and a control on the
/// right, closed by a separator line.
fn setting_row(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    hint: Option<&str>,
    add: impl FnOnce(&mut Ui),
) {
    let width = ui.available_width().max(160.0);
    let left_w = (width - 290.0).max(140.0);
    let shown = Frame::NONE
        .inner_margin(Margin::symmetric(0, 14))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .font(fonts::sans_medium(14.0))
                                .color(p.ink),
                        )
                        .wrap()
                        .selectable(false),
                    );
                    if let Some(hint) = hint {
                        ui.add(
                            egui::Label::new(
                                RichText::new(hint)
                                    .font(FontId::new(12.5, FontFamily::Proportional))
                                    .color(p.ink2),
                            )
                            .wrap()
                            .selectable(false),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    add(ui);
                });
            });
        });
    let rect = shown.response.rect;
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.bottom()),
            egui::pos2(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, p.line),
    );
}

/// A segmented control of `labels`; the selected one is `selected`. Returns
/// the clicked segment.
fn segmented(
    ui: &mut Ui,
    p: &Palette,
    labels: &[&str],
    selected: usize,
    width: f32,
) -> Option<usize> {
    let mut clicked = None;
    Frame::NONE
        .fill(p.bg2)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (index, label) in labels.iter().enumerate() {
                    let on = index == selected;
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
                    let painter = ui.painter();
                    if on {
                        painter.rect_filled(rect, CornerRadius::same(7), p.panel_solid);
                        painter.rect_stroke(
                            rect,
                            CornerRadius::same(7),
                            Stroke::new(1.0, p.line2),
                            StrokeKind::Inside,
                        );
                    }
                    if response.has_focus() {
                        painter.rect_stroke(
                            rect.expand(1.0),
                            CornerRadius::same(7),
                            Stroke::new(theme::FOCUS_WIDTH, p.acc),
                            StrokeKind::Outside,
                        );
                    }
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        *label,
                        FontId::new(12.5, FontFamily::Proportional),
                        if on { p.ink } else { p.ink2 },
                    );
                    if response.clicked() {
                        clicked = Some(index);
                    }
                    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, *label));
                    response.accessible_name((*label).to_owned());
                }
            });
        });
    clicked
}

/// A segmented row that turns the clicked segment into a [`Change`].
#[allow(clippy::too_many_arguments)]
fn segmented_row(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    hint: Option<&str>,
    options: &[&str],
    selected: usize,
    width: f32,
    make: impl FnOnce(usize) -> Change,
) -> Option<Change> {
    let mut change = None;
    setting_row(ui, p, label, hint, |ui| {
        if let Some(index) = segmented(ui, p, options, selected, width) {
            change = Some(make(index));
        }
    });
    change
}

/// A switch row with its label (and optional hint) on the left; the whole
/// row is the clickable switch. Returns `true` when clicked.
fn toggle_row(ui: &mut Ui, p: &Palette, label: &str, hint: Option<&str>, checked: bool) -> bool {
    let width = ui.available_width().max(160.0);
    let height = if hint.is_some() { 58.0 } else { 46.0 };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter();
    if let Some(hint) = hint {
        painter.text(
            egui::pos2(rect.left(), rect.top() + 17.0),
            Align2::LEFT_CENTER,
            label,
            fonts::sans_medium(14.0),
            p.ink,
        );
        painter.text(
            egui::pos2(rect.left(), rect.top() + 37.0),
            Align2::LEFT_CENTER,
            hint,
            FontId::new(12.5, FontFamily::Proportional),
            p.ink2,
        );
    } else {
        painter.text(
            egui::pos2(rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            label,
            fonts::sans_medium(14.0),
            p.ink,
        );
    }
    let track = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 18.0, rect.center().y),
        Vec2::new(34.0, 18.0),
    );
    let track_color = if checked { p.acc } else { p.line2 };
    painter.rect_filled(track, CornerRadius::same(9), track_color);
    let knob_x = if checked {
        track.right() - 9.0
    } else {
        track.left() + 9.0
    };
    painter.circle_filled(egui::pos2(knob_x, track.center().y), 6.0, p.panel_solid);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(-1.0),
            CornerRadius::same(8),
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Inside,
        );
    }
    painter.line_segment(
        [
            egui::pos2(rect.left(), rect.bottom()),
            egui::pos2(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, p.line),
    );
    let clicked = response.clicked();
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, checked, label));
    let _ = response.accessible_name(label.to_owned());
    clicked
}

fn accent_label(index: usize) -> &'static str {
    match index {
        0 => tr("settings.accent_ricuci"),
        1 => tr("settings.accent_blue"),
        2 => tr("settings.accent_green"),
        3 => tr("settings.accent_purple"),
        _ => tr("settings.accent_amber"),
    }
}

fn accent_color(rgb: u32) -> Color32 {
    Color32::from_rgb(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

fn accent_dot(ui: &mut Ui, p: &Palette, rgb: u32, label: &str, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let center = rect.center();
    let painter = ui.painter();
    if selected {
        painter.circle_stroke(center, 12.5, Stroke::new(2.0, p.ink));
    } else if response.hovered() {
        painter.circle_stroke(center, 12.5, Stroke::new(1.0, p.ink3));
    }
    painter.circle_filled(center, 9.0, accent_color(rgb));
    painter.circle_stroke(center, 9.0, Stroke::new(1.0, p.line2));
    if response.has_focus() {
        painter.circle_stroke(center, 13.5, Stroke::new(theme::FOCUS_WIDTH, p.acc));
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    response.accessible_name(label.to_owned())
}

fn value_row(ui: &mut Ui, p: &Palette, label: &str, value: &str) {
    setting_row(ui, p, label, None, |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(value)
                    .font(fonts::sans_medium(13.0))
                    .color(p.ink),
            )
            .selectable(false),
        );
    });
}

fn muted_note(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(FontId::new(12.5, FontFamily::Proportional))
                .color(p.ink2),
        )
        .wrap()
        .selectable(false),
    );
}

// ---------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------

fn general_section(
    ui: &mut Ui,
    p: &Palette,
    settings: &Settings,
    filter: Option<&str>,
) -> Option<Change> {
    let mut change = None;

    if visible(
        filter,
        &[
            tr("settings.level"),
            tr("settings.level_hint"),
            tr("settings.simple"),
            tr("settings.expert"),
        ],
    ) {
        let selected = match settings.mode {
            Mode::Simple => 0,
            Mode::Expert => 1,
        };
        let options = [tr("settings.simple"), tr("settings.expert")];
        let next = segmented_row(
            ui,
            p,
            tr("settings.level"),
            Some(tr("settings.level_hint")),
            &options,
            selected,
            96.0,
            |index| {
                Change::Mode(if index == 0 {
                    Mode::Simple
                } else {
                    Mode::Expert
                })
            },
        );
        if change.is_none() {
            change = next;
        }
    }

    if visible(
        filter,
        &[
            tr("settings.theme"),
            tr("settings.theme_system"),
            tr("settings.theme_light"),
            tr("settings.theme_dark"),
        ],
    ) {
        let selected = match settings.theme {
            ThemeChoice::System => 0,
            ThemeChoice::Light => 1,
            ThemeChoice::Dark => 2,
        };
        let options = [
            tr("settings.theme_system"),
            tr("settings.theme_light"),
            tr("settings.theme_dark"),
        ];
        let next = segmented_row(
            ui,
            p,
            tr("settings.theme"),
            None,
            &options,
            selected,
            82.0,
            |index| {
                Change::Theme(match index {
                    0 => ThemeChoice::System,
                    1 => ThemeChoice::Light,
                    _ => ThemeChoice::Dark,
                })
            },
        );
        if change.is_none() {
            change = next;
        }
    }

    if visible(
        filter,
        &[
            tr("settings.panels"),
            tr("settings.panels_docked"),
            tr("settings.panels_floating"),
        ],
    ) {
        let selected = match settings.panels {
            PanelStyle::Docked => 0,
            PanelStyle::Floating => 1,
        };
        let options = [tr("settings.panels_docked"), tr("settings.panels_floating")];
        let next = segmented_row(
            ui,
            p,
            tr("settings.panels"),
            None,
            &options,
            selected,
            92.0,
            |index| {
                Change::Panels(if index == 0 {
                    PanelStyle::Docked
                } else {
                    PanelStyle::Floating
                })
            },
        );
        if change.is_none() {
            change = next;
        }
    }

    if visible(
        filter,
        &[
            tr("settings.accent"),
            tr("settings.accent_ricuci"),
            tr("settings.accent_blue"),
            tr("settings.accent_green"),
            tr("settings.accent_purple"),
            tr("settings.accent_amber"),
        ],
    ) {
        let selected = ACCENTS
            .iter()
            .position(|&rgb| rgb == settings.accent)
            .unwrap_or(0);
        setting_row(ui, p, tr("settings.accent"), None, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (index, &rgb) in ACCENTS.iter().enumerate() {
                    let label = accent_label(index);
                    if accent_dot(ui, p, rgb, label, index == selected).clicked() {
                        change = Some(Change::Accent(rgb));
                    }
                }
            });
        });
    }

    if visible(filter, &[tr("settings.autosave")])
        && toggle_row(ui, p, tr("settings.autosave"), None, settings.autosave)
    {
        change = Some(Change::Autosave(!settings.autosave));
    }

    change
}

fn editor_section(
    ui: &mut Ui,
    p: &Palette,
    settings: &Settings,
    filter: Option<&str>,
) -> Option<Change> {
    let mut change = None;
    let defaults = settings.editor;

    let grid = tr("settings.grid");
    if visible(filter, &[grid]) && toggle_row(ui, p, grid, None, defaults.show_grid) {
        change = Some(Change::Grid(!defaults.show_grid));
    }
    let issues = tr("settings.issues");
    if visible(filter, &[issues]) && toggle_row(ui, p, issues, None, defaults.show_issues) {
        change = Some(Change::Issues(!defaults.show_issues));
    }
    let auto_holes = tr("settings.auto_holes");
    if visible(filter, &[auto_holes]) && toggle_row(ui, p, auto_holes, None, defaults.auto_holes) {
        change = Some(Change::AutoHoles(!defaults.auto_holes));
    }
    let auto_merge = tr("settings.auto_merge");
    if visible(filter, &[auto_merge]) && toggle_row(ui, p, auto_merge, None, defaults.auto_merge) {
        change = Some(Change::AutoMerge(!defaults.auto_merge));
    }

    if visible(
        filter,
        &[
            tr("settings.units"),
            tr("settings.unit_mm"),
            tr("settings.future"),
        ],
    ) {
        value_row(ui, p, tr("settings.units"), tr("settings.unit_mm"));
    }
    if visible(
        filter,
        &[
            tr("settings.language"),
            tr("settings.language_it"),
            tr("settings.future"),
        ],
    ) {
        value_row(ui, p, tr("settings.language"), tr("settings.language_it"));
    }
    if visible(filter, &[tr("settings.future")]) {
        muted_note(ui, p, tr("settings.future"));
    }
    change
}

#[cfg(not(target_arch = "wasm32"))]
fn library_section(
    ui: &mut Ui,
    p: &Palette,
    settings: &Settings,
    filter: Option<&str>,
) -> Option<Change> {
    let mut change = None;
    if visible(filter, &[tr("settings.library_folders")]) {
        ui.add(
            egui::Label::new(
                RichText::new(tr("settings.library_folders"))
                    .font(fonts::sans_medium(14.0))
                    .color(p.ink),
            )
            .selectable(false),
        );
    }
    if settings.library_folders.is_empty() {
        if visible(filter, &[tr("settings.library_empty")]) {
            muted_note(ui, p, tr("settings.library_empty"));
        }
    } else {
        let total = settings.library_folders.len();
        for folder in &settings.library_folders {
            let remove_visible = visible(
                filter,
                &[
                    folder.as_str(),
                    tr("settings.remove_folder"),
                    tr("settings.remove_folder_name"),
                ],
            );
            if filter.is_some() && !remove_visible {
                continue;
            }
            let shown = Frame::NONE
                .inner_margin(Margin::symmetric(0, 10))
                .show(ui, |ui| {
                    let width = ui.available_width().max(160.0);
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(folder)
                                    .font(FontId::new(12.5, FontFamily::Monospace))
                                    .color(p.ink),
                            )
                            .truncate()
                            .selectable(false),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let name = if total == 1 {
                                tr("settings.remove_folder").to_owned()
                            } else {
                                tr_args("settings.remove_folder_name", &[("folder", folder)])
                            };
                            if ui
                                .add(theme::small_button(tr("settings.remove_folder")))
                                .accessible_name(name)
                                .clicked()
                            {
                                change = Some(Change::RemoveFolder(folder.clone()));
                            }
                        });
                    });
                });
            let rect = shown.response.rect;
            ui.painter().line_segment(
                [
                    egui::pos2(rect.left(), rect.bottom()),
                    egui::pos2(rect.right(), rect.bottom()),
                ],
                Stroke::new(1.0, p.line),
            );
        }
    }
    if visible(filter, &[tr("settings.add_folder")]) {
        let full = settings.library_folders.len() >= crate::settings::MAX_LIBRARY_FOLDERS;
        ui.add_space(12.0);
        if ui
            .add_enabled(!full, theme::button(tr("settings.add_folder")))
            .accessible_name(tr("settings.add_folder"))
            .clicked()
        {
            change = Some(Change::PickFolder);
        }
        if full && visible(filter, &[tr("settings.library_full")]) {
            let max = crate::settings::MAX_LIBRARY_FOLDERS.to_string();
            muted_note(ui, p, &tr_args("settings.library_full", &[("max", &max)]));
        }
    }
    change
}

#[cfg(target_arch = "wasm32")]
fn library_section(
    ui: &mut Ui,
    p: &Palette,
    _settings: &Settings,
    filter: Option<&str>,
) -> Option<Change> {
    if visible(filter, &[tr("settings.library_browser")]) {
        muted_note(ui, p, tr("settings.library_browser"));
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortcutGroup {
    File,
    Edit,
    View,
    Tools,
    Pages,
}

fn action_group(action: Action) -> ShortcutGroup {
    match action {
        Action::New | Action::Open | Action::Save | Action::SaveAs | Action::Export => {
            ShortcutGroup::File
        }
        Action::Undo
        | Action::Redo
        | Action::Delete
        | Action::Duplicate
        | Action::Copy
        | Action::Paste
        | Action::SelectAll
        | Action::Deselect
        | Action::MirrorHorizontal
        | Action::MirrorVertical
        | Action::Rotate90
        | Action::Merge
        | Action::Subtract => ShortcutGroup::Edit,
        Action::View(_)
        | Action::ToggleMode
        | Action::ToggleTheme
        | Action::TogglePanels
        | Action::Commands
        | Action::OpenCheck
        | Action::ToggleDensity
        | Action::Fit
        | Action::ZoomIn
        | Action::ZoomOut => ShortcutGroup::View,
        Action::Tool(_) => ShortcutGroup::Tools,
        Action::OpenLettering
        | Action::OpenApplique
        | Action::MoreFonts
        | Action::OpenMultiHoop
        | Action::OpenProduction
        | Action::OpenSend
        | Action::OpenQueue
        | Action::OpenPrint
        | Action::OpenHome
        | Action::OpenLibrary
        | Action::OpenConvert
        | Action::OpenHistory
        | Action::OpenSettings => ShortcutGroup::Pages,
    }
}

fn shortcut_group_title(group: ShortcutGroup) -> &'static str {
    match group {
        ShortcutGroup::File => tr("settings.group_file"),
        ShortcutGroup::Edit => tr("settings.group_edit"),
        ShortcutGroup::View => tr("settings.group_view"),
        ShortcutGroup::Tools => tr("settings.group_tools"),
        ShortcutGroup::Pages => tr("settings.group_pages"),
    }
}

fn shortcuts_section(
    ui: &mut Ui,
    p: &Palette,
    app: &RicuciApp,
    state: &mut State,
) -> Option<Change> {
    let field = TextEdit::singleline(&mut state.shortcut_search)
        .font(FontId::new(13.0, FontFamily::Proportional))
        .text_color(p.ink)
        .hint_text(RichText::new(tr("settings.shortcuts_search")).color(p.ink3))
        .margin(Margin::symmetric(9, 6))
        .desired_width(320.0_f32.min(ui.available_width().max(120.0)));
    let search = ui.add(field);
    search.accessible_name(tr("settings.shortcuts_search"));
    ui.add_space(14.0);

    let needle = normalize(state.shortcut_search.trim());
    let mut last_group = None;
    let mut any = false;
    for action in Action::all() {
        let Some(shortcut) = action.shortcut() else {
            continue;
        };
        let label = action.label(app);
        if !needle.is_empty() && !normalize(&label).contains(&needle) {
            continue;
        }
        let group = action_group(action);
        if last_group != Some(group) {
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    RichText::new(shortcut_group_title(group))
                        .font(fonts::sans_medium(15.0))
                        .color(p.ink),
                )
                .selectable(false),
            );
            ui.add_space(4.0);
            last_group = Some(group);
        }
        shortcut_row(ui, p, &label, shortcut);
        any = true;
    }
    if !any {
        muted_note(ui, p, tr("settings.shortcuts_empty"));
    }
    None
}

fn shortcut_row(ui: &mut Ui, p: &Palette, label: &str, shortcut: &str) {
    let shown = Frame::NONE
        .inner_margin(Margin::symmetric(0, 9))
        .show(ui, |ui| {
            let width = ui.available_width().max(160.0);
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(label)
                            .font(FontId::new(13.0, FontFamily::Proportional))
                            .color(p.ink),
                    )
                    .selectable(false),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    Frame::NONE
                        .fill(p.bg2)
                        .corner_radius(CornerRadius::same(5))
                        .inner_margin(Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(shortcut)
                                        .font(FontId::new(11.0, FontFamily::Monospace))
                                        .color(p.ink2),
                                )
                                .selectable(false),
                            );
                        });
                });
            });
        });
    let rect = shown.response.rect;
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.bottom()),
            egui::pos2(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, p.line),
    );
}

fn machines_section(ui: &mut Ui, p: &Palette, filter: Option<&str>) -> Option<Change> {
    let mut change = None;
    if visible(filter, &[tr("settings.machines_body")]) {
        muted_note(ui, p, tr("settings.machines_body"));
    }
    if visible(filter, &[tr("settings.machines_open")]) {
        ui.add_space(14.0);
        if ui
            .add(theme::button(tr("settings.machines_open")))
            .accessible_name(tr("settings.machines_open"))
            .clicked()
        {
            change = Some(Change::OpenPage(Page::Send));
        }
    }
    change
}

#[cfg(not(target_arch = "wasm32"))]
fn recent_section(
    ui: &mut Ui,
    p: &Palette,
    settings: &Settings,
    filter: Option<&str>,
) -> Option<Change> {
    let mut change = None;
    if settings.recent_files.is_empty() {
        if visible(filter, &[tr("settings.recent_empty")]) {
            muted_note(ui, p, tr("settings.recent_empty"));
        }
    } else if filter.is_none() {
        for file in &settings.recent_files {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(file)
                        .font(FontId::new(12.0, FontFamily::Monospace))
                        .color(p.ink2),
                )
                .truncate()
                .selectable(false),
            );
        }
    }
    if visible(filter, &[tr("settings.recent_note")]) {
        muted_note(ui, p, tr("settings.recent_note"));
    }
    if visible(filter, &[tr("settings.recent_clear")]) {
        ui.add_space(14.0);
        if ui
            .add(theme::button(tr("settings.recent_clear")))
            .accessible_name(tr("settings.recent_clear"))
            .clicked()
        {
            change = Some(Change::ClearRecent);
        }
    }
    change
}

#[cfg(target_arch = "wasm32")]
fn recent_section(
    _ui: &mut Ui,
    _p: &Palette,
    _settings: &Settings,
    _filter: Option<&str>,
) -> Option<Change> {
    None
}

fn first_start_section(ui: &mut Ui, _p: &Palette, filter: Option<&str>) -> Option<Change> {
    if !visible(filter, &[tr("settings.first_start_redo")]) {
        return None;
    }
    if ui
        .add(theme::button(tr("settings.first_start_redo")))
        .accessible_name(tr("settings.first_start_redo"))
        .clicked()
    {
        Some(Change::AskFirstStart)
    } else {
        None
    }
}

/// The public source of the program (ADR 0031).
const SOURCE_URL: &str = "https://github.com/Federicokalik/ricuci-studio";

/// Version, licence and a link to the source: the AGPL asks to offer the
/// source to whoever uses the program, the web demo included. The link opens
/// only on a click (ADR 0008).
fn about_section(ui: &mut Ui, p: &Palette, filter: Option<&str>) {
    if !visible(
        filter,
        &[tr("settings.about_licence"), tr("settings.about_source")],
    ) {
        return;
    }
    ui.label(
        RichText::new(tr_args(
            "settings.about_version",
            &[("version", env!("CARGO_PKG_VERSION"))],
        ))
        .color(p.ink),
    );
    ui.add_space(4.0);
    ui.label(RichText::new(tr("settings.about_licence")).color(p.ink2));
    ui.add_space(8.0);
    ui.hyperlink_to(tr("settings.about_source"), SOURCE_URL);
    ui.hyperlink_to(
        tr("settings.about_notice"),
        format!("{SOURCE_URL}/blob/main/NOTICE"),
    );
}

fn confirm_modal(ctx: &egui::Context, p: &Palette) -> Option<ConfirmChoice> {
    let mut choice = None;
    let modal = egui::Modal::new(egui::Id::unique("settings_confirm_first_start"))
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
            ui.add(
                egui::Label::new(
                    RichText::new(tr("settings.confirm_title"))
                        .font(fonts::sans_medium(17.0))
                        .color(p.ink),
                )
                .selectable(false),
            );
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(tr("settings.confirm_body"))
                        .font(FontId::new(13.0, FontFamily::Proportional))
                        .color(p.ink2),
                )
                .wrap()
                .selectable(false),
            );
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let yes = tr("settings.confirm_yes");
                if ui.add(theme::button(yes)).accessible_name(yes).clicked() {
                    choice = Some(ConfirmChoice::Yes);
                }
                let no = tr("settings.confirm_no");
                if ui.add(theme::button(no)).accessible_name(no).clicked() {
                    choice = Some(ConfirmChoice::No);
                }
            });
        });
    choice.or_else(|| modal.should_close().then_some(ConfirmChoice::No))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_without_case_and_accents() {
        assert!(text_matches("grIglia", &["Griglia"]));
        assert!(text_matches(
            "lingue",
            &["Pollici e altre lingue arriveranno"]
        ));
        assert!(!text_matches("tema", &["Griglia"]));
    }

    #[test]
    fn shortcut_groups_follow_the_action_order() {
        let mut last = ShortcutGroup::File;
        for action in Action::all() {
            let group = action_group(action);
            let rank = |g: ShortcutGroup| match g {
                ShortcutGroup::File => 0,
                ShortcutGroup::Edit => 1,
                ShortcutGroup::View => 2,
                ShortcutGroup::Tools => 3,
                ShortcutGroup::Pages => 4,
            };
            assert!(rank(group) >= rank(last));
            last = group;
        }
    }
}
