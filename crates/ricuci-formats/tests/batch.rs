// SPDX-License-Identifier: AGPL-3.0-or-later

//! P9 DoD: a batch of 100 files gives one report per file (ADR 0027).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_formats::batch::{MIN_FIT_PERCENT, Note, Options, Outcome, Target, convert};
use ricuci_formats::{
    Command, Format, Hoop, MachineDesign, Record, Thread, WriteOptions, detect, read, write,
};

fn hoop(width_mm: u32, height_mm: u32) -> Hoop {
    Hoop {
        width: width_mm * 10,
        height: height_mm * 10,
        name: Some(format!("{width_mm}x{height_mm}")),
    }
}

/// The outline of a `width` Ã— `height` mm box centred on the origin, in 2 mm
/// stitches, in two colours.
fn outline(width: i32, height: i32) -> MachineDesign {
    let (x, y) = (width * 5, height * 5);
    let corners = [(-x, -y), (x, -y), (x, y), (-x, y), (-x, -y)];
    let mut records = vec![Record::new(f64::from(-x), f64::from(-y), Command::Jump)];
    for color in 0..2 {
        if color > 0 {
            records.push(Record::new(
                f64::from(-x),
                f64::from(-y),
                Command::ColorChange,
            ));
        }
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
    }
    MachineDesign {
        records,
        threads: vec![Thread::rgb(0x00E5_482D), Thread::rgb(0x0012_1210)],
        ..MachineDesign::default()
    }
}

fn file(format: Format, design: &MachineDesign) -> Vec<u8> {
    write(format, design, &WriteOptions::default())
        .unwrap()
        .bytes
}

/// A Brother machine with the 100 Ã— 100 and 130 Ã— 180 fields.
fn brother() -> Target {
    Target::Machine {
        name: "Brother Laboratorio".into(),
        format: Format::Pes,
        hoops: vec![hoop(100, 100), hoop(130, 180)],
    }
}

/// The 100 inputs, five kinds in turn, with the outcome each must have.
fn inputs() -> Vec<(String, Vec<u8>, Outcome)> {
    (0..100)
        .map(|i| match i % 5 {
            0 => (
                format!("piccolo-{i}.dst"),
                file(Format::Dst, &outline(60, 40)),
                Outcome::Done,
            ),
            1 => (
                format!("medio-{i}.pes"),
                file(Format::Pes, &outline(120, 170)),
                Outcome::Done,
            ),
            2 => (
                format!("quasi-{i}.jef"),
                file(Format::Jef, &outline(140, 190)),
                Outcome::Changed,
            ),
            3 => (
                format!("enorme-{i}.pes"),
                file(Format::Pes, &outline(300, 300)),
                Outcome::NeedsSplit,
            ),
            _ => (
                format!("rotto-{i}.pes"),
                format!("non Ã¨ un ricamo {i}").into_bytes(),
                Outcome::Unreadable,
            ),
        })
        .collect()
}

#[test]
fn a_hundred_files_give_a_hundred_reports() {
    let targets = [brother()];
    let options = Options::default();
    let inputs = inputs();
    let reports: Vec<_> = inputs
        .iter()
        .map(|(name, bytes, _)| convert(bytes, name, &targets, &options))
        .collect();
    assert_eq!(reports.len(), 100);
    for ((name, _, expected), report) in inputs.iter().zip(&reports) {
        assert_eq!(&report.name, name);
        assert_eq!(report.outcome, *expected, "{name}: {report:?}");
        match report.outcome {
            Outcome::Done | Outcome::Changed => {
                assert_eq!(report.outputs.len(), 1, "{name}");
                let output = &report.outputs[0];
                assert_eq!(output.target, 0);
                assert_eq!(output.format, Format::Pes);
                assert_eq!(detect(&output.bytes), Some(Format::Pes), "{name}");
                let back = read(Format::Pes, &output.bytes).unwrap();
                let hoop = output.hoop.clone().expect("a machine target has a hoop");
                let size = back.extents();
                assert!(
                    size.width() <= f64::from(hoop.width)
                        && size.height() <= f64::from(hoop.height),
                    "{name}: {size:?} in {hoop:?}"
                );
                assert!(report.size.is_some() && report.stitches > 0, "{name}");
            }
            Outcome::NeedsSplit | Outcome::Unreadable | Outcome::PartlySkipped => {
                assert!(report.outputs.is_empty(), "{name}: {report:?}");
            }
        }
        match report.outcome {
            Outcome::Changed => {
                let percent = report
                    .notes
                    .iter()
                    .find_map(|n| match n {
                        Note::Scaled { target: 0, percent } => Some(*percent),
                        _ => None,
                    })
                    .expect("a scaled file says so");
                assert!(
                    (MIN_FIT_PERCENT..100).contains(&percent),
                    "{name}: {percent}"
                );
                assert_eq!(report.outputs[0].scale_percent, percent);
            }
            Outcome::NeedsSplit => assert!(
                report.notes.contains(&Note::TooLarge { target: 0 }),
                "{name}: {report:?}"
            ),
            Outcome::Unreadable => assert!(
                report.notes.iter().any(|n| matches!(n, Note::Read(_))),
                "{name}: {report:?}"
            ),
            _ => {}
        }
    }
    // Same input, same report and same bytes.
    for (name, bytes, _) in inputs.iter().take(5) {
        assert_eq!(
            convert(bytes, name, &targets, &options),
            convert(bytes, name, &targets, &options)
        );
    }
}

#[test]
fn a_format_target_is_written_when_the_machine_refuses() {
    let design = file(Format::Pes, &outline(300, 300));
    let targets = [brother(), Target::Format(Format::Dst)];
    let report = convert(&design, "enorme.pes", &targets, &Options::default());
    assert_eq!(report.outcome, Outcome::PartlySkipped, "{report:?}");
    assert_eq!(report.outputs.len(), 1);
    assert_eq!(report.outputs[0].target, 1);
    assert_eq!(report.outputs[0].format, Format::Dst);
    assert_eq!(report.outputs[0].scale_percent, 100);
}

#[test]
fn filler_thread_is_informative_and_writer_changes_are_reported() {
    let source = file(Format::Dst, &outline(60, 40));
    let report = convert(
        &source,
        "input.dst",
        &[Target::Format(Format::Pes)],
        &Options::default(),
    );
    assert_eq!(report.outcome, Outcome::Done);
    assert!(report.notes.contains(&Note::Warning {
        target: 0,
        code: ricuci_formats::WarningCode::FillerThread
    }));
    let mut design = outline(20, 20);
    design
        .records
        .insert(1, Record::new(-100.0, -100.0, Command::Trim));
    let report = ricuci_formats::batch::convert_design(
        &design,
        None,
        "x",
        &[Target::Format(Format::Zhs)],
        &Options::default(),
    );
    assert_eq!(report.outcome, Outcome::Changed);
    assert!(report.notes.iter().any(|n| matches!(
        n,
        Note::Warning {
            code: ricuci_formats::WarningCode::TrimDropped,
            ..
        }
    )));
}

#[test]
fn turned_hoop_owned_colours_and_no_colors() {
    let design = outline(170, 120);
    let targets = [brother(), Target::Format(Format::Dst)];
    let options = Options {
        owned_threads: Some(vec![0x00ff0000]),
        ..Options::default()
    };
    let report = ricuci_formats::batch::convert_design(&design, None, "x", &targets, &options);
    assert!(report.notes.contains(&Note::FitsTurned { target: 0 }));
    assert!(report.notes.contains(&Note::ColorsReplaced {
        target: 0,
        count: 2
    }));
    assert!(report.notes.contains(&Note::NoColors { target: 1 }));
    assert_eq!(report.outcome, Outcome::Changed);
}

#[test]
fn too_many_owned_threads_keep_the_colours_of_the_file() {
    use ricuci_formats::batch::{MAX_OWNED_THREADS, convert_design};
    let design = outline(40, 40);
    let owned: Vec<u32> = (0..=MAX_OWNED_THREADS as u32).map(|i| i * 16).collect();
    let options = Options {
        owned_threads: Some(owned.clone()),
        ..Options::default()
    };
    let targets = [Target::Format(Format::Pes), Target::Format(Format::Jef)];
    let report = convert_design(&design, Some(Format::Dst), "a.dst", &targets, &options);
    let skipped = report
        .notes
        .iter()
        .filter(|n| matches!(n, Note::OwnedSkipped { owned: o } if *o == owned.len()))
        .count();
    assert_eq!(
        skipped, 1,
        "one note per file, not per target: {:?}",
        report.notes
    );
    assert!(
        !report
            .notes
            .iter()
            .any(|n| matches!(n, Note::ColorsReplaced { .. }))
    );
    assert_eq!(report.outputs.len(), 2);
}

#[test]
fn a_few_owned_threads_replace_once_per_colour() {
    use ricuci_formats::batch::convert_design;
    let design = outline(40, 40);
    let options = Options {
        owned_threads: Some(vec![0x00FF_0000, 0x0000_0000]),
        ..Options::default()
    };
    let targets = [Target::Format(Format::Pes), Target::Format(Format::Jef)];
    let report = convert_design(&design, Some(Format::Dst), "a.dst", &targets, &options);
    let replaced = report
        .notes
        .iter()
        .filter(|n| matches!(n, Note::ColorsReplaced { count: 2, .. }))
        .count();
    assert_eq!(replaced, 2, "{:?}", report.notes);
}
