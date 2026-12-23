// SPDX-License-Identifier: AGPL-3.0-or-later

//! The work off the interface thread (ADR 0029): the same results as here,
//! the last request wins, and the frames stay short while a job runs.
//!
//! The times are checked in release only
//! (`cargo test --release --test jobs -- --nocapture` prints them).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key as KeyboardKey, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ricuci_app::i18n::tr;
use ricuci_app::jobs::{Key, Runner};
use ricuci_app::{RicuciApp, StartOptions, threads};
use ricuci_doc::check::{self, Issue};
use ricuci_doc::{
    BuiltinFont, Command, Document, FontRef, Node, NodeKind, Object, ObjectBody, ObjectId,
    Placement, SatinFillParams, SatinParams, Shape, StitchCache, StitchKind, StitchSpec,
    TextLayout, TextObject, TextSpec, TextStitch, TransformOp, Vec2,
};
use ricuci_jobs::{Cancel, Job, JobFonts, JobOutput, run};

const RELEASE: bool = !cfg!(debug_assertions);
/// Longest frame after a change, milliseconds.
const FRAME_MS: f64 = 16.0;
/// Longest wait for a job: a loaded machine with a debug build.
const PATIENCE: Duration = Duration::from_secs(120);

/// How the jobs of a test run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Immediate,
    Threads,
    NoWorker,
}

fn harness(place: Place) -> Harness<'static, RicuciApp> {
    let bootstrap = egui::Context::default();
    let app = RicuciApp::new(&bootstrap, StartOptions::default(), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(200)
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(RicuciApp::install)
        .build_ui_state(|ui, app: &mut RicuciApp| app.show(ui), app);
    let ctx = harness.ctx.clone();
    match place {
        Place::Immediate => {}
        Place::Threads => harness.state_mut().jobs.start(&ctx),
        Place::NoWorker => harness.state_mut().jobs.start_without_worker(&ctx),
    }
    harness.step();
    settle(&mut harness);
    harness
}

/// Frames until no job is running and nothing waits for one.
fn settle(harness: &mut Harness<'static, RicuciApp>) {
    let start = Instant::now();
    let mut quiet = 0;
    while quiet < 3 {
        assert!(start.elapsed() < PATIENCE, "the jobs do not end");
        harness.step();
        let app = harness.state_mut();
        let busy = app.jobs.is_busy(Key::Check)
            || app.jobs.is_busy(Key::Lettering)
            || app.editor().check_waits();
        quiet = if busy { 0 } else { quiet + 1 };
        if busy {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// `count` small stars in rows of a hundred.
fn stars(document: &Document, count: usize, kind: StitchKind) -> Vec<Object> {
    let star = |(i, id): (usize, ObjectId)| {
        let center = Vec2::new((i % 100) as f64 - 50.0, (i / 100) as f64 - 45.0);
        let nodes = (0..4)
            .map(|n| {
                let angle = f64::from(n) / 4.0 * std::f64::consts::TAU;
                let radius = [0.9, 0.7][n as usize % 2];
                let offset = Vec2::new(angle.cos() * radius, angle.sin() * radius);
                Node::new(center + offset, NodeKind::Auto)
            })
            .collect();
        let shape = Shape {
            nodes,
            closed: true,
        };
        Object {
            id,
            name: format!("r{i}"),
            thread: Some(threads::thread(0)),
            body: ObjectBody::shape(shape, StitchSpec::default_for(kind)),
        }
    };
    let ids = document.new_ids(count);
    ids.into_iter().enumerate().map(star).collect()
}

/// A satin column too wide to sew well: a finding with a correction.
fn wide_column(id: ObjectId) -> Object {
    let nodes = [-20.0, 20.0].map(|x| Node::new(Vec2::new(x, 0.0), NodeKind::Corner));
    let stitch = StitchSpec::Satin(SatinParams {
        width: 8.0,
        ..SatinParams::default()
    });
    let shape = Shape {
        nodes: nodes.to_vec(),
        closed: false,
    };
    Object {
        id,
        name: "colonna".into(),
        thread: None,
        body: ObjectBody::shape(shape, stitch),
    }
}

fn add(harness: &mut Harness<'static, RicuciApp>, objects: Vec<Object>) {
    let editor = harness.state_mut().editor_mut();
    editor
        .execute(Command::AddObjects { index: 0, objects })
        .unwrap();
}

fn add_wide(harness: &mut Harness<'static, RicuciApp>) {
    let id = harness.state().editor().document().new_ids(1)[0];
    add(harness, vec![wide_column(id)]);
}

fn direct_issues(document: &Document) -> Vec<Issue> {
    let mut cache = StitchCache::new();
    let output = document.to_machine(&mut cache);
    check::check(document, &output, &mut cache)
}

fn check_job(count: usize, kind: StitchKind) -> Job {
    let mut document = Document::new();
    let objects = stars(&document, count, kind);
    document.next_id = objects.iter().map(|o| o.id.0 + 1).max().unwrap();
    document.objects = objects;
    Job::Check {
        document: Arc::new(document),
        fonts: JobFonts::default(),
    }
}

fn wait(runner: &mut Runner, key: Key) -> (u64, JobOutput) {
    let start = Instant::now();
    loop {
        runner.poll();
        if let Some(done) = runner.take(key) {
            return done;
        }
        assert!(start.elapsed() < PATIENCE, "{key:?} has no answer");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn runners() -> [Runner; 3] {
    let ctx = egui::Context::default();
    let mut on_threads = Runner::new();
    on_threads.start(&ctx);
    let mut no_worker = Runner::new();
    no_worker.start_without_worker(&ctx);
    [Runner::new(), on_threads, no_worker]
}

#[test]
fn every_place_gives_the_direct_result() {
    let job = check_job(60, StitchKind::Fill);
    let expected = run(&job, &Cancel::new());
    assert!(matches!(&expected, JobOutput::Checked(issues) if !issues.is_empty()));
    for mut runner in runners() {
        // Twice: the second finds the stitches of the first.
        for _ in 0..2 {
            let id = runner.submit(Key::Check, job.clone());
            assert_eq!(wait(&mut runner, Key::Check), (id, expected.clone()));
        }
        assert!(!runner.is_busy(Key::Check));
    }
}

#[test]
fn the_last_request_wins() {
    let old = check_job(if RELEASE { 2_000 } else { 200 }, StitchKind::Fill);
    let last = check_job(3, StitchKind::Running);
    let expected = run(&last, &Cancel::new());
    for mut runner in runners() {
        for _ in 0..4 {
            let _ = runner.submit(Key::Check, old.clone());
        }
        let id = runner.submit(Key::Check, last.clone());
        assert_eq!(wait(&mut runner, Key::Check), (id, expected.clone()));
        std::thread::sleep(Duration::from_millis(50));
        runner.poll();
        assert_eq!(runner.take(Key::Check), None, "no late answer");
    }
}

#[test]
fn a_cancelled_request_has_no_answer_and_the_other_keys_go_on() {
    for mut runner in runners().into_iter().skip(1) {
        let _ = runner.submit(Key::Check, check_job(200, StitchKind::Fill));
        let other = runner.submit(Key::File(7), check_job(2, StitchKind::Running));
        runner.cancel(Key::Check);
        assert!(!runner.is_busy(Key::Check));
        assert_eq!(wait(&mut runner, Key::File(7)).0, other);
        runner.poll();
        assert_eq!(runner.take(Key::Check), None);
        // The key works again.
        let id = runner.submit(Key::Check, check_job(2, StitchKind::Running));
        assert_eq!(wait(&mut runner, Key::Check).0, id);
    }
}

#[test]
fn the_editor_gets_the_same_findings_from_a_job() {
    for place in [Place::Immediate, Place::Threads, Place::NoWorker] {
        let mut harness = harness(place);
        add_wide(&mut harness);
        settle(&mut harness);
        let editor = harness.state_mut().editor_mut();
        let expected = direct_issues(editor.document());
        assert_eq!(expected.len(), 1);
        assert_eq!(editor.issues(), expected, "{place:?}");
        // The correction works, and the next check sees it.
        let issue = editor.issues()[0].clone();
        editor.fix(&issue).unwrap();
        settle(&mut harness);
        assert!(harness.state().editor().issues().is_empty(), "{place:?}");
    }
}

#[test]
fn the_findings_before_stay_while_the_check_runs() {
    let mut harness = harness(Place::Threads);
    add_wide(&mut harness);
    settle(&mut harness);
    let before = harness.state().editor().issues().to_vec();
    assert_eq!(before.len(), 1);
    harness.get_by_label(tr("check.fix_wide_satin"));

    let editor = harness.state_mut().editor_mut();
    let _ = editor.undo();
    let _ = editor.refresh();
    // The job is taken away: its answer never comes.
    assert!(editor.check_job().is_some());
    for _ in 0..3 {
        harness.step();
    }
    assert!(
        harness.query_by_label(tr("jobs.checking")).is_none(),
        "too early to say"
    );
    for _ in 0..12 {
        harness.step();
    }
    assert_eq!(harness.state().editor().issues(), before);
    harness.get_by_label(tr("jobs.checking"));
    let fix = harness.get_by_label(tr("check.fix_wide_satin"));
    assert!(fix.accesskit_node().is_disabled());

    // Another change, another check: the sign goes.
    let id = harness.state().editor().document().new_ids(1)[0];
    let mut thin = wide_column(id);
    thin.body = ObjectBody::shape(
        Shape {
            nodes: [0.0, 30.0]
                .map(|x| Node::new(Vec2::new(x, 0.0), NodeKind::Corner))
                .to_vec(),
            closed: false,
        },
        StitchSpec::default_for(StitchKind::Running),
    );
    add(&mut harness, vec![thin]);
    settle(&mut harness);
    assert!(harness.query_by_label(tr("jobs.checking")).is_none());
    let editor = harness.state().editor();
    assert_eq!(editor.issues(), direct_issues(editor.document()));
}

#[test]
fn the_status_bar_says_once_that_the_worker_is_missing() {
    let mut harness = harness(Place::NoWorker);
    harness.get_by_label(tr("jobs.no_worker"));
    for _ in 0..(9 * 60) {
        harness.step();
    }
    assert!(harness.query_by_label(tr("jobs.no_worker")).is_none());
    add_wide(&mut harness);
    settle(&mut harness);
    assert!(harness.query_by_label(tr("jobs.no_worker")).is_none());
    assert_eq!(harness.state().editor().issues().len(), 1);
}

/// Milliseconds of one frame, the interface and its tessellation.
fn frame_ms(harness: &mut Harness<'static, RicuciApp>) -> f64 {
    let start = Instant::now();
    harness.step();
    let interface = start.elapsed().as_secs_f64() * 1e3;
    let output = harness.output();
    let (shapes, scale) = (output.shapes.clone(), output.pixels_per_point);
    let start = Instant::now();
    let _ = harness.ctx.tessellate(shapes, scale);
    interface + start.elapsed().as_secs_f64() * 1e3
}

/// The longest frame from now until the jobs end.
fn slowest_until_settled(harness: &mut Harness<'static, RicuciApp>) -> (f64, usize) {
    let start = Instant::now();
    let (mut slowest, mut frames, mut quiet) = (0.0_f64, 0, 0);
    while quiet < 3 {
        assert!(start.elapsed() < PATIENCE, "the jobs do not end");
        slowest = slowest.max(frame_ms(harness));
        frames += 1;
        let app = harness.state_mut();
        let busy = app.jobs.is_busy(Key::Check)
            || app.jobs.is_busy(Key::Lettering)
            || app.editor().check_waits();
        quiet = if busy { 0 } else { quiet + 1 };
        // The rest of the frame, as on a real screen.
        std::thread::sleep(Duration::from_millis(4));
    }
    (slowest, frames)
}

/// Fails in release when the best of a few rounds is over the limit: other
/// tests and other programs run at the same time.
fn check_best(name: &str, rounds: &[f64]) {
    let best = rounds.iter().copied().fold(f64::MAX, f64::min);
    println!("{name}: best {best:.1} ms of {rounds:.1?}");
    if RELEASE {
        assert!(best < FRAME_MS, "{name}: {best:.1} ms");
    }
}

fn frames_after_a_change(kind: StitchKind) -> Vec<f64> {
    let mut harness = harness(Place::Threads);
    let count = if RELEASE { 9_000 } else { 60 };
    let objects = stars(harness.state().editor().document(), count, kind);
    let ids: Vec<ObjectId> = objects.iter().map(|o| o.id).collect();
    add(&mut harness, objects);
    settle(&mut harness);
    (0..6)
        .map(|round| {
            let command = Command::Transform {
                ids: vec![ids[round]],
                op: TransformOp::Translate(Vec2::new(0.1, 0.0)),
            };
            harness.state_mut().editor_mut().execute(command).unwrap();
            let (slowest, frames) = slowest_until_settled(&mut harness);
            println!("{count} {kind:?}, a change: slowest {slowest:.1} ms of {frames} frames");
            slowest
        })
        .collect()
}

#[test]
fn a_change_among_many_shapes_stays_within_a_frame() {
    let rounds = frames_after_a_change(StitchKind::Running);
    check_best("editor, 9 000 shapes", &rounds);
    // Fills: 298 000 stitches, more than the target asks. Printed only.
    let rounds = frames_after_a_change(StitchKind::Fill);
    println!("editor, 9 000 fills: {rounds:.1?}");
}

fn long_text(id: ObjectId, letters: usize) -> Object {
    let text = "Quelvituperabilexenofobozelanteassaggiailwhisky";
    Object {
        id,
        name: "testo".into(),
        thread: None,
        body: ObjectBody::Text(TextObject {
            spec: TextSpec {
                text: text.chars().cycle().take(letters).collect(),
                font: FontRef::Builtin(BuiltinFont::Pacifico),
                height_mm: 9.0,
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
        }),
    }
}

/// The Lettering page open on a text of `letters` letters.
fn lettering(place: Place, letters: usize) -> Harness<'static, RicuciApp> {
    let mut harness = harness(place);
    let id = harness.state().editor().document().new_ids(1)[0];
    add(&mut harness, vec![long_text(id, letters)]);
    settle(&mut harness);
    harness.state_mut().editor_mut().set_selection(vec![id]);
    harness.step();
    harness.key_press(KeyboardKey::T);
    settle(&mut harness);
    harness.get_by_label(tr("lettering.title"));
    harness
}

/// What the page says about its preview: its stitches and its size.
fn preview_numbers(harness: &Harness<'static, RicuciApp>) -> Vec<String> {
    let points = tr("lettering.stat_points").replace("{points}", "");
    let mut texts: Vec<String> = [points.as_str(), " mm"]
        .into_iter()
        .flat_map(|part| harness.query_all_by_label_contains(part))
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    texts.sort();
    assert!(texts.iter().any(|text| text.contains(&points)), "{texts:?}");
    texts
}

#[test]
fn the_preview_is_the_same_in_every_place() {
    let names = [Place::Immediate, Place::Threads, Place::NoWorker].map(|place| {
        let mut harness = lettering(place, 12);
        let first = preview_numbers(&harness);
        harness.get_by_label(tr("lettering.text_field")).focus();
        harness.step();
        harness
            .get_by_label(tr("lettering.text_field"))
            .type_text("ab");
        for _ in 0..12 {
            harness.step();
        }
        settle(&mut harness);
        (first, preview_numbers(&harness))
    });
    assert_ne!(names[0].0, names[0].1, "the text changed");
    assert_eq!(names[0], names[1]);
    assert_eq!(names[0], names[2]);
}

#[test]
fn a_key_among_200_letters_stays_within_a_frame() {
    let mut harness = lettering(Place::Threads, if RELEASE { 199 } else { 20 });
    harness.get_by_label(tr("lettering.text_field")).focus();
    settle(&mut harness);
    let mut rounds = Vec::new();
    for key in ["a", "", "b", "", "c", ""] {
        if key.is_empty() {
            harness.event(Event::Key {
                key: KeyboardKey::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        } else {
            harness.event(Event::Text(key.into()));
        }
        // The key, the pause, the request and the stitches that arrive.
        let mut slowest = 0.0_f64;
        for _ in 0..12 {
            slowest = slowest.max(frame_ms(&mut harness));
        }
        let (rest, frames) = slowest_until_settled(&mut harness);
        slowest = slowest.max(rest);
        println!("200 letters, a key: slowest {slowest:.1} ms, {frames} frames after the pause");
        rounds.push(slowest);
    }
    check_best("Lettering, 200 letters", &rounds);
}
