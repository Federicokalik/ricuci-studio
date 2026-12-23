// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the Settings page (P9, ADR 0025, point 5): every choice
//! is saved at once and shows on the next frame, folders and shortcuts,
//! search, and the confirmation of «Rifai il primo avvio».

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Mutex;

use eframe::egui::{self, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::tr;
use ricuci_app::pages::Page;
use ricuci_app::settings::{ACCENTS, Settings, SettingsStore, ThemeChoice};
use ricuci_app::theme;
use ricuci_app::{RicuciApp, StartOptions};

use ricuci_app::editor::{Mode, PanelStyle};

/// The accent colour is a process-wide static in `theme`: serialize the tests
/// of this file so that they do not see each other's choice.
static LOCK: Mutex<()> = Mutex::new(());

fn harness_with(settings: Settings) -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(40)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.state_mut().settings = SettingsStore::session(settings);
    harness.state_mut().open_page(Page::Settings);
    harness.run();
    harness
}

fn harness() -> Harness<'static, RicuciApp> {
    harness_with(Settings::default())
}

fn open_section(harness: &mut Harness<'static, RicuciApp>, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

#[test]
fn general_choices_are_saved_and_applied() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    let ctx = harness.ctx.clone();

    // Level: Expert and back to Simple.
    harness.get_by_label(tr("settings.expert")).click();
    harness.run();
    assert_eq!(harness.state().settings.current().mode, Mode::Expert);
    assert_eq!(harness.state().editor().mode, Mode::Expert);
    harness.get_by_label(tr("settings.simple")).click();
    harness.run();
    assert_eq!(harness.state().settings.current().mode, Mode::Simple);
    assert_eq!(harness.state().editor().mode, Mode::Simple);

    // Theme: Dark, Light, System.
    harness.get_by_label(tr("settings.theme_dark")).click();
    harness.run();
    assert_eq!(harness.state().settings.current().theme, ThemeChoice::Dark);
    assert_eq!(ctx.theme(), egui::Theme::Dark);
    harness.get_by_label(tr("settings.theme_light")).click();
    harness.run();
    assert_eq!(harness.state().settings.current().theme, ThemeChoice::Light);
    assert_eq!(ctx.theme(), egui::Theme::Light);
    harness.get_by_label(tr("settings.theme_system")).click();
    harness.run();
    assert_eq!(
        harness.state().settings.current().theme,
        ThemeChoice::System
    );

    // Panels: Floating and back to Docked.
    harness.get_by_label(tr("settings.panels_floating")).click();
    harness.run();
    assert_eq!(
        harness.state().settings.current().panels,
        PanelStyle::Floating
    );
    assert_eq!(harness.state().editor().panels, PanelStyle::Floating);
    harness.get_by_label(tr("settings.panels_docked")).click();
    harness.run();
    assert_eq!(
        harness.state().settings.current().panels,
        PanelStyle::Docked
    );
    assert_eq!(harness.state().editor().panels, PanelStyle::Docked);

    // Accent: the second dot lands in the palette.
    harness.get_by_label(tr("settings.accent_blue")).click();
    harness.run();
    assert_eq!(harness.state().settings.current().accent, ACCENTS[1]);
    assert_eq!(
        theme::palette(egui::Theme::Light).acc,
        egui::Color32::from_rgb(0x2F, 0x6F, 0xDB)
    );
    // Put the default accent back for the other tests in this process.
    harness.get_by_label(tr("settings.accent_ricuci")).click();
    harness.run();
    assert_eq!(harness.state().settings.current().accent, ACCENTS[0]);
    assert_eq!(theme::palette(egui::Theme::Light).acc, theme::LIGHT.acc);

    // Automatic save: off and back on.
    harness.get_by_label(tr("settings.autosave")).click();
    harness.run();
    assert!(!harness.state().settings.current().autosave);
    harness.get_by_label(tr("settings.autosave")).click();
    harness.run();
    assert!(harness.state().settings.current().autosave);
}

#[test]
fn editor_choices_are_saved_and_the_frame_shows_them() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    open_section(&mut harness, tr("settings.section_editor"));

    // All four switches start on and turn off one by one.
    let cases = [
        ("settings.grid", 0),
        ("settings.issues", 1),
        ("settings.auto_holes", 2),
        ("settings.auto_merge", 3),
    ];
    for (key, index) in cases {
        let label = tr(key);
        assert!(
            harness.get_by_label(label).accesskit_node().toggled()
                == Some(egui::accesskit::Toggled::True),
            "{key} starts on"
        );
        harness.get_by_label(label).click();
        harness.run();
        let editor = harness.state().settings.current().editor;
        let flags = [
            editor.show_grid,
            editor.show_issues,
            editor.auto_holes,
            editor.auto_merge,
        ];
        for (i, flag) in flags.iter().enumerate() {
            assert_eq!(*flag, i > index, "{key}: switch {i}");
        }
        assert!(
            harness.get_by_label(label).accesskit_node().toggled()
                == Some(egui::accesskit::Toggled::False),
            "{key} shows off on the next frame"
        );
    }

    // The grid is really gone from the canvas: the frame of the editor draws
    // fewer shapes with the grid off than with it on.
    harness.state_mut().open_page(Page::Editor);
    harness.run();
    let without_grid = harness.output().shapes.len();

    harness.state_mut().open_page(Page::Settings);
    harness.run();
    open_section(&mut harness, tr("settings.section_editor"));
    harness.get_by_label(tr("settings.grid")).click();
    harness.run();
    assert!(harness.state().settings.current().editor.show_grid);

    harness.state_mut().open_page(Page::Editor);
    harness.run();
    let with_grid = harness.output().shapes.len();
    assert!(
        with_grid > without_grid + 10,
        "grid on {with_grid} shapes, off {without_grid}"
    );
}

#[test]
fn units_and_language_are_fixed_with_the_note() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    open_section(&mut harness, tr("settings.section_editor"));
    harness.get_by_label(tr("settings.units"));
    harness.get_by_label(tr("settings.unit_mm"));
    harness.get_by_label(tr("settings.language"));
    harness.get_by_label(tr("settings.language_it"));
    harness.get_by_label(tr("settings.future"));
    // They are not choices: no segment for inches.
    assert!(harness.query_by_label("Pollici").is_none());
}

#[test]
fn library_folders_are_added_and_removed_without_touching_the_disk() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    let folder = r"D:\Ricami\Fiori";
    open_section(&mut harness, tr("settings.section_library"));
    harness.get_by_label(tr("settings.library_empty"));

    harness.state_mut().picked_folder = Some(PathBuf::from(folder));
    harness.run();
    assert_eq!(
        harness.state().settings.current().library_folders,
        vec![folder.to_owned()]
    );
    harness.get_by_label(folder);

    harness.get_by_label(tr("settings.remove_folder")).click();
    harness.run();
    assert!(
        harness
            .state()
            .settings
            .current()
            .library_folders
            .is_empty()
    );
    assert!(harness.query_by_label(folder).is_none());
}

#[test]
fn shortcuts_list_ctrl_k_and_search_by_name() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    open_section(&mut harness, tr("settings.section_shortcuts"));

    harness.get_by_label("Ctrl+K");
    harness.get_by_label("Ctrl+N");

    harness
        .get_by_label(tr("settings.shortcuts_search"))
        .focus();
    harness.run();
    harness
        .get_by_label(tr("settings.shortcuts_search"))
        .type_text("comandi");
    harness.run();
    harness.get_by_label("Ctrl+K");
    assert!(harness.query_by_label("Ctrl+N").is_none());
}

#[test]
fn search_leaves_only_the_matching_rows() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    harness.get_by_label(tr("settings.search")).focus();
    harness.run();
    harness
        .get_by_label(tr("settings.search"))
        .type_text("griglia");
    harness.run();

    harness.get_by_label(tr("settings.grid"));
    assert!(harness.query_by_label(tr("settings.theme")).is_none());
    assert!(harness.query_by_label(tr("settings.theme_dark")).is_none());
    assert!(harness.query_by_label(tr("settings.autosave")).is_none());
}

#[test]
fn redo_first_start_asks_first_then_opens_it() {
    let _guard = LOCK.lock().unwrap();
    let settings = Settings {
        first_start_done: true,
        ..Settings::default()
    };
    let mut harness = harness_with(settings);
    open_section(&mut harness, tr("settings.section_first_start"));

    harness
        .get_by_label(tr("settings.first_start_redo"))
        .click();
    harness.run();
    // The confirmation is shown and nothing changed yet.
    harness.get_by_label(tr("settings.confirm_title"));
    harness.get_by_label(tr("settings.confirm_no"));
    assert_eq!(harness.state().page(), Page::Settings);
    assert!(harness.state().settings.current().first_start_done);

    harness.get_by_label(tr("settings.confirm_yes")).click();
    harness.run();
    assert_eq!(harness.state().page(), Page::FirstStart);
    assert!(!harness.state().settings.current().first_start_done);
}

#[test]
fn machines_open_the_send_page_and_recent_list_is_cleared() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    open_section(&mut harness, tr("settings.section_machines"));
    harness.get_by_label(tr("settings.machines_open")).click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Send);

    let settings = Settings {
        recent_files: vec![r"D:\Ricami\rosa.ric".into()],
        ..Settings::default()
    };
    let mut harness = harness_with(settings);
    open_section(&mut harness, tr("settings.section_recent"));
    harness.get_by_label(tr("settings.recent_clear")).click();
    harness.run();
    assert!(harness.state().settings.current().recent_files.is_empty());
}

#[test]
fn escape_and_back_close_the_page() {
    let _guard = LOCK.lock().unwrap();
    let mut first = harness();
    first.key_press(Key::Escape);
    first.run();
    assert_eq!(first.state().page(), Page::Editor);

    let mut second = harness();
    second.get_by_label(tr("page.back")).click();
    second.run();
    assert_eq!(second.state().page(), Page::Editor);
}

#[test]
fn about_shows_the_version_the_licence_and_the_source() {
    let _guard = LOCK.lock().unwrap();
    let mut harness = harness();
    open_section(&mut harness, tr("settings.section_about"));
    harness.get_by_label(&format!("Ricuci Studio {}", env!("CARGO_PKG_VERSION")));
    harness.get_by_label(tr("settings.about_licence"));
    harness.get_by_label(tr("settings.about_source"));
    harness.get_by_label(tr("settings.about_notice"));
}
