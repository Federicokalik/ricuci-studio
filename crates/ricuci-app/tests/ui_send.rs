// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of «Invia alla macchina» (P8, ADR 0023): the machine
//! invitation, adding/editing/deleting a machine, compatibility actions,
//! shrinking and undo, imported blocks, folder sends with replacement,
//! divided files, work sheet PDF and the frame time with cached checks.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::files;
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::machines::{MachineProfile, MachineStore, OwnedHoop, PreferredDestination};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::split::SplitOptions;
use ricuci_doc::{
    BlockKind, BlockPoint, Command, CommandKind, FillParams, Object, ObjectBody, Shape, StitchSpec,
    Thread, Vec2,
};
use ricuci_formats::Format;

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(40)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.state_mut().machines = MachineStore::session(Vec::new());
    harness.run();
    harness
}

fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-ui-send-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn brother_machine(destination: PreferredDestination) -> MachineProfile {
    MachineProfile {
        id: 1,
        name: "Laboratorio".into(),
        preset: "brother".into(),
        format: Format::Pes,
        hoops: vec![OwnedHoop {
            name: "130x180".into(),
            width_mm: 130.0,
            height_mm: 180.0,
        }],
        stitches_per_minute: 700.0,
        destination,
    }
}

fn install_machine(harness: &mut Harness<'static, RicuciApp>, machine: MachineProfile) {
    harness.state_mut().machines = MachineStore::session(vec![machine]);
    harness.run();
}

fn add_rect(
    harness: &mut Harness<'static, RicuciApp>,
    min: Vec2,
    max: Vec2,
) -> ricuci_doc::ObjectId {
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
                    stitch: StitchSpec::Fill(FillParams::default()),
                    contours: Vec::new(),
                    knockouts: Vec::new(),
                },
            }],
        })
        .unwrap();
    harness.state_mut().editor_mut().refresh();
    harness.run();
    id
}

fn zigzag(width: f64, height: f64, points: usize) -> Vec<BlockPoint> {
    (0..points)
        .map(|i| {
            let t = if points <= 1 {
                0.5
            } else {
                i as f64 / (points - 1) as f64
            };
            let x = -width / 2.0 + width * t;
            let y = if i % 2 == 0 {
                height / 2.0
            } else {
                -height / 2.0
            };
            BlockPoint {
                pos: Vec2::new(x, y),
                kind: BlockKind::Stitch,
            }
        })
        .collect()
}

fn add_block(harness: &mut Harness<'static, RicuciApp>, width: f64, height: f64, points: usize) {
    let editor = harness.state_mut().editor_mut();
    let id = editor.document().new_ids(1)[0];
    let index = editor.document().objects.len();
    editor
        .execute(Command::AddObjects {
            index,
            objects: vec![Object {
                id,
                name: "Fascia".into(),
                thread: Some(Thread::rgb(0x00D8_738D)),
                body: ObjectBody::StitchBlock {
                    points: zigzag(width, height, points),
                    color_change_at: None,
                },
            }],
        })
        .unwrap();
    harness.state_mut().editor_mut().refresh();
    harness.run();
}

fn open_send(harness: &mut Harness<'static, RicuciApp>) {
    harness.run();
    let button = harness.get_by_label(tr("header.send"));
    assert!(
        !button.accesskit_node().is_disabled(),
        "send button enabled"
    );
    button.click();
    harness.run();
    harness.get_by_label(tr("page.send"));
}

fn hoop_size(width: f64, height: f64) -> String {
    tr_args(
        "machines.hoop_size",
        &[
            ("width", &ricuci_app::format::length(width)),
            ("height", &ricuci_app::format::length(height)),
        ],
    )
}

fn add_machine_through_panel(
    harness: &mut Harness<'static, RicuciApp>,
    name: &str,
    hoop_width: f64,
    hoop_height: f64,
) {
    harness.get_by_label(tr("machines.add")).click();
    harness.run();
    harness.get_by_label(tr("machines.form_title_add"));
    harness.get_by_label(tr("machines.field_name")).focus();
    harness.run();
    harness
        .get_by_label(tr("machines.field_name"))
        .type_text(name);
    harness.run();
    let size = hoop_size(hoop_width, hoop_height);
    let label = tr_args("machines.hoop_checkbox", &[("size", &size)]);
    harness.get_by_label(&label).click();
    harness.run();
    harness.get_by_label(tr("machines.save")).click();
    harness.run();
    harness.run();
}

/// Clicks the button `label` once it is enabled: the page may still be
/// working out the files right after a send.
fn click_when_enabled(harness: &mut Harness<'static, RicuciApp>, label: &str) {
    let start = Instant::now();
    loop {
        harness.step();
        if harness
            .query_by_label(label)
            .is_some_and(|node| !node.accesskit_node().is_disabled())
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "button «{label}» stayed disabled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.get_by_label(label).click();
}

fn wait_for_label(harness: &mut Harness<'static, RicuciApp>, label: &str) {
    let start = Instant::now();
    loop {
        // While the sender works the page keeps animating its progress, so
        // `run()` would not settle; step one frame at a time instead.
        harness.step();
        if harness.query_by_label(label).is_some() {
            return;
        }
        if start.elapsed() >= Duration::from_secs(20) {
            // What the page shows, for a failure on another system (CI).
            let seen: Vec<String> = harness
                .query_all_by_label_contains("")
                .filter_map(|node| node.accesskit_node().label())
                .map(|label| label.to_string())
                .collect();
            panic!("label «{label}» did not appear; on the page: {seen:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn extents_of(harness: &Harness<'static, RicuciApp>) -> (f64, f64) {
    let extents = harness.state().editor().output().design.extents();
    (extents.width() / 10.0, extents.height() / 10.0)
}

#[test]
fn without_machines_the_page_invites_to_add_one_and_wifi_is_off() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-20.0, -10.0), Vec2::new(20.0, 10.0));
    open_send(&mut harness);

    harness.get_by_label(tr("machines.empty"));
    harness.get_by_label(tr("machines.add"));
    harness.get_by_label(tr("send.no_machine"));
    harness.get_by_label(tr("send.wifi_reason"));
    let wifi = harness.get_by_label(tr("send.conn_wifi"));
    assert!(wifi.accesskit_node().is_disabled(), "Wi-Fi is off");

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("page.back")).is_none());
}

#[test]
fn the_desktop_offers_no_download_for_a_machine() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-20.0, -10.0), Vec2::new(20.0, 10.0));
    open_send(&mut harness);
    harness.get_by_label(tr("machines.add")).click();
    harness.run();
    harness.get_by_label(tr("machines.dest_usb_option"));
    harness.get_by_label(tr("machines.dest_folder_option"));
    assert!(
        harness
            .query_by_label(tr("machines.dest_download_option"))
            .is_none(),
        "only the browser downloads"
    );
}

#[test]
fn a_brother_machine_is_added_edited_and_deleted_from_the_panel() {
    let mut harness = harness();
    add_rect(&mut harness, Vec2::new(-20.0, -10.0), Vec2::new(20.0, 10.0));
    open_send(&mut harness);

    add_machine_through_panel(&mut harness, "Laboratorio", 130.0, 180.0);
    let machine = harness.state().machines.current().cloned().unwrap();
    assert_eq!(machine.name, "Laboratorio");
    assert_eq!(machine.preset, "brother");
    assert_eq!(machine.format, Format::Pes);
    assert_eq!(machine.hoops.len(), 1);
    assert!(
        (machine.hoops[0].width_mm - 130.0).abs() < 1e-9
            && (machine.hoops[0].height_mm - 180.0).abs() < 1e-9
    );
    harness.get_by_label("Laboratorio");

    // Edit the name and save.
    harness.get_by_label(tr("machines.edit")).click();
    harness.run();
    harness.get_by_label(tr("machines.form_title_edit"));
    let field = harness.get_by_label(tr("machines.field_name"));
    field.click();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
    harness
        .get_by_label(tr("machines.field_name"))
        .type_text("Studio");
    harness.run();
    harness.get_by_label(tr("machines.save")).click();
    harness.run();
    harness.run();
    assert_eq!(
        harness.state().machines.current().map(|m| m.name.as_str()),
        Some("Studio")
    );

    // Delete with confirmation: Annulla keeps it.
    harness.get_by_label(tr("machines.delete")).click();
    harness.run();
    harness.get_by_label(&tr_args("machines.delete_title", &[("name", "Studio")]));
    harness.get_by_label(tr("machines.delete_cancel")).click();
    harness.run();
    assert_eq!(harness.state().machines.machines().len(), 1);

    // Conferma removes it and the invitation comes back.
    harness.get_by_label(tr("machines.delete")).click();
    harness.run();
    harness.get_by_label(tr("machines.delete_confirm")).click();
    harness.run();
    harness.run();
    assert!(harness.state().machines.machines().is_empty());
    harness.get_by_label(tr("machines.empty"));
}

#[test]
fn format_chips_dst_note_colors_and_work_sheet() {
    let mut harness = harness();
    install_machine(&mut harness, brother_machine(PreferredDestination::Usb));
    add_rect(&mut harness, Vec2::new(-30.0, -20.0), Vec2::new(30.0, 20.0));
    open_send(&mut harness);

    harness.get_by_label("PES");
    harness.get_by_label(tr("send.fmt_with_colors"));
    harness.get_by_label("DST").click();
    harness.run();
    assert_eq!(
        harness.state().machines.current().map(|m| m.format),
        Some(Format::Dst)
    );
    harness.get_by_label(tr("send.fmt_no_colors"));
    harness.get_by_label(tr("send.check_colors_lost"));

    // Optional work sheet PDF becomes one more file.
    harness.get_by_label(tr("send.add_sheet")).click();
    harness.run();
    harness.run();
    let sheet_name = "Senza titolo-scheda.pdf";
    harness.get_by_label(sheet_name);

    // Back to PES.
    harness.get_by_label("PES").click();
    harness.run();
    assert_eq!(
        harness.state().machines.current().map(|m| m.format),
        Some(Format::Pes)
    );
    harness.get_by_label(tr("send.fmt_with_colors"));
}

#[test]
fn a_too_big_design_offers_shrink_and_divide_and_undo_restores_it() {
    let mut harness = harness();
    install_machine(&mut harness, brother_machine(PreferredDestination::Usb));
    add_rect(
        &mut harness,
        Vec2::new(-125.0, -80.0),
        Vec2::new(125.0, 80.0),
    );
    open_send(&mut harness);

    let (width, height) = extents_of(&harness);
    assert!(
        (width - 250.0).abs() < 1.0 && (height - 160.0).abs() < 1.0,
        "{width} x {height}"
    );
    let shrink = harness.get_by_label_contains("Riduci al ");
    assert!(!shrink.accesskit_node().is_disabled(), "shrink enabled");
    let divide = harness.get_by_label(tr("send.divide"));
    assert!(!divide.accesskit_node().is_disabled(), "divide enabled");
    let bad = harness.get_by_label(tr("send.badge_not_fit"));
    assert_eq!(
        bad.accesskit_node().value().as_deref(),
        Some(tr("send.badge_not_fit"))
    );

    // Click «Riduci al N %»: one scale step and the action disappears.
    harness.get_by_label_contains("Riduci al ").click();
    harness.run();
    harness.run();
    let (new_width, new_height) = extents_of(&harness);
    assert!(new_width <= 130.5, "{new_width}");
    assert!(new_height <= 180.5, "{new_height}");
    assert_eq!(
        harness.state().editor().undo_kind(),
        Some(CommandKind::Scale)
    );
    assert!(harness.query_by_label_contains("Riduci al ").is_none());

    // Undo brings the design back; the action returns.
    harness.state_mut().editor_mut().undo();
    harness.state_mut().editor_mut().refresh();
    harness.run();
    let (back_width, back_height) = extents_of(&harness);
    assert!((back_width - width).abs() < 0.1, "{back_width} vs {width}");
    assert!(
        (back_height - height).abs() < 0.1,
        "{back_height} vs {height}"
    );
    harness.get_by_label_contains("Riduci al ");

    // «Dividi su più telai» opens the division page with this hoop.
    harness.get_by_label(tr("send.divide")).click();
    harness.run();
    harness.get_by_label(tr("page.multi_hoop"));
    assert_eq!(
        harness
            .state()
            .split
            .as_ref()
            .map(|options| options.hoop_mm),
        Some([130.0, 180.0])
    );
}

#[test]
fn an_imported_stitch_block_disables_shrink_with_the_reason() {
    let mut harness = harness();
    install_machine(&mut harness, brother_machine(PreferredDestination::Usb));
    add_block(&mut harness, 250.0, 160.0, 120);
    open_send(&mut harness);

    let shrink = harness.get_by_label_contains("Riduci al ");
    assert!(
        shrink.accesskit_node().is_disabled(),
        "shrink is off with an imported block"
    );
    harness.get_by_label(tr("send.shrink_blocked_blocks"));
    let divide = harness.get_by_label(tr("send.divide"));
    assert!(!divide.accesskit_node().is_disabled());
}

#[test]
fn sending_to_a_folder_writes_a_pes_and_asks_before_replacing() {
    let dir = temp_folder("folder-send");
    let mut harness = harness();
    install_machine(
        &mut harness,
        brother_machine(PreferredDestination::Folder(
            dir.to_string_lossy().into_owned(),
        )),
    );
    add_rect(&mut harness, Vec2::new(-30.0, -20.0), Vec2::new(30.0, 20.0));
    open_send(&mut harness);

    let dest_label = tr_args("send.dest_folder", &[("path", &dir.to_string_lossy())]);
    harness.get_by_label(&dest_label);
    let send_label = tr("send.action_folder");
    harness.get_by_label(send_label);
    click_when_enabled(&mut harness, send_label);
    wait_for_label(&mut harness, tr("send.done_folder"));

    let name = files::proposed_file_name(harness.state().document_name(), Format::Pes);
    let path = dir.join(&name);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(ricuci_formats::detect(&bytes), Some(Format::Pes));
    assert!(harness.query_all_by_label(&name).count() >= 1);

    // Put something else under the same name: the next send asks first.
    std::fs::write(&path, b"vecchio").unwrap();
    click_when_enabled(&mut harness, send_label);
    wait_for_label(&mut harness, tr("send.exists_title"));
    harness.get_by_label(tr("send.replace"));
    harness.get_by_label(tr("send.cancel"));
    assert_eq!(std::fs::read(&path).unwrap(), b"vecchio");
    harness.get_by_label(tr("send.replace")).click();
    wait_for_label(&mut harness, tr("send.done_folder"));
    let replaced = std::fs::read(&path).unwrap();
    assert_ne!(replaced, b"vecchio");
    assert_eq!(ricuci_formats::detect(&replaced), Some(Format::Pes));

    // Annulla leaves the existing file alone and closes the window.
    std::fs::write(&path, b"ancora").unwrap();
    click_when_enabled(&mut harness, send_label);
    wait_for_label(&mut harness, tr("send.exists_title"));
    harness.get_by_label(tr("send.cancel")).click();
    harness.run();
    assert!(harness.query_by_label(tr("send.exists_title")).is_none());
    assert_eq!(std::fs::read(&path).unwrap(), b"ancora");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_divided_design_sends_one_file_per_part() {
    let dir = temp_folder("split-send");
    let mut harness = harness();
    install_machine(
        &mut harness,
        brother_machine(PreferredDestination::Folder(
            dir.to_string_lossy().into_owned(),
        )),
    );
    add_block(&mut harness, 250.0, 160.0, 240);
    harness.state_mut().split = Some(SplitOptions {
        hoop_mm: [130.0, 180.0],
        ..SplitOptions::default()
    });
    harness.run();
    open_send(&mut harness);

    let doc = harness.state().document_name().to_owned();
    let part1 = files::proposed_file_name(
        &tr_args("send.part_file_name", &[("name", &doc), ("n", "1")]),
        Format::Pes,
    );
    let part2 = files::proposed_file_name(
        &tr_args("send.part_file_name", &[("name", &doc), ("n", "2")]),
        Format::Pes,
    );
    harness.get_by_label(&part1);
    harness.get_by_label(&part2);
    // The whole design is outside the hoop of the document, but every part
    // fits its own: the check of the sent files does not count it.
    let issues = harness.state().editor().issues();
    assert!(
        issues
            .iter()
            .any(|i| matches!(i.detail, ricuci_doc::check::Detail::OutsideHoop { .. })),
        "the editor still sees the whole design outside the hoop"
    );
    let sent = issues
        .iter()
        .filter(|i| !matches!(i.detail, ricuci_doc::check::Detail::OutsideHoop { .. }))
        .count();
    let badge = if sent == 0 {
        tr("check.ready").to_owned()
    } else {
        ricuci_app::panels::check::count_text(sent)
    };
    harness.get_by_label(&badge);
    harness.get_by_label(tr("send.action_folder")).click();
    wait_for_label(&mut harness, tr("send.done_folder"));

    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut expected = vec![part1.clone(), part2.clone()];
    expected.sort();
    assert_eq!(names, expected);
    for name in &names {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(ricuci_formats::detect(&bytes), Some(Format::Pes), "{name}");
        assert!(!bytes.is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_optional_work_sheet_is_sent_as_a_pdf() {
    let dir = temp_folder("sheet-send");
    let mut harness = harness();
    install_machine(
        &mut harness,
        brother_machine(PreferredDestination::Folder(
            dir.to_string_lossy().into_owned(),
        )),
    );
    add_rect(&mut harness, Vec2::new(-30.0, -20.0), Vec2::new(30.0, 20.0));
    open_send(&mut harness);
    harness.get_by_label(tr("send.add_sheet")).click();
    harness.run();
    harness.run();
    let sheet_name = tr_args("send.sheet_file_name", &[("name", "Senza titolo")]);
    harness.get_by_label(&sheet_name);
    harness.get_by_label(tr("send.action_folder")).click();
    wait_for_label(&mut harness, tr("send.done_folder"));

    let pdf = std::fs::read(dir.join(&sheet_name)).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    let machine_name = files::proposed_file_name("Senza titolo", Format::Pes);
    assert!(dir.join(machine_name).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_long_non_latin_name_keeps_the_part_suffix_and_unique_file_names() {
    let dir = temp_folder("long-parts");
    let mut harness = harness();
    install_machine(
        &mut harness,
        brother_machine(PreferredDestination::Folder(
            dir.to_string_lossy().into_owned(),
        )),
    );
    add_block(&mut harness, 250.0, 160.0, 240);
    let bytes = ricuci_doc::native::save(
        harness.state().editor().document(),
        &ricuci_doc::native::SaveMeta {
            saved_at: "2026-12-23T12:00:00Z".into(),
            app: "test".into(),
        },
    )
    .unwrap();
    // 200 characters (U+2014 em dashes, 3 bytes each): truncation must stay on
    // a character boundary.
    let long_name = "—".repeat(200);
    harness
        .state_mut()
        .open_bytes(&format!("{long_name}.ric"), &bytes)
        .unwrap();
    harness.run();
    harness.state_mut().split = Some(SplitOptions {
        hoop_mm: [130.0, 180.0],
        ..SplitOptions::default()
    });
    harness.run();
    open_send(&mut harness);
    harness.get_by_label(tr("send.action_folder")).click();
    wait_for_label(&mut harness, tr("send.done_folder"));

    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_ne!(names[0], names[1]);
    for name in &names {
        assert!(name.len() <= 200, "{} bytes: {name}", name.len());
        assert!(name.contains(" parte "), "{name}");
        assert!(name.ends_with(".pes"), "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Milliseconds of one frame: the interface and its tessellation.
fn frame_ms(harness: &mut Harness<'static, RicuciApp>) -> [f64; 2] {
    let start = Instant::now();
    harness.step();
    let interface = start.elapsed().as_secs_f64() * 1e3;
    let output = harness.output();
    let (shapes, scale) = (output.shapes.clone(), output.pixels_per_point);
    let start = Instant::now();
    let primitives = harness.ctx.tessellate(shapes, scale);
    assert!(!primitives.is_empty());
    [interface, start.elapsed().as_secs_f64() * 1e3]
}

/// The compatibility is cached: once the page is open, frames stay under
/// 16 ms in release even with 50 000 stitches.
#[test]
fn a_heavy_design_draws_within_a_frame_with_cached_compatibility() {
    let release = cfg!(not(debug_assertions));
    let mut harness = harness();
    install_machine(&mut harness, brother_machine(PreferredDestination::Usb));
    let points = if release { 50_000 } else { 2_000 };
    add_block(&mut harness, 60.0, 50.0, points);
    let start = Instant::now();
    open_send(&mut harness);
    println!("opened in {:.0} ms", start.elapsed().as_secs_f64() * 1e3);

    let mut worst = 0.0_f64;
    for _ in 0..8 {
        let frame = frame_ms(&mut harness);
        let total = frame[0] + frame[1];
        println!("frame: {:.1} + {:.1} ms", frame[0], frame[1]);
        if total > worst {
            worst = total;
        }
        if release {
            assert!(total < 16.0, "{frame:?}");
        }
    }
    println!("worst frame: {worst:.1} ms");
    if release {
        assert!(worst < 16.0, "{worst:.1} ms");
    }
}
