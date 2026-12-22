// SPDX-License-Identifier: AGPL-3.0-or-later

//! P8 DoD (ADR 0022), the file side: the parts of a divided design written
//! as PES and DST read back with the same needle points within 0.1 mm. The
//! recomposition of the parts is in `crates/ricuci-doc/tests/split.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::machine::Command as Machine;
use ricuci_doc::split::{self, SplitOptions};
use ricuci_doc::{
    BlockKind, BlockPoint, Command, Document, FillParams, History, MachineDesign, Object,
    ObjectBody, Shape, StitchCache, StitchSpec, Thread, Vec2,
};
use ricuci_formats::{Format, WriteOptions};

/// A 250 × 70 mm band and a stitch block across it: two parts on a
/// 130 × 180 mm hoop.
fn design() -> Document {
    let mut doc = Document::new();
    let ids = doc.new_ids(2);
    let objects = vec![
        Object {
            id: ids[0],
            name: "Fascia".into(),
            thread: Some(Thread::rgb(0x00D8_738D)),
            body: ObjectBody::Shape {
                shape: Shape::rect(Vec2::new(-125.0, -35.0), Vec2::new(125.0, 35.0)),
                stitch: StitchSpec::Fill(FillParams::default()),
                contours: Vec::new(),
                knockouts: Vec::new(),
            },
        },
        Object {
            id: ids[1],
            name: "Blocco".into(),
            thread: Some(Thread::rgb(0x002E_4F8F)),
            body: ObjectBody::StitchBlock {
                points: (0..=120)
                    .map(|i| BlockPoint {
                        pos: Vec2::new(-120.0 + 2.0 * f64::from(i), 40.0),
                        kind: BlockKind::Stitch,
                    })
                    .collect(),
                color_change_at: None,
            },
        },
    ];
    History::new()
        .execute(&mut doc, Command::AddObjects { index: 0, objects })
        .unwrap();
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

#[test]
#[ignore = "P8 D"]
fn parts_written_as_pes_and_dst_read_back_within_a_tenth() {
    let doc = design();
    let plan = split::split(&doc, &mut StitchCache::new(), &SplitOptions::default()).unwrap();
    assert_eq!(plan.parts.len(), 2);
    for part in &plan.parts {
        let output = part.document.to_machine(&mut StitchCache::new());
        let want = needle_points(&output.design);
        assert!(!want.is_empty());
        for format in [Format::Pes, Format::Dst] {
            let written =
                ricuci_formats::write(format, &output.design, &WriteOptions::default()).unwrap();
            let read = ricuci_formats::read(format, &written.bytes).unwrap();
            let got = needle_points(&read);
            assert_eq!(got.len(), want.len(), "{format}");
            for (g, w) in got.iter().zip(&want) {
                assert!(
                    (g.0 - w.0).abs() <= 1 && (g.1 - w.1).abs() <= 1,
                    "{format}: {g:?} {w:?}"
                );
            }
        }
    }
}
