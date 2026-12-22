// SPDX-License-Identifier: AGPL-3.0-or-later

//! P8 DoD (ADR 0023): sending writes the right format for the chosen
//! machine.
//!
//! For every brand preset: the file goes to a temporary folder with the
//! format's extension, the bytes on disk are the writer's, the format reads
//! them back (and recognises its signature when it has one) with the same
//! needle points, and PES and JEF declare the machine's hoop. A file that is
//! already there is never replaced without asking.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ricuci_app::send::{self, Destination, SendError};
use ricuci_doc::machine::Command as Machine;
use ricuci_doc::{
    Command, Document, FillParams, History, MachineDesign, Node, NodeKind, Object, ObjectBody,
    RunningParams, Shape, StitchCache, StitchSpec, Thread, Vec2,
};
use ricuci_formats::Format;
use ricuci_formats::machines::BRAND_PRESETS;

const NAME: &str = "Rosa canina";
const DATE: &str = "20261222120000";

fn design() -> Document {
    let mut doc = Document::new();
    let ids = doc.new_ids(2);
    let objects = vec![
        Object {
            id: ids[0],
            name: "Petalo".into(),
            thread: Some(Thread::rgb(0x00D8_738D)),
            body: ObjectBody::Shape {
                shape: Shape::rect(Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0)),
                stitch: StitchSpec::Fill(FillParams::default()),
                contours: Vec::new(),
                knockouts: Vec::new(),
            },
        },
        Object {
            id: ids[1],
            name: "Stelo".into(),
            thread: Some(Thread::rgb(0x0055_7F49)),
            body: ObjectBody::Shape {
                shape: Shape {
                    nodes: [(-15.0, -15.0), (0.0, -18.0), (15.0, -15.0)]
                        .into_iter()
                        .map(|(x, y)| Node::new(Vec2::new(x, y), NodeKind::Auto))
                        .collect(),
                    closed: false,
                },
                stitch: StitchSpec::Running(RunningParams::default()),
                contours: Vec::new(),
                knockouts: Vec::new(),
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

/// A fresh empty folder under the system's temporary folder.
fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-send-dod-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
#[ignore = "P8 I"]
fn every_preset_gets_its_format() {
    let output = design().to_machine(&mut StitchCache::new());
    let want = needle_points(&output.design);
    for preset in &BRAND_PRESETS {
        let format = preset.format;
        let hoop = preset.hoops().first().map(|h| h.to_hoop());
        let file = send::machine_file(&output, NAME, DATE, format, hoop.as_ref()).unwrap();
        let extension = format!(".{}", format.extension());
        assert!(
            file.name.ends_with(&extension),
            "{}: {}",
            preset.id,
            file.name
        );

        let dir = temp_folder(preset.id);
        let names = send::write_files(
            std::slice::from_ref(&file),
            &Destination::Folder(dir.clone()),
            false,
        )
        .unwrap();
        assert_eq!(names, vec![file.name.clone()]);
        let on_disk = std::fs::read(dir.join(&file.name)).unwrap();
        assert_eq!(on_disk, file.bytes, "{}", preset.id);

        if let Some(sniffed) = ricuci_formats::detect(&on_disk) {
            assert_eq!(sniffed, format, "{}", preset.id);
        }
        let read = ricuci_formats::read(format, &on_disk).unwrap();
        let got = needle_points(&read);
        assert_eq!(got.len(), want.len(), "{}", preset.id);
        for (g, w) in got.iter().zip(&want) {
            assert!(
                (g.0 - w.0).abs() <= 1 && (g.1 - w.1).abs() <= 1,
                "{}",
                preset.id
            );
        }
        if matches!(format, Format::Pes | Format::Jef) {
            let declared = read.hoop.unwrap();
            let chosen = hoop.unwrap();
            assert_eq!(
                (declared.width, declared.height),
                (chosen.width, chosen.height),
                "{}",
                preset.id
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
#[ignore = "P8 I"]
fn an_existing_file_is_replaced_only_when_asked() {
    let output = design().to_machine(&mut StitchCache::new());
    let file = send::machine_file(&output, NAME, DATE, Format::Pes, None).unwrap();
    let dir = temp_folder("exists");
    let destination = Destination::Folder(dir.clone());
    send::write_files(std::slice::from_ref(&file), &destination, false).unwrap();
    std::fs::write(dir.join(&file.name), b"old").unwrap();
    assert_eq!(
        send::write_files(std::slice::from_ref(&file), &destination, false),
        Err(SendError::Exists(vec![file.name.clone()]))
    );
    assert_eq!(std::fs::read(dir.join(&file.name)).unwrap(), b"old");
    send::write_files(std::slice::from_ref(&file), &destination, true).unwrap();
    assert_eq!(std::fs::read(dir.join(&file.name)).unwrap(), file.bytes);
    let _ = std::fs::remove_dir_all(&dir);
}
