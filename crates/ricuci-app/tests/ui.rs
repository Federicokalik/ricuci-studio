// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the shell of P1 (`docs/CONVENTIONS.md`, «Test»).
//!
//! The controls are found by their accessible name, which is the same text a
//! screen reader reads: no snapshots, only what the interface does.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::{RicuciApp, StartOptions};

/// The app in a window of 1000 × 700 points, after the first frame.
fn harness() -> Harness<'static, RicuciApp> {
    // The harness owns the context the app draws in, and it only exists once the
    // builder runs: install fonts and colours there before the first frame.
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

/// Accessible name of the canvas with the empty hoop.
fn canvas_name() -> String {
    ricuci_app::canvas::canvas_label(ricuci_app::canvas::DEFAULT_HOOP_MM)
}

/// «Telaio 100 × 100 mm», from the catalogue and the size of the hoop.
fn hoop_size_label() -> String {
    tr_args("status.hoop_size", &[("width", "100"), ("height", "100")])
}

#[test]
fn the_controls_have_accessible_names() {
    let harness = harness();
    let canvas = canvas_name();

    for name in [
        tr("header.document_name"),
        tr("header.theme_light"),
        tr("header.theme_dark"),
        tr("header.mode_simple"),
        tr("header.mode_expert"),
        tr("header.commands"),
        tr("header.panels_docked"),
        tr("header.panels_floating"),
        tr("header.undo"),
        tr("header.redo"),
        tr("file.new"),
        tr("file.open"),
        tr("file.save"),
        tr("file.export"),
        tr("view.zoom_out"),
        tr("view.zoom_in"),
        tr("view.fit"),
        canvas.as_str(),
    ] {
        let node = harness.get_by_label(name);
        let accessible = node.accesskit_node();
        assert_eq!(
            accessible.label().as_deref(),
            Some(name),
            "label of `{name}`"
        );
    }
}

#[test]
fn the_status_bar_shows_the_hoop_and_the_zoom() {
    let harness = harness();
    let size = hoop_size_label();
    harness.get_by_label(&size);

    let percent = ricuci_app::format::percent(harness.state().zoom_percent());
    let zoom = tr_args("status.zoom", &[("value", &percent)]);
    harness.get_by_label(&zoom);
}

#[test]
fn the_hoop_is_framed_when_the_app_opens() {
    let harness = harness();
    // A 100 mm hoop in a window of this size is larger than the real size.
    assert!(
        harness.state().zoom_percent() > 100.0,
        "zoom {}",
        harness.state().zoom_percent()
    );
}

#[test]
fn zoom_in_zoom_out_and_fit_move_the_zoom() {
    let mut harness = harness();
    let initial = harness.state().zoom_percent();

    harness.get_by_label(tr("view.zoom_in")).click();
    harness.run();
    let zoomed = harness.state().zoom_percent();
    assert!(zoomed > initial, "{zoomed} > {initial}");

    harness.get_by_label(tr("view.zoom_out")).click();
    harness.run();
    assert!(
        harness.state().zoom_percent() < zoomed,
        "{} < {zoomed}",
        harness.state().zoom_percent()
    );

    harness.get_by_label(tr("view.zoom_in")).click();
    harness.run();
    harness.get_by_label(tr("view.fit")).click();
    harness.run();
    assert!(
        (harness.state().zoom_percent() - initial).abs() < 0.01,
        "{} = {initial}",
        harness.state().zoom_percent()
    );
}

#[test]
fn ctrl_zero_frames_the_hoop_again() {
    let mut harness = harness();
    let initial = harness.state().zoom_percent();

    harness.get_by_label(tr("view.zoom_in")).click();
    harness.run();
    assert!(harness.state().zoom_percent() > initial);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    harness.run();
    assert!(
        (harness.state().zoom_percent() - initial).abs() < 0.01,
        "{} = {initial}",
        harness.state().zoom_percent()
    );
}

#[test]
fn zoom_shortcuts_move_the_hoop_not_the_whole_interface() {
    let mut harness = harness();
    let initial = harness.state().zoom_percent();

    for key in [Key::Plus, Key::Minus, Key::Plus, Key::Num0] {
        harness.key_press_modifiers(Modifiers::COMMAND, key);
        harness.run();
        // egui scales the whole interface on these keys unless told not to.
        assert!(
            (harness.ctx.zoom_factor() - 1.0).abs() < f32::EPSILON,
            "interface zoom after {key:?}: {}",
            harness.ctx.zoom_factor()
        );
    }
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Plus);
    harness.run();
    assert!(harness.state().zoom_percent() > initial);
}

/// The text of the pointer position in the status bar.
fn cursor_label(harness: &Harness<'static, RicuciApp>) -> String {
    let marker = tr_args("status.cursor", &[("x", ""), ("y", "")]);
    // «X  mm · Y  mm»: the part between the two numbers is always there.
    let middle = marker.split("  ").nth(1).unwrap_or(&marker).to_owned();
    let node = harness.get_by_label_contains(middle.trim_end_matches(" mm").trim());
    // AccessKit keeps the text of a `Role::Label` in `value`, not in `label`.
    let accessible = node.accesskit_node();
    let text = accessible
        .value()
        .or_else(|| accessible.label())
        .unwrap_or_default()
        .to_string();
    assert!(!text.is_empty(), "the pointer position is shown");
    text
}

#[test]
fn ctrl_wheel_zooms_about_the_pointer() {
    let mut harness = harness();
    let canvas = harness.get_by_label(&canvas_name()).rect();
    let pointer = canvas.center() + egui::vec2(120.0, -80.0);
    let zoom = harness.state().zoom_percent();

    harness.hover_at(pointer);
    harness.run();
    let before = cursor_label(&harness);

    harness.event_modifiers(
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 60.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::COMMAND,
        },
        Modifiers::COMMAND,
    );
    harness.run();

    // egui turns Ctrl + wheel into exp(delta / 200): applied once per event.
    let ratio = harness.state().zoom_percent() / zoom;
    let expected = (60.0f32 / 200.0).exp();
    assert!(
        (ratio - expected).abs() < 1e-3,
        "zoom ratio {ratio}, expected {expected}"
    );
    assert_eq!(
        cursor_label(&harness),
        before,
        "the point under the pointer stays"
    );
}

#[test]
fn middle_drag_pans_the_hoop() {
    let mut harness = harness();
    let centre = harness.get_by_label(&canvas_name()).rect().center();

    harness.hover_at(centre);
    harness.run();
    let origin = tr_args("status.cursor", &[("x", "0,0"), ("y", "0,0")]);
    assert_eq!(cursor_label(&harness), origin);

    let press = |pressed: bool, pos: egui::Pos2| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    harness.event(press(true, centre));
    harness.run();
    for step in 1..=10 {
        harness.hover_at(centre + egui::vec2(10.0 * step as f32, 0.0));
        harness.run();
    }
    harness.event(press(false, centre + egui::vec2(100.0, 0.0)));
    harness.run();

    // The hoop moved right: the centre of the canvas now shows a point on the
    // left of the origin, at the same height.
    harness.hover_at(centre);
    harness.run();
    let label = cursor_label(&harness);
    assert!(label.starts_with("X \u{2212}"), "{label}");
    assert!(label.ends_with("Y 0,0 mm"), "{label}");
}

#[test]
fn the_switch_changes_the_theme_of_the_context() {
    let mut harness = harness();
    let ctx = harness.ctx.clone();

    harness.get_by_label(tr("header.theme_dark")).click();
    harness.run();
    assert_eq!(ctx.theme(), egui::Theme::Dark);

    harness.get_by_label(tr("header.theme_light")).click();
    harness.run();
    assert_eq!(ctx.theme(), egui::Theme::Light);
}

#[test]
fn the_canvas_fills_the_space_between_the_two_bars() {
    let harness = harness();
    let field = harness.get_by_label(tr("header.document_name")).rect();
    let canvas = harness.get_by_label(&canvas_name()).rect();
    let fit = harness.get_by_label(tr("view.fit")).rect();

    assert!(
        field.bottom() <= canvas.top(),
        "the top bar sits above the canvas: {field:?} {canvas:?}"
    );
    assert!(
        canvas.bottom() <= fit.top(),
        "the status bar sits below the canvas: {canvas:?} {fit:?}"
    );
    assert!(
        canvas.width() > 500.0 && canvas.height() > 400.0,
        "the canvas has room: {canvas:?}"
    );
}

#[test]
fn the_pointer_position_is_shown_in_millimetres() {
    let mut harness = harness();
    let canvas = harness.get_by_label(&canvas_name()).rect();

    harness.hover_at(canvas.center());
    harness.run();

    let text = tr_args("status.cursor", &[("x", "0,0"), ("y", "0,0")]);
    harness.get_by_label(&text);
}

#[test]
fn typing_in_the_name_field_reaches_the_document() {
    let mut harness = harness();
    assert_eq!(harness.state().document_name(), tr("header.untitled"));

    harness.get_by_label(tr("header.document_name")).click();
    harness.run();
    // Replace the placeholder, so that accents and composed text are what
    // arrives in full.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
    harness
        .get_by_label(tr("header.document_name"))
        .type_text("Ricamo è à");
    harness.run();

    assert_eq!(harness.state().document_name(), "Ricamo è à");
}

/// The web page draws its first frames in a small canvas: the hoop is framed
/// again when the canvas grows, until the user moves the view.
#[test]
fn the_hoop_is_framed_again_when_the_window_grows_until_the_user_zooms() {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(400.0, 300.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    let small = harness.state().zoom_percent();

    harness.set_size(egui::vec2(1400.0, 900.0));
    harness.run();
    let large = harness.state().zoom_percent();
    assert!(large > small * 2.0, "{small} % then {large} %");

    // Once the user zooms, a new size keeps their view.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Plus);
    harness.run();
    let chosen = harness.state().zoom_percent();
    harness.set_size(egui::vec2(1000.0, 700.0));
    harness.run();
    assert!(
        (harness.state().zoom_percent() - chosen).abs() < 0.01,
        "{chosen} % then {} %",
        harness.state().zoom_percent()
    );
}
