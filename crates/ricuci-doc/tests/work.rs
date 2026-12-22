// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cost of many texts, of a hostile font and of many appliqués (security
//! review of the P7, ADR 0018): no file under 10 MB makes open, edit, add or
//! export take more than 3 s.
//!
//! As in `perf.rs`, only a release build checks the times
//! (`cargo test -p ricuci-doc --release --test work -- --nocapture`); a debug
//! build runs the same cases on smaller inputs and checks their results.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../../ricuci-text/tests/common/mod.rs"]
mod cff;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cff::{Hostile, hostile_font, hostile_text};
use ricuci_doc::{
    AppliqueParams, Bounds, BuiltinFont, Command, Contour, ContourRole, Document, FillParams, Font,
    FontRef, MachineOutput, Node, NodeKind, Object, ObjectBody, ObjectId, Placement, RunningParams,
    SatinFillParams, Shape, StitchCache, StitchError, StitchSpec, TextLayout, TextObject, TextSpec,
    TextStitch, Thread, TransformOp, Vec2, auto, check, native,
};

/// One case at a time: the times do not include the other tests.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The input of a release build, or the smaller one of a debug build.
fn sized<T>(release: T, debug: T) -> T {
    if cfg!(debug_assertions) {
        debug
    } else {
        release
    }
}

/// Runs `f` and prints its time; a release build checks it against
/// `release_ms`.
fn timed<T>(label: &str, release_ms: u64, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = f();
    let elapsed = start.elapsed();
    let limit = Duration::from_millis(release_ms);
    eprintln!("{label}: {elapsed:?} (limit {limit:?} in release)");
    if !cfg!(debug_assertions) {
        assert!(elapsed < limit, "{label}: {elapsed:?} over {limit:?}");
    }
    result
}

fn doc_of(objects: Vec<Object>) -> Document {
    let mut doc = Document::new();
    doc.next_id = objects.iter().map(|o| o.id.0 + 1).max().unwrap_or(0);
    doc.objects = objects;
    doc
}

fn satin() -> TextStitch {
    TextStitch::Satin(SatinFillParams::default())
}

fn outline() -> TextStitch {
    TextStitch::Running(RunningParams::default())
}

fn text(id: u64, text: String, font: FontRef, stitch: TextStitch, origin: Vec2) -> Object {
    Object {
        id: ObjectId(id),
        name: String::new(),
        thread: Some(Thread::rgb(0x001F_2E5A)),
        body: ObjectBody::Text(TextObject {
            spec: TextSpec {
                text,
                font,
                height_mm: 10.0,
                spacing_mm: 0.0,
                kerning: true,
                layout: TextLayout::Line { curvature: 0.0 },
                tie_letters: true,
            },
            stitch,
            placement: Placement {
                origin,
                angle_deg: 0.0,
            },
        }),
    }
}

/// `count` texts of `chars` letters in Pacifico, one above the other.
fn texts(count: u64, chars: usize, stitch: TextStitch) -> Document {
    let letters: String = "Ricamo a mano libera, "
        .chars()
        .cycle()
        .take(chars)
        .collect();
    doc_of(
        (0..count)
            .map(|i| {
                let y = (i % 200) as f64 * 15.0 - 1500.0;
                let font = FontRef::Builtin(BuiltinFont::Pacifico);
                text(i, letters.clone(), font, stitch, Vec2::new(0.0, y))
            })
            .collect(),
    )
}

/// What the app does when it opens a document and after every edit.
fn refresh(doc: &Document, cache: &mut StitchCache) -> (MachineOutput, Vec<check::Issue>) {
    let output = doc.to_machine(cache);
    cache.retain(doc);
    let issues = check::check(doc, &output, cache);
    (output, issues)
}

fn translate(doc: &mut Document, id: u64) {
    Command::Transform {
        ids: vec![ObjectId(id)],
        op: TransformOp::Translate(Vec2::new(1.0, 0.0)),
    }
    .apply(doc)
    .unwrap();
}

/// Opens, picks, edits, adds and exports `doc`: every time against
/// `limit_ms`, the pointer against 50 ms. The export of the end is the one
/// of a new cache. Returns the output of the first export.
fn session(label: &str, mut doc: Document, mut cache: StitchCache, limit_ms: u64) -> MachineOutput {
    let new_cache = || StitchCache::with_fonts(cache.fonts().clone());
    let mut cold = new_cache();
    let bytes = native::save(
        &doc,
        &native::SaveMeta {
            saved_at: String::new(),
            app: String::new(),
        },
    );
    eprintln!("{label}: {:?} KB", bytes.as_ref().map(|b| b.len() / 1024));
    if let Ok(bytes) = bytes {
        timed(&format!("{label}: read"), limit_ms, || native::load(&bytes)).unwrap();
    }
    let (first, _) = timed(&format!("{label}: open"), limit_ms, || {
        refresh(&doc, &mut cache)
    });
    eprintln!(
        "{label}: {} records, {} skipped",
        first.design.records.len(),
        first.skipped.len()
    );
    timed(&format!("{label}: click on nothing"), 50, || {
        assert_eq!(doc.pick_with(&cache, Vec2::new(-1999.0, 1999.0), 0.5), None);
    });
    timed(&format!("{label}: selection rectangle"), 50, || {
        doc.pick_rect_with(
            &cache,
            Bounds {
                min: Vec2::new(-2000.0, -2000.0),
                max: Vec2::new(2000.0, 2000.0),
            },
        )
    });
    translate(&mut doc, 0);
    timed(&format!("{label}: edit"), limit_ms, || {
        refresh(&doc, &mut cache)
    });
    let fill = Object {
        id: ObjectId(doc.next_id),
        name: String::new(),
        thread: Some(Thread::rgb(1)),
        body: ObjectBody::shape(
            Shape::rect(Vec2::new(-20.0, -20.0), Vec2::new(20.0, 20.0)),
            StitchSpec::Fill(FillParams::default()),
        ),
    };
    timed(&format!("{label}: add"), limit_ms, || {
        let index = doc.objects.len();
        auto::on_add(&doc, index, fill, &mut cache)
            .command
            .apply(&mut doc)
            .unwrap();
        refresh(&doc, &mut cache)
    });
    let warm = timed(&format!("{label}: warm export"), limit_ms, || {
        doc.to_machine(&mut cache)
    });
    let new = timed(&format!("{label}: cold export"), limit_ms, || {
        doc.to_machine(&mut cold)
    });
    assert!(warm == new, "{label}: the cache changes the export");
    first
}

#[test]
fn long_texts_in_satin() {
    let _serial = serial();
    session(
        "200 texts of 200 letters",
        texts(sized(200, 3), sized(200, 20), satin()),
        StitchCache::new(),
        3000,
    );
}

#[test]
fn many_texts_in_outline() {
    let _serial = serial();
    // The most texts and characters of a document.
    for (label, stitch) in [("outline", outline()), ("satin", satin())] {
        session(
            &format!("1000 texts, {label}"),
            texts(sized(1000, 6), sized(40, 8), stitch),
            StitchCache::new(),
            3000,
        );
    }
}

/// Texts one over the other, on fills that they knock out: the check reads
/// the letters again, those of the texts without stitches too.
#[test]
fn overlapping_texts_over_heavy_fills() {
    let _serial = serial();
    let mut doc = texts(sized(200, 3), sized(200, 12), satin());
    for object in &mut doc.objects {
        if let ObjectBody::Text(text) = &mut object.body {
            text.placement.origin.y = (object.id.0 % 7) as f64;
        }
    }
    let ids: Vec<ObjectId> = doc.objects.iter().map(|o| o.id).take(64).collect();
    for i in 0..sized(35, 2) {
        let id = ObjectId(doc.next_id);
        doc.next_id += 1;
        let mut fill = applique(
            id.0,
            star(Vec2::ZERO, 60.0, 50.0, sized(5000, 100)),
            Vec::new(),
        );
        fill.thread = Some(Thread::rgb(i));
        if let ObjectBody::Shape {
            stitch, knockouts, ..
        } = &mut fill.body
        {
            *stitch = StitchSpec::Fill(FillParams::default());
            knockouts.clone_from(&ids);
        }
        doc.objects.insert(0, fill);
    }
    session("overlapping texts", doc, StitchCache::new(), 3000);
}

/// The drawing asks for the outline of every text at every frame.
#[test]
fn the_rings_of_a_text_are_never_laid_out() {
    let _serial = serial();
    let doc = texts(1, 200, satin());
    let mut cache = StitchCache::new();
    let text = &doc.objects[0];
    let rings = timed("text_rings, cold", 1, || cache.text_rings(text));
    assert!(rings.is_empty());
    let _ = doc.to_machine(&mut cache);
    assert!(!cache.text_rings(text).is_empty());
}

#[test]
fn a_hostile_font_is_cheap() {
    let _serial = serial();
    for kind in [Hostile::ZeroLines, Hostile::Rolls] {
        let font = Font::from_bytes(Arc::from(hostile_font(kind, 200))).unwrap();
        let reference = FontRef::Local {
            family: String::new(),
            digest: font.digest(),
        };
        let mut cache = StitchCache::new();
        cache.add_font(font);
        let doc = doc_of(
            (0..sized(10, 2))
                .map(|i| {
                    let origin = Vec2::new(0.0, i as f64 * 15.0);
                    text(i, hostile_text(200), reference.clone(), satin(), origin)
                })
                .collect(),
        );
        let mut warm = cache.clone();
        session(&format!("{kind:?}"), doc.clone(), cache, 3000);
        let (output, _) = refresh(&doc, &mut warm);
        assert!(
            output
                .skipped
                .iter()
                .all(|s| s.error == StitchError::TooLarge)
        );
        assert_eq!(output.skipped.len(), doc.objects.len());
        let mut doc = doc;
        translate(&mut doc, 0);
        timed(&format!("{kind:?}: move"), 100, || refresh(&doc, &mut warm));
    }
}

/// A closed ring that goes in and out `nodes / 2` times.
fn star(center: Vec2, outer: f64, inner: f64, nodes: u32) -> Shape {
    Shape {
        nodes: (0..nodes)
            .map(|i| {
                let (sin, cos) = ricuci_geom::sin_cos_deg(360.0 * f64::from(i) / f64::from(nodes));
                let r = if i % 2 == 0 { outer } else { inner };
                Node::new(center + Vec2::new(cos * r, sin * r), NodeKind::Corner)
            })
            .collect(),
        closed: true,
    }
}

fn applique(id: u64, shape: Shape, holes: Vec<Shape>) -> Object {
    Object {
        id: ObjectId(id),
        name: String::new(),
        thread: Some(Thread::rgb(2)),
        body: ObjectBody::Shape {
            shape,
            stitch: StitchSpec::Applique(AppliqueParams::default()),
            contours: holes
                .into_iter()
                .map(|shape| Contour {
                    shape,
                    role: ContourRole::Cut,
                })
                .collect(),
            knockouts: Vec::new(),
        },
    }
}

fn place(i: u64) -> Vec2 {
    Vec2::new(
        (i % 20) as f64 * 60.0 - 600.0,
        (i / 20) as f64 * 60.0 - 450.0,
    )
}

#[test]
fn many_appliques_with_detailed_contours() {
    let _serial = serial();
    let count = sized(300, 4);
    for nodes in [8, 660] {
        session(
            &format!("{count} appliqués of {nodes} nodes"),
            doc_of(
                (0..count)
                    .map(|i| applique(i, star(place(i), 25.0, 20.0, nodes), Vec::new()))
                    .collect(),
            ),
            StitchCache::new(),
            3000,
        );
    }
}

#[test]
fn appliques_with_many_holes() {
    let _serial = serial();
    session(
        "20 appliqués with 64 stars",
        doc_of(
            (0..sized(20, 2))
                .map(|i| {
                    let holes = (0..sized(64, 8))
                        .map(|k| {
                            let at =
                                Vec2::new((k % 8) as f64 * 6.0 - 21.0, (k / 8) as f64 * 6.0 - 21.0);
                            star(place(i) + at, 2.5, 1.5, 150)
                        })
                        .collect();
                    applique(i, star(place(i), 29.0, 28.0, 8), holes)
                })
                .collect(),
        ),
        StitchCache::new(),
        3000,
    );
}

#[test]
fn one_applique_of_5000_nodes() {
    let _serial = serial();
    for (label, inner) in [("circle", 80.0), ("star", 79.0), ("deep star", 60.0)] {
        let doc = doc_of(vec![applique(
            0,
            star(Vec2::ZERO, 80.0, inner, sized(5000, 200)),
            Vec::new(),
        )]);
        let limit = if inner == 60.0 { 3000 } else { 50 };
        let points = timed(&format!("5000 nodes, {label}"), limit, || {
            StitchCache::new().stitches(&doc, &doc.objects[0])
        });
        eprintln!("{label}: {:?} stitches", points.map(|p| p.len()));
    }
}
