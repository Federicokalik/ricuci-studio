// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of «Dividi su più telai» (P8, ADR 0022): opening from G
//! and from the bar, hoop, orientation and overlap changing the parts, the
//! options, the send buttons and the work sheet, Esc, the empty design and the
//! frames of a heavy design while the overlap slider is dragged.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::time::Instant;

use eframe::egui::{self, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::machines::MachineStore;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::split::{self, Assignment, SplitOptions};
use ricuci_doc::{
    BlockKind, BlockPoint, Command, Document, HoopSize, Object, ObjectBody, StitchCache, Thread,
    Vec2,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.state_mut().machines = MachineStore::session(Vec::new());
    harness.run();
    harness
}

fn open_with_key(harness: &mut Harness<'static, RicuciApp>) {
    harness.run();
    harness.key_press(Key::G);
    harness.run();
    harness.run();
    harness.get_by_label(tr("page.multi_hoop"));
}

fn open_from_link(harness: &mut Harness<'static, RicuciApp>) {
    let link = tr_args("link.multi_hoop_tooltip", &[("key", "G")]);
    harness.get_by_label(&link).click();
    harness.run();
    harness.get_by_label(tr("page.multi_hoop"));
}

fn machine_harness() -> Harness<'static, RicuciApp> {
    use ricuci_app::machines::{MachineProfile, OwnedHoop, PreferredDestination};
    let mut harness = harness();
    harness.state_mut().machines = MachineStore::session(vec![MachineProfile {
        id: 1,
        name: "Laboratorio".into(),
        preset: "brother".into(),
        format: ricuci_formats::Format::Pes,
        hoops: vec![
            OwnedHoop {
                name: "Piccolo".into(),
                width_mm: 130.0,
                height_mm: 180.0,
            },
            OwnedHoop {
                name: "Grande".into(),
                width_mm: 180.0,
                height_mm: 300.0,
            },
        ],
        stitches_per_minute: 700.0,
        destination: PreferredDestination::Usb,
    }]);
    harness.run();
    harness
}

fn selected(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn set_hoop(harness: &mut Harness<'static, RicuciApp>, width_mm: f64, height_mm: f64, name: &str) {
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::SetHoop {
            hoop: HoopSize {
                width_mm,
                height_mm,
                name: Some(name.to_owned()),
                declared: true,
            },
        })
        .unwrap();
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

fn add_band(harness: &mut Harness<'static, RicuciApp>, width: f64, height: f64, points: usize) {
    let id = harness.state().editor().document().new_ids(1)[0];
    let object = Object {
        id,
        name: "Fascia".into(),
        thread: Some(Thread::rgb(0x00D8_738D)),
        body: ObjectBody::StitchBlock {
            points: zigzag(width, height, points),
            color_change_at: None,
        },
    };
    harness.state_mut().editor_mut().add_object(object).unwrap();
}

fn parts_of(doc: &Document, options: &SplitOptions) -> usize {
    let mut cache = StitchCache::new();
    let layout = split::layout(doc, &mut cache, options).unwrap();
    let mut cells = BTreeSet::new();
    for (_, assignment) in &layout.assignment {
        match assignment {
            Assignment::Whole(cell) => {
                cells.insert(*cell);
            }
            Assignment::Letters(list) | Assignment::Cut(list) => {
                cells.extend(list.iter().copied());
            }
            Assignment::Left => {}
        }
    }
    cells.len()
}

fn send_text(part_count: usize) -> String {
    if part_count == 1 {
        tr("multi_hoop.send_one").to_owned()
    } else {
        tr_args(
            "multi_hoop.send_many",
            &[("n", &ricuci_app::format::count(part_count))],
        )
    }
}

fn footer_send_text(part_count: usize) -> String {
    if part_count == 1 {
        tr("multi_hoop.footer_send_one").to_owned()
    } else {
        tr_args(
            "multi_hoop.footer_send_many",
            &[("n", &ricuci_app::format::count(part_count))],
        )
    }
}

fn hoop_label(title: &str, width_mm: f64, height_mm: f64, part_count: usize) -> String {
    let size = tr_args(
        "multi_hoop.hoop_size",
        &[
            ("width", &ricuci_app::format::length(width_mm)),
            ("height", &ricuci_app::format::length(height_mm)),
        ],
    );
    let parts = if part_count == 1 {
        tr("multi_hoop.hoop_parts_one").to_owned()
    } else {
        tr_args(
            "multi_hoop.hoop_parts_many",
            &[("n", &ricuci_app::format::count(part_count))],
        )
    };
    tr_args(
        "multi_hoop.hoop_row",
        &[("name", title), ("size", &size), ("parts", &parts)],
    )
}

#[test]
fn key_g_and_the_link_open_the_page() {
    let mut harness = harness();
    add_band(&mut harness, 250.0, 160.0, 120);
    harness.run();
    open_with_key(&mut harness);

    for label in [
        tr("multi_hoop.section_hoop"),
        tr("multi_hoop.section_orientation"),
        tr("multi_hoop.orient_auto"),
        tr("multi_hoop.orient_horizontal"),
        tr("multi_hoop.orient_vertical"),
        tr("multi_hoop.section_overlap"),
        tr("multi_hoop.opt_smart"),
        tr("multi_hoop.opt_marks"),
        tr("multi_hoop.opt_basting"),
        tr("multi_hoop.order_title"),
        tr("multi_hoop.work_sheet"),
    ] {
        harness.get_by_label(label);
    }
    assert!(selected(&harness, tr("multi_hoop.orient_auto")));
    assert!(selected(&harness, tr("multi_hoop.opt_smart")));
    assert!(selected(&harness, tr("multi_hoop.opt_marks")));
    assert!(!selected(&harness, tr("multi_hoop.opt_basting")));

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("page.back")).is_none());

    open_from_link(&mut harness);
}

#[test]
fn hoop_orientation_and_overlap_change_the_parts() {
    let mut harness = machine_harness();
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    add_band(&mut harness, 250.0, 160.0, 240);
    harness.run();
    open_with_key(&mut harness);

    let base = SplitOptions {
        hoop_mm: [130.0, 180.0],
        ..SplitOptions::default()
    };
    let doc = harness.state().editor().document();
    let initial = parts_of(doc, &base);
    assert_eq!(initial, 2);
    harness.get_by_label(&send_text(initial));
    assert_eq!(
        harness.query_all_by_label_contains("Parte 1 ·").count(),
        1,
        "the hooping order lists the parts"
    );
    assert!(
        harness
            .get_by_label_contains("Parte 1 ·")
            .accesskit_node()
            .label()
            .unwrap_or_default()
            .contains(tr("multi_hoop.how_first_marks"))
    );

    // A larger hoop: the design enters it, one part, and the page says so.
    let big = SplitOptions {
        hoop_mm: [180.0, 300.0],
        ..base.clone()
    };
    let big_parts = parts_of(doc, &big);
    assert_eq!(big_parts, 1);
    harness
        .get_by_label(&hoop_label("Grande", 180.0, 300.0, big_parts))
        .click();
    harness.run();
    harness.get_by_label(&send_text(1));
    harness.get_by_label(tr("multi_hoop.fits_message"));
    harness.get_by_label(tr("multi_hoop.fits_back_name"));

    // Back to the smaller hoop.
    harness
        .get_by_label(&hoop_label("Piccolo", 130.0, 180.0, initial))
        .click();
    harness.run();
    harness.get_by_label(&send_text(initial));

    // Horizontal and vertical orientation.
    harness
        .get_by_label(tr("multi_hoop.orient_horizontal"))
        .click();
    harness.run();
    let horizontal = SplitOptions {
        orientation: split::Orientation::Horizontal,
        ..base.clone()
    };
    let horizontal_parts = parts_of(harness.state().editor().document(), &horizontal);
    assert_ne!(horizontal_parts, initial);
    harness.get_by_label(&send_text(horizontal_parts));
    assert!(selected(&harness, tr("multi_hoop.orient_horizontal")));

    harness
        .get_by_label(tr("multi_hoop.orient_vertical"))
        .click();
    harness.run();
    let vertical = SplitOptions {
        orientation: split::Orientation::Vertical,
        ..base.clone()
    };
    let vertical_parts = parts_of(harness.state().editor().document(), &vertical);
    harness.get_by_label(&send_text(vertical_parts));
    assert!(selected(&harness, tr("multi_hoop.orient_vertical")));

    // Auto again, then the overlap slider from 10 to 30 mm.
    harness.get_by_label(tr("multi_hoop.orient_auto")).click();
    harness.run();
    harness.get_by_label(&send_text(initial));

    let slider_label = tr("multi_hoop.section_overlap");
    harness.get_by_label(slider_label).set_value_accesskit(30.0);
    harness.run();
    let wide = SplitOptions {
        overlap_mm: 30.0,
        ..base.clone()
    };
    let wide_parts = parts_of(harness.state().editor().document(), &wide);
    assert_ne!(wide_parts, initial);
    harness.get_by_label(&send_text(wide_parts));

    // Under 2.2 mm the page says that the marks do not fit.
    harness.get_by_label(slider_label).set_value_accesskit(2.0);
    harness.run();
    harness.get_by_label(tr("multi_hoop.overlap_marks_warning"));
    harness.get_by_label(slider_label).set_value_accesskit(2.5);
    harness.run();
    assert!(
        harness
            .query_by_label(tr("multi_hoop.overlap_marks_warning"))
            .is_none()
    );
}

#[test]
fn the_options_turn_on_and_off() {
    let mut harness = machine_harness();
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    add_band(&mut harness, 250.0, 160.0, 120);
    harness.run();
    open_with_key(&mut harness);

    let smart = tr("multi_hoop.opt_smart");
    let marks = tr("multi_hoop.opt_marks");
    let basting = tr("multi_hoop.opt_basting");
    assert!(selected(&harness, smart));
    assert!(selected(&harness, marks));
    assert!(!selected(&harness, basting));

    harness.get_by_label(smart).click();
    harness.run();
    assert!(!selected(&harness, smart));

    harness.get_by_label(basting).click();
    harness.run();
    assert!(selected(&harness, basting));
    assert!(
        harness
            .get_by_label_contains("Parte 1 ·")
            .accesskit_node()
            .label()
            .unwrap_or_default()
            .contains("imbastitura")
    );

    harness.get_by_label(marks).click();
    harness.run();
    assert!(!selected(&harness, marks));

    harness.get_by_label(smart).click();
    harness.get_by_label(marks).click();
    harness.run();
    assert!(selected(&harness, smart));
    assert!(selected(&harness, marks));
}

#[test]
fn send_buttons_set_the_split_and_open_send_and_work_sheet() {
    let mut harness = harness();
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    add_band(&mut harness, 250.0, 160.0, 120);
    harness.run();
    open_with_key(&mut harness);
    let expected = SplitOptions {
        hoop_mm: [130.0, 180.0],
        ..SplitOptions::default()
    };
    assert_eq!(harness.state().split, None);

    harness.get_by_label(&send_text(2)).click();
    harness.run();
    assert_eq!(harness.state().split, Some(expected.clone()));
    assert!(
        harness
            .query_by_label(tr("multi_hoop.order_title"))
            .is_none()
    );
    harness.get_by_label(tr("page.send"));

    // Esc on the send page goes back to the editor; the choice stays.
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("page.send")).is_none());
    assert_eq!(harness.state().split, Some(expected.clone()));

    // «Scheda di lavoro» sets the same choice and opens the production page.
    open_with_key(&mut harness);
    harness.get_by_label(tr("multi_hoop.work_sheet")).click();
    harness.run();
    assert_eq!(harness.state().split, Some(expected));
    assert!(
        harness
            .query_by_label(tr("multi_hoop.order_title"))
            .is_none()
    );
    harness.get_by_label(tr("page.production"));
}

#[test]
fn the_footer_button_sends_too() {
    let mut harness = harness();
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    add_band(&mut harness, 250.0, 160.0, 120);
    harness.run();
    open_with_key(&mut harness);
    harness.get_by_label(&footer_send_text(2)).click();
    harness.run();
    assert_eq!(
        harness.state().split,
        Some(SplitOptions {
            hoop_mm: [130.0, 180.0],
            ..SplitOptions::default()
        })
    );
    harness.get_by_label(tr("page.send"));
}

#[test]
fn cells_and_rows_select_the_part() {
    let mut harness = harness();
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    add_band(&mut harness, 250.0, 160.0, 120);
    harness.run();
    open_with_key(&mut harness);

    let first = tr_args("multi_hoop.cell_name", &[("n", "1")]);
    let second = tr_args("multi_hoop.cell_name", &[("n", "2")]);
    assert!(selected(&harness, &first));
    assert!(!selected(&harness, &second));

    harness.get_by_label(&second).click();
    harness.run();
    assert!(selected(&harness, &second));
    assert!(!selected(&harness, &first));

    harness.get_by_label(&first).click();
    harness.run();
    assert!(selected(&harness, &first));
}

#[test]
fn an_empty_design_disables_the_buttons_with_the_reason() {
    let mut harness = harness();
    // The shortcut is off on an empty design: the bar link opens the page.
    open_from_link(&mut harness);

    let send = send_text(0);
    let footer_send = footer_send_text(0);
    let sheet = tr("multi_hoop.work_sheet");
    harness.get_by_label(&send);
    harness.get_by_label(&footer_send);
    harness.get_by_label(sheet);
    harness.get_by_label(tr("multi_hoop.reason_empty"));
    harness.get_by_label(tr("multi_hoop.header_empty"));

    harness.get_by_label(&send).click();
    harness.get_by_label(sheet).click();
    harness.get_by_label(&footer_send).click();
    harness.run();
    assert!(harness.query_by_label(tr("page.multi_hoop")).is_some());
    assert_eq!(harness.state().split, None);

    // Start from an empty design and check the disabled state directly.
    let send_node = harness.get_by_label(&send);
    assert!(send_node.accesskit_node().is_disabled(), "send is disabled");
}

#[test]
fn the_fits_message_goes_back_to_the_design() {
    let mut harness = harness();
    set_hoop(&mut harness, 180.0, 300.0, "180x300");
    add_band(&mut harness, 250.0, 160.0, 120);
    harness.run();
    open_with_key(&mut harness);
    harness.get_by_label(tr("multi_hoop.fits_message"));
    harness
        .get_by_label(tr("multi_hoop.fits_back_name"))
        .click();
    harness.run();
    assert!(harness.query_by_label(tr("page.back")).is_none());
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

/// The times are checked in release only; the band is shorter in debug.
#[test]
fn a_heavy_design_is_drawn_within_a_frame_while_the_overlap_moves() {
    let release = cfg!(not(debug_assertions));
    let mut harness = harness();
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    let points = if release { 50_000 } else { 1_500 };
    add_band(&mut harness, 250.0, 160.0, points);
    harness.run();
    let start = Instant::now();
    open_with_key(&mut harness);
    println!("opened in {:.0} ms", start.elapsed().as_secs_f64() * 1e3);

    let slider_label = tr("multi_hoop.section_overlap");
    let mut worst = 0.0_f64;
    for step in 0..8 {
        let value = 10.0 + f64::from(step) * 2.0;
        harness
            .get_by_label(slider_label)
            .set_value_accesskit(value);
        let frame = frame_ms(&mut harness);
        let total = frame[0] + frame[1];
        println!("overlap {value}: {:.1} + {:.1} ms", frame[0], frame[1]);
        if total > worst {
            worst = total;
        }
        if release {
            assert!(total < 16.0, "overlap {value}: {frame:?}");
        }
    }
    println!("worst frame: {worst:.1} ms");
    if release {
        assert!(worst < 16.0, "{worst:.1} ms");
    }
}

/// The overlap slider held with the pointer: the selected hoop follows it,
/// the other hoops are counted when it is released.
#[test]
fn the_other_hoops_are_counted_when_the_slider_is_released() {
    let mut harness = machine_harness();
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    // Five small hoops or two big ones at 10 mm, one more of each at 30 mm.
    add_band(&mut harness, 580.0, 160.0, 240);
    harness.run();
    open_with_key(&mut harness);
    let parts = |harness: &Harness<'static, RicuciApp>, hoop_mm, overlap_mm| {
        let options = SplitOptions {
            hoop_mm,
            overlap_mm,
            ..SplitOptions::default()
        };
        parts_of(harness.state().editor().document(), &options)
    };
    let (small, big) = ([130.0, 180.0], [180.0, 300.0]);
    let big_before = parts(&harness, big, 10.0);
    let (small_after, big_after) = (parts(&harness, small, 30.0), parts(&harness, big, 30.0));
    assert_ne!(parts(&harness, small, 10.0), small_after);
    assert_ne!(big_before, big_after);

    let slider = harness
        .get_by_label(tr("multi_hoop.section_overlap"))
        .rect();
    let y = slider.center().y;
    harness.drag_at(egui::pos2(slider.center().x, y));
    harness.run();
    harness.hover_at(egui::pos2(slider.right() + 20.0, y));
    harness.run();
    harness.get_by_label(&hoop_label("Piccolo", small[0], small[1], small_after));
    harness.get_by_label(&hoop_label("Grande", big[0], big[1], big_before));

    harness.drop_at(egui::pos2(slider.right() + 20.0, y));
    harness.run();
    harness.get_by_label(&hoop_label("Piccolo", small[0], small[1], small_after));
    harness.get_by_label(&hoop_label("Grande", big[0], big[1], big_after));
}

/// Ten hoops, 50 000 stitches, the slider moved with the pointer. The times
/// are checked in release only.
#[test]
fn a_drag_of_the_overlap_with_ten_hoops_stays_within_a_frame() {
    use ricuci_app::machines::OwnedHoop;
    let release = cfg!(not(debug_assertions));
    let mut harness = machine_harness();
    let mut machines = harness.state().machines.current().unwrap().clone();
    machines.hoops = (0..10)
        .map(|i| OwnedHoop {
            name: format!("Telaio {i}"),
            width_mm: 130.0 + 10.0 * f64::from(i),
            height_mm: 180.0 + 10.0 * f64::from(i),
        })
        .collect();
    harness.state_mut().machines = MachineStore::session(vec![machines]);
    set_hoop(&mut harness, 130.0, 180.0, "130x180");
    add_band(
        &mut harness,
        250.0,
        160.0,
        if release { 50_000 } else { 1_500 },
    );
    harness.run();
    open_with_key(&mut harness);
    let slider = harness
        .get_by_label(tr("multi_hoop.section_overlap"))
        .rect();
    let at = |t: f32| egui::pos2(slider.left() + slider.width() * t, slider.center().y);
    harness.drag_at(at(0.2));
    let mut frames = vec![frame_ms(&mut harness)];
    for step in 1..=20_u8 {
        harness.hover_at(at(0.2 + 0.035 * f32::from(step)));
        frames.push(frame_ms(&mut harness));
    }
    harness.drop_at(at(0.9));
    frames.push(frame_ms(&mut harness));
    let worst = frames.iter().map(|f| f[0] + f[1]).fold(0.0, f64::max);
    println!("drag with ten hoops: worst frame {worst:.1} ms");
    if release {
        assert!(worst < 16.0, "{frames:?}");
    }
}
