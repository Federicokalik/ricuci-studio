// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the production queue (ADR 0023, point 8, slice Q):
//! opening from the palette and Esc, a new order, adding the open drawing,
//! pieces − and +, changing machine moving the lane block, «Raggruppa per
//! colore» changing order and changes saved, and a frame with 200 jobs; what
//! keeps «Invia» and «Sagoma» off, notes saved once, an archive that does not
//! read, and a frame with 2000 jobs of the longest names.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::machines::{MachineProfile, MachineStore, OwnedHoop, PreferredDestination};
use ricuci_app::queue::{MAX_JOBS, MAX_NAME_BYTES, QueueStore};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    BlockKind, BlockPoint, BuiltinFont, Command, Document, Font, FontLibrary, FontRef, History,
    Object, ObjectBody, Placement, SatinFillParams, Shape, StitchKind, StitchSpec, TextLayout,
    TextObject, TextSpec, TextStitch, Thread, Vec2,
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
        .add_job(order, "Blocco", &small_document(), &FontLibrary::new(), 4)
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
            &FontLibrary::new(),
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
            &FontLibrary::new(),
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
        .add_job(order, "Fiore", &small_document(), &FontLibrary::new(), 1)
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
        .add_job(order, "Blocco", &small_document(), &FontLibrary::new(), 2)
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
            .add_job(order, &design, &doc, &FontLibrary::new(), 5)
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

fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-ui-queue-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A running stitch around a square of `side` mm.
fn square(side: f64) -> Document {
    let mut doc = small_document();
    let ObjectBody::Shape { shape, .. } = &mut doc.objects[0].body else {
        panic!("a shape");
    };
    *shape = Shape::rect(
        Vec2::new(-side / 2.0, -side / 2.0),
        Vec2::new(side / 2.0, side / 2.0),
    );
    doc
}

/// A page with one job, on a machine with one hoop that sends to `folder`.
fn page_with_job(
    doc: &Document,
    fonts: &FontLibrary,
    hoop: [f64; 2],
    folder: &Path,
) -> Harness<'static, RicuciApp> {
    let mut profile = machine(1, "Laboratorio", hoop);
    profile.destination = PreferredDestination::Folder(folder.to_string_lossy().into_owned());
    let mut harness = harness(vec![profile]);
    let queue = &mut harness.state_mut().queue;
    let order = queue.add_order("Pro Loco", None, 0x2F_55_D4).unwrap();
    let job = queue.add_job(order, "Fiore", doc, fonts, 1).unwrap();
    queue.set_job_machine(job, Some(1)).unwrap();
    open_queue(&mut harness);
    harness
}

fn enabled(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    !harness.get_by_label(label).accesskit_node().is_disabled()
}

/// Runs frames until `done`, for the answers of the threads.
fn wait_for(
    harness: &mut Harness<'static, RicuciApp>,
    done: impl Fn(&Harness<'static, RicuciApp>) -> bool,
) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        harness.run();
        if done(harness) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// Long enough for a design that is ready to turn «Invia» on.
fn settle(harness: &mut Harness<'static, RicuciApp>) {
    for _ in 0..60 {
        harness.run();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

#[test]
fn a_job_that_fits_is_sent_as_it_was_frozen() {
    let out = temp_folder("sent");
    let doc = square(80.0);
    let mut harness = page_with_job(&doc, &FontLibrary::new(), [100.0, 100.0], &out);
    assert!(wait_for(&mut harness, |h| enabled(h, tr("queue.send"))));
    assert!(enabled(&harness, tr("queue.sagoma")));
    click(&mut harness, tr("queue.send"));
    assert!(wait_for(&mut harness, |h| !h.state().sender.is_busy()));
    let files = files_in(&out);
    assert_eq!(files.len(), 1, "{files:?}");
    let sent = ricuci_formats::read(Format::Pes, &std::fs::read(&files[0]).unwrap()).unwrap();
    let width = sent.extents().width();
    assert!((width - 800.0).abs() <= 1.0, "{width}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_job_too_big_for_every_hoop_is_not_sent() {
    let out = temp_folder("too-big");
    let doc = square(150.0);
    let mut harness = page_with_job(&doc, &FontLibrary::new(), [100.0, 100.0], &out);
    // «Sagoma» goes on when the design is ready: «Invia» stays off.
    assert!(wait_for(&mut harness, |h| enabled(h, tr("queue.sagoma"))));
    assert!(!enabled(&harness, tr("queue.send")));
    harness.get_by_label(&tr_args(
        "queue.machine_warning",
        &[("machine", "Laboratorio")],
    ));
    click(&mut harness, tr("queue.send"));
    settle(&mut harness);
    assert!(files_in(&out).is_empty());
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn an_empty_design_is_not_sent() {
    let out = temp_folder("empty");
    let doc = Document::new();
    let mut harness = page_with_job(&doc, &FontLibrary::new(), [100.0, 100.0], &out);
    assert!(wait_for(&mut harness, |h| {
        h.query_by_label(tr("send.reason_empty")).is_some()
            || h.query_by_label(tr("send.reason_no_stitches")).is_some()
    }));
    assert!(!enabled(&harness, tr("queue.send")));
    click(&mut harness, tr("queue.send"));
    settle(&mut harness);
    assert!(files_in(&out).is_empty());
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_text_without_its_font_is_not_sent_until_the_font_comes_back() {
    let out = temp_folder("font");
    // Bytes after the tables: a digest no font of this computer has.
    let mut bytes = BuiltinFont::Caveat.bytes().to_vec();
    bytes.extend_from_slice(b"ricuci ui_queue");
    let font = Font::from_bytes(Arc::from(bytes)).unwrap();
    let mut doc = small_document();
    doc.objects[0].body = ObjectBody::Text(TextObject {
        spec: TextSpec {
            text: "Rita".into(),
            font: FontRef::Local {
                family: "Mio".into(),
                digest: font.digest(),
            },
            height_mm: 20.0,
            spacing_mm: 0.0,
            kerning: true,
            layout: TextLayout::Line { curvature: 0.0 },
            tie_letters: true,
        },
        stitch: TextStitch::Satin(SatinFillParams::default()),
        placement: Placement {
            origin: Vec2::ZERO,
            angle_deg: 0.0,
        },
    });
    let mut fonts = FontLibrary::new();
    fonts.add(font.clone());
    let mut harness = page_with_job(&doc, &fonts, [130.0, 180.0], &out);
    assert!(harness.state().queue.jobs()[0].summary.stitches > 0);
    assert!(wait_for(&mut harness, |h| {
        h.query_by_label(tr("queue.reason_stitches")).is_some()
    }));
    assert!(!enabled(&harness, tr("queue.send")));
    assert!(!enabled(&harness, tr("queue.sagoma")));
    click(&mut harness, tr("queue.send"));
    settle(&mut harness);
    assert!(files_in(&out).is_empty());

    harness.state_mut().editor_mut().add_font(font);
    assert!(wait_for(&mut harness, |h| enabled(h, tr("queue.send"))));
    assert!(
        harness
            .query_by_label(tr("queue.reason_stitches"))
            .is_none()
    );
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_copy_changed_under_the_page_is_not_sent() {
    let (dir, out) = (temp_folder("changed"), temp_folder("changed-out"));
    let mut profile = machine(1, "Laboratorio", [130.0, 180.0]);
    profile.destination = PreferredDestination::Folder(out.to_string_lossy().into_owned());
    let mut harness = harness(vec![profile]);
    let mut store = QueueStore::in_folder(&dir);
    let fonts = FontLibrary::new();
    let order = store.add_order("Pro Loco", None, 0).unwrap();
    let job = store
        .add_job(order, "Fiore", &small_document(), &fonts, 1)
        .unwrap();
    store.set_job_machine(job, Some(1)).unwrap();
    let other = store
        .add_job(order, "Altro", &square(50.0), &fonts, 1)
        .unwrap();
    harness.state_mut().queue = store;
    open_queue(&mut harness);
    assert!(wait_for(&mut harness, |h| enabled(h, tr("queue.send"))));

    std::fs::copy(
        dir.join(format!("{other}.ric")),
        dir.join(format!("{job}.ric")),
    )
    .unwrap();
    click(&mut harness, tr("queue.send"));
    settle(&mut harness);
    assert!(files_in(&out).is_empty());
    assert!(!enabled(&harness, tr("queue.send")));
    assert!(!enabled(&harness, tr("queue.sagoma")));
    for folder in [dir, out] {
        let _ = std::fs::remove_dir_all(&folder);
    }
}

#[test]
fn notes_are_saved_after_a_pause_or_when_the_field_is_left() {
    let out = temp_folder("notes");
    let mut harness = page_with_job(&small_document(), &FontLibrary::new(), [100.0, 100.0], &out);
    let notes = |h: &Harness<'static, RicuciApp>| h.state().queue.jobs()[0].notes.clone();
    let revision = harness.state().queue.revision();
    let field = tr("queue.notes_label");
    harness
        .get_by_role_and_label(Role::MultilineTextInput, field)
        .focus();
    harness.run();
    for key in ["f", "i", "l", "o"] {
        harness
            .get_by_role_and_label(Role::MultilineTextInput, field)
            .type_text(key);
        harness.step();
    }
    assert_eq!(notes(&harness), "", "not at every key");
    assert_eq!(harness.state().queue.revision(), revision);
    // More than a second of frames.
    for _ in 0..90 {
        harness.step();
    }
    assert_eq!(notes(&harness), "filo");
    assert_eq!(harness.state().queue.revision(), revision + 1, "one save");

    harness
        .get_by_role_and_label(Role::MultilineTextInput, field)
        .type_text(" blu");
    harness.step();
    harness.key_press(Key::Escape);
    harness.run();
    assert_eq!(notes(&harness), "filo blu");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn an_archive_that_does_not_read_offers_to_try_again() {
    let dir = temp_folder("unreadable");
    std::fs::create_dir(dir.join("queue.json")).unwrap();
    let mut harness = harness(vec![machine(1, "Laboratorio", [130.0, 180.0])]);
    harness.state_mut().queue = QueueStore::in_folder(&dir);
    open_queue(&mut harness);
    harness.get_by_label(tr("queue.unreadable"));
    assert!(!enabled(&harness, tr("queue.new_order")));
    std::fs::remove_dir(dir.join("queue.json")).unwrap();
    click(&mut harness, tr("queue.retry"));
    assert!(enabled(&harness, tr("queue.new_order")));
    harness.get_by_label(tr("queue.no_orders"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_change_of_another_window_is_told_and_shown() {
    let dir = temp_folder("window");
    let mut harness = harness(vec![machine(1, "Laboratorio", [130.0, 180.0])]);
    harness.state_mut().queue = QueueStore::in_folder(&dir);
    open_queue(&mut harness);
    let mut other = QueueStore::in_folder(&dir);
    other.add_order("Pro Loco", None, 0).unwrap();

    click(&mut harness, tr("queue.new_order"));
    fill(&mut harness, tr("queue.order_client"), "Bar");
    click(&mut harness, tr("queue.order_save"));
    assert!(
        harness
            .query_all_by_label_contains(tr("queue.error_changed"))
            .next()
            .is_some()
    );
    let clients = |h: &Harness<'static, RicuciApp>| {
        let orders = h.state().queue.orders().iter();
        orders.map(|o| o.client.clone()).collect::<Vec<_>>()
    };
    assert_eq!(clients(&harness), ["Pro Loco"]);
    // The form is still there with its text: once more and it is saved.
    click(&mut harness, tr("queue.order_save"));
    assert_eq!(clients(&harness), ["Pro Loco", "Bar"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_page_with_2000_jobs_of_the_longest_names_is_drawn_within_a_frame() {
    let dir = temp_folder("many");
    let name = |n: usize| {
        let mut name = format!("{n} ");
        name.extend(std::iter::repeat_n('W', MAX_NAME_BYTES - name.len()));
        name
    };
    let hash = "0".repeat(64);
    let orders: Vec<String> = (1..=500)
        .map(|n| format!(r#"{{"id":{n},"client":"{}","color":255}}"#, name(n)))
        .collect();
    let jobs: Vec<String> = (1..=MAX_JOBS)
        .map(|n| {
            format!(
                r#"{{"id":{n},"order":{},"design":"{}","pieces":5,"done":0,"machine":{},"notes":"","copy_sha256":"{hash}","summary":{{"size_mm":[10.0,10.0],"stitches":9,"threads":[{{"rgb":255}}],"piece_s":1.0}}}}"#,
                // Half of the jobs on one order: its caption names three.
                if n % 2 == 0 { 1 } else { n % 500 + 1 },
                name(n),
                n % 3 + 1
            )
        })
        .collect();
    let text = format!(
        r#"{{"next_order":501,"next_job":2001,"orders":[{}],"jobs":[{}]}}"#,
        orders.join(","),
        jobs.join(",")
    );
    std::fs::write(dir.join("queue.json"), text).unwrap();
    let mut harness = harness(vec![
        machine(1, "Laboratorio", [130.0, 180.0]),
        machine(2, "Negozio", [100.0, 100.0]),
    ]);
    harness.state_mut().queue = QueueStore::in_folder(&dir);
    open_queue(&mut harness);
    assert_eq!(harness.state().queue.jobs().len(), MAX_JOBS);
    let mut best = [f64::MAX; 2];
    for _ in 0..6 {
        let frame = frame_ms(&mut harness);
        if frame[0] + frame[1] < best[0] + best[1] {
            best = frame;
        }
    }
    let output = harness.output();
    let primitives = harness
        .ctx
        .tessellate(output.shapes.clone(), output.pixels_per_point);
    let vertices: usize = primitives
        .iter()
        .map(|p| match &p.primitive {
            egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
            _ => 0,
        })
        .sum();
    println!(
        "queue, 2000 jobs, still: {:.1} + {:.1} ms, {vertices} vertices",
        best[0], best[1]
    );
    assert!(vertices < 200_000, "{vertices}");
    if RELEASE {
        assert!(best[0] + best[1] < STILL_MS, "{best:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
