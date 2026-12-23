// SPDX-License-Identifier: AGPL-3.0-or-later

//! DoD of P9: a batch of 100 files writes the files and a report of 100 rows
//! (ADR 0027). The bodies of `ricuci_app::convert` are slice U4.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use ricuci_app::convert::{output_files, report_csv, write_folder, zip};
use ricuci_formats::batch::{Options, Outcome, Target, convert};
use ricuci_formats::{
    Command, Format, Hoop, MachineDesign, Record, Thread, WriteOptions, detect, write,
};

fn hoop(width_mm: u32, height_mm: u32) -> Hoop {
    Hoop {
        width: width_mm * 10,
        height: height_mm * 10,
        name: Some(format!("{width_mm}x{height_mm}")),
    }
}

/// The outline of a `width` × `height` mm box in 2 mm stitches.
fn outline(width: i32, height: i32) -> MachineDesign {
    let (x, y) = (width * 5, height * 5);
    let corners = [(-x, -y), (x, -y), (x, y), (-x, y), (-x, -y)];
    let mut records = vec![Record::new(f64::from(-x), f64::from(-y), Command::Jump)];
    for side in corners.windows(2) {
        let ((ax, ay), (bx, by)) = (side[0], side[1]);
        let steps = ((bx - ax).abs() + (by - ay).abs()) / 20;
        for i in 1..=steps {
            records.push(Record::new(
                f64::from(ax + (bx - ax) * i / steps),
                f64::from(ay + (by - ay) * i / steps),
                Command::Stitch,
            ));
        }
    }
    MachineDesign {
        records,
        threads: vec![Thread::rgb(0x00E5_482D)],
        ..MachineDesign::default()
    }
}

fn file(format: Format, design: &MachineDesign) -> Vec<u8> {
    write(format, design, &WriteOptions::default())
        .unwrap()
        .bytes
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    (0..100)
        .map(|i| match i % 5 {
            0 => (
                format!("Piccolo {i}.dst"),
                file(Format::Dst, &outline(60, 40)),
            ),
            1 => (
                format!("medio-{i}.pes"),
                file(Format::Pes, &outline(120, 170)),
            ),
            2 => (
                format!("quasi-{i}.jef"),
                file(Format::Jef, &outline(140, 190)),
            ),
            3 => (
                format!("enorme-{i}.pes"),
                file(Format::Pes, &outline(300, 300)),
            ),
            _ => (format!("rotto-{i}.pes"), b"non un ricamo".to_vec()),
        })
        .collect()
}

#[test]
#[ignore = "P9 U4"]
fn a_hundred_files_are_written_with_a_report_of_a_hundred_rows() {
    let targets = [Target::Machine {
        name: "Brother Laboratorio".into(),
        format: Format::Pes,
        hoops: vec![hoop(100, 100), hoop(130, 180)],
    }];
    let reports: Vec<_> = inputs()
        .iter()
        .map(|(name, bytes)| convert(bytes, name, &targets, &Options::default()))
        .collect();
    let written = reports
        .iter()
        .filter(|r| matches!(r.outcome, Outcome::Done | Outcome::Changed))
        .count();
    assert_eq!(written, 60);

    let files = output_files(&reports, &targets);
    assert_eq!(files.len(), written);
    let names: BTreeSet<String> = files.iter().map(|f| f.name.to_lowercase()).collect();
    assert_eq!(names.len(), files.len(), "unique names");
    for f in &files {
        assert!(f.name.ends_with(".pes"), "{}", f.name);
        assert!(!f.name.contains(['/', '\\']), "{}", f.name);
        assert_eq!(detect(&f.bytes), Some(Format::Pes), "{}", f.name);
    }

    let csv = report_csv(&reports, &targets);
    assert_eq!(csv.lines().filter(|l| !l.trim().is_empty()).count(), 101);

    let dir = std::env::temp_dir().join(format!("ricuci-batch-dod-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let on_disk = write_folder(&files, &dir, false).unwrap();
    assert_eq!(on_disk.len(), written);
    for f in &files {
        assert_eq!(std::fs::read(dir.join(&f.name)).unwrap(), f.bytes);
    }
    // A second run refuses to replace without confirmation.
    assert!(write_folder(&files, &dir, false).is_err());
    let _ = std::fs::remove_dir_all(&dir);

    let archive = zip(&files, &csv);
    assert!(archive.starts_with(b"PK\x03\x04"));
    // End of central directory: the entry count is the files and the report.
    let end = archive
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .expect("end of central directory");
    let entries = u16::from_le_bytes([archive[end + 10], archive[end + 11]]);
    assert_eq!(usize::from(entries), written + 1);
}
