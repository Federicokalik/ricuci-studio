// SPDX-License-Identifier: AGPL-3.0-or-later

//! The window «Altri caratteri» (ADR 0021): the two libraries, a font of the
//! computer and the fonts of the user, with the consent of each library
//! before its list.

use std::ops::Range;

use eframe::egui::{
    self, Align, Button, Color32, CornerRadius, Frame, Label, Layout, Margin, RichText, ScrollArea,
    Stroke, Ui, Vec2,
};
use ricuci_doc::FontRef;
use ricuci_text::Category;
use ricuci_text::catalog::{self, CatalogEntry, SourceId};

use super::cache::CachedFont;
use super::{ChosenFont, FontProblem, FontState, FontsOnline, ListState, LocalState};
use crate::i18n::{tr, tr_args};
use crate::palette::normalize;
use crate::panels::widgets::muted_text;
use crate::theme::{self, Palette};
use crate::{fonts, format};

/// Width of the window, in points.
const WIDTH: f32 = 640.0;
/// Height of the part under the tabs, in points: the same for every tab, less
/// in a low window.
const BODY_HEIGHT: f32 = 440.0;
/// Height of a row of a list, in points.
const ROW_HEIGHT: f32 = 44.0;
/// Width of the button column of a row, in points.
const ACTION_WIDTH: f32 = 170.0;

/// A tab of the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    GoogleFonts,
    Fontsource,
    Computer,
    Mine,
}

impl Tab {
    const ALL: [Self; 4] = [
        Self::GoogleFonts,
        Self::Fontsource,
        Self::Computer,
        Self::Mine,
    ];

    /// The tab of a library.
    pub(super) const fn of(source: SourceId) -> Self {
        match source {
            SourceId::GoogleFonts => Self::GoogleFonts,
            SourceId::Fontsource => Self::Fontsource,
        }
    }

    const fn source(self) -> Option<SourceId> {
        match self {
            Self::GoogleFonts => Some(SourceId::GoogleFonts),
            Self::Fontsource => Some(SourceId::Fontsource),
            Self::Computer | Self::Mine => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::GoogleFonts => SourceId::GoogleFonts.source().name,
            Self::Fontsource => SourceId::Fontsource.source().name,
            Self::Computer => tr("fonts.tab_computer"),
            Self::Mine => tr("fonts.tab_mine"),
        }
    }
}

/// State of the window across frames.
#[derive(Debug, Default)]
pub(super) struct DialogState {
    open: bool,
    pub(super) tab: Tab,
    query: String,
    category: Option<Category>,
    /// Frame in which the window first showed: the click that opened it must
    /// not also close it as a click on the backdrop.
    since: Option<u64>,
    /// The result of the last search: the lists have thousands of entries.
    found: Option<Found>,
}

#[derive(Debug)]
struct Found {
    source: SourceId,
    query: String,
    category: Option<Category>,
    entries: Vec<CatalogEntry>,
}

impl DialogState {
    pub(super) fn open(&mut self) {
        self.open = true;
        self.since = None;
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.found = None;
    }

    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    /// Forgets the last search.
    pub(super) fn lists_changed(&mut self) {
        self.found = None;
    }
}

/// What the user did in this frame.
enum Click {
    Close,
    Accept(SourceId),
    Decline,
    Revoke(SourceId),
    Retry,
    Download(CatalogEntry),
    /// Download again a font of the user whose file does not read.
    Again(FontRef),
    Use(FontRef),
    Pick,
}

/// State of the button column of a row.
enum RowState {
    Available,
    Running,
    Here(FontRef),
    /// `retry`: it can be downloaded (again).
    Failed {
        problem: FontProblem,
        retry: bool,
    },
}

impl FontsOnline {
    /// Shows the window when it is open. Returns the font the user chose, in
    /// the frame the window closes; [`Self::take_chosen`] gives its reference
    /// to the page that opened the window.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette) -> Option<ChosenFont> {
        if !self.dialog.open {
            return None;
        }
        // Showing the tab is the user's action that asks for the list.
        if self.dialog.tab == Tab::Fontsource
            && matches!(self.fontsource, ListState::NotLoaded)
            && self.has_consent(SourceId::Fontsource)
        {
            self.load_fontsource();
        }

        let frame = ctx.cumulative_frame_nr();
        let first_frame = *self.dialog.since.get_or_insert(frame) == frame;
        let mut click = None;
        let modal = egui::Modal::new(egui::Id::unique("fonts_online_modal"))
            .backdrop_color(Color32::from_black_alpha(90))
            .frame(
                Frame::NONE
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0, p.line2))
                    .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_width(WIDTH.min(ctx.content_rect().width() - 60.0));
                self.contents(ui, p, &mut click);
            });
        if click.is_none() && !first_frame && modal.should_close() {
            click = Some(Click::Close);
        }
        if let Some(click) = click {
            self.apply(click);
            ctx.request_repaint();
        }
        self.resolve_choice()
    }

    fn apply(&mut self, click: Click) {
        match click {
            Click::Close | Click::Decline => {
                self.after_consent = None;
                self.choosing = None;
                self.dialog.close();
            }
            Click::Accept(source) => {
                self.accept(source);
                // The page that asked for this font shows its progress.
                if let Some(font) = self.after_consent.take() {
                    self.dialog.close();
                    self.redownload(&font);
                }
            }
            Click::Revoke(source) => self.revoke(source),
            Click::Retry => self.load_fontsource(),
            Click::Download(entry) => self.download(&entry),
            Click::Again(font) => self.redownload(&font),
            Click::Use(font) => self.choose(&font),
            Click::Pick => self.pick_local(),
        }
    }

    fn contents(&mut self, ui: &mut Ui, p: &Palette, click: &mut Option<Click>) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr("fonts.title"))
                    .font(fonts::serif(20.0))
                    .color(p.ink),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(theme::small_button(tr("fonts.close")))
                    .accessible_name(tr("fonts.close_name"))
                    .clicked()
                {
                    *click = Some(Click::Close);
                }
            });
        });
        ui.horizontal(|ui| {
            for tab in Tab::ALL {
                if chip(ui, tab.label(), self.dialog.tab == tab) && self.dialog.tab != tab {
                    self.dialog.tab = tab;
                    self.after_consent = None;
                    self.dialog.lists_changed();
                }
            }
        });
        ui.separator();
        // A low window keeps the title, the tabs and the notices in view.
        let room = ui.ctx().content_rect().height() - 220.0;
        let height = BODY_HEIGHT.min(room.max(ROW_HEIGHT * 4.0));
        let size = Vec2::new(ui.available_width(), height);
        ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
            ui.set_min_size(size);
            match self.dialog.tab.source() {
                Some(source) if !self.has_consent(source) => consent_view(ui, p, source, click),
                Some(source) => self.library_view(ui, p, source, click),
                None if self.dialog.tab == Tab::Computer => self.computer_view(ui, p, click),
                None => self.mine_view(ui, p, click),
            }
        });
        if self.consent_not_saved {
            notice(ui, p.warn, tr("fonts.consent_not_saved"));
        }
        if self.cache.session_only() {
            notice(ui, p.warn, tr("fonts.session_only"));
        }
    }

    /// The search field and the kinds of typeface.
    fn filters(&mut self, ui: &mut Ui, p: &Palette) {
        ui.add(
            egui::TextEdit::singleline(&mut self.dialog.query)
                .hint_text(RichText::new(tr("fonts.search")).color(p.ink3))
                .desired_width(f32::INFINITY),
        )
        .accessible_name(tr("fonts.search"));
        ui.horizontal_wrapped(|ui| {
            if chip(ui, tr("fonts.all_kinds"), self.dialog.category.is_none()) {
                self.dialog.category = None;
            }
            for category in Category::ALL {
                let selected = self.dialog.category == Some(category);
                if chip(ui, category_name(category), selected) {
                    self.dialog.category = (!selected).then_some(category);
                }
            }
        });
    }

    fn library_view(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        source: SourceId,
        click: &mut Option<Click>,
    ) {
        self.filters(ui, p);
        let problem = match source {
            SourceId::GoogleFonts => self.google_list().err(),
            SourceId::Fontsource => match &self.fontsource {
                ListState::Failed(problem) => Some(*problem),
                ListState::Ready(_) => None,
                ListState::NotLoaded | ListState::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(tr("fonts.list_loading")).color(p.ink2));
                    });
                    revoke_row(ui, p, source, None, click);
                    return;
                }
            },
        };
        if let Some(problem) = problem {
            notice(ui, p.err, &problem.text());
            if source == SourceId::Fontsource
                && ui.add(theme::small_button(tr("fonts.retry"))).clicked()
            {
                *click = Some(Click::Retry);
            }
            revoke_row(ui, p, source, None, click);
            return;
        }

        self.search(source);
        let found = self.dialog.found.take();
        let entries = found.as_ref().map_or(&[][..], |f| f.entries.as_slice());
        list(ui, p, entries.len(), |ui, range| {
            for entry in &entries[range] {
                let state = self.row_state(entry);
                let details = format!(
                    "{} \u{b7} {}",
                    category_name(entry.category),
                    entry.license.spdx()
                );
                match row(ui, p, &entry.family, &details, &state) {
                    Some(RowClick::Download) => *click = Some(Click::Download(entry.clone())),
                    Some(RowClick::Use(font)) => *click = Some(Click::Use(font)),
                    None => {}
                }
            }
        });
        revoke_row(ui, p, source, Some(entries.len()), click);
        self.dialog.found = found;
    }

    /// Updates the result of the search when the filters changed.
    fn search(&mut self, source: SourceId) {
        let fresh = self.dialog.found.as_ref().is_some_and(|found| {
            found.source == source
                && found.query == self.dialog.query
                && found.category == self.dialog.category
        });
        if fresh {
            return;
        }
        let query = self.dialog.query.clone();
        let category = self.dialog.category;
        let entries = match source {
            SourceId::GoogleFonts => self.google_list().unwrap_or_default(),
            SourceId::Fontsource => match &self.fontsource {
                ListState::Ready(entries) => entries.as_slice(),
                _ => &[],
            },
        };
        let entries = catalog::search(entries, query.trim(), category)
            .into_iter()
            .cloned()
            .collect();
        self.dialog.found = Some(Found {
            source,
            query,
            category,
            entries,
        });
    }

    fn row_state(&mut self, entry: &CatalogEntry) -> RowState {
        if self.is_downloading(entry) {
            return RowState::Running;
        }
        if let Some(problem) = self.failures.get(&(entry.source, entry.key.clone())) {
            return RowState::Failed {
                problem: *problem,
                retry: true,
            };
        }
        match self.downloaded(entry) {
            Some(cached) => self.cached_state(&cached),
            None => RowState::Available,
        }
    }

    fn cached_state(&self, cached: &CachedFont) -> RowState {
        if self.choosing.as_ref() == Some(&cached.reference)
            || self.state(&cached.reference) == FontState::Busy
        {
            return RowState::Running;
        }
        cached
            .digest()
            .and_then(|digest| self.broken.get(&digest))
            .map_or_else(
                || RowState::Here(cached.reference.clone()),
                |problem| RowState::Failed {
                    problem: *problem,
                    retry: matches!(cached.reference, FontRef::Library { .. }),
                },
            )
    }

    fn computer_view(&mut self, ui: &mut Ui, p: &Palette, click: &mut Option<Click>) {
        ui.add_space(8.0);
        ui.label(RichText::new(tr("fonts.computer_body")).color(p.ink));
        muted_text(ui, p, tr("fonts.computer_license"));
        ui.add_space(8.0);
        let picking = matches!(self.local, LocalState::Picking);
        if ui
            .add_enabled(!picking, theme::button(tr("fonts.computer_pick")))
            .clicked()
        {
            *click = Some(Click::Pick);
        }
        ui.add_space(8.0);
        match &self.local {
            LocalState::Idle | LocalState::Picking => {}
            LocalState::Failed(problem) => notice(ui, p.err, &problem.text()),
            LocalState::Added(cached) => {
                let state = self.cached_state(cached);
                if let Some(RowClick::Use(font)) =
                    row(ui, p, cached.family(), tr("fonts.from_computer"), &state)
                {
                    *click = Some(Click::Use(font));
                }
            }
        }
    }

    fn mine_view(&mut self, ui: &mut Ui, p: &Palette, click: &mut Option<Click>) {
        self.filters(ui, p);
        let query = normalize(self.dialog.query.trim());
        let category = self.dialog.category;
        let any = !self.cache.list().is_empty();
        let mine: Vec<CachedFont> = self
            .cache
            .list()
            .iter()
            .filter(|f| category.is_none() || f.category == category)
            .filter(|f| normalize(f.family()).contains(&query))
            .cloned()
            .collect();
        if !any {
            ui.add_space(8.0);
            muted_text(ui, p, tr("fonts.mine_empty"));
            return;
        }
        list(ui, p, mine.len(), |ui, range| {
            for cached in &mine[range] {
                let origin = cached
                    .license
                    .map_or(tr("fonts.from_computer"), |license| license.spdx());
                let origin = match &cached.reference {
                    FontRef::Library { source, .. } if cached.license.is_none() => {
                        source.source().name
                    }
                    _ => origin,
                };
                let details = match cached.category {
                    Some(category) => format!("{} \u{b7} {origin}", category_name(category)),
                    None => origin.to_owned(),
                };
                let state = self.cached_state(cached);
                match row(ui, p, cached.family(), &details, &state) {
                    Some(RowClick::Download) => {
                        *click = Some(Click::Again(cached.reference.clone()));
                    }
                    Some(RowClick::Use(font)) => *click = Some(Click::Use(font)),
                    None => {}
                }
            }
        });
    }
}

/// Name of a kind of typeface.
#[must_use]
pub(super) fn category_name(category: Category) -> &'static str {
    match category {
        Category::Sans => tr("fonts.kind_sans"),
        Category::Serif => tr("fonts.kind_serif"),
        Category::Handwriting => tr("fonts.kind_handwriting"),
        Category::Display => tr("fonts.kind_display"),
        Category::Monospace => tr("fonts.kind_monospace"),
    }
}

/// Which hosts, what they receive, the terms and the privacy.
fn consent_view(ui: &mut Ui, p: &Palette, source: SourceId, click: &mut Option<Click>) {
    let rules = source.source();
    ui.add_space(8.0);
    ui.label(
        RichText::new(tr_args("fonts.consent_title", &[("library", rules.name)]))
            .font(fonts::sans_medium(15.0))
            .color(p.ink),
    );
    ui.label(tr("fonts.consent_hosts"));
    for host in rules.hosts {
        ui.label(RichText::new(*host).monospace().color(p.ink));
    }
    ui.label(tr("fonts.consent_data"));
    ui.add_space(4.0);
    for url in rules.terms_urls {
        let host = host_of(url);
        ui.hyperlink_to(tr_args("fonts.consent_terms", &[("host", host)]), *url);
    }
    for url in rules.privacy_urls {
        let host = host_of(url);
        ui.hyperlink_to(tr_args("fonts.consent_privacy", &[("host", host)]), *url);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(theme::button(tr("fonts.accept"))).clicked() {
            *click = Some(Click::Accept(source));
        }
        if ui
            .add(theme::button(tr("fonts.decline")))
            .accessible_name(tr("fonts.decline_name"))
            .clicked()
        {
            *click = Some(Click::Decline);
        }
    });
}

fn host_of(url: &str) -> &str {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or(url)
}

/// «Revoca il consenso», with the number of fonts found on the left.
fn revoke_row(
    ui: &mut Ui,
    p: &Palette,
    source: SourceId,
    found: Option<usize>,
    click: &mut Option<Click>,
) {
    ui.horizontal(|ui| {
        if let Some(count) = found {
            let count = format::count(count);
            ui.label(
                RichText::new(tr_args("fonts.found", &[("count", &count)]))
                    .small()
                    .color(p.ink2),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(theme::small_button(tr("fonts.revoke"))).clicked() {
                *click = Some(Click::Revoke(source));
            }
        });
    });
}

/// A list that builds only the rows in view.
fn list(ui: &mut Ui, p: &Palette, count: usize, rows: impl FnOnce(&mut Ui, Range<usize>)) {
    if count == 0 {
        ui.add_space(8.0);
        muted_text(ui, p, tr("fonts.none_found"));
        return;
    }
    // Leaves the last line of the body free.
    let height = (ui.available_height() - theme::SMALL_BUTTON_HEIGHT - 12.0).max(ROW_HEIGHT);
    ScrollArea::vertical()
        .max_height(height)
        // The sizing pass of the modal would fall back to 64 points.
        .min_scrolled_height(height)
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, count, rows);
}

enum RowClick {
    Download,
    Use(FontRef),
}

/// One font: family, details or the reason of the failure, and its button.
fn row(
    ui: &mut Ui,
    p: &Palette,
    family: &str,
    details: &str,
    state: &RowState,
) -> Option<RowClick> {
    let mut click = None;
    let size = Vec2::new(ui.available_width(), ROW_HEIGHT);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(size);
        let text = Vec2::new((size.x - ACTION_WIDTH).max(80.0), ROW_HEIGHT);
        ui.allocate_ui_with_layout(text, Layout::top_down(Align::Min), |ui| {
            ui.set_min_size(text);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(4.0);
            ui.add(
                Label::new(
                    RichText::new(family)
                        .font(fonts::sans_medium(13.0))
                        .color(p.ink),
                )
                .truncate(),
            );
            let line = match state {
                RowState::Failed { problem, .. } => {
                    RichText::new(problem.text()).small().color(p.err)
                }
                _ => RichText::new(details).small().color(p.ink2),
            };
            ui.add(Label::new(line).truncate());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| match state {
            RowState::Failed { retry: false, .. } => {}
            RowState::Available | RowState::Failed { .. } => {
                if ui
                    .add(theme::small_button(tr("fonts.download")))
                    .accessible_name(tr_args("fonts.download_name", &[("family", family)]))
                    .clicked()
                {
                    click = Some(RowClick::Download);
                }
            }
            RowState::Running => {
                ui.label(RichText::new(tr("fonts.running")).color(p.ink2));
            }
            RowState::Here(font) => {
                if ui
                    .add(theme::small_button(tr("fonts.use")))
                    .accessible_name(tr_args("fonts.use_name", &[("family", family)]))
                    .clicked()
                {
                    click = Some(RowClick::Use(font.clone()));
                }
                ui.label(RichText::new(tr("fonts.downloaded")).small().color(p.ok));
            }
        });
    });
    click
}

fn notice(ui: &mut Ui, color: Color32, text: &str) {
    ui.add(Label::new(RichText::new(text).color(color)).wrap());
}

/// A tab or a filter; `true` when it is clicked.
fn chip(ui: &mut Ui, label: &str, selected: bool) -> bool {
    ui.add(
        Button::selectable(selected, label)
            .min_size(Vec2::new(0.0, theme::SMALL_BUTTON_HEIGHT))
            .corner_radius(CornerRadius::same(theme::FIELD_RADIUS)),
    )
    .clicked()
}
