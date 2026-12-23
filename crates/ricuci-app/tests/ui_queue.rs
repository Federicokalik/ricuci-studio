// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the production queue (ADR 0023, point 8, slice Q):
//! opening from the palette and Esc, a new order, adding the open drawing,
//! pieces − and +, changing machine moving the lane block, «Raggruppa per
//! colore» changing order and changes saved, and a frame with 200 jobs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::machines::{MachineProfile, MachineStore, OwnedHoop, PreferredDestination};
use ricuci_app::queue::QueueStore;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    BlockKind, BlockPoint, Command, Document, History, Object, ObjectBody, Shape, StitchKind,
    StitchSpec, Thread, Vec2,
};
use ricuci_formats::Format;

fn machine(id: u64, name: &str, hoop: [f64; 2]) -> MachineProfile {
    MachineProfile {
        id,
        name: name.into(),
        preset: "brother".into(),
        format: Format::Pes,
        hoops: vec![OwnedHoop {
            name: format!("{}x{}", hoop[0], hoop[1]),
            width_mm: hoop[0],
            height_mm: hoop[1],
        }],
        stitches_per_minute: 700.0,
        destination: PreferredDestination::Usb,
    }
}

fn harness(machines: Vec<MachineProfile>) -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.state_mut().machines = MachineStore::session(machines);
    harness.state_mut().queue = QueueStore::session();
    harness.run();
    harness
}

fn open_queue(harness: &mut Harness<'static, RicuciApp>) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness.get_by_label(tr("command.search")).type_text("coda");
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    harness.get_by_label(tr("page.queue"));
}

fn fill(harness: &mut Harness<'static, RicuciApp>, label: &str, text: &str) {
    harness.get_by_label(label).focus();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
    harness.key_press(Key::Backspace);
    harness.run();
    harness.get_by_label(label).type_text(text);
    harness.run();
}

fn click(harness: &mut Harness<'static, RicuciApp>, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

fn block_rect(harness: &Harness<'static, RicuciApp>, design: &str) -> Rect {
    harness
        .get_all_by_label_contains(design)
        .find(|node| {
            node.accesskit_node().role() == Role::Button
                && node
                    .accesskit_node()
                    .label()
                    .is_some_and(|label| label.contains(" pz"))
        })
        .map(|node| node.rect())
        .expect("the lane block of the design")
}

fn add_open_design(harness: &mut Harness<'static, RicuciApp>) {
    let id = harness.state().editor().document().new_ids(1)[0];
    let points: Vec<BlockPoint> = (0..12)
        .map(|i| BlockPoint {
            pos: Vec2::new(i as f64, if i % 2 == 0 { 0.0 } else { 2.0 }),
            kind: BlockKind::Stitch,
        })
        .collect();
    let object = Object {
        id,
        name: "Toppa".into(),
        thread: Some(Thread::rgb(0x00D8_738D)),
        body: ObjectBody::StitchBlock {
            points,
            color_change_at: None,
        },
    };
    harness.state_mut().editor_mut().add_object(object).unwrap();
    harness.run();
}

/// A design with two colour blocks, in sewing order: first `first`, then
/// `last`.
fn two_thread_document(first: u32, last: u32) -> Document {
    let mut doc = Document::new();
    let ids = doc.new_ids(2);
    let block = |id, rgb: u32, y: f64| Object {
        id,
        name: "Filo".into(),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::StitchBlock {
            points: vec![
                BlockPoint {
                    pos: Vec2::new(-10.0, y),
                    kind: BlockKind::Stitch,
                },
                BlockPoint {
                    pos: Vec2::new(10.0, y),
                    kind: BlockKind::Stitch,
                },
                BlockPoint {
                    pos: Vec2::new(10.0, y + 1.0),
                    kind: BlockKind::Stitch,
                },
            ],
            color_change_at: None,
        },
    };
    History::new()
        .execute(
            &mut doc,
            Command::AddObjects {
                index: 0,
                objects: vec![block(ids[0], first, 0.0), block(ids[1], last, 2.0)],
            },
        )
        .unwrap();
    doc
}

fn small_document() -> Document {
    let mut doc = Document::new();
    let ids = doc.new_ids(1);
    let object = Object {
        id: ids[0],
        name: "Fiore".into(),
        thread: Some(Thread::rgb(0x00D8_738D)),
        body: ObjectBody::Shape {
            shape: Shape::rect(Vec2::new(-8.0, -6.0), Vec2::new(8.0, 6.0)),
            stitch: StitchSpec::default_for(StitchKind::Running),
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    };
    History::new()
        .execute(
            &mut doc,
            Command::AddObjects {
                index: 0,
                objects: vec![object],
            },
        )
        .unwrap();
    doc
}

fn kpi_label(caption: &str, value: &str) -> String {
    tr_args(
        "queue.kpi_card_name",
        &[("caption", caption), ("value", value)],
    )
}

#[test]
fn new_order_add_the_open_drawing_and_pieces() {
    let mut harness = harness(vec![machine(1, "Laboratorio", [130.0, 180.0])]);
    add_open_design(&mut harness);
    open_queue(&mut harness);

    click(&mut harness, tr("queue.new_order"));
    fill(&mut harness, tr("queue.order_client"), "Pro Loco");
    fill(&mut harness, tr("queue.order_due"), "2026-12-24");
    click(&mut harness, tr("queue.order_save"));

    let orders = harness.state().queue.orders();
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].client, "Pro Loco");
    assert_eq!(orders[0].due.as_deref(), Some("2026-12-24"));
    let order_card = tr_args(
        "queue.order_card_name",
        &[("client", "Pro Loco"), ("done", "0"), ("total", "0")],
    );
    harness.get_by_label(&order_card);

    click(&mut harness, tr("queue.add_open"));
    let jobs = harness.state().queue.jobs();
    assert_eq!(jobs.len(), 1);
    let job_id = jobs[0].id;
    assert_eq!(jobs[0].pieces, 1);
    assert_eq!(jobs[0].done, 0);
    assert!(harness.state().queue.design(job_id).is_ok());
    harness.get_by_label(tr("queue.done_label"));

    click(&mut harness, tr("queue.done_plus"));
    assert_eq!(harness.state().queue.jobs()[0].done, 1);
    assert!(
        harness
            .get_by_label(tr("queue.done_plus"))
            .accesskit_node()
            .is_disabled()
    );
    click(&mut harness, tr("queue.done_minus"));
    assert_eq!(harness.state().queue.jobs()[0].done, 0);
    click(&mut harness, tr("queue.done_plus"));
    assert_eq!(harness.state().queue.jobs()[0].done, 1);

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("page.queue")).is_none());
    assert!(harness.query_by_label(tr("queue.done_label")).is_none());
}

#[test]
fn changing_the_machine_moves_the_block_to_its_lane() {
    let mut harness = harness(vec![
        machine(1, "Laboratorio", [130.0, 180.0]),
        machine(2, "Negozio", [100.0, 100.0]),
    ]);
    let order = harness
        .state_mut()
        .queue
        .add_order("Pro Loco", None, 0x2F_55_D4)
        .unwrap();
    let job = harness
        .state_mut()
        .queue
        .add_job(order, "Blocco", &small_document(), 4)
        .unwrap();
    harness
        .state_mut()
        .queue
        .set_job_machine(job, None)
        .unwrap();
    harness.run();
    open_queue(&mut harness);

    let before = block_rect(&harness, "Blocco");
    // The unassigned lane is below the two machine lanes.
    let choice_none = tr_args(
        "queue.machine_choice",
        &[("name", tr("queue.machine_none"))],
    );
    click(&mut harness, &choice_none);
    let lab_button = harness.get_by_role_and_label(Role::Button, "Laboratorio");
    lab_button.click();
    harness.run();
    assert_eq!(harness.state().queue.jobs()[0].machine, Some(1));
    let after = block_rect(&harness, "Blocco");
    assert!(
        after.top() < before.top() - 20.0,
        "the block moved up to the machine lane: {before:?} -> {after:?}"
    );
    let choice_lab = tr_args("queue.machine_choice", &[("name", "Laboratorio")]);
    harness.get_by_label(&choice_lab);

    // Moving it to the second machine moves the block one lane down.
    click(&mut harness, &choice_lab);
    let negozio_button = harness.get_by_role_and_label(Role::Button, "Negozio");
    negozio_button.click();
    harness.run();
    assert_eq!(harness.state().queue.jobs()[0].machine, Some(2));
    let second = block_rect(&harness, "Blocco");
    assert!(
        second.top() > after.top() + 20.0,
        "the block moved down to the second machine: {after:?} -> {second:?}"
    );
}

#[test]
fn grouping_by_colour_changes_the_order_and_the_changes() {
    let mut harness = harness(vec![machine(1, "Laboratorio", [130.0, 180.0])]);
    let order = harness
        .state_mut()
        .queue
        .add_order("Pro Loco", None, 0x2F_55_D4)
        .unwrap();
    // Alfa: first red, last green. Beta: first blue, last red.
    // In queue order Alfa then Beta changes thread once (green -> blue);
    // grouped by first thread Beta (blue) comes before Alfa (red) and the
    // red of Beta meets the red of Alfa: no change.
    let alfa = harness
        .state_mut()
        .queue
        .add_job(
            order,
            "Alfa",
            &two_thread_document(0xFF_00_00, 0x00_FF_00),
            4,
        )
        .unwrap();
    let beta = harness
        .state_mut()
        .queue
        .add_job(
            order,
            "Beta",
            &two_thread_document(0x00_00_FF, 0xFF_00_00),
            4,
        )
        .unwrap();
    harness
        .state_mut()
        .queue
        .set_job_machine(alfa, Some(1))
        .unwrap();
    harness
        .state_mut()
        .queue
        .set_job_machine(beta, Some(1))
        .unwrap();
    harness.run();
    open_queue(&mut harness);

    harness.get_by_label(&kpi_label(tr("queue.kpi_changes"), "1"));
    let alfa_before = block_rect(&harness, "Alfa");
    let beta_before = block_rect(&harness, "Beta");
    assert!(
        alfa_before.left() < beta_before.left(),
        "queue order: Alfa before Beta ({alfa_before:?}, {beta_before:?})"
    );

    click(&mut harness, tr("queue.group_color"));
    harness.get_by_label(&kpi_label(tr("queue.kpi_changes"), "0"));
    let alfa_after = block_rect(&harness, "Alfa");
    let beta_after = block_rect(&harness, "Beta");
    assert!(
        beta_after.left() < alfa_after.left(),
        "grouped order: Beta before Alfa ({beta_after:?}, {alfa_after:?})"
    );
    assert!(selected(&harness, tr("queue.group_color")));

    // Turning it off goes back to the queue order and one change.
    click(&mut harness, tr("queue.group_color"));
    harness.get_by_label(&kpi_label(tr("queue.kpi_changes"), "1"));
    let alfa_back = block_rect(&harness, "Alfa");
    let beta_back = block_rect(&harness, "Beta");
    assert!(alfa_back.left() < beta_back.left());
    assert!(!selected(&harness, tr("queue.group_color")));
}

fn selected(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

const RELEASE: bool = cfg!(not(debug_assertions));
/// A still frame, milliseconds.
const STILL_MS: f64 = 16.0;

fn frame_ms(harness: &mut Harness<'static, RicuciApp>) -> [f64; 2] {
    let start = Instant::now();
    harness.step();
    let interface = start.elapsed().as_secs_f64() * 1e3;
    let output = harness.output();
    let (shapes, scale) = (output.shapes.clone(), output.pixels_per_point);
    let start = Instant::now();
    let primitives = harness.ctx.tessellate(shapes, scale);
    let tessellation = start.elapsed().as_secs_f64() * 1e3;
    assert!(!primitives.is_empty());
    [interface, tessellation]
}

#[test]
fn edit_and_delete_an_order_removes_its_jobs() {
    let mut harness = harness(vec![machine(1, "Laboratorio", [130.0, 180.0])]);
    add_open_design(&mut harness);
    open_queue(&mut harness);
    click(&mut harness, tr("queue.new_order"));
    fill(&mut harness, tr("queue.order_client"), "Pro Loco");
    click(&mut harness, tr("queue.order_save"));
    click(&mut harness, tr("queue.add_open"));
    assert_eq!(harness.state().queue.jobs().len(), 1);

    click(&mut harness, tr("queue.edit_order"));
    fill(&mut harness, tr("queue.order_client"), "Bar Centrale");
    click(&mut harness, tr("queue.order_save"));
    assert_eq!(harness.state().queue.orders()[0].client, "Bar Centrale");

    click(&mut harness, tr("queue.delete_order"));
    harness.get_by_label(tr("queue.confirm_delete_order_title"));
    click(&mut harness, tr("queue.delete"));
    assert!(harness.state().queue.orders().is_empty());
    assert!(harness.state().queue.jobs().is_empty());
    harness.get_by_label(tr("queue.no_orders"));
}

#[test]
fn a_machine_too_small_shows_its_warning() {
    let mut harness = harness(vec![machine(1, "Piccola", [10.0, 10.0])]);
    let order = harness
        .state_mut()
        .queue
        .add_order("Pro Loco", None, 0x2F_55_D4)
        .unwrap();
    let job = harness
        .state_mut()
        .queue
        .add_job(order, "Fiore", &small_document(), 1)
        .unwrap();
    harness
        .state_mut()
        .queue
        .set_job_machine(job, Some(1))
        .unwrap();
    harness.run();
    open_queue(&mut harness);
    let warning = tr_args("queue.machine_warning", &[("machine", "Piccola")]);
    harness.get_by_label(&warning);
}

#[test]
fn a_missing_copy_marks_the_job_and_disables_sagoma_and_send() {
    let dir = std::env::temp_dir().join(format!("ricuci-ui-queue-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut store = QueueStore::in_folder(&dir);
    store.ensure_loaded();
    let order = store.add_order("Pro Loco", None, 0x2F_55_D4).unwrap();
    let job = store
        .add_job(order, "Blocco", &small_document(), 2)
        .unwrap();
    store.set_job_machine(job, Some(1)).unwrap();
    assert!(store.has_copy(job));
    std::fs::remove_file(dir.join(format!("{job}.ric"))).unwrap();
    assert!(!store.has_copy(job));

    let mut harness = harness(vec![machine(1, "Laboratorio", [130.0, 180.0])]);
    harness.state_mut().queue = store;
    harness.run();
    open_queue(&mut harness);

    harness.get_by_label(tr("queue.copy_missing"));
    let block = harness
        .get_all_by_label_contains("Blocco")
        .find(|node| node.accesskit_node().role() == Role::Button)
        .expect("the block of the job");
    assert!(
        block
            .accesskit_node()
            .label()
            .is_some_and(|label| label.contains("copia mancante"))
    );
    assert!(
        harness
            .get_by_label(tr("queue.sagoma"))
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        harness
            .get_by_label(tr("queue.send"))
            .accesskit_node()
            .is_disabled()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_page_with_200_jobs_is_drawn_within_a_frame() {
    let mut harness = harness(vec![
        machine(1, "Laboratorio", [130.0, 180.0]),
        machine(2, "Negozio", [100.0, 100.0]),
    ]);
    let order = harness
        .state_mut()
        .queue
        .add_order("Pro Loco", None, 0x2F_55_D4)
        .unwrap();
    let doc = small_document();
    for i in 0..200u64 {
        let design = format!("Ricamo {i}");
        let job = harness
            .state_mut()
            .queue
            .add_job(order, &design, &doc, 5)
            .unwrap();
        let machine_id = if i % 2 == 0 { Some(1) } else { Some(2) };
        harness
            .state_mut()
            .queue
            .set_job_machine(job, machine_id)
            .unwrap();
    }
    harness.run();
    open_queue(&mut harness);
    // The first frame built the page; the next ones reuse it.
    let mut best = [f64::MAX; 2];
    for _ in 0..6 {
        let frame = frame_ms(&mut harness);
        if frame[0] + frame[1] < best[0] + best[1] {
            best = frame;
        }
    }
    println!("queue, 200 jobs, still: {:.1} + {:.1} ms", best[0], best[1]);
    if RELEASE {
        assert!(best[0] + best[1] < STILL_MS, "{best:?}");
    }
    assert!(
        harness
            .get_all_by_label_contains(tr("queue.kpi_left"))
            .next()
            .is_some()
    );
}
