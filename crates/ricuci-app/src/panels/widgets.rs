// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared widgets and helpers of the Proprietà and Sequenza tabs (ADR 0015,
//! point 4 and 6): gestures with preview and one undo step, thread swatches,
//! switches and Italian number parsing.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Role, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo,
};
use ricuci_doc::{
    Bounds, Command, CommandError, CommandKind, Object, ObjectId, StitchKind, Thread,
};

use crate::editor::Editor;
use crate::fonts;
use crate::i18n::{tr, tr_args};
use crate::theme::{self, Palette};
use crate::threads;

/// A gesture of the properties panel: a preview in the history that becomes
/// one step when the pointer is released or the field loses focus (ADR 0013,
/// point 7).
#[derive(Debug, Clone, Default)]
pub struct Gesture {
    active: Option<CommandKind>,
    bounds: Option<Bounds>,
}

impl Gesture {
    /// The gesture is active: a preview is in the history.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Forgets the gesture when the editor no longer has a preview (Undo,
    /// Redo or another command).
    pub fn sync(&mut self, editor: &Editor) {
        if self.active.is_some() && !editor.in_preview() {
            self.active = None;
            self.bounds = None;
        }
    }

    /// Remembers the bounds of the selection before a transform gesture.
    pub fn set_bounds_baseline(&mut self, bounds: Bounds) {
        if self.bounds.is_none() {
            self.bounds = Some(bounds);
        }
    }

    /// The bounds of the selection before a transform gesture.
    #[must_use]
    pub fn bounds_baseline(&self) -> Option<Bounds> {
        self.bounds
    }

    /// Shows `command` as the preview of this gesture.
    pub fn preview(&mut self, editor: &mut Editor, command: Command, kind: CommandKind) -> bool {
        match editor.preview(command) {
            Ok(()) => {
                self.active = Some(kind);
                let _ = editor.refresh();
                true
            }
            Err(err) => {
                log::warn!("properties preview failed: {err}");
                self.active = None;
                self.bounds = None;
                false
            }
        }
    }

    /// Records the preview as one step `kind`.
    pub fn finish(&mut self, editor: &mut Editor) {
        if let Some(kind) = self.active.take()
            && editor.in_preview()
        {
            editor.commit(Some(kind));
            let _ = editor.refresh();
        }
        self.bounds = None;
    }

    /// Ends the gesture and puts the document back.
    pub fn cancel(&mut self, editor: &mut Editor) {
        if self.active.take().is_some() && editor.in_preview() {
            editor.cancel();
        }
        self.bounds = None;
    }
}

/// Ends any active gesture and applies `command` as one step labelled `kind`.
pub fn run_direct(
    editor: &mut Editor,
    gesture: &mut Gesture,
    command: Command,
    kind: CommandKind,
) -> Result<(), CommandError> {
    gesture.finish(editor);
    let result = editor.execute_as(command, kind);
    match &result {
        Ok(()) => {
            let _ = editor.refresh();
        }
        Err(err) => log::warn!("properties command failed: {err}"),
    }
    result
}

/// A gesture of a drag value or text field ends on release, on focus loss or
/// when a value changed by assistive technology without focus.
#[must_use]
pub fn drag_value_ended(response: &Response) -> bool {
    response.drag_stopped()
        || response.lost_focus()
        || (response.changed()
            && !response.has_focus()
            && !response.is_pointer_button_down_on()
            && !response.dragged())
}

/// A gesture of a slider ends on release or when its value changed without
/// the pointer or the keyboard holding it.
#[must_use]
pub fn slider_ended(response: &Response) -> bool {
    response.drag_stopped()
        || response.lost_focus()
        || (response.changed() && !response.is_pointer_button_down_on() && !response.dragged())
}

/// An Italian number: comma decimals and the true minus sign, tolerant of
/// spaces and of the unit suffixes.
#[must_use]
pub fn parse_number(text: &str) -> Option<f64> {
    let cleaned = text.trim().replace('\u{2212}', "-").replace(',', ".");
    let cleaned = cleaned.trim_end_matches(|c: char| {
        c.is_whitespace() || c == 'm' || c == '°' || c == '%' || c == 'l'
    });
    cleaned.trim().parse::<f64>().ok()
}

/// `rgb` as `0xRRGGBB` becomes a colour.
#[must_use]
pub fn color_of(rgb: u32) -> Color32 {
    Color32::from_rgb(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

/// Colour of an object's thread; neutral grey for a block without a thread.
#[must_use]
pub fn thread_color(thread: Option<&Thread>) -> Color32 {
    thread.map_or_else(|| color_of(0x8E_8A_80), |t| color_of(t.rgb & 0x00FF_FFFF))
}

/// The name of a thread: the palette name, the description of an imported
/// thread, or its hexadecimal colour.
#[must_use]
pub fn thread_display_name(thread: Option<&Thread>) -> String {
    let Some(thread) = thread else {
        return tr("props.no_thread").to_owned();
    };
    let rgb = thread.rgb & 0x00FF_FFFF;
    if let Some(index) = (0..threads::len()).find(|&i| threads::rgb(i) == rgb) {
        return threads::name(index).to_owned();
    }
    if let Some(name) = thread
        .description
        .as_ref()
        .filter(|name| !name.trim().is_empty())
    {
        return name.clone();
    }
    format!("#{rgb:06X}")
}

/// The key of a thread colour for grouping consecutive objects.
#[must_use]
pub fn thread_key(obj: &Object) -> Option<u32> {
    obj.thread.as_ref().map(|t| t.rgb & 0x00FF_FFFF)
}

/// Visible and accessible name of a stitch type.
#[must_use]
pub fn stitch_kind_name(kind: StitchKind) -> &'static str {
    match kind {
        StitchKind::Running => tr("stitch.running"),
        StitchKind::Satin => tr("stitch.satin"),
        StitchKind::Fill => tr("stitch.fill"),
        StitchKind::Applique => tr("stitch.applique"),
    }
}

/// Visible name of a stitch block.
#[must_use]
pub fn block_name() -> &'static str {
    tr("stitch.block")
}

/// The stitch type of `obj`, or `None` for a stitch block or a text.
#[must_use]
pub fn stitch_kind_of(obj: &Object) -> Option<StitchKind> {
    match &obj.body {
        ricuci_doc::ObjectBody::Shape { stitch, .. } => Some(stitch.kind()),
        ricuci_doc::ObjectBody::StitchBlock { .. } | ricuci_doc::ObjectBody::Text(_) => None,
    }
}

/// Name of the stitch type of `obj`, «Testo» or the block name.
#[must_use]
pub fn object_type_name(obj: &Object) -> &'static str {
    match &obj.body {
        ricuci_doc::ObjectBody::Text(_) => tr("stitch.text"),
        _ => stitch_kind_of(obj).map_or_else(block_name, stitch_kind_name),
    }
}

/// Number of mesh instances of the object `id`, from the current mesh.
#[must_use]
pub fn object_points(editor: &Editor, id: ObjectId) -> usize {
    editor.stitch_count(id)
}

/// A button with a colour swatch of `size` points and an accessible name.
pub fn swatch_button(
    ui: &mut Ui,
    palette: &Palette,
    rgb: u32,
    name: &str,
    selected: bool,
    size: Vec2,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    let radius = (size.x.min(size.y) * 0.5 - 2.0).max(2.0);
    let painter = ui.painter();
    let color = color_of(rgb);
    if selected {
        painter.circle_filled(rect.center(), radius + 2.0, palette.sel);
        painter.circle_stroke(rect.center(), radius + 1.0, Stroke::new(1.6, palette.acc));
    } else if enabled && response.hovered() {
        painter.circle_stroke(rect.center(), radius + 1.0, Stroke::new(1.0, palette.ink3));
    }
    painter.circle_filled(rect.center(), radius, color);
    painter.circle_stroke(rect.center(), radius, Stroke::new(1.0, palette.line2));
    if response.has_focus() {
        painter.circle_stroke(
            rect.center(),
            radius + 3.0,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, selected, name));
    response
}

/// A switch row with its label on the left and the switch on the right; the
/// whole row is the clickable control with the switch role.
pub fn switch_row(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    checked: bool,
    enabled: bool,
) -> Response {
    let width = ui.available_width().max(40.0);
    let height = 28.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let active = enabled && ui.is_enabled();
    let response = if active {
        response
    } else {
        response.on_hover_text(tr("props.disabled_control"))
    };
    let painter = ui.painter();
    let text_color = if active { palette.ink } else { palette.ink3 };
    painter.text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        label,
        FontId::new(13.0, egui::FontFamily::Proportional),
        text_color,
    );
    let track = Rect::from_center_size(
        egui::pos2(rect.right() - 18.0, rect.center().y),
        Vec2::new(34.0, 18.0),
    );
    let track_color = if !active {
        palette.line
    } else if checked {
        palette.acc
    } else {
        palette.line2
    };
    painter.rect_filled(track, CornerRadius::same(9), track_color);
    let knob_x = if checked {
        track.right() - 9.0
    } else {
        track.left() + 9.0
    };
    painter.circle_filled(
        egui::pos2(knob_x, track.center().y),
        6.0,
        if active {
            palette.panel_solid
        } else {
            palette.ink3
        },
    );
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(6),
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, active, checked, label));
    response
}

/// A bordered error box in the `err` colour with `message`.
pub fn error_box(ui: &mut Ui, palette: &Palette, message: &str) {
    egui::Frame::NONE
        .fill(palette.panel_solid)
        .stroke(Stroke::new(1.0, palette.err))
        .corner_radius(CornerRadius::same(theme::FIELD_RADIUS))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 20.0).max(40.0));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(message)
                        .color(palette.err)
                        .font(fonts::sans_medium(12.5)),
                )
                .wrap(),
            );
        });
}

/// A muted explanatory line, wrapped in the panel width.
pub fn muted_text(ui: &mut Ui, palette: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .color(palette.ink2)
                .font(FontId::new(12.0, egui::FontFamily::Proportional)),
        )
        .wrap(),
    );
}

/// Paints `text` with the caption style of the mockup in a rect of `width`.
pub fn caption(ui: &mut Ui, palette: &Palette, text: &str) {
    let width = ui.available_width().max(20.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 16.0), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        text,
        fonts::sans_medium(10.5),
        palette.ink2,
    );
}

/// Paints a single line of text and returns its rect; used inside custom rows.
pub fn paint_text(
    painter: &egui::Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) {
    painter.text(pos, align, text, font, color);
}

/// Label of the "move to first" button of `name` in the Sequenza list.
#[must_use]
pub fn move_up_label(name: &str) -> String {
    tr_args("sequence.move_up_name", &[("name", name)])
}

/// Label of the "move down" button of `name` in the Sequenza list.
#[must_use]
pub fn move_down_label(name: &str) -> String {
    tr_args("sequence.move_down_name", &[("name", name)])
}
