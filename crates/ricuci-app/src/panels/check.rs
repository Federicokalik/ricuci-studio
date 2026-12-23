// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sewing check in the interface (ADR 0017, points 7 and 8): the Controllo
//! tab of the Expert mode, the «Prima di ricamare» card of Simple, the texts
//! of the seven rules, the numbered markers on the hoop and the semaphore of
//! the status bar.
//!
//! - [`show`] draws the Expert tab; [`simple_card`] the Simple card.
//! - [`paint_issues`] draws the numbered markers on the canvas; [`click_pin`]
//!   selects the first object of the marker under the pointer.
//! - Every text comes from the `[check]` table of the catalogue.

use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Label, Layout, Margin,
    Painter, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2 as ScreenVec2,
};
use ricuci_doc::DocSettings;
use ricuci_doc::check::{Detail, Issue, NoFix, Rule, Severity};

use crate::camera::Camera;
use crate::editor::Editor;
use crate::fonts;
use crate::format;
use crate::i18n::{tr, tr_args};
use crate::jobs::SHOW_AFTER_S;
use crate::panels::widgets;
use crate::theme::{self, Palette};

/// Radius of a numbered marker on the hoop, in screen points.
pub const PIN_RADIUS_PT: f32 = 10.0;
/// Extra points around a marker that still catch a click.
const PIN_HIT_MARGIN_PT: f32 = 3.0;

/// Visible title of `rule`.
#[must_use]
pub fn rule_title(rule: Rule) -> &'static str {
    match rule {
        Rule::Layers => tr("check.title_layers"),
        Rule::WideSatin => tr("check.title_wide_satin"),
        Rule::JumpWithoutTrim => tr("check.title_jump"),
        Rule::ColorChanges => tr("check.title_color_changes"),
        Rule::OutsideHoop => tr("check.title_outside_hoop"),
        Rule::SeparateTwins => tr("check.title_separate_twins"),
        Rule::NotStitched => tr("check.title_not_stitched"),
        Rule::SmallText => tr("check.title_small_text"),
        Rule::MissingFont => tr("check.title_missing_font"),
        Rule::MissingGlyphs => tr("check.title_missing_glyphs"),
        Rule::Unfinished => tr("check.title_unfinished"),
    }
}

/// Label of the correction button of `rule`.
#[must_use]
pub fn rule_fix_label(rule: Rule) -> &'static str {
    match rule {
        Rule::Layers => tr("check.fix_layers"),
        Rule::WideSatin => tr("check.fix_wide_satin"),
        Rule::JumpWithoutTrim => tr("check.fix_jump"),
        Rule::ColorChanges => tr("check.fix_color_changes"),
        Rule::OutsideHoop => tr("check.fix_outside_hoop"),
        Rule::SeparateTwins => tr("check.fix_separate_twins"),
        Rule::SmallText => tr("check.fix_small_text"),
        // No correction in the core (ADR 0017, point 7; ADR 0021).
        Rule::NotStitched | Rule::MissingFont | Rule::MissingGlyphs | Rule::Unfinished => "",
    }
}

/// Visible name of `severity`.
#[must_use]
pub fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => tr("check.severity_error"),
        Severity::Warning => tr("check.severity_warning"),
        Severity::Info => tr("check.severity_info"),
    }
}

/// Colour of a marker and a badge for `severity`.
#[must_use]
pub fn severity_color(severity: Severity, p: &Palette) -> Color32 {
    match severity {
        Severity::Error => p.err,
        Severity::Warning => p.warn,
        Severity::Info => p.ink2,
    }
}

/// Highest severity of `issues`, or `None` when there are none.
#[must_use]
pub fn highest_severity(issues: &[Issue]) -> Option<Severity> {
    issues.iter().map(|i| i.severity).max()
}

/// Colour of the status bar semaphore: green when ready, amber for warnings
/// and information, red for errors.
#[must_use]
pub fn semaphore_color(highest: Option<Severity>, p: &Palette) -> Color32 {
    match highest {
        None => p.ok,
        Some(Severity::Error) => p.err,
        Some(Severity::Warning | Severity::Info) => p.warn,
    }
}

/// Text of the badge and the semaphore: ready or «N cose da sistemare».
#[must_use]
pub fn count_text(count: usize) -> String {
    let n = format::count(count);
    if count == 1 {
        tr_args("check.count_one", &[("n", &n)])
    } else {
        tr_args("check.count_many", &[("n", &n)])
    }
}

/// Detail of `issue` with its numbers in Italian format.
#[must_use]
pub fn detail_text(issue: &Issue) -> String {
    match &issue.detail {
        Detail::Layers { layers, area_mm2 } => tr_args(
            "check.detail_layers",
            &[
                ("layers", &layers.to_string()),
                ("area", &format::number(*area_mm2, 1)),
            ],
        ),
        Detail::WideSatin { width_mm } => tr_args(
            "check.detail_wide_satin",
            &[("width", &format::number(*width_mm, 1))],
        ),
        Detail::JumpWithoutTrim {
            length_mm,
            count: 0 | 1,
        } => tr_args(
            "check.detail_jump",
            &[("length", &format::number(*length_mm, 1))],
        ),
        Detail::JumpWithoutTrim { length_mm, count } => tr_args(
            "check.detail_jumps",
            &[
                ("count", &format::count(*count)),
                ("length", &format::number(*length_mm, 1)),
            ],
        ),
        Detail::ColorChanges { now, best } => tr_args(
            "check.detail_color_changes",
            &[("now", &now.to_string()), ("best", &best.to_string())],
        ),
        Detail::OutsideHoop { by_mm } => tr_args(
            "check.detail_outside_hoop",
            &[("by", &format::number(*by_mm, 1))],
        ),
        Detail::SeparateTwins { objects } => tr_args(
            "check.detail_separate_twins",
            &[("objects", &format::count(*objects))],
        ),
        Detail::NotStitched { error } => format::stitch_error_text(error),
        Detail::SmallText { height_mm, min_mm } => tr_args(
            "check.detail_small_text",
            &[
                ("height", &format::number(*height_mm, 1)),
                ("min", &format::number(*min_mm, 0)),
            ],
        ),
        Detail::MissingFont { family } => {
            tr_args("check.detail_missing_font", &[("family", family)])
        }
        Detail::MissingGlyphs { chars } => {
            let list = chars
                .iter()
                .map(|c| format!("«{c}»"))
                .collect::<Vec<_>>()
                .join(" ");
            tr_args("check.detail_missing_glyphs", &[("chars", &list)])
        }
        Detail::Unfinished { rules } => {
            let titles: Vec<&str> = rules.iter().map(|rule| rule_title(*rule)).collect();
            tr_args("check.detail_unfinished", &[("rules", &titles.join(", "))])
        }
    }
}

/// Why `no_fix` cannot be corrected automatically.
#[must_use]
pub fn no_fix_text(no_fix: NoFix) -> &'static str {
    match no_fix {
        NoFix::DesignTooLarge => tr("check.no_fix_design_too_large"),
        NoFix::EngineRefused => tr("check.no_fix_engine_refused"),
        NoFix::TooMuchWork => tr("check.no_fix_too_much_work"),
        NoFix::TooManyPoints => tr("check.no_fix_too_many_points"),
        NoFix::FontMissing => tr("check.no_fix_font_missing"),
        NoFix::GlyphsMissing => tr("check.no_fix_glyphs_missing"),
    }
}

/// Name of the first object of `issue`, or «Disegno» when it involves no
/// single object.
#[must_use]
pub fn object_name(editor: &Editor, issue: &Issue) -> String {
    issue
        .objects
        .first()
        .and_then(|id| editor.document().object(*id))
        .map_or_else(
            || tr("check.whole_design").to_owned(),
            |object| object.name.clone(),
        )
}

fn select_first(editor: &mut Editor, issue: &Issue) {
    if let Some(&id) = issue.objects.first() {
        editor.set_selection(vec![id]);
    }
}

fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// A pill badge with `text` in `color`.
pub fn badge_widget(ui: &mut Ui, text: &str, color: Color32) -> Response {
    Frame::NONE
        .fill(tint(color, 30))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.add(
                Label::new(
                    RichText::new(text)
                        .font(fonts::sans_medium(11.5))
                        .color(color),
                )
                .selectable(false),
            )
        })
        .inner
}

/// Whether to say that the check is running: only after [`SHOW_AFTER_S`], so
/// that a quick one does not flicker.
fn shows_checking(ui: &Ui, editor: &Editor) -> bool {
    let id = egui::Id::unique("ricuci_check_running_since");
    if !editor.is_checking() {
        ui.data_mut(|data| data.remove::<f64>(id));
        return false;
    }
    let now = ui.input(|input| input.time);
    let since = ui.data_mut(|data| *data.get_temp_mut_or(id, now));
    let left = since + SHOW_AFTER_S - now;
    if left > 0.0 {
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(left));
    }
    left <= 0.0
}

/// Header of the check: badge on the left, density map switch on the right.
fn header(ui: &mut Ui, p: &Palette, editor: &mut Editor, density_map: &mut bool, checking: bool) {
    let issues = editor.issues();
    let (text, color) = match highest_severity(issues) {
        _ if checking => (tr("jobs.checking").to_owned(), p.ink2),
        None => (tr("check.ready").to_owned(), p.ok),
        Some(severity) => (count_text(issues.len()), severity_color(severity, p)),
    };
    ui.horizontal(|ui| {
        let _ = badge_widget(ui, &text, color);
        let label = tr("check.density_map");
        if widgets::switch_row(ui, p, label, *density_map, true).clicked() {
            *density_map = !*density_map;
        }
    });
    if checking && !editor.issues().is_empty() {
        ui.add_space(4.0);
        widgets::muted_text(ui, p, tr("jobs.checking_hint"));
    }
}

/// The two automatic switches with their hints.
fn auto_switches(ui: &mut Ui, p: &Palette, editor: &mut Editor) {
    let label = tr("check.auto_holes");
    let checked = editor.document().settings.auto_holes;
    if widgets::switch_row(ui, p, label, checked, true).clicked() {
        let settings = DocSettings {
            auto_holes: !checked,
            ..editor.document().settings
        };
        let _ = editor.set_settings(settings);
        let _ = editor.refresh();
    }
    let overlap = format::number(editor.document().settings.overlap_mm, 1);
    let hint = tr_args("check.auto_holes_hint", &[("overlap", &overlap)]);
    widgets::muted_text(ui, p, &hint);
    ui.add_space(6.0);

    let label = tr("check.auto_merge");
    let checked = editor.document().settings.auto_merge;
    if widgets::switch_row(ui, p, label, checked, true).clicked() {
        let settings = DocSettings {
            auto_merge: !checked,
            ..editor.document().settings
        };
        let _ = editor.set_settings(settings);
        let _ = editor.refresh();
    }
    widgets::muted_text(ui, p, tr("check.auto_merge_hint"));
}

fn number_circle(ui: &mut Ui, number: usize, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(ScreenVec2::splat(20.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 10.0, color);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        number.to_string(),
        fonts::mono_medium(10.5),
        Color32::WHITE,
    );
}

/// The correction button of `issue`, or the reason it has none.
fn fix_control(ui: &mut Ui, p: &Palette, editor: &mut Editor, issue: &Issue) {
    if issue.fix.is_some() {
        let label = rule_fix_label(issue.rule());
        let enabled = !shows_checking(ui, editor);
        let response = ui
            .add_enabled(enabled, theme::small_button(label))
            .accessible_name(label);
        if response.clicked() {
            let _ = editor.fix(issue);
            let _ = editor.refresh();
        }
    } else if let Some(reason) = issue.no_fix {
        widgets::muted_text(ui, p, no_fix_text(reason));
    }
    divide_control(ui, editor, issue);
}

/// For a design outside the hoop, «Dividi su più telai» (P8): it can go on
/// more hoops, also when it is too large to centre.
fn divide_control(ui: &mut Ui, editor: &mut Editor, issue: &Issue) {
    if issue.rule() != Rule::OutsideHoop {
        return;
    }
    let label = tr("check.divide_outside_hoop");
    if ui
        .add(theme::small_button(label))
        .accessible_name(label)
        .clicked()
    {
        editor.request_page(crate::pages::Page::MultiHoop);
    }
}

/// «Scheda di lavoro»: the Simulate and work sheet page (P8, mockup
/// `Main.dc.html`, beside «Correggi tutto»).
fn work_sheet_button(ui: &mut Ui, editor: &mut Editor, width: f32) {
    let label = tr("check.work_sheet");
    let enabled = !editor.document().objects.is_empty();
    let response = ui
        .add_enabled(
            enabled,
            theme::small_button(label).min_size(ScreenVec2::new(width, theme::SMALL_BUTTON_HEIGHT)),
        )
        .accessible_name(label);
    let response = if enabled {
        response
    } else {
        response.on_disabled_hover_text(tr("command.reason_empty_design"))
    };
    if response.clicked() {
        editor.request_page(crate::pages::Page::Production);
    }
}

/// «Correggi tutto», on only when a correction applies, with the reason when
/// it is off.
fn fix_all_button(ui: &mut Ui, editor: &mut Editor, width: f32) -> bool {
    let label = tr("check.fix_all");
    let fixable = editor.issues().iter().any(|issue| issue.fix.is_some());
    let checking = shows_checking(ui, editor);
    let enabled = fixable && !checking;
    let response = ui.add_enabled(
        enabled,
        theme::small_button(label).min_size(ScreenVec2::new(width, theme::SMALL_BUTTON_HEIGHT)),
    );
    let response = response.accessible_name(label);
    let response = if enabled {
        response
    } else if checking {
        response.on_disabled_hover_text(tr("jobs.checking"))
    } else {
        response.on_disabled_hover_text(tr("check.fix_all_disabled"))
    };
    if response.clicked() && enabled {
        let _ = editor.fix_all();
        let _ = editor.refresh();
    }
    fixable || checking
}

/// «Correggi tutto» and «Scheda di lavoro» side by side (mockup
/// `Main.dc.html`), with the reason under them when the first is off.
fn footer_buttons(ui: &mut Ui, p: &Palette, editor: &mut Editor) {
    let gap = 6.0;
    let width = ((ui.available_width() - gap) / 2.0).max(0.0);
    let fixable = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let fixable = fix_all_button(ui, editor, width);
            work_sheet_button(ui, editor, width);
            fixable
        })
        .inner;
    if !fixable {
        widgets::muted_text(ui, p, tr("check.fix_all_disabled"));
    }
}

/// One issue as a full card of the Controllo tab. A click on the title
/// selects the first object of the issue.
fn issue_card(ui: &mut Ui, p: &Palette, editor: &mut Editor, issue: &Issue, number: usize) {
    let color = severity_color(issue.severity, p);
    let title = rule_title(issue.rule());
    let name = object_name(editor, issue);
    let detail = detail_text(issue);
    Frame::NONE
        .fill(p.panel_solid)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                number_circle(ui, number, color);
                let _ = badge_widget(ui, severity_label(issue.severity), color);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let response = ui
                        .add(egui::Button::new(RichText::new(&name).color(p.ink2)).frame(false))
                        .accessible_name(&name);
                    if response.clicked() {
                        select_first(editor, issue);
                    }
                });
            });
            ui.add_space(4.0);
            let width = ui.available_width();
            let title_response = ui
                .add(
                    egui::Button::new(
                        RichText::new(title)
                            .font(fonts::sans_medium(13.5))
                            .color(p.ink),
                    )
                    .frame(false)
                    .min_size(ScreenVec2::new(width, 0.0)),
                )
                .accessible_name(title);
            if title_response.clicked() {
                select_first(editor, issue);
            }
            ui.add(
                Label::new(
                    RichText::new(detail)
                        .font(FontId::new(12.5, FontFamily::Proportional))
                        .color(p.ink2),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            fix_control(ui, p, editor, issue);
        });
}

/// Draws the Controllo tab (Expert): header, automatic switches, the issue
/// cards (or the empty state) and «Correggi tutto».
pub fn show(ui: &mut Ui, editor: &mut Editor, density_map: &mut bool) {
    let p = theme::palette_of(ui);
    crate::panels::properties::commit_pending(ui, editor);
    let _ = editor.refresh();
    let checking = shows_checking(ui, editor);

    ui.add_space(4.0);
    header(ui, &p, editor, density_map, checking);
    ui.add_space(6.0);
    auto_switches(ui, &p, editor);
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);

    let issues = editor.issues().to_vec();
    if issues.is_empty() && checking {
        // Nothing to say yet: the header says why.
        ui.add_space(24.0);
    } else if issues.is_empty() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            let _ = badge_widget(ui, tr("check.ready"), p.ok);
            ui.add_space(4.0);
            widgets::muted_text(ui, &p, tr("check.no_issues"));
        });
        ui.add_space(24.0);
    } else {
        for (index, issue) in issues.iter().enumerate() {
            issue_card(ui, &p, editor, issue, index + 1);
            ui.add_space(6.0);
        }
    }

    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);
    footer_buttons(ui, &p, editor);
    ui.add_space(8.0);
}

/// Draws the compact «Prima di ricamare» card of the Simple mode, under the
/// properties. Returns its rectangle, for scrolling it into view.
pub fn simple_card(ui: &mut Ui, editor: &mut Editor) -> Rect {
    let p = theme::palette_of(ui);
    let _ = editor.refresh();
    let top = ui.cursor().min;

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(10.0);

    let issues = editor.issues().to_vec();
    let checking = shows_checking(ui, editor);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("check.before"))
                .font(fonts::sans_medium(10.5))
                .color(p.ink2),
        );
        ui.with_layout(
            Layout::right_to_left(Align::Center),
            |ui| match highest_severity(&issues) {
                _ if checking => {
                    let _ = badge_widget(ui, tr("jobs.checking"), p.ink2);
                }
                None => {
                    let _ = badge_widget(ui, tr("check.ready"), p.ok);
                }
                Some(severity) => {
                    let text = count_text(issues.len());
                    let _ = badge_widget(ui, &text, severity_color(severity, &p));
                }
            },
        );
    });
    ui.add_space(8.0);

    if issues.is_empty() {
        if !checking {
            widgets::muted_text(ui, &p, tr("check.no_issues"));
        }
    } else {
        for (index, issue) in issues.iter().enumerate() {
            let color = severity_color(issue.severity, &p);
            let title = rule_title(issue.rule());
            Frame::NONE
                .fill(p.bg2)
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        number_circle(ui, index + 1, color);
                        let response = ui
                            .add(
                                egui::Button::new(
                                    RichText::new(title)
                                        .font(fonts::sans_medium(12.5))
                                        .color(p.ink),
                                )
                                .frame(false),
                            )
                            .accessible_name(title);
                        if response.clicked() {
                            select_first(editor, issue);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if issue.fix.is_some() {
                                fix_control(ui, &p, editor, issue);
                            }
                        });
                    });
                    if issue.fix.is_none()
                        && let Some(reason) = issue.no_fix
                    {
                        ui.add_space(4.0);
                        widgets::muted_text(ui, &p, no_fix_text(reason));
                    }
                    if issue.fix.is_none() && issue.rule() == Rule::OutsideHoop {
                        ui.add_space(4.0);
                        divide_control(ui, editor, issue);
                    }
                });
            ui.add_space(6.0);
        }
    }

    ui.add_space(4.0);
    footer_buttons(ui, &p, editor);
    ui.add_space(10.0);
    auto_switches(ui, &p, editor);

    let bottom = ui.cursor().min;
    Rect::from_min_max(top, Pos2::new(ui.max_rect().right(), bottom.y))
}

/// Draws the numbered markers of the issues above the hoop, below the tool
/// handles. `editor.issues()` is in reading order: marker `n` is issue `n`.
pub fn paint_issues(
    painter: &Painter,
    editor: &Editor,
    camera: &Camera,
    viewport: Rect,
    p: &Palette,
) {
    let visible = viewport.expand(PIN_RADIUS_PT);
    for (index, issue) in editor.issues().iter().enumerate() {
        let screen = camera.to_screen(egui::vec2(issue.at.x as f32, issue.at.y as f32), viewport);
        if !visible.contains(screen) {
            continue;
        }
        let color = severity_color(issue.severity, p);
        painter.circle(
            screen,
            PIN_RADIUS_PT,
            color,
            Stroke::new(2.0, Color32::WHITE),
        );
        painter.text(
            screen,
            Align2::CENTER_CENTER,
            (index + 1).to_string(),
            fonts::mono_medium(11.0),
            Color32::WHITE,
        );
    }
}

/// `pos` is within the reach of a selection handle (scale or rotation) of the
/// selected objects: the handles are drawn above the markers and catch the
/// click first.
#[must_use]
pub fn on_handle(editor: &Editor, camera: &Camera, viewport: Rect, pos: Pos2) -> bool {
    if editor.selection().is_empty() {
        return false;
    }
    let Some(bounds) = crate::editor::tools::selection_bounds(editor) else {
        return false;
    };
    crate::editor::tools::handle_positions(bounds, camera, viewport)
        .into_iter()
        .any(|(_, handle)| handle.distance(pos) <= 10.0)
}

/// Selects the first object of the marker under `pos`, if any.
pub fn click_pin(editor: &mut Editor, camera: &Camera, viewport: Rect, pos: Pos2) -> bool {
    let radius = PIN_RADIUS_PT + PIN_HIT_MARGIN_PT;
    let hit = editor.issues().iter().find(|issue| {
        let screen = camera.to_screen(egui::vec2(issue.at.x as f32, issue.at.y as f32), viewport);
        screen.distance(pos) <= radius
    });
    let Some(issue) = hit.cloned() else {
        return false;
    };
    select_first(editor, &issue);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::check::Detail;
    use ricuci_doc::{
        Node, NodeKind, Object, ObjectBody, ObjectId, SatinParams, Shape, StitchError, StitchSpec,
        Vec2,
    };

    fn issue(detail: Detail, severity: Severity, objects: Vec<ObjectId>) -> Issue {
        Issue {
            detail,
            severity,
            objects,
            at: Vec2::ZERO,
            fix: None,
            no_fix: None,
        }
    }

    #[test]
    fn details_write_the_numbers_with_the_italian_comma() {
        let wide = issue(
            Detail::WideSatin { width_mm: 8.0 },
            Severity::Warning,
            Vec::new(),
        );
        assert_eq!(
            detail_text(&wide),
            "Arriva a 8,0 mm: punti così lunghi si impigliano e si allentano."
        );
        let outside = issue(
            Detail::OutsideHoop { by_mm: 12.5 },
            Severity::Error,
            Vec::new(),
        );
        assert_eq!(detail_text(&outside), "Esce di 12,5 mm.");
        let colors = issue(
            Detail::ColorChanges { now: 4, best: 2 },
            Severity::Warning,
            Vec::new(),
        );
        assert_eq!(detail_text(&colors), "4 cambi di filo, ne bastano 2.");
        let not_stitched = issue(
            Detail::NotStitched {
                error: StitchError::EmptyGeometry,
            },
            Severity::Error,
            Vec::new(),
        );
        assert_eq!(
            detail_text(&not_stitched),
            format::stitch_error_text(&StitchError::EmptyGeometry)
        );
    }

    #[test]
    fn the_jump_detail_counts_the_jumps() {
        let jumps = |count| {
            issue(
                Detail::JumpWithoutTrim {
                    length_mm: 20.0,
                    count,
                },
                Severity::Warning,
                Vec::new(),
            )
        };
        assert_eq!(
            detail_text(&jumps(1)),
            "Salto di 20,0 mm senza taglio: resta filo libero sul davanti."
        );
        assert_eq!(
            detail_text(&jumps(20_000)),
            "20.000 salti senza taglio, il primo di 20,0 mm: resta filo libero sul davanti."
        );
    }

    #[test]
    fn every_rule_has_its_title_and_its_fix_label() {
        for rule in Rule::ALL {
            assert!(!rule_title(rule).is_empty(), "{rule:?}");
            if matches!(
                rule,
                Rule::NotStitched | Rule::MissingFont | Rule::MissingGlyphs | Rule::Unfinished
            ) {
                assert!(rule_fix_label(rule).is_empty());
            } else {
                assert!(!rule_fix_label(rule).is_empty(), "{rule:?}");
            }
        }
        for severity in [Severity::Error, Severity::Warning, Severity::Info] {
            assert!(!severity_label(severity).is_empty());
        }
        for reason in [
            NoFix::DesignTooLarge,
            NoFix::EngineRefused,
            NoFix::TooMuchWork,
            NoFix::TooManyPoints,
            NoFix::FontMissing,
            NoFix::GlyphsMissing,
        ] {
            assert!(!no_fix_text(reason).is_empty());
        }
    }

    #[test]
    fn the_unfinished_detail_names_the_rules() {
        let unfinished = issue(
            Detail::Unfinished {
                rules: vec![Rule::Layers, Rule::SeparateTwins],
            },
            Severity::Info,
            Vec::new(),
        );
        assert_eq!(
            detail_text(&unfinished),
            format!(
                "Disegno troppo complesso: si sono fermate le regole {}, {}.",
                rule_title(Rule::Layers),
                rule_title(Rule::SeparateTwins)
            )
        );
    }

    #[test]
    fn the_badge_counts_in_the_singular_and_the_plural() {
        assert_eq!(count_text(1), "1 cosa da sistemare");
        assert_eq!(count_text(3), "3 cose da sistemare");
        assert_eq!(highest_severity(&[]), None);
        let issues = [
            issue(
                Detail::SeparateTwins { objects: 2 },
                Severity::Info,
                Vec::new(),
            ),
            issue(
                Detail::OutsideHoop { by_mm: 1.0 },
                Severity::Error,
                Vec::new(),
            ),
        ];
        assert_eq!(highest_severity(&issues), Some(Severity::Error));
    }

    #[test]
    fn the_pin_hit_finds_the_issue_and_selects_its_first_object() {
        let mut editor = Editor::new();
        let id = editor.document().new_ids(1)[0];
        let line = Shape {
            nodes: vec![
                Node::new(Vec2::new(-20.0, 0.0), NodeKind::Corner),
                Node::new(Vec2::new(20.0, 0.0), NodeKind::Corner),
            ],
            closed: false,
        };
        let wide = StitchSpec::Satin(SatinParams {
            width: 8.0,
            ..SatinParams::default()
        });
        let object = Object {
            id,
            name: "colonna".into(),
            thread: None,
            body: ObjectBody::shape(line, wide),
        };
        let _ = editor.add_object(object);
        let _ = editor.refresh();
        assert_eq!(editor.issues().len(), 1);

        let viewport = Rect::from_min_size(Pos2::ZERO, ScreenVec2::new(800.0, 600.0));
        let camera = Camera::new();
        let at = camera.to_screen(ScreenVec2::ZERO, viewport);
        assert!(click_pin(&mut editor, &camera, viewport, at));
        assert_eq!(editor.selection(), &[id]);
        assert!(editor.issues()[0].at == Vec2::ZERO);
        assert!(!click_pin(
            &mut editor,
            &camera,
            viewport,
            Pos2::new(at.x + 100.0, at.y)
        ));
    }
}
