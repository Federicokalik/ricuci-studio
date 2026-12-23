// SPDX-License-Identifier: AGPL-3.0-or-later

//! P5 DoD: Undo and Redo have a test for every command (ADR 0013).
//!
//! For each command: apply → Undo gives back the document before, bit for bit;
//! Redo gives the document after, bit for bit. [`one_of_each`] has an
//! exhaustive `match`: a new variant of `Command` does not compile until it has
//! a case here.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::{
    BlockKind, BlockPoint, BuiltinFont, Command, CommandError, CommandKind, Contour, ContourRole,
    DocSettings, Document, FillParams, FontRef, History, HoopSize, MirrorAxis, Node, NodeKind,
    Object, ObjectBody, ObjectId, Placement, RunningParams, SatinFillParams, Shape, StitchKind,
    StitchSpec, TextLayout, TextObject, TextSpec, TextStitch, Thread, TransformOp, Vec2,
};

fn corner(x: f64, y: f64) -> Node {
    Node::new(Vec2::new(x, y), NodeKind::Corner)
}

/// A document with a filled rectangle, a filled ellipse, an open running
/// line, an imported stitch block and a text.
fn sample() -> Document {
    let shape = |id: u64, nodes: Vec<Node>, closed: bool, stitch: StitchSpec| Object {
        id: ObjectId(id),
        name: format!("o{id}"),
        thread: Some(Thread::rgb(0x0000_00FF * (id as u32 + 1))),
        body: ObjectBody::Shape {
            shape: Shape { nodes, closed },
            stitch,
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    };
    let k = 0.552_284_749_830_793_4 * 10.0;
    let curve = |x: f64, y: f64, hx: f64, hy: f64| {
        Node::new(
            Vec2::new(x, y),
            NodeKind::Curve {
                handle_in: Vec2::new(-hx, -hy),
                handle_out: Vec2::new(hx, hy),
            },
        )
    };
    let mut doc = Document::new();
    doc.objects = vec![
        shape(
            0,
            vec![
                corner(-30.0, -20.0),
                corner(-30.0, 0.0),
                corner(0.0, 0.0),
                corner(0.0, -20.0),
            ],
            true,
            StitchSpec::Fill(FillParams::default()),
        ),
        shape(
            1,
            vec![
                curve(10.0, 0.0, 0.0, k),
                curve(20.0, 10.0, k, 0.0),
                curve(30.0, 0.0, 0.0, -k),
                curve(20.0, -10.0, -k, 0.0),
            ],
            true,
            StitchSpec::Fill(FillParams::default()),
        ),
        shape(
            2,
            vec![
                Node::new(Vec2::new(-40.0, 30.0), NodeKind::Auto),
                Node::new(Vec2::new(-10.0, 40.0), NodeKind::Auto),
                Node::new(Vec2::new(20.0, 30.0), NodeKind::Auto),
            ],
            false,
            StitchSpec::Running(RunningParams::default()),
        ),
        Object {
            id: ObjectId(3),
            name: "Blocco 1".into(),
            thread: None,
            body: ObjectBody::StitchBlock {
                points: vec![
                    BlockPoint {
                        pos: Vec2::new(5.0, 5.0),
                        kind: BlockKind::Jump,
                    },
                    BlockPoint {
                        pos: Vec2::new(6.0, 5.0),
                        kind: BlockKind::Stitch,
                    },
                    BlockPoint {
                        pos: Vec2::new(6.0, 7.5),
                        kind: BlockKind::Stitch,
                    },
                ],
                color_change_at: None,
            },
        },
        Object {
            id: ObjectId(4),
            name: "Testo 1".into(),
            thread: Some(Thread::rgb(0x0044_5566)),
            body: ObjectBody::Text(TextObject {
                spec: TextSpec {
                    text: "Anna".into(),
                    font: FontRef::Builtin(BuiltinFont::Caveat),
                    height_mm: 12.0,
                    spacing_mm: 0.1,
                    kerning: true,
                    layout: TextLayout::Line { curvature: 0.2 },
                    tie_letters: true,
                },
                stitch: TextStitch::Satin(SatinFillParams::default()),
                placement: Placement {
                    origin: Vec2::new(3.0, -30.0),
                    angle_deg: 15.0,
                },
            }),
        },
    ];
    doc.next_id = 5;
    doc
}

/// One command of each variant that `doc` accepts.
fn one_of_each(doc: &Document) -> Vec<Command> {
    let new_object = Object {
        id: doc.new_ids(1)[0],
        name: "nuovo".into(),
        thread: Some(Thread::rgb(0x00AA_5500)),
        body: ObjectBody::Shape {
            shape: Shape {
                nodes: vec![corner(0.0, 0.0), corner(10.0, 10.0)],
                closed: false,
            },
            stitch: StitchSpec::default_for(StitchKind::Satin),
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    };
    let mut replaced = doc.objects[2].clone();
    replaced.name = "sostituito".into();
    let commands = vec![
        Command::AddObjects {
            index: 1,
            objects: vec![new_object],
        },
        Command::RemoveObjects {
            ids: vec![ObjectId(1), ObjectId(3)],
        },
        Command::Transform {
            ids: vec![ObjectId(0), ObjectId(3)],
            op: TransformOp::Translate(Vec2::new(0.1, -0.2)),
        },
        Command::Transform {
            ids: vec![ObjectId(0), ObjectId(1)],
            op: TransformOp::Scale {
                center: Vec2::new(1.0, 1.0),
                sx: 1.3,
                sy: 0.7,
            },
        },
        Command::Transform {
            ids: vec![ObjectId(1), ObjectId(3)],
            op: TransformOp::Rotate {
                center: Vec2::new(3.0, -2.0),
                deg: 30.0,
            },
        },
        Command::Transform {
            ids: vec![ObjectId(0), ObjectId(2)],
            op: TransformOp::Mirror {
                axis: MirrorAxis::Vertical,
                center: Vec2::new(0.0, 0.5),
            },
        },
        Command::SetNodes {
            id: ObjectId(2),
            nodes: vec![corner(0.0, 0.0), corner(5.0, 5.0), corner(9.0, 0.0)],
            closed: true,
        },
        Command::SetStitch {
            ids: vec![ObjectId(0), ObjectId(1)],
            stitch: StitchSpec::Fill(FillParams {
                angle_deg: 135.0,
                ..FillParams::default()
            }),
        },
        Command::SetThread {
            ids: vec![ObjectId(2), ObjectId(3)],
            thread: Thread::rgb(0x0012_3456),
        },
        Command::Rename {
            id: ObjectId(0),
            name: "Rettangolo".into(),
        },
        Command::Reorder {
            order: vec![
                ObjectId(3),
                ObjectId(1),
                ObjectId(4),
                ObjectId(0),
                ObjectId(2),
            ],
        },
        Command::SetHoop {
            hoop: HoopSize::new(130.0, 180.0),
        },
        Command::ReplaceObjects {
            objects: vec![replaced],
        },
        Command::SetNextId(99),
        Command::SetContours {
            id: ObjectId(0),
            contours: vec![Contour {
                shape: Shape::rect(Vec2::new(-20.0, -15.0), Vec2::new(-10.0, -5.0)),
                role: ContourRole::Cut,
            }],
        },
        Command::SetKnockouts {
            id: ObjectId(0),
            knockouts: vec![ObjectId(1)],
        },
        Command::SetSettings {
            settings: DocSettings {
                overlap_mm: 0.6,
                auto_holes: false,
                ..DocSettings::default()
            },
        },
        Command::SetProduction {
            production: ricuci_doc::Production {
                fabric: Some(ricuci_doc::Fabric::Denim),
                needle: "75/11".into(),
                notes: "Prova su scarto.".into(),
                ..ricuci_doc::Production::default()
            },
        },
        Command::SetBlockPoints {
            id: ObjectId(3),
            points: vec![
                BlockPoint {
                    pos: Vec2::new(5.0, 5.0),
                    kind: BlockKind::Trim,
                },
                BlockPoint {
                    pos: Vec2::new(6.0, 7.5),
                    kind: BlockKind::Stitch,
                },
            ],
        },
        Command::SetText {
            id: ObjectId(4),
            spec: TextSpec {
                text: "Marco".into(),
                font: FontRef::Builtin(BuiltinFont::BebasNeue),
                height_mm: 18.0,
                spacing_mm: 0.3,
                kerning: false,
                layout: TextLayout::Monogram,
                tie_letters: false,
            },
            stitch: TextStitch::Fill(FillParams::default()),
        },
        Command::Transform {
            ids: vec![ObjectId(0), ObjectId(4)],
            op: TransformOp::Rotate {
                center: Vec2::new(3.0, -2.0),
                deg: 30.0,
            },
        },
        Command::Batch(vec![
            Command::Rename {
                id: ObjectId(1),
                name: "Ellisse".into(),
            },
            Command::RemoveObjects {
                ids: vec![ObjectId(2)],
            },
        ]),
        Command::Restore {
            document: Box::new({
                let mut version = doc.clone();
                version.objects.truncate(1);
                version
            }),
        },
    ];
    // Exhaustive: a new variant needs a case in the list above.
    for command in &commands {
        match command {
            Command::AddObjects { .. }
            | Command::RemoveObjects { .. }
            | Command::Transform { .. }
            | Command::SetNodes { .. }
            | Command::SetStitch { .. }
            | Command::SetThread { .. }
            | Command::Rename { .. }
            | Command::Reorder { .. }
            | Command::SetHoop { .. }
            | Command::ReplaceObjects { .. }
            | Command::SetNextId(_)
            | Command::SetContours { .. }
            | Command::SetKnockouts { .. }
            | Command::SetSettings { .. }
            | Command::SetProduction { .. }
            | Command::SetBlockPoints { .. }
            | Command::SetText { .. }
            | Command::Restore { .. }
            | Command::Batch(_) => {}
        }
    }
    commands
}

#[test]
fn every_command_undoes_and_redoes_exactly() {
    let before = sample();
    for command in one_of_each(&before) {
        let mut doc = before.clone();
        let mut history = History::new();
        history
            .execute(&mut doc, command.clone())
            .unwrap_or_else(|err| panic!("{command:?}: {err}"));
        let after = doc.clone();
        assert_ne!(after, before, "{command:?} changed nothing");
        assert_eq!(history.undo(&mut doc).unwrap(), Some(command.kind()));
        assert_eq!(doc, before, "undo of {command:?}");
        assert_eq!(history.redo(&mut doc).unwrap(), Some(command.kind()));
        assert_eq!(doc, after, "redo of {command:?}");
    }
}

#[test]
fn a_refused_command_changes_nothing() {
    let before = sample();
    let refused = [
        Command::RemoveObjects {
            ids: vec![ObjectId(42)],
        },
        Command::SetStitch {
            ids: vec![ObjectId(2)],
            stitch: StitchSpec::Fill(FillParams::default()),
        },
        Command::Transform {
            ids: vec![ObjectId(3)],
            op: TransformOp::Scale {
                center: Vec2::ZERO,
                sx: 2.0,
                sy: 2.0,
            },
        },
        Command::Reorder {
            order: vec![ObjectId(0)],
        },
        Command::Batch(vec![
            Command::Rename {
                id: ObjectId(0),
                name: "x".into(),
            },
            Command::RemoveObjects {
                ids: vec![ObjectId(42)],
            },
        ]),
    ];
    for command in refused {
        let mut doc = before.clone();
        let mut history = History::new();
        assert!(
            history.execute(&mut doc, command.clone()).is_err(),
            "{command:?}"
        );
        assert_eq!(doc, before, "{command:?}");
        assert_eq!(history.undo_kind(), None);
    }
}

#[test]
fn a_gesture_preview_records_one_step() {
    let before = sample();
    let mut doc = before.clone();
    let mut history = History::new();
    for dx in [1.0, 2.0, 3.0] {
        history
            .preview(
                &mut doc,
                Command::Transform {
                    ids: vec![ObjectId(0)],
                    op: TransformOp::Translate(Vec2::new(dx, 0.0)),
                },
            )
            .unwrap();
    }
    assert!(history.in_preview());
    assert!(history.commit(Some(CommandKind::Move)));
    let after = doc.clone();
    assert_eq!(history.undo(&mut doc).unwrap(), Some(CommandKind::Move));
    assert_eq!(doc, before);
    history.redo(&mut doc).unwrap();
    assert_eq!(doc, after);

    // Cancel puts the document back.
    history
        .preview(
            &mut doc,
            Command::Rename {
                id: ObjectId(1),
                name: "x".into(),
            },
        )
        .unwrap();
    history.cancel(&mut doc).unwrap();
    assert_eq!(doc, after);
    assert!(!history.in_preview());
}

#[test]
fn the_saved_state_follows_undo_and_redo() {
    let mut doc = sample();
    let mut history = History::new();
    assert!(history.is_saved());
    history
        .execute(
            &mut doc,
            Command::Rename {
                id: ObjectId(0),
                name: "a".into(),
            },
        )
        .unwrap();
    assert!(!history.is_saved());
    history.mark_saved();
    assert!(history.is_saved());
    history.undo(&mut doc).unwrap();
    assert!(!history.is_saved());
    history.redo(&mut doc).unwrap();
    assert!(history.is_saved());
}

#[test]
fn transforms_and_pick_follow_geometry() {
    let mut doc = sample();
    let before = doc.objects[1].clone();
    let rotated = before
        .transformed(&TransformOp::Rotate {
            center: Vec2::ZERO,
            deg: 90.0,
        })
        .unwrap();
    if let (
        ObjectBody::Shape { shape: a, .. },
        ObjectBody::Shape {
            shape: b, stitch, ..
        },
    ) = (&before.body, &rotated.body)
    {
        assert_eq!(
            b.nodes[0].pos,
            Vec2::new(-a.nodes[0].pos.y, a.nodes[0].pos.x)
        );
        if let (NodeKind::Curve { handle_out: x, .. }, NodeKind::Curve { handle_out: y, .. }) =
            (a.nodes[0].kind, b.nodes[0].kind)
        {
            assert_eq!(y, Vec2::new(-x.y, x.x));
        } else {
            panic!("curve");
        }
        if let StitchSpec::Fill(p) = stitch {
            assert_eq!(p.angle_deg, 135.0);
        } else {
            panic!("fill");
        }
    } else {
        panic!("shape");
    }
    let mirrored = rotated
        .transformed(&TransformOp::Mirror {
            axis: MirrorAxis::Horizontal,
            center: Vec2::ZERO,
        })
        .unwrap();
    if let ObjectBody::Shape {
        shape,
        stitch: StitchSpec::Fill(p),
        ..
    } = mirrored.body
    {
        assert_eq!(shape.nodes[0].pos, Vec2::new(0.0, 10.0));
        assert_eq!(p.angle_deg, 45.0);
    } else {
        panic!("fill");
    }
    assert!(
        doc.objects[3]
            .transformed(&TransformOp::Scale {
                center: Vec2::ZERO,
                sx: 2.0,
                sy: 2.0
            })
            .is_err()
    );
    assert_eq!(doc.pick(Vec2::new(-15.0, -10.0), 0.1), Some(ObjectId(0)));
    doc.objects.push(doc.objects[0].clone());
    doc.objects.last_mut().unwrap().id = ObjectId(4);
    assert_eq!(doc.pick(Vec2::new(-15.0, -10.0), 0.1), Some(ObjectId(4)));
    assert!(
        doc.pick_rect(ricuci_doc::Bounds {
            min: Vec2::new(-31.0, -21.0),
            max: Vec2::new(1.0, 1.0)
        })
        .contains(&ObjectId(0))
    );
    let hit = doc
        .pick_node(ObjectId(1), Vec2::new(10.0, 0.0), 0.1, true)
        .unwrap();
    assert_eq!(hit.part, ricuci_doc::NodePart::Node);
    let handle = doc
        .pick_node(
            ObjectId(1),
            Vec2::new(10.0, 5.522_847_498_307_934),
            0.1,
            true,
        )
        .unwrap();
    assert_eq!(handle.part, ricuci_doc::NodePart::HandleOut);
}

#[test]
fn history_discards_redo_and_limits_steps() {
    let mut doc = sample();
    let mut history = History::new();
    for i in 0..501 {
        history
            .execute(
                &mut doc,
                Command::Rename {
                    id: ObjectId(0),
                    name: i.to_string(),
                },
            )
            .unwrap();
    }
    for _ in 0..500 {
        assert!(history.undo(&mut doc).unwrap().is_some());
    }
    assert_eq!(history.undo(&mut doc).unwrap(), None);
    history
        .preview(
            &mut doc,
            Command::Rename {
                id: ObjectId(0),
                name: "preview".into(),
            },
        )
        .unwrap();
    history
        .execute(
            &mut doc,
            Command::Rename {
                id: ObjectId(0),
                name: "new".into(),
            },
        )
        .unwrap();
    assert_eq!(history.redo_kind(), None);
    history.undo(&mut doc).unwrap();
    assert_eq!(doc.objects[0].name, "0");
}

#[test]
fn command_errors_are_atomic() {
    use ricuci_doc::CommandError as E;
    let doc = sample();
    let mut invalid = doc.objects[0].clone();
    if let ObjectBody::Shape { shape, .. } = &mut invalid.body {
        shape.nodes.clear();
    }
    let cases = vec![
        (Command::RemoveObjects { ids: vec![] }, E::Empty),
        (
            Command::RemoveObjects {
                ids: vec![ObjectId(0), ObjectId(0)],
            },
            E::DuplicateId(ObjectId(0)),
        ),
        (
            Command::RemoveObjects {
                ids: vec![ObjectId(99)],
            },
            E::UnknownObject(ObjectId(99)),
        ),
        (
            Command::AddObjects {
                index: 99,
                objects: vec![doc.objects[0].clone()],
            },
            E::IndexOutOfRange,
        ),
        (
            Command::Reorder {
                order: vec![ObjectId(0)],
            },
            E::InvalidOrder,
        ),
        (
            Command::SetNodes {
                id: ObjectId(3),
                nodes: vec![],
                closed: false,
            },
            E::NotAShape(ObjectId(3)),
        ),
        (
            Command::SetStitch {
                ids: vec![ObjectId(2)],
                stitch: StitchSpec::Fill(FillParams::default()),
            },
            E::StitchNotAllowed(ObjectId(2)),
        ),
        (
            Command::Transform {
                ids: vec![ObjectId(3)],
                op: TransformOp::Scale {
                    center: Vec2::ZERO,
                    sx: 1.0,
                    sy: 1.0,
                },
            },
            E::ScaleStitchBlock(ObjectId(3)),
        ),
        (
            Command::ReplaceObjects {
                objects: vec![invalid],
            },
            E::TooFewNodes,
        ),
        (Command::SetNextId(0), E::InvalidParameter("next_id")),
        (
            Command::Transform {
                ids: vec![ObjectId(0)],
                op: TransformOp::Translate(Vec2::new(1e100, 0.0)),
            },
            E::OutOfRange,
        ),
        (
            Command::AddObjects {
                index: 0,
                objects: vec![doc.objects[0].clone(); 10_001],
            },
            E::TooManyObjects,
        ),
        (
            Command::SetNodes {
                id: ObjectId(0),
                nodes: vec![corner(0.0, 0.0); 200_001],
                closed: true,
            },
            E::TooManyNodes,
        ),
    ];
    for (command, error) in cases {
        let mut copy = doc.clone();
        assert_eq!(command.apply(&mut copy), Err(error));
        assert_eq!(copy, doc);
    }
}

#[test]
fn running_and_satin_selection_uses_width() {
    let mut doc = sample();
    let shape = Shape {
        nodes: vec![corner(0.0, 0.0), corner(10.0, 0.0)],
        closed: false,
    };
    doc.objects = vec![Object {
        id: ObjectId(0),
        name: "line".into(),
        thread: None,
        body: ObjectBody::Shape {
            shape: shape.clone(),
            stitch: StitchSpec::Running(RunningParams::default()),
            contours: Vec::new(),
            knockouts: Vec::new(),
        },
    }];
    assert_eq!(doc.pick(Vec2::new(5.0, 0.2), 0.3), Some(ObjectId(0)));
    assert_eq!(doc.pick(Vec2::new(5.0, 1.0), 0.3), None);
    doc.objects[0].body = ObjectBody::Shape {
        shape,
        stitch: StitchSpec::Satin(ricuci_doc::SatinParams {
            width: 4.0,
            ..Default::default()
        }),
        contours: Vec::new(),
        knockouts: Vec::new(),
    };
    assert_eq!(doc.pick(Vec2::new(5.0, 1.9), 0.0), Some(ObjectId(0)));
    assert_eq!(doc.pick(Vec2::new(5.0, 2.1), 0.0), None);
}

#[test]
fn edits_do_not_scan_or_copy_an_unrelated_million_point_block() {
    use std::time::{Duration, Instant};
    let mut doc = sample();
    if let ObjectBody::StitchBlock { points, .. } = &mut doc.objects[3].body {
        *points = vec![
            BlockPoint {
                pos: Vec2::ZERO,
                kind: BlockKind::Stitch
            };
            1_000_000
        ];
    } else {
        panic!("expected a stitch block");
    }
    let mut history = History::new();
    let start = Instant::now();
    for i in 0..200 {
        history
            .execute(
                &mut doc,
                Command::Rename {
                    id: ObjectId(0),
                    name: format!("name {i}"),
                },
            )
            .unwrap();
        history.undo(&mut doc).unwrap();
    }
    for _ in 0..200 {
        history
            .execute(
                &mut doc,
                Command::Transform {
                    ids: vec![ObjectId(0)],
                    op: TransformOp::Translate(Vec2::new(1.0, 0.0)),
                },
            )
            .unwrap();
        history.undo(&mut doc).unwrap();
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "unrelated block slowed edits to {elapsed:?}"
    );
}

/// The P6 commands refuse what ADR 0017 forbids, and leave the document as it
/// was.
#[test]
fn contours_knockouts_settings_and_blocks_are_checked() {
    let before = sample();
    let cut = |id: u64| Command::SetContours {
        id: ObjectId(id),
        contours: vec![Contour {
            shape: Shape::rect(Vec2::new(-20.0, -15.0), Vec2::new(-10.0, -5.0)),
            role: ContourRole::Cut,
        }],
    };
    let cases = [
        // Contours only on a fill.
        (cut(2), CommandError::StitchNotAllowed(ObjectId(2))),
        (cut(3), CommandError::NotAShape(ObjectId(3))),
        (
            Command::SetContours {
                id: ObjectId(0),
                contours: vec![Contour {
                    shape: Shape {
                        nodes: vec![corner(0.0, 0.0), corner(1.0, 1.0)],
                        closed: false,
                    },
                    role: ContourRole::Add,
                }],
            },
            CommandError::InvalidParameter("contours"),
        ),
        // No knockout of itself, none twice.
        (
            Command::SetKnockouts {
                id: ObjectId(0),
                knockouts: vec![ObjectId(0)],
            },
            CommandError::InvalidParameter("knockouts"),
        ),
        (
            Command::SetKnockouts {
                id: ObjectId(0),
                knockouts: vec![ObjectId(1), ObjectId(1)],
            },
            CommandError::InvalidParameter("knockouts"),
        ),
        (
            Command::SetSettings {
                settings: DocSettings {
                    overlap_mm: 10.0,
                    ..DocSettings::default()
                },
            },
            CommandError::InvalidParameter("overlap_mm"),
        ),
        (
            Command::SetBlockPoints {
                id: ObjectId(0),
                points: vec![],
            },
            CommandError::NotAStitchBlock(ObjectId(0)),
        ),
    ];
    for (command, error) in cases {
        let mut doc = before.clone();
        assert_eq!(command.apply(&mut doc), Err(error), "{command:?}");
        assert_eq!(doc, before, "{command:?}");
    }

    // An object with contours cannot become a satin.
    let mut doc = before.clone();
    cut(0).apply(&mut doc).unwrap();
    let with_contours = doc.clone();
    let satin = Command::SetStitch {
        ids: vec![ObjectId(0)],
        stitch: StitchSpec::default_for(StitchKind::Satin),
    };
    assert_eq!(
        satin.apply(&mut doc),
        Err(CommandError::StitchNotAllowed(ObjectId(0)))
    );
    assert_eq!(doc, with_contours);
    // The nodes of the contours count against the document limit.
    assert_eq!(doc.node_count(), before.node_count() + 4);
}
