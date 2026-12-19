// SPDX-License-Identifier: AGPL-3.0-or-later

//! P5 DoD: Undo and Redo have a test for every command (ADR 0013).
//!
//! For each command: apply → Undo gives back the document before, bit for bit;
//! Redo gives the document after, bit for bit. [`one_of_each`] has an
//! exhaustive `match`: a new variant of `Command` does not compile until it has
//! a case here.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::{
    BlockKind, BlockPoint, Command, CommandKind, Document, FillParams, History, HoopSize,
    MirrorAxis, Node, NodeKind, Object, ObjectBody, ObjectId, RunningParams, Shape, StitchKind,
    StitchSpec, Thread, TransformOp, Vec2,
};

fn corner(x: f64, y: f64) -> Node {
    Node::new(Vec2::new(x, y), NodeKind::Corner)
}

/// A document with a filled rectangle, a filled ellipse, an open running
/// line and an imported stitch block.
fn sample() -> Document {
    let shape = |id: u64, nodes: Vec<Node>, closed: bool, stitch: StitchSpec| Object {
        id: ObjectId(id),
        name: format!("o{id}"),
        thread: Some(Thread::rgb(0x0000_00FF * (id as u32 + 1))),
        body: ObjectBody::Shape {
            shape: Shape { nodes, closed },
            stitch,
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
    ];
    doc.next_id = 4;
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
            order: vec![ObjectId(3), ObjectId(1), ObjectId(0), ObjectId(2)],
        },
        Command::SetHoop {
            hoop: HoopSize::new(130.0, 180.0),
        },
        Command::ReplaceObjects {
            objects: vec![replaced],
        },
        Command::SetNextId(99),
        Command::Batch(vec![
            Command::Rename {
                id: ObjectId(1),
                name: "Ellisse".into(),
            },
            Command::RemoveObjects {
                ids: vec![ObjectId(2)],
            },
        ]),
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
            | Command::Batch(_) => {}
        }
    }
    commands
}

#[test]
#[ignore = "P5 D1"]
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
#[ignore = "P5 D1"]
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
#[ignore = "P5 D1"]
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
#[ignore = "P5 D1"]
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
