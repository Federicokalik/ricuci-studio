// SPDX-License-Identifier: AGPL-3.0-or-later

//! Icons (ADR 0015, point 3): the paths of the mockup, drawn with `epaint`.
//!
//! [`data`] holds the paths as the mockup has them; [`extra`] the icons the
//! mockup lacks, in the same style. [`path`] reads the paths and paints them.
//! [`paint`] draws an [`Icon`] into a rectangle, [`icon_button`] a button with
//! an icon, an accessible name and a tooltip.

pub mod data;
pub mod extra;
pub mod path;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Rect, Response, Role, Sense,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

use crate::theme::{self, Palette};

/// Stroke width of the icons on the 24 grid, in viewBox units.
pub const STROKE: f32 = 1.6;

/// Paints `icon` inside `rect` in `color`.
pub fn paint(painter: &Painter, rect: Rect, icon: &data::Icon, color: Color32) {
    for part in icon.parts {
        match part {
            data::IconPart::Path(d) => match path::parse(d) {
                Ok(subpaths) => path::paint(
                    painter, rect, icon.view, &subpaths, color, STROKE, icon.dash, icon.fill,
                ),
                Err(_) => {
                    log::warn!("icon `{}` has an invalid path", icon.name);
                }
            },
            data::IconPart::Rect { x, y, w, h, rx } => path::paint_rect(
                painter, rect, icon.view, *x, *y, *w, *h, *rx, color, STROKE, icon.fill,
            ),
            data::IconPart::Circle { cx, cy, r } => path::paint_circle(
                painter, rect, icon.view, *cx, *cy, *r, color, STROKE, icon.fill,
            ),
        }
    }
}

/// Draws a button with an icon, `label` as accessible name and tooltip.
///
/// The button is selected when `selected`; `caption`, when given, is drawn
/// under the icon (the tools of the Simple mode). The caller enables or
/// disables the UI around it.
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    ui: &mut Ui,
    palette: &Palette,
    icon: &data::Icon,
    label: &str,
    tooltip: &str,
    size: Vec2,
    selected: bool,
    caption: Option<&str>,
) -> Response {
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let color = if !enabled {
        palette.ink3
    } else if selected {
        palette.acc
    } else {
        palette.ink
    };
    let radius = CornerRadius::same(theme::BUTTON_RADIUS);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, radius, palette.sel);
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, palette.acc),
            StrokeKind::Inside,
        );
    } else if enabled && response.hovered() {
        painter.rect_filled(rect, radius, palette.bg2);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(1.0),
            radius,
            Stroke::new(theme::FOCUS_WIDTH, palette.acc),
            StrokeKind::Outside,
        );
    }

    match caption {
        Some(text) => {
            let icon_size = (size.y * 0.38).clamp(12.0, 19.0);
            let icon_rect = Rect::from_center_size(
                egui::pos2(rect.center().x, rect.top() + 6.0 + icon_size * 0.5),
                Vec2::splat(icon_size),
            );
            paint(painter, icon_rect, icon, color);
            painter.text(
                egui::pos2(rect.center().x, rect.bottom() - 9.0),
                Align2::CENTER_CENTER,
                text,
                FontId::new(9.5, FontFamily::Proportional),
                color,
            );
        }
        None => {
            let side = (size.x.min(size.y) * 0.56).clamp(14.0, 19.0);
            let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(side));
            paint(painter, icon_rect, icon, color);
        }
    }

    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, selected, label));
    response.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part_bounds(part: data::IconPart) -> Option<(f32, f32, f32, f32)> {
        match part {
            data::IconPart::Path(d) => {
                let subpaths = path::parse(d).expect("every shipped path parses");
                let mut bounds: Option<(f32, f32, f32, f32)> = None;
                for point in subpaths.iter().flat_map(|s| s.points.iter()) {
                    bounds = Some(match bounds {
                        Some((min_x, min_y, max_x, max_y)) => (
                            min_x.min(point.x),
                            min_y.min(point.y),
                            max_x.max(point.x),
                            max_y.max(point.y),
                        ),
                        None => (point.x, point.y, point.x, point.y),
                    });
                }
                bounds
            }
            data::IconPart::Rect { x, y, w, h, .. } => Some((x, y, x + w, y + h)),
            data::IconPart::Circle { cx, cy, r } => Some((cx - r, cy - r, cx + r, cy + r)),
        }
    }

    #[test]
    fn every_icon_parses_and_stays_in_its_view_box() {
        for icon in data::ALL.iter().chain(extra::ALL.iter()) {
            let mut bounds: Option<(f32, f32, f32, f32)> = None;
            for part in icon.parts {
                let Some((min_x, min_y, max_x, max_y)) = part_bounds(*part) else {
                    continue;
                };
                bounds = Some(match bounds {
                    Some((a, b, c, d)) => (a.min(min_x), b.min(min_y), c.max(max_x), d.max(max_y)),
                    None => (min_x, min_y, max_x, max_y),
                });
            }
            let (min_x, min_y, max_x, max_y) = bounds.unwrap_or((0.0, 0.0, 0.0, 0.0));
            assert!(
                min_x >= -1.0 && min_y >= -1.0,
                "`{}` goes outside its viewBox: {bounds:?}",
                icon.name
            );
            assert!(
                max_x <= icon.view[0] + 1.0 && max_y <= icon.view[1] + 1.0,
                "`{}` goes outside its viewBox: {bounds:?}",
                icon.name
            );
        }
    }

    #[test]
    fn extra_icons_cover_the_shell_actions() {
        let names: Vec<&str> = extra::ALL.iter().map(|icon| icon.name).collect();
        for name in [
            "undo",
            "redo",
            "open",
            "save",
            "export",
            "delete",
            "duplicate",
            "mirror_horizontal",
            "mirror_vertical",
            "rotate",
            "fit",
            "zoom_in",
            "zoom_out",
            "close",
        ] {
            assert!(names.contains(&name), "missing extra icon `{name}`");
        }
    }
}
