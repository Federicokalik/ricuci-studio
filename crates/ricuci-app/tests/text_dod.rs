// SPDX-License-Identifier: AGPL-3.0-or-later

//! P7 DoD (ADR 0019): a name on an arc exports to PES and DST and reads back
//! with the same stitches; the `.ric` keeps the text object exactly.
//!
//! «Same stitches» as in `export_dod.rs`: the needle points, in order, and
//! the colour changes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::machine::Command as Machine;
use ricuci_doc::{
    BuiltinFont, Command, Document, FontRef, History, MachineDesign, Object, ObjectBody, Placement,
    SatinFillParams, StitchCache, TextLayout, TextObject, TextSpec, TextStitch, Thread, Vec2,
};
use ricuci_formats::{Format, TrimMode, WriteOptions};

/// «Giulia» in Bebas Neue, 18 mm, on an arc of 35 %, satin, added with one
/// command as the lettering page does.
fn name_on_arc() -> Document {
    let mut doc = Document::new();
    let id = doc.new_ids(1)[0];
    let text = TextObject {
        spec: TextSpec {
            text: "Giulia".into(),
            font: FontRef::Builtin(BuiltinFont::BebasNeue),
            height_mm: 18.0,
            spacing_mm: 0.0,
            kerning: true,
            layout: TextLayout::Line { curvature: 0.35 },
            tie_letters: true,
        },
        stitch: TextStitch::Satin(SatinFillParams::default()),
        placement: Placement {
            origin: Vec2::ZERO,
            angle_deg: 0.0,
        },
    };
    History::new()
        .execute(
            &mut doc,
            Command::AddObjects {
                index: 0,
                objects: vec![Object {
                    id,
                    name: "Testo 1".into(),
                    thread: Some(Thread::rgb(0x001F_2E5A)),
                    body: ObjectBody::Text(text),
                }],
            },
        )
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
#[ignore = "P7 D"]
fn a_name_on_an_arc_exports_to_pes_and_dst_and_reads_back_the_same() {
    let doc = name_on_arc();
    let output = doc.to_machine(&mut StitchCache::new());
    assert!(output.skipped.is_empty(), "{:?}", output.skipped);
    let points = needle_points(&output.design);
    assert!(points.len() > 300, "{} stitches", points.len());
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
    }
}

#[test]
#[ignore = "P7 D"]
fn a_name_on_an_arc_survives_the_ric_file() {
    let doc = name_on_arc();
    let meta = ricuci_doc::native::SaveMeta {
        saved_at: "2026-12-22T00:00:00Z".into(),
        app: "test".into(),
    };
    let bytes = ricuci_doc::native::save(&doc, &meta).unwrap();
    assert_eq!(ricuci_doc::native::load(&bytes).unwrap(), doc);
}
