// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cost of the check, of the order and of the stitch cache on large or
//! crafted documents (security review of the P6). Every edit runs
//! `to_machine` and `check::check`: both stay cheap and bounded.
//!
//! The limits of time are the release targets, and only a release build
//! checks them: `cargo test -p ricuci-doc --release --test perf --
//! --nocapture` prints the times. A debug build (the gate) runs the same
//! cases on smaller inputs ([`sized`]) and checks only their results:
//! issues, stitches, budgets.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use ricuci_doc::auto::{self, AutoEffect};
use ricuci_doc::check::{self, Detail, Rule};
use ricuci_doc::validate::{self, MAX_FLATTENED_VERTICES};
use ricuci_doc::{
    BlockKind, BlockPoint, Command, CommandError, Document, FillParams, Node, NodeKind, Object,
    ObjectBody, ObjectId, RunningParams, Shape, StitchCache, StitchSpec, Thread, Vec2, native,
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

fn shape_object(id: u64, shape: Shape, stitch: StitchSpec, rgb: u32) -> Object {
    Object {
        id: ObjectId(id),
        name: String::new(),
        thread: Some(Thread::rgb(rgb)),
        body: ObjectBody::shape(shape, stitch),
    }
}

fn square(id: u64, min: Vec2, side: f64, rgb: u32) -> Object {
    shape_object(
        id,
        Shape::rect(min, min + Vec2::new(side, side)),
        StitchSpec::Fill(FillParams::default()),
        rgb,
    )
}

/// `count` small fills on a grid of 100 columns, none touching.
fn grid_of_fills(count: u64) -> Vec<Object> {
    (0..count)
        .map(|id| {
            let min = Vec2::new(
                (id % 100) as f64 * 4.0 - 200.0,
                (id / 100) as f64 * 4.0 - 200.0,
            );
            square(id, min, 3.0, 0x0011_2233)
        })
        .collect()
}

#[test]
fn jumps_of_an_imported_block_make_one_issue() {
    let _serial = serial();
    // 40 000 records: a stitch, then a jump of 20 mm, and again.
    let records = sized(40_000usize, 4_000);
    let points: Vec<BlockPoint> = (0..records)
        .map(|i| BlockPoint {
            pos: Vec2::new(
                if i.div_ceil(2).is_multiple_of(2) {
                    0.0
                } else {
                    20.0
                },
                0.0,
            ),
            kind: if i.is_multiple_of(2) {
                BlockKind::Stitch
            } else {
                BlockKind::Jump
            },
        })
        .collect();
    let doc = doc_of(vec![Object {
        id: ObjectId(0),
        name: String::new(),
        thread: Some(Thread::rgb(1)),
        body: ObjectBody::StitchBlock {
            points: points.clone(),
            color_change_at: None,
        },
    }]);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let issues = timed("40 000 jump records: check", 100, || {
        check::check(&doc, &output, &mut cache)
    });
    let jumps: Vec<_> = issues
        .iter()
        .filter(|i| i.rule() == Rule::JumpWithoutTrim)
        .collect();
    assert_eq!(jumps.len(), 1, "one issue per block");
    let issue = jumps[0];
    let Detail::JumpWithoutTrim { length_mm, count } = issue.detail else {
        panic!("{:?}", issue.detail);
    };
    assert_eq!(count, records / 2);
    assert!((length_mm - 20.0).abs() < 1e-9);
    // Memory: the corrections hold the block once, not once per jump.
    let held: usize = issues
        .iter()
        .filter_map(|i| match &i.fix {
            Some(Command::SetBlockPoints { points, .. }) => Some(points.len()),
            _ => None,
        })
        .sum();
    assert_eq!(held, points.len() + count);
    assert!(held * std::mem::size_of::<BlockPoint>() < 50 << 20);
    // The correction puts a trim before every jump, in one step.
    let mut fixed = doc.clone();
    issue.fix.as_ref().unwrap().apply(&mut fixed).unwrap();
    let mut cache = StitchCache::new();
    let output = fixed.to_machine(&mut cache);
    assert!(
        check::check(&fixed, &output, &mut cache)
            .iter()
            .all(|i| i.rule() != Rule::JumpWithoutTrim)
    );
}

#[test]
fn every_rule_stops_at_its_maximum() {
    let _serial = serial();
    // 300 blocks with a long jump each: at most `MAX_ISSUES_PER_RULE` issues.
    let objects = (0..300u64)
        .map(|id| Object {
            id: ObjectId(id),
            name: String::new(),
            thread: Some(Thread::rgb(1)),
            body: ObjectBody::StitchBlock {
                points: vec![
                    BlockPoint {
                        pos: Vec2::ZERO,
                        kind: BlockKind::Stitch,
                    },
                    BlockPoint {
                        pos: Vec2::new(20.0, 0.0),
                        kind: BlockKind::Jump,
                    },
                    BlockPoint {
                        pos: Vec2::new(20.0, 0.0),
                        kind: BlockKind::Stitch,
                    },
                ],
                color_change_at: None,
            },
        })
        .collect();
    let doc = doc_of(objects);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let issues = check::check(&doc, &output, &mut cache);
    let count = issues
        .iter()
        .filter(|i| i.rule() == Rule::JumpWithoutTrim)
        .count();
    assert_eq!(count, check::MAX_ISSUES_PER_RULE);
}

#[test]
fn overlapping_squares_are_checked_quickly() {
    let _serial = serial();
    // 250 squares of 10 × 10 mm on the same spot, in two alternating colours.
    let objects = (0..250u64)
        .map(|id| {
            let shift = id as f64 * 0.01;
            square(
                id,
                Vec2::new(shift, shift),
                10.0,
                if id.is_multiple_of(2) {
                    0x00AA_0000
                } else {
                    0x0000_00AA
                },
            )
        })
        .collect();
    let doc = doc_of(objects);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let issues = timed("250 overlapping squares: check", 200, || {
        check::check(&doc, &output, &mut cache)
    });
    let layers = issues.iter().filter(|i| i.rule() == Rule::Layers).count();
    assert_eq!(layers, check::MAX_ISSUES_PER_RULE);
    // Every square covers the ones before it: no order with fewer changes.
    assert!(issues.iter().all(|i| i.rule() != Rule::ColorChanges));
    timed("250 overlapping squares: optimal_order", 200, || {
        assert_eq!(
            ricuci_doc::order::optimal_order(&doc),
            doc.objects.iter().map(|o| o.id).collect::<Vec<_>>()
        );
    });
}

fn line(id: u64, from: Vec2, to: Vec2, rgb: u32) -> Object {
    shape_object(
        id,
        Shape {
            nodes: vec![
                Node::new(from, NodeKind::Corner),
                Node::new(to, NodeKind::Corner),
            ],
            closed: false,
        },
        StitchSpec::Running(RunningParams::default()),
        rgb,
    )
}

#[test]
fn overlapping_lines_are_ordered_quickly() {
    let _serial = serial();
    let colour = |id: u64| {
        if id.is_multiple_of(2) {
            0x00AA_0000
        } else {
            0x0000_00AA
        }
    };
    // 10 000 lines on the same spot: too many pairs, the order stays (2500
    // lines are past the work of the grid too).
    let lines = sized(10_000u64, 2_500);
    let doc = doc_of(
        (0..lines)
            .map(|id| {
                let y = id as f64 * 0.001;
                line(id, Vec2::new(0.0, y), Vec2::new(10.0, y), colour(id))
            })
            .collect(),
    );
    let now: Vec<_> = doc.objects.iter().map(|o| o.id).collect();
    timed("10 000 lines on one spot: optimal_order", 300, || {
        assert_eq!(ricuci_doc::order::optimal_order(&doc), now);
    });
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let issues = timed("10 000 lines on one spot: check", 300, || {
        check::check(&doc, &output, &mut cache)
    });
    assert!(issues.iter().all(|i| i.rule() != Rule::ColorChanges));

    // 10 000 lines in a chain, each over the one before: the order stays.
    let doc = doc_of(
        (0..lines)
            .map(|id| {
                let x = id as f64 * 0.5;
                line(
                    id,
                    Vec2::new(x - 200.0, 0.0),
                    Vec2::new(x - 199.0, 0.0),
                    colour(id),
                )
            })
            .collect(),
    );
    let now: Vec<_> = doc.objects.iter().map(|o| o.id).collect();
    timed("10 000 lines in a chain: optimal_order", 300, || {
        assert_eq!(ricuci_doc::order::optimal_order(&doc), now);
    });
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    timed("10 000 lines in a chain: check", 300, || {
        check::check(&doc, &output, &mut cache)
    });

    // 10 000 separate lines in alternating colours: grouped by colour.
    let doc = doc_of(
        (0..lines)
            .map(|id| {
                let (x, y) = ((id % 100) as f64 * 3.0, (id / 100) as f64 * 3.0);
                line(
                    id,
                    Vec2::new(x - 150.0, y - 150.0),
                    Vec2::new(x - 149.0, y - 150.0),
                    colour(id),
                )
            })
            .collect(),
    );
    let order = timed("10 000 separate lines: optimal_order", 300, || {
        ricuci_doc::order::optimal_order(&doc)
    });
    assert_eq!(ricuci_doc::order::color_changes(&doc, &order), 1);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let issues = timed("10 000 separate lines: check", 300, || {
        check::check(&doc, &output, &mut cache)
    });
    assert!(issues.iter().any(|i| i.rule() == Rule::ColorChanges));
}

#[test]
fn missing_knockouts_cost_nothing_with_a_warm_cache() {
    let _serial = serial();
    let mut objects = grid_of_fills(sized(10_000, 1_000));
    for object in &mut objects {
        let id = object.id.0;
        if let ObjectBody::Shape { knockouts, .. } = &mut object.body {
            *knockouts = (0..64).map(|k| ObjectId(1_000_000 + id * 64 + k)).collect();
        }
    }
    let doc = doc_of(objects);
    assert_eq!(validate::document(&doc), Ok(()));
    let mut cache = StitchCache::new();
    let cold = timed(
        "10 000 fills with 64 missing knockouts: cold",
        2_000,
        || doc.to_machine(&mut cache),
    );
    let warm = timed(
        "10 000 fills with 64 missing knockouts: warm to_machine",
        100,
        || doc.to_machine(&mut cache),
    );
    assert_eq!(cold, warm);
    assert!(warm.skipped.is_empty());
}

#[test]
fn second_check_uses_the_cached_covers() {
    let _serial = serial();
    let doc = doc_of(grid_of_fills(sized(10_000, 1_000)));
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let first = timed("10 000 fills: first check", 2_000, || {
        check::check(&doc, &output, &mut cache)
    });
    let second = timed("10 000 fills: second check", 200, || {
        check::check(&doc, &output, &mut cache)
    });
    assert_eq!(first, second);
}

/// A closed fill of 5000 curve nodes on a circle, with tangent handles of
/// `handle` mm.
fn curly_fill(handle: f64) -> Object {
    let count = 5000;
    let nodes = (0..count)
        .map(|i| {
            let (sin, cos) = ricuci_geom::sin_cos_deg(360.0 * f64::from(i) / f64::from(count));
            let tangent = Vec2::new(-sin, cos) * handle;
            Node::new(
                Vec2::new(cos * 500.0, sin * 500.0),
                NodeKind::Curve {
                    handle_in: -tangent,
                    handle_out: tangent,
                },
            )
        })
        .collect();
    shape_object(
        0,
        Shape {
            nodes,
            closed: true,
        },
        StitchSpec::Fill(FillParams::default()),
        1,
    )
}

#[test]
fn flattened_vertices_are_limited() {
    let _serial = serial();
    assert_eq!(validate::object(&curly_fill(0.1)), Ok(()));
    let curly = curly_fill(1000.0);
    assert_eq!(
        validate::object(&curly),
        Err(CommandError::TooManyNodes),
        "more than {MAX_FLATTENED_VERTICES} vertices"
    );
    // The same object in a `.ric` file: refused when opened.
    let meta = native::SaveMeta {
        saved_at: String::new(),
        app: String::new(),
    };
    let bytes = native::save(&doc_of(vec![curly_fill(0.1)]), &meta).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    fn scale_handles(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, inner) in map.iter_mut() {
                    if key == "handle_in" || key == "handle_out" {
                        for axis in ["x", "y"] {
                            if let Some(v) = inner.get_mut(axis) {
                                *v = serde_json::json!(v.as_f64().unwrap() * 10_000.0);
                            }
                        }
                    } else {
                        scale_handles(inner);
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(scale_handles),
            _ => {}
        }
    }
    scale_handles(&mut json);
    let crafted = serde_json::to_vec(&json).unwrap();
    assert!(matches!(
        native::load(&crafted),
        Err(native::NativeError::Invalid(_))
    ));
    // A command that brings it in is refused too.
    let mut doc = Document::new();
    let result = Command::AddObjects {
        index: 0,
        objects: vec![curly],
    }
    .apply(&mut doc);
    assert!(result.is_err());
}

/// Dragging a shape over 20 fills that all have it as a knockout (P6 plan,
/// W4): every frame of the gesture moves it by 1 mm and runs `to_machine`
/// and `check::check`, as `Editor::refresh` does.
#[test]
fn dragging_a_shape_over_twenty_holed_fills() {
    let _serial = serial();
    let top = ObjectId(20);
    let mut objects: Vec<Object> = (0..20u64)
        .map(|id| {
            let center = Vec2::new((id % 5) as f64 * 22.0 - 44.0, (id / 5) as f64 * 22.0 - 33.0);
            let mut object = shape_object(
                id,
                Shape::ellipse(center, 10.0, 10.0),
                StitchSpec::Fill(FillParams::default()),
                0x00d9_4f45,
            );
            if let ObjectBody::Shape { knockouts, .. } = &mut object.body {
                knockouts.push(top);
            }
            object
        })
        .collect();
    objects.push(square(20, Vec2::new(-60.0, -6.0), 12.0, 0x002e_4f8f));
    let mut doc = doc_of(objects);
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let _ = check::check(&doc, &output, &mut cache);
    let mut worst = Duration::ZERO;
    let mut last = None;
    // A debug build drags over the first two fills only.
    for _ in 0..sized(100, 30) {
        let start = Instant::now();
        Command::Transform {
            ids: vec![top],
            op: ricuci_doc::TransformOp::Translate(Vec2::new(1.0, 0.0)),
        }
        .apply(&mut doc)
        .unwrap();
        let output = doc.to_machine(&mut cache);
        let issues = check::check(&doc, &output, &mut cache);
        worst = worst.max(start.elapsed());
        last = Some((output, issues));
    }
    let limit = Duration::from_millis(8);
    eprintln!("drag over 20 holed fills: worst frame {worst:?} (limit {limit:?} in release)");
    if !cfg!(debug_assertions) {
        assert!(worst < limit, "worst frame {worst:?}");
    }
    // The last frame is the one of a cold cache.
    let mut cold = StitchCache::new();
    let output = doc.to_machine(&mut cold);
    let issues = check::check(&doc, &output, &mut cold);
    assert_eq!(last, Some((output, issues)));
}

// Second round of the review (N1, N2, N3, N5): the cases of its bench.

/// A star fill of `nodes` corner nodes around `center`, the radii `outer`
/// and `inner` in turn.
fn star(id: u64, center: Vec2, outer: f64, inner: f64, nodes: u32, rgb: u32) -> Object {
    let nodes = (0..nodes)
        .map(|i| {
            let (sin, cos) = ricuci_geom::sin_cos_deg(360.0 * f64::from(i) / f64::from(nodes));
            let r = if i % 2 == 0 { outer } else { inner };
            Node::new(center + Vec2::new(cos * r, sin * r), NodeKind::Corner)
        })
        .collect();
    shape_object(
        id,
        Shape {
            nodes,
            closed: true,
        },
        StitchSpec::Fill(FillParams::default()),
        rgb,
    )
}

/// The stars of [`fill_with_star_holes`] and their nodes: in a debug build
/// four stars that the fill can cut.
const STARS: (u64, u32) = if cfg!(debug_assertions) {
    (4, 61)
} else {
    (64, 1001)
};

/// A fill of 170 × 170 mm with 64 knockouts: stars of 1001 nodes (radii 6
/// and 2.5 mm) on a grid of 20 mm, all on the fill. With radii of 9 and
/// 4 mm the stars alone reach the stitches of a document.
fn fill_with_star_holes() -> Document {
    let (count, nodes) = STARS;
    let mut objects = vec![square(0, Vec2::new(-85.0, -85.0), 170.0, 0x00aa_0000)];
    for k in 0..count {
        let center = Vec2::new((k % 8) as f64 * 20.0 - 70.0, (k / 8) as f64 * 20.0 - 70.0);
        objects.push(star(k + 1, center, 6.0, 2.5, nodes, 0x0000_00aa));
    }
    if let ObjectBody::Shape { knockouts, .. } = &mut objects[0].body {
        *knockouts = (1..=count).map(ObjectId).collect();
    }
    doc_of(objects)
}

/// What `Editor::refresh` does after a change: the export and the check.
fn refresh(
    doc: &Document,
    cache: &mut StitchCache,
) -> (ricuci_doc::MachineOutput, Vec<check::Issue>) {
    let output = doc.to_machine(cache);
    cache.retain(doc);
    let issues = check::check(doc, &output, cache);
    (output, issues)
}

fn translate(doc: &mut Document, id: u64, by: Vec2) {
    Command::Transform {
        ids: vec![ObjectId(id)],
        op: ricuci_doc::TransformOp::Translate(by),
    }
    .apply(doc)
    .unwrap();
}

#[test]
fn a_fill_with_64_star_holes() {
    let _serial = serial();
    let mut doc = fill_with_star_holes();
    assert_eq!(validate::document(&doc), Ok(()));
    let mut cache = StitchCache::new();
    let (output, _) = timed("64 star holes: open", 3_000, || refresh(&doc, &mut cache));
    let (count, nodes) = STARS;
    let sewn = output.spans.len();
    eprintln!("{count} star holes of {nodes} nodes: {sewn} objects sewn");
    if nodes > 1000 {
        // The shrink of one star is too complex on its own (`TASK_UNITS`):
        // the fill has no stitches. The stars need no boolean operation:
        // they are sewn up to the stitches of a document.
        assert_eq!(
            output.skipped.first(),
            Some(&ricuci_doc::SkippedObject {
                id: ObjectId(0),
                error: ricuci_doc::StitchError::TooLarge
            })
        );
        let stars = usize::try_from(count).unwrap();
        assert!(sewn == stars || output.design.records.len() > ricuci_doc::MAX_DOCUMENT_STITCHES);
    } else {
        assert!(output.skipped.is_empty());
    }
    let moved = count.min(20);
    timed("64 star holes: move a hole on the fill", 3_000, || {
        translate(&mut doc, moved, Vec2::new(1.0, 0.0));
        refresh(&doc, &mut cache)
    });
    // Away from the fill the hole changes nothing of its stitches, and costs
    // no boolean operation. The stitches of the star itself (15 ms in
    // `ricuci-stitch`) are generated before the timed refresh, which
    // measures the work of the document.
    translate(&mut doc, moved, Vec2::new(500.0, 0.0));
    let (away, _) = refresh(&doc, &mut cache);
    let start = Instant::now();
    translate(&mut doc, moved, Vec2::new(1.0, 0.0));
    let _ = cache.stitches(&doc, &doc.objects[usize::try_from(moved).unwrap()]);
    let restitch = start.elapsed();
    let (moved, _) = timed("64 star holes: move a hole away from the fill", 50, || {
        refresh(&doc, &mut cache)
    });
    eprintln!("64 star holes: the stitches of the moved star took {restitch:?}");
    assert_eq!(away.spans[0], moved.spans[0]);
    assert_eq!(
        away.design.records[away.spans[0].records.clone()],
        moved.design.records[moved.spans[0].records.clone()]
    );
}

/// A comb fill: a spine along x and `teeth` teeth half the `pitch` wide,
/// as long as the spine; `turned` swaps x and y.
fn comb(id: u64, origin: Vec2, teeth: u32, pitch: f64, turned: bool, rgb: u32) -> Object {
    let length = f64::from(teeth) * pitch;
    let spine = 1.0;
    let mut points = vec![(0.0, 0.0), (length, 0.0), (length, spine)];
    for t in (0..teeth).rev() {
        let (x0, x1) = (f64::from(t) * pitch, (f64::from(t) + 0.5) * pitch);
        points.extend([
            (x1, spine),
            (x1, spine + length),
            (x0, spine + length),
            (x0, spine),
        ]);
    }
    let nodes = points
        .into_iter()
        .map(|(x, y)| {
            let p = if turned {
                Vec2::new(y, x)
            } else {
                Vec2::new(x, y)
            };
            Node::new(origin + p, NodeKind::Corner)
        })
        .collect();
    shape_object(
        id,
        Shape {
            nodes,
            closed: true,
        },
        StitchSpec::Fill(FillParams::default()),
        rgb,
    )
}

/// `pairs` pairs of crossed combs of `teeth` teeth on 60 mm, in two
/// alternating colours.
fn crossed_combs(pairs: u64, teeth: u32) -> Document {
    let mut objects = Vec::new();
    let pitch = 60.0 / f64::from(teeth);
    for k in 0..pairs {
        let origin = Vec2::new((k % 8) as f64 * 70.0 - 280.0, (k / 8) as f64 * 70.0 - 175.0);
        objects.push(comb(2 * k, origin, teeth, pitch, false, 0x00aa_0000));
        objects.push(comb(2 * k + 1, origin, teeth, pitch, true, 0x0000_00aa));
    }
    doc_of(objects)
}

#[test]
fn crossed_combs_are_checked_within_the_budget() {
    let _serial = serial();
    // 50 teeth: every pair fits in the budget; 240 teeth: the budget runs
    // out and the check says so. A debug build checks a twentieth of the
    // pairs with a twentieth of the budget.
    let pairs = sized(40, 2);
    let units = check::CHECK_WORK_UNITS / 40 * pairs;
    for (teeth, stops) in [(50, false), (240, true)] {
        let doc = crossed_combs(pairs, teeth);
        assert_eq!(validate::document(&doc), Ok(()));
        let mut cache = StitchCache::new();
        let output = doc.to_machine(&mut cache);
        let first = timed(
            &format!("40 crossed comb pairs of {teeth} teeth: first check"),
            1_500,
            || check::check_within(&doc, &output, &mut cache, units),
        );
        let unfinished: Vec<_> = first
            .iter()
            .filter(|i| i.rule() == Rule::Unfinished)
            .map(|i| &i.detail)
            .collect();
        let layers = first.iter().filter(|i| i.rule() == Rule::Layers).count();
        eprintln!("40 crossed comb pairs of {teeth} teeth: {layers} layers, {unfinished:?}");
        assert_eq!(unfinished.len(), usize::from(stops));
        let again = timed(
            &format!("40 crossed comb pairs of {teeth} teeth: refresh without changes"),
            50,
            || {
                let output = doc.to_machine(&mut cache);
                check::check_within(&doc, &output, &mut cache, units)
            },
        );
        assert_eq!(first, again);
        // A cold cache finds the same issues (the export is the same).
        let mut cold = StitchCache::new();
        assert_eq!(check::check_within(&doc, &output, &mut cold, units), first);
    }
}

#[test]
fn separate_stars_are_checked_quickly() {
    let _serial = serial();
    let mut doc = doc_of(
        (0..sized(40u64, 4))
            .map(|k| {
                let center = Vec2::new((k % 8) as f64 * 25.0 - 90.0, (k / 8) as f64 * 25.0 - 60.0);
                star(k, center, 10.0, 5.0, 1001, 0x0011_2233)
            })
            .collect(),
    );
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    timed("40 separate stars: first check", 1_500, || {
        check::check(&doc, &output, &mut cache)
    });
    let moved = timed("40 separate stars: move all", 1_500, || {
        Command::Transform {
            ids: doc.objects.iter().map(|o| o.id).collect(),
            op: ricuci_doc::TransformOp::Translate(Vec2::new(1.0, 1.0)),
        }
        .apply(&mut doc)
        .unwrap();
        refresh(&doc, &mut cache)
    });
    assert!(moved.0.skipped.is_empty());
    assert_eq!(moved, refresh(&doc, &mut StitchCache::new()));
}

#[test]
fn fix_all_on_stacked_fills() {
    let _serial = serial();
    // The 250 squares of `overlapping_squares_are_checked_quickly`.
    let doc = doc_of(
        (0..250u64)
            .map(|id| {
                let shift = id as f64 * 0.01;
                square(
                    id,
                    Vec2::new(shift, shift),
                    10.0,
                    if id.is_multiple_of(2) {
                        0x00AA_0000
                    } else {
                        0x0000_00AA
                    },
                )
            })
            .collect(),
    );
    let mut cache = StitchCache::new();
    let output = doc.to_machine(&mut cache);
    let issues = check::check(&doc, &output, &mut cache);
    let command = timed("250 stacked fills: fix_all", 1_000, || {
        check::fix_all(&doc, &issues)
    })
    .unwrap();
    let mut fixed = doc.clone();
    command.apply(&mut fixed).unwrap();
    let mut cache = StitchCache::new();
    let (_, after) = refresh(&fixed, &mut cache);
    // The first square takes the 64 knockouts it can hold
    // (`MAX_KNOCKOUTS`): 64 of the squares up to the 100th (the issues
    // before the fix) no longer make layers.
    let early = |issues: &[check::Issue]| {
        issues
            .iter()
            .filter(|i| i.rule() == Rule::Layers && i.objects[0].0 <= 100)
            .count()
    };
    eprintln!(
        "250 stacked fills: layers of the first 100 squares, {} before, {} after",
        early(&issues),
        early(&after)
    );
    assert_eq!(early(&issues), 100);
    assert_eq!(early(&after), 100 - 64);
}

/// Same document, same records and issues: with a cold cache, and after
/// moves and their Undo with a warm one (the budget depends on the
/// document only).
#[test]
fn results_do_not_depend_on_the_cache() {
    let _serial = serial();
    let mut doc = fill_with_star_holes();
    let mut cache = StitchCache::new();
    let start = refresh(&doc, &mut cache);
    let mut history = ricuci_doc::History::new();
    let moves = sized(
        [(3, 1.0), (20, -2.0), (0, 0.5), (40, 300.0), (40, 1.0)],
        [(3, 1.0), (2, -2.0), (0, 0.5), (4, 300.0), (4, 1.0)],
    );
    for (id, by) in moves {
        history
            .execute(
                &mut doc,
                Command::Transform {
                    ids: vec![ObjectId(id)],
                    op: ricuci_doc::TransformOp::Translate(Vec2::new(by, 0.0)),
                },
            )
            .unwrap();
        let _ = refresh(&doc, &mut cache);
    }
    while history.undo(&mut doc).unwrap().is_some() {
        let _ = refresh(&doc, &mut cache);
    }
    assert_eq!(doc, fill_with_star_holes());
    let warm = refresh(&doc, &mut cache);
    assert_eq!(warm, start);
    let cold = refresh(&doc, &mut StitchCache::new());
    assert_eq!(cold, start);
}

// Third round of the review (R3, R1): budgets that must not take stitches
// away from realistic designs, and an addition that stays cheap.

/// A heart of 9 × 8 mm around `center`, as a closed path of curves.
fn heart(center: Vec2) -> Shape {
    let curve = |x: f64, y: f64, hx: f64, hy: f64| {
        Node::new(
            center + Vec2::new(x, y),
            NodeKind::Curve {
                handle_in: Vec2::new(-hx, -hy),
                handle_out: Vec2::new(hx, hy),
            },
        )
    };
    Shape {
        nodes: vec![
            Node::new(center + Vec2::new(0.0, -4.0), NodeKind::Corner),
            curve(-4.5, 1.5, 0.0, 1.5),
            curve(-2.25, 4.0, 1.2, 0.0),
            Node::new(center + Vec2::new(0.0, 2.5), NodeKind::Corner),
            curve(2.25, 4.0, 1.2, 0.0),
            curve(4.5, 1.5, 0.0, -1.5),
        ],
        closed: true,
    }
}

/// A background fill of 100 × 100 mm with 64 satin hearts (9 × 8 mm,
/// 2 mm wide) on it as knockouts; 8 in a debug build.
fn background_with_satin_hearts() -> Document {
    let hearts = sized(64u64, 8);
    let mut objects = vec![square(0, Vec2::new(-50.0, -50.0), 100.0, 0x00aa_0000)];
    for k in 0..hearts {
        let center = Vec2::new((k % 8) as f64 * 12.0 - 42.0, (k / 8) as f64 * 12.0 - 42.0);
        objects.push(shape_object(
            k + 1,
            heart(center),
            StitchSpec::Satin(ricuci_doc::SatinParams {
                width: 2.0,
                ..ricuci_doc::SatinParams::default()
            }),
            0x0000_00aa,
        ));
    }
    if let ObjectBody::Shape { knockouts, .. } = &mut objects[0].body {
        *knockouts = (1..=hearts).map(ObjectId).collect();
    }
    doc_of(objects)
}

#[test]
fn a_background_with_64_satin_hearts_is_sewn() {
    let _serial = serial();
    let doc = background_with_satin_hearts();
    assert_eq!(validate::document(&doc), Ok(()));
    let mut cache = StitchCache::new();
    let (output, _) = timed("64 satin hearts as holes: open", 1_000, || {
        refresh(&doc, &mut cache)
    });
    assert!(output.skipped.is_empty(), "{:?}", output.skipped);
    assert_eq!(output.spans.len(), doc.objects.len());
}

/// `columns` × `rows` curved ellipses on a grid of 8 mm, each overlapping
/// its neighbours; every ellipse has as knockouts the neighbours sewn after
/// it that overlap it (right, up-left, up, up-right), as the automatic holes
/// make them. Four threads: no two overlapping ellipses share one.
fn holed_ellipses(columns: u64, rows: u64) -> Document {
    let palette = [0x00aa_0000, 0x0000_aa00, 0x0000_00aa, 0x00aa_aa00];
    let index = |x: u64, y: u64| y * columns + x;
    let mut objects = Vec::new();
    for y in 0..rows {
        for x in 0..columns {
            let center = Vec2::new(x as f64 * 8.0 - 150.0, y as f64 * 8.0 - 100.0);
            let mut object = shape_object(
                index(x, y),
                Shape::ellipse(center, 6.0, 5.5),
                StitchSpec::Fill(FillParams::default()),
                palette[((x + 2 * y) % 4) as usize],
            );
            if let ObjectBody::Shape { knockouts, .. } = &mut object.body {
                if x + 1 < columns {
                    knockouts.push(ObjectId(index(x + 1, y)));
                }
                if y + 1 < rows {
                    if x > 0 {
                        knockouts.push(ObjectId(index(x - 1, y + 1)));
                    }
                    knockouts.push(ObjectId(index(x, y + 1)));
                    if x + 1 < columns {
                        knockouts.push(ObjectId(index(x + 1, y + 1)));
                    }
                }
            }
            objects.push(object);
        }
    }
    doc_of(objects)
}

#[test]
fn four_hundred_holed_ellipses_are_sewn() {
    let _serial = serial();
    let doc = sized(holed_ellipses(20, 20), holed_ellipses(5, 4));
    assert_eq!(validate::document(&doc), Ok(()));
    let mut cache = StitchCache::new();
    let (output, _) = timed("400 holed ellipses: open", 3_000, || {
        refresh(&doc, &mut cache)
    });
    eprintln!(
        "400 holed ellipses: {} without stitches",
        output.skipped.len()
    );
    assert!(output.skipped.is_empty());
}

#[test]
fn a_thousand_holed_ellipses() {
    let _serial = serial();
    let doc = sized(holed_ellipses(40, 25), holed_ellipses(8, 5));
    assert_eq!(validate::document(&doc), Ok(()));
    let mut cache = StitchCache::new();
    let (output, _) = timed("1000 holed ellipses: open", 3_000, || {
        refresh(&doc, &mut cache)
    });
    let skipped = output.skipped.len();
    eprintln!("1000 holed ellipses: {skipped} without stitches");
    assert_eq!(skipped, 0);
    // The fills that do not fit are the last ones in the sewing order.
    let sewn = output.spans.len();
    assert_eq!(sewn + skipped, doc.objects.len());
    assert!(
        output
            .skipped
            .iter()
            .all(|s| s.id.0 >= sewn as u64 && s.error == ricuci_doc::StitchError::TooLarge)
    );
}

/// Adding a small shape far from 200 star fills of 651 nodes (R1): no star
/// is read, with a cold cache too.
#[test]
fn adding_a_shape_far_from_200_stars() {
    let _serial = serial();
    let doc = doc_of(
        (0..200u64)
            .map(|k| {
                let center = Vec2::new(
                    (k % 20) as f64 * 25.0 - 240.0,
                    (k / 20) as f64 * 25.0 - 120.0,
                );
                star(k, center, 10.0, 5.0, 651, 0x0011_2233)
            })
            .collect(),
    );
    let far = square(200, Vec2::new(400.0, 400.0), 5.0, 0x0011_2233);
    let mut cache = StitchCache::new();
    let addition = timed("200 stars: add a shape far away", 50, || {
        auto::on_add(&doc, 200, far.clone(), &mut cache)
    });
    assert_eq!(addition.effect, AutoEffect::None);
}

/// Adding a bar over 20 fills (R1): 20 covers and 20 intersections, with a
/// cold cache.
#[test]
fn adding_a_shape_over_twenty_fills() {
    let _serial = serial();
    let doc = doc_of(
        (0..20u64)
            .map(|k| {
                shape_object(
                    k,
                    Shape::ellipse(Vec2::new(k as f64 * 12.0 - 120.0, 0.0), 5.0, 5.0),
                    StitchSpec::Fill(FillParams::default()),
                    0x00aa_0000,
                )
            })
            .collect(),
    );
    let bar = shape_object(
        20,
        Shape::rect(Vec2::new(-130.0, -2.0), Vec2::new(120.0, 2.0)),
        StitchSpec::Fill(FillParams::default()),
        0x0000_00aa,
    );
    let mut cache = StitchCache::new();
    let addition = timed("20 fills: add a shape over all of them", 50, || {
        auto::on_add(&doc, 20, bar.clone(), &mut cache)
    });
    assert_eq!(
        addition.effect,
        AutoEffect::Holes {
            under: (0..20).map(ObjectId).collect()
        }
    );
}

/// A closed contour of 5000 curved nodes at `radius(degrees)` mm from the
/// origin, with smooth handles: an imported logo of a realistic size.
fn curved_contour(id: u64, radius: impl Fn(f64) -> f64) -> Object {
    let count = 5000;
    let at = |i: i32| {
        let degrees = 360.0 * f64::from(i) / f64::from(count);
        let (sin, cos) = ricuci_geom::sin_cos_deg(degrees);
        Vec2::new(cos, sin) * radius(degrees)
    };
    let nodes = (0..count)
        .map(|i| {
            // A third of the way to the next node, along the chord of the
            // two neighbours.
            let handle = (at(i + 1) - at(i - 1)) * (1.0 / 6.0);
            Node::new(
                at(i),
                NodeKind::Curve {
                    handle_in: -handle,
                    handle_out: handle,
                },
            )
        })
        .collect();
    shape_object(
        id,
        Shape {
            nodes,
            closed: true,
        },
        StitchSpec::Fill(FillParams::default()),
        0x00aa_0000,
    )
}

/// Contours of 5000 curved nodes, about 60 mm in radius: a round one and one
/// with twelve lobes, sewn in zones. Then the round one with the other as a
/// hole: its cover is shrunk.
#[test]
fn contours_of_five_thousand_curved_nodes_are_sewn() {
    let _serial = serial();
    let lobes = |size: f64| move |d: f64| size + size / 30.0 * ricuci_geom::sin_cos_deg(12.0 * d).0;
    let mut holed = curved_contour(0, |_| 60.0);
    if let ObjectBody::Shape { knockouts, .. } = &mut holed.body {
        knockouts.push(ObjectId(1));
    }
    for (label, objects) in [
        ("round", vec![curved_contour(0, |_| 60.0)]),
        ("lobes", vec![curved_contour(0, lobes(60.0))]),
        (
            "round with a hole",
            vec![holed, curved_contour(1, lobes(30.0))],
        ),
    ] {
        let doc = doc_of(objects);
        assert_eq!(validate::document(&doc), Ok(()));
        let mut cache = StitchCache::new();
        let output = timed(&format!("5000 curved nodes, {label}"), 1_500, || {
            doc.to_machine(&mut cache)
        });
        assert!(output.skipped.is_empty(), "{label}: {:?}", output.skipped);
        assert_eq!(output.spans.len(), doc.objects.len(), "{label}");
    }
}
