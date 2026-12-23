// SPDX-License-Identifier: AGPL-3.0-or-later

//! Size and time of the PDFs of a large design. One test in its own binary:
//! other tests in parallel would disturb the clock.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use ricuci_doc::machine::{Command, MachineDesign, Record};
use ricuci_print::{
    Garment, Item, Paper, PlacementInput, PlacementLabels, PlacementOptions, Sheet, SheetFonts,
    SheetPage, Stroke, WorkSheetInput, WorkSheetLabels, placement_sheet, to_pdf, work_sheet,
};

const COLORS: [u32; 5] = [0x55_7F49, 0xD8_738D, 0xB0_4866, 0xD9_A033, 0x6B_4A2F];

fn fonts() -> SheetFonts<'static> {
    SheetFonts {
        body: include_bytes!("../../ricuci-app/assets/fonts/InstrumentSans-Regular.ttf"),
        title: include_bytes!("../../ricuci-text/fonts/InstrumentSerif-Regular.ttf"),
        mono: include_bytes!("../../ricuci-text/fonts/IBMPlexMono-Regular.ttf"),
    }
}

/// Rows of zigzag that fill `w` × `h` mm, centred, with `n` stitches in
/// `blocks` colours.
fn zigzag(w: f64, h: f64, n: usize, blocks: usize) -> MachineDesign {
    let per_block = n / blocks;
    let mut records = Vec::with_capacity(n + 2 * blocks);
    for i in 0..n {
        let t = i as f64 / (n - 1) as f64;
        let x = if i % 2 == 0 { -w / 2.0 } else { w / 2.0 };
        // Uneven, as real stitches: the file does not compress too well.
        let x = x * (1.0 - 0.3 * ((i * 7919 % 101) as f64 / 101.0) * f64::from(i > 1 && i + 2 < n));
        let (x, y) = (x * 10.0, (t - 0.5) * h * 10.0);
        if i > 0 && i % per_block == 0 && i / per_block < blocks {
            records.push(Record::new(x, y, Command::ColorChange));
        }
        records.push(Record::new(x, y, Command::Stitch));
    }
    MachineDesign {
        records,
        ..MachineDesign::default()
    }
}

/// Best of three runs: the first may wait for the machine.
fn best<T>(mut run: impl FnMut() -> T) -> (T, Duration) {
    let mut result = None;
    let mut time = Duration::MAX;
    for _ in 0..3 {
        let start = Instant::now();
        result = Some(run());
        time = time.min(start.elapsed());
    }
    (result.unwrap(), time)
}

fn fifty_thousand_stitches_are_fast_and_small() {
    let input = WorkSheetInput {
        paper: Paper::A4,
        labels: WorkSheetLabels::default(),
        name: "Rosa canina".into(),
        subtitle: "rosa-canina.pes".into(),
        design: zigzag(93.0, 111.0, 50_000, 5),
        block_colors: COLORS.to_vec(),
        specs: vec![("Punti".into(), "50.000".into())],
        threads: Vec::new(),
        notes: "Taglia i salti dopo il colore 01.".into(),
        parts: Vec::new(),
    };
    let (pdf, time) = best(|| to_pdf(&work_sheet(&input).unwrap(), &fonts()).unwrap());
    println!("work sheet, 50 000 stitches: {time:?}, {} bytes", pdf.len());
    assert!(pdf.len() < 2_000_000, "{}", pdf.len());

    let print = PlacementInput {
        options: PlacementOptions::default(),
        labels: PlacementLabels {
            up: "▲ ALTO".into(),
            control: "50 mm · controllo".into(),
            ..PlacementLabels::default()
        },
        caption: ["Rosa canina".into(), "93 × 111 MM".into()],
        garment: Garment::Chest,
        design: input.design,
        block_colors: COLORS.to_vec(),
        outlines: Vec::new(),
        hoop_mm: Some([130.0, 180.0]),
    };
    let (pdf, print_time) = best(|| to_pdf(&placement_sheet(&print).unwrap(), &fonts()).unwrap());
    println!(
        "1:1 print, 50 000 stitches: {print_time:?}, {} bytes",
        pdf.len()
    );
    assert!(pdf.len() < 2_000_000, "{}", pdf.len());
    // The budget is for release builds.
    if !cfg!(debug_assertions) {
        assert!(time < Duration::from_millis(150), "{time:?}");
        assert!(print_time < Duration::from_millis(150), "{print_time:?}");
    }
}

fn two_thousand_polylines_are_fast() {
    let items = (0..2000)
        .map(|i| Item::Polyline {
            points: (0..20)
                .map(|k| [f64::from(k) * 9.7, f64::from((i * 31 + k * 17) % 290)])
                .collect(),
            stroke: Stroke {
                rgb: COLORS[i as usize % 5],
                width_mm: 0.35,
                dash_mm: None,
            },
        })
        .collect();
    let sheet = Sheet {
        title: String::new(),
        pages: vec![SheetPage {
            size_mm: [210.0, 297.0],
            items,
        }],
    };
    let (pdf, time) = best(|| to_pdf(&sheet, &fonts()).unwrap());
    println!("2000 polylines: {time:?}, {} bytes", pdf.len());
    if !cfg!(debug_assertions) {
        assert!(time < Duration::from_millis(150), "{time:?}");
    }
}

#[test]
fn large_designs_stay_in_budget() {
    fifty_thousand_stitches_are_fast_and_small();
    two_thousand_polylines_are_fast();
}
