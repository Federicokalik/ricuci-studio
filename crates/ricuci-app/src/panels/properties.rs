// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Proprietà tab: what the selection is and its attributes, applied to
//! the selected objects (ADR 0015, point 4). The P5 slice P writes it.
//!
//! - Nothing selected: the empty state of `Nuovo.dc.html`, the thread of the
//!   new objects and the hoop.
//! - One or more objects: name, kind, stitches and size; position and size;
//!   thread; stitch type; column width; Quality (Simple); the parameters of
//!   the Expert mode; the node kind with the Nodes tool.
//! - A shape without stitches shows why (`Editor::stitch_error`).

use std::collections::HashMap;
use std::ops::RangeInclusive;

use eframe::egui::{self, Align, Color32, FontFamily, FontId, Label, Layout, RichText, Ui};
use ricuci_doc::{
    Bounds, Command, CommandKind, Document, Fabric, FillParams, FontRef, NodeKind, Object,
    ObjectBody, ObjectId, Quality, RunningParams, SatinFillParams, SatinParams, Shape, StitchCache,
    StitchKind, StitchSpec, TextLayout, TextSpec, TextStitch, Thread, TransformOp, Vec2,
};

use crate::actions;
use crate::editor::{Editor, Mode, Tool};
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::icons::{self, data};
use crate::panels::widgets::{self, Gesture};
use crate::theme::{self, Palette};
use crate::threads;

const MAX_HOOP_MM: f64 = 4_000.0;
const MAX_COORD_MM: f64 = 2_000.0;

#[derive(Debug, Clone)]
struct PropsState {
    gesture: Gesture,
    text_gesture: Gesture,
    custom_rgb: [u8; 3],
}

impl Default for PropsState {
    fn default() -> Self {
        Self {
            gesture: Gesture::default(),
            text_gesture: Gesture::default(),
            custom_rgb: [0xD9, 0x4F, 0x45],
        }
    }
}

/// Draws the Proprietà tab into `ui`; changes go through the editor's
/// commands.
pub fn show(ui: &mut egui::Ui, editor: &mut Editor) {
    let palette = theme::palette_of(ui);
    let state_id = egui::Id::unique("ricuci_properties_state");
    let mut state = ui
        .data(|data| data.get_temp::<PropsState>(state_id))
        .unwrap_or_default();
    state.gesture.sync(editor);
    state.text_gesture.sync(editor);
    let _ = editor.refresh();

    let selection = editor.selection().to_vec();
    if selection.is_empty() {
        if state.gesture.is_active() {
            state.gesture.finish(editor);
        }
        empty_state(ui, &palette, editor, &mut state);
    } else {
        selected_state(ui, &palette, editor, &selection, &mut state);
    }

    state.gesture.sync(editor);
    state.text_gesture.sync(editor);
    let _ = editor.refresh();
    ui.data_mut(|data| data.insert_temp(state_id, state));
}

/// Records any gesture still in preview when the Proprietà tab is hidden, for
/// example after a click on the Sequenza tab.
pub(crate) fn commit_pending(ui: &mut Ui, editor: &mut Editor) {
    let state_id = egui::Id::unique("ricuci_properties_state");
    if let Some(mut state) = ui.data(|data| data.get_temp::<PropsState>(state_id)) {
        state.gesture.sync(editor);
        state.text_gesture.sync(editor);
        if state.gesture.is_active() {
            state.gesture.finish(editor);
        }
        if state.text_gesture.is_active() {
            state.text_gesture.finish(editor);
        }
        ui.data_mut(|data| data.insert_temp(state_id, state));
    }
}

/// The panel without a selection: the empty state of the mockup, the thread
/// of new objects and the hoop.
fn empty_state(ui: &mut Ui, p: &Palette, editor: &mut Editor, state: &mut PropsState) {
    let empty_doc = editor.document().objects.is_empty();
    let (cap, title, hint) = if empty_doc {
        (
            tr("props.empty_hoop_cap"),
            tr("props.empty_hoop_title"),
            tr("props.empty_hoop_hint"),
        )
    } else {
        (
            tr("props.empty_selection_cap"),
            tr("props.empty_selection_title"),
            tr("props.empty_selection_hint"),
        )
    };
    ui.add_space(4.0);
    ui.label(
        RichText::new(cap)
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
    );
    ui.label(
        RichText::new(title)
            .font(fonts::sans_medium(20.0))
            .color(p.ink),
    );
    ui.add_space(2.0);
    ui.add(
        Label::new(
            RichText::new(hint)
                .font(FontId::new(12.5, FontFamily::Proportional))
                .color(p.ink2),
        )
        .wrap(),
    );
    ui.add_space(14.0);

    ui.label(
        RichText::new(tr("props.new_thread"))
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
    );
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(7.0, 7.0);
        for index in 0..threads::len() {
            let swatch = threads::thread(index);
            let selected = editor.new_thread == swatch;
            let name = threads::name(index);
            if widgets::swatch_button(
                ui,
                p,
                threads::rgb(index),
                name,
                selected,
                egui::vec2(28.0, 28.0),
            )
            .clicked()
            {
                editor.new_thread = swatch;
            }
        }
    });
    ui.add_space(14.0);
    ui.separator();
    ui.add_space(10.0);
    ui.label(
        RichText::new(tr("props.hoop"))
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
    );
    ui.add_space(4.0);
    show_hoop_fields(ui, p, editor, &mut state.gesture);
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(10.0);
    show_fabric_field(ui, p, editor, &mut state.gesture);
}

/// Name of a fabric in the interface, from the `[fabric]` table.
#[must_use]
pub fn fabric_name(fabric: Fabric) -> &'static str {
    match fabric {
        Fabric::Cotton => tr("fabric.cotton"),
        Fabric::Linen => tr("fabric.linen"),
        Fabric::Denim => tr("fabric.denim"),
        Fabric::Fleece => tr("fabric.fleece"),
        Fabric::Felt => tr("fabric.felt"),
        Fabric::Terry => tr("fabric.terry"),
    }
}

/// The «Tessuto» menu of the design without a selection: «Nessuno» and the six
/// fabrics. The choice is one `SetProduction` step and keeps the rest of the
/// production data.
fn show_fabric_field(ui: &mut Ui, p: &Palette, editor: &mut Editor, gesture: &mut Gesture) {
    let current = editor.document().production.fabric;
    widgets::caption(ui, p, tr("fabric.label"));
    ui.add_space(4.0);
    let selected = current.map_or(tr("fabric.none"), fabric_name);
    let mut chosen: Option<Option<Fabric>> = None;
    egui::ComboBox::from_id_salt("ricuci_props_fabric")
        .selected_text(selected)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(current.is_none(), tr("fabric.none"))
                .clicked()
            {
                chosen = Some(None);
            }
            for fabric in Fabric::ALL {
                if ui
                    .selectable_label(current == Some(fabric), fabric_name(fabric))
                    .clicked()
                {
                    chosen = Some(Some(fabric));
                }
            }
        })
        .response
        .accessible_name(tr("fabric.label"));
    if let Some(next) = chosen
        && next != current
    {
        let mut production = editor.document().production.clone();
        production.fabric = next;
        let _ = widgets::run_direct(
            editor,
            gesture,
            Command::SetProduction { production },
            CommandKind::Production,
        );
    }
}

fn show_hoop_fields(ui: &mut Ui, p: &Palette, editor: &mut Editor, gesture: &mut Gesture) {
    let [width, height] = editor.hoop_mm();
    ui.columns(2, |cols| {
        let [left, right] = cols else {
            return;
        };
        let mut field = |ui: &mut Ui, label: &str, value: f64, axis: usize| {
            widgets::caption(ui, p, label);
            let mut v = value;
            let response = ui
                .add(
                    egui::DragValue::new(&mut v)
                        .speed(1.0)
                        .range(1.0..=MAX_HOOP_MM)
                        .custom_formatter(|n, _| format::length(n))
                        .custom_parser(widgets::parse_number)
                        .update_while_editing(true),
                )
                .accessible_name(label);
            if response.changed() {
                let mut hoop = editor.document().hoop.clone();
                if axis == 0 {
                    hoop.width_mm = v;
                } else {
                    hoop.height_mm = v;
                }
                gesture.preview(editor, Command::SetHoop { hoop }, CommandKind::Hoop);
            }
            if widgets::drag_value_ended(&response) {
                gesture.finish(editor);
            }
        };
        field(left, tr("props.hoop_width"), width, 0);
        field(right, tr("props.hoop_height"), height, 1);
    });
}

#[derive(Debug, Clone, Copy)]
enum GeoAxis {
    X,
    Y,
    Width,
    Height,
}

fn selected_state(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    selection: &[ObjectId],
    state: &mut PropsState,
) {
    let snapshot = {
        let doc = editor.document();
        let total = doc.objects.len();
        let index = doc.index_of(selection[0]).map_or(0, |i| i + 1);
        let mut names = Vec::new();
        let mut threads = Vec::new();
        let mut kinds = Vec::new();
        let mut shape_specs = Vec::new();
        let mut has_block = false;
        let mut has_text = false;
        let mut text_count = 0usize;
        let mut text_target = None;
        let mut any_open = false;
        let mut has_contours = false;
        for obj in objects_of(doc, selection) {
            let id = &obj.id;
            names.push(obj.name.clone());
            threads.push(obj.thread.clone());
            match &obj.body {
                ObjectBody::Shape {
                    shape,
                    stitch,
                    contours,
                    ..
                } => {
                    kinds.push(Some(stitch.kind()));
                    shape_specs.push((*id, *stitch));
                    if !shape.closed {
                        any_open = true;
                    }
                    if !contours.is_empty() {
                        has_contours = true;
                    }
                }
                ObjectBody::StitchBlock { .. } => {
                    kinds.push(None);
                    has_block = true;
                }
                // P7 slice L: the text section of the properties.
                ObjectBody::Text(text) => {
                    kinds.push(None);
                    has_text = true;
                    text_count += 1;
                    if selection.len() == 1 {
                        text_target = Some((*id, text.spec.clone(), text.stitch));
                    }
                }
            }
        }
        DocSnapshot {
            total,
            index,
            names,
            threads,
            kinds,
            shape_specs,
            has_block,
            has_text,
            all_text: text_count == selection.len(),
            text_target,
            any_open,
            has_contours,
        }
    };
    if snapshot.names.is_empty() {
        return;
    }
    let bounds = editor.bounds_of(selection);
    let all_blocks = snapshot.kinds.iter().all(Option::is_none) && !snapshot.has_text;
    let common_kind = snapshot
        .kinds
        .first()
        .copied()
        .flatten()
        .filter(|kind| snapshot.kinds.iter().all(|k| *k == Some(*kind)));
    let threads_common = if snapshot.threads.windows(2).all(|pair| pair[0] == pair[1]) {
        snapshot.threads.first().cloned()
    } else {
        None
    };
    let quality_values: Vec<Option<Quality>> = snapshot
        .shape_specs
        .iter()
        .map(|(_, spec)| spec.quality())
        .collect();
    let quality_common = if quality_values.is_empty() {
        None
    } else if quality_values.windows(2).all(|pair| pair[0] == pair[1]) {
        Some(quality_values[0])
    } else {
        None
    };

    // Header.
    ui.add_space(4.0);
    let index_text = tr_args(
        "props.object_index",
        &[
            ("index", &snapshot.index.to_string()),
            ("total", &snapshot.total.to_string()),
        ],
    );
    ui.label(
        RichText::new(index_text)
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
    );
    show_name(
        ui,
        p,
        editor,
        selection,
        &snapshot.names,
        &mut state.gesture,
    );
    show_meta(
        ui,
        p,
        editor,
        selection,
        common_kind,
        all_blocks,
        snapshot.all_text,
        bounds,
    );

    // Unisci and Sottrai on a multiple selection (Expert).
    if editor.mode == Mode::Expert && selection.len() > 1 {
        show_boolean_actions(ui, p, editor, selection, &mut state.gesture);
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(10.0);
    }

    // Error boxes of the stitches.
    let mut errors = Vec::new();
    let failed: Vec<ObjectId> = selection
        .iter()
        .copied()
        .filter(|&id| editor.stitch_error(id).is_some())
        .collect();
    for obj in objects_of(editor.document(), &failed) {
        if let Some(err) = editor.stitch_error(obj.id) {
            // The text section shows a missing font and its «Scarica di nuovo».
            let missing_font =
                matches!(obj.body, ObjectBody::Text(_)) && *err == ricuci_doc::text::MISSING_FONT;
            if !missing_font {
                errors.push(format::stitch_error_text(err));
            }
        }
    }
    for message in errors {
        ui.add_space(6.0);
        widgets::error_box(ui, p, &message);
    }
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(10.0);

    // Position and size.
    let geo = geo_fields(bounds, snapshot.has_block || snapshot.has_text);
    ui.columns(4, |cols| {
        let [c0, c1, c2, c3] = cols else {
            return;
        };
        show_geo(
            c0,
            p,
            editor,
            selection,
            &mut state.gesture,
            geo[0].0,
            geo[0].1,
            geo[0].2,
            geo[0].3,
            bounds,
        );
        show_geo(
            c1,
            p,
            editor,
            selection,
            &mut state.gesture,
            geo[1].0,
            geo[1].1,
            geo[1].2,
            geo[1].3,
            bounds,
        );
        show_geo(
            c2,
            p,
            editor,
            selection,
            &mut state.gesture,
            geo[2].0,
            geo[2].1,
            geo[2].2,
            geo[2].3,
            bounds,
        );
        show_geo(
            c3,
            p,
            editor,
            selection,
            &mut state.gesture,
            geo[3].0,
            geo[3].1,
            geo[3].2,
            geo[3].3,
            bounds,
        );
    });
    if snapshot.has_block {
        widgets::muted_text(ui, p, tr("props.scale_block_reason"));
    } else if snapshot.has_text {
        widgets::muted_text(ui, p, tr("props.text_scale_reason"));
    } else if bounds.is_none() {
        widgets::muted_text(ui, p, tr("props.no_geometry_reason"));
    }
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(10.0);

    // Thread.
    show_thread(
        ui,
        p,
        editor,
        selection,
        &snapshot.threads,
        threads_common.as_ref(),
        state,
    );
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(10.0);

    if let Some((text_id, spec, stitch)) = snapshot.text_target.clone() {
        show_text_section(
            ui,
            p,
            editor,
            text_id,
            &spec,
            stitch,
            &mut state.text_gesture,
        );
    } else {
        // Stitch type.
        show_stitch_type(ui, p, editor, &snapshot, common_kind, &mut state.gesture);
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(10.0);

        // Column width (satin).
        if common_kind == Some(StitchKind::Satin) && !snapshot.has_block {
            let width = common_field(&snapshot.shape_specs, |spec| match spec {
                StitchSpec::Satin(params) => Some(params.width),
                _ => None,
            });
            let shown_width = spec_slider(
                ui,
                p,
                editor,
                &mut state.gesture,
                &snapshot.shape_specs,
                tr("props.column_width"),
                width,
                2.0,
                1.0..=10.0,
                0.1,
                1,
                tr("props.mm_unit"),
                |spec, value| match spec {
                    StitchSpec::Satin(params) => StitchSpec::Satin(SatinParams {
                        width: value,
                        ..params
                    }),
                    other => other,
                },
            );
            if shown_width > 7.0 {
                ui.add(
                    Label::new(
                        RichText::new(tr("props.column_width_warning"))
                            .font(FontId::new(12.0, FontFamily::Proportional))
                            .color(p.warn),
                    )
                    .wrap(),
                );
            }
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(10.0);
        }

        // Quality.
        show_quality(
            ui,
            p,
            editor,
            &snapshot.shape_specs,
            quality_common,
            snapshot.has_block,
            &mut state.gesture,
        );

        // Expert parameters.
        if editor.mode == Mode::Expert
            && !snapshot.has_block
            && let Some(kind) = common_kind
        {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(10.0);
            match kind {
                StitchKind::Running => {
                    show_running_expert(ui, p, editor, &snapshot.shape_specs, &mut state.gesture)
                }
                StitchKind::Satin => {
                    show_satin_expert(ui, p, editor, &snapshot.shape_specs, &mut state.gesture)
                }
                StitchKind::Fill => {
                    show_fill_expert(ui, p, editor, &snapshot.shape_specs, &mut state.gesture)
                }
                // P7 slice P: the appliqué page edits these parameters.
                StitchKind::Applique => {}
            }
        }
    }

    // Node kind with the Nodes tool.
    if editor.mode == Mode::Expert
        && editor.tool == Tool::Nodes
        && let Some(node_ref) = editor.selected_node()
    {
        show_node(ui, p, editor, node_ref, &mut state.gesture);
    }
}

/// The objects `ids` of `doc`, in the order of `ids`. Ids in the order of the
/// document are found on the way; the others go through an index, since a
/// search of the document for each would be quadratic.
fn objects_of<'a>(doc: &'a Document, ids: &[ObjectId]) -> Vec<&'a Object> {
    if ids.len() < 8 {
        return ids.iter().filter_map(|&id| doc.object(id)).collect();
    }
    let mut index: Option<HashMap<ObjectId, usize>> = None;
    let mut next = 0;
    let mut found = Vec::with_capacity(ids.len());
    for id in ids {
        if doc.objects.get(next).is_none_or(|object| object.id != *id) {
            let index = index.get_or_insert_with(|| {
                let places = doc.objects.iter().enumerate();
                places.map(|(place, object)| (object.id, place)).collect()
            });
            let Some(&place) = index.get(id) else {
                continue;
            };
            next = place;
        }
        found.extend(doc.objects.get(next));
        next += 1;
    }
    found
}

struct DocSnapshot {
    total: usize,
    index: usize,
    names: Vec<String>,
    threads: Vec<Option<Thread>>,
    kinds: Vec<Option<StitchKind>>,
    shape_specs: Vec<(ObjectId, StitchSpec)>,
    has_block: bool,
    has_text: bool,
    all_text: bool,
    text_target: Option<(ObjectId, TextSpec, TextStitch)>,
    any_open: bool,
    has_contours: bool,
}

fn show_name(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    selection: &[ObjectId],
    names: &[String],
    gesture: &mut Gesture,
) {
    let common = if names.windows(2).all(|pair| pair[0] == pair[1]) {
        names.first().cloned()
    } else {
        None
    };
    let mut buffer = common.clone().unwrap_or_default();
    let field = egui::TextEdit::singleline(&mut buffer)
        .font(fonts::sans_medium(20.0))
        .desired_width(ui.available_width())
        .hint_text(RichText::new(tr("props.mixed")).color(p.ink3))
        .margin(egui::Margin::symmetric(0, 2));
    let response = ui.add(field).accessible_name(tr("props.name"));
    if response.changed() {
        let mut commands = Vec::new();
        for obj in objects_of(editor.document(), selection) {
            if obj.name != buffer {
                commands.push(Command::Rename {
                    id: obj.id,
                    name: buffer.clone(),
                });
            }
        }
        if let Some(command) = single_or_batch(commands) {
            gesture.preview(editor, command, CommandKind::Rename);
        }
    }
    let ended = response.lost_focus()
        || (response.changed() && !response.has_focus() && !response.is_pointer_button_down_on());
    if ended {
        gesture.finish(editor);
    }
}

#[allow(clippy::too_many_arguments)]
fn show_meta(
    ui: &mut Ui,
    p: &Palette,
    editor: &Editor,
    selection: &[ObjectId],
    common_kind: Option<StitchKind>,
    all_blocks: bool,
    all_text: bool,
    bounds: Option<Bounds>,
) {
    let kind_text = if let Some(kind) = common_kind {
        widgets::stitch_kind_name(kind).to_uppercase()
    } else if all_text {
        tr("stitch.text").to_uppercase()
    } else if all_blocks {
        widgets::block_name().to_uppercase()
    } else {
        tr("props.mixed").to_owned()
    };
    let points: usize = selection
        .iter()
        .map(|id| widgets::object_points(editor, *id))
        .sum();
    let (width, height) = match bounds {
        Some(b) => (format::number(b.width(), 0), format::number(b.height(), 0)),
        None => (tr("props.mixed").to_owned(), tr("props.mixed").to_owned()),
    };
    let meta = tr_args(
        "props.meta",
        &[
            ("kind", &kind_text),
            ("points", &format::count(points)),
            ("width", &width),
            ("height", &height),
        ],
    );
    ui.label(
        RichText::new(meta.to_uppercase())
            .font(FontId::new(11.0, FontFamily::Monospace))
            .color(p.ink2),
    );
}

/// Text properties of the single selected text (ADR 0019): text, font and
/// its state, height, curvature, spacing, stitch type; one step of Undo per
/// gesture, «Modifica nella pagina Testo» and «Converti in forme».
fn show_text_section(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    id: ObjectId,
    spec: &TextSpec,
    stitch: TextStitch,
    gesture: &mut Gesture,
) {
    widgets::caption(ui, p, tr("props.text"));
    let mut buffer = spec.text.clone();
    let field = egui::TextEdit::singleline(&mut buffer)
        .id(ui.make_persistent_id("ricuci_props_text_field"))
        .desired_width(ui.available_width())
        .font(FontId::new(15.0, FontFamily::Proportional));
    let response = ui.add(field).accessible_name(tr("props.text"));
    if response.changed() && buffer != spec.text {
        let next = TextSpec {
            text: buffer.clone(),
            ..spec.clone()
        };
        gesture.preview(
            editor,
            Command::SetText {
                id,
                spec: next,
                stitch,
            },
            CommandKind::Text,
        );
    }
    let ended = response.lost_focus()
        || (response.changed() && !response.has_focus() && !response.is_pointer_button_down_on());
    if ended {
        gesture.finish(editor);
    }
    ui.add_space(6.0);

    // Font: name and state.
    let present = editor.fonts().get(&spec.font).is_some();
    let family = match &spec.font {
        FontRef::Builtin(font) => font.info().family,
        FontRef::Library { family, .. } | FontRef::Local { family, .. } => family.clone(),
    };
    let status = if present {
        match &spec.font {
            FontRef::Builtin(_) => tr("props.font_status_builtin"),
            FontRef::Library { .. } => tr("props.font_status_library"),
            FontRef::Local { .. } => tr("props.font_status_local"),
        }
    } else {
        tr("props.font_status_missing")
    };
    widgets::caption(ui, p, tr("props.font"));
    let font_label = tr_args("props.font_value", &[("name", &family), ("status", status)]);
    ui.add(
        Label::new(
            RichText::new(font_label)
                .font(FontId::new(12.0, FontFamily::Monospace))
                .color(p.ink2),
        )
        .wrap(),
    );
    if !present && matches!(spec.font, FontRef::Library { .. }) {
        let label = tr("props.redownload");
        if ui
            .add(theme::small_button(label))
            .accessible_name(label)
            .clicked()
        {
            editor.request_redownload(spec.font.clone());
        }
    }
    ui.add_space(6.0);

    // Height.
    widgets::caption(ui, p, tr("props.text_height"));
    let mut height = spec.height_mm;
    let response = ui
        .add(
            egui::DragValue::new(&mut height)
                .speed(0.1)
                .range(4.0..=60.0)
                .custom_formatter(|n, _| {
                    tr_args("props.mm_value", &[("value", &format::length(n))])
                })
                .custom_parser(widgets::parse_number)
                .update_while_editing(true),
        )
        .accessible_name(tr("props.text_height"));
    if response.changed() && (height - spec.height_mm).abs() > 1e-9 {
        let clamped = height.clamp(4.0, 60.0);
        let next = TextSpec {
            height_mm: clamped,
            ..spec.clone()
        };
        gesture.preview(
            editor,
            Command::SetText {
                id,
                spec: next,
                stitch,
            },
            CommandKind::Text,
        );
    }
    if widgets::drag_value_ended(&response) {
        gesture.finish(editor);
    }

    // Curvature (straight or arc only).
    if let TextLayout::Line { curvature } = spec.layout {
        widgets::caption(ui, p, tr("props.text_curvature"));
        let mut percent = curvature * 100.0;
        let response = ui
            .add(
                egui::DragValue::new(&mut percent)
                    .speed(1.0)
                    .range(-100.0..=100.0)
                    .custom_formatter(|n, _| {
                        tr_args("props.percent_value", &[("value", &format::number(n, 0))])
                    })
                    .custom_parser(widgets::parse_number)
                    .update_while_editing(true),
            )
            .accessible_name(tr("props.text_curvature"));
        if response.changed() && ((percent / 100.0) - curvature).abs() > 1e-9 {
            let next = TextSpec {
                layout: TextLayout::Line {
                    curvature: (percent / 100.0).clamp(-1.0, 1.0),
                },
                ..spec.clone()
            };
            gesture.preview(
                editor,
                Command::SetText {
                    id,
                    spec: next,
                    stitch,
                },
                CommandKind::Text,
            );
        }
        if widgets::drag_value_ended(&response) {
            gesture.finish(editor);
        }
    }

    // Spacing.
    widgets::caption(ui, p, tr("props.text_spacing"));
    let mut spacing = spec.spacing_mm;
    let response = ui
        .add(
            egui::DragValue::new(&mut spacing)
                .speed(0.1)
                .range(-6.0..=20.0)
                .custom_formatter(|n, _| {
                    tr_args("props.mm_value", &[("value", &format::length(n))])
                })
                .custom_parser(widgets::parse_number)
                .update_while_editing(true),
        )
        .accessible_name(tr("props.text_spacing"));
    if response.changed() && (spacing - spec.spacing_mm).abs() > 1e-9 {
        let next = TextSpec {
            spacing_mm: spacing.clamp(-6.0, 20.0),
            ..spec.clone()
        };
        gesture.preview(
            editor,
            Command::SetText {
                id,
                spec: next,
                stitch,
            },
            CommandKind::Text,
        );
    }
    if widgets::drag_value_ended(&response) {
        gesture.finish(editor);
    }

    // Stitch type.
    ui.add_space(6.0);
    widgets::caption(ui, p, tr("props.stitch_type"));
    let width = ((ui.available_width() - 12.0) / 3.0).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (label, choice) in [
            (tr("lettering.stitch_satin"), 0u8),
            (tr("lettering.stitch_fill"), 1),
            (tr("lettering.stitch_run"), 2),
        ] {
            let selected = matches!(
                (choice, stitch),
                (0, TextStitch::Satin(_)) | (1, TextStitch::Fill(_)) | (2, TextStitch::Running(_))
            );
            let response = ui
                .add_sized(
                    [width, theme::SMALL_BUTTON_HEIGHT],
                    theme::small_button(label).selected(selected),
                )
                .accessible_name(label);
            if response.clicked() && !selected {
                let next = match choice {
                    0 => TextStitch::Satin(SatinFillParams::default()),
                    1 => TextStitch::Fill(FillParams::default()),
                    _ => TextStitch::Running(RunningParams::default()),
                };
                let _ = widgets::run_direct(
                    editor,
                    gesture,
                    Command::SetText {
                        id,
                        spec: spec.clone(),
                        stitch: next,
                    },
                    CommandKind::Text,
                );
            }
        }
    });

    ui.add_space(8.0);
    let edit_label = tr("props.edit_in_page");
    if ui
        .add(theme::small_button(edit_label))
        .accessible_name(edit_label)
        .clicked()
    {
        gesture.finish(editor);
        editor.request_open_text(id);
        ui.ctx().request_repaint();
    }
    let convert_label = tr("props.convert_to_shapes");
    let can_convert = editor.fonts().get(&spec.font).is_some() && !spec.text.trim().is_empty();
    if ui
        .add_enabled(can_convert, theme::small_button(convert_label))
        .accessible_name(convert_label)
        .clicked()
    {
        let command = {
            let mut cache = StitchCache::with_fonts(editor.fonts().clone());
            ricuci_doc::text::to_shapes(&mut cache, editor.document(), id)
        };
        if let Some(command) = command {
            let _ = widgets::run_direct(editor, gesture, command, CommandKind::Edit);
        }
    }
}

/// Unisci and Sottrai buttons on a multiple selection in the Expert mode,
/// with the reason when they are off.
fn show_boolean_actions(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    selection: &[ObjectId],
    gesture: &mut Gesture,
) {
    let joins = editor.joins();
    let (merge, subtract) = (joins.merge, joins.subtract);
    let width = ((ui.available_width() - 6.0) / 2.0).max(40.0);
    let mut run_merge = false;
    let mut run_subtract = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let merge_label = tr("command.merge");
        let merge_enabled = merge.is_ok();
        let response = ui
            .add_enabled(
                merge_enabled,
                theme::small_button(merge_label)
                    .min_size(egui::vec2(width, theme::SMALL_BUTTON_HEIGHT)),
            )
            .accessible_name(merge_label);
        let response = if let Err(reason) = &merge {
            response.on_disabled_hover_text(reason.text())
        } else {
            response
        };
        if response.clicked() && merge_enabled {
            run_merge = true;
        }

        let subtract_label = tr("command.subtract");
        let subtract_enabled = subtract.is_ok();
        let response = ui
            .add_enabled(
                subtract_enabled,
                theme::small_button(subtract_label)
                    .min_size(egui::vec2(width, theme::SMALL_BUTTON_HEIGHT)),
            )
            .accessible_name(subtract_label);
        let response = if let Err(reason) = &subtract {
            response.on_disabled_hover_text(reason.text())
        } else {
            response.on_hover_text(tr("command.subtract_hint"))
        };
        if response.clicked() && subtract_enabled {
            run_subtract = true;
        }
    });
    if let Err(reason) = &merge {
        widgets::muted_text(ui, p, reason.text());
    }
    if let Err(reason) = &subtract {
        widgets::muted_text(ui, p, reason.text());
    }
    if run_merge && let Ok(command) = actions::merge_from_selection(editor.document(), selection) {
        let _ = widgets::run_direct(editor, gesture, command, CommandKind::Merge);
    }
    if run_subtract
        && let Ok(command) = actions::subtract_from_selection(editor.document(), selection)
    {
        let _ = widgets::run_direct(editor, gesture, command, CommandKind::Subtract);
    }
}

fn geo_fields(bounds: Option<Bounds>, has_block: bool) -> [(GeoAxis, &'static str, f64, bool); 4] {
    match bounds {
        Some(b) => [
            (GeoAxis::X, tr("props.x"), b.center().x, true),
            (GeoAxis::Y, tr("props.y"), b.center().y, true),
            (
                GeoAxis::Width,
                tr("props.width"),
                b.width(),
                !has_block && b.width() > 0.0,
            ),
            (
                GeoAxis::Height,
                tr("props.height"),
                b.height(),
                !has_block && b.height() > 0.0,
            ),
        ],
        None => [
            (GeoAxis::X, tr("props.x"), 0.0, false),
            (GeoAxis::Y, tr("props.y"), 0.0, false),
            (GeoAxis::Width, tr("props.width"), 0.0, false),
            (GeoAxis::Height, tr("props.height"), 0.0, false),
        ],
    }
}

#[allow(clippy::too_many_arguments)]
fn show_geo(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    selection: &[ObjectId],
    gesture: &mut Gesture,
    axis: GeoAxis,
    label: &str,
    value: f64,
    enabled: bool,
    bounds: Option<Bounds>,
) {
    widgets::caption(ui, p, label);
    let mut v = value;
    let range = match axis {
        GeoAxis::Width | GeoAxis::Height => 0.1..=4_000.0,
        GeoAxis::X | GeoAxis::Y => -MAX_COORD_MM..=MAX_COORD_MM,
    };
    let response = ui
        .add_enabled(
            enabled,
            egui::DragValue::new(&mut v)
                .speed(0.1)
                .range(range)
                .custom_formatter(|n, _| format::coordinate(n))
                .custom_parser(widgets::parse_number)
                .update_while_editing(true),
        )
        .accessible_name(label);
    if response.changed() {
        if gesture.bounds_baseline().is_none()
            && let Some(b) = bounds
        {
            gesture.set_bounds_baseline(b);
        }
        if let Some(base) = gesture.bounds_baseline() {
            let (op, kind) = match axis {
                GeoAxis::X => (
                    TransformOp::Translate(Vec2::new(v - base.center().x, 0.0)),
                    CommandKind::Move,
                ),
                GeoAxis::Y => (
                    TransformOp::Translate(Vec2::new(0.0, v - base.center().y)),
                    CommandKind::Move,
                ),
                GeoAxis::Width => {
                    let sx = if base.width() > 0.0 {
                        v / base.width()
                    } else {
                        1.0
                    };
                    (
                        TransformOp::Scale {
                            center: base.center(),
                            sx,
                            sy: 1.0,
                        },
                        CommandKind::Scale,
                    )
                }
                GeoAxis::Height => {
                    let sy = if base.height() > 0.0 {
                        v / base.height()
                    } else {
                        1.0
                    };
                    (
                        TransformOp::Scale {
                            center: base.center(),
                            sx: 1.0,
                            sy,
                        },
                        CommandKind::Scale,
                    )
                }
            };
            let unchanged = match op {
                TransformOp::Translate(delta) => delta == Vec2::ZERO,
                TransformOp::Scale { sx, sy, .. } => {
                    (sx - 1.0).abs() < 1e-12 && (sy - 1.0).abs() < 1e-12
                }
                _ => false,
            };
            if !unchanged {
                gesture.preview(
                    editor,
                    Command::Transform {
                        ids: selection.to_vec(),
                        op,
                    },
                    kind,
                );
            }
        }
    }
    if widgets::drag_value_ended(&response) {
        gesture.finish(editor);
    }
}

fn show_thread(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    selection: &[ObjectId],
    threads: &[Option<Thread>],
    common: Option<&Option<Thread>>,
    state: &mut PropsState,
) {
    let (thread_text, common_rgb) = match common {
        Some(thread) => {
            let name = widgets::thread_display_name(thread.as_ref());
            let rgb = thread.as_ref().map(|t| t.rgb & 0x00FF_FFFF);
            let text = match rgb {
                Some(rgb) => {
                    let hex = format!("#{rgb:06X}");
                    tr_args("props.thread_label", &[("name", &name), ("hex", &hex)])
                }
                None => name,
            };
            (text, rgb)
        }
        None => (tr("props.mixed").to_owned(), None),
    };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("props.thread"))
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(thread_text)
                    .font(FontId::new(11.0, FontFamily::Monospace))
                    .color(p.ink2),
            );
        });
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        for index in 0..threads::len() {
            let rgb = threads::rgb(index);
            let selected = common_rgb == Some(rgb);
            let name = threads::name(index);
            if widgets::swatch_button(ui, p, rgb, name, selected, egui::vec2(28.0, 28.0)).clicked()
            {
                let thread = threads::thread(index);
                if !threads.iter().all(|t| t.as_ref() == Some(&thread)) {
                    let command = Command::SetThread {
                        ids: selection.to_vec(),
                        thread,
                    };
                    let _ = widgets::run_direct(
                        editor,
                        &mut state.gesture,
                        command,
                        CommandKind::Thread,
                    );
                }
            }
        }
    });
    ui.add_space(4.0);
    let other = ui
        .add(theme::small_button(tr("props.other_color")))
        .accessible_name(tr("props.other_color"));
    let mut chosen: Option<[u8; 3]> = None;
    egui::Popup::menu(&other).show(|ui| {
        ui.set_min_width(220.0);
        let rgb = state.custom_rgb;
        let mut color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        if egui::color_picker::color_picker_color32(
            ui,
            &mut color,
            egui::color_picker::Alpha::Opaque,
        ) {
            chosen = Some([color.r(), color.g(), color.b()]);
        }
    });
    if let Some(rgb) = chosen {
        state.custom_rgb = rgb;
        let packed = (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2]);
        let command = Command::SetThread {
            ids: selection.to_vec(),
            thread: Thread::rgb(packed),
        };
        let _ = widgets::run_direct(editor, &mut state.gesture, command, CommandKind::Thread);
    }
}

fn show_stitch_type(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    snapshot: &DocSnapshot,
    common_kind: Option<StitchKind>,
    gesture: &mut Gesture,
) {
    let mixed = common_kind.is_none() && !snapshot.has_block && !snapshot.shape_specs.is_empty();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("props.stitch_type"))
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        );
        if mixed {
            ui.label(
                RichText::new(tr("props.mixed"))
                    .font(FontId::new(12.0, FontFamily::Monospace))
                    .color(p.ink2),
            );
        }
    });
    ui.add_space(4.0);
    let width = ((ui.available_width() - 16.0) / 3.0).max(40.0);
    let mut shown_reasons: Vec<&'static str> = Vec::new();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for kind in StitchKind::ALL {
            let reason = if snapshot.has_block {
                Some(tr("props.stitch_block_reason"))
            } else {
                match kind {
                    StitchKind::Fill if snapshot.any_open => Some(tr("props.fill_open_reason")),
                    StitchKind::Running | StitchKind::Satin if snapshot.has_contours => {
                        Some(tr("props.contours_fill_only"))
                    }
                    _ => None,
                }
            };
            let enabled = reason.is_none();
            let selected = common_kind == Some(kind);
            let label = widgets::stitch_kind_name(kind);
            let icon = stitch_icon(kind);
            let response = ui
                .add_enabled_ui(enabled, |ui| {
                    icons::icon_button(
                        ui,
                        p,
                        icon,
                        label,
                        label,
                        egui::vec2(width, 54.0),
                        selected,
                        Some(label),
                    )
                })
                .inner;
            let clicked = response.clicked();
            if !enabled && let Some(reason) = reason {
                let _ = response.on_disabled_hover_text(reason);
                if !shown_reasons.contains(&reason) {
                    shown_reasons.push(reason);
                }
            }
            if clicked && enabled && !selected {
                let command = spec_batch(&snapshot.shape_specs, |spec, _| {
                    let quality = spec.quality().unwrap_or(Quality::Standard);
                    StitchSpec::default_for(kind).with_quality(quality)
                });
                if let Some(command) = command {
                    let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
                }
            }
        }
    });
    for reason in shown_reasons {
        ui.add_space(2.0);
        widgets::muted_text(ui, p, reason);
    }
}

fn stitch_icon(kind: StitchKind) -> &'static data::Icon {
    match kind {
        StitchKind::Running => &data::STITCH_RUNNING,
        StitchKind::Satin => &data::STITCH_SATIN,
        StitchKind::Fill => &data::STITCH_FILL,
        StitchKind::Applique => &data::LINK_APPLIQUE,
    }
}

fn quality_name(quality: Quality) -> &'static str {
    match quality {
        Quality::Light => tr("props.quality_light"),
        Quality::Standard => tr("props.quality_standard"),
        Quality::Dense => tr("props.quality_dense"),
    }
}

fn show_quality(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    shape_specs: &[(ObjectId, StitchSpec)],
    quality_common: Option<Option<Quality>>,
    has_block: bool,
    gesture: &mut Gesture,
) {
    ui.label(
        RichText::new(tr("props.quality"))
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
    );
    ui.add_space(4.0);
    let width = ((ui.available_width() - 12.0) / 3.0).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for quality in Quality::ALL {
            let label = quality_name(quality);
            let selected = quality_common == Some(Some(quality));
            let response = ui
                .add_enabled_ui(!has_block, |ui| {
                    ui.add_sized(
                        [width, theme::SMALL_BUTTON_HEIGHT],
                        theme::small_button(label).selected(selected),
                    )
                })
                .inner
                .accessible_name(label);
            if response.clicked() && !has_block {
                let command = spec_batch(shape_specs, |spec, _| spec.with_quality(quality));
                if let Some(command) = command {
                    let _ = widgets::run_direct(editor, gesture, command, CommandKind::Quality);
                }
            }
        }
    });
    if quality_common == Some(None) {
        ui.add_space(4.0);
        let label = tr("props.quality_custom");
        let _ = ui
            .add_enabled(false, theme::small_button(label).selected(true))
            .accessible_name(label);
    } else if quality_common.is_none() && !has_block && !shape_specs.is_empty() {
        ui.add_space(4.0);
        let label = tr("props.mixed");
        let _ = ui
            .add_enabled(false, theme::small_button(label).selected(true))
            .accessible_name(label);
    }
}

fn common_field<T: PartialEq + Copy>(
    specs: &[(ObjectId, StitchSpec)],
    get: impl Fn(StitchSpec) -> Option<T>,
) -> Option<T> {
    let mut values = specs.iter().filter_map(|(_, spec)| get(*spec));
    let first = values.next()?;
    if values.all(|value| value == first) {
        Some(first)
    } else {
        None
    }
}

fn spec_batch<F>(specs: &[(ObjectId, StitchSpec)], update: F) -> Option<Command>
where
    F: Fn(StitchSpec, ObjectId) -> StitchSpec,
{
    let mut commands = Vec::new();
    for &(id, spec) in specs {
        let next = update(spec, id);
        if next != spec {
            commands.push(Command::SetStitch {
                ids: vec![id],
                stitch: next,
            });
        }
    }
    single_or_batch(commands)
}

fn single_or_batch(mut commands: Vec<Command>) -> Option<Command> {
    match commands.len() {
        0 => None,
        1 => commands.pop(),
        _ => Some(Command::Batch(commands)),
    }
}

#[allow(clippy::too_many_arguments)]
fn spec_slider<F>(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    gesture: &mut Gesture,
    specs: &[(ObjectId, StitchSpec)],
    label: &str,
    value: Option<f64>,
    default: f64,
    range: RangeInclusive<f64>,
    step: f64,
    decimals: usize,
    unit: &str,
    update: F,
) -> f64
where
    F: Fn(StitchSpec, f64) -> StitchSpec,
{
    let format_value = |n: f64| {
        if unit.is_empty() {
            format::number(n, decimals)
        } else {
            format!("{} {unit}", format::number(n, decimals))
        }
    };
    let value_text = value.map_or_else(|| tr("props.mixed").to_owned(), format_value);
    ui.horizontal(|ui| {
        // The name takes what the value leaves: a fixed share overflowed the
        // panel with long units («4,50 linee/mm») and pushed it under the
        // canvas.
        let value_width = ui
            .painter()
            .layout_no_wrap(
                value_text.clone(),
                FontId::new(12.0, FontFamily::Monospace),
                p.ink,
            )
            .size()
            .x;
        let spacing = ui.spacing().item_spacing.x;
        let width = (ui.available_width() - value_width - spacing).max(0.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 16.0), egui::Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            fonts::sans_medium(10.5),
            p.ink2,
        );
        ui.label(
            RichText::new(value_text)
                .font(FontId::new(12.0, FontFamily::Monospace))
                .color(p.ink),
        );
    });
    let mut v = value.unwrap_or(default);
    let suffix = unit.to_owned();
    let response = ui
        .add(
            egui::Slider::new(&mut v, range)
                .step_by(step)
                .show_value(false)
                .custom_formatter(move |n, _| {
                    if suffix.is_empty() {
                        format::number(n, decimals)
                    } else {
                        format!("{} {suffix}", format::number(n, decimals))
                    }
                })
                .custom_parser(widgets::parse_number),
        )
        .accessible_name(label);
    if response.changed() {
        let command = spec_batch(specs, |spec, _| update(spec, v));
        if let Some(command) = command {
            gesture.preview(editor, command, CommandKind::Stitch);
        }
    }
    if widgets::slider_ended(&response) {
        gesture.finish(editor);
    }
    v
}

fn show_running_expert(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    specs: &[(ObjectId, StitchSpec)],
    gesture: &mut Gesture,
) {
    let pitch = common_field(specs, |spec| match spec {
        StitchSpec::Running(params) => Some(params.pitch),
        _ => None,
    });
    spec_slider(
        ui,
        p,
        editor,
        gesture,
        specs,
        tr("props.stitch_length"),
        pitch,
        2.0,
        0.1..=50.0,
        0.1,
        1,
        tr("props.mm_unit"),
        |spec, value| match spec {
            StitchSpec::Running(params) => StitchSpec::Running(RunningParams {
                pitch: value,
                ..params
            }),
            other => other,
        },
    );
    ui.add_space(8.0);
    ui.label(
        RichText::new(tr("props.passes"))
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
    );
    ui.add_space(4.0);
    let passes = common_field(specs, |spec| match spec {
        StitchSpec::Running(params) => Some(params.passes),
        _ => None,
    });
    let width = ((ui.available_width() - 6.0) / 2.0).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (value, label) in [(1_u8, tr("props.passes_1")), (3_u8, tr("props.passes_3"))] {
            let selected = passes == Some(value);
            if ui
                .add_sized(
                    [width, theme::SMALL_BUTTON_HEIGHT],
                    theme::small_button(label).selected(selected),
                )
                .accessible_name(label)
                .clicked()
                && !selected
            {
                let command = spec_batch(specs, |spec, _| match spec {
                    StitchSpec::Running(params) => StitchSpec::Running(RunningParams {
                        passes: value,
                        ..params
                    }),
                    other => other,
                });
                if let Some(command) = command {
                    let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
                }
            }
        }
    });
}

fn show_satin_expert(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    specs: &[(ObjectId, StitchSpec)],
    gesture: &mut Gesture,
) {
    let density = common_field(specs, |spec| match spec {
        StitchSpec::Satin(params) => Some(params.density),
        _ => None,
    });
    spec_slider(
        ui,
        p,
        editor,
        gesture,
        specs,
        tr("props.density"),
        density,
        4.5,
        0.1..=10.0,
        0.05,
        2,
        tr("props.density_unit"),
        |spec, value| match spec {
            StitchSpec::Satin(params) => StitchSpec::Satin(SatinParams {
                density: value,
                ..params
            }),
            other => other,
        },
    );
    ui.add_space(6.0);
    let underlay = common_field(specs, |spec| match spec {
        StitchSpec::Satin(params) => Some(params.underlay),
        _ => None,
    });
    let label = tr("props.underlay");
    if widgets::switch_row(ui, p, label, underlay.unwrap_or(false), true).clicked() {
        let next = !underlay.unwrap_or(false);
        let command = spec_batch(specs, |spec, _| match spec {
            StitchSpec::Satin(params) => StitchSpec::Satin(SatinParams {
                underlay: next,
                ..params
            }),
            other => other,
        });
        if let Some(command) = command {
            let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
        }
    }
    let half = common_field(specs, |spec| match spec {
        StitchSpec::Satin(params) => Some(params.half_stitch),
        _ => None,
    });
    let label = tr("props.half_stitch");
    if widgets::switch_row(ui, p, label, half.unwrap_or(false), true).clicked() {
        let next = !half.unwrap_or(false);
        let command = spec_batch(specs, |spec, _| match spec {
            StitchSpec::Satin(params) => StitchSpec::Satin(SatinParams {
                half_stitch: next,
                ..params
            }),
            other => other,
        });
        if let Some(command) = command {
            let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
        }
    }
    ui.add_space(6.0);
    let split = common_field(specs, |spec| match spec {
        StitchSpec::Satin(params) => Some(params.split_mm),
        _ => None,
    });
    let split_on = matches!(split, Some(Some(_)));
    let label = tr("props.split_long");
    if widgets::switch_row(ui, p, label, split_on, true).clicked() {
        let next = if split_on { None } else { Some(7.0) };
        let command = spec_batch(specs, |spec, _| match spec {
            StitchSpec::Satin(params) => StitchSpec::Satin(SatinParams {
                split_mm: next,
                ..params
            }),
            other => other,
        });
        if let Some(command) = command {
            let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
        }
    }
    if split_on {
        let value = split.and_then(|v| v);
        spec_slider(
            ui,
            p,
            editor,
            gesture,
            specs,
            tr("props.split_over"),
            value,
            7.0,
            1.0..=50.0,
            0.1,
            1,
            tr("props.mm_unit"),
            |spec, value| match spec {
                StitchSpec::Satin(params) => StitchSpec::Satin(SatinParams {
                    split_mm: Some(value),
                    ..params
                }),
                other => other,
            },
        );
    }
}

fn show_fill_expert(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    specs: &[(ObjectId, StitchSpec)],
    gesture: &mut Gesture,
) {
    let density = common_field(specs, |spec| match spec {
        StitchSpec::Fill(params) => Some(params.density),
        _ => None,
    });
    spec_slider(
        ui,
        p,
        editor,
        gesture,
        specs,
        tr("props.density"),
        density,
        4.5,
        0.1..=10.0,
        0.05,
        2,
        tr("props.density_unit"),
        |spec, value| match spec {
            StitchSpec::Fill(params) => StitchSpec::Fill(FillParams {
                density: value,
                ..params
            }),
            other => other,
        },
    );
    ui.add_space(8.0);
    let angle = common_field(specs, |spec| match spec {
        StitchSpec::Fill(params) => Some(params.angle_deg),
        _ => None,
    });
    let angle_text = angle.map_or_else(
        || tr("props.mixed").to_owned(),
        |value| tr_args("props.angle_value", &[("value", &format::number(value, 0))]),
    );
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("props.angle"))
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let plus = ui
                .add(theme::small_button(tr("props.plus")))
                .accessible_name(tr("props.angle_plus"));
            ui.label(
                RichText::new(angle_text)
                    .font(FontId::new(12.0, FontFamily::Monospace))
                    .color(p.ink),
            );
            let minus = ui
                .add(theme::small_button(tr("props.minus")))
                .accessible_name(tr("props.angle_minus"));
            for (response, delta) in [(minus, -5.0), (plus, 5.0)] {
                if response.clicked() {
                    let base = angle.unwrap_or(45.0);
                    let next = (base + delta).rem_euclid(180.0);
                    let command = spec_batch(specs, |spec, _| match spec {
                        StitchSpec::Fill(params) => StitchSpec::Fill(FillParams {
                            angle_deg: next,
                            ..params
                        }),
                        other => other,
                    });
                    if let Some(command) = command {
                        let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
                    }
                }
            }
        });
    });
    ui.add_space(6.0);
    let pitch = common_field(specs, |spec| match spec {
        StitchSpec::Fill(params) => Some(params.pitch),
        _ => None,
    });
    spec_slider(
        ui,
        p,
        editor,
        gesture,
        specs,
        tr("props.pitch"),
        pitch,
        4.0,
        0.1..=50.0,
        0.1,
        1,
        tr("props.mm_unit"),
        |spec, value| match spec {
            StitchSpec::Fill(params) => StitchSpec::Fill(FillParams {
                pitch: value,
                ..params
            }),
            other => other,
        },
    );
    ui.add_space(6.0);
    let underlay = common_field(specs, |spec| match spec {
        StitchSpec::Fill(params) => Some(params.underlay),
        _ => None,
    });
    let label = tr("props.underlay");
    if widgets::switch_row(ui, p, label, underlay.unwrap_or(false), true).clicked() {
        let next = !underlay.unwrap_or(false);
        let command = spec_batch(specs, |spec, _| match spec {
            StitchSpec::Fill(params) => StitchSpec::Fill(FillParams {
                underlay: next,
                ..params
            }),
            other => other,
        });
        if let Some(command) = command {
            let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
        }
    }
    ui.add_space(6.0);
    let pull = common_field(specs, |spec| match spec {
        StitchSpec::Fill(params) => Some(params.pull_comp),
        _ => None,
    });
    let pull_text = pull.map_or_else(
        || tr("props.mixed").to_owned(),
        |value| tr_args("props.mm_value", &[("value", &format::number(value, 2))]),
    );
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("props.pull_comp"))
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let plus = ui
                .add(theme::small_button(tr("props.plus")))
                .accessible_name(tr("props.pull_up"));
            ui.label(
                RichText::new(pull_text)
                    .font(FontId::new(12.0, FontFamily::Monospace))
                    .color(p.ink),
            );
            let minus = ui
                .add(theme::small_button(tr("props.minus")))
                .accessible_name(tr("props.pull_down"));
            for (response, delta) in [(minus, -0.05), (plus, 0.05)] {
                if response.clicked() {
                    let base = pull.unwrap_or(0.0);
                    let next = (((base + delta) * 100.0).round() / 100.0).clamp(0.0, 10.0);
                    let command = spec_batch(specs, |spec, _| match spec {
                        StitchSpec::Fill(params) => StitchSpec::Fill(FillParams {
                            pull_comp: next,
                            ..params
                        }),
                        other => other,
                    });
                    if let Some(command) = command {
                        let _ = widgets::run_direct(editor, gesture, command, CommandKind::Stitch);
                    }
                }
            }
        });
    });
}

/// The shape of `object` edited by a node: the main shape or contour
/// `contour`.
fn node_shape(object: &ricuci_doc::Object, contour: Option<usize>) -> Option<&Shape> {
    let ObjectBody::Shape {
        shape, contours, ..
    } = &object.body
    else {
        return None;
    };
    match contour {
        None => Some(shape),
        Some(index) => contours.get(index).map(|contour| &contour.shape),
    }
}

fn apply_node_kind(
    editor: &mut Editor,
    gesture: &mut Gesture,
    node_ref: crate::editor::NodeRef,
    value: u8,
) {
    let (command, kind) = {
        let doc = editor.document();
        let Some(obj) = doc.object(node_ref.object) else {
            return;
        };
        let ObjectBody::Shape {
            shape, contours, ..
        } = &obj.body
        else {
            return;
        };
        let Some(target) = node_shape(obj, node_ref.contour) else {
            return;
        };
        if node_ref.index >= target.nodes.len() {
            return;
        }
        let new_kind = match value {
            0 => NodeKind::Auto,
            1 => {
                let (handle_in, handle_out) = target
                    .handles(node_ref.index)
                    .unwrap_or((Vec2::ZERO, Vec2::ZERO));
                NodeKind::Curve {
                    handle_in,
                    handle_out,
                }
            }
            _ => NodeKind::Corner,
        };
        let mut nodes = target.nodes.clone();
        nodes[node_ref.index].kind = new_kind;
        match node_ref.contour {
            None => (
                Command::SetNodes {
                    id: node_ref.object,
                    nodes,
                    closed: shape.closed,
                },
                CommandKind::EditNodes,
            ),
            Some(index) => {
                let mut new_contours = contours.clone();
                new_contours[index].shape.nodes = nodes;
                (
                    Command::SetContours {
                        id: node_ref.object,
                        contours: new_contours,
                    },
                    CommandKind::Contours,
                )
            }
        }
    };
    let _ = widgets::run_direct(editor, gesture, command, kind);
}

fn show_node(
    ui: &mut Ui,
    p: &Palette,
    editor: &mut Editor,
    node_ref: crate::editor::NodeRef,
    gesture: &mut Gesture,
) {
    let (node_index, current) = {
        let Some(obj) = editor.document().object(node_ref.object) else {
            return;
        };
        let Some(target) = node_shape(obj, node_ref.contour) else {
            return;
        };
        let Some(node) = target.nodes.get(node_ref.index) else {
            return;
        };
        (node_ref.index, *node)
    };
    let kind = match current.kind {
        NodeKind::Auto => 0_u8,
        NodeKind::Corner => 2_u8,
        NodeKind::Curve { .. } => 1_u8,
    };
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(10.0);
    let label = tr_args("props.node", &[("index", &(node_index + 1).to_string())]);
    ui.label(
        RichText::new(label)
            .font(fonts::sans_medium(10.5))
            .color(p.ink2),
    );
    ui.add_space(4.0);
    let width = ((ui.available_width() - 12.0) / 3.0).max(40.0);
    let mut chosen: Option<u8> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (value, label) in [
            (0_u8, tr("props.node_auto")),
            (1_u8, tr("props.node_curve")),
            (2_u8, tr("props.node_corner")),
        ] {
            let selected = kind == value;
            if ui
                .add_sized(
                    [width, theme::SMALL_BUTTON_HEIGHT],
                    theme::small_button(label).selected(selected),
                )
                .accessible_name(label)
                .clicked()
                && !selected
            {
                chosen = Some(value);
            }
        }
    });
    if let Some(value) = chosen {
        apply_node_kind(editor, gesture, node_ref, value);
    }
    widgets::muted_text(ui, p, tr("props.node_hint"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_come_in_the_order_of_the_ids() {
        let mut doc = Document::new();
        let ids = doc.new_ids(20);
        for &id in &ids {
            doc.objects.push(Object {
                id,
                name: String::new(),
                thread: None,
                body: ObjectBody::StitchBlock {
                    points: Vec::new(),
                    color_change_at: None,
                },
            });
        }
        let check = |wanted: Vec<ObjectId>| {
            let found: Vec<ObjectId> = objects_of(&doc, &wanted).iter().map(|o| o.id).collect();
            assert_eq!(found, wanted);
        };
        check(ids.clone());
        check(ids.iter().rev().copied().collect());
        check(ids[5..15].to_vec());
        check(ids.iter().step_by(2).copied().collect());
        check(ids[..3].to_vec());
        // An object that is not there is left out.
        let gone = doc.objects.remove(9).id;
        let found: Vec<ObjectId> = objects_of(&doc, &ids).iter().map(|o| o.id).collect();
        assert_eq!(found.len(), 19);
        assert!(!found.contains(&gone));
    }
}
