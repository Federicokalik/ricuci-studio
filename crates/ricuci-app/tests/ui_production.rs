// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of «Simula e scheda di lavoro» (P8, ADR 0023, ADR 0024).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::tr;
use ricuci_app::machines::MachineStore;
use ricuci_app::pages::production::{position_text, quote_summary, sheet_input, work_sheet_pdf};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::production::Fabric;
use ricuci_doc::split::SplitOptions;
use ricuci_doc::stats::{DesignStats, Rates};
use ricuci_doc::{
    Command, CommandKind, FillParams, Object, ObjectBody, Shape, StitchKind, StitchSpec, Thread,
    Vec2,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let mut app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    app.machines = MachineStore::session(Vec::new());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

fn add_rect_with_spec(
    harness: &mut Harness<'static, RicuciApp>,
    min: Vec2,
    max: Vec2,
    stitch: StitchSpec,
) {
    let editor = harness.state_mut().editor_mut();
    let id = editor.document().new_ids(1)[0];
    let index = editor.document().objects.len();
    editor
        .execute(Command::AddObjects {
            index,
            objects: vec![Object {
                id,
                name: "Rettangolo".into(),
                thread: Some(Thread::rgb(0x00D8_738D)),
                body: ObjectBody::Shape {
                    shape: Shape::rect(min, max),
                    stitch,
                    contours: Vec::new(),
                    knockouts: Vec::new(),
                },
            }],
        })
        .unwrap();
    harness.run();
}

fn add_rect(harness: &mut Harness<'static, RicuciApp>, min: Vec2, max: Vec2) {
    add_rect_with_spec(harness, min, max, StitchSpec::Fill(FillParams::default()));
}

fn open_from_check(harness: &mut Harness<'static, RicuciApp>) {
    harness.get_by_label(tr("check.work_sheet")).click();
    harness.run();
}

fn on_page(harness: &Harness<'static, RicuciApp>, title: &str) -> bool {
    harness.query_by_label(tr("page.back")).is_some() && harness.query_by_label(title).is_some()
}

fn position_label(harness: &Harness<'static, RicuciApp>) -> String {
    harness
        .query_all_by_label_contains(" pt")
        .find_map(|node| node.accesskit_node().label())
        .unwrap_or_default()
}

#[test]
fn page_opens_from_check_and_palette_and_esc_returns() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-10.0, -10.0), Vec2::new(10.0, 10.0));

    open_from_check(&mut harness);
    assert!(on_page(&harness, tr("page.production")));
    harness.get_by_label(tr("production.sheet_preview"));
    harness.get_by_label(tr("production.check_ok"));

    harness.key_press(Key::Escape);
    harness.run();
    assert!(!on_page(&harness, tr("page.production")));

    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness
        .get_by_label(tr("command.search"))
        .type_text("simula");
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert!(on_page(&harness, tr("page.production")));

    harness.key_press(Key::Escape);
    harness.run();
    assert!(!on_page(&harness, tr("page.production")));
}

#[test]
fn header_send_opens_the_send_page() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-10.0, -10.0), Vec2::new(10.0, 10.0));
    open_from_check(&mut harness);
    harness.get_by_label(tr("production.send")).click();
    harness.run();
    assert!(on_page(&harness, tr("page.send")));
}

#[test]
fn fabric_chip_changes_production_and_undo_restores_it() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-10.0, -10.0), Vec2::new(10.0, 10.0));
    open_from_check(&mut harness);
    assert_eq!(harness.state().editor().document().production.fabric, None);

    harness.get_by_label(tr("fabric.denim")).click();
    harness.run();
    assert_eq!(
        harness.state().editor().document().production.fabric,
        Some(Fabric::Denim)
    );
    assert_eq!(
        harness.state().editor().undo_kind(),
        Some(CommandKind::Production)
    );

    harness.state_mut().editor_mut().undo();
    harness.run();
    assert_eq!(harness.state().editor().document().production.fabric, None);
}

#[test]
fn player_start_and_pause_move_the_position() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-10.0, -10.0), Vec2::new(10.0, 10.0));
    open_from_check(&mut harness);

    let total = harness.state().editor().mesh().stats.stitches;
    assert!(total > 0);
    let start_text = position_text(0, total);
    harness.get_by_label(&start_text);

    let start = 100.0;
    harness.input_mut().time = Some(start);
    harness.get_by_label(tr("production.play")).click();
    harness.step();

    harness.input_mut().time = Some(start + 1.0);
    harness.step();
    let moved = position_label(&harness);
    assert_ne!(moved, start_text, "the position did not move while playing");

    harness.get_by_label(tr("production.pause")).click();
    harness.step();
    let paused = position_label(&harness);
    harness.input_mut().time = Some(start + 5.0);
    harness.step();
    assert_eq!(
        position_label(&harness),
        paused,
        "the position moved while paused"
    );
}

#[test]
fn quick_quote_of_25_pieces_at_18_euros() {
    let stats = DesignStats {
        stitches: 1400,
        color_changes: 1,
        trims: 2,
        stops: 0,
        ..DesignStats::default()
    };
    assert_eq!(
        quote_summary(&stats, &Rates::default(), 25, 18.0),
        "0,69 € a pezzo · 17,25 € per 25 pezzi · ≈ 1,0 h"
    );
}

#[test]
fn quote_values_stay_between_visits() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-10.0, -10.0), Vec2::new(10.0, 10.0));
    open_from_check(&mut harness);
    harness.get_by_label(tr("production.pieces_plus")).click();
    harness.run();
    assert_eq!(
        harness.query_all_by_label_contains("per 26 pezzi").count(),
        1
    );

    harness.key_press(Key::Escape);
    harness.run();
    assert!(!on_page(&harness, tr("page.production")));
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness
        .get_by_label(tr("command.search"))
        .type_text("simula");
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert!(on_page(&harness, tr("page.production")));
    assert_eq!(
        harness.query_all_by_label_contains("per 26 pezzi").count(),
        1
    );
}

#[test]
fn sheet_fields_execute_set_production() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-10.0, -10.0), Vec2::new(10.0, 10.0));
    open_from_check(&mut harness);

    let needle_label = tr("production.needle");
    harness.get_by_label(needle_label).click();
    harness.run();
    harness.get_by_label(needle_label).type_text("80/12");
    harness.run();
    assert!(
        harness
            .state()
            .editor()
            .document()
            .production
            .needle
            .is_empty(),
        "the field committed while typing"
    );
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(
        harness.state().editor().document().production.needle,
        "80/12"
    );
    assert_eq!(
        harness.state().editor().undo_kind(),
        Some(CommandKind::Production)
    );

    let notes_label = tr("production.notes");
    harness.get_by_label(notes_label).focus();
    harness.run();
    harness
        .get_by_label(notes_label)
        .type_text("Usare ago nuovo");
    harness.run();
    assert!(
        harness
            .state()
            .editor()
            .document()
            .production
            .notes
            .is_empty()
    );
    harness.get_by_label(tr("production.stabilizer")).click();
    harness.run();
    assert_eq!(
        harness.state().editor().document().production.notes,
        "Usare ago nuovo"
    );
    assert_eq!(
        harness.state().editor().document().production.needle,
        "80/12"
    );
}

#[test]
fn work_sheet_pdf_embeds_the_fonts() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-10.0, -10.0), Vec2::new(10.0, 10.0));
    let input = sheet_input(harness.state_mut(), "23/12/2026");
    assert!(input.subtitle.contains("23/12/2026"));
    let pdf = work_sheet_pdf(&input).expect("the work sheet PDF");
    assert!(pdf.starts_with(b"%PDF-"));
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/FontFile2"), "no embedded font file");
    assert!(text.contains("/CIDFontType2"), "no CID font");
    assert!(text.contains("/ToUnicode"), "no ToUnicode map");
}

#[test]
fn divided_design_gives_a_section_per_part() {
    let mut harness = harness();
    add_rect_with_spec(
        &mut harness,
        Vec2::new(-150.0, -10.0),
        Vec2::new(150.0, 10.0),
        StitchSpec::default_for(StitchKind::Running),
    );
    harness.state_mut().split = Some(SplitOptions::default());
    harness.run();
    let input = sheet_input(harness.state_mut(), "23/12/2026");
    assert_eq!(input.parts.len(), 2, "the division has two parts");
    assert!(input.parts[1].instruction.contains("Sposta il telaio"));

    let sheet = ricuci_print::work_sheet(&input).expect("the sheet of divided design");
    let texts: Vec<String> = sheet
        .pages
        .iter()
        .flat_map(|page| page.items.iter())
        .filter_map(|item| match item {
            ricuci_print::Item::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(
        texts.iter().any(|text| text.contains("Parte 1 di 2")),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Parte 2 di 2")),
        "{texts:?}"
    );
}
