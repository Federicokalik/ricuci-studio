// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Sequenza tab of the Expert mode: the objects in sewing order, grouped
//! by thread, with selection, move up and down, and «Ottimizza ordine»
//! (ADR 0015, point 4). The P5 slice P writes it.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText, Role, Sense,
    Stroke, Ui, Vec2, WidgetInfo,
};
use ricuci_doc::{Command, CommandKind, ObjectId};

use crate::editor::Editor;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::icons::{self, data};
use crate::panels::widgets;
use crate::theme::{self, Palette};

struct Row {
    id: ObjectId,
    name: String,
    type_name: &'static str,
    color_key: Option<u32>,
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
    let rows = snapshot(editor);
    let changes = rows
        .iter()
        .map(|row| row.run)
        .max()
        .unwrap_or(0)
        .saturating_sub(1);

    let summary = tr_args(
        "sequence.summary",
        &[
            ("objects", &format::count(rows.len())),
            ("changes", &format::count(changes)),
        ],
    );
    let optimal = optimal_order(&rows);
    let current: Vec<ObjectId> = rows.iter().map(|row| row.id).collect();
    let already_optimal = optimal == current;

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
                let command = Command::Reorder { order: optimal };
                run(editor, command, CommandKind::Reorder);
            }
        });
    });
    ui.add_space(6.0);
    ui.separator();

    if rows.is_empty() {
        ui.add_space(10.0);
        widgets::muted_text(ui, &p, tr("sequence.empty"));
        return;
    }

    let mut shown_run = 0_usize;
    for (index, row) in rows.iter().enumerate() {
        if row.run != shown_run {
            shown_run = row.run;
            group_header(ui, &p, row);
        }
        row_ui(ui, &p, editor, &rows, index, row);
    }
}

fn snapshot(editor: &Editor) -> Vec<Row> {
    let doc = editor.document();
    let mut rows = Vec::with_capacity(doc.objects.len());
    let mut run = 0_usize;
    let mut previous: Option<Option<u32>> = None;
    for obj in &doc.objects {
        let key = widgets::thread_key(obj);
        if previous != Some(key) {
            run += 1;
            previous = Some(key);
        }
        rows.push(Row {
            id: obj.id,
            name: obj.name.clone(),
            type_name: widgets::object_type_name(obj),
            color_key: key,
            color: widgets::thread_color(obj.thread.as_ref()),
            thread_name: widgets::thread_display_name(obj.thread.as_ref()),
            run,
            points: widgets::object_points(editor, obj.id),
        });
    }
    rows
}

/// Stable order by first use of the thread colour: the `optOrder` of the
/// mockup.
fn optimal_order(rows: &[Row]) -> Vec<ObjectId> {
    let mut indexed: Vec<(usize, usize, ObjectId)> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let first = rows
                .iter()
                .position(|other| other.color_key == row.color_key)
                .unwrap_or(i);
            (first, i, row.id)
        })
        .collect();
    indexed.sort_by_key(|(first, i, _)| (*first, *i));
    indexed.into_iter().map(|(_, _, id)| id).collect()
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

fn row_ui(ui: &mut Ui, p: &Palette, editor: &mut Editor, rows: &[Row], index: usize, row: &Row) {
    let selected = editor.is_selected(row.id);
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
                if response.clicked() {
                    if ui.input(|input| input.modifiers.shift) {
                        editor.toggle_selection(row.id);
                    } else {
                        editor.set_selection(vec![row.id]);
                    }
                }

                let up_label = widgets::move_up_label(&row.name);
                let up_enabled = index > 0;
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
                if up.clicked() && up_enabled {
                    move_row(editor, rows, index, index - 1);
                }

                let down_label = widgets::move_down_label(&row.name);
                let down_enabled = index + 1 < rows.len();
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
                if down.clicked() && down_enabled {
                    move_row(editor, rows, index, index + 1);
                }
            });
        });
}

fn move_row(editor: &mut Editor, rows: &[Row], from: usize, to: usize) {
    if from >= rows.len() || to >= rows.len() {
        return;
    }
    let mut order: Vec<ObjectId> = rows.iter().map(|row| row.id).collect();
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
