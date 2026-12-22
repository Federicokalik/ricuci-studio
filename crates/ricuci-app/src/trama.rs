// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Trama: the bar of the sewing order with its player (ADR 0015,
//! point 7).
//!
//! - One block per object, as wide as its stitches, in the colour of its
//!   thread; a click selects the object and moves the playhead after it.
//! - Player: play and pause, previous and next colour; while it plays or
//!   stands before the end, the stitches after the playhead are drawn faded
//!   ([`TramaState::playhead`] → `canvas::Scene::playhead`).
//! - Estimated time at 700 stitches per minute.
//! - A design can have more objects than the bar has points. Neighbouring
//!   blocks narrower than [`NARROW_PT`] are one strip with their colours; a
//!   click there selects the object under the pointer.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Layout, Pos2, Rect, RichText, Role,
    Sense, Shape, Stroke, StrokeKind, Vec2, WidgetInfo,
};
use ricuci_doc::{Object, ObjectId};

use crate::editor::Editor;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::mesh::StitchMesh;
use crate::theme::{self, Palette};

/// Duration of a complete playback from start to end, in seconds of
/// `egui::InputState::time`.
const PLAY_DURATION_S: f64 = 10.0;
/// Stitches per minute for the estimated time.
const STITCHES_PER_MINUTE: f64 = 700.0;
/// Height of the lane area: room for group marks, the bar and time ticks.
const LANE_HEIGHT: f32 = 68.0;
/// Top offset of the lane bar inside the lane area, in points.
const BAR_TOP_PT: f32 = 16.0;
/// Height of the lane bar, in points.
const BAR_HEIGHT_PT: f32 = 34.0;
/// Width under which neighbouring blocks share a strip, in points.
const NARROW_PT: f32 = 1.0;
/// Room of a group number above the bar, in points.
const GROUP_LABEL_PT: f32 = 16.0;
/// Time ticks below the bar: their fractions of the whole design.
const TICK_FRACTIONS: [f32; 6] = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0];

/// State of the Trama across frames.
#[derive(Debug, Default)]
pub struct TramaState {
    /// Instance index of the playhead; `None` at the end (every stitch sewn).
    playhead: Option<u32>,
    /// Whether the player is advancing the playhead with the clock.
    playing: bool,
    /// Time (`InputState::time`) at which the current playback started.
    play_started: f64,
    /// Fraction of the design at which the current playback started.
    play_from: f64,
    /// Generation of the document whose plays the state knows.
    generation: Option<u64>,
    /// Number of instances of that generation.
    instances: usize,
    /// The blocks of the document and the generation they were built for.
    sewing: Option<(u64, Arc<Sewing>)>,
}

/// What the Trama shows of a document.
#[derive(Debug)]
struct Sewing {
    blocks: Vec<TramaBlock>,
    /// The first instance of each colour group.
    starts: Vec<u32>,
    /// The text of the header.
    stats: String,
}

impl TramaState {
    /// The blocks of the document of `editor`, built once per generation.
    fn sewing(&mut self, editor: &Editor, mesh: &StitchMesh, total: u32) -> Arc<Sewing> {
        let generation = editor.generation();
        if let Some((built, sewing)) = &self.sewing
            && *built == generation
        {
            return Arc::clone(sewing);
        }
        let blocks = build_blocks(editor, mesh, total);
        let sewing = Arc::new(Sewing {
            starts: group_starts(&blocks),
            stats: stats_text(mesh, &blocks),
            blocks,
        });
        self.sewing = Some((generation, Arc::clone(&sewing)));
        sewing
    }

    /// The instance index of the playhead for the renderer: instances from it
    /// on are drawn faded. `None` at the end (every stitch sewn).
    #[must_use]
    pub fn playhead(&self) -> Option<u32> {
        self.playhead
    }

    /// Follows the open document: a new generation with a different number of
    /// instances sends the playhead back to the end and stops the player.
    fn prepare_document(&mut self, generation: u64, instances: usize, total: u32) {
        let known = self.generation.is_some();
        if self.generation != Some(generation) {
            let different = known && self.instances != instances;
            self.generation = Some(generation);
            self.instances = instances;
            if different {
                self.playing = false;
                self.playhead = None;
            }
        } else {
            self.instances = instances;
        }
        self.playhead = normalize_playhead(self.playhead, total);
    }

    /// Advances a running playback to `now`.
    fn advance(&mut self, now: f64, total: u32) {
        if !self.playing {
            return;
        }
        if total == 0 {
            self.playing = false;
            self.playhead = None;
            return;
        }
        let elapsed = if now.is_finite() && self.play_started.is_finite() {
            (now - self.play_started).max(0.0)
        } else {
            0.0
        };
        let fraction = self.play_from + elapsed / PLAY_DURATION_S;
        if !fraction.is_finite() || fraction >= 1.0 {
            self.playing = false;
            self.playhead = None;
        } else {
            self.playhead = Some(instance_at_fraction(fraction, total));
        }
    }

    /// Starts or pauses the player at `now`.
    fn toggle_play(&mut self, now: f64, total: u32) {
        if self.playing {
            self.playing = false;
            return;
        }
        if total == 0 {
            self.playing = false;
            self.playhead = None;
            return;
        }
        let current = self.playhead.unwrap_or(total).min(total);
        let start_fraction = if current >= total {
            0.0
        } else {
            f64::from(current) / f64::from(total)
        };
        self.playing = true;
        self.play_started = if now.is_finite() { now } else { 0.0 };
        self.play_from = start_fraction;
        self.playhead =
            normalize_playhead(Some(instance_at_fraction(start_fraction, total)), total);
    }

    /// Moves the playhead to `fraction` of the design and stops the player.
    fn seek_fraction(&mut self, fraction: f32, total: u32) {
        self.playing = false;
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if total == 0 || fraction >= 0.995 {
            self.playhead = None;
        } else {
            self.playhead = normalize_playhead(
                Some(instance_at_fraction(f64::from(fraction), total)),
                total,
            );
        }
    }
}

/// Clamps a playhead to `0..total`; an index at or past `total` is the end.
fn normalize_playhead(playhead: Option<u32>, total: u32) -> Option<u32> {
    match playhead {
        Some(index) if total > 0 && index < total => Some(index),
        _ => None,
    }
}

/// Fraction of the design to an instance index: 0 to 0, 0.5 to half of
/// `total`, 1 to `total - 1`; never at or past `total`.
fn instance_at_fraction(fraction: f64, total: u32) -> u32 {
    if total == 0 {
        return 0;
    }
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let raw = (fraction * f64::from(total)).floor();
    let max = f64::from(total - 1);
    if raw.is_finite() {
        raw.clamp(0.0, max) as u32
    } else {
        0
    }
}

/// One object of the Trama: its instance span, name and thread colour.
#[derive(Debug, Clone)]
struct TramaBlock {
    id: ObjectId,
    name: String,
    first: u32,
    count: u32,
    rgb: [u8; 3],
}

/// Builds the blocks of the Trama from the mesh spans and the document.
fn build_blocks(editor: &Editor, mesh: &StitchMesh, total: u32) -> Vec<TramaBlock> {
    let objects: HashMap<ObjectId, &Object> = editor
        .document()
        .objects
        .iter()
        .map(|object| (object.id, object))
        .collect();
    mesh.spans
        .iter()
        .map(|span| {
            let object = objects.get(&span.id).copied();
            let name = object.map_or_else(String::new, |o| o.name.clone());
            let first = u32::try_from(span.first).unwrap_or(total).min(total);
            let count = u32::try_from(span.count).unwrap_or(0);
            let instance_rgb = if count > 0 && (span.first as u32) < total {
                mesh.instances
                    .get(span.first)
                    .map(|i| [i.rgba[0], i.rgba[1], i.rgba[2]])
            } else {
                None
            };
            let thread_rgb = object.and_then(|o| o.thread.as_ref()).map(|t| {
                [
                    ((t.rgb >> 16) & 0xFF) as u8,
                    ((t.rgb >> 8) & 0xFF) as u8,
                    (t.rgb & 0xFF) as u8,
                ]
            });
            let rgb = instance_rgb.or(thread_rgb).unwrap_or([0x8E, 0x8A, 0x80]);
            TramaBlock {
                id: span.id,
                name,
                first,
                count,
                rgb,
            }
        })
        .collect()
}

/// The first instance of each run of consecutive objects with the same thread.
fn group_starts(blocks: &[TramaBlock]) -> Vec<u32> {
    let mut starts = Vec::new();
    let mut previous: Option<[u8; 3]> = None;
    for block in blocks {
        if previous != Some(block.rgb) {
            starts.push(block.first);
            previous = Some(block.rgb);
        }
    }
    starts
}

fn distinct_colors(blocks: &[TramaBlock]) -> usize {
    let seen: HashSet<[u8; 3]> = blocks.iter().map(|block| block.rgb).collect();
    seen.len()
}

/// Estimated minutes at [`STITCHES_PER_MINUTE`], at least one (as the mockup)
/// when there is something to sew, zero for an empty design.
fn estimated_minutes(stitches: usize) -> usize {
    if stitches == 0 {
        return 0;
    }
    let minutes = (stitches as f64 / STITCHES_PER_MINUTE).round();
    if minutes.is_finite() && minutes >= 1.0 {
        minutes as usize
    } else {
        1
    }
}

/// Estimated sewing time in whole seconds at [`STITCHES_PER_MINUTE`].
fn estimated_seconds(stitches: usize) -> u64 {
    let seconds = (stitches as f64 * 60.0 / STITCHES_PER_MINUTE).round();
    if seconds.is_finite() && seconds >= 0.0 {
        seconds as u64
    } else {
        0
    }
}

/// A time tick: «2'» on the minute, «1'30"» otherwise.
fn tick_text(seconds: u64) -> String {
    let minutes = (seconds / 60).to_string();
    let rest = seconds % 60;
    if rest == 0 {
        tr_args("trama.tick", &[("minutes", &minutes)])
    } else {
        tr_args(
            "trama.tick_seconds",
            &[("minutes", &minutes), ("seconds", &format!("{rest:02}"))],
        )
    }
}

/// The target of «Colore precedente»: the start of the current colour group,
/// or of the previous group when the playhead already sits on a group start.
fn previous_color_target(starts: &[u32], playhead: Option<u32>, total: u32) -> Option<u32> {
    if starts.is_empty() || total == 0 {
        return None;
    }
    let position = playhead.unwrap_or(total);
    let mut index = 0usize;
    for (i, &start) in starts.iter().enumerate() {
        if start <= position {
            index = i;
        }
    }
    let at_start = starts.get(index).copied().unwrap_or(position) == position;
    let target = if at_start {
        index.saturating_sub(1)
    } else {
        index
    };
    starts.get(target).copied()
}

/// The target of «Colore successivo»: the start of the next colour group,
/// or `None` (the end) when the playhead is in the last group.
fn next_color_target(starts: &[u32], playhead: Option<u32>, total: u32) -> Option<u32> {
    if starts.is_empty() || total == 0 {
        return None;
    }
    let position = playhead.unwrap_or(total);
    starts.iter().copied().find(|&start| start > position)
}

/// The stats text of the Trama header.
fn stats_text(mesh: &StitchMesh, blocks: &[TramaBlock]) -> String {
    let stitches = format::counted(mesh.stats.stitches, format::Counted::Stitches);
    let colors = format::counted(distinct_colors(blocks), format::Counted::Colors);
    let changes = format::counted(
        group_starts(blocks).len().saturating_sub(1),
        format::Counted::Changes,
    );
    let minutes = estimated_minutes(mesh.stats.stitches).to_string();
    tr_args(
        "trama.stats",
        &[
            ("stitches", &stitches),
            ("colors", &colors),
            ("changes", &changes),
            ("minutes", &minutes),
        ],
    )
}

/// What kind of icon a player button draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Play,
    Pause,
    PreviousColor,
    NextColor,
}

/// Draws and interacts with one icon button of the player.
fn icon_button(
    ui: &mut egui::Ui,
    size: f32,
    icon: Icon,
    name: &str,
    palette: &Palette,
    primary: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let response = response.accessible_name(name.to_owned());
    let painter = ui.painter();
    let center = rect.center();
    if primary {
        painter.circle_filled(center, size * 0.5, palette.ink);
    } else if response.hovered() || response.is_pointer_button_down_on() {
        painter.rect_filled(rect, CornerRadius::same(theme::FIELD_RADIUS), palette.bg2);
    }
    let foreground = if primary { palette.panel } else { palette.ink };
    let scale = size * 0.42;
    match icon {
        Icon::Play => {
            let points = vec![
                Pos2::new(center.x - scale * 0.62, center.y - scale),
                Pos2::new(center.x - scale * 0.62, center.y + scale),
                Pos2::new(center.x + scale * 0.95, center.y),
            ];
            painter.add(Shape::convex_polygon(points, foreground, Stroke::NONE));
        }
        Icon::Pause => {
            let bar_w = scale * 0.48;
            let bar_h = scale * 1.8;
            let offset = scale * 0.55;
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(center.x - offset, center.y),
                    Vec2::new(bar_w, bar_h),
                ),
                0,
                foreground,
            );
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(center.x + offset, center.y),
                    Vec2::new(bar_w, bar_h),
                ),
                0,
                foreground,
            );
        }
        Icon::PreviousColor => {
            let stroke = Stroke::new(1.8, foreground);
            let bar_x = center.x - scale * 0.85;
            painter.line_segment(
                [
                    Pos2::new(bar_x, center.y - scale),
                    Pos2::new(bar_x, center.y + scale),
                ],
                stroke,
            );
            let points = vec![
                Pos2::new(center.x + scale * 0.85, center.y - scale),
                Pos2::new(center.x + scale * 0.85, center.y + scale),
                Pos2::new(center.x - scale * 0.25, center.y),
            ];
            painter.add(Shape::convex_polygon(points, foreground, Stroke::NONE));
        }
        Icon::NextColor => {
            let stroke = Stroke::new(1.8, foreground);
            let bar_x = center.x + scale * 0.85;
            painter.line_segment(
                [
                    Pos2::new(bar_x, center.y - scale),
                    Pos2::new(bar_x, center.y + scale),
                ],
                stroke,
            );
            let points = vec![
                Pos2::new(center.x - scale * 0.85, center.y - scale),
                Pos2::new(center.x - scale * 0.85, center.y + scale),
                Pos2::new(center.x + scale * 0.25, center.y),
            ];
            painter.add(Shape::convex_polygon(points, foreground, Stroke::NONE));
        }
    }
    response
}

/// A dark or light text colour for a block of `rgb`, as the mockup.
fn contrast_color(rgb: [u8; 3]) -> Color32 {
    let luminance =
        (0.299 * f32::from(rgb[0]) + 0.587 * f32::from(rgb[1]) + 0.114 * f32::from(rgb[2])) / 255.0;
    if luminance > 0.22 {
        Color32::from_rgb(0x17, 0x15, 0x0F)
    } else {
        Color32::WHITE
    }
}

/// The rectangle of `block` inside the bar `bar`.
fn block_rect(bar: Rect, block: &TramaBlock, total: u32) -> Rect {
    if total == 0 || bar.width() <= 0.0 {
        return Rect::from_min_size(bar.min, Vec2::ZERO);
    }
    let total_f = total as f32;
    let first = (block.first.min(total)) as f32 / total_f;
    let end = (block.first.saturating_add(block.count).min(total)) as f32 / total_f;
    let x0 = bar.left() + bar.width() * first;
    let x1 = bar.left() + bar.width() * end;
    let width = (x1 - x0).max(1.0).min(bar.width());
    let left = x0.min(bar.right() - width).max(bar.left());
    Rect::from_min_size(Pos2::new(left, bar.top()), Vec2::new(width, bar.height()))
}

/// The blocks as the bar shows them: a range of one block has its own button,
/// a longer one is a strip of neighbours narrower than [`NARROW_PT`].
fn bar_items(blocks: &[TramaBlock], bar_width: f32, total: u32) -> Vec<Range<usize>> {
    let narrow =
        |block: &TramaBlock| block.count as f32 / total.max(1) as f32 * bar_width < NARROW_PT;
    let mut items: Vec<Range<usize>> = Vec::new();
    let mut open = false;
    for (index, block) in blocks.iter().enumerate() {
        let joins = narrow(block);
        match items.last_mut() {
            Some(last) if joins && open => last.end = index + 1,
            _ => items.push(index..index + 1),
        }
        open = joins;
    }
    items
}

/// The block of `blocks` (in sewing order) with the instance at `x`.
fn block_at(blocks: &[TramaBlock], bar: Rect, x: f32, total: u32) -> Option<usize> {
    let fraction = f64::from((x - bar.left()) / bar.width().max(1.0));
    let instance = instance_at_fraction(fraction, total);
    let after = blocks.partition_point(|block| block.first <= instance);
    // A block without stitches shares its place with the next one.
    let found = blocks.get(..after)?.iter().rposition(|b| b.count > 0);
    found.or_else(|| (!blocks.is_empty()).then_some(0))
}

/// The box of a strip.
fn strip_rect(bar: Rect, strip: &[TramaBlock], total: u32) -> Rect {
    match (strip.first(), strip.last()) {
        (Some(first), Some(last)) => {
            block_rect(bar, first, total).union(block_rect(bar, last, total))
        }
        _ => Rect::from_min_size(bar.min, Vec2::ZERO),
    }
}

/// Draws a strip: one band for each run of pixels of the same colour, and the
/// frame of each run of selected blocks.
fn paint_strip(
    painter: &egui::Painter,
    bar: Rect,
    rect: Rect,
    strip: &[TramaBlock],
    total: u32,
    selected: &HashSet<ObjectId>,
    palette: &Palette,
) {
    let pixel = 1.0 / painter.pixels_per_point().max(0.1);
    let color = |rgb: [u8; 3]| Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let pixels = (rect.width() / pixel).ceil().max(1.0) as usize;
    let mut band: Option<(f32, [u8; 3])> = None;
    let fill = |from: f32, to: f32, rgb: [u8; 3]| {
        let area = Rect::from_x_y_ranges(from..=to.min(rect.right()), rect.y_range());
        painter.rect_filled(area, 0, color(rgb));
    };
    for step in 0..pixels {
        let x = rect.left() + step as f32 * pixel;
        let Some(block) =
            block_at(strip, bar, x + pixel * 0.5, total).and_then(|index| strip.get(index))
        else {
            continue;
        };
        match band {
            Some((_, rgb)) if rgb == block.rgb => {}
            Some((from, rgb)) => {
                fill(from, x, rgb);
                band = Some((x, block.rgb));
            }
            None => band = Some((x, block.rgb)),
        }
    }
    if let Some((from, rgb)) = band {
        fill(from, rect.right(), rgb);
    }

    let mut frame: Option<Rect> = None;
    let stroke = |frame: Rect| {
        painter.rect_stroke(
            frame,
            CornerRadius::same(3),
            Stroke::new(2.0, palette.acc),
            StrokeKind::Inside,
        );
    };
    for block in strip.iter().filter(|block| selected.contains(&block.id)) {
        let area = block_rect(bar, block, total);
        frame = match frame {
            Some(open) if area.left() <= open.right() + pixel => Some(open.union(area)),
            Some(open) => {
                stroke(open);
                Some(area)
            }
            None => Some(area),
        };
    }
    if let Some(frame) = frame {
        stroke(frame);
    }
}

/// The block a click on a strip chooses: the one under the pointer, or from
/// the keyboard the one after the only selected block, round the strip.
fn strip_choice(
    strip: &[TramaBlock],
    bar: Rect,
    pointer: Option<Pos2>,
    total: u32,
    selected: &HashSet<ObjectId>,
) -> Option<ObjectId> {
    let index = match pointer {
        Some(pos) => block_at(strip, bar, pos.x, total)?,
        None if selected.len() == 1 => strip
            .iter()
            .position(|block| selected.contains(&block.id))
            .map_or(0, |index| (index + 1) % strip.len()),
        None => 0,
    };
    strip.get(index).map(|block| block.id)
}

/// Draws the Trama into `ui` (the slot the panels give it) and handles its
/// input: selection of an object, playhead, player.
pub fn show(ui: &mut egui::Ui, state: &mut TramaState, editor: &mut Editor) {
    let palette = theme::palette_of(ui);
    let mesh = Arc::clone(editor.mesh());
    let generation = editor.generation();
    let total = u32::try_from(mesh.instances.len()).unwrap_or(u32::MAX);
    state.prepare_document(generation, mesh.instances.len(), total);
    let now = ui.input(|i| i.time);
    state.advance(now, total);

    let sewing = state.sewing(editor, &mesh, total);
    let (blocks, starts) = (&sewing.blocks, &sewing.starts);
    let seconds = estimated_seconds(mesh.stats.stitches);
    let selected: HashSet<ObjectId> = editor.selection().iter().copied().collect();

    let mut play_clicked = false;
    let mut prev_clicked = false;
    let mut next_clicked = false;
    let mut clicked_block: Option<ObjectId> = None;
    let mut lane_seek: Option<f32> = None;

    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label(tr("trama.name")),
        |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("trama.title"))
                            .font(FontId::new(11.5, FontFamily::Proportional))
                            .color(palette.ink2),
                    )
                    .selectable(false),
                );
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(sewing.stats.as_str())
                                .font(FontId::new(11.0, FontFamily::Monospace))
                                .color(palette.ink2),
                        )
                        .selectable(false),
                    );
                });
            });

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let play_name = if state.playing {
                    tr("trama.pause")
                } else {
                    tr("trama.play")
                };
                let play_icon = if state.playing {
                    Icon::Pause
                } else {
                    Icon::Play
                };
                if icon_button(ui, 40.0, play_icon, play_name, &palette, true).clicked() {
                    play_clicked = true;
                }
                if icon_button(
                    ui,
                    32.0,
                    Icon::PreviousColor,
                    tr("trama.prev_color"),
                    &palette,
                    false,
                )
                .clicked()
                {
                    prev_clicked = true;
                }
                if icon_button(
                    ui,
                    32.0,
                    Icon::NextColor,
                    tr("trama.next_color"),
                    &palette,
                    false,
                )
                .clicked()
                {
                    next_clicked = true;
                }
                ui.add_space(6.0);
                let lane_width = ui.available_width().max(120.0);
                let (lane_rect, lane_response) = ui.allocate_exact_size(
                    Vec2::new(lane_width, LANE_HEIGHT),
                    Sense::click_and_drag(),
                );
                lane_response
                    .widget_info(|| WidgetInfo::labeled(Role::Button, true, tr("trama.seek")));
                let lane_response = lane_response.accessible_name(tr("trama.seek"));
                let bar = Rect::from_min_size(
                    Pos2::new(lane_rect.left(), lane_rect.top() + BAR_TOP_PT),
                    Vec2::new(lane_rect.width(), BAR_HEIGHT_PT),
                );

                ui.painter()
                    .rect_filled(bar, CornerRadius::same(6), palette.line);

                for item in bar_items(blocks, bar.width(), total) {
                    let Some(strip) = blocks.get(item) else {
                        continue;
                    };
                    let [block] = strip else {
                        let rect = strip_rect(bar, strip, total);
                        let Some(first) = strip.first() else {
                            continue;
                        };
                        let response = ui.interact(
                            rect,
                            ui.make_persistent_id(("trama_strip", first.id.0)),
                            Sense::click(),
                        );
                        let name =
                            tr_args("trama.strip", &[("count", &format::count(strip.len()))]);
                        response
                            .widget_info(|| WidgetInfo::labeled(Role::Button, true, name.as_str()));
                        let painter = ui.painter();
                        paint_strip(painter, bar, rect, strip, total, &selected, &palette);
                        if let Some(pos) = response.hover_pos()
                            && let Some(under) = block_at(strip, bar, pos.x, total)
                                .and_then(|index| strip.get(index))
                        {
                            painter.rect_filled(block_rect(bar, under, total), 0, palette.ink);
                        }
                        if response.clicked() {
                            clicked_block = strip_choice(
                                strip,
                                bar,
                                response.interact_pointer_pos(),
                                total,
                                &selected,
                            );
                        }
                        continue;
                    };
                    let rect = block_rect(bar, block, total);
                    if rect.width() <= 0.0 || rect.height() <= 0.0 {
                        continue;
                    }
                    let is_selected = selected.contains(&block.id);
                    let response = ui.interact(
                        rect,
                        ui.make_persistent_id(("trama_block", block.id.0)),
                        Sense::click(),
                    );
                    response.widget_info(|| {
                        WidgetInfo::selected(Role::Button, true, is_selected, block.name.clone())
                    });
                    let response = response.accessible_name(block.name.clone());
                    let painter = ui.painter();
                    let color = Color32::from_rgb(block.rgb[0], block.rgb[1], block.rgb[2]);
                    let corner = CornerRadius::same(3);
                    painter.rect_filled(rect, corner, color);
                    if response.hovered() {
                        painter.rect_stroke(
                            rect,
                            corner,
                            Stroke::new(1.0, palette.ink),
                            StrokeKind::Inside,
                        );
                    }
                    if is_selected {
                        painter.rect_stroke(
                            rect,
                            corner,
                            Stroke::new(2.0, palette.acc),
                            StrokeKind::Inside,
                        );
                    }
                    let fg = contrast_color(block.rgb);
                    // No name fits in less than the margins.
                    if rect.width() > 8.0 {
                        let galley = painter.layout_no_wrap(
                            block.name.clone(),
                            FontId::new(11.0, FontFamily::Proportional),
                            fg,
                        );
                        if galley.size().x + 8.0 <= rect.width() {
                            let pos = Pos2::new(
                                rect.left() + 5.0,
                                rect.center().y - galley.size().y * 0.5,
                            );
                            painter.with_clip_rect(rect).galley(pos, galley, fg);
                        }
                    }
                    if response.clicked() {
                        clicked_block = Some(block.id);
                    }
                }

                let painter = ui.painter();
                // Group numbers above the bar. With more than fit one after
                // the other, those that would cover the one before stay out.
                let crowded = starts.len() as f32 * GROUP_LABEL_PT > bar.width();
                let mut free_from = f32::NEG_INFINITY;
                for (index, &start) in starts.iter().enumerate() {
                    let x = bar.left() + bar.width() * (start as f32 / total.max(1) as f32);
                    if crowded && x < free_from {
                        continue;
                    }
                    // A number of four digits is wider than one of two.
                    let digits = (index + 1).to_string().len().max(2);
                    free_from = x + GROUP_LABEL_PT + (digits - 2) as f32 * 6.0;
                    painter.text(
                        Pos2::new(x, bar.top() - 13.0),
                        Align2::LEFT_TOP,
                        format!("{:02}", index + 1),
                        FontId::new(9.5, FontFamily::Monospace),
                        palette.ink2,
                    );
                }
                // Time ticks below the bar.
                for fraction in TICK_FRACTIONS {
                    if seconds == 0 {
                        break;
                    }
                    let x = bar.left() + bar.width() * fraction;
                    let label = tick_text((f64::from(fraction) * seconds as f64).round() as u64);
                    // The first tick starts at the left end of the bar, the last
                    // one ends at its right end, the others are centred.
                    let align = if fraction <= 0.0 {
                        Align2::LEFT_TOP
                    } else if fraction >= 1.0 {
                        Align2::RIGHT_TOP
                    } else {
                        Align2::CENTER_TOP
                    };
                    painter.text(
                        Pos2::new(x, bar.bottom() + 3.0),
                        align,
                        label,
                        FontId::new(9.5, FontFamily::Monospace),
                        palette.ink2,
                    );
                }
                // The playhead.
                if let Some(index) = state.playhead()
                    && total > 0
                {
                    let x = bar.left() + bar.width() * (index as f32 / total as f32);
                    painter.line_segment(
                        [
                            Pos2::new(x, bar.top() - 4.0),
                            Pos2::new(x, bar.bottom() + 4.0),
                        ],
                        Stroke::new(2.0, palette.acc),
                    );
                    let top = bar.top() - 4.0;
                    painter.add(Shape::convex_polygon(
                        vec![
                            Pos2::new(x, top - 4.0),
                            Pos2::new(x + 4.0, top),
                            Pos2::new(x, top + 4.0),
                            Pos2::new(x - 4.0, top),
                        ],
                        palette.acc,
                        Stroke::NONE,
                    ));
                }

                if clicked_block.is_none()
                    && (lane_response.clicked() || lane_response.dragged())
                    && let Some(pos) = lane_response.interact_pointer_pos()
                    && bar.width() > 0.0
                {
                    lane_seek = Some(((pos.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
                }
            });
        },
    );

    if play_clicked {
        state.toggle_play(now, total);
    }
    if prev_clicked {
        state.playing = false;
        state.playhead =
            normalize_playhead(previous_color_target(starts, state.playhead, total), total);
    }
    if next_clicked {
        state.playing = false;
        state.playhead =
            normalize_playhead(next_color_target(starts, state.playhead, total), total);
    }
    if let Some(id) = clicked_block {
        editor.set_selection(vec![id]);
        if let Some(block) = blocks.iter().find(|b| b.id == id) {
            state.playing = false;
            let end = block.first.saturating_add(block.count);
            state.playhead = normalize_playhead(Some(end), total);
        }
    }
    if let Some(fraction) = lane_seek {
        state.seek_fraction(fraction, total);
    }

    if state.playing {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_ticks_show_seconds_when_needed() {
        assert_eq!(tick_text(0), "0'");
        assert_eq!(tick_text(120), "2'");
        assert_eq!(tick_text(90), "1'30\"");
        assert_eq!(tick_text(5), "0'05\"");
        // 1507 stitches at 700 per minute: 2 minutes and 9 seconds.
        assert_eq!(estimated_seconds(1507), 129);
        assert_eq!(estimated_minutes(0), 0);
        assert_eq!(estimated_minutes(100), 1);
    }

    fn block(id: u64, first: u32, count: u32, rgb: [u8; 3]) -> TramaBlock {
        TramaBlock {
            id: ObjectId(id),
            name: format!("Oggetto {id}"),
            first,
            count,
            rgb,
        }
    }

    #[test]
    fn playhead_fraction_maps_inside_the_instances() {
        assert_eq!(instance_at_fraction(0.0, 10), 0);
        assert_eq!(instance_at_fraction(0.5, 10), 5);
        assert_eq!(instance_at_fraction(0.99, 10), 9);
        assert_eq!(instance_at_fraction(1.0, 10), 9);
        assert_eq!(instance_at_fraction(2.0, 10), 9);
        assert_eq!(instance_at_fraction(f64::NAN, 10), 0);
        assert_eq!(instance_at_fraction(0.5, 0), 0);
        assert_eq!(normalize_playhead(Some(10), 10), None);
        assert_eq!(normalize_playhead(Some(9), 10), Some(9));
        assert_eq!(normalize_playhead(Some(0), 0), None);
    }

    #[test]
    fn color_groups_follow_consecutive_same_threads() {
        let blocks = [
            block(0, 0, 10, [200, 0, 0]),
            block(1, 10, 5, [200, 0, 0]),
            block(2, 15, 10, [0, 0, 200]),
            block(3, 25, 15, [200, 0, 0]),
        ];
        assert_eq!(group_starts(&blocks), vec![0, 15, 25]);
        assert_eq!(distinct_colors(&blocks), 2);
        let starts = group_starts(&blocks);
        let total = 40;
        // Previous: inside a group goes to its start, at a start to the one
        // before (clamped at the first); from the end to the last start.
        assert_eq!(previous_color_target(&starts, Some(5), total), Some(0));
        assert_eq!(previous_color_target(&starts, Some(15), total), Some(0));
        assert_eq!(previous_color_target(&starts, Some(20), total), Some(15));
        assert_eq!(previous_color_target(&starts, None, total), Some(25));
        assert_eq!(previous_color_target(&starts, Some(0), total), Some(0));
        // Next: the start of the following group, or the end.
        assert_eq!(next_color_target(&starts, Some(0), total), Some(15));
        assert_eq!(next_color_target(&starts, Some(5), total), Some(15));
        assert_eq!(next_color_target(&starts, Some(15), total), Some(25));
        assert_eq!(next_color_target(&starts, Some(25), total), None);
        assert_eq!(next_color_target(&starts, None, total), None);
    }

    #[test]
    fn neighbours_narrower_than_a_point_share_a_strip() {
        let red = [200, 0, 0];
        // 1000 instances on 100 points: ten for each point.
        let blocks = [
            block(0, 0, 400, red),
            block(1, 400, 5, red),
            block(2, 405, 5, red),
            block(3, 410, 5, red),
            block(4, 415, 200, red),
            block(5, 615, 5, red),
            block(6, 620, 380, red),
        ];
        let items = bar_items(&blocks, 100.0, 1000);
        // A narrow block alone keeps its button.
        assert_eq!(items, [0..1, 1..4, 4..5, 5..6, 6..7]);
        // On a wider bar every block has its own.
        assert_eq!(bar_items(&blocks, 1000.0, 1000).len(), blocks.len());
    }

    #[test]
    fn a_click_on_a_strip_finds_the_block_under_the_pointer() {
        let blocks: Vec<TramaBlock> = (0..500)
            .map(|i| block(i, u32::try_from(i).unwrap() * 4, 4, [0, 0, 0]))
            .collect();
        let bar = Rect::from_min_size(Pos2::new(10.0, 0.0), Vec2::new(100.0, 30.0));
        let none = HashSet::new();
        let at = |x: f32| strip_choice(&blocks, bar, Some(Pos2::new(x, 5.0)), 2000, &none);
        assert_eq!(at(10.0), Some(ObjectId(0)));
        assert_eq!(at(60.1), Some(ObjectId(250)));
        assert_eq!(at(110.0), Some(ObjectId(499)));

        // From the keyboard: the first, then one after the other.
        let next = |selected: &HashSet<ObjectId>| strip_choice(&blocks, bar, None, 2000, selected);
        assert_eq!(next(&none), Some(ObjectId(0)));
        assert_eq!(next(&HashSet::from([ObjectId(7)])), Some(ObjectId(8)));
        assert_eq!(next(&HashSet::from([ObjectId(499)])), Some(ObjectId(0)));
    }

    #[test]
    fn a_new_document_rewinds_the_playhead() {
        let mut state = TramaState::default();
        state.prepare_document(1, 40, 40);
        state.playhead = Some(12);
        state.playing = true;
        // Same generation and count: the playhead stays.
        state.prepare_document(1, 40, 40);
        assert_eq!(state.playhead(), Some(12));
        assert!(state.playing);
        // New generation with different instances: back to the end.
        state.prepare_document(2, 30, 30);
        assert_eq!(state.playhead(), None);
        assert!(!state.playing);
    }

    #[test]
    fn playback_runs_for_ten_seconds_and_stops_at_the_end() {
        let mut state = TramaState::default();
        let total = 1000;
        state.toggle_play(5.0, total);
        assert_eq!(state.playhead(), Some(0));
        state.advance(5.0 + 5.0, total);
        assert_eq!(state.playhead(), Some(500));
        state.advance(5.0 + 10.0, total);
        assert_eq!(state.playhead(), None);
        assert!(!state.playing);
    }
}
