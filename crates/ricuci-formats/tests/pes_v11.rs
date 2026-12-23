// SPDX-License-Identifier: AGPL-3.0-or-later

//! PES v11 (`#PES0110`) on the 36 samples of `samples/pe11/`: design texts and
//! threads from the v11 header, matched to the PEC colour blocks by the rule
//! of `spec/formats/pes-v11-objects.md` §2.
//!
//! Expected values: computed by the coordinator with the rule of §2 on the
//! samples, then checked against `samples/pe11/NOTE.txt` (base yellow, 15 red,
//! 01 with its five texts, 46 with the appliqué pseudo-threads 100–102).
//! Files without a palette (empty designs, or pattern tables before the
//! threads: 43, 44) keep the PEC chart threads, like the oracle.

#![allow(clippy::expect_used)]

mod common;

use common::golden::{Golden, golden_dir, workspace_root};
use ricuci_formats::{DesignInfo, Format, Thread, read};

/// `(rgb, catalog, description, brand)`.
type T = (
    u32,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
);

const YELLOW: T = (0xfff00c, "0608", Some("Sunshine"), Some("ISACORD"));
const RED: T = (0xff0000, "1306", Some("Devil Red"), Some("ISACORD"));
const GREEN: T = (0x11cc00, "5415", Some("Irish Green"), Some("ISACORD"));
/// Brother "Embroidery" chart thread: the name field holds PEC slot 20, whose
/// chart name is Black.
const BLACK: T = (0x000000, "900", Some("Black"), Some("EMBROIDERY"));
/// Appliqué pseudo-thread: code 100, colour 0, empty texts.
const APPLIQUE: T = (0x000000, "100", None, None);

/// Samples with a v11 palette, and the thread of each colour block after the
/// duplicate-colour rule of the converter (a change to the same colour
/// becomes a stop).
const EXPECTED: &[(&str, &[T])] = &[
    ("10-rect-fill.pes", &[YELLOW]),
    ("11-rect-density.pes", &[YELLOW]),
    ("12-rect-direction.pes", &[YELLOW]),
    ("13-rect-underlay-off.pes", &[YELLOW]),
    ("14-rect-pullcomp.pes", &[YELLOW]),
    ("15-rect-color.pes", &[RED]),
    ("16-rect-moved.pes", &[YELLOW]),
    ("17-rect-rotated.pes", &[YELLOW]),
    ("18-rect-scaled.pes", &[YELLOW]),
    ("19-rect-line-run.pes", &[GREEN]),
    ("19b-rect-line-run-pitch3.pes", &[GREEN]),
    ("20-rect-line-zigzag.pes", &[GREEN]),
    ("20b-rect-zigzag-4mm.pes", &[GREEN]),
    ("20c-rect-zigzag-underlay-off.pes", &[GREEN]),
    ("20d-rect-zigzag-density6.pes", &[GREEN]),
    ("21-ellipse-fill.pes", &[YELLOW]),
    ("22-outline-bezier.pes", &[GREEN]),
    ("23-rect-to-stitch.pes", &[YELLOW]),
    ("24-rect-satin-region.pes", &[YELLOW]),
    ("30-text-A.pes", &[BLACK]),
    ("31-text-AB.pes", &[BLACK]),
    ("32-text-A-font.pes", &[BLACK]),
    ("33-text-A-30mm.pes", &[BLACK]),
    ("34-text-on-path.pes", &[BLACK, YELLOW, GREEN]),
    ("35-text-truetype.pes", &[BLACK]),
    ("40-group.pes", &[YELLOW]),
    ("41-two-rects.pes", &[YELLOW]),
    ("42-two-rects-order.pes", &[YELLOW]),
    ("45-stippling.pes", &[YELLOW]),
    ("46-applique.pes", &[YELLOW, APPLIQUE]),
];

/// Samples without a usable palette: threads as the oracle reads them.
const FALLBACK: &[&str] = &[
    "00-empty.pes",
    "01-meta.pes",
    "02-hoop-130x180.pes",
    "43-prog-fill.pes",
    "44-motif-fill.pes",
    "47-template-image.pes",
];

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(workspace_root().join("samples").join("pe11").join(name)).expect("sample")
}

fn shape(t: &Thread) -> (u32, String, Option<String>, Option<String>) {
    (
        t.rgb,
        t.catalog.clone().unwrap_or_default(),
        t.description.clone(),
        t.brand.clone(),
    )
}

#[test]
fn threads_come_from_the_v11_palette() {
    if !common::private_samples() {
        common::note_skipped_samples();
        return;
    }
    let mut failures = Vec::new();
    for (name, expected) in EXPECTED {
        let design = read(Format::Pes, &sample(name)).expect(name);
        let actual: Vec<_> = design.threads.iter().map(shape).collect();
        let wanted: Vec<_> = expected
            .iter()
            .map(|&(rgb, cat, desc, brand)| {
                (
                    rgb,
                    cat.to_owned(),
                    desc.map(str::to_owned),
                    brand.map(str::to_owned),
                )
            })
            .collect();
        if actual != wanted {
            failures.push(format!("{name}: {actual:?}, expected {wanted:?}"));
        }
        if design.hoop.is_some() {
            failures.push(format!(
                "{name}: v11 hoop is TBD in the spec, got {:?}",
                design.hoop
            ));
        }
    }
    for name in FALLBACK {
        let design = read(Format::Pes, &sample(name)).expect(name);
        let golden = Golden::load(
            &golden_dir()
                .join("read")
                .join("pe11")
                .join(format!("{name}.txt")),
        );
        if design.threads != golden.design().threads {
            failures.push(format!("{name}: no palette, threads must be the oracle's"));
        }
    }
    common::report(
        "PES v11 threads",
        EXPECTED.len() + FALLBACK.len(),
        &failures,
    );
}

#[test]
fn design_texts_come_from_the_header() {
    if !common::private_samples() {
        common::note_skipped_samples();
        return;
    }
    let meta = read(Format::Pes, &sample("01-meta.pes")).expect("01-meta");
    assert_eq!(
        meta.info,
        DesignInfo {
            name: Some("TEST".into()),
            category: Some("CAT".into()),
            author: Some("AUT".into()),
            keywords: Some("KEY".into()),
            comments: Some("COM".into()),
        }
    );
    let base = read(Format::Pes, &sample("10-rect-fill.pes")).expect("10");
    assert_eq!(base.info, DesignInfo::default());
}
