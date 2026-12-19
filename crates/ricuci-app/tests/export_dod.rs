// SPDX-License-Identifier: AGPL-3.0-or-later

//! P5 DoD: a rectangle, an ellipse and a curve drawn from scratch export to
//! PES and DST and read back with the same stitches (ADR 0013).
//!
//! The objects come from the same commands the tools give. «Same stitches»:
//! the needle points (`Stitch` records) are the same, in the same order, and
//! the colour changes are as many. DST splits long jumps into several records
//! and has no trims of its own: jumps and trims are not compared.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_app::mesh::fnv1a;
use ricuci_doc::machine::Command as Machine;
use ricuci_doc::{
    Command, Document, FillParams, History, MachineDesign, Node, NodeKind, Object, ObjectBody,
    RunningParams, Shape, StitchCache, StitchSpec, Thread, Vec2,
};
use ricuci_formats::{Format, TrimMode, WriteOptions};

/// The three objects of the DoD, added with one command each.
fn drawn() -> Document {
    let mut doc = Document::new();
    let mut history = History::new();
    let objects = [
        (
            "Rettangolo 1",
            0x00E5_482D,
            Shape::rect(Vec2::new(-35.0, 5.0), Vec2::new(-5.0, 25.0)),
            StitchSpec::Fill(FillParams::default()),
        ),
        (
            "Ellisse 2",
            0x002E_5FB8,
            Shape::ellipse(Vec2::new(20.0, 15.0), 15.0, 10.0),
            StitchSpec::Fill(FillParams {
                angle_deg: 135.0,
                ..FillParams::default()
            }),
        ),
        (
            "Linea 3",
            0x0055_7F49,
            Shape {
                nodes: [(-35.0, -30.0), (-15.0, -10.0), (5.0, -30.0), (30.0, -15.0)]
                    .into_iter()
                    .map(|(x, y)| Node::new(Vec2::new(x, y), NodeKind::Auto))
                    .collect(),
                closed: false,
            },
            StitchSpec::Running(RunningParams::default()),
        ),
    ];
    for (name, rgb, shape, stitch) in objects {
        let id = doc.new_ids(1)[0];
        let index = doc.objects.len();
        history
            .execute(
                &mut doc,
                Command::AddObjects {
                    index,
                    objects: vec![Object {
                        id,
                        name: name.into(),
                        thread: Some(Thread::rgb(rgb)),
                        body: ObjectBody::Shape {
                            shape,
                            stitch,
                            contours: Vec::new(),
                            knockouts: Vec::new(),
                        },
                    }],
                },
            )
            .unwrap();
    }
    doc
}

fn needle_points(design: &MachineDesign) -> Vec<(i64, i64)> {
    design
        .records
        .iter()
        .filter(|r| r.command == Machine::Stitch)
        .map(|r| (r.x.round() as i64, r.y.round() as i64))
        .collect()
}

fn colour_changes(design: &MachineDesign) -> usize {
    design
        .records
        .iter()
        .filter(|r| r.command == Machine::ColorChange)
        .count()
}

#[test]
fn drawn_shapes_export_to_pes_and_dst_and_read_back_the_same() {
    let doc = drawn();
    let output = doc.to_machine(&mut StitchCache::new());
    assert!(output.skipped.is_empty(), "{:?}", output.skipped);
    assert_eq!(output.spans.len(), 3);
    let points = needle_points(&output.design);
    assert!(points.len() > 500, "{} stitches", points.len());

    for format in [Format::Pes, Format::Dst] {
        let written = ricuci_formats::write(
            format,
            &output.design,
            &WriteOptions {
                label: Some("DoD".into()),
                date: None,
                hoop: None,
                trims: TrimMode::default(),
            },
        )
        .unwrap();
        let read = ricuci_formats::read(format, &written.bytes).unwrap();
        assert_eq!(needle_points(&read), points, "{format}");
        assert_eq!(colour_changes(&read), 2, "{format}");
    }
}

#[test]
fn the_export_of_the_drawn_shapes_is_deterministic() {
    let output = drawn().to_machine(&mut StitchCache::new());
    let mut bytes = Vec::new();
    for r in &output.design.records {
        bytes.extend_from_slice(&r.x.to_bits().to_le_bytes());
        bytes.extend_from_slice(&r.y.to_bits().to_le_bytes());
        bytes.push(r.command as u8);
    }
    assert_eq!(fnv1a(&bytes), EXPORT_HASH, "update only on purpose");
}

/// Hash of the records of [`drawn`]; D2 writes the value.
const EXPORT_HASH: u64 = 2_616_294_703_225_346_506;
