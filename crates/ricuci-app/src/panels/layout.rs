// SPDX-License-Identifier: AGPL-3.0-or-later

//! Layout and contents of the panels of the editor (ADR 0015, point 1).
//!
//! Measures come from the `// layout` block of `Main.dc.html`: the docked
//! layout has a 52 px header, an 80 or 56 px tool bar, a 340 px right panel, a
//! 128 px Trama and a 28 px status bar; the floating layout keeps the canvas
//! full window and puts the same panels as rounded cards 12 px from the edges.

use eframe::egui::{self, CornerRadius, Painter, Rect, Stroke, StrokeKind, Ui, Vec2};

use crate::editor::{Editor, Mode, ShapeKind, Tool};
use crate::i18n::{tr, tr_args};
use crate::icons::{self, data, extra};
use crate::pages::Page;
use crate::panels::{check, glass, properties, sequence};
use crate::theme::{self, Palette};

/// Height of the header, in points.
pub const HEADER_HEIGHT: f32 = 52.0;
/// Width of the tool bar in Simple and in Expert, in points.
pub const TOOLS_SIMPLE_WIDTH: f32 = 80.0;
/// Width of the tool bar in Expert, in points.
pub const TOOLS_EXPERT_WIDTH: f32 = 56.0;
/// Width of the right panel, in points.
pub const RIGHT_WIDTH: f32 = 340.0;
/// Height of the Trama, in points.
pub const TRAMA_HEIGHT: f32 = 128.0;
/// Height of the docked status bar, in points.
pub const STATUS_HEIGHT: f32 = 28.0;
/// Height of the floating status pill, in points.
pub const FLOAT_STATUS_HEIGHT: f32 = 30.0;
/// Distance of the floating cards from the edges of the window, in points.
pub const FLOAT_MARGIN: f32 = 12.0;
/// Corner radius of the floating header, in points.
pub const FLOAT_HEADER_RADIUS: u8 = 16;
/// Corner radius of the floating panels, in points.
pub const FLOAT_PANEL_RADIUS: u8 = 18;

/// Height of a tool button in Simple and in Expert.
const TOOL_HEIGHT_SIMPLE: f32 = 54.0;
const TOOL_HEIGHT_EXPERT: f32 = 40.0;
/// Width of a tool button in Simple and in Expert (inside the tool bar).
const TOOL_WIDTH_SIMPLE: f32 = 66.0;
const TOOL_WIDTH_EXPERT: f32 = 42.0;
/// Vertical gap between the tool buttons.
const TOOL_GAP: f32 = 3.0;
/// Vertical padding of the tool bar.
pub const TOOLS_PADDING: f32 = 8.0;
/// Height of an option button under a tool (shape kinds, smooth curves).
const OPTION_HEIGHT_SIMPLE: f32 = 38.0;
const OPTION_HEIGHT_EXPERT: f32 = 28.0;
/// Gap between the tools and the options of the active tool.
const OPTION_GAP: f32 = 6.0;
/// Height of the polygon sides field.
const SIDES_HEIGHT: f32 = 24.0;

/// Width of the tool bar in `mode`.
#[must_use]
pub const fn tools_width(mode: Mode) -> f32 {
    match mode {
        Mode::Simple => TOOLS_SIMPLE_WIDTH,
        Mode::Expert => TOOLS_EXPERT_WIDTH,
    }
}

/// Width of a tool button in `mode`.
#[must_use]
pub const fn tool_width(mode: Mode) -> f32 {
    match mode {
        Mode::Simple => TOOL_WIDTH_SIMPLE,
        Mode::Expert => TOOL_WIDTH_EXPERT,
    }
}

/// Height of a tool button in `mode`.
#[must_use]
pub const fn tool_height(mode: Mode) -> f32 {
    match mode {
        Mode::Simple => TOOL_HEIGHT_SIMPLE,
        Mode::Expert => TOOL_HEIGHT_EXPERT,
    }
}

/// Height of the tools in the floating card.
#[must_use]
pub fn tool_bar_height(mode: Mode, tool: Tool, shape_kind: ShapeKind) -> f32 {
    let count = Tool::ALL.iter().filter(|t| t.available_in(mode)).count() as f32;
    let button_h = tool_height(mode);
    let mut height = 2.0 * TOOLS_PADDING + count * button_h + (count - 1.0).max(0.0) * TOOL_GAP;
    let option_h = match mode {
        Mode::Simple => OPTION_HEIGHT_SIMPLE,
        Mode::Expert => OPTION_HEIGHT_EXPERT,
    };
    match tool {
        Tool::Shapes => {
            // The shapes sit in a grid of two columns.
            let rows = ShapeKind::ALL.len().div_ceil(2) as f32;
            height += OPTION_GAP + rows * option_h + (rows - 1.0) * TOOL_GAP;
            if shape_kind == ShapeKind::Polygon {
                height += OPTION_GAP + SIDES_HEIGHT;
            }
        }
        Tool::Line | Tool::Column | Tool::Fill => {
            height += OPTION_GAP + option_h;
        }
        _ => {}
    }
    // The links to the pages (P7, P8): Testo, Appliqué, Più telai.
    height + OPTION_GAP + PAGE_LINKS.len() as f32 * button_h + TOOL_GAP
}

/// The pages the tool bar links to, in order (mockup `Main.dc.html`).
pub const PAGE_LINKS: [Page; 3] = [Page::Lettering, Page::Applique, Page::MultiHoop];

/// Visible name of a page link.
#[must_use]
pub fn page_link_name(page: Page) -> &'static str {
    match page {
        Page::Editor => tr("page.editor"),
        Page::Lettering => tr("link.text"),
        Page::Applique => tr("link.applique"),
        Page::MultiHoop => tr("link.multi_hoop"),
        Page::Production => tr("page.production"),
        Page::Send => tr("page.send"),
        Page::Queue => tr("page.queue"),
        Page::Print => tr("page.print"),
        Page::Home => tr("page.home"),
        Page::FirstStart => tr("page.first_start"),
        Page::Library => tr("page.library"),
        Page::Convert => tr("page.convert"),
        Page::History => tr("page.history"),
        Page::Settings => tr("page.settings"),
    }
}

/// Accessible name and tooltip of a page link, with its key.
#[must_use]
pub fn page_link_tooltip(page: Page) -> String {
    match page {
        Page::Editor => tr("page.editor").to_owned(),
        Page::Lettering => tr_args("link.text_tooltip", &[("key", "T")]),
        Page::Applique => tr_args("link.applique_tooltip", &[("key", "P")]),
        Page::MultiHoop => tr_args("link.multi_hoop_tooltip", &[("key", "G")]),
        Page::Production => tr("page.production").to_owned(),
        Page::Send => tr("page.send").to_owned(),
        Page::Queue => tr("page.queue").to_owned(),
        Page::Print => tr("page.print").to_owned(),
        Page::Home => tr("page.home").to_owned(),
        Page::FirstStart => tr("page.first_start").to_owned(),
        Page::Library => tr("page.library").to_owned(),
        Page::Convert => tr("page.convert").to_owned(),
        Page::History => tr("page.history").to_owned(),
        Page::Settings => tr("page.settings").to_owned(),
    }
}

fn page_icon(page: Page) -> &'static data::Icon {
    match page {
        Page::Editor | Page::Lettering => &data::LINK_TEXT,
        Page::Applique => &data::LINK_APPLIQUE,
        Page::MultiHoop => &data::LINK_MULTI_HOOP,
        // No bar link: the header, the check card and the palette open them.
        Page::Production
        | Page::Send
        | Page::Queue
        | Page::Print
        | Page::Home
        | Page::FirstStart
        | Page::Library
        | Page::Convert
        | Page::History
        | Page::Settings => &data::LINK_TEXT,
    }
}

/// The rectangles of the floating panels in a window of `window`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatingRects {
    /// Header card.
    pub header: Rect,
    /// Tool bar card.
    pub tools: Rect,
    /// Right panel card.
    pub right: Rect,
    /// Trama card.
    pub trama: Rect,
    /// Status pill.
    pub status: Rect,
}

/// Rectangles of the floating cards: 12 px from the edges, 52 px header on
/// top, the tool bar at its left, the right panel at the right and the Trama
/// at the bottom (mockup `L` floating).
#[must_use]
pub fn floating_rects(window: Rect, mode: Mode, tools_height: f32) -> FloatingRects {
    let tools_w = tools_width(mode);
    let top = window.top() + FLOAT_MARGIN;
    let below_header = top + HEADER_HEIGHT + FLOAT_MARGIN;
    let left_lane = window.left() + FLOAT_MARGIN + tools_w + FLOAT_MARGIN;
    let right_edge = window.right() - FLOAT_MARGIN - RIGHT_WIDTH - FLOAT_MARGIN;
    let lane_width = (right_edge - left_lane).max(0.0);
    FloatingRects {
        header: Rect::from_min_size(
            egui::pos2(window.left() + FLOAT_MARGIN, top),
            Vec2::new(
                (window.width() - 2.0 * FLOAT_MARGIN).max(0.0),
                HEADER_HEIGHT,
            ),
        ),
        tools: Rect::from_min_size(
            egui::pos2(window.left() + FLOAT_MARGIN, below_header),
            Vec2::new(tools_w, tools_height),
        ),
        right: Rect::from_min_max(
            egui::pos2(window.right() - FLOAT_MARGIN - RIGHT_WIDTH, below_header),
            egui::pos2(
                window.right() - FLOAT_MARGIN,
                window.bottom() - FLOAT_MARGIN,
            ),
        ),
        trama: Rect::from_min_size(
            egui::pos2(left_lane, window.bottom() - FLOAT_MARGIN - TRAMA_HEIGHT),
            Vec2::new(lane_width, TRAMA_HEIGHT),
        ),
        status: Rect::from_min_size(
            egui::pos2(left_lane, below_header),
            Vec2::new(lane_width, FLOAT_STATUS_HEIGHT),
        ),
    }
}

/// Paints the backdrop and the border of a floating card.
pub fn paint_card(painter: &Painter, rect: Rect, radius: u8, p: &Palette) {
    let corner = CornerRadius::same(radius);
    glass::paint_backdrop(painter, rect, corner, p.glass);
    painter.rect_stroke(rect, corner, Stroke::new(1.0, p.line), StrokeKind::Inside);
}

/// The tab of the right panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RightTab {
    /// Properties of the selection or of the empty hoop.
    #[default]
    Properties,
    /// Sewing order, Expert only.
    Sequence,
    /// Sewing check, Expert only (ADR 0017, point 7).
    Check,
}

/// Visible and accessible label of a tab.
#[must_use]
pub fn tab_label(tab: RightTab) -> &'static str {
    match tab {
        RightTab::Properties => tr("panel.properties"),
        RightTab::Sequence => tr("panel.sequence"),
        RightTab::Check => tr("panel.check"),
    }
}

/// Draws the right panel: the tabs (Sequenza and Controllo only in Expert) and
/// the active tab; in Simple the other tabs fall back to Proprietà and the
/// «Prima di ricamare» card follows it. `reveal_check` scrolls the Simple card
/// into view once, after a click on the status bar semaphore.
pub fn right_panel(
    ui: &mut Ui,
    _palette: &Palette,
    tab: &mut RightTab,
    editor: &mut Editor,
    density_map: &mut bool,
    reveal_check: &mut bool,
) {
    let expert = editor.mode == Mode::Expert;
    if !expert && *tab != RightTab::Properties {
        *tab = RightTab::Properties;
    }
    if expert {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for value in [RightTab::Properties, RightTab::Sequence, RightTab::Check] {
                let label = tab_label(value);
                let response = ui
                    .add(theme::small_button(label).selected(*tab == value))
                    .accessible_name(label);
                if response.clicked() {
                    *tab = value;
                }
            }
        });
        ui.add_space(6.0);
        ui.separator();
    } else {
        ui.add_space(8.0);
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| match *tab {
            RightTab::Sequence if expert => sequence::show(ui, editor),
            RightTab::Check if expert => check::show(ui, editor, density_map),
            _ => {
                properties::show(ui, editor);
                if !expert {
                    let rect = check::simple_card(ui, editor);
                    if std::mem::take(reveal_check) {
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                    }
                }
            }
        });
}

/// Name of a tool.
#[must_use]
pub fn tool_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => tr("tool.select"),
        Tool::Pan => tr("tool.pan"),
        Tool::Nodes => tr("tool.nodes"),
        Tool::Line => tr("tool.line"),
        Tool::Column => tr("tool.column"),
        Tool::Fill => tr("tool.fill"),
        Tool::Shapes => tr("tool.shapes"),
        Tool::Measure => tr("tool.measure"),
    }
}

/// Shortcut letter of a tool.
#[must_use]
pub const fn tool_key(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => "V",
        Tool::Pan => "H",
        Tool::Nodes => "A",
        Tool::Line => "R",
        Tool::Column => "S",
        Tool::Fill => "F",
        Tool::Shapes => "U",
        Tool::Measure => "M",
    }
}

/// Tooltip text: «Seleziona (V)».
#[must_use]
pub fn tool_tooltip(tool: Tool) -> String {
    tr_args(
        "tool.accessible",
        &[("name", tool_name(tool)), ("key", tool_key(tool))],
    )
}

/// Accessible name of the tool button: the visible name in Simple, «Nodo (A)»
/// in Expert.
#[must_use]
pub fn tool_accessible(tool: Tool, mode: Mode) -> String {
    match mode {
        Mode::Simple => tool_name(tool).to_owned(),
        Mode::Expert => tool_tooltip(tool),
    }
}

/// Icon of a tool.
#[must_use]
pub fn tool_icon(tool: Tool) -> &'static data::Icon {
    match tool {
        Tool::Select => &data::TOOL_SELECT,
        Tool::Pan => &data::TOOL_PAN,
        Tool::Nodes => &data::TOOL_NODES,
        Tool::Line => &data::TOOL_LINE,
        Tool::Column => &data::TOOL_COLUMN,
        Tool::Fill => &data::TOOL_FILL,
        Tool::Shapes => &data::TOOL_SHAPES,
        Tool::Measure => &data::TOOL_MEASURE,
    }
}

/// Name of a shape kind.
#[must_use]
pub fn shape_name(kind: ShapeKind) -> &'static str {
    match kind {
        ShapeKind::Rectangle => tr("tool.shape_rectangle"),
        ShapeKind::Ellipse => tr("tool.shape_ellipse"),
        ShapeKind::Polygon => tr("tool.shape_polygon"),
        ShapeKind::Heart => tr("tool.shape_heart"),
        ShapeKind::Star => tr("tool.shape_star"),
        ShapeKind::Ring => tr("tool.shape_ring"),
    }
}

/// Icon of a shape kind.
#[must_use]
pub fn shape_icon(kind: ShapeKind) -> &'static data::Icon {
    match kind {
        ShapeKind::Rectangle => &extra::SHAPE_RECTANGLE,
        ShapeKind::Ellipse => &extra::SHAPE_ELLIPSE,
        ShapeKind::Polygon => &extra::SHAPE_POLYGON,
        ShapeKind::Heart => &extra::SHAPE_HEART,
        ShapeKind::Star => &extra::SHAPE_STAR,
        ShapeKind::Ring => &extra::SHAPE_RING,
    }
}

/// Draws the tool bar: the tools available in the mode, the options of the
/// active tool, then the links to the pages. Returns the page whose link was
/// clicked.
pub fn tool_bar(ui: &mut Ui, palette: &Palette, editor: &mut Editor) -> Option<Page> {
    let mut opened = None;
    let mode = editor.mode;
    let width = tool_width(mode);
    let height = tool_height(mode);
    let option_height = match mode {
        Mode::Simple => OPTION_HEIGHT_SIMPLE,
        Mode::Expert => OPTION_HEIGHT_EXPERT,
    };
    let with_caption = mode == Mode::Simple;
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, TOOL_GAP);
        for tool in Tool::ALL.into_iter().filter(|t| t.available_in(mode)) {
            let selected = editor.tool == tool;
            let accessible = tool_accessible(tool, mode);
            let tooltip = tool_tooltip(tool);
            let caption = with_caption.then(|| tool_name(tool));
            let response = icons::icon_button(
                ui,
                palette,
                tool_icon(tool),
                &accessible,
                &tooltip,
                Vec2::new(width, height),
                selected,
                caption,
            );
            if response.clicked() {
                editor.tool = tool;
            }
        }
        if editor.tool == Tool::Shapes {
            ui.add_space(OPTION_GAP - TOOL_GAP);
            let gap = TOOL_GAP;
            let cell_w = ((ui.available_width() - gap) / 2.0).max(16.0);
            for row in ShapeKind::ALL.chunks(2) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for &kind in row {
                        let label = shape_name(kind);
                        let caption = (with_caption && cell_w >= 56.0).then_some(label);
                        let response = icons::icon_button(
                            ui,
                            palette,
                            shape_icon(kind),
                            label,
                            label,
                            Vec2::new(cell_w, option_height),
                            editor.shape_kind == kind,
                            caption,
                        );
                        if response.clicked() {
                            editor.shape_kind = kind;
                        }
                    }
                });
            }
            if editor.shape_kind == ShapeKind::Polygon {
                ui.add_space(OPTION_GAP - TOOL_GAP);
                let label = tr("tool.polygon_sides");
                let response = ui
                    .add_sized(
                        [width, SIDES_HEIGHT],
                        egui::DragValue::new(&mut editor.polygon_sides).range(3..=12),
                    )
                    .on_hover_text(label);
                response.accessible_name(label);
            }
        }
        if matches!(editor.tool, Tool::Line | Tool::Column | Tool::Fill) {
            ui.add_space(OPTION_GAP - TOOL_GAP);
            let label = tr("tool.smooth_curves");
            // The full label does not fit under the icon: a short caption,
            // the full label stays the name and the tooltip.
            let caption = with_caption.then_some(tr("tool.smooth_curves_short"));
            let response = icons::icon_button(
                ui,
                palette,
                &extra::SMOOTH_CURVE,
                label,
                label,
                Vec2::new(width, option_height),
                editor.smooth_curves,
                caption,
            );
            if response.clicked() {
                editor.smooth_curves = !editor.smooth_curves;
            }
        }
        ui.add_space(OPTION_GAP - TOOL_GAP);
        ui.separator();
        for page in PAGE_LINKS {
            let tooltip = page_link_tooltip(page);
            let caption = with_caption.then(|| page_link_name(page));
            let response = icons::icon_button(
                ui,
                palette,
                page_icon(page),
                &tooltip,
                &tooltip,
                Vec2::new(width, height),
                false,
                caption,
            );
            if response.clicked() {
                opened = Some(page);
            }
        }
    });
    opened
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_cards_sit_twelve_points_from_the_edges() {
        let window = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1440.0, 900.0));
        let simple = floating_rects(
            window,
            Mode::Simple,
            tool_bar_height(Mode::Simple, Tool::Select, ShapeKind::Rectangle),
        );
        assert_eq!(simple.header.min, egui::pos2(12.0, 12.0));
        assert_eq!(simple.header.size(), Vec2::new(1416.0, 52.0));
        assert_eq!(simple.tools.min, egui::pos2(12.0, 76.0));
        assert_eq!(simple.tools.width(), 80.0);
        assert_eq!(simple.right.min, egui::pos2(1440.0 - 12.0 - 340.0, 76.0));
        assert_eq!(simple.right.bottom(), 900.0 - 12.0);
        assert_eq!(simple.trama.width(), 1440.0 - 80.0 - 24.0 - 340.0 - 24.0);
        assert_eq!(simple.trama.height(), 128.0);
        assert_eq!(simple.trama.bottom(), 900.0 - 12.0);
        assert_eq!(simple.status.min, egui::pos2(104.0, 76.0));
        assert_eq!(simple.status.height(), 30.0);

        let expert = floating_rects(window, Mode::Expert, 200.0);
        assert_eq!(expert.tools.width(), 56.0);
        assert_eq!(expert.status.min.x, 12.0 + 56.0 + 12.0);
    }

    #[test]
    fn the_tool_bar_grows_for_the_options_of_the_active_tool() {
        let base = tool_bar_height(Mode::Simple, Tool::Select, ShapeKind::Rectangle);
        let line = tool_bar_height(Mode::Simple, Tool::Line, ShapeKind::Rectangle);
        let shapes = tool_bar_height(Mode::Simple, Tool::Shapes, ShapeKind::Polygon);
        assert!(line > base);
        assert!(shapes > line);
        assert_eq!(tools_width(Mode::Simple), 80.0);
        assert_eq!(tools_width(Mode::Expert), 56.0);
    }
}
