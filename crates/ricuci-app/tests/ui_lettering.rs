// SPDX-License-Identifier: AGPL-3.0-or-later

//! Interface tests of the lettering and monogram page (ADR 0019): opening from
//! the T key, the link and a double click, text with font, arc and minimum
//! height, missing glyphs, monogram frames, editing with Applica, cancel and
//! Escape, converting to shapes, and a font chosen in «Altri caratteri».

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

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
    BuiltinFont, Command, CommandKind, FontDigest, FontRef, Object, ObjectBody, ObjectId,
    Placement, SatinFillParams, StitchSpec, TextLayout, TextObject, TextSpec, TextStitch, Vec2,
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
