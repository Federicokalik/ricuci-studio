// SPDX-License-Identifier: AGPL-3.0-or-later

//! P8 DoD (ADR 0024): the 1:1 placement print is to scale. The paper test is
//! the user's, in the live run; here the numbers of the sheet and of the PDF.
//!
//! - the sheet: A4 page, the 40 mm design is 40 mm, the hoop field is
//!   100 × 100 mm, the control segment is 50 mm;
//! - the PDF: the page is 595.2756 × 841.8898 pt, `/PrintScaling /None`,
//!   the control segment is 141.7323 pt (or 50 units under a
//!   `72 / 25.4` scale), the same bytes on two runs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_doc::machine::{Command, MachineDesign, Record};
use ricuci_print::{
    Item, PathEl, PlacementInput, PlacementLabels, PlacementOptions, SheetFonts, placement_sheet,
    to_pdf,
};

const THREAD: u32 = 0x00D8_738D;

fn fonts() -> SheetFonts<'static> {
    SheetFonts {
        body: include_bytes!("../../ricuci-app/assets/fonts/InstrumentSans-Regular.ttf"),
        title: include_bytes!("../../ricuci-text/fonts/InstrumentSerif-Regular.ttf"),
        mono: include_bytes!("../../ricuci-text/fonts/IBMPlexMono-Regular.ttf"),
    }
}

/// The outline of a 40 mm square centred on the needle, 0.1 mm, y down.
fn square() -> MachineDesign {
    let corners = [
        (-200.0, -200.0),
        (200.0, -200.0),
        (200.0, 200.0),
        (-200.0, 200.0),
    ];
    let mut records = vec![Record::new(-200.0, -200.0, Command::Jump)];
    for (x, y) in corners.iter().cycle().skip(1).take(4) {
        records.push(Record::new(*x, *y, Command::Stitch));
    }
    MachineDesign {
        records,
        threads: vec![ricuci_doc::Thread::rgb(THREAD)],
        ..MachineDesign::default()
    }
}

fn input() -> PlacementInput {
    PlacementInput {
        options: PlacementOptions::default(),
        labels: PlacementLabels {
            up: "▲ ALTO".into(),
            needle_center: "centro ago".into(),
            control: "50 mm · controllo".into(),
            print_at_100: "Stampa al 100 %".into(),
            paper_line: "{paper} · SCALA 1:1".into(),
            page: "Foglio {page} di {pages}".into(),
        },
        caption: ["Quadrato".into(), "40 × 40 MM".into()],
        garment: ricuci_print::Garment::Free,
        design: square(),
        block_colors: vec![THREAD],
        outlines: Vec::new(),
        hoop_mm: Some([100.0, 100.0]),
    }
}

fn bbox(points: impl Iterator<Item = [f64; 2]>) -> [f64; 4] {
    points.fold(
        [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
        |[a, b, c, d], [x, y]| [a.min(x), b.min(y), c.max(x), d.max(y)],
    )
}

fn path_points(path: &[PathEl]) -> Vec<[f64; 2]> {
    path.iter()
        .flat_map(|el| match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => vec![p],
            PathEl::CubicTo(a, b, c) => vec![a, b, c],
            PathEl::Close => vec![],
        })
        .collect()
}

#[test]
#[ignore = "P8 R"]
fn the_sheet_is_to_scale() {
    let sheet = placement_sheet(&input()).unwrap();
    assert_eq!(sheet.pages.len(), 1);
    let page = &sheet.pages[0];
    assert_eq!(page.size_mm, [210.0, 297.0]);

    let design = bbox(page.items.iter().flat_map(|item| match item {
        Item::Polyline { points, stroke } if stroke.rgb == THREAD => points.clone(),
        _ => Vec::new(),
    }));
    assert!((design[2] - design[0] - 40.0).abs() < 1e-9, "{design:?}");
    assert!((design[3] - design[1] - 40.0).abs() < 1e-9, "{design:?}");

    let segment = page.items.iter().any(|item| match item {
        Item::Path {
            path,
            stroke: Some(_),
            ..
        } => match path.as_slice() {
            [PathEl::MoveTo(a), PathEl::LineTo(b)] => {
                (a[1] - b[1]).abs() < 1e-9 && ((b[0] - a[0]).abs() - 50.0).abs() < 1e-9
            }
            _ => false,
        },
        _ => false,
    });
    assert!(segment, "a 50 mm control segment");

    let hoop = page.items.iter().any(|item| match item {
        Item::Path {
            path,
            stroke: Some(_),
            ..
        } => {
            let b = bbox(path_points(path).into_iter());
            ((b[2] - b[0]) - 100.0).abs() < 1e-9 && ((b[3] - b[1]) - 100.0).abs() < 1e-9
        }
        _ => false,
    });
    assert!(hoop, "the 100 × 100 mm hoop field");
}

/// The numbers after `key` in `pdf`, up to `count`.
fn numbers_after(pdf: &[u8], key: &[u8], count: usize) -> Vec<f64> {
    let at = pdf
        .windows(key.len())
        .position(|w| w == key)
        .unwrap_or_else(|| panic!("{} missing", String::from_utf8_lossy(key)));
    let rest = String::from_utf8_lossy(&pdf[at + key.len()..at + key.len() + 120]).into_owned();
    rest.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter(|s| !s.is_empty())
        .take(count)
        .map(|s| s.parse().unwrap())
        .collect()
}

/// Every content stream, inflated when it is compressed.
fn streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = pdf[from..].windows(6).position(|w| w == b"stream") {
        let mut start = from + i + 6;
        if pdf.get(start) == Some(&b'\r') {
            start += 1;
        }
        if pdf.get(start) == Some(&b'\n') {
            start += 1;
        }
        let Some(len) = pdf[start..].windows(9).position(|w| w == b"endstream") else {
            break;
        };
        let raw = &pdf[start..start + len];
        let data =
            miniz_oxide::inflate::decompress_to_vec_zlib(raw).unwrap_or_else(|_| raw.to_vec());
        out.push(data);
        from = start + len + 9;
    }
    out
}

/// A `m` … `l` pair in a content stream with the same y and this length.
fn has_horizontal_segment(stream: &[u8], length: f64) -> bool {
    let text = String::from_utf8_lossy(stream);
    let tokens: Vec<&str> = text.split_ascii_whitespace().collect();
    let mut last_move: Option<(f64, f64)> = None;
    for w in tokens.windows(3) {
        let (Ok(x), Ok(y)) = (w[0].parse::<f64>(), w[1].parse::<f64>()) else {
            continue;
        };
        match w[2] {
            "m" => last_move = Some((x, y)),
            "l" => {
                if let Some((mx, my)) = last_move
                    && (my - y).abs() < 0.01
                    && ((x - mx).abs() - length).abs() < 0.01
                {
                    return true;
                }
                last_move = None;
            }
            _ => {}
        }
    }
    false
}

#[test]
#[ignore = "P8 R"]
fn the_pdf_is_to_scale_and_deterministic() {
    let sheet = placement_sheet(&input()).unwrap();
    let pdf = to_pdf(&sheet, &fonts()).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    let media = numbers_after(&pdf, b"/MediaBox", 4);
    assert!((media[2] - media[0] - 595.2756).abs() < 0.01, "{media:?}");
    assert!((media[3] - media[1] - 841.8898).abs() < 0.01, "{media:?}");
    assert!(
        pdf.windows(b"/PrintScaling /None".len())
            .any(|w| w == b"/PrintScaling /None")
    );
    let found = streams(&pdf).iter().any(|s| {
        has_horizontal_segment(s, 50.0 * 72.0 / 25.4)
            || (has_horizontal_segment(s, 50.0) && String::from_utf8_lossy(s).contains("2.83464"))
    });
    assert!(found, "the control segment in the content stream");
    assert_eq!(pdf, to_pdf(&sheet, &fonts()).unwrap(), "same bytes");
}
