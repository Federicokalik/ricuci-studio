// SPDX-License-Identifier: AGPL-3.0-or-later

//! Version history (ADR 0028, mockup `Cronologia.dc.html`): the versions of
//! the open document by day, names, comparison of one version with the
//! current state (side by side or overlaid with a fade) with the list of
//! changes, restore with confirmation and «Salva come copia».
//!
//! What is heavy is cached in [`State`]: the version list is rebuilt only on
//! a new store revision, the diff of a version pair and its preview lines
//! only once per pair, so a frame with two hundred versions stays light.
//! Times are shown in the local time zone and stored in UTC.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin,
    Pos2, Rect, Response, RichText, Role, ScrollArea, Sense, Stroke, Ui, Vec2, WidgetInfo,
};
use ricuci_doc::native::{self, SaveMeta};
use ricuci_doc::versions::{self, Change, Summary, VersionMeta};
use ricuci_doc::{Document, MachineOutput, StitchCache};

use crate::app::RicuciApp;
use crate::files;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::mesh::{self, StitchMesh};
use crate::pages::{Page, page_header};
use crate::theme::{self, Palette};
use crate::versions::{VersionInfo, VersionStoreError};

const LIST_WIDTH: f32 = 340.0;
const DIFF_WIDTH: f32 = 320.0;
const ROW_HEIGHT: f32 = 54.0;
/// Largest number of segments drawn in one preview.
const MAX_PREVIEW_LINES: usize = 2_500;
/// Most old versions kept in the comparison cache.
const CACHE_VERSIONS: usize = 3;

fn state_id() -> egui::Id {
    egui::Id::unique("ricuci_history_state")
}

/// How the two designs are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CompareMode {
    /// Two previews side by side.
    #[default]
    SideBySide,
    /// One preview over the other, with a fade slider.
    Overlay,
}

/// One line of the list: a day caption or a version.
#[derive(Clone, Debug)]
enum ListRow {
    Day(String),
    Version(VersionRow),
}

/// What a version row shows, built once per store revision.
#[derive(Clone, Debug)]
struct VersionRow {
    seq: u64,
    title: String,
    time: String,
    summary: String,
    accessible: String,
    auto: bool,
    named: bool,
}

/// Colour tone of a change badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Ok,
    Warn,
    Err,
}

/// One change, ready to draw.
#[derive(Clone, Debug)]
struct ChangeRow {
    tone: Tone,
    symbol: &'static str,
    text: String,
    swatches: Option<(Option<u32>, Option<u32>)>,
}

/// One segment of a preview, in model millimetres (y up).
#[derive(Clone, Copy, Debug)]
struct PreviewLine {
    a: [f32; 2],
    b: [f32; 2],
    rgba: [u8; 4],
}

/// The stitch lines of a design, thinned, with the hoop to draw around them.
#[derive(Clone, Debug, Default)]
struct Preview {
    lines: Vec<PreviewLine>,
    bounds: Option<[f32; 4]>,
    hoop: [f32; 2],
}

impl Preview {
    fn from_mesh(mesh: &StitchMesh, hoop: [f64; 2]) -> Self {
        let instances = &mesh.instances;
        let step = if instances.len() <= MAX_PREVIEW_LINES {
            1
        } else {
            instances.len().div_ceil(MAX_PREVIEW_LINES)
        };
        let lines = instances
            .iter()
            .step_by(step)
            .map(|segment| PreviewLine {
                a: segment.a,
                b: segment.b,
                rgba: segment.rgba,
            })
            .collect();
        Self {
            lines,
            bounds: mesh.bounds_mm,
            hoop: [hoop[0] as f32, hoop[1] as f32],
        }
    }
}

/// A version read back and prepared for comparison.
struct OldVersion {
    document: Document,
    output: MachineOutput,
    preview: Arc<Preview>,
}

/// Key of a computed diff.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ChangeKey {
    doc_id: String,
    seq: u64,
    generation: u64,
}

/// What the comparison of the selected version with the current state gives.
type Compared = (Arc<Preview>, Arc<Preview>, Arc<Vec<ChangeRow>>);

/// Answer of the desktop save dialog of «Salva come copia».
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct CopyDone {
    path: Option<std::path::PathBuf>,
    ok: bool,
}

/// Persistent state of the page between frames.
#[derive(Clone)]
struct State {
    last_frame: u64,
    list_loaded: bool,
    doc_id: Option<String>,
    list_revision: Option<u64>,
    versions: Vec<VersionInfo>,
    rows: Vec<ListRow>,
    selected: Option<u64>,
    mode: CompareMode,
    mix: f32,
    name_draft: String,
    rename_draft: String,
    rename_for: Option<u64>,
    confirm: Option<u64>,
    /// Versions read back, most recent first, limited to [`CACHE_VERSIONS`].
    old_cache: Vec<(String, u64, Result<Arc<OldVersion>, VersionStoreError>)>,
    /// The computed diffs, most recent first, by version pair.
    changes_cache: Vec<(ChangeKey, Arc<Vec<ChangeRow>>)>,
    /// Preview of the current document, by document and generation.
    current_preview: Option<(String, u64, Arc<Preview>)>,
    /// Last error already shown in a message, by version and generation.
    reported_error: Option<(u64, u64)>,
    /// Desktop: where the save dialog of «Salva come copia» leaves its answer.
    #[cfg(not(target_arch = "wasm32"))]
    copy_job: Option<Arc<std::sync::Mutex<Option<CopyDone>>>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            last_frame: 0,
            list_loaded: false,
            doc_id: None,
            list_revision: None,
            versions: Vec::new(),
            rows: Vec::new(),
            selected: None,
            mode: CompareMode::SideBySide,
            mix: 50.0,
            name_draft: String::new(),
            rename_draft: String::new(),
            rename_for: None,
            confirm: None,
            old_cache: Vec::new(),
            changes_cache: Vec::new(),
            current_preview: None,
            reported_error: None,
            #[cfg(not(target_arch = "wasm32"))]
            copy_job: None,
        }
    }
}

/// A local calendar day and time, for the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalTime {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
}

impl LocalTime {
    fn day(self) -> (i32, u32, u32) {
        (self.year, self.month, self.day)
    }
}

/// `unix` (UTC seconds) in the local time zone: jiff on the desktop, the
/// browser's `Date` on the web.
fn local_time(unix: i64) -> LocalTime {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let timestamp = jiff::Timestamp::from_second(unix).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        let zoned = timestamp.to_zoned_datetime(jiff::tz::TimeZone::system());
        LocalTime {
            year: i32::from(zoned.year()),
            month: u32::try_from(zoned.month()).unwrap_or(1),
            day: u32::try_from(zoned.day()).unwrap_or(1),
            hour: u32::try_from(zoned.hour()).unwrap_or(0),
            minute: u32::try_from(zoned.minute()).unwrap_or(0),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let millis = (unix.max(0) as f64) * 1_000.0;
        let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(millis));
        LocalTime {
            year: i32::try_from(date.get_full_year()).unwrap_or(1970),
            month: date.get_month().saturating_add(1),
            day: date.get_date(),
            hour: date.get_hours(),
            minute: date.get_minutes(),
        }
    }
}

/// Most pairs kept in the diff cache.
const CACHE_PAIRS: usize = 6;

/// The months of the date captions, from `month_1` to `month_12`.
fn month_caption(month: u32) -> &'static str {
    match month {
        1 => tr("history.month_1"),
        2 => tr("history.month_2"),
        3 => tr("history.month_3"),
        4 => tr("history.month_4"),
        5 => tr("history.month_5"),
        6 => tr("history.month_6"),
        7 => tr("history.month_7"),
        8 => tr("history.month_8"),
        9 => tr("history.month_9"),
        10 => tr("history.month_10"),
        11 => tr("history.month_11"),
        12 => tr("history.month_12"),
        _ => tr("history.month_1"),
    }
}

/// The caption of a day group: «Oggi», «Ieri» or the date.
fn day_caption(day: LocalTime, today: LocalTime, yesterday: LocalTime) -> String {
    if day.day() == today.day() {
        return tr("history.today").to_owned();
    }
    if day.day() == yesterday.day() {
        return tr("history.yesterday").to_owned();
    }
    let month = month_caption(day.month);
    if day.year == today.year {
        format!("{} {month}", day.day)
    } else {
        format!("{} {month} {}", day.day, day.year)
    }
}

/// The name shown for a version: its name, or «Salvataggio» / «Automatica».
fn version_title(meta: &VersionMeta) -> String {
    match &meta.name {
        Some(name) => name.clone(),
        None if meta.auto => tr("history.auto").to_owned(),
        None => tr("history.save").to_owned(),
    }
}

/// Summary line: objects, stitches, colours.
fn summary_text(summary: Summary) -> String {
    let objects = match summary.objects {
        1 => tr("history.objects_one").to_owned(),
        n => tr_args("history.objects_many", &[("n", &format::count(n))]),
    };
    let stitches = match summary.stitches {
        1 => tr("history.stitches_one").to_owned(),
        n => tr_args("history.stitches_many", &[("n", &format::count(n))]),
    };
    let colors = match summary.colors {
        1 => tr("history.colors_one").to_owned(),
        n => tr_args("history.colors_many", &[("n", &format::count(n))]),
    };
    tr_args(
        "history.summary",
        &[
            ("objects", &objects),
            ("stitches", &stitches),
            ("colors", &colors),
        ],
    )
}

/// The rows of the left list, newest first, grouped by local day.
fn build_rows(versions: &[VersionInfo], now: i64) -> Vec<ListRow> {
    let today = local_time(now);
    let yesterday = local_time(now.saturating_sub(24 * 3600));
    let mut rows = Vec::with_capacity(versions.len() + 4);
    let mut last_day: Option<(i32, u32, u32)> = None;
    for info in versions {
        let local = local_time(info.meta.time);
        if last_day != Some(local.day()) {
            rows.push(ListRow::Day(day_caption(local, today, yesterday)));
            last_day = Some(local.day());
        }
        let title = version_title(&info.meta);
        let time = format!("{:02}:{:02}", local.hour, local.minute);
        let summary = summary_text(info.meta.summary);
        let accessible = format!("{title}, {time}, {summary}");
        rows.push(ListRow::Version(VersionRow {
            seq: info.meta.seq,
            title,
            time,
            summary,
            accessible,
            auto: info.meta.auto,
            named: info.meta.name.is_some(),
        }));
    }
    rows
}

/// Reads the list into the state cache when the store revision changed.
fn refresh_list(app: &RicuciApp, state: &mut State) {
    let doc_id = app.document_id().map(str::to_owned);
    let revision = app.versions.revision();
    let doc_changed = state.doc_id != doc_id;
    if state.list_loaded && !doc_changed && state.list_revision == Some(revision) {
        return;
    }
    if doc_changed {
        state.doc_id = doc_id.clone();
        state.selected = None;
        state.rename_for = None;
        state.rename_draft.clear();
        state.confirm = None;
        state.old_cache.clear();
        state.changes_cache.clear();
        state.current_preview = None;
        state.reported_error = None;
    }
    let versions = doc_id
        .as_deref()
        .map_or_else(Vec::new, |id| app.versions.list(id));
    // `list` may refresh the index from disk and bump the revision.
    let revision = app.versions.revision();
    state.versions = versions;
    state.rows = build_rows(&state.versions, files::now_unix_seconds());
    state.list_revision = Some(revision);
    state.list_loaded = true;
    if let Some(selected) = state.selected
        && !state.versions.iter().any(|v| v.meta.seq == selected)
    {
        state.selected = None;
        state.rename_for = None;
        state.rename_draft.clear();
    }
}

/// The message of a store error.
fn error_text(error: &VersionStoreError) -> String {
    match error {
        VersionStoreError::Corrupt => tr("history.error_corrupt").to_owned(),
        VersionStoreError::NotFound => tr("history.error_not_found").to_owned(),
        VersionStoreError::TooLarge => tr("history.error_too_large").to_owned(),
        VersionStoreError::BadName => tr("history.error_name").to_owned(),
        VersionStoreError::Write => tr("history.error_write").to_owned(),
        VersionStoreError::BadId => tr("history.error_other").to_owned(),
        VersionStoreError::Loading => tr("history.error_loading").to_owned(),
        VersionStoreError::NamedLimit => tr("history.error_named_limit").to_owned(),
    }
}

/// RGB of a thread colour, for a swatch.
fn thread_color(rgb: Option<u32>) -> Option<Color32> {
    rgb.map(|rgb| {
        Color32::from_rgb(
            ((rgb >> 16) & 0xFF) as u8,
            ((rgb >> 8) & 0xFF) as u8,
            (rgb & 0xFF) as u8,
        )
    })
}

fn color_label(rgb: Option<u32>) -> String {
    match rgb {
        Some(rgb) => format!("#{:06X}", rgb & 0x00FF_FFFF),
        None => tr("history.no_thread").to_owned(),
    }
}

/// One [`Change`] as a row of the diff panel.
fn change_row(change: &Change) -> ChangeRow {
    let warn = |symbol: &'static str, text: String, swatches| ChangeRow {
        tone: Tone::Warn,
        symbol,
        text,
        swatches,
    };
    match change {
        Change::Added { name, .. } => ChangeRow {
            tone: Tone::Ok,
            symbol: "+",
            text: tr_args("history.change_added", &[("name", name)]),
            swatches: None,
        },
        Change::Removed { name, .. } => ChangeRow {
            tone: Tone::Err,
            symbol: "\u{2212}",
            text: tr_args("history.change_removed", &[("name", name)]),
            swatches: None,
        },
        Change::Geometry { name, .. } => warn(
            "~",
            tr_args("history.change_geometry", &[("name", name)]),
            None,
        ),
        Change::Stitch { name, .. } => warn(
            "~",
            tr_args("history.change_stitch", &[("name", name)]),
            None,
        ),
        Change::Color { name, from, to, .. } => {
            let text = tr_args(
                "history.change_color",
                &[
                    ("name", name),
                    ("from", &color_label(*from)),
                    ("to", &color_label(*to)),
                ],
            );
            warn("~", text, Some((*from, *to)))
        }
        Change::Renamed { from, to, .. } => warn(
            "~",
            tr_args("history.change_renamed", &[("from", from), ("to", to)]),
            None,
        ),
        Change::Order => warn("~", tr("history.change_order").to_owned(), None),
        Change::Hoop { from, to } => warn(
            "~",
            tr_args(
                "history.change_hoop",
                &[
                    ("from_w", &format::length(from.0)),
                    ("from_h", &format::length(from.1)),
                    ("to_w", &format::length(to.0)),
                    ("to_h", &format::length(to.1)),
                ],
            ),
            None,
        ),
        Change::Stitches { from, to } => warn(
            "~",
            tr_args(
                "history.change_stitches",
                &[("from", &format::count(*from)), ("to", &format::count(*to))],
            ),
            None,
        ),
        Change::ColorChanges { from, to } => warn(
            "~",
            tr_args(
                "history.change_color_changes",
                &[("from", &format::count(*from)), ("to", &format::count(*to))],
            ),
            None,
        ),
        Change::Trims { from, to } => warn(
            "~",
            tr_args(
                "history.change_trims",
                &[("from", &format::count(*from)), ("to", &format::count(*to))],
            ),
            None,
        ),
        _ => warn("~", tr("history.change_other").to_owned(), None),
    }
}

/// Reads version `seq` into the cache (once per document and version).
fn old_version(
    app: &RicuciApp,
    state: &mut State,
    doc_id: &str,
    seq: u64,
) -> Result<Arc<OldVersion>, VersionStoreError> {
    if let Some((_, _, result)) = state
        .old_cache
        .iter()
        .find(|(id, cached, _)| id == doc_id && *cached == seq)
    {
        return result.clone();
    }
    let result = app.versions.load(doc_id, seq).and_then(|bytes| {
        let document = native::load(&bytes).map_err(|_| VersionStoreError::Corrupt)?;
        let mut cache = StitchCache::new();
        let output = document.to_machine(&mut cache);
        let mesh = mesh::build_from(&output, &document);
        let preview = Preview::from_mesh(&mesh, [document.hoop.width_mm, document.hoop.height_mm]);
        Ok(Arc::new(OldVersion {
            document,
            output,
            preview: Arc::new(preview),
        }))
    });
    // In the browser the snapshot arrives later: wait without remembering
    // the wait as a result.
    if matches!(result, Err(VersionStoreError::Loading)) {
        return result;
    }
    state
        .old_cache
        .insert(0, (doc_id.to_owned(), seq, result.clone()));
    state.old_cache.truncate(CACHE_VERSIONS);
    result
}

/// The current preview of the open document (once per generation).
fn current_preview(app: &RicuciApp, state: &mut State, doc_id: &str) -> Arc<Preview> {
    let generation = app.editor().generation();
    if let Some((cached_doc, cached_gen, preview)) = &state.current_preview
        && cached_doc == doc_id
        && *cached_gen == generation
    {
        return Arc::clone(preview);
    }
    let preview = Arc::new(Preview::from_mesh(
        app.editor().mesh(),
        app.editor().hoop_mm(),
    ));
    state.current_preview = Some((doc_id.to_owned(), generation, Arc::clone(&preview)));
    preview
}

/// The comparison of version `seq` with the current state: old and current
/// previews and the rows of the diff, each computed once per pair.
fn compare(
    app: &RicuciApp,
    state: &mut State,
    doc_id: &str,
    seq: u64,
) -> Result<Compared, VersionStoreError> {
    let old = old_version(app, state, doc_id, seq)?;
    let current = current_preview(app, state, doc_id);
    let generation = app.editor().generation();
    let key = ChangeKey {
        doc_id: doc_id.to_owned(),
        seq,
        generation,
    };
    if let Some((_, rows)) = state
        .changes_cache
        .iter()
        .find(|(cached_key, _)| *cached_key == key)
    {
        return Ok((Arc::clone(&old.preview), current, Arc::clone(rows)));
    }
    let document = app.editor().document();
    let changes = versions::diff(
        &old.document,
        document,
        Some(&old.output.design),
        Some(&app.editor().output().design),
    );
    let rows: Arc<Vec<ChangeRow>> = Arc::new(changes.iter().map(change_row).collect());
    state.changes_cache.insert(0, (key, Arc::clone(&rows)));
    state.changes_cache.truncate(CACHE_PAIRS);
    Ok((Arc::clone(&old.preview), current, rows))
}

/// Cleans a part of a proposed file name of «Salva come copia».
fn clean_file_part(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    let short: String = trimmed.chars().take(60).collect();
    if short.is_empty() {
        "Ricuci".to_owned()
    } else {
        short
    }
}

/// Proposed file name of the copy of version `seq`.
fn copy_file_name(doc_name: &str, title: &str) -> String {
    let doc = clean_file_part(doc_name);
    let version = clean_file_part(title);
    format!("{doc} - {version}.ric")
}

/// Prepares «Salva come copia»: the selected version read back as a new
/// document without its id, and the proposed file name. The open document
/// is not touched. `pub` for the interface tests.
///
/// # Errors
///
/// [`VersionStoreError`] when the version does not read.
pub fn prepare_copy(app: &RicuciApp, seq: u64) -> Result<(String, Vec<u8>), VersionStoreError> {
    let id = app.document_id().ok_or(VersionStoreError::NotFound)?;
    let bytes = app.versions.load(id, seq)?;
    let mut document = native::load(&bytes).map_err(|_| VersionStoreError::Corrupt)?;
    document.id = None;
    let saved = native::save(
        &document,
        &SaveMeta {
            saved_at: files::now_iso_utc(),
            app: env!("CARGO_PKG_VERSION").to_owned(),
        },
    )
    .map_err(|_| VersionStoreError::TooLarge)?;
    let title = app
        .versions
        .list(id)
        .into_iter()
        .find(|v| v.meta.seq == seq)
        .map_or_else(|| tr("history.save").to_owned(), |v| version_title(&v.meta));
    Ok((copy_file_name(app.document_name(), &title), saved))
}

/// The union of the boxes of two previews and their hoops, in model mm.
fn union_bounds(a: &Preview, b: &Preview) -> [f32; 4] {
    let mut min_x = -a.hoop[0] * 0.5;
    let mut max_x = a.hoop[0] * 0.5;
    let mut min_y = -a.hoop[1] * 0.5;
    let mut max_y = a.hoop[1] * 0.5;
    for preview in [a, b] {
        min_x = min_x.min(-preview.hoop[0] * 0.5);
        max_x = max_x.max(preview.hoop[0] * 0.5);
        min_y = min_y.min(-preview.hoop[1] * 0.5);
        max_y = max_y.max(preview.hoop[1] * 0.5);
        if let Some([x0, y0, x1, y1]) = preview.bounds {
            min_x = min_x.min(x0);
            min_y = min_y.min(y0);
            max_x = max_x.max(x1);
            max_y = max_y.max(y1);
        }
    }
    [min_x, min_y, max_x, max_y]
}

/// Maps model millimetres into `rect` keeping the aspect ratio.
fn project(rect: Rect, bounds: [f32; 4], point: [f32; 2]) -> Pos2 {
    let width = (bounds[2] - bounds[0]).max(1.0);
    let height = (bounds[3] - bounds[1]).max(1.0);
    let pad = 18.0;
    let scale = ((rect.width() - 2.0 * pad).max(1.0) / width)
        .min((rect.height() - 2.0 * pad).max(1.0) / height);
    let cx = f32::midpoint(bounds[0], bounds[2]);
    let cy = f32::midpoint(bounds[1], bounds[3]);
    Pos2::new(
        rect.center().x + (point[0] - cx) * scale,
        rect.center().y - (point[1] - cy) * scale,
    )
}

/// Paints one preview inside `rect`; `alpha` scales every line.
fn paint_preview(
    painter: &egui::Painter,
    rect: Rect,
    preview: &Preview,
    bounds: [f32; 4],
    palette: &Palette,
    alpha: f32,
) {
    painter.rect_filled(rect, 10.0, palette.stage);
    painter.rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0, palette.line),
        egui::StrokeKind::Inside,
    );
    let painter = painter.with_clip_rect(rect);
    let half = [preview.hoop[0] * 0.5, preview.hoop[1] * 0.5];
    let hoop = Rect::from_two_pos(
        project(rect, bounds, [-half[0], -half[1]]),
        project(rect, bounds, half),
    );
    painter.rect_filled(hoop, 8.0, palette.panel_solid);
    painter.rect_stroke(
        hoop,
        8.0,
        Stroke::new(1.0, palette.line2),
        egui::StrokeKind::Inside,
    );
    for line in &preview.lines {
        let a = project(rect, bounds, line.a);
        let b = project(rect, bounds, line.b);
        let color = Color32::from_rgba_unmultiplied(
            line.rgba[0],
            line.rgba[1],
            line.rgba[2],
            ((f32::from(line.rgba[3]) * alpha).clamp(0.0, 255.0)) as u8,
        );
        if color.a() == 0 {
            continue;
        }
        painter.line_segment([a, b], Stroke::new(1.15, color));
    }
}

/// Paints the label badge at the top left of a preview.
fn paint_badge(painter: &egui::Painter, rect: Rect, text: &str, palette: &Palette) {
    let galley = painter.layout_no_wrap(text.to_owned(), fonts::sans_medium(12.0), palette.ink);
    let pad = Vec2::new(8.0, 4.0);
    let badge = Rect::from_min_size(rect.min + Vec2::new(12.0, 12.0), galley.size() + pad * 2.0);
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(badge, 999.0, palette.panel);
    painter.rect_stroke(
        badge,
        999.0,
        Stroke::new(1.0, palette.line),
        egui::StrokeKind::Inside,
    );
    painter.galley(badge.min + pad, galley, palette.ink);
}

/// One preview pane with its accessible image name.
fn preview_pane(
    ui: &mut Ui,
    badge: &str,
    accessible: &str,
    preview: &Preview,
    bounds: [f32; 4],
    palette: &Palette,
    alpha: f32,
) {
    let size = ui.available_size();
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, accessible));
    let _ = response.accessible_name(accessible.to_owned());
    let painter = ui.painter_at(rect);
    paint_preview(&painter, rect, preview, bounds, palette, alpha);
    paint_badge(&painter, rect, badge, palette);
}

fn tone_colors(tone: Tone, palette: &Palette) -> (Color32, Color32) {
    let base = match tone {
        Tone::Ok => palette.ok,
        Tone::Warn => palette.warn,
        Tone::Err => palette.err,
    };
    let bg = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 30);
    (bg, base)
}

/// Draws one change row.
fn change_row_widget(ui: &mut Ui, row: &ChangeRow, palette: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (bg, fg) = tone_colors(row.tone, palette);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 6.0, bg);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            row.symbol,
            fonts::mono_medium(12.0),
            fg,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(
                    RichText::new(row.text.as_str())
                        .font(FontId::new(13.0, FontFamily::Proportional))
                        .color(palette.ink),
                )
                .wrap(),
            );
            if let Some((from, to)) = row.swatches {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for color in [from, to] {
                        let (swatch, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        match thread_color(color) {
                            Some(fill) => {
                                ui.painter().rect_filled(swatch, 4.0, fill);
                                ui.painter().rect_stroke(
                                    swatch,
                                    4.0,
                                    Stroke::new(1.0, palette.line2),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            None => {
                                ui.painter().rect_stroke(
                                    swatch,
                                    4.0,
                                    Stroke::new(1.0, palette.line2),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        }
                    }
                });
            }
        });
    });
}

/// Paints one row of the left list.
fn list_row_widget(ui: &mut Ui, row: &ListRow, selected: bool, palette: &Palette) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::click());
    let label = match row {
        ListRow::Day(day) => {
            let painter = ui.painter().with_clip_rect(rect);
            painter.text(
                Pos2::new(rect.left() + 8.0, rect.bottom() - 14.0),
                Align2::LEFT_CENTER,
                day,
                fonts::sans_medium(11.5),
                palette.ink3,
            );
            response.widget_info(|| WidgetInfo::labeled(Role::Label, true, day.as_str()));
            day.clone()
        }
        ListRow::Version(version) => {
            let painter = ui.painter().with_clip_rect(rect);
            if selected {
                painter.rect_filled(rect.shrink2(Vec2::new(2.0, 2.0)), 10.0, palette.sel);
            } else if response.hovered() {
                painter.rect_filled(rect.shrink2(Vec2::new(2.0, 2.0)), 10.0, palette.bg2);
            }
            let dot_color = if selected {
                palette.acc
            } else if version.auto && !version.named {
                palette.ink3
            } else {
                palette.ink
            };
            let dot_radius = if version.auto && !version.named {
                3.0
            } else {
                5.0
            };
            painter.circle_filled(
                Pos2::new(rect.left() + 20.0, rect.top() + 18.0),
                dot_radius,
                dot_color,
            );
            let title_font = if version.auto && !version.named {
                FontId::new(13.0, FontFamily::Proportional)
            } else {
                fonts::sans_medium(13.0)
            };
            let title_x = rect.left() + 34.0;
            let title_y = rect.top() + 18.0;
            let title_galley =
                painter.layout_no_wrap(version.title.clone(), title_font, palette.ink);
            let time_x = title_x + title_galley.size().x + 8.0;
            painter.galley(
                Pos2::new(title_x, title_y - title_galley.size().y * 0.5),
                title_galley,
                palette.ink,
            );
            painter.text(
                Pos2::new(time_x, title_y),
                Align2::LEFT_CENTER,
                &version.time,
                FontId::new(10.5, FontFamily::Monospace),
                palette.ink3,
            );
            painter.text(
                Pos2::new(title_x, rect.top() + 38.0),
                Align2::LEFT_CENTER,
                &version.summary,
                FontId::new(12.0, FontFamily::Proportional),
                palette.ink2,
            );
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, selected, version.accessible.as_str())
            });
            version.accessible.clone()
        }
    };
    response.accessible_name(label)
}

/// What the page asks to do after drawing.
#[derive(Clone, Copy, Debug)]
enum Action {
    Select(u64),
    SaveNow,
    SaveNamed,
    Rename,
    Restore,
    Copy,
}

/// Draws the page.
pub fn show(ui: &mut egui::Ui, app: &mut RicuciApp, palette: &Palette) {
    let ctx = ui.ctx().clone();
    let frame = ctx.cumulative_frame_nr();
    let id = state_id();
    app.versions.set_context(&ctx);
    let mut state = ctx
        .data_mut(|data| data.get_temp::<State>(id))
        .unwrap_or_default();
    if state.last_frame != 0 && frame > state.last_frame.saturating_add(1) {
        state = State::default();
    }
    state.last_frame = frame;

    // Answer of the desktop save dialog of «Salva come copia».
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(slot) = &state.copy_job {
        let done = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(done) = done {
            state.copy_job = None;
            if let Some(path) = done.path {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
                    .to_owned();
                if done.ok {
                    let text = tr_args("history.copy_saved", &[("name", &name)]);
                    app.show_notice(text, false);
                } else {
                    app.show_notice(tr("history.copy_failed").to_owned(), true);
                }
            }
        }
    }

    refresh_list(app, &mut state);
    let doc_id = app.document_id().map(str::to_owned);
    let loading = doc_id
        .as_deref()
        .is_some_and(|id| app.versions.is_loading(id));
    let selected = state.selected;
    let selected_title = selected.and_then(|seq| {
        state
            .versions
            .iter()
            .find(|v| v.meta.seq == seq)
            .map(|v| version_title(&v.meta))
    });

    // The comparison of the selected version with the current state.
    let mut comparison: Option<Result<Compared, VersionStoreError>> = None;
    if let (Some(selected_seq), Some(id)) = (selected, doc_id.as_deref())
        && !loading
    {
        let result = compare(app, &mut state, id, selected_seq);
        if let Err(error) = &result
            && !matches!(error, VersionStoreError::Loading)
        {
            let generation = app.editor().generation();
            if state.reported_error != Some((selected_seq, generation)) {
                app.show_notice(error_text(error), true);
                state.reported_error = Some((selected_seq, generation));
            }
        }
        comparison = Some(result);
    }
    let can_act = matches!(&comparison, Some(Ok(_)));

    let mut action: Option<Action> = None;
    let mut new_mode: Option<CompareMode> = None;

    let leave = page_header(
        ui,
        app,
        palette,
        "history_header",
        tr("page.history"),
        |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let restore_label = tr("history.restore");
                let restore = ui
                    .add_enabled(can_act, primary_button(palette, restore_label))
                    .accessible_name(restore_label);
                if restore.clicked() {
                    action = Some(Action::Restore);
                }
                let copy_label = tr("history.save_copy");
                let copy = ui
                    .add_enabled(can_act, theme::small_button(copy_label))
                    .accessible_name(copy_label);
                if copy.clicked() {
                    action = Some(Action::Copy);
                }
                ui.add_space(4.0);
                for mode in [CompareMode::Overlay, CompareMode::SideBySide] {
                    let label = match mode {
                        CompareMode::SideBySide => tr("history.side_by_side"),
                        CompareMode::Overlay => tr("history.overlay"),
                    };
                    let chosen = state.mode == mode;
                    if ui
                        .add(theme::small_button(label).selected(chosen))
                        .accessible_name(label)
                        .clicked()
                        && !chosen
                    {
                        new_mode = Some(mode);
                    }
                }
            });
        },
    );
    if leave {
        ctx.data_mut(|data| data.remove::<State>(id));
        app.page = Page::Editor;
        return;
    }
    if let Some(mode) = new_mode {
        state.mode = mode;
    }

    // Left: the list of versions, newest first.
    egui::Panel::left("history_list")
        .exact_size(LIST_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(14, 12)),
        )
        .show(ui, |ui| {
            ui.set_width(LIST_WIDTH - 28.0);
            ui.add(
                egui::Label::new(
                    RichText::new(tr("history.list_hint"))
                        .font(FontId::new(12.5, FontFamily::Proportional))
                        .color(palette.ink2),
                )
                .selectable(false),
            );
            ui.add_space(6.0);
            if loading && state.rows.is_empty() {
                ui.label(
                    RichText::new(tr("history.loading"))
                        .font(FontId::new(13.0, FontFamily::Proportional))
                        .color(palette.ink2),
                );
            } else if state.rows.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("history.empty"))
                                .font(FontId::new(13.5, FontFamily::Proportional))
                                .color(palette.ink2),
                        )
                        .wrap(),
                    );
                    ui.add_space(12.0);
                    let label = tr("history.save_now");
                    if ui
                        .add(theme::button(label))
                        .accessible_name(label)
                        .clicked()
                    {
                        action = Some(Action::SaveNow);
                    }
                });
            } else {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, ROW_HEIGHT, state.rows.len(), |ui, range| {
                        for index in range {
                            let Some(row) = state.rows.get(index) else {
                                continue;
                            };
                            let is_selected = match row {
                                ListRow::Version(version) => state.selected == Some(version.seq),
                                ListRow::Day(_) => false,
                            };
                            let response = list_row_widget(ui, row, is_selected, palette);
                            if response.clicked()
                                && let ListRow::Version(version) = row
                            {
                                action = Some(Action::Select(version.seq));
                            }
                        }
                    });
            }
        });

    // Right: diff of the selected version against the current state and the
    // naming forms.
    egui::Panel::right("history_changes")
        .exact_size(DIFF_WIDTH)
        .resizable(false)
        .frame(
            Frame::NONE
                .fill(palette.panel)
                .stroke(Stroke::new(1.0, palette.line))
                .inner_margin(Margin::symmetric(16, 14)),
        )
        .show(ui, |ui| {
            ui.set_width(DIFF_WIDTH - 32.0);
            let has_selected =
                selected.and_then(|seq| state.versions.iter().find(|v| v.meta.seq == seq));
            let footer_height = if has_selected.is_some() { 216.0 } else { 120.0 };
            ScrollArea::vertical()
                .max_height((ui.available_height() - footer_height).max(80.0))
                .auto_shrink([false, false])
                .show(ui, |ui| match (has_selected, &comparison) {
                    (Some(info), Some(Ok((_, _, rows)))) => {
                        let title = version_title(&info.meta);
                        let from_to = tr_args("history.from_to", &[("name", &title)]);
                        ui.add(
                            egui::Label::new(
                                RichText::new(from_to)
                                    .font(FontId::new(11.5, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .selectable(false),
                        );
                        let count = match rows.len() {
                            0 => tr("history.no_changes").to_owned(),
                            1 => tr("history.changes_one").to_owned(),
                            n => tr_args("history.changes_many", &[("n", &format::count(n))]),
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(count)
                                    .font(fonts::sans_medium(18.0))
                                    .color(palette.ink),
                            )
                            .selectable(false),
                        );
                        ui.add_space(6.0);
                        if rows.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tr("history.is_current"))
                                        .font(FontId::new(13.0, FontFamily::Proportional))
                                        .color(palette.ink2),
                                )
                                .selectable(false),
                            );
                        } else {
                            for row in rows.iter() {
                                change_row_widget(ui, row, palette);
                                ui.add_space(2.0);
                            }
                        }
                    }
                    (Some(_), Some(Err(VersionStoreError::Loading))) => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr("history.loading"))
                                    .font(FontId::new(13.0, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .selectable(false),
                        );
                    }
                    (Some(_), Some(Err(error))) => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(error_text(error))
                                    .font(FontId::new(13.0, FontFamily::Proportional))
                                    .color(palette.err),
                            )
                            .wrap(),
                        );
                    }
                    (Some(_), None) => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr("history.loading"))
                                    .font(FontId::new(13.0, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .selectable(false),
                        );
                    }
                    (None, _) => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(tr("history.select_hint"))
                                    .font(FontId::new(13.0, FontFamily::Proportional))
                                    .color(palette.ink2),
                            )
                            .wrap(),
                        );
                    }
                });
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(tr("history.name_label"))
                        .font(fonts::sans_medium(12.5))
                        .color(palette.ink),
                )
                .selectable(false),
            );
            let name_edit = egui::TextEdit::singleline(&mut state.name_draft)
                .desired_width(f32::INFINITY)
                .char_limit(versions::MAX_NAME_BYTES)
                .hint_text(tr("history.name_hint"))
                .font(FontId::new(13.0, FontFamily::Proportional))
                .margin(Margin::symmetric(8, 6));
            let name_response = ui.add(name_edit).accessible_name(tr("history.name_field"));
            let name_enter =
                name_response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            let save_named = tr("history.save_named");
            if name_enter
                || ui
                    .add(theme::small_button(save_named))
                    .accessible_name(save_named)
                    .clicked()
            {
                action = Some(Action::SaveNamed);
            }
            if has_selected.is_some() {
                ui.add_space(10.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(tr("history.rename_title"))
                            .font(fonts::sans_medium(12.5))
                            .color(palette.ink),
                    )
                    .selectable(false),
                );
                let rename_edit = egui::TextEdit::singleline(&mut state.rename_draft)
                    .desired_width(f32::INFINITY)
                    .char_limit(versions::MAX_NAME_BYTES)
                    .hint_text(tr("history.rename_hint"))
                    .font(FontId::new(13.0, FontFamily::Proportional))
                    .margin(Margin::symmetric(8, 6));
                let rename_response = ui
                    .add(rename_edit)
                    .accessible_name(tr("history.rename_field"));
                let rename_enter =
                    rename_response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                let rename_label = tr("history.rename");
                if rename_enter
                    || ui
                        .add(theme::small_button(rename_label))
                        .accessible_name(rename_label)
                        .clicked()
                {
                    action = Some(Action::Rename);
                }
            }
        });

    // Center: the preview side by side or overlaid with a fade slider.
    egui::CentralPanel::default()
        .frame(
            Frame::NONE
                .fill(palette.bg)
                .inner_margin(Margin::symmetric(12, 12)),
        )
        .show(ui, |ui| {
            let waiting = matches!(&comparison, Some(Err(VersionStoreError::Loading)));
            if waiting || (loading && comparison.is_none()) {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        RichText::new(tr("history.loading"))
                            .font(FontId::new(13.0, FontFamily::Proportional))
                            .color(palette.ink2),
                    );
                });
                return;
            }
            let Some(Ok((old, current, _))) = &comparison else {
                ui.centered_and_justified(|ui| {
                    let text = match &comparison {
                        Some(Err(error)) => error_text(error),
                        _ => tr("history.select_hint").to_owned(),
                    };
                    ui.label(
                        RichText::new(text)
                            .font(FontId::new(13.0, FontFamily::Proportional))
                            .color(palette.ink2),
                    );
                });
                return;
            };
            let bounds = union_bounds(old, current);
            let title = selected_title.clone().unwrap_or_default();
            let version_label = tr_args("history.preview_version", &[("name", &title)]);
            let current_label = tr("history.preview_current");
            match state.mode {
                CompareMode::SideBySide => {
                    ui.columns(2, |columns| {
                        preview_pane(
                            &mut columns[0],
                            &title,
                            &version_label,
                            old,
                            bounds,
                            palette,
                            1.0,
                        );
                        preview_pane(
                            &mut columns[1],
                            current_label,
                            current_label,
                            current,
                            bounds,
                            palette,
                            1.0,
                        );
                    });
                }
                CompareMode::Overlay => {
                    let full = ui.available_size();
                    let slider_height = 46.0;
                    let size = Vec2::new(full.x, (full.y - slider_height).max(60.0));
                    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
                    let overlay_label = tr("history.overlay_label");
                    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, overlay_label));
                    let _ = response.accessible_name(overlay_label);
                    let painter = ui.painter_at(rect);
                    let mix = state.mix.clamp(0.0, 100.0) / 100.0;
                    paint_preview(&painter, rect, old, bounds, palette, 1.0 - mix);
                    paint_preview(&painter, rect, current, bounds, palette, mix);
                    paint_badge(&painter, rect, &title, palette);
                    ui.add_space(8.0);
                    let width = ui.available_width();
                    ui.horizontal(|ui| {
                        ui.add_space(((width - 460.0) * 0.5).max(0.0));
                        ui.label(
                            RichText::new(title.clone())
                                .font(FontId::new(11.5, FontFamily::Monospace))
                                .color(palette.ink2),
                        );
                        let slider_label = tr("history.slider_label");
                        let slider = ui
                            .add(egui::Slider::new(&mut state.mix, 0.0..=100.0).show_value(false));
                        let _ = slider.accessible_name(slider_label);
                        ui.label(
                            RichText::new(current_label)
                                .font(FontId::new(11.5, FontFamily::Monospace))
                                .color(palette.ink2),
                        );
                    });
                }
            }
        });

    // Actions asked by the widgets of this frame.
    match action {
        Some(Action::Select(seq)) => {
            state.selected = Some(seq);
            state.rename_for = Some(seq);
            state.rename_draft.clear();
            state.confirm = None;
            state.reported_error = None;
        }
        Some(Action::SaveNow) => {
            if let Err(error) = app.record_version(None, false) {
                app.show_notice(error_text(&error), true);
            }
        }
        Some(Action::SaveNamed) => {
            let name = state.name_draft.trim().to_owned();
            if name.is_empty() {
                app.show_notice(tr("history.error_name").to_owned(), true);
            } else {
                match app.record_version(Some(&name), false) {
                    Ok(_) => state.name_draft.clear(),
                    Err(error) => app.show_notice(error_text(&error), true),
                }
            }
        }
        Some(Action::Rename) => {
            let name = state.rename_draft.trim().to_owned();
            if let (Some(id), Some(seq)) = (doc_id.as_deref(), state.selected) {
                let result = if name.is_empty() {
                    // An empty field takes the name away, freeing a cap.
                    app.versions.rename(id, seq, None)
                } else {
                    app.versions.rename(id, seq, Some(&name))
                };
                match result {
                    Ok(()) => state.rename_draft.clear(),
                    Err(error) => app.show_notice(error_text(&error), true),
                }
            }
        }
        Some(Action::Restore) => {
            if let Some(seq) = state.selected {
                state.confirm = Some(seq);
            }
        }
        Some(Action::Copy) => {
            if let Some(seq) = state.selected {
                match prepare_copy(app, seq) {
                    Err(error) => app.show_notice(error_text(&error), true),
                    Ok((file_name, bytes)) => {
                        #[cfg(not(target_arch = "wasm32"))]
                        if state.copy_job.is_none() {
                            let slot: Arc<std::sync::Mutex<Option<CopyDone>>> =
                                Arc::new(std::sync::Mutex::new(None));
                            let thread_slot = Arc::clone(&slot);
                            let dialog_name = file_name.clone();
                            std::thread::spawn(move || {
                                let dialog = rfd::FileDialog::new()
                                    .add_filter(tr("file.filter_native"), &["ric"])
                                    .set_file_name(&dialog_name);
                                let done = match dialog.save_file() {
                                    None => CopyDone {
                                        path: None,
                                        ok: false,
                                    },
                                    Some(path) => {
                                        let ok = files::write_atomic(&path, &bytes).is_ok();
                                        CopyDone {
                                            path: Some(path),
                                            ok,
                                        }
                                    }
                                };
                                *thread_slot
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                    Some(done);
                            });
                            state.copy_job = Some(slot);
                        }
                        #[cfg(target_arch = "wasm32")]
                        {
                            match files::download(&file_name, &bytes) {
                                Ok(_) => {
                                    let text =
                                        tr_args("history.copy_saved", &[("name", &file_name)]);
                                    app.show_notice(text, false);
                                }
                                Err(()) => {
                                    app.show_notice(tr("history.copy_failed").to_owned(), true);
                                }
                            }
                        }
                    }
                }
            }
        }
        None => {}
    }

    // Confirmation of the restore.
    if let Some(seq) = state.confirm {
        let title = state
            .versions
            .iter()
            .find(|v| v.meta.seq == seq)
            .map(|v| version_title(&v.meta));
        if let Some(title) = title {
            let mut confirm = false;
            let mut cancel = false;
            egui::Modal::new(egui::Id::unique("history_restore_modal"))
                .backdrop_color(Color32::from_black_alpha(70))
                .frame(
                    Frame::NONE
                        .fill(palette.panel_solid)
                        .stroke(Stroke::new(1.0, palette.line2))
                        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                        .inner_margin(Margin::same(20)),
                )
                .show(&ctx, |ui| {
                    ui.set_width(380.0);
                    let heading = tr_args("history.confirm_title", &[("name", &title)]);
                    ui.add(
                        egui::Label::new(
                            RichText::new(heading)
                                .font(fonts::sans_medium(16.0))
                                .color(palette.ink),
                        )
                        .selectable(false),
                    );
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr("history.confirm_body"))
                                .font(FontId::new(12.5, FontFamily::Proportional))
                                .color(palette.ink2),
                        )
                        .wrap(),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let cancel_label = tr("history.cancel");
                        if ui
                            .add(theme::button(cancel_label))
                            .accessible_name(cancel_label)
                            .clicked()
                        {
                            cancel = true;
                        }
                        let yes_label = tr("history.confirm_yes");
                        if ui
                            .add(primary_button(palette, yes_label))
                            .accessible_name(yes_label)
                            .clicked()
                        {
                            confirm = true;
                        }
                    });
                });
            if confirm {
                match app.restore_version(seq) {
                    Ok(()) => {
                        ctx.data_mut(|data| data.remove::<State>(id));
                        app.page = Page::Editor;
                        return;
                    }
                    Err(error) => {
                        state.confirm = None;
                        app.show_notice(error_text(&error), true);
                    }
                }
            } else if cancel {
                state.confirm = None;
            }
        } else {
            state.confirm = None;
        }
    }

    ctx.data_mut(|data| data.insert_temp(id, state));
}

/// Primary action button of the header.
fn primary_button(palette: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text.to_owned())
            .font(fonts::sans_medium(13.0))
            .color(palette.panel),
    )
    .fill(palette.ink)
    .min_size(Vec2::new(0.0, theme::SMALL_BUTTON_HEIGHT))
    .corner_radius(CornerRadius::same(theme::FIELD_RADIUS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_captions_and_months() {
        let today = LocalTime {
            year: 2026,
            month: 12,
            day: 23,
            hour: 12,
            minute: 0,
        };
        let yesterday = LocalTime {
            year: 2026,
            month: 12,
            day: 22,
            hour: 12,
            minute: 0,
        };
        let same = LocalTime {
            year: 2026,
            month: 12,
            day: 23,
            hour: 0,
            minute: 5,
        };
        assert_eq!(day_caption(same, today, yesterday), tr("history.today"));
        let prev = LocalTime {
            year: 2026,
            month: 12,
            day: 22,
            hour: 23,
            minute: 59,
        };
        assert_eq!(day_caption(prev, today, yesterday), tr("history.yesterday"));
        let old = LocalTime {
            year: 2025,
            month: 12,
            day: 10,
            hour: 9,
            minute: 15,
        };
        assert_eq!(day_caption(old, today, yesterday), "10 dicembre 2025");
    }

    #[test]
    fn copy_file_names_are_safe_and_end_in_ric() {
        assert_eq!(
            copy_file_name("Rosa canina", "Prima bozza"),
            "Rosa canina - Prima bozza.ric"
        );
        let nasty = copy_file_name("../x:y", "a/b\nc");
        assert!(nasty.ends_with(".ric"), "{nasty}");
        assert!(!nasty.contains('/') && !nasty.contains(':') && !nasty.contains('\n'));
        assert!(copy_file_name("", "").ends_with(".ric"));
    }

    #[test]
    fn preview_lines_are_thinned_but_keep_the_bounds() {
        let mut mesh = StitchMesh {
            bounds_mm: Some([0.0, 0.0, 10.0, 10.0]),
            ..StitchMesh::default()
        };
        for i in 0..10_000 {
            let x = i as f32 * 0.001;
            mesh.instances.push(mesh::SegmentInstance {
                a: [x, 0.0],
                b: [x + 0.001, 0.0],
                rgba: [255, 0, 0, 255],
                kind: mesh::SegmentKind::Stitch,
                vector: false,
            });
        }
        let preview = Preview::from_mesh(&mesh, [100.0, 100.0]);
        assert!(preview.lines.len() <= MAX_PREVIEW_LINES);
        assert!(preview.lines.len() > 1_000);
        assert_eq!(preview.bounds, Some([0.0, 0.0, 10.0, 10.0]));
        assert_eq!(preview.hoop, [100.0, 100.0]);
    }

    #[test]
    fn comparison_of_2000_objects_is_cached_and_fast() {
        if cfg!(debug_assertions) {
            // The timing objective of the plan is measured in release only.
            return;
        }
        let ctx = egui::Context::default();
        let mut app = RicuciApp::new(&ctx, crate::app::StartOptions::default(), None);
        app.versions = crate::versions::VersionStore::session();
        let ids = app.editor().document().new_ids(2_000);
        let objects: Vec<ricuci_doc::Object> = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let x = (i % 50) as f64 * 3.0 - 75.0;
                let y = (i / 50) as f64 * 3.0 - 60.0;
                ricuci_doc::Object {
                    id,
                    name: format!("Oggetto {i}"),
                    thread: Some(ricuci_doc::Thread::rgb(if i % 2 == 0 {
                        0x00D8_738D
                    } else {
                        0x002F_55D4
                    })),
                    body: ricuci_doc::ObjectBody::Shape {
                        shape: ricuci_doc::Shape::rect(
                            ricuci_doc::Vec2::new(x, y),
                            ricuci_doc::Vec2::new(x + 2.0, y + 2.0),
                        ),
                        stitch: ricuci_doc::StitchSpec::Running(
                            ricuci_doc::RunningParams::default(),
                        ),
                        contours: Vec::new(),
                        knockouts: Vec::new(),
                    },
                }
            })
            .collect();
        app.editor_mut()
            .execute(ricuci_doc::Command::AddObjects { index: 0, objects })
            .unwrap();
        app.editor_mut().refresh();
        let seq = app.record_version(Some("Grande"), false).unwrap();
        app.editor_mut()
            .execute(ricuci_doc::Command::Rename {
                id: ids[0],
                name: "Oggetto cambiato".into(),
            })
            .unwrap();
        app.editor_mut().refresh();
        let doc_id = app.document_id().unwrap().to_owned();
        let mut state = State::default();
        let started = std::time::Instant::now();
        let first = compare(&app, &mut state, &doc_id, seq).unwrap();
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(50),
            "the first comparison of 2000 objects took {elapsed:?}"
        );
        let second = compare(&app, &mut state, &doc_id, seq).unwrap();
        assert!(Arc::ptr_eq(&first.0, &second.0), "preview cached");
        assert!(Arc::ptr_eq(&first.2, &second.2), "diff cached");
        assert!(!first.2.is_empty());
    }

    #[test]
    fn every_change_kind_has_a_text() {
        use ricuci_doc::ObjectId;
        let id = ObjectId(1);
        let changes = [
            Change::Added {
                id,
                name: "Uno".into(),
            },
            Change::Removed {
                id,
                name: "Due".into(),
            },
            Change::Geometry {
                id,
                name: "Tre".into(),
            },
            Change::Stitch {
                id,
                name: "Quattro".into(),
            },
            Change::Color {
                id,
                name: "Cinque".into(),
                from: Some(0x00D8_738D),
                to: None,
            },
            Change::Renamed {
                id,
                from: "Prima".into(),
                to: "Dopo".into(),
            },
            Change::Order,
            Change::Hoop {
                from: (100.0, 100.0),
                to: (120.0, 120.0),
            },
            Change::Stitches { from: 10, to: 20 },
            Change::ColorChanges { from: 1, to: 2 },
            Change::Trims { from: 0, to: 1 },
        ];
        for change in &changes {
            let row = change_row(change);
            assert!(!row.text.is_empty(), "{change:?}");
            assert!(!row.text.contains('{'), "{}", row.text);
        }
        let color = change_row(&changes[4]);
        assert_eq!(color.swatches, Some((Some(0x00D8_738D), None)));
        assert!(color.text.contains("#D8738D"));
        assert!(color.text.contains(tr("history.no_thread")));
    }
}
