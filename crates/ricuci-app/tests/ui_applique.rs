// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the guided appliqué page (ADR 0020): opening from the
//! link and the P key, methods, borders, stops, insertion and undo, selected
//! shape replacement, cancel and the cut SVG preparation.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::pages::applique::prepare_cut_svg;
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    AppliqueBorder, AppliqueMethod, AppliqueParams, Bounds, Node, NodeKind, Object, ObjectBody,
    Shape, StitchKind, StitchSpec, Vec2,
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

fn open_with_key(harness: &mut Harness<'static, RicuciApp>) {
    harness.key_press(Key::P);
    harness.run();
    harness.get_by_label(tr("applique.title"));
}

fn selected(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn step_count(n: &str, total: &str) -> String {
    tr_args("applique.step_count", &[("n", n), ("total", total)])
}

fn approx(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

#[test]
fn key_p_and_the_link_open_the_page() {
    let mut harness = harness();
    open_with_key(&mut harness);
    harness.get_by_label(tr("applique.export"));
    harness.get_by_label(tr("applique.insert"));
    harness.get_by_label(tr("applique.cancel"));
    harness.get_by_label(&step_count("1", "5"));

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("applique.title")).is_none());

    let link = tr_args("link.applique_tooltip", &[("key", "P")]);
    harness.get_by_label(&link).click();
    harness.run();
    harness.get_by_label(tr("applique.title"));
}

#[test]
fn methods_and_borders_change_the_passes() {
    let mut harness = harness();
    open_with_key(&mut harness);
    harness.get_by_label(&step_count("1", "5"));
    assert!(selected(&harness, tr("applique.method_trim")));

    harness.get_by_label(tr("applique.method_precut")).click();
    harness.run();
    harness.get_by_label(&step_count("1", "4"));
    assert!(selected(&harness, tr("applique.method_precut")));
    assert!(
        harness
            .query_all_by_label_contains("Passaggio 4: Bordo,")
            .count()
            == 1
    );
    assert_eq!(
        harness.query_all_by_label_contains("Passaggio 5:").count(),
        0
    );

    harness.get_by_label(tr("applique.method_trim")).click();
    harness.run();
    harness.get_by_label(&step_count("1", "5"));

    let border_row = |harness: &Harness<'static, RicuciApp>| {
        harness
            .get_by_label_contains("Passaggio 5: Bordo,")
            .accesskit_node()
            .label()
            .unwrap_or_default()
    };
    let mut labels = Vec::new();
    for label in [
        tr("applique.border_satin"),
        tr("applique.border_blanket"),
        tr("applique.border_zigzag"),
    ] {
        harness.get_by_label(label).click();
        harness.run();
        assert!(selected(&harness, label));
        labels.push(border_row(&harness));
    }
    assert_ne!(labels[0], labels[1]);
    assert_ne!(labels[1], labels[2]);
    assert_ne!(labels[0], labels[2]);
}

#[test]
fn automatic_stops_off_change_the_labels() {
    let mut harness = harness();
    open_with_key(&mut harness);
    let manual = tr("applique.meta_stop_manual");
    assert_eq!(harness.query_all_by_label_contains(manual).count(), 0);

    harness.get_by_label(tr("applique.stops")).click();
    harness.run();
    assert!(!selected(&harness, tr("applique.stops")));
    assert_eq!(harness.query_all_by_label_contains(manual).count(), 2);
    assert_eq!(
        harness
            .query_all_by_label_contains("Passaggio 4: Rifila,")
            .count(),
        1
    );

    harness.get_by_label(tr("applique.stops")).click();
    harness.run();
    assert!(selected(&harness, tr("applique.stops")));
    assert_eq!(harness.query_all_by_label_contains(manual).count(), 0);
}

#[test]
fn insert_adds_an_applique_in_one_undo_step() {
    let mut harness = harness();
    let thread = harness.state().editor().new_thread.clone();
    open_with_key(&mut harness);
    harness.get_by_label(tr("applique.insert")).click();
    harness.run();
    assert!(harness.query_by_label(tr("applique.title")).is_none());

    let doc = harness.state().editor().document();
    assert_eq!(doc.objects.len(), 1);
    let object = &doc.objects[0];
    let name = tr_args("applique.object_name", &[("n", "1")]);
    assert_eq!(object.name, name);
    assert_eq!(object.thread.as_ref(), Some(&thread));
    match &object.body {
        ObjectBody::Shape {
            shape,
            stitch,
            contours,
            knockouts,
        } => {
            assert!(shape.closed);
            assert!(contours.is_empty());
            assert!(knockouts.is_empty());
            assert_eq!(*stitch, StitchSpec::Applique(AppliqueParams::default()));
        }
        _ => panic!("the inserted object is not a shape"),
    }
    let bounds = object.bounds().unwrap();
    assert!(approx(bounds.center().x, 0.0, 0.05));
    assert!(approx(bounds.center().y, 0.0, 0.05));
    let id = object.id;
    assert_eq!(harness.state().editor().selection(), &[id]);
    assert!(harness.state().editor().is_dirty());

    assert!(harness.state_mut().editor_mut().undo().is_some());
    assert!(harness.state().editor().document().objects.is_empty());
    assert!(harness.state_mut().editor_mut().undo().is_none());
}

#[test]
fn a_selected_closed_shape_is_used_and_replaced() {
    let mut harness = harness();
    let id = harness.state().editor().document().new_ids(1)[0];
    let original = Object {
        id,
        name: "Forma scelta".to_owned(),
        thread: None,
        body: ObjectBody::shape(
            Shape::ellipse(Vec2::new(10.0, -5.0), 12.0, 8.0),
            StitchSpec::default_for(StitchKind::Fill),
        ),
    };
    let original_bounds: Bounds = original.bounds().unwrap();
    let original_shape = match &original.body {
        ObjectBody::Shape { shape, .. } => shape.clone(),
        _ => unreachable!(),
    };
    harness
        .state_mut()
        .editor_mut()
        .add_object(original)
        .unwrap();
    harness.state_mut().editor_mut().set_selection(vec![id]);
    harness.run();
    let before = harness.state().editor().document().clone();

    open_with_key(&mut harness);
    assert!(selected(&harness, tr("applique.shape_selected")));
    harness.get_by_label(tr("applique.border_zigzag")).click();
    harness.run();
    harness.get_by_label(tr("applique.insert")).click();
    harness.run();
    assert!(harness.query_by_label(tr("applique.title")).is_none());

    let doc = harness.state().editor().document();
    assert_eq!(doc.objects.len(), 1);
    let object = &doc.objects[0];
    assert_ne!(object.id, id);
    let name = tr_args("applique.object_name", &[("n", "2")]);
    assert_eq!(object.name, name);
    match &object.body {
        ObjectBody::Shape { shape, stitch, .. } => {
            assert_eq!(*shape, original_shape);
            assert!(matches!(
                stitch,
                StitchSpec::Applique(AppliqueParams {
                    method: AppliqueMethod::TrimInHoop,
                    border: AppliqueBorder::Zigzag,
                    border_width,
                    auto_stops: true,
                    ..
                }) if (border_width - 3.0).abs() < f64::EPSILON
            ));
        }
        _ => panic!("the replacement is not a shape"),
    }
    let replaced_bounds = object.bounds().unwrap();
    assert!(approx(
        replaced_bounds.center().x,
        original_bounds.center().x,
        1e-9
    ));
    assert!(approx(
        replaced_bounds.center().y,
        original_bounds.center().y,
        1e-9
    ));
    let new_id = object.id;
    assert_eq!(harness.state().editor().selection(), &[new_id]);

    assert!(harness.state_mut().editor_mut().undo().is_some());
    assert_eq!(harness.state().editor().document(), &before);
}

#[test]
fn cancel_and_escape_leave_the_document_unchanged() {
    let mut harness = harness();
    let before = harness.state().editor().document().clone();
    open_with_key(&mut harness);
    harness.get_by_label(tr("applique.method_precut")).click();
    harness.get_by_label(tr("applique.border_zigzag")).click();
    harness.get_by_label(tr("applique.fabric_jeans")).click();
    harness.run();
    assert!(selected(&harness, tr("applique.fabric_jeans")));

    harness.get_by_label(tr("applique.cancel")).click();
    harness.run();
    assert!(harness.query_by_label(tr("applique.title")).is_none());
    assert_eq!(harness.state().editor().document(), &before);
    assert!(!harness.state().editor().is_dirty());

    open_with_key(&mut harness);
    assert!(selected(&harness, tr("applique.method_trim")));
    harness.get_by_label(&step_count("1", "5"));
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("applique.title")).is_none());
    assert_eq!(harness.state().editor().document(), &before);
}

#[test]
fn arrow_keys_change_step_and_enter_inserts() {
    let mut harness = harness();
    open_with_key(&mut harness);
    harness.get_by_label(&step_count("1", "5"));
    harness.key_press(Key::ArrowRight);
    harness.run();
    harness.get_by_label(&step_count("2", "5"));
    harness.key_press(Key::ArrowRight);
    harness.run();
    harness.get_by_label(&step_count("3", "5"));
    harness.key_press(Key::ArrowLeft);
    harness.run();
    harness.get_by_label(&step_count("2", "5"));

    harness.key_press(Key::Enter);
    harness.run();
    assert!(harness.query_by_label(tr("applique.title")).is_none());
    assert_eq!(harness.state().editor().document().objects.len(), 1);
}

#[test]
fn the_prepared_cut_svg_is_the_cut_svg_of_the_applique() {
    let mut harness = harness();
    open_with_key(&mut harness);
    let (name, svg) = prepare_cut_svg(&harness.ctx, harness.state()).unwrap();
    assert_eq!(name, format!("{}-taglio.svg", tr("header.untitled")));
    assert!(svg.starts_with("<svg "), "{svg}");

    harness.get_by_label(tr("applique.insert")).click();
    harness.run();
    let object = harness
        .state()
        .editor()
        .document()
        .objects
        .first()
        .cloned()
        .unwrap();
    let expected = ricuci_doc::applique::cut_svg(&object).unwrap();
    assert_eq!(svg, expected);
}

#[test]
fn the_letter_shape_uses_the_letter_field_and_its_holes() {
    let mut harness = harness();
    open_with_key(&mut harness);
    harness.get_by_label(tr("applique.shape_letter")).click();
    harness.run();
    assert!(selected(&harness, tr("applique.shape_letter")));
    let field = harness.get_by_label(tr("applique.letter_field"));
    field.focus();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
    harness.key_press(Key::Backspace);
    harness.run();
    harness
        .get_by_label(tr("applique.letter_field"))
        .type_text("B");
    harness.run();

    harness.get_by_label(tr("applique.insert")).click();
    harness.run();
    let doc = harness.state().editor().document();
    assert_eq!(doc.objects.len(), 1);
    match &doc.objects[0].body {
        ObjectBody::Shape {
            shape,
            stitch,
            contours,
            ..
        } => {
            assert!(shape.closed);
            assert!(matches!(stitch, StitchSpec::Applique(_)));
            assert!(!contours.is_empty(), "the counters of B are cut contours");
        }
        _ => panic!("the inserted letter is not a shape"),
    }
}

/// A comb of `teeth` teeth of `length_mm`, 100 mm wide.
fn comb(teeth: usize, length_mm: f64) -> Shape {
    let pitch = 100.0 / teeth as f64;
    let half = length_mm / 2.0;
    let mut points = vec![Vec2::new(-50.0, -half - 3.0)];
    for i in 0..teeth {
        let x = -50.0 + i as f64 * pitch;
        points.push(Vec2::new(x, half));
        points.push(Vec2::new(x + pitch * 0.5, half));
        points.push(Vec2::new(x + pitch * 0.5, -half));
        points.push(Vec2::new(x + pitch, -half));
    }
    points.push(Vec2::new(50.0, -half - 3.0));
    Shape {
        nodes: points
            .into_iter()
            .map(|p| Node::new(p, NodeKind::Corner))
            .collect(),
        closed: true,
    }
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

/// The times are checked in release only; the comb is smaller in debug.
#[test]
fn a_heavy_applique_is_drawn_within_a_frame() {
    let release = cfg!(not(debug_assertions));
    let mut harness = harness();
    let shape = if release {
        comb(1240, 45.0)
    } else {
        comb(12, 20.0)
    };
    let id = harness.state().editor().document().new_ids(1)[0];
    let object = Object {
        id,
        name: "pettine".into(),
        thread: None,
        body: ObjectBody::shape(shape, StitchSpec::default_for(StitchKind::Running)),
    };
    harness.state_mut().editor_mut().add_object(object).unwrap();
    harness.state_mut().editor_mut().set_selection(vec![id]);
    harness.run();
    let start = Instant::now();
    open_with_key(&mut harness);
    println!("opened in {:.0} ms", start.elapsed().as_secs_f64() * 1e3);
    // The comb is sewn, with as many stitches as the shape can ask for.
    let border = |harness: &Harness<'static, RicuciApp>| -> usize {
        let row = harness.get_by_label_contains("Passaggio 5: Bordo,");
        let label = row.accesskit_node().label().unwrap_or_default();
        let count = label.rsplit(',').next().unwrap_or_default();
        count
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap()
    };
    let stitches = border(&harness);
    println!("border: {stitches} stitches");
    assert!(stitches > if release { 400_000 } else { 100 });
    for (fabric, label) in [
        ("pois", "applique.fabric_pois"),
        ("quadretti", "applique.fabric_checks"),
        ("jeans", "applique.fabric_jeans"),
    ] {
        harness.get_by_label(tr(label)).click();
        harness.run();
        for step in 1..=5 {
            harness.get_by_label(&step_count(&step.to_string(), "5"));
            let mut best = [f64::MAX; 2];
            for _ in 0..5 {
                let frame = frame_ms(&mut harness);
                if frame[0] + frame[1] < best[0] + best[1] {
                    best = frame;
                }
            }
            println!("{fabric}, step {step}: {:.1} + {:.1} ms", best[0], best[1]);
            if release {
                assert!(best[0] + best[1] < 16.0, "{fabric}, step {step}: {best:?}");
            }
            if step < 5 {
                harness.key_press(Key::ArrowRight);
                let change = frame_ms(&mut harness);
                println!("  next step: {:.1} + {:.1} ms", change[0], change[1]);
                if release {
                    assert!(change[0] + change[1] < 100.0, "{change:?}");
                }
                harness.run();
            }
        }
        for _ in 0..4 {
            harness.key_press(Key::ArrowLeft);
            harness.run();
        }
    }

    // The width of a heavy border: the page answers now, the stitches follow
    // the pause; inserting does not wait for it.
    harness
        .get_by_label(tr("applique.border_width"))
        .set_value_accesskit(4.0);
    let slide = frame_ms(&mut harness);
    println!("border width: {:.1} + {:.1} ms", slide[0], slide[1]);
    if release {
        assert!(slide[0] + slide[1] < 100.0, "{slide:?}");
        assert_eq!(border(&harness), stitches);
        harness.step();
    }
    assert_ne!(border(&harness), stitches);
}
