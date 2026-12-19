// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the sewing check and of the density map (ADR 0017,
//! points 7 and 8): Controllo tab, «Prima di ricamare» card, markers on the
//! hoop, status bar semaphore and density chip.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::camera::ZOOM_100;
use ricuci_app::canvas::{self, DEFAULT_HOOP_MM};
use ricuci_app::density::{MapCell, map_cells};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::density::{DENSE_PER_MM2, DensityGrid, DensityLevel, TOO_DENSE_PER_MM2};
use ricuci_doc::{
    CommandKind, Node, NodeKind, Object, ObjectBody, ObjectId, SatinParams, Shape, StitchKind,
    StitchSpec, Vec2,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(16)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

fn satin_line(id: ObjectId, name: &str, from: Vec2, to: Vec2, width: f64) -> Object {
    let line = Shape {
        nodes: vec![
            Node::new(from, NodeKind::Corner),
            Node::new(to, NodeKind::Corner),
        ],
        closed: false,
    };
    Object {
        id,
        name: name.to_owned(),
        thread: None,
        body: ObjectBody::shape(
            line,
            StitchSpec::Satin(SatinParams {
                width,
                ..SatinParams::default()
            }),
        ),
    }
}

fn running_line(id: ObjectId, name: &str, from: Vec2, to: Vec2) -> Object {
    let line = Shape {
        nodes: vec![
            Node::new(from, NodeKind::Corner),
            Node::new(to, NodeKind::Corner),
        ],
        closed: false,
    };
    Object {
        id,
        name: name.to_owned(),
        thread: None,
        body: ObjectBody::shape(line, StitchSpec::default_for(StitchKind::Running)),
    }
}

fn add_object(harness: &mut Harness<'static, RicuciApp>, object: Object) -> ObjectId {
    let id = object.id;
    let editor = harness.state_mut().editor_mut();
    editor.add_object(object).unwrap();
    let _ = editor.refresh();
    id
}

fn add_satin(
    harness: &mut Harness<'static, RicuciApp>,
    name: &str,
    from: Vec2,
    to: Vec2,
    width: f64,
) -> ObjectId {
    let id = harness.state().editor().document().new_ids(1)[0];
    add_object(harness, satin_line(id, name, from, to, width))
}

fn add_running(
    harness: &mut Harness<'static, RicuciApp>,
    name: &str,
    from: Vec2,
    to: Vec2,
) -> ObjectId {
    let id = harness.state().editor().document().new_ids(1)[0];
    add_object(harness, running_line(id, name, from, to))
}

fn is_selected(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn canvas_rect(harness: &Harness<'static, RicuciApp>) -> Rect {
    harness
        .get_by_label(&canvas::canvas_label(DEFAULT_HOOP_MM))
        .rect()
}

fn at(harness: &Harness<'static, RicuciApp>, viewport: Rect, x: f32, y: f32) -> Pos2 {
    let scale = ZOOM_100 * harness.state().zoom_percent() / 100.0;
    viewport.center() + egui::vec2(x * scale, -y * scale)
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn click(harness: &mut Harness<'static, RicuciApp>, pos: Pos2) {
    harness.hover_at(pos);
    harness.run();
    harness.event(button(pos, true));
    harness.run();
    harness.event(button(pos, false));
    harness.run();
}

#[test]
fn simple_card_fixes_a_wide_satin_and_undo_brings_it_back() {
    let mut harness = harness();
    // The card is there also with no issues.
    harness.get_by_label(tr("check.before"));
    harness.get_by_label(tr("check.ready"));
    add_satin(
        &mut harness,
        "colonna",
        Vec2::new(-20.0, 0.0),
        Vec2::new(20.0, 0.0),
        8.0,
    );
    harness.run();
    assert_eq!(harness.state().editor().issues().len(), 1);
    harness.get_by_label(&tr("check.count_one").replace("{n}", "1"));
    harness.get_by_label(tr("check.title_wide_satin"));
    let id = harness.state().editor().document().objects[0].id;
    harness.get_by_label(tr("check.title_wide_satin")).click();
    harness.run();
    assert_eq!(harness.state().editor().selection(), &[id]);
    // Selecting an object opens its properties: clear it so that the card is
    // back in view.
    harness.state_mut().editor_mut().clear_selection();
    harness.run();

    harness.get_by_label(tr("check.fix_wide_satin")).click();
    harness.run();
    assert!(harness.state().editor().issues().is_empty());
    assert!(
        harness
            .query_by_label(tr("check.title_wide_satin"))
            .is_none()
    );

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().issues().len(), 1);
    harness.get_by_label(tr("check.title_wide_satin"));
}

#[test]
fn expert_check_tab_fixes_an_object_outside_the_hoop() {
    let mut harness = harness();
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    harness.get_by_label(tr("panel.check")).click();
    harness.run();
    assert!(is_selected(&harness, tr("panel.check")));

    add_running(
        &mut harness,
        "linea",
        Vec2::new(55.0, -10.0),
        Vec2::new(55.0, 10.0),
    );
    harness.run();
    harness.get_by_label(tr("check.title_outside_hoop"));
    harness.get_by_label(tr("check.fix_outside_hoop")).click();
    harness.run();
    assert!(harness.state().editor().issues().is_empty());
}

#[test]
fn expert_check_tab_shows_the_reason_when_the_design_is_too_large() {
    let mut harness = harness();
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    harness.get_by_label(tr("panel.check")).click();
    harness.run();

    add_running(
        &mut harness,
        "larga",
        Vec2::new(-60.0, 0.0),
        Vec2::new(60.0, 0.0),
    );
    harness.run();
    assert_eq!(harness.state().editor().issues().len(), 1);
    harness.get_by_label(tr("check.title_outside_hoop"));
    harness.get_by_label(tr("check.no_fix_design_too_large"));
    assert!(
        harness
            .query_by_label(tr("check.fix_outside_hoop"))
            .is_none()
    );
}

#[test]
fn fix_all_is_one_undo_step_for_two_issues() {
    let mut harness = harness();
    add_satin(
        &mut harness,
        "uno",
        Vec2::new(-35.0, 0.0),
        Vec2::new(-15.0, 0.0),
        8.0,
    );
    add_satin(
        &mut harness,
        "due",
        Vec2::new(15.0, 0.0),
        Vec2::new(35.0, 0.0),
        8.0,
    );
    harness.run();
    assert_eq!(harness.state().editor().issues().len(), 2);

    harness.get_by_label(tr("check.fix_all")).click();
    harness.run();
    assert!(harness.state().editor().issues().is_empty());
    assert_eq!(
        harness.state().editor().undo_kind(),
        Some(CommandKind::FixAll)
    );

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(harness.state().editor().issues().len(), 2);
}

#[test]
fn automatic_switches_change_the_settings_and_undo() {
    let mut harness = harness();
    let before = harness.state().editor().document().settings;
    assert!(before.auto_holes);
    assert!(before.auto_merge);

    harness.get_by_label(tr("check.auto_holes")).click();
    harness.run();
    assert!(!harness.state().editor().document().settings.auto_holes);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert!(harness.state().editor().document().settings.auto_holes);

    harness.get_by_label(tr("check.auto_merge")).click();
    harness.run();
    assert!(!harness.state().editor().document().settings.auto_merge);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert!(harness.state().editor().document().settings.auto_merge);
}

fn semaphore_name(state: &str) -> String {
    tr_args("status.check_name", &[("state", state)])
}

#[test]
fn the_semaphore_and_the_badge_follow_the_issues() {
    let mut harness = harness();
    harness.get_by_label(&semaphore_name(tr("check.ready")));
    harness.get_by_label(tr("check.ready"));

    add_satin(
        &mut harness,
        "colonna",
        Vec2::new(-20.0, 0.0),
        Vec2::new(20.0, 0.0),
        8.0,
    );
    harness.run();
    let one = tr_args("status.issues", &[("n", "1")]);
    harness.get_by_label(&semaphore_name(&one));
    harness.get_by_label(&tr("check.count_one").replace("{n}", "1"));

    // Clicking the semaphore in Expert opens the Controllo tab.
    harness.get_by_label(tr("header.mode_expert")).click();
    harness.run();
    assert!(!is_selected(&harness, tr("panel.check")));
    harness.get_by_label(&semaphore_name(&one)).click();
    harness.run();
    assert!(is_selected(&harness, tr("panel.check")));
    harness.get_by_label(tr("check.title_wide_satin"));
}

#[test]
fn clicking_a_numbered_marker_selects_the_first_object() {
    let mut harness = harness();
    let viewport = canvas_rect(&harness);
    let id = add_satin(
        &mut harness,
        "colonna",
        Vec2::new(-20.0, 0.0),
        Vec2::new(20.0, 0.0),
        8.0,
    );
    harness.run();
    let issue = harness.state().editor().issues()[0].clone();
    assert_eq!(issue.at, Vec2::new(0.0, 0.0));
    assert!(harness.state().editor().selection().is_empty());

    let pin = at(&harness, viewport, issue.at.x as f32, issue.at.y as f32);
    click(&mut harness, pin);
    assert_eq!(harness.state().editor().selection(), &[id]);
}

#[test]
fn d_and_the_chip_turn_the_density_map_on_and_off() {
    let mut harness = harness();
    assert!(!harness.state().density_map_active());

    harness.key_press(Key::D);
    harness.run();
    assert!(harness.state().density_map_active());
    harness.get_by_label(tr("density.chip"));
    let legend = tr_args(
        "density.legend",
        &[
            ("dense", &ricuci_app::format::length(DENSE_PER_MM2)),
            ("too", &ricuci_app::format::length(TOO_DENSE_PER_MM2)),
        ],
    );
    harness.get_by_label(&legend);

    harness.key_press(Key::D);
    harness.run();
    assert!(!harness.state().density_map_active());
    assert!(harness.query_by_label(&legend).is_none());

    harness.get_by_label(tr("density.chip")).click();
    harness.run();
    assert!(harness.state().density_map_active());
    harness.get_by_label(&legend);
}

#[test]
fn ctrl_shift_c_opens_the_check_tab_in_expert() {
    let mut harness = harness();
    harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    harness.run();
    assert_eq!(
        harness.state().editor().mode,
        ricuci_app::editor::Mode::Expert
    );
    assert!(is_selected(&harness, tr("panel.check")));
}

#[test]
fn the_density_geometry_gives_the_expected_cells_of_a_hand_grid() {
    // 3 × 2 cells of 1 mm at (2, 3): one dense cell and two too dense cells.
    let grid = DensityGrid {
        origin: Vec2::new(2.0, 3.0),
        cell_mm: 1.0,
        columns: 3,
        rows: 2,
        counts: vec![0, 1, 5, 9, 2, 10],
    };
    let cells: Vec<MapCell> = map_cells(&grid);
    assert_eq!(cells.len(), 3);
    assert_eq!((cells[0].column, cells[0].row), (2, 0));
    assert_eq!(cells[0].level, DensityLevel::Dense);
    assert_eq!(cells[0].min, [4.0, 3.0]);
    assert_eq!(cells[0].max, [5.0, 4.0]);
    assert_eq!((cells[1].column, cells[1].row), (0, 1));
    assert_eq!(cells[1].level, DensityLevel::TooDense);
    assert_eq!((cells[2].column, cells[2].row), (2, 1));
    assert_eq!(cells[2].level, DensityLevel::TooDense);
    assert!(map_cells(&DensityGrid::default()).is_empty());
}
