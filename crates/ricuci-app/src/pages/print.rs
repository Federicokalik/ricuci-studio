// SPDX-License-Identifier: AGPL-3.0-or-later

//! Placement print (ADR 0024, mockup `Stampa.dc.html`): where the design goes
//! on the garment, the options of the template, copies per sheet, paper, the
//! scale preview of the sheet, «Esporta PDF» and «Stampa».
//!
//! The sheet is built once per change of the options, the garment or the
//! document generation; a frame with the same sheet only paints the cached
//! pages (`sheet_view::paint_page`). The PDF exported or printed is made from
//! the same [`Sheet`] the preview shows.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Pos2, Rect,
    Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use ricuci_doc::machine::Command as MachineCommand;
use ricuci_doc::{Document, FALLBACK_PALETTE, MachineDesign, ObjectBody};
use ricuci_print::{
    Garment, Paper, PlacementInput, PlacementLabels, PlacementOptions, PrintError, Sheet,
    placement_sheet, to_pdf,
};

use crate::app::RicuciApp;
use crate::files::{self, PrintFailure};
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::icons;
use crate::icons::data::{self, Icon, IconPart};
use crate::pages::Page;
use crate::panels::{check, widgets};
use crate::sheet_view;
use crate::theme::{self, Palette};

const LEFT_WIDTH: f32 = 340.0;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_print_state")
}

/// A small icon of a position on the garment, drawn on a 44 grid.
static ICON_SHIRT: Icon = Icon {
    name: "print_shirt",
    view: [44.0, 44.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M14 6 L19 4 C20.5 7 23.5 7 25 4 L30 6 L38 14 L33 19 L30 16 L30 38 L14 38 L14 16 L11 19 L6 14 Z",
    )],
};

static ICON_POCKET: Icon = Icon {
    name: "print_pocket",
    view: [44.0, 44.0],
    dash: None,
    fill: false,
    parts: &[
        IconPart::Path(
            "M14 6 L19 4 C20.5 7 23.5 7 25 4 L30 6 L38 14 L33 19 L30 16 L30 38 L14 38 L14 16 L11 19 L6 14 Z",
        ),
        IconPart::Path("M25 15 H32 V23 H25 Z"),
    ],
};

static ICON_BACK: Icon = Icon {
    name: "print_back",
    view: [44.0, 44.0],
    dash: None,
    fill: false,
    parts: &[
        IconPart::Path(
            "M14 6 L19 4 C20.5 7 23.5 7 25 4 L30 6 L38 14 L33 19 L30 16 L30 38 L14 38 L14 16 L11 19 L6 14 Z",
        ),
        IconPart::Path("M22 9 L22 38"),
    ],
};

static ICON_SLEEVE: Icon = Icon {
    name: "print_sleeve",
    view: [44.0, 44.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M8 10 L30 6 L38 30 L20 36 Z")],
};

static ICON_CAP: Icon = Icon {
    name: "print_cap",
    view: [44.0, 44.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path(
        "M6 30 C8 14 14 10 22 10 C30 10 36 14 38 30 Z M2 30 H42",
    )],
};

static ICON_FREE: Icon = Icon {
    name: "print_free",
    view: [44.0, 44.0],
    dash: None,
    fill: false,
    parts: &[IconPart::Path("M8 8 H36 V36 H8 Z")],
};

/// The six positions, in the order of the mockup, with the point of the
/// icon that marks the design.
static SPOTS: [(Garment, &Icon, [f32; 2]); 6] = [
    (Garment::Chest, &ICON_SHIRT, [17.0, 17.0]),
    (Garment::Pocket, &ICON_POCKET, [28.5, 19.0]),
    (Garment::Back, &ICON_BACK, [22.0, 20.0]),
    (Garment::Sleeve, &ICON_SLEEVE, [24.0, 19.0]),
    (Garment::Cap, &ICON_CAP, [22.0, 22.0]),
    (Garment::Free, &ICON_FREE, [22.0, 22.0]),
];

/// What identifies a cached sheet: the document generation and the choices
/// of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SheetKey {
    generation: u64,
    options: PlacementOptions,
    garment: Garment,
}

/// Persistent state of the page between frames.
#[derive(Clone, Debug)]
struct State {
    last_frame: u64,
    options: PlacementOptions,
    garment: Garment,
    page: usize,
    key: Option<SheetKey>,
    sheet: Arc<Sheet>,
    error: Option<PrintError>,
}

impl State {
    fn fresh() -> Self {
        Self {
            last_frame: 0,
            options: PlacementOptions::default(),
            garment: Garment::default(),
            page: 0,
            key: None,
            sheet: Arc::new(Sheet::default()),
            error: None,
        }
    }

    /// Builds the sheet when the generation, the options or the garment
    /// changed; otherwise keeps the cached one.
    fn sync_sheet(&mut self, editor: &crate::editor::Editor, document_name: &str) {
        let key = SheetKey {
            generation: editor.generation(),
            options: self.options,
            garment: self.garment,
        };
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let input = placement_input(
            editor.document(),
            &editor.output().design,
            document_name,
            self.options,
            self.garment,
        );
        match placement_sheet(&input) {
            Ok(sheet) => {
                self.sheet = Arc::new(sheet);
                self.error = None;
            }
            Err(err) => {
                log::error!("placement sheet failed: {err}");
                self.sheet = Arc::new(Sheet::default());
                self.error = Some(err);
            }
        }
        let count = self.sheet.pages.len();
        self.page = if count == 0 {
            0
        } else {
            self.page.min(count - 1)
        };
    }
}

/// The input of the 1:1 print built from `document` and its `design`: pure,
/// deterministic, without UI state. `garment` chooses the position and its
/// advice; `options` are the choices of the page.
#[must_use]
pub fn placement_input(
    document: &Document,
    design: &MachineDesign,
    document_name: &str,
    options: PlacementOptions,
    garment: Garment,
) -> PlacementInput {
    let block_colors = if design.threads.is_empty() {
        FALLBACK_PALETTE.to_vec()
    } else {
        design
            .threads
            .iter()
            .map(|thread| thread.rgb & 0x00FF_FFFF)
            .collect()
    };
    let labels = PlacementLabels {
        up: tr("print.label_up").to_owned(),
        needle_center: tr("print.label_needle_center").to_owned(),
        control: tr("print.label_control").to_owned(),
        print_at_100: tr("print.label_print_at_100").to_owned(),
        paper_line: tr("print.label_paper_line").to_owned(),
        page: tr("print.label_page").to_owned(),
    };
    PlacementInput {
        options,
        labels,
        caption: [
            document_name.to_owned(),
            caption_detail(document, design, garment),
        ],
        garment,
        design: design.clone(),
        block_colors,
        outlines: closed_outlines(document),
        hoop_mm: Some([document.hoop.width_mm, document.hoop.height_mm]),
    }
}

/// The line under the design name: «93 × 111 MM · 11.864 PT · TELAIO
/// 130 × 180 · PETTO SINISTRO».
fn caption_detail(document: &Document, design: &MachineDesign, garment: Garment) -> String {
    let extents = design.extents();
    let width = format::length(extents.width() / 10.0);
    let height = format::length(extents.height() / 10.0);
    let stitches = design
        .records
        .iter()
        .filter(|record| record.command == MachineCommand::Stitch)
        .count();
    let stitches = format::count(stitches);
    let hoop_w = format::length(document.hoop.width_mm);
    let hoop_h = format::length(document.hoop.height_mm);
    let position = garment_label(garment).to_uppercase();
    tr_args(
        "print.caption_detail",
        &[
            ("width", &width),
            ("height", &height),
            ("stitches", &stitches),
            ("hoop_w", &hoop_w),
            ("hoop_h", &hoop_h),
            ("position", &position),
        ],
    )
}

/// Flattened rings of the closed shapes of the document and of their
/// contours, in model millimetres (y up, origin on the needle centre).
fn closed_outlines(document: &Document) -> Vec<Vec<[f64; 2]>> {
    const TOLERANCE_MM: f64 = 0.05;
    let mut rings = Vec::new();
    for object in &document.objects {
        let ObjectBody::Shape {
            shape, contours, ..
        } = &object.body
        else {
            continue;
        };
        for contour in std::iter::once(shape).chain(contours.iter().map(|c| &c.shape)) {
            if !contour.closed {
                continue;
            }
            let Some(points) = contour.outline(TOLERANCE_MM) else {
                continue;
            };
            let mut ring: Vec<[f64; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
            if ring.len() >= 2 && ring.first() == ring.last() {
                ring.pop();
            }
            if ring.len() >= 2 {
                rings.push(ring);
            }
        }
    }
    rings
}

fn garment_label(garment: Garment) -> &'static str {
    match garment {
        Garment::Chest => tr("print.pos_chest"),
        Garment::Pocket => tr("print.pos_pocket"),
        Garment::Back => tr("print.pos_back"),
        Garment::Sleeve => tr("print.pos_sleeve"),
        Garment::Cap => tr("print.pos_cap"),
        Garment::Free => tr("print.pos_free"),
    }
}

fn garment_hint(garment: Garment) -> &'static str {
    match garment {
        Garment::Chest => tr("print.pos_chest_hint"),
        Garment::Pocket => tr("print.pos_pocket_hint"),
        Garment::Back => tr("print.pos_back_hint"),
        Garment::Sleeve => tr("print.pos_sleeve_hint"),
        Garment::Cap => tr("print.pos_cap_hint"),
        Garment::Free => tr("print.pos_free_hint"),
    }
}

fn pdf_file_name(document_name: &str) -> String {
    let native = files::proposed_native_name(document_name);
    let stem = native.strip_suffix(".ric").unwrap_or(&native);
    format!("{stem}.pdf")
}

/// Shows the page; «Torna al disegno» and Esc go back to the editor.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    app.editor.refresh();
    let frame = ctx.cumulative_frame_nr();
    let id = state_id();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(id))
        .unwrap_or_else(State::fresh);
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        state = State::fresh();
    }
    state.last_frame = frame;

    let has_design = !app.editor().document().objects.is_empty();
    let mut header_action: Option<HeaderAction> = None;
    let leave = super::page_header(ui, app, palette, "print_header", tr("page.print"), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let reason = tr("command.reason_empty_design");
        let print_label = tr("print.print");
        let print = ui
            .add_enabled(has_design, primary_button(palette, print_label))
            .accessible_name(print_label);
        let print = if has_design {
            print
        } else {
            print.on_disabled_hover_text(reason)
        };
        if print.clicked() && has_design {
            header_action = Some(HeaderAction::Print);
        }
        let export_label = tr("print.export");
        let export = ui
            .add_enabled(has_design, theme::button(export_label))
            .accessible_name(export_label);
        let export = if has_design {
            export
        } else {
            export.on_disabled_hover_text(reason)
        };
        if export.clicked() && has_design {
            header_action = Some(HeaderAction::Export);
        }
    });

    egui::Panel::left("print_left")
        .exact_size(LEFT_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(20, 16)),
        )
        .show(ui, |ui| {
            ui.set_width((LEFT_WIDTH - 40.0).max(40.0));
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| left_contents(ui, &mut state, palette));
        });

    let document_name = app.document_name().to_owned();
    state.sync_sheet(app.editor(), &document_name);

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(palette.stage))
        .show(ui, |ui| center_contents(ui, &mut state, palette));

    if leave {
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }
    if let Some(action) = header_action {
        handle_action(action, &state, app, &ctx);
    }
    ctx.data_mut(|data| data.insert_temp(id, state));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderAction {
    Print,
    Export,
}

fn handle_action(action: HeaderAction, state: &State, app: &mut RicuciApp, ctx: &egui::Context) {
    if state.error.is_some() {
        app.show_notice(tr("print.error_pdf").to_owned(), true);
        return;
    }
    let bytes = match to_pdf(&state.sheet, &fonts::sheet_fonts()) {
        Ok(bytes) => bytes,
        Err(err) => {
            log::error!("print pdf failed: {err}");
            app.show_notice(tr("print.error_pdf").to_owned(), true);
            return;
        }
    };
    let name = pdf_file_name(app.document_name());
    match action {
        HeaderAction::Export => app.save_pdf(ctx, name, bytes),
        HeaderAction::Print => match files::print_pdf(&name, &bytes) {
            Ok(()) => {}
            Err(PrintFailure::Write) => {
                app.show_notice(tr("print.error_print_write").to_owned(), true);
            }
            Err(PrintFailure::NoViewer) => {
                app.show_notice(tr("print.error_print_viewer").to_owned(), true);
            }
        },
    }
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

fn section_label(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        )
        .selectable(false),
    );
}

fn left_contents(ui: &mut Ui, state: &mut State, p: &Palette) {
    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);

    section_label(ui, p, tr("print.section_position"));
    let gap = 8.0;
    let cell = ((ui.available_width() - 2.0 * gap) / 3.0).max(40.0);
    for row in SPOTS.chunks(3) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &(garment, icon, marker) in row {
                let label = garment_label(garment);
                let selected = state.garment == garment;
                let response = spot_tile(ui, p, label, icon, marker, selected, cell);
                if response.clicked() && !selected {
                    state.garment = garment;
                }
            }
        });
    }
    widgets::muted_text(ui, p, garment_hint(state.garment));

    ui.add_space(6.0);
    section_label(ui, p, tr("print.section_options"));
    let options: [(&str, &mut bool); 6] = [
        (tr("print.opt_outline"), &mut state.options.outline_only),
        (tr("print.opt_axes"), &mut state.options.axes),
        (tr("print.opt_hoop"), &mut state.options.hoop),
        (tr("print.opt_ruler"), &mut state.options.ruler),
        (tr("print.opt_labels"), &mut state.options.labels),
        (tr("print.opt_colors"), &mut state.options.colors),
    ];
    for (label, value) in options {
        if widgets::switch_row(ui, p, label, *value, true).clicked() {
            *value = !*value;
        }
    }

    ui.add_space(6.0);
    section_label(ui, p, tr("print.section_copies"));
    let button_gap = 4.0;
    let button_w = ((ui.available_width() - button_gap) / 2.0).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = button_gap;
        for (copies, label) in [
            (1_u8, tr("print.copies_one")),
            (4_u8, tr("print.copies_four")),
        ] {
            let selected = state.options.copies == copies;
            let response = ui
                .add_sized(
                    [button_w, theme::SMALL_BUTTON_HEIGHT],
                    theme::small_button(label).selected(selected),
                )
                .accessible_name(label);
            if response.clicked() && !selected {
                state.options.copies = copies;
            }
        }
    });
    widgets::muted_text(ui, p, tr("print.copies_hint"));

    ui.add_space(6.0);
    section_label(ui, p, tr("print.section_paper"));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = button_gap;
        for (paper, label) in [
            (Paper::A4, tr("print.paper_a4")),
            (Paper::Letter, tr("print.paper_letter")),
        ] {
            let selected = state.options.paper == paper;
            let response = ui
                .add_sized(
                    [button_w, theme::SMALL_BUTTON_HEIGHT],
                    theme::small_button(label).selected(selected),
                )
                .accessible_name(label);
            if response.clicked() && !selected {
                state.options.paper = paper;
            }
        }
    });

    ui.add_space(6.0);
    let width = ui.available_width();
    Frame::NONE
        .fill(p.panel_solid)
        .stroke(Stroke::new(1.0, p.line2))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width((width - 24.0).max(40.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.vertical(|ui| {
                    let _ = check::badge_widget(ui, tr("print.important_badge"), p.warn);
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("print.important_text"))
                            .font(FontId::new(12.0, FontFamily::Proportional))
                            .color(p.ink),
                    )
                    .wrap(),
                );
            });
        });
}

fn spot_tile(
    ui: &mut Ui,
    p: &Palette,
    label: &str,
    icon: &Icon,
    marker: [f32; 2],
    selected: bool,
    width: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 78.0), Sense::click());
    let radius = CornerRadius::same(10);
    let (bg, border) = if selected {
        (p.sel, Stroke::new(1.5, p.acc))
    } else if response.hovered() {
        (p.bg2, Stroke::new(1.0, p.ink3))
    } else {
        (p.panel_solid, Stroke::new(1.0, p.line2))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, bg);
    painter.rect_stroke(rect, radius, border, StrokeKind::Inside);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Outside,
        );
    }
    let color = if selected { p.acc } else { p.ink };
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.top() + 28.0),
        Vec2::splat(44.0),
    );
    icons::paint(painter, icon_rect, icon, color);
    icons::path::paint_circle(
        painter,
        icon_rect,
        [44.0, 44.0],
        marker[0],
        marker[1],
        3.4,
        p.acc,
        0.0,
        true,
    );
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 10.0),
        Align2::CENTER_CENTER,
        label,
        FontId::new(10.5, FontFamily::Proportional),
        color,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    response.accessible_name(label.to_owned())
}

fn center_contents(ui: &mut Ui, state: &mut State, p: &Palette) {
    let rect = ui.available_rect_before_wrap();
    let count = state.sheet.pages.len();
    if count == 0 {
        return;
    }
    let index = state.page.min(count - 1);
    state.page = index;
    let multi = count > 1;
    let bottom = if multi { 48.0 } else { 30.0 };
    let preview_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 24.0, rect.top() + 16.0),
        Pos2::new(rect.right() - 24.0, rect.bottom() - bottom),
    );
    let preview_label = tr("print.preview_name");
    let response = ui.interact(
        preview_rect,
        ui.scope_id().with("print_preview"),
        Sense::hover(),
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, preview_label));
    let _ = response.accessible_name(preview_label.to_owned());
    if let Some(page) = state.sheet.pages.get(index) {
        sheet_view::paint_page(ui.painter(), preview_rect, page, p);
    }
    let painter = ui.painter();
    let caption = match state.options.paper {
        Paper::A4 => tr("print.paper_caption_a4"),
        Paper::Letter => tr("print.paper_caption_letter"),
    };
    painter.text(
        Pos2::new(rect.right() - 18.0, rect.bottom() - 14.0),
        Align2::RIGHT_CENTER,
        caption,
        FontId::new(11.0, FontFamily::Monospace),
        p.ink2,
    );
    if !multi {
        return;
    }
    let text = tr_args(
        "print.page_of",
        &[
            ("page", &(index + 1).to_string()),
            ("pages", &count.to_string()),
        ],
    );
    let label_w = painter
        .layout_no_wrap(text.clone(), fonts::sans_medium(12.0), p.ink2)
        .size()
        .x;
    let total = 28.0 + 12.0 + label_w + 12.0 + 28.0;
    let nav_rect = Rect::from_center_size(
        Pos2::new(rect.center().x, rect.bottom() - 20.0),
        Vec2::new(rect.width(), 28.0),
    );
    let builder = egui::UiBuilder::new()
        .max_rect(nav_rect)
        .layout(Layout::left_to_right(Align::Center));
    let mut previous = false;
    let mut next = false;
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(((nav_rect.width() - total) / 2.0).max(0.0));
        let back = nav_button(ui, p, &data::PREV_COLOR, tr("print.prev_page"), index > 0);
        if back.clicked() && index > 0 {
            previous = true;
        }
        ui.add_space(12.0);
        ui.add(
            egui::Label::new(
                RichText::new(text)
                    .font(fonts::sans_medium(12.0))
                    .color(p.ink2),
            )
            .selectable(false),
        );
        ui.add_space(12.0);
        let forward = nav_button(
            ui,
            p,
            &data::NEXT_COLOR,
            tr("print.next_page"),
            index + 1 < count,
        );
        if forward.clicked() && index + 1 < count {
            next = true;
        }
    });
    if previous {
        state.page = index.saturating_sub(1);
    }
    if next {
        state.page = (index + 1).min(count - 1);
    }
}

fn nav_button(ui: &mut Ui, p: &Palette, icon: &Icon, label: &str, enabled: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let radius = CornerRadius::same(7);
    let color = if !enabled {
        p.ink3
    } else if response.hovered() {
        p.ink
    } else {
        p.ink2
    };
    let painter = ui.painter();
    if enabled && response.hovered() {
        painter.rect_filled(rect, radius, p.bg2);
    }
    if enabled && response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, p.acc),
            StrokeKind::Outside,
        );
    }
    icons::paint(
        painter,
        Rect::from_center_size(rect.center(), Vec2::splat(15.0)),
        icon,
        color,
    );
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, false, label));
    let response = response.accessible_name(label.to_owned());
    if enabled {
        response.on_hover_text(label)
    } else {
        response
    }
}
