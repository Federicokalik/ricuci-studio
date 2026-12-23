// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the placement print page (ADR 0024): opening from the
//! palette and Esc, the positions and the options of the template, copies and
//! paper, the scale preview with its sheets, the PDF of the page, a heavy
//! design drawn within a frame.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::pages::print::placement_input;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::machine::Command as MachineCommand;
use ricuci_doc::{
    BlockKind, BlockPoint, Command, MachineDesign, Object, ObjectBody, Shape, StitchKind,
    StitchSpec, Thread, Vec2,
};
use ricuci_print::{
    CONTROL_SEGMENT_MM, Garment, Item, Paper, PathEl, PlacementInput, PlacementOptions, Sheet,
    placement_sheet, to_pdf,
};

fn harness() -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(32)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    harness
}

/// Adds a closed shape stitched with a running stitch from `min` to `max`, mm.
fn add_shape(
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
                body: ObjectBody::shape(
                    Shape::rect(min, max),
                    StitchSpec::default_for(StitchKind::Running),
                ),
            }],
        })
        .unwrap();
    harness.run();
    id
}

/// Adds a stitch block of `count` stitches zigzagging inside 60 × 50 mm.
fn add_stitches(harness: &mut Harness<'static, RicuciApp>, count: usize) {
    let points: Vec<BlockPoint> = (0..count)
        .map(|i| {
            let t = if count > 1 {
                i as f64 / (count - 1) as f64
            } else {
                0.0
            };
            BlockPoint {
                pos: Vec2::new(-30.0 + 60.0 * t, if i % 2 == 0 { -25.0 } else { 25.0 }),
                kind: BlockKind::Stitch,
            }
        })
        .collect();
    let editor = harness.state_mut().editor_mut();
    let id = editor.document().new_ids(1)[0];
    let index = editor.document().objects.len();
    editor
        .execute(Command::AddObjects {
            index,
            objects: vec![Object {
                id,
                name: "Punti".into(),
                thread: Some(Thread::rgb(0x00D8_738D)),
                body: ObjectBody::StitchBlock {
                    points,
                    color_change_at: None,
                },
            }],
        })
        .unwrap();
    harness.run();
}

fn open_from_palette(harness: &mut Harness<'static, RicuciApp>) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run();
    harness
        .get_by_label(tr("command.search"))
        .type_text("stampa");
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    harness.get_by_label(tr("print.export"));
}

fn selected(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn page_of(page: &str, pages: &str) -> String {
    tr_args("print.page_of", &[("page", page), ("pages", pages)])
}

fn input_for(
    harness: &Harness<'static, RicuciApp>,
    options: PlacementOptions,
    garment: Garment,
) -> PlacementInput {
    let editor = harness.state().editor();
    placement_input(
        editor.document(),
        &editor.output().design,
        harness.state().document_name(),
        options,
        garment,
    )
}

fn sheet_of(input: &PlacementInput) -> Sheet {
    placement_sheet(input).unwrap()
}

/// `true` when the sheet holds a straight segment of exactly 50 mm.
fn has_control_segment(sheet: &Sheet) -> bool {
    sheet.pages.iter().any(|page| {
        page.items.iter().any(|item| {
            let Item::Path { path, .. } = item else {
                return false;
            };
            let [PathEl::MoveTo(a), PathEl::LineTo(b)] = path.as_slice() else {
                return false;
            };
            let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            (length - CONTROL_SEGMENT_MM).abs() < 1e-6 && (b[1] - a[1]).abs() < 1e-9
        })
    })
}

fn needle_labels(sheet: &Sheet, needle_center: &str) -> usize {
    sheet
        .pages
        .iter()
        .map(|page| {
            page.items
                .iter()
                .filter(|item| matches!(item, Item::Text { text, .. } if text == needle_center))
                .count()
        })
        .sum()
}

fn numbers_after(pdf: &[u8], key: &[u8], count: usize) -> Vec<f64> {
    let at = pdf
        .windows(key.len())
        .position(|w| w == key)
        .unwrap_or_else(|| panic!("{} missing", String::from_utf8_lossy(key)));
    let rest = String::from_utf8_lossy(&pdf[at + key.len()..at + key.len() + 120]).into_owned();
    rest.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter(|s| !s.is_empty())
        .take(count)
        .map(|s| s.parse().unwrap())
        .collect()
}

#[test]
fn the_page_opens_from_the_palette_and_returns_with_escape() {
    let mut harness = harness();
    add_shape(&mut harness, Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0));
    open_from_palette(&mut harness);
    harness.get_by_label(tr("page.print"));
    harness.get_by_label(tr("print.print"));
    harness.get_by_label(tr("print.export"));
    harness.get_by_label(tr("print.section_position"));
    harness.get_by_label(tr("print.section_options"));
    harness.get_by_label(tr("print.preview_name"));
    for garment in [
        Garment::Chest,
        Garment::Pocket,
        Garment::Back,
        Garment::Sleeve,
        Garment::Cap,
        Garment::Free,
    ] {
        let label = match garment {
            Garment::Chest => tr("print.pos_chest"),
            Garment::Pocket => tr("print.pos_pocket"),
            Garment::Back => tr("print.pos_back"),
            Garment::Sleeve => tr("print.pos_sleeve"),
            Garment::Cap => tr("print.pos_cap"),
            Garment::Free => tr("print.pos_free"),
        };
        harness.get_by_label(label);
    }
    harness.get_by_label(tr("print.opt_ruler"));
    harness.get_by_label(tr("print.copies_one"));
    harness.get_by_label(tr("print.paper_a4"));
    harness.get_by_label(tr("print.important_badge"));

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("page.print")).is_none());
    assert!(harness.query_by_label(tr("page.back")).is_none());
}

#[test]
fn the_controls_toggle_options_positions_copies_and_paper() {
    let mut harness = harness();
    add_shape(&mut harness, Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0));
    open_from_palette(&mut harness);

    assert!(selected(&harness, tr("print.pos_chest")));
    harness.get_by_label(tr("print.pos_back")).click();
    harness.run();
    assert!(selected(&harness, tr("print.pos_back")));
    assert!(!selected(&harness, tr("print.pos_chest")));
    harness.get_by_label(tr("print.pos_back_hint"));

    for (label, initial) in [
        (tr("print.opt_outline"), false),
        (tr("print.opt_axes"), true),
        (tr("print.opt_hoop"), true),
        (tr("print.opt_ruler"), true),
        (tr("print.opt_labels"), true),
        (tr("print.opt_colors"), true),
    ] {
        assert_eq!(selected(&harness, label), initial, "{label}");
        harness.get_by_label(label).click();
        harness.run();
        assert_eq!(selected(&harness, label), !initial, "{label}");
    }

    assert!(selected(&harness, tr("print.copies_one")));
    harness.get_by_label(tr("print.copies_four")).click();
    harness.run();
    assert!(selected(&harness, tr("print.copies_four")));
    assert!(!selected(&harness, tr("print.copies_one")));

    assert!(selected(&harness, tr("print.paper_a4")));
    harness.get_by_label(tr("print.paper_letter")).click();
    harness.run();
    assert!(selected(&harness, tr("print.paper_letter")));
    assert!(!selected(&harness, tr("print.paper_a4")));
}

#[test]
fn every_option_changes_the_sheet() {
    let mut harness = harness();
    add_shape(&mut harness, Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0));
    let base_input = input_for(&harness, PlacementOptions::default(), Garment::Chest);
    let base = sheet_of(&base_input);
    assert!(
        has_control_segment(&base),
        "the default sheet has the ruler"
    );
    assert_eq!(
        needle_labels(&base, &base_input.labels.needle_center),
        1,
        "one copy"
    );

    type OptionChange = fn(&mut PlacementOptions);
    let changes: [(&str, OptionChange); 7] = [
        ("outline", |o| o.outline_only = true),
        ("axes", |o| o.axes = false),
        ("hoop", |o| o.hoop = false),
        ("ruler", |o| o.ruler = false),
        ("labels", |o| o.labels = false),
        ("colors", |o| o.colors = false),
        ("copies", |o| o.copies = 4),
    ];
    for (name, change) in changes {
        let mut options = PlacementOptions::default();
        change(&mut options);
        let input = input_for(&harness, options, Garment::Chest);
        let sheet = sheet_of(&input);
        assert_ne!(sheet, base, "{name}");
    }

    // The control segment off: no straight segment of 50 mm.
    let options = PlacementOptions {
        ruler: false,
        ..PlacementOptions::default()
    };
    let no_ruler = sheet_of(&input_for(&harness, options, Garment::Chest));
    assert!(!has_control_segment(&no_ruler));

    // Four copies: four designs, each with its needle mark and label.
    let options = PlacementOptions {
        copies: 4,
        ..PlacementOptions::default()
    };
    let four_input = input_for(&harness, options, Garment::Chest);
    let four = sheet_of(&four_input);
    assert_eq!(four.pages.len(), 1);
    assert_eq!(needle_labels(&four, &four_input.labels.needle_center), 4);
}

#[test]
fn paper_a4_or_letter_changes_the_page_size() {
    let mut harness = harness();
    add_shape(&mut harness, Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0));
    let a4_options = PlacementOptions {
        paper: Paper::A4,
        ..PlacementOptions::default()
    };
    let a4 = sheet_of(&input_for(&harness, a4_options, Garment::Chest));
    assert_eq!(a4.pages[0].size_mm, [210.0, 297.0]);
    let letter_options = PlacementOptions {
        paper: Paper::Letter,
        ..PlacementOptions::default()
    };
    let letter = sheet_of(&input_for(&harness, letter_options, Garment::Chest));
    assert_eq!(letter.pages[0].size_mm, [215.9, 279.4]);
    assert_ne!(a4.pages[0].size_mm, letter.pages[0].size_mm);
}

#[test]
fn a_large_design_spans_several_sheets_and_navigates() {
    let mut harness = harness();
    add_shape(
        &mut harness,
        Vec2::new(-150.0, -100.0),
        Vec2::new(150.0, 100.0),
    );
    let input = input_for(&harness, PlacementOptions::default(), Garment::Chest);
    let sheet = sheet_of(&input);
    assert_eq!(sheet.pages.len(), 2);

    open_from_palette(&mut harness);
    harness.get_by_label(&page_of("1", "2"));
    assert!(
        harness
            .get_by_label(tr("print.prev_page"))
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label(tr("print.next_page")).click();
    harness.run();
    harness.get_by_label(&page_of("2", "2"));
    assert!(
        harness
            .get_by_label(tr("print.next_page"))
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label(tr("print.prev_page")).click();
    harness.run();
    harness.get_by_label(&page_of("1", "2"));
}

#[test]
fn the_pdf_of_the_page_is_a4_and_prints_at_100_percent() {
    let mut harness = harness();
    add_shape(&mut harness, Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0));
    let input = input_for(&harness, PlacementOptions::default(), Garment::Chest);
    let sheet = sheet_of(&input);
    let pdf = to_pdf(&sheet, &ricuci_app::fonts::sheet_fonts()).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    let media = numbers_after(&pdf, b"/MediaBox", 4);
    assert!(
        (media[2] - media[0] - 595.2756).abs() < 0.01,
        "A4 width: {media:?}"
    );
    assert!(
        (media[3] - media[1] - 841.8898).abs() < 0.01,
        "A4 height: {media:?}"
    );
    assert!(
        pdf.windows(b"/PrintScaling /None".len())
            .any(|window| window == b"/PrintScaling /None"),
        "print scaling none"
    );
}

#[test]
fn print_and_export_are_off_on_an_empty_design() {
    let mut harness = harness();
    let id = add_shape(&mut harness, Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0));
    open_from_palette(&mut harness);
    assert!(
        !harness
            .get_by_label(tr("print.print"))
            .accesskit_node()
            .is_disabled()
    );

    harness
        .state_mut()
        .editor_mut()
        .execute(Command::RemoveObjects { ids: vec![id] })
        .unwrap();
    harness.run();
    assert!(
        harness
            .get_by_label(tr("print.print"))
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        harness
            .get_by_label(tr("print.export"))
            .accesskit_node()
            .is_disabled()
    );
}

// ---------------------------------------------------------------------------
// Time of the interface with a heavy design (ADR 0018). The input is smaller
// in debug and the times are checked in release only.

const RELEASE: bool = cfg!(not(debug_assertions));
/// A still frame, milliseconds.
const STILL_MS: f64 = 16.0;

/// Milliseconds of one frame: the interface, and its tessellation.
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
fn a_heavy_print_is_drawn_within_a_frame() {
    let mut harness = harness();
    let count = if RELEASE { 50_000 } else { 2_000 };
    add_stitches(&mut harness, count);
    open_from_palette(&mut harness);
    // The first frame built the sheet; the following ones use the cache.
    let mut best = [f64::MAX; 2];
    for _ in 0..8 {
        let frame = frame_ms(&mut harness);
        if frame[0] + frame[1] < best[0] + best[1] {
            best = frame;
        }
    }
    println!("print, still: {:.1} + {:.1} ms", best[0], best[1]);
    if RELEASE {
        assert!(best[0] + best[1] < STILL_MS, "{best:?}");
    }
    // The design is the heavy one, not an empty sheet.
    let stitches = harness
        .state()
        .editor()
        .output()
        .design
        .records
        .iter()
        .filter(|record| record.command == MachineCommand::Stitch)
        .count();
    assert_eq!(stitches, count);
    let design: &MachineDesign = &harness.state().editor().output().design;
    assert!(!design.records.is_empty());
}
