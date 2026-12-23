// SPDX-License-Identifier: AGPL-3.0-or-later

//! Compatibility of a design with a format and a hoop (ADR 0023, point 3).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_formats::compat::{Check, CheckKind, Compatibility, Verdict, compatibility};
use ricuci_formats::machines::BRAND_PRESETS;
use ricuci_formats::{
    Command, Format, Hoop, MachineDesign, Record, Thread, UnsupportedReason, WarningCode,
    WriteError, WriteOptions,
};

fn hoop(width_mm: u32, height_mm: u32) -> Hoop {
    Hoop {
        width: width_mm * 10,
        height: height_mm * 10,
        name: None,
    }
}

/// The outline of a `width` × `height` mm box centred on the origin, in 2 mm
/// stitches, once per colour.
fn outline(width: i32, height: i32, colors: usize) -> MachineDesign {
    let (x, y) = (width * 5, height * 5);
    let corners = [(-x, -y), (x, -y), (x, y), (-x, y), (-x, -y)];
    let mut records = vec![Record::new(f64::from(-x), f64::from(-y), Command::Jump)];
    for color in 0..colors {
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
        threads: vec![Thread::rgb(0); colors],
        ..MachineDesign::default()
    }
}

/// The checks with the hoop in the writer options too, as the app does.
fn check(design: &MachineDesign, format: Format, hoop: Option<&Hoop>) -> Compatibility {
    let options = WriteOptions {
        hoop: hoop.cloned(),
        ..WriteOptions::default()
    };
    compatibility(design, format, hoop, &options)
}

fn hoop_check(result: &Compatibility) -> &Check {
    let first = &result.checks[0];
    assert!(matches!(first.kind, CheckKind::Hoop { .. }), "{first:?}");
    first
}

/// The write check: always the last but one.
fn write_check(result: &Compatibility) -> &Check {
    let write = &result.checks[result.checks.len() - 2];
    assert!(matches!(write.kind, CheckKind::Write { .. }), "{write:?}");
    write
}

fn colors_check(result: &Compatibility) -> &Check {
    let last = result.checks.last().unwrap();
    assert!(matches!(last.kind, CheckKind::Colors { .. }), "{last:?}");
    last
}

#[test]
fn a_design_that_fits_is_ok() {
    let result = check(&outline(100, 60, 1), Format::Dst, Some(&hoop(100, 100)));
    assert_eq!(result.checks.len(), 3);
    assert_eq!(
        hoop_check(&result),
        &Check {
            kind: CheckKind::Hoop {
                design_mm: [100.0, 60.0],
                hoop_mm: [100.0, 100.0],
                turned: false,
            },
            verdict: Verdict::Ok,
        }
    );
    assert_eq!(
        write_check(&result),
        &Check {
            kind: CheckKind::Write {
                error: None,
                warnings: Vec::new(),
            },
            verdict: Verdict::Ok,
        }
    );
    assert_eq!(result.fit_percent, None);
    assert_eq!(result.verdict(), Verdict::Ok);
    assert!(result.can_send());
}

#[test]
fn a_design_that_fits_only_turned_is_a_warning() {
    let result = check(&outline(170, 120, 1), Format::Dst, Some(&hoop(130, 180)));
    let first = hoop_check(&result);
    assert_eq!(first.verdict, Verdict::Warning);
    assert!(matches!(first.kind, CheckKind::Hoop { turned: true, .. }));
    // As it is: 130 / 170 = 76.4 %.
    assert_eq!(result.fit_percent, Some(76));
    assert!(result.can_send());
}

#[test]
fn a_design_that_does_not_fit_is_blocked_with_a_scale() {
    let result = check(&outline(150, 200, 1), Format::Dst, Some(&hoop(130, 180)));
    let first = hoop_check(&result);
    assert_eq!(first.verdict, Verdict::Blocked);
    assert!(matches!(first.kind, CheckKind::Hoop { turned: false, .. }));
    // min(130 / 150, 180 / 200) = 86.6 %.
    assert_eq!(result.fit_percent, Some(86));
    assert_eq!(result.verdict(), Verdict::Blocked);
    assert!(!result.can_send());
}

#[test]
fn an_exact_percent_is_not_rounded_down() {
    // 0.29 × 100 is 28.999… in floating point.
    let result = check(&outline(100, 100, 1), Format::Dst, Some(&hoop(29, 29)));
    assert_eq!(result.fit_percent, Some(29));
    // A line has no width: only the height counts.
    let line = MachineDesign {
        records: vec![
            Record::new(0.0, 0.0, Command::Stitch),
            Record::new(0.0, 2000.0, Command::Stitch),
        ],
        ..MachineDesign::default()
    };
    let result = check(&line, Format::Dst, Some(&hoop(100, 100)));
    assert_eq!(result.fit_percent, Some(50));
}

#[test]
fn without_a_hoop_the_hoop_check_is_skipped() {
    let result = check(&outline(900, 900, 1), Format::Dst, None);
    assert_eq!(result.checks.len(), 2);
    write_check(&result);
    colors_check(&result);
    assert_eq!(result.fit_percent, None);
    assert!(result.can_send());
}

#[test]
fn a_writer_warning_is_a_warning() {
    let result = check(&outline(120, 120, 1), Format::Pes, Some(&hoop(100, 100)));
    let write = write_check(&result);
    assert_eq!(write.verdict, Verdict::Warning);
    let CheckKind::Write { error, warnings } = &write.kind else {
        panic!("{write:?}");
    };
    assert_eq!(*error, None);
    assert!(
        warnings.contains(&WarningCode::HoopFitExceeded),
        "{warnings:?}"
    );
}

#[test]
fn a_writer_error_blocks() {
    let result = check(
        &MachineDesign::default(),
        Format::Zhs,
        Some(&hoop(100, 100)),
    );
    // An empty design fits any hoop: only the write blocks it.
    assert_eq!(hoop_check(&result).verdict, Verdict::Ok);
    assert_eq!(result.fit_percent, None);
    assert_eq!(
        write_check(&result),
        &Check {
            kind: CheckKind::Write {
                error: Some(WriteError::Unsupported(UnsupportedReason::Empty)),
                warnings: Vec::new(),
            },
            verdict: Verdict::Blocked,
        }
    );
    assert_eq!(
        colors_check(&result).kind,
        CheckKind::Colors {
            kept: true,
            blocks: 0
        }
    );
    assert!(!result.can_send());

    let result = check(&outline(20, 20, 1), Format::Sew, None);
    assert!(matches!(
        write_check(&result).kind,
        CheckKind::Write {
            error: Some(WriteError::NotWritable(Format::Sew)),
            ..
        }
    ));
}

#[test]
fn a_coordinate_that_is_not_finite_blocks_without_a_scale() {
    let mut design = outline(20, 20, 1);
    design.records[0].x = f64::NEG_INFINITY;
    let result = check(&design, Format::Pes, Some(&hoop(100, 100)));
    assert_eq!(hoop_check(&result).verdict, Verdict::Blocked);
    assert_eq!(write_check(&result).verdict, Verdict::Blocked);
    assert_eq!(result.fit_percent, None);
}

#[test]
fn dst_and_exp_do_not_keep_the_colours() {
    let cases = [
        (Format::Dst, 2, false, Verdict::Warning),
        (Format::Dst, 1, false, Verdict::Ok),
        (Format::Exp, 2, false, Verdict::Warning),
        (Format::Pes, 2, true, Verdict::Ok),
    ];
    for (format, blocks, kept, verdict) in cases {
        let result = check(&outline(20, 20, blocks), format, None);
        assert_eq!(
            colors_check(&result),
            &Check {
                kind: CheckKind::Colors { kept, blocks },
                verdict,
            },
            "{format}"
        );
        assert!(result.can_send(), "{format}");
    }
}

#[test]
fn the_worst_verdict_wins() {
    let of = |verdicts: &[Verdict]| Compatibility {
        checks: verdicts
            .iter()
            .map(|&verdict| Check {
                kind: CheckKind::Colors {
                    kept: true,
                    blocks: 1,
                },
                verdict,
            })
            .collect(),
        fit_percent: None,
    };
    assert_eq!(of(&[]).verdict(), Verdict::Ok);
    let warning = of(&[Verdict::Warning, Verdict::Ok]);
    assert_eq!(warning.verdict(), Verdict::Warning);
    assert!(warning.can_send());
    let blocked = of(&[Verdict::Warning, Verdict::Blocked, Verdict::Ok]);
    assert_eq!(blocked.verdict(), Verdict::Blocked);
    assert!(!blocked.can_send());
}

#[test]
fn every_preset_writes_a_small_design_in_its_first_hoop() {
    let design = outline(20, 20, 1);
    for preset in &BRAND_PRESETS {
        let hoop = preset.hoops().first().map(|h| h.to_hoop());
        assert_eq!(hoop.is_some(), preset.hoop_brand.is_some(), "{}", preset.id);
        for format in preset.formats() {
            let result = check(&design, format, hoop.as_ref());
            assert!(result.can_send(), "{} {format}: {result:?}", preset.id);
            assert_eq!(result.fit_percent, None, "{} {format}", preset.id);
        }
    }
}
