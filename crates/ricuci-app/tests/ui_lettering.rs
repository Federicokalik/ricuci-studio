// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the lettering and monogram page (ADR 0019): opening from
//! the T key, the link and a double click, text with font, arc and minimum
//! height, missing glyphs, monogram frames, editing with Applica, cancel and
//! Escape, converting to shapes, and a font chosen in «Altri caratteri».

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use eframe::egui::{self, Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ricuci_app::camera::ZOOM_100;
use ricuci_app::canvas::{self, DEFAULT_HOOP_MM};
use ricuci_app::fonts_online::FontsOnline;
use ricuci_app::fonts_online::cache::FontCache;
use ricuci_app::fonts_online::consent::Consent;
use ricuci_app::fonts_online::http::{FetchRequest, Fetcher, Reply};
use ricuci_app::i18n::{tr, tr_args};
use ricuci_app::{RicuciApp, StartOptions};
use ricuci_doc::{
    BuiltinFont, Command, CommandKind, FillParams, FontDigest, FontRef, Node, NodeKind, Object,
    ObjectBody, ObjectId, Placement, SatinFillParams, Shape, StitchKind, StitchSpec, TextLayout,
    TextObject, TextSpec, TextStitch, Vec2,
};
use ricuci_text::catalog::SourceId;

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
    harness.key_press(Key::T);
    harness.run();
    harness.get_by_label(tr("lettering.title"));
}

fn selected(harness: &Harness<'static, RicuciApp>, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn set_field(harness: &mut Harness<'static, RicuciApp>, label: &str, text: &str) {
    harness.get_by_label(label).focus();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
    harness.key_press(Key::Backspace);
    harness.run();
    harness.get_by_label(label).type_text(text);
    harness.run();
}

fn approx(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance
}

fn text_object(id: ObjectId, text: &str, placement: Placement) -> Object {
    Object {
        id,
        name: "Testo 1".to_owned(),
        thread: Some(ricuci_app::threads::thread(0)),
        body: ObjectBody::Text(TextObject {
            spec: TextSpec {
                text: text.to_owned(),
                font: FontRef::Builtin(BuiltinFont::BebasNeue),
                height_mm: 18.0,
                spacing_mm: 0.0,
                kerning: true,
                layout: TextLayout::Line { curvature: 0.1 },
                tie_letters: true,
            },
            stitch: TextStitch::Satin(SatinFillParams::default()),
            placement,
        }),
    }
}

fn add_text(
    harness: &mut Harness<'static, RicuciApp>,
    text: &str,
    placement: Placement,
) -> ObjectId {
    let id = harness.state().editor().document().new_ids(1)[0];
    let object = text_object(id, text, placement);
    harness.state_mut().editor_mut().add_object(object).unwrap();
    harness.state_mut().editor_mut().set_selection(vec![id]);
    harness.run();
    id
}

#[test]
fn key_t_and_the_link_open_the_page() {
    let mut harness = harness();
    open_with_key(&mut harness);
    harness.get_by_label(tr("lettering.insert"));
    harness.get_by_label(tr("lettering.cancel"));
    harness.get_by_label(tr("lettering.tab_text"));

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("lettering.title")).is_none());

    let link = tr_args("link.text_tooltip", &[("key", "T")]);
    harness.get_by_label(&link).click();
    harness.run();
    harness.get_by_label(tr("lettering.title"));
}

#[test]
fn a_name_on_an_arc_inserts_in_one_undo_step() {
    let mut harness = harness();
    open_with_key(&mut harness);
    set_field(&mut harness, tr("lettering.text_field"), "Giulia & Marco");
    harness.get_by_label_contains("Bebas Neue").click();
    harness.run();
    assert!(selected(&harness, "Bebas Neue \u{b7} Bastoncino"));
    harness.get_by_label(tr("lettering.preset_arc")).click();
    harness.run();

    harness.get_by_label(tr("lettering.insert")).click();
    harness.run();
    assert!(harness.query_by_label(tr("lettering.title")).is_none());

    let editor = harness.state().editor();
    let doc = editor.document();
    assert_eq!(doc.objects.len(), 1);
    let object = &doc.objects[0];
    let expected_name = tr_args("lettering.object_text", &[("n", "1")]);
    assert_eq!(object.name, expected_name);
    let ObjectBody::Text(text) = &object.body else {
        panic!("the inserted object is not a text");
    };
    assert_eq!(text.spec.text, "Giulia & Marco");
    assert_eq!(text.spec.font, FontRef::Builtin(BuiltinFont::BebasNeue));
    assert!(approx(text.spec.height_mm, 18.0, 1e-9));
    assert!(approx(text.spec.spacing_mm, 0.0, 1e-9));
    assert!(text.spec.kerning);
    assert!(text.spec.tie_letters);
    match text.spec.layout {
        TextLayout::Line { curvature } => assert!(approx(curvature, 0.35, 1e-9)),
        other => panic!("expected a line, got {other:?}"),
    }
    assert!(matches!(text.stitch, TextStitch::Satin(_)));
    assert_eq!(
        object.thread.as_ref().map(|thread| thread.rgb),
        Some(0x001F_2E5A)
    );
    let id = object.id;
    assert_eq!(editor.selection(), &[id]);
    let bounds = editor.bounds_of(&[id]).unwrap();
    assert!(
        approx(bounds.center().x, 0.0, 0.05),
        "{:?}",
        bounds.center()
    );
    assert!(
        approx(bounds.center().y, 0.0, 0.05),
        "{:?}",
        bounds.center()
    );

    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Add));
    assert_eq!(editor.undo(), Some(CommandKind::Add));
    assert!(harness.state().editor().document().objects.is_empty());
}

#[test]
fn a_height_below_the_minimum_shows_the_warning_and_fixes_it() {
    let mut harness = harness();
    open_with_key(&mut harness);
    harness.get_by_label_contains("Bebas Neue").click();
    harness.run();
    assert!(selected(&harness, "Bebas Neue \u{b7} Bastoncino"));

    harness
        .get_by_label(tr("lettering.height"))
        .set_value_accesskit(4.0);
    harness.run();
    let warning = tr_args(
        "lettering.warning_too_small",
        &[("min", "6"), ("style", "bastoncino")],
    );
    harness.get_by_label(&warning);
    let button = tr_args("lettering.to_min", &[("min", "6")]);
    harness.get_by_label(&button).click();
    harness.run();
    assert!(harness.query_by_label(&warning).is_none());

    harness.get_by_label(tr("lettering.insert")).click();
    harness.run();
    let doc = harness.state().editor().document();
    assert_eq!(doc.objects.len(), 1);
    match &doc.objects[0].body {
        ObjectBody::Text(text) => assert!(approx(text.spec.height_mm, 6.0, 1e-9)),
        _ => panic!("not a text"),
    }
}

#[test]
fn a_text_larger_than_the_hoop_says_so() {
    let mut harness = harness();
    open_with_key(&mut harness);
    // The default name on an arc is wider than the 100 x 100 mm hoop.
    let warning = tr_args(
        "lettering.stat_too_big",
        &[("width", "100"), ("height", "100")],
    );
    harness.get_by_label_contains(&warning);

    harness
        .get_by_label(tr("lettering.height"))
        .set_value_accesskit(10.0);
    harness.run();
    assert!(harness.query_by_label_contains(&warning).is_none());
}

#[test]
fn missing_glyphs_are_listed() {
    let mut harness = harness();
    open_with_key(&mut harness);
    harness.get_by_label_contains("Bebas Neue").click();
    harness.run();
    set_field(&mut harness, tr("lettering.text_field"), "Ciao \u{2713}");
    let message = tr_args("lettering.missing_glyphs", &[("chars", "\u{2713}")]);
    harness.get_by_label(&message);
}

#[test]
fn monogram_frames_insert_text_and_frame_in_one_step() {
    let mut harness = harness();
    for (label_key, expected_objects, satin) in [
        ("lettering.frame_oval", 2usize, true),
        ("lettering.frame_diamond", 2, true),
        ("lettering.frame_shield", 2, true),
        ("lettering.frame_leaves", 13, false),
    ] {
        open_with_key(&mut harness);
        harness.get_by_label(tr("lettering.tab_monogram")).click();
        harness.run();
        assert!(selected(&harness, tr("lettering.tab_monogram")));
        let frame_label = tr(label_key);
        harness.get_by_label(frame_label).click();
        harness.run();
        assert!(selected(&harness, frame_label));

        harness.get_by_label(tr("lettering.insert")).click();
        harness.run();
        assert!(harness.query_by_label(tr("lettering.title")).is_none());
        let editor = harness.state().editor();
        let doc = editor.document();
        assert_eq!(doc.objects.len(), expected_objects, "{label_key}");
        let ObjectBody::Text(text) = &doc.objects[0].body else {
            panic!("the monogram is not a text");
        };
        assert_eq!(text.spec.layout, TextLayout::Monogram);
        assert_eq!(text.spec.text, "GMR");
        for frame in &doc.objects[1..] {
            match &frame.body {
                ObjectBody::Shape { stitch, .. } => {
                    if satin {
                        assert!(matches!(stitch, StitchSpec::Satin(_)), "{label_key}");
                    } else {
                        assert!(matches!(stitch, StitchSpec::Running(_)), "{label_key}");
                    }
                }
                _ => panic!("the frame is not a shape"),
            }
        }
        let ids: Vec<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
        assert_eq!(editor.selection(), ids.as_slice());
        let editor = harness.state_mut().editor_mut();
        assert_eq!(editor.undo_kind(), Some(CommandKind::Add));
        assert_eq!(editor.undo(), Some(CommandKind::Add));
        assert!(harness.state().editor().document().objects.is_empty());
    }
}

#[test]
fn a_selected_text_reopens_and_applica_changes_it_in_one_step() {
    let mut harness = harness();
    let placement = Placement {
        origin: Vec2::new(5.0, -2.0),
        angle_deg: 12.0,
    };
    let id = add_text(&mut harness, "Ada", placement);
    let before = harness.state().editor().document().clone();

    open_with_key(&mut harness);
    harness.get_by_label(tr("lettering.apply"));
    assert!(harness.query_by_label(tr("lettering.insert")).is_none());
    let field = harness.get_by_label(tr("lettering.text_field"));
    assert_eq!(field.value().as_deref(), Some("Ada"));

    set_field(&mut harness, tr("lettering.text_field"), "Bea");
    harness.get_by_label(tr("lettering.apply")).click();
    harness.run();
    assert!(harness.query_by_label(tr("lettering.title")).is_none());

    let doc = harness.state().editor().document();
    assert_eq!(doc.objects.len(), 1);
    let object = doc.object(id).unwrap();
    let ObjectBody::Text(text) = &object.body else {
        panic!("not a text");
    };
    assert_eq!(text.spec.text, "Bea");
    assert_eq!(text.placement, placement);
    assert_eq!(object.thread, before.objects[0].thread);
    assert_eq!(harness.state().editor().selection(), &[id]);

    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Text));
    assert_eq!(editor.undo(), Some(CommandKind::Text));
    assert_eq!(harness.state().editor().document(), &before);
}

#[test]
fn edit_in_page_and_convert_to_shapes_from_properties() {
    let mut harness = harness();
    let id = add_text(
        &mut harness,
        "I",
        Placement {
            origin: Vec2::ZERO,
            angle_deg: 0.0,
        },
    );
    harness.get_by_label(tr("props.text"));
    harness
        .get_by_label(tr("props.edit_in_page"))
        .scroll_to_me();
    harness.run();
    harness.get_by_label(tr("props.edit_in_page")).click();
    harness.run();
    harness.get_by_label(tr("lettering.title"));
    harness.get_by_label(tr("lettering.apply"));
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("lettering.title")).is_none());
    assert!(harness.state().editor().document().object(id).is_some());

    // Convert to shapes: one step, and Undo gives the text back.
    let before = harness.state().editor().document().clone();
    harness
        .get_by_label(tr("props.convert_to_shapes"))
        .scroll_to_me();
    harness.run();
    harness.get_by_label(tr("props.convert_to_shapes")).click();
    harness.run();
    let editor = harness.state().editor();
    assert!(
        editor
            .document()
            .objects
            .iter()
            .all(|object| matches!(object.body, ObjectBody::Shape { .. }))
    );
    assert!(!editor.document().objects.is_empty());
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Edit));
    assert_eq!(editor.undo(), Some(CommandKind::Edit));
    assert_eq!(harness.state().editor().document(), &before);
}

#[test]
fn cancel_escape_and_enter_in_the_text_field_leave_the_document_unchanged() {
    let mut harness = harness();
    let before = harness.state().editor().document().clone();
    open_with_key(&mut harness);
    set_field(&mut harness, tr("lettering.text_field"), "Altra scritta");
    harness.get_by_label(tr("lettering.cancel")).click();
    harness.run();
    assert!(harness.query_by_label(tr("lettering.title")).is_none());
    assert_eq!(harness.state().editor().document(), &before);
    assert!(!harness.state().editor().is_dirty());

    // Enter in the text field does not insert.
    open_with_key(&mut harness);
    harness.get_by_label(tr("lettering.text_field")).focus();
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    harness.get_by_label(tr("lettering.title"));
    assert!(harness.state().editor().document().objects.is_empty());

    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label(tr("lettering.title")).is_none());
    assert_eq!(harness.state().editor().document(), &before);
    assert!(!harness.state().editor().is_dirty());
}

struct NoFetch;

impl Fetcher for NoFetch {
    fn fetch(&self, _request: FetchRequest, _cancel: Arc<AtomicBool>, _reply: Reply) {}
}

/// A font downloaded or added in an earlier session is in the list of the
/// page, ready to use, not «Non disponibile».
#[test]
fn a_font_of_an_earlier_session_is_ready_in_the_list() {
    let folder = std::env::temp_dir().join(format!("ricuci-lettering-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let family = {
        let mut earlier = FontsOnline::with_parts(
            Box::new(NoFetch),
            Consent::session(),
            FontCache::in_folder(&folder),
        );
        earlier
            .add_local("Caveat", BuiltinFont::Caveat.bytes().to_vec())
            .unwrap()
            .family()
            .to_owned()
    };

    let mut harness = harness();
    harness.state_mut().fonts_online = FontsOnline::with_parts(
        Box::new(NoFetch),
        Consent::session(),
        FontCache::in_folder(&folder),
    );
    harness.run();
    open_with_key(&mut harness);
    let unavailable = format!("{family} \u{b7} {}", tr("lettering.font_unavailable"));
    assert!(
        harness.query_by_label(&unavailable).is_none(),
        "{unavailable}"
    );
    // The built-in Caveat and the one of the earlier session.
    assert!(harness.query_all_by_label_contains(&family).count() >= 2);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_font_chosen_in_other_fonts_changes_the_text() {
    let mut harness = harness();
    harness.state_mut().fonts_online =
        FontsOnline::with_parts(Box::new(NoFetch), Consent::session(), FontCache::session());
    let cached = harness
        .state_mut()
        .fonts_online
        .add_local("Caveat", BuiltinFont::Caveat.bytes().to_vec())
        .unwrap();
    harness.run();

    let id = add_text(
        &mut harness,
        "Ada",
        Placement {
            origin: Vec2::ZERO,
            angle_deg: 0.0,
        },
    );
    open_with_key(&mut harness);
    harness.get_by_label(tr("lettering.more_fonts")).click();
    harness.run();
    harness.get_by_label(tr("fonts.tab_mine")).click();
    harness.run();
    let family = cached.family().to_owned();
    let use_label = tr_args("fonts.use_name", &[("family", &family)]);
    harness.get_by_label(&use_label).click();
    harness.run();

    let row = format!("{family} \u{b7} Dal computer");
    harness.run();
    assert!(selected(&harness, &row), "{row}");
    harness.get_by_label(tr("lettering.apply")).click();
    harness.run();
    assert!(harness.query_by_label(tr("lettering.title")).is_none());
    let doc = harness.state().editor().document();
    let object = doc.object(id).unwrap();
    let ObjectBody::Text(text) = &object.body else {
        panic!("not a text");
    };
    assert_eq!(text.spec.font, cached.reference);
}

#[test]
fn properties_edit_the_text_and_offer_redownload_for_a_missing_font() {
    let mut harness = harness();
    harness.state_mut().fonts_online =
        FontsOnline::with_parts(Box::new(NoFetch), Consent::session(), FontCache::session());
    harness.run();
    let id = add_text(
        &mut harness,
        "Ada",
        Placement {
            origin: Vec2::ZERO,
            angle_deg: 0.0,
        },
    );
    let before = harness.state().editor().document().clone();

    // Text field: one step of Undo labelled Text.
    harness.get_by_label(tr("props.text")).scroll_to_me();
    harness.run();
    set_field(&mut harness, tr("props.text"), "Ivo");
    harness.key_press(Key::Enter);
    harness.run();
    {
        let doc = harness.state().editor().document();
        let ObjectBody::Text(text) = &doc.object(id).unwrap().body else {
            panic!("not a text");
        };
        assert_eq!(text.spec.text, "Ivo");
    }
    let editor = harness.state_mut().editor_mut();
    assert_eq!(editor.undo_kind(), Some(CommandKind::Text));
    assert_eq!(editor.undo(), Some(CommandKind::Text));
    harness.run();
    assert_eq!(harness.state().editor().document(), &before);

    // A library font that is not here: status missing and «Scarica di nuovo».
    let missing = FontRef::Library {
        source: SourceId::GoogleFonts,
        key: "manca".to_owned(),
        family: "Manca".to_owned(),
        url: "https://raw.githubusercontent.com/google/fonts/manca.ttf".to_owned(),
        digest: FontDigest::of(b"manca"),
    };
    let spec = TextSpec {
        font: missing,
        ..match &harness.state().editor().document().object(id).unwrap().body {
            ObjectBody::Text(text) => text.spec.clone(),
            _ => panic!("not a text"),
        }
    };
    harness
        .state_mut()
        .editor_mut()
        .execute(Command::SetText {
            id,
            spec,
            stitch: TextStitch::Satin(SatinFillParams::default()),
        })
        .unwrap();
    harness.state_mut().editor_mut().set_selection(vec![id]);
    harness.run();
    let status = tr_args(
        "props.font_value",
        &[
            ("name", "Manca"),
            ("status", tr("props.font_status_missing")),
        ],
    );
    harness.get_by_label(&status);
    let button = harness.get_by_label(tr("props.redownload"));
    button.scroll_to_me();
    harness.run();
    harness.get_by_label(tr("props.redownload")).click();
    harness.run();
    assert!(harness.state().fonts_online.is_open());
}

#[test]
fn double_click_on_an_inserted_text_opens_the_page_with_its_values() {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(32)
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    let canvas_name = canvas::canvas_label(DEFAULT_HOOP_MM);
    let viewport = harness.get_by_label(&canvas_name).rect();
    let id = harness.state().editor().document().new_ids(1)[0];
    let object = text_object(
        id,
        "I",
        Placement {
            origin: Vec2::ZERO,
            angle_deg: 0.0,
        },
    );
    harness.state_mut().editor_mut().add_object(object).unwrap();
    harness.state_mut().editor_mut().clear_selection();
    harness.run();
    let bounds = harness.state().editor().bounds_of(&[id]).unwrap();
    let scale = ZOOM_100 * harness.state().zoom_percent() / 100.0;
    let pos = viewport.center()
        + egui::vec2(
            bounds.center().x as f32 * scale,
            -(bounds.center().y as f32) * scale,
        );
    harness.hover_at(pos);
    harness.step();
    for _ in 0..2 {
        harness.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        });
        harness.step();
        harness.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        harness.step();
    }
    harness.run();
    harness.get_by_label(tr("lettering.title"));
    harness.get_by_label(tr("lettering.apply"));
    let field = harness.get_by_label(tr("lettering.text_field"));
    assert_eq!(field.value().as_deref(), Some("I"));
}

// ---------------------------------------------------------------------------
// Time of the interface with heavy drawings (ADR 0018). The inputs are smaller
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

/// The best of a few still frames: other tests run at the same time.
fn still_ms(harness: &mut Harness<'static, RicuciApp>, name: &str) -> f64 {
    let mut best = [f64::MAX; 2];
    for _ in 0..8 {
        let frame = frame_ms(harness);
        if frame[0] + frame[1] < best[0] + best[1] {
            best = frame;
        }
    }
    println!("{name}: {:.1} + {:.1} ms", best[0], best[1]);
    best[0] + best[1]
}

fn check_ms(name: &str, ms: f64, limit: f64) {
    if RELEASE {
        assert!(ms < limit, "{name}: {ms:.1} ms, limit {limit} ms");
    }
}

fn pangram(letters: usize) -> String {
    "Quelvituperabilexenofobozelanteassaggiailwhisky"
        .chars()
        .cycle()
        .take(letters)
        .collect()
}

fn plain_text(
    id: ObjectId,
    text: String,
    font: BuiltinFont,
    height_mm: f64,
    stitch: TextStitch,
    origin: Vec2,
) -> Object {
    let mut object = text_object(
        id,
        "",
        Placement {
            origin,
            angle_deg: 0.0,
        },
    );
    if let ObjectBody::Text(body) = &mut object.body {
        body.spec.text = text;
        body.spec.font = FontRef::Builtin(font);
        body.spec.height_mm = height_mm;
        body.spec.layout = TextLayout::Line { curvature: 0.0 };
        body.stitch = stitch;
    }
    object
}

/// `texts` texts of `letters` letters, in one step.
fn add_many_texts(
    harness: &mut Harness<'static, RicuciApp>,
    texts: usize,
    letters: usize,
    height_mm: f64,
) -> Vec<ObjectId> {
    let ids = harness.state().editor().document().new_ids(texts);
    let objects = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            plain_text(
                id,
                pangram(letters),
                BuiltinFont::Pacifico,
                height_mm,
                TextStitch::Satin(SatinFillParams::default()),
                Vec2::new(0.0, (i % 20) as f64 * 9.0 - 90.0),
            )
        })
        .collect();
    let editor = harness.state_mut().editor_mut();
    editor
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
    editor.refresh();
    ids
}

#[test]
fn many_texts_with_errors_draw_within_a_frame() {
    let mut harness = harness();
    let (texts, letters) = if RELEASE { (200, 200) } else { (12, 20) };
    let ids = add_many_texts(&mut harness, texts, letters, 12.0);
    let errors = ids
        .iter()
        .filter(|&&id| harness.state().editor().stitch_error(id).is_some())
        .count();
    println!("{errors} texts with an error");
    harness.step();
    let still = still_ms(&mut harness, "editor, still");
    harness.state_mut().editor_mut().set_selection(ids);
    let first: f64 = frame_ms(&mut harness).iter().sum();
    println!("editor, first frame with everything selected: {first:.1} ms");
    let selected = still_ms(&mut harness, "editor, everything selected");
    for _ in 0..12 {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Minus);
        harness.run();
    }
    println!("zoom {} %", harness.state().zoom_percent());
    let far = still_ms(&mut harness, "editor, everything selected, zoom out");
    check_ms("editor, zoom out", far, STILL_MS);
    check_ms("editor, still", still, STILL_MS);
    check_ms("editor, everything selected", selected, STILL_MS);
    if RELEASE {
        assert!(errors > 0);
    }
}

#[test]
fn a_heavy_preview_is_drawn_within_a_frame() {
    let mut harness = harness();
    let (letters, height) = if RELEASE { (70, 50.0) } else { (4, 12.0) };
    let id = harness.state().editor().document().new_ids(1)[0];
    let object = plain_text(
        id,
        pangram(letters),
        BuiltinFont::BebasNeue,
        height,
        // As dense as a file can ask for: 877 000 points in release.
        TextStitch::Fill(FillParams {
            density: 9.0,
            pitch: 0.65,
            ..FillParams::default()
        }),
        Vec2::ZERO,
    );
    harness.state_mut().editor_mut().add_object(object).unwrap();
    harness.state_mut().editor_mut().set_selection(vec![id]);
    harness.run();
    println!(
        "{} stitches",
        harness.state().editor().mesh().stats.stitches
    );
    open_with_key(&mut harness);
    let still = still_ms(&mut harness, "Lettering, still");
    check_ms("Lettering, still", still, STILL_MS);
}

#[test]
fn a_key_in_a_long_text_is_quick() {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    // The frames of a real screen: the keys come faster than the pause.
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(200)
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    harness.run();
    let letters = if RELEASE { 199 } else { 20 };
    let id = harness.state().editor().document().new_ids(1)[0];
    let object = plain_text(
        id,
        pangram(letters),
        BuiltinFont::Pacifico,
        9.0,
        TextStitch::Satin(SatinFillParams::default()),
        Vec2::ZERO,
    );
    harness.state_mut().editor_mut().add_object(object).unwrap();
    harness.state_mut().editor_mut().set_selection(vec![id]);
    harness.run();
    open_with_key(&mut harness);
    harness.get_by_label(tr("lettering.text_field")).focus();
    harness.run();
    let mut best = f64::MAX;
    for key in ["a", "", "b", ""] {
        if key.is_empty() {
            harness.key_press(Key::Backspace);
        } else {
            harness
                .get_by_label(tr("lettering.text_field"))
                .type_text(key);
        }
        let frame = frame_ms(&mut harness);
        println!("Lettering, a key: {:.1} + {:.1} ms", frame[0], frame[1]);
        best = best.min(frame[0] + frame[1]);
    }
    check_ms("Lettering, a key", best, 30.0);

    // The stitches follow the pause, and then nothing is left to do.
    let slowest = (0..20)
        .map(|_| frame_ms(&mut harness).iter().sum::<f64>())
        .fold(0.0, f64::max);
    println!("Lettering, the stitches after the pause: {slowest:.1} ms");
    let still = still_ms(&mut harness, "Lettering, after the pause");
    check_ms("Lettering, after the pause", still, STILL_MS);
}

#[test]
fn inserting_in_a_document_with_many_texts_is_quick() {
    let mut harness = harness();
    let texts = if RELEASE { 200 } else { 10 };
    let _ = add_many_texts(&mut harness, texts, 20, 6.0);
    for monogram in [false, true] {
        harness.state_mut().editor_mut().clear_selection();
        harness.run();
        open_with_key(&mut harness);
        if monogram {
            harness.get_by_label(tr("lettering.tab_monogram")).click();
            harness.run();
        }
        let before = harness.state().editor().document().objects.len();
        harness.get_by_label(tr("lettering.insert")).click();
        let frame = frame_ms(&mut harness);
        println!(
            "insert (monogram: {monogram}): {:.1} + {:.1} ms",
            frame[0], frame[1]
        );
        harness.run();
        let added = harness.state().editor().document().objects.len() - before;
        assert_eq!(added, if monogram { 2 } else { 1 });
        check_ms("insert", frame[0] + frame[1], 100.0);
        assert_eq!(
            harness.state_mut().editor_mut().undo(),
            Some(CommandKind::Add)
        );
        assert_eq!(harness.state().editor().document().objects.len(), before);
    }
}

#[test]
fn heavy_shapes_draw_within_a_frame() {
    let (shapes, nodes) = if RELEASE { (39, 5_000) } else { (2, 100) };
    let mut harness = harness();
    let ids = harness.state().editor().document().new_ids(shapes);
    let objects = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let at = Vec2::new((i % 100) as f64 - 50.0, (i / 100) as f64 - 45.0);
            let nodes = (0..nodes)
                .map(|n| {
                    let angle = n as f64 / nodes as f64 * std::f64::consts::TAU;
                    let radius = if n % 2 == 0 { 36.0 } else { 28.0 };
                    Node::new(
                        at + Vec2::new(angle.cos() * radius, angle.sin() * radius),
                        NodeKind::Auto,
                    )
                })
                .collect();
            Object {
                id,
                name: format!("forma {i}"),
                thread: None,
                body: ObjectBody::shape(
                    Shape {
                        nodes,
                        closed: true,
                    },
                    StitchSpec::default_for(StitchKind::Running),
                ),
            }
        })
        .collect();
    let editor = harness.state_mut().editor_mut();
    editor
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
    harness.run();
    harness.key_press(Key::Num3);
    harness.run();
    let outlines = still_ms(&mut harness, "outlines of heavy shapes");
    check_ms("outlines of heavy shapes", outlines, STILL_MS);
}
