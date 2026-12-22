// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Sequenza tab of the Expert mode: the objects in sewing order, grouped
//! by thread, with selection, move up and down, and «Ottimizza ordine»
//! (ADR 0015, point 4). The P5 slice P writes it.
//!
//! Only the rows in view are drawn: a design can have thousands of objects.

use std::collections::HashSet;
use std::ops::Range;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Response, RichText,
    Role, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo,
};
use ricuci_doc::{Command, CommandKind, ObjectId};

use crate::editor::Editor;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::icons::{self, data};
use crate::panels::widgets;
use crate::theme::{self, Palette};

/// Space above and below the view where the rows are drawn too, points: Tab
/// always finds the next row.
const OVERSCAN_PT: f32 = 100.0;

/// Heights in the list, with the space after each, as last drawn. All the
/// rows have the same content; the frame of a selected one has a stroke.
#[derive(Clone, Copy, Debug)]
struct Extents {
    header: f32,
    row: f32,
    selected: f32,
}

impl Default for Extents {
    /// Near the true ones, which are known after the first frame.
    fn default() -> Self {
        Self {
            header: 28.0,
            row: 40.0,
            selected: 42.0,
        }
    }
}

impl Extents {
    fn differ(self, other: Self) -> bool {
        let far = |a: f32, b: f32| (a - b).abs() > 0.01;
        far(self.header, other.header)
            || far(self.row, other.row)
            || far(self.selected, other.selected)
    }
}

/// An object in the list, drawn with the header of its colour when it is the
/// first of its run.
struct Row {
    id: ObjectId,
    /// Place in the sewing order.
    index: usize,
    /// Top of the row, or of its header, from the top of the list, points.
    top: f32,
    first_of_run: bool,
    last: bool,
    selected: bool,
    name: String,
    type_name: &'static str,
    color: Color32,
    thread_name: String,
    run: usize,
    points: usize,
}

/// Draws the Sequenza tab into `ui`; changes go through the editor's
/// commands.
pub fn show(ui: &mut Ui, editor: &mut Editor) {
    let p = theme::palette_of(ui);
    crate::panels::properties::commit_pending(ui, editor);
    let _ = editor.refresh();
    let objects = editor.document().objects.len();
    let mut colours = 0_usize;
    let mut previous = None;
    for object in &editor.document().objects {
        let key = widgets::thread_key(object);
        if previous != Some(key) {
            colours += 1;
            previous = Some(key);
        }
    }
    let changes = colours.saturating_sub(1);

    let summary = tr_args(
        "sequence.summary",
        &[
            ("objects", &format::count(objects)),
            ("changes", &format::count(changes)),
        ],
    );
    let optimal = editor.optimal_order();
    let already_optimal = optimal.iter().copied().eq(editor
        .document()
        .objects
        .iter()
        .map(|object| object.id));

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            RichText::new(summary)
                .font(FontId::new(11.0, FontFamily::Monospace))
                .color(p.ink2),
        );
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            let label = tr("sequence.optimize");
            let response = ui
                .add_enabled(!already_optimal, theme::small_button(label))
                .accessible_name(label);
            if response.clicked() && !already_optimal {
                let command = Command::Reorder {
                    order: optimal.as_ref().clone(),
                };
                run(editor, command, CommandKind::Reorder);
            }
        });
    });
    ui.add_space(6.0);
    ui.separator();

    if objects == 0 {
        ui.add_space(10.0);
        widgets::muted_text(ui, &p, tr("sequence.empty"));
        return;
    }
    show_rows(ui, &p, editor);
}

/// Draws the rows in view, and leaves the space of the others.
fn show_rows(ui: &mut Ui, p: &Palette, editor: &mut Editor) {
    let extents_id = ui.scope_id().with("sequence_extents");
    let extents: Extents = ui
        .data(|data| data.get_temp(extents_id))
        .unwrap_or_default();
    let mut measured = extents;
    let start = ui.cursor().top();
    let clip = ui.clip_rect();
    let view = (clip.top() - start - OVERSCAN_PT)..(clip.bottom() - start + OVERSCAN_PT);
    let (rows, end) = rows_in_view(editor, extents, &view);
    let base = ui.scope_id();
    for row in &rows {
        let gap = start + row.top - ui.cursor().top();
        if gap > 0.0 {
            ui.add_space(gap);
        }
        // An id of its own: the automatic ones count the rows drawn before,
        // and would change while the list scrolls.
        let builder = UiBuilder::new().scope_id(base.with(("sequence_row", row.index)));
        let top = ui.cursor().top();
        let mut header = 0.0;
        ui.scope_builder(builder, |ui| {
            if row.first_of_run {
                group_header(ui, p, row);
                header = ui.cursor().top() - top;
                measured.header = header;
            }
            row_ui(ui, p, editor, row);
        });
        let extent = ui.cursor().top() - top - header;
        if row.selected {
            measured.selected = extent;
        } else {
            measured.row = extent;
        }
    }
    let gap = start + end - ui.cursor().top();
    if gap > 0.0 {
        ui.add_space(gap);
    }
    if measured.differ(extents) {
        ui.data_mut(|data| data.insert_temp(extents_id, measured));
        ui.ctx().request_repaint();
    }
}

/// The rows that touch `view`, in points from the top of the list, and the
/// height of the whole list.
fn rows_in_view(editor: &Editor, extents: Extents, view: &Range<f32>) -> (Vec<Row>, f32) {
    let selected: HashSet<ObjectId> = editor.selection().iter().copied().collect();
    let objects = &editor.document().objects;
    let mut rows = Vec::new();
    let mut run = 0_usize;
    let mut previous = None;
    // The sum of thousands of heights: `f32` would drift.
    let mut top = 0.0_f64;
    for (index, object) in objects.iter().enumerate() {
        let key = widgets::thread_key(object);
        let first_of_run = previous != Some(key);
        let selected = selected.contains(&object.id);
        let mut height = if selected {
            extents.selected
        } else {
            extents.row
        };
        if first_of_run {
            run += 1;
            previous = Some(key);
            height += extents.header;
        }
        let bottom = top + f64::from(height);
        if bottom >= f64::from(view.start) && top <= f64::from(view.end) {
            rows.push(Row {
                id: object.id,
                index,
                top: top as f32,
                first_of_run,
                last: index + 1 == objects.len(),
                selected,
                name: object.name.clone(),
                type_name: widgets::object_type_name(object),
                color: widgets::thread_color(object.thread.as_ref()),
                thread_name: widgets::thread_display_name(object.thread.as_ref()),
                run,
                points: widgets::object_points(editor, object.id),
            });
        }
        top = bottom;
    }
    (rows, top as f32)
}

/// A row reached with the keyboard comes into view, and the next ones with it.
fn follow_focus(ui: &Ui, response: &Response) {
    if response.gained_focus() && !ui.clip_rect().contains_rect(response.rect) {
        response.scroll_to_me(None);
    }
}

fn group_header(ui: &mut Ui, p: &Palette, row: &Row) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 7.0, row.color);
        ui.painter()
            .circle_stroke(rect.center(), 7.0, Stroke::new(1.0, p.line2));
        let text = tr_args(
            "sequence.color_group",
            &[("run", &row.run.to_string()), ("name", &row.thread_name)],
        );
        ui.label(
            RichText::new(text)
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        );
    });
}

fn row_ui(ui: &mut Ui, p: &Palette, editor: &mut Editor, row: &Row) {
    let selected = row.selected;
    let background = if selected {
        p.sel
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0, p.acc)
    } else {
        Stroke::NONE
    };
    egui::Frame::NONE
        .fill(background)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(4, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (handle_rect, _) =
                    ui.allocate_exact_size(Vec2::new(12.0, 14.0), Sense::hover());
                icons::paint(ui.painter(), handle_rect, &data::DRAG_HANDLE, p.ink3);

                let buttons_w = 26.0 * 2.0;
                let gaps = 4.0 * 3.0;
                let main_w = (ui.available_width() - 12.0 - buttons_w - gaps - 4.0).max(60.0);
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(main_w, 28.0), Sense::click());
                let painter = ui.painter();
                painter.text(
                    egui::pos2(rect.left() + 4.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &row.name,
                    fonts::sans_medium(13.0),
                    p.ink,
                );
                let meta = tr_args(
                    "sequence.row_meta",
                    &[
                        ("type", row.type_name),
                        ("points", &format::count(row.points)),
                    ],
                );
                painter.text(
                    egui::pos2(rect.right() - 2.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    meta,
                    FontId::new(11.0, FontFamily::Proportional),
                    p.ink2,
                );
                response.widget_info(|| {
                    WidgetInfo::selected(Role::Button, true, selected, row.name.as_str())
                });
                if response.has_focus() {
                    painter.rect_stroke(
                        rect.expand(1.0),
                        CornerRadius::same(7),
                        Stroke::new(theme::FOCUS_WIDTH, p.acc),
                        egui::StrokeKind::Outside,
                    );
                }
                follow_focus(ui, &response);
                if response.clicked() {
                    if ui.input(|input| input.modifiers.shift) {
                        editor.toggle_selection(row.id);
                    } else {
                        editor.set_selection(vec![row.id]);
                    }
                }

                let up_label = widgets::move_up_label(&row.name);
                let up_enabled = row.index > 0;
                let up = ui
                    .add_enabled_ui(up_enabled, |ui| {
                        icons::icon_button(
                            ui,
                            p,
                            &data::MOVE_UP,
                            &up_label,
                            &up_label,
                            Vec2::splat(26.0),
                            false,
                            None,
                        )
                    })
                    .inner;
                follow_focus(ui, &up);
                if up.clicked() && up_enabled {
                    move_row(editor, row.index, row.index - 1);
                }

                let down_label = widgets::move_down_label(&row.name);
                let down_enabled = !row.last;
                let down = ui
                    .add_enabled_ui(down_enabled, |ui| {
                        icons::icon_button(
                            ui,
                            p,
                            &data::MOVE_DOWN,
                            &down_label,
                            &down_label,
                            Vec2::splat(26.0),
                            false,
                            None,
                        )
                    })
                    .inner;
                follow_focus(ui, &down);
                if down.clicked() && down_enabled {
                    move_row(editor, row.index, row.index + 1);
                }
            });
        });
}

fn move_row(editor: &mut Editor, from: usize, to: usize) {
    let objects = &editor.document().objects;
    if from >= objects.len() || to >= objects.len() {
        return;
    }
    let mut order: Vec<ObjectId> = objects.iter().map(|object| object.id).collect();
    if let Some(id) = order.get(from).copied() {
        order.remove(from);
        order.insert(to, id);
        run(editor, Command::Reorder { order }, CommandKind::Reorder);
    }
}

fn run(editor: &mut Editor, command: Command, kind: CommandKind) {
    if let Err(err) = editor.execute_as(command, kind) {
        log::warn!("sequence command failed: {err}");
    } else {
        let _ = editor.refresh();
    }
}
