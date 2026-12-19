// SPDX-License-Identifier: AGPL-3.0-or-later

//! Memory of the history (second round of the P6 review, N6): an imported
//! block of 1.8 million records moved 60 times. Every step keeps the block
//! as it was; the history drops the oldest steps past
//! [`History::MAX_BYTES`]. The memory is the estimate of the history (the
//! records and nodes its commands hold, by length), checked here against
//! the size of the block.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::{
    BlockKind, BlockPoint, Command, Document, History, Object, ObjectBody, ObjectId, Thread,
    TransformOp, Vec2,
};

const MB: usize = 1 << 20;

#[test]
fn moving_a_large_block_keeps_the_history_bounded() {
    let points: Vec<BlockPoint> = (0..1_800_000u32)
        .map(|i| BlockPoint {
            pos: Vec2::new(f64::from(i % 1000) * 0.1, f64::from(i / 1000) * 0.01),
            kind: BlockKind::Stitch,
        })
        .collect();
    let mut doc = Document::new();
    doc.objects.push(Object {
        id: ObjectId(0),
        name: String::new(),
        thread: Some(Thread::rgb(1)),
        body: ObjectBody::StitchBlock {
            points,
            color_change_at: None,
        },
    });
    doc.next_id = 1;
    let block = 1_800_000 * size_of::<BlockPoint>();
    let mut history = History::new();
    for _ in 0..60 {
        history
            .execute(
                &mut doc,
                Command::Transform {
                    ids: vec![ObjectId(0)],
                    op: TransformOp::Translate(Vec2::new(1.0, 0.0)),
                },
            )
            .unwrap();
    }
    let held = history.held_bytes();
    eprintln!(
        "history of 60 moves of 1.8 M records: {} MB, a block is {} MB",
        held / MB,
        block / MB
    );
    assert!(held < 300 * MB, "{} MB", held / MB);
    assert!(held <= History::MAX_BYTES);
    // The newest steps are still there, and Undo works.
    let mut undone = 0u32;
    while history.undo(&mut doc).unwrap().is_some() {
        undone += 1;
    }
    // Every step held one copy of the block: the estimate counts it.
    assert!(
        held >= undone as usize * block,
        "{} MB for {undone} steps",
        held / MB
    );
    assert!(undone >= 4, "{undone} steps");
    let ObjectBody::StitchBlock { points, .. } = &doc.objects[0].body else {
        panic!();
    };
    assert_eq!(points[0].pos, Vec2::new(60.0 - f64::from(undone), 0.0));
}
