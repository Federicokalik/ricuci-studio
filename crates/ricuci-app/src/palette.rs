// SPDX-License-Identifier: AGPL-3.0-or-later

//! The command palette, Ctrl+K (ADR 0015, point 8): every command of the app
//! with its translated label, its shortcut and, when it is off, the reason.
//!
//! The list filters by lowercase text without accents. The arrow keys move
//! the choice over the enabled commands, Enter runs the selected one, Esc or
//! a click outside closes the palette.

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Key, Layout, Margin, Modifiers,
    RichText, ScrollArea, Shadow, Stroke, Vec2,
};

use crate::RicuciApp;
use crate::actions::Action;
use crate::i18n::tr;
use crate::icons::{self, data};
use crate::theme::{self, Palette};

/// State of the command palette across frames.
#[derive(Debug, Default)]
pub struct PaletteState {
    /// The palette is shown.
    pub open: bool,
    /// Search text.
    pub query: String,
    /// Selected row of the filtered list.
    selected: usize,
    /// The search field takes the focus at the next frame.
    request_focus: bool,
    /// The query of the previous frame, to reset the selection when it changes.
    last_query: String,
}

impl PaletteState {
    /// Opens the palette with an empty query.
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.last_query.clear();
        self.selected = 0;
        self.request_focus = true;
    }

    /// Closes the palette.
    pub fn close(&mut self) {
        self.open = false;
        self.request_focus = false;
    }
}

/// One row of the palette.
#[derive(Debug, Clone)]
pub struct Entry {
    /// The action run by this row.
    pub action: Action,
    /// Translated label.
    pub label: String,
    /// Shortcut text, if any.
    pub shortcut: Option<&'static str>,
    /// Translated reason, when the action is off.
    pub disabled: Option<&'static str>,
    /// Tooltip of the command, if any.
    pub hint: Option<&'static str>,
}

/// Builds the rows of the palette for `app`.
#[must_use]
pub fn entries(app: &RicuciApp) -> Vec<Entry> {
    Action::all()
        .into_iter()
        .map(|action| {
            let disabled = action.enabled(app).err().map(|reason| reason.text());
            Entry {
                action,
                label: action.label(app),
                shortcut: action.shortcut(),
                disabled,
                hint: action.hint(),
            }
        })
        .collect()
}

/// Lowercase text without accents, for the search.
#[must_use]
pub fn normalize(text: &str) -> String {
    text.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}

fn matches(label: &str, query: &str) -> bool {
    let trimmed = query.trim();
    trimmed.is_empty() || normalize(label).contains(&normalize(trimmed))
}

/// Moves the selection by `delta` skipping disabled rows. Returns the new
/// index.
fn step(visible: &[&Entry], current: usize, delta: isize) -> usize {
    let count = visible.len();
    if count == 0 {
        return 0;
    }
    let mut index = current.min(count - 1);
    for _ in 0..count {
        let next = if delta >= 0 {
            (index + 1) % count
        } else {
            (index + count - 1) % count
        };
        index = next;
        if visible[index].disabled.is_none() {
            break;
        }
    }
    index
}

/// Height of a row of the command list, in points (button and margins).
const PALETTE_ROW_PT: f32 = 40.0;
/// Largest height of the command list before it scrolls, in points.
const PALETTE_LIST_MAX_PT: f32 = 400.0;

/// Shows the palette when it is open and returns the chosen action.
pub fn show(ctx: &egui::Context, state: &mut PaletteState, entries: &[Entry]) -> Option<Action> {
    if !state.open {
        return None;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        state.close();
        return None;
    }

    let visible: Vec<&Entry> = entries
        .iter()
        .filter(|entry| matches(&entry.label, &state.query))
        .collect();
    if state.query != state.last_query {
        state.last_query.clone_from(&state.query);
        state.selected = 0;
    }
    if state.selected >= visible.len() {
        state.selected = 0;
    }
    let down = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
    let up = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
    if down {
        state.selected = step(&visible, state.selected, 1);
    }
    if up {
        state.selected = step(&visible, state.selected, -1);
    }
    let enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if enter {
        if let Some(entry) = visible.get(state.selected)
            && entry.disabled.is_none()
        {
            let action = entry.action;
            state.close();
            return Some(action);
        }
        return None;
    }

    let p = theme::palette(ctx.theme());
    let search_id = egui::Id::unique("command_palette_search");

    let mut chosen: Option<Action> = None;
    let modal = egui::Modal::new(egui::Id::unique("command_palette"))
        .backdrop_color(Color32::from_black_alpha(90))
        .frame(
            egui::Frame::NONE
                .fill(p.panel_solid)
                .stroke(Stroke::new(1.0, p.line2))
                .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                .shadow(Shadow {
                    offset: [0, 10],
                    blur: 30,
                    spread: 0,
                    color: Color32::from_black_alpha(50),
                })
                .inner_margin(Margin::same(0)),
        )
        .show(ctx, |ui| {
            let width = 600.0_f32.min(ui.available_width().max(320.0));
            ui.set_width(width);
            search_row(ui, &p, state, search_id, width);
            ui.separator();
            // The modal measures itself in a sizing pass, where a scroll area
            // falls back to its minimum height (64 points): without a minimum
            // of its own the list showed a single row.
            let rows_height = visible.len().max(1) as f32 * PALETTE_ROW_PT + 16.0;
            ScrollArea::vertical()
                .max_height(PALETTE_LIST_MAX_PT)
                .min_scrolled_height(rows_height.min(PALETTE_LIST_MAX_PT))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if visible.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            ui.label(RichText::new(tr("command.empty")).color(p.ink2));
                        });
                        ui.add_space(8.0);
                    }
                    let inner_width = width - 12.0;
                    for (index, entry) in visible.iter().enumerate() {
                        let selected = index == state.selected;
                        let mut clicked = false;
                        let frame = egui::Frame::NONE
                            .fill(if selected {
                                p.sel
                            } else {
                                Color32::TRANSPARENT
                            })
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 4));
                        frame.show(ui, |ui| {
                            ui.set_width(inner_width);
                            ui.horizontal(|ui| {
                                let enabled = entry.disabled.is_none();
                                let text_color = if enabled { p.ink } else { p.ink3 };
                                let button = egui::Button::new(
                                    RichText::new(&entry.label).color(text_color),
                                )
                                .frame(false)
                                .min_size(Vec2::new(0.0, 32.0));
                                let response = ui
                                    .add_enabled(enabled, button)
                                    .accessible_name(&entry.label);
                                let response = if let Some(hint) = entry.hint {
                                    response.on_hover_text(hint)
                                } else {
                                    response
                                };
                                if response.clicked() {
                                    clicked = true;
                                }
                                if let Some(reason) = entry.disabled {
                                    ui.label(RichText::new(reason).size(11.5).color(p.ink3));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some(shortcut) = entry.shortcut {
                                        ui.label(
                                            RichText::new(shortcut)
                                                .font(FontId::new(11.0, FontFamily::Monospace))
                                                .color(p.ink2),
                                        );
                                    }
                                });
                            });
                        });
                        if clicked && entry.disabled.is_none() {
                            chosen = Some(entry.action);
                        }
                    }
                });
        });

    if chosen.is_some() || modal.should_close() {
        state.close();
    }
    chosen
}

fn search_row(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut PaletteState,
    search_id: egui::Id,
    width: f32,
) {
    let height = 54.0;
    ui.allocate_ui_with_layout(
        Vec2::new(width, height),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(14.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
            icons::paint(ui.painter(), rect, &data::SEARCH, p.ink2);
            ui.add_space(2.0);
            let field = egui::TextEdit::singleline(&mut state.query)
                .id(search_id)
                .frame(egui::Frame::NONE)
                .font(FontId::new(15.0, FontFamily::Proportional))
                .text_color(p.ink)
                .hint_text(RichText::new(tr("command.search")).color(p.ink3))
                .desired_width(width - 70.0);
            let response = ui.add(field);
            if state.request_focus {
                response.request_focus();
                state.request_focus = false;
            }
            response.accessible_name(tr("command.search"));
            ui.add_space(14.0);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_removes_case_and_accents() {
        assert_eq!(normalize("Proprietà"), "proprieta");
        assert_eq!(normalize("AnnÚLLa"), "annulla");
        assert_eq!(normalize("Più telai"), "piu telai");
    }

    #[test]
    fn search_ignores_accents_and_case() {
        assert!(matches("Proprietà", "proprieta"));
        assert!(matches("Proprietà", "PROPRIET"));
        assert!(matches("Vista punti", "PUNTI"));
        assert!(!matches("Vista punti", "colori"));
    }
}
