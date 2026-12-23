// SPDX-License-Identifier: AGPL-3.0-or-later

//! Home (mockup Home.dc.html): actions, recent designs, machines and search
//! (ADR 0025, point 6). Slice U1.
//!
//! The page starts the main entry points: a new design in the largest hoop of
//! the current machine, Lettering, Divide on more hoops, Open and Batch
//! conversion. Recent files (desktop only) open with [`RicuciApp::open_path`];
//! machines can be picked to become the current one and «Aggiungi» opens
//! «Invia alla macchina». The search filters actions, machines and recents by
//! name and Enter runs the first matching result.

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin, Pos2,
    RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

use crate::actions::{Action as CommandAction, Disabled};
use crate::app::RicuciApp;
use crate::files;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::machines::MachineProfile;
use crate::pages::Page;
use crate::theme::{self, Palette};

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

const HEADER_HEIGHT: f32 = 56.0;
const ASIDE_WIDTH: f32 = 340.0;
const ACTION_GAP: f32 = 12.0;
const ACTION_COLUMNS: usize = 5;
#[cfg(not(target_arch = "wasm32"))]
const RECENT_COLUMNS: usize = 4;
#[cfg(not(target_arch = "wasm32"))]
const RECENT_GAP: f32 = 16.0;

/// The five actions of the page, in the order of the cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartKind {
    New,
    Lettering,
    MultiHoop,
    Open,
    Convert,
}

const STARTS: [StartKind; 5] = [
    StartKind::New,
    StartKind::Lettering,
    StartKind::MultiHoop,
    StartKind::Open,
    StartKind::Convert,
];

impl StartKind {
    fn title(self) -> &'static str {
        match self {
            Self::New => tr("home.action_new"),
            Self::Lettering => tr("home.action_lettering"),
            Self::MultiHoop => tr("home.action_multi_hoop"),
            Self::Open => tr("home.action_open"),
            Self::Convert => tr("home.action_convert"),
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::New => tr("home.action_new_sub"),
            Self::Lettering => tr("home.action_lettering_sub"),
            Self::MultiHoop => tr("home.action_multi_hoop_sub"),
            Self::Open => tr("home.action_open_sub"),
            Self::Convert => tr("home.action_convert_sub"),
        }
    }

    fn enabled(self, app: &RicuciApp) -> Result<(), Disabled> {
        match self {
            Self::MultiHoop => CommandAction::OpenMultiHoop.enabled(app),
            Self::New | Self::Lettering | Self::Open | Self::Convert => Ok(()),
        }
    }
}

fn start_action(kind: StartKind) -> Act {
    match kind {
        StartKind::New => Act::NewDesign,
        StartKind::Lettering => Act::Lettering,
        StartKind::MultiHoop => Act::MultiHoop,
        StartKind::Open => Act::OpenFile,
        StartKind::Convert => Act::Convert,
    }
}

/// One user choice of the page.
enum Act {
    NewDesign,
    Lettering,
    MultiHoop,
    OpenFile,
    Convert,
    #[cfg(not(target_arch = "wasm32"))]
    OpenRecent(PathBuf),
    PickMachine(u64),
    AddMachine,
    OpenSettings,
    OpenLibrary,
    BackToEditor,
}

/// What the page remembers between frames.
#[derive(Clone)]
struct State {
    last_frame: u64,
    query: String,
    /// Give the search field focus when the page opens.
    focus_search: bool,
}

impl State {
    fn fresh() -> Self {
        Self {
            last_frame: 0,
            query: String::new(),
            focus_search: true,
        }
    }
}

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_home_state")
}

#[cfg(not(target_arch = "wasm32"))]
struct RecentEntry {
    path: PathBuf,
    name: String,
    folder: String,
}

/// Shows the page.
pub fn show(ui: &mut Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_else(State::fresh);
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        state = State::fresh();
    }
    state.last_frame = frame;
    app.machines.ensure_loaded();

    let mut actions: Vec<Act> = Vec::new();
    let mut submit_search = false;
    let has_document = !app.editor.document().objects.is_empty();

    egui::Panel::top("home_header")
        .exact_size(HEADER_HEIGHT)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(16, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("app.title"))
                            .font(fonts::sans_medium(16.0))
                            .color(palette.ink),
                    )
                    .selectable(false),
                );
                let search_label = tr("home.search");
                let field = egui::TextEdit::singleline(&mut state.query)
                    .id(egui::Id::unique("home_search"))
                    .font(FontId::new(13.0, FontFamily::Proportional))
                    .text_color(palette.ink)
                    .hint_text(RichText::new(search_label).color(palette.ink3))
                    .margin(Margin::symmetric(10, 7))
                    .desired_width(360.0);
                let response = ui.add(field).accessible_name(search_label);
                if state.focus_search {
                    response.request_focus();
                    state.focus_search = false;
                }
                if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submit_search = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let settings_label = tr("page.settings");
                    if ui
                        .add(theme::small_button(settings_label))
                        .accessible_name(settings_label)
                        .clicked()
                    {
                        actions.push(Act::OpenSettings);
                    }
                    let library_label = tr("page.library");
                    if ui
                        .add(theme::small_button(library_label))
                        .accessible_name(library_label)
                        .clicked()
                    {
                        actions.push(Act::OpenLibrary);
                    }
                    if has_document {
                        let back_label = tr("page.back");
                        if ui
                            .add(theme::small_button(back_label))
                            .accessible_name(back_label)
                            .clicked()
                        {
                            actions.push(Act::BackToEditor);
                        }
                    }
                });
            });
        });

    let query = state.query.trim().to_lowercase();
    let start_kinds: Vec<StartKind> = STARTS
        .into_iter()
        .filter(|kind| query.is_empty() || contains_ignore_case(kind.title(), &query))
        .collect();
    let all_machines = app.machines.machines().to_vec();
    let machines: Vec<MachineProfile> = all_machines
        .iter()
        .filter(|machine| query.is_empty() || contains_ignore_case(&machine.name, &query))
        .cloned()
        .collect();
    let current_id = app.machines.current().map(|machine| machine.id);
    #[cfg(not(target_arch = "wasm32"))]
    let recents: Vec<RecentEntry> = app
        .recent_files()
        .iter()
        .filter_map(|path| recent_entry(path))
        .filter(|entry| query.is_empty() || contains_ignore_case(&entry.name, &query))
        .collect();
    #[cfg(not(target_arch = "wasm32"))]
    let no_recent_files = app.recent_files().is_empty();
    let total_matches = start_kinds.len() + machines.len() + {
        #[cfg(not(target_arch = "wasm32"))]
        {
            recents.len()
        }
        #[cfg(target_arch = "wasm32")]
        {
            0
        }
    };

    let first_result = first_result(&start_kinds, app);
    #[cfg(not(target_arch = "wasm32"))]
    let first_result = first_result.or_else(|| {
        recents
            .first()
            .map(|entry| Act::OpenRecent(entry.path.clone()))
    });
    let first_result =
        first_result.or_else(|| machines.first().map(|machine| Act::PickMachine(machine.id)));
    if submit_search
        && !query.is_empty()
        && let Some(action) = first_result
    {
        actions.push(action);
    }

    egui::Panel::right("home_machines")
        .exact_size(ASIDE_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.bg)
                .inner_margin(Margin::symmetric(16, 24)),
        )
        .show(ui, |ui| {
            ui.set_width((ASIDE_WIDTH - 32.0).max(80.0));
            card(ui, palette, |ui| {
                section_label(ui, palette, tr("home.machines_title"));
                ui.add_space(10.0);
                if machines.is_empty() {
                    if all_machines.is_empty() && query.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr("home.machines_empty"))
                                    .font(FontId::new(12.5, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.0);
                    }
                } else {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for machine in &machines {
                        let current = current_id == Some(machine.id);
                        let response = machine_row(ui, palette, machine, current);
                        if response.clicked() {
                            actions.push(Act::PickMachine(machine.id));
                        }
                    }
                    ui.add_space(4.0);
                }
                let add_label = tr("home.machines_add");
                let width = ui.available_width().max(80.0);
                if ui
                    .add(theme::button(add_label).min_size(Vec2::new(width, theme::BUTTON_HEIGHT)))
                    .accessible_name(add_label)
                    .clicked()
                {
                    actions.push(Act::AddMachine);
                }
            });
        });

    egui::CentralPanel::default()
        .frame(
            Frame::NONE
                .fill(palette.bg)
                .inner_margin(Margin::symmetric(40, 28)),
        )
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("home_body")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("home.title"))
                                .font(fonts::serif(44.0))
                                .color(palette.ink),
                        )
                        .selectable(false),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("home.subtitle"))
                                .font(FontId::new(14.0, FontFamily::Proportional))
                                .color(palette.ink2),
                        )
                        .wrap(),
                    );
                    ui.add_space(24.0);

                    let width = ui.available_width().max(120.0);
                    let card_w = ((width - ACTION_GAP * (ACTION_COLUMNS - 1) as f32)
                        / ACTION_COLUMNS as f32)
                        .max(150.0);
                    let mut disabled_reason: Option<&'static str> = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(ACTION_GAP, ACTION_GAP);
                        for kind in &start_kinds {
                            let reason = kind.enabled(app).err();
                            if *kind == StartKind::MultiHoop {
                                disabled_reason = reason.map(Disabled::text);
                            }
                            let enabled = reason.is_none();
                            let response = ui
                                .add_enabled_ui(enabled, |ui| {
                                    action_card(
                                        ui,
                                        palette,
                                        card_w,
                                        kind.title(),
                                        kind.subtitle(),
                                        enabled,
                                    )
                                })
                                .inner;
                            let response = match reason {
                                Some(reason) => response.on_disabled_hover_text(reason.text()),
                                None => response,
                            };
                            if enabled && response.clicked() {
                                actions.push(start_action(*kind));
                            }
                        }
                    });
                    if let Some(reason) = disabled_reason {
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(reason)
                                    .font(FontId::new(12.0, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .wrap(),
                        );
                    }

                    ui.add_space(28.0);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr("home.recent_title"))
                                    .font(fonts::sans_medium(17.0))
                                    .color(palette.ink),
                            )
                            .selectable(false),
                        );
                        ui.add_space(12.0);
                        if no_recent_files && query.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tr("home.recent_empty"))
                                        .font(FontId::new(12.5, FontFamily::Proportional))
                                        .color(palette.ink2),
                                )
                                .wrap(),
                            );
                        } else if !recents.is_empty() {
                            let recent_w = ((ui.available_width()
                                - RECENT_GAP * (RECENT_COLUMNS - 1) as f32)
                                / RECENT_COLUMNS as f32)
                                .max(150.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(RECENT_GAP, RECENT_GAP);
                                for entry in &recents {
                                    let response = recent_card(ui, palette, recent_w, entry);
                                    if response.clicked() {
                                        actions.push(Act::OpenRecent(entry.path.clone()));
                                    }
                                }
                            });
                        }
                    }
                    if !query.is_empty() && total_matches == 0 {
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr_args(
                                    "home.no_results",
                                    &[("query", state.query.trim())],
                                ))
                                .font(FontId::new(13.0, FontFamily::Proportional))
                                .color(palette.ink2),
                            )
                            .wrap(),
                        );
                    }
                    ui.add_space(24.0);
                });
        });

    for action in actions {
        match action {
            Act::NewDesign => app.request_new_design(&ctx),
            Act::Lettering => CommandAction::OpenLettering.run(app, &ctx),
            Act::MultiHoop => CommandAction::OpenMultiHoop.run(app, &ctx),
            Act::OpenFile => CommandAction::Open.run(app, &ctx),
            Act::Convert => CommandAction::OpenConvert.run(app, &ctx),
            #[cfg(not(target_arch = "wasm32"))]
            Act::OpenRecent(path) => app.open_path(&ctx, &path),
            Act::PickMachine(id) => {
                app.machines.set_current(id);
                state.focus_search = true;
            }
            Act::AddMachine => app.open_page(Page::Send),
            Act::OpenSettings => CommandAction::OpenSettings.run(app, &ctx),
            Act::OpenLibrary => CommandAction::OpenLibrary.run(app, &ctx),
            Act::BackToEditor => app.open_page(Page::Editor),
        }
        if app.page() != Page::Home {
            break;
        }
    }
    if app.page() == Page::Home {
        ctx.data_mut(|data| data.insert_temp(id, state));
    } else {
        ctx.data_mut(|data| data.remove::<State>(id));
    }
}

fn first_result(start_kinds: &[StartKind], app: &RicuciApp) -> Option<Act> {
    start_kinds
        .iter()
        .find(|kind| kind.enabled(app).is_ok())
        .map(|kind| start_action(*kind))
}

fn contains_ignore_case(text: &str, query_lower: &str) -> bool {
    text.to_lowercase().contains(query_lower)
}

#[cfg(not(target_arch = "wasm32"))]
fn recent_entry(path: &str) -> Option<RecentEntry> {
    let path_buf = PathBuf::from(path);
    let name = path_buf
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned());
    let folder = path_buf
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(RecentEntry {
        path: path_buf,
        name,
        folder,
    })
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

fn machine_meta(machine: &MachineProfile) -> String {
    let format_label = files::format_label(machine.format);
    match machine
        .hoops
        .iter()
        .max_by(|a, b| (a.width_mm * a.height_mm).total_cmp(&(b.width_mm * b.height_mm)))
    {
        Some(hoop) => tr_args(
            "home.machine_meta",
            &[
                ("format", &format_label),
                ("hoop", &hoop_size_text(hoop.width_mm, hoop.height_mm)),
            ],
        ),
        None => tr_args("home.machine_meta_no_hoop", &[("format", &format_label)]),
    }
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

fn card<R>(ui: &mut Ui, palette: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width().max(80.0);
    Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.line))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width((width - 32.0).max(40.0));
            ui.spacing_mut().item_spacing.y = 6.0;
            add(ui)
        })
        .inner
}

fn paint_line(
    painter: &egui::Painter,
    left: f32,
    center_y: f32,
    width: f32,
    text: &str,
    font: FontId,
    color: Color32,
) {
    if width < 4.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = painter.layout_job(job);
    let top = center_y - galley.size().y * 0.5;
    painter.galley(Pos2::new(left, top), galley, color);
}

fn action_card(
    ui: &mut Ui,
    palette: &Palette,
    width: f32,
    title: &str,
    subtitle: &str,
    enabled: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 126.0), Sense::click());
    let radius = CornerRadius::same(theme::CARD_RADIUS);
    let fill = if response.hovered() && enabled {
        palette.panel
    } else {
        palette.panel_solid
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(
            1.0,
            if response.hovered() && enabled {
                palette.ink3
            } else {
                palette.line
            },
        ),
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
    let ink = if enabled { palette.ink } else { palette.ink3 };
    let ink2 = if enabled { palette.ink2 } else { palette.ink3 };
    paint_line(
        ui.painter(),
        inner.left(),
        inner.top() + 14.0,
        inner.width(),
        title,
        fonts::sans_medium(14.0),
        ink,
    );
    let galley = ui.painter().layout(
        subtitle.to_owned(),
        FontId::new(12.5, FontFamily::Proportional),
        ink2,
        inner.width(),
    );
    ui.painter()
        .galley(Pos2::new(inner.left(), inner.top() + 34.0), galley, ink2);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, false, title));
    response.accessible_name(title.to_owned())
}

fn machine_row(
    ui: &mut Ui,
    palette: &Palette,
    machine: &MachineProfile,
    current: bool,
) -> egui::Response {
    let width = ui.available_width().max(80.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 54.0), Sense::click());
    let radius = CornerRadius::same(10);
    let fill = if current {
        palette.sel
    } else if response.hovered() {
        palette.bg2
    } else {
        palette.panel_solid
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        if current {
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
    let dot = Pos2::new(rect.left() + 16.0, rect.top() + 20.0);
    ui.painter()
        .circle_filled(dot, 4.0, if current { palette.acc } else { palette.ink3 });
    let left = rect.left() + 30.0;
    paint_line(
        ui.painter(),
        left,
        rect.top() + 19.0,
        rect.width() - 42.0,
        &machine.name,
        fonts::sans_medium(13.5),
        palette.ink,
    );
    paint_line(
        ui.painter(),
        left,
        rect.top() + 38.0,
        rect.width() - 42.0,
        &machine_meta(machine),
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, current, &machine.name));
    response.accessible_name(machine.name.clone())
}

#[cfg(not(target_arch = "wasm32"))]
fn recent_card(ui: &mut Ui, palette: &Palette, width: f32, entry: &RecentEntry) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 86.0), Sense::click());
    let radius = CornerRadius::same(12);
    let fill = if response.hovered() {
        palette.panel
    } else {
        palette.panel_solid
    };
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(
            1.0,
            if response.hovered() {
                palette.ink3
            } else {
                palette.line
            },
        ),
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
    let inner = rect.shrink(14.0);
    paint_line(
        ui.painter(),
        inner.left(),
        inner.top() + 12.0,
        inner.width(),
        &entry.name,
        fonts::sans_medium(13.5),
        palette.ink,
    );
    paint_line(
        ui.painter(),
        inner.left(),
        inner.top() + 40.0,
        inner.width(),
        &entry.folder,
        FontId::new(10.5, FontFamily::Monospace),
        palette.ink2,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, false, &entry.name));
    response.accessible_name(entry.name.clone())
}
