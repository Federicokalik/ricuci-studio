// SPDX-License-Identifier: AGPL-3.0-or-later

//! The PDFs of the work sheet and of the placement print: embedded fonts,
//! texts on the page, several sheets, copies, errors, size and time.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use ricuci_doc::machine::{Command, MachineDesign, Record};
use ricuci_print::{
    Align, CONTROL_SEGMENT_MM, FontRole, Garment, Item, MAX_PAGES, PT_PER_MM, Paper, PartSection,
    PathEl, PlacementInput, PlacementLabels, PlacementOptions, PrintError, Sheet, SheetFonts,
    SheetPage, Stroke, TILE_OVERLAP_MM, ThreadRow, WorkSheetInput, WorkSheetLabels,
    placement_sheet, to_pdf, work_sheet,
};
use skrifa::MetadataProvider as _;
use skrifa::instance::{LocationRef, Size};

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

fn placement(design: MachineDesign, options: PlacementOptions) -> PlacementInput {
    PlacementInput {
        options,
        labels: PlacementLabels {
            up: "▲ ALTO".into(),
            needle_center: "centro ago".into(),
            control: "50 mm · controllo".into(),
            print_at_100: "Stampa al 100 %, senza adattare alla pagina".into(),
            paper_line: "{paper} · SCALA 1:1".into(),
            page: "Foglio {page} di {pages}".into(),
        },
        caption: [
            "Rosa canina".into(),
            "93 × 111 MM · 11.864 PT · TELAIO 130 × 180 · PETTO".into(),
        ],
        garment: Garment::Chest,
        design,
        block_colors: COLORS.to_vec(),
        outlines: Vec::new(),
        hoop_mm: None,
    }
}

fn work(threads: usize, notes: &str) -> WorkSheetInput {
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    WorkSheetInput {
        paper: Paper::A4,
        labels: WorkSheetLabels {
            head: "Ricuci · scheda di lavoro".into(),
            number: "#".into(),
            thread: "Filo".into(),
            code: "Codice".into(),
            stitches: "Punti".into(),
            meters: "Metri".into(),
            notes: "NOTE PER CHI RICAMA".into(),
            part: "Parte {n} di {count}".into(),
            page: "Pagina {page} di {pages}".into(),
        },
        name: "Rosa canina".into(),
        subtitle: "rosa-canina.pes · 13/12/2026".into(),
        design: zigzag(93.0, 111.0, 2000, 5),
        block_colors: COLORS.to_vec(),
        specs: vec![
            pair("Misure", "93 × 111 mm"),
            pair("Punti", "11.864"),
            pair("Tempo", "circa 24 min"),
            pair("Macchina", "La Brother del laboratorio"),
            pair("Telaio", "130 × 180 mm"),
            pair("Tessuto", "Cotone pesante, tinto in capo"),
            pair("Stabilizzatore", "Strappabile medio, due strati"),
            pair("Ago", "75/11"),
            pair("Spolina", "Bianca, 60 wt"),
        ],
        threads: (0..threads)
            .map(|i| ThreadRow {
                rgb: COLORS[i % COLORS.len()],
                name: format!("Rosa antico chiarissimo numero {i} con un nome assai più lungo"),
                code: format!("10{i:02}"),
                stitches: 1234 * (i + 1),
                meters: 5.25 * (i + 1) as f64,
            })
            .collect(),
        notes: notes.into(),
        parts: Vec::new(),
    }
}

/// Every stream, inflated, in file order.
fn streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let find = |from: usize, key: &[u8]| {
        pdf[from..]
            .windows(key.len())
            .position(|w| w == key)
            .map(|i| from + i)
    };
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = find(from, b"\nstream\n") {
        let start = i + 8;
        let end = find(start, b"\nendstream").unwrap();
        out.push(miniz_oxide::inflate::decompress_to_vec_zlib(&pdf[start..end]).unwrap());
        from = end;
    }
    out
}

fn count(pdf: &[u8], key: &str) -> usize {
    pdf.windows(key.len())
        .filter(|w| *w == key.as_bytes())
        .count()
}

/// The box of a text, from the real font: `[x0, y0, x1, y1]`, page mm.
fn text_box(item: &Item) -> Option<[f64; 4]> {
    let Item::Text {
        at,
        size_pt,
        font,
        align,
        text,
        ..
    } = item
    else {
        return None;
    };
    let all = fonts();
    let bytes = match font {
        FontRole::Body => all.body,
        FontRole::Title => all.title,
        FontRole::Mono => all.mono,
    };
    let face = skrifa::FontRef::new(bytes).unwrap();
    let glyphs = face.glyph_metrics(Size::new(*size_pt as f32), LocationRef::default());
    let map = face.charmap();
    let width: f64 = text
        .chars()
        .map(|c| {
            let glyph = map.map(c).or_else(|| map.map('?')).unwrap();
            f64::from(glyphs.advance_width(glyph).unwrap()) / PT_PER_MM
        })
        .sum();
    let left = match align {
        Align::Left => at[0],
        Align::Center => at[0] - width / 2.0,
        Align::Right => at[0] - width,
    };
    let em = size_pt / PT_PER_MM;
    Some([left, at[1] - 0.8 * em, left + width, at[1] + 0.25 * em])
}

/// Every text lies on the page, `margin` mm from its edges.
fn assert_texts_on_page(sheet: &Sheet, margin: f64) {
    for (n, page) in sheet.pages.iter().enumerate() {
        for item in &page.items {
            let Some([x0, y0, x1, y1]) = text_box(item) else {
                continue;
            };
            assert!(
                x0 >= margin - 0.01
                    && y0 >= margin - 0.01
                    && x1 <= page.size_mm[0] - margin + 0.01
                    && y1 <= page.size_mm[1] - margin + 1.0,
                "page {n}: {item:?} at {:?}",
                [x0, y0, x1, y1]
            );
        }
    }
}

/// No two texts of a page share more than a hair of paper.
fn assert_texts_apart(sheet: &Sheet) {
    for page in &sheet.pages {
        let boxes: Vec<_> = page
            .items
            .iter()
            .filter_map(|i| text_box(i).map(|b| (b, i)))
            .collect();
        for (i, (a, first)) in boxes.iter().enumerate() {
            for (b, second) in &boxes[i + 1..] {
                let x = a[2].min(b[2]) - a[0].max(b[0]);
                let y = a[3].min(b[3]) - a[1].max(b[1]);
                assert!(x < 0.2 || y < 0.6, "{first:?} over {second:?}");
            }
        }
    }
}

fn texts(page: &SheetPage) -> Vec<&str> {
    page.items
        .iter()
        .filter_map(|i| match i {
            Item::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn one_text(text: &str, font: FontRole) -> Sheet {
    Sheet {
        title: "Prova (è)".into(),
        pages: vec![SheetPage {
            size_mm: [210.0, 297.0],
            items: vec![Item::Text {
                at: [20.0, 20.0],
                size_pt: 12.0,
                font,
                rgb: 0,
                align: Align::Left,
                text: text.into(),
            }],
        }],
    }
}

/// `<glyph> <utf-16>` pairs of the only `ToUnicode` map.
fn to_unicode(pdf: &[u8]) -> BTreeMap<u16, char> {
    let map = streams(pdf)
        .into_iter()
        .find(|s| s.windows(11).any(|w| w == b"beginbfchar"))
        .unwrap();
    String::from_utf8(map)
        .unwrap()
        .lines()
        .skip_while(|l| !l.ends_with("beginbfchar"))
        .filter_map(|l| {
            let (a, b) = l.strip_prefix('<')?.strip_suffix('>')?.split_once("> <")?;
            let code = u32::from_str_radix(b, 16).ok()?;
            Some((u16::from_str_radix(a, 16).ok()?, char::from_u32(code)?))
        })
        .collect()
}

#[test]
fn only_the_fonts_in_use_are_embedded() {
    let pdf = to_pdf(&one_text("Ciao", FontRole::Mono), &fonts()).unwrap();
    assert_eq!(count(&pdf, "/FontFile2"), 1);
    assert_eq!(count(&pdf, "/ToUnicode"), 1);
    assert!(
        streams(&pdf).iter().any(|s| s == fonts().mono),
        "the whole font file"
    );

    let pdf = to_pdf(&work_sheet(&work(3, "Nota")).unwrap(), &fonts()).unwrap();
    assert_eq!(count(&pdf, "/FontFile2"), 3);
    assert_eq!(count(&pdf, "/ToUnicode"), 3);
    assert_eq!(count(&pdf, "/Identity-H"), 3);
    assert_eq!(count(&pdf, "/CreationDate") + count(&pdf, "/ModDate"), 0);
    assert_eq!(count(&pdf, "/Producer (Ricuci Studio)"), 1);
    assert_eq!(count(&pdf, "/Title (Rosa canina)"), 1);

    // No text, no font.
    let blank = Sheet {
        title: String::new(),
        pages: vec![SheetPage {
            size_mm: [10.0, 10.0],
            items: Vec::new(),
        }],
    };
    let none = SheetFonts {
        body: &[],
        title: &[],
        mono: &[],
    };
    assert_eq!(count(&to_pdf(&blank, &none).unwrap(), "/FontFile2"), 0);
}

#[test]
fn accents_print_and_a_missing_character_is_a_question_mark() {
    for role in [FontRole::Body, FontRole::Title, FontRole::Mono] {
        let pdf = to_pdf(&one_text("è à × €漢", role), &fonts()).unwrap();
        let map = to_unicode(&pdf);
        let mut shown: Vec<char> = map.values().copied().collect();
        shown.sort_unstable();
        assert_eq!(shown, [' ', '?', '×', 'à', 'è', '€'], "{role:?}");
        // The codes of the text, read back through the map.
        let face = skrifa::FontRef::new(match role {
            FontRole::Body => fonts().body,
            FontRole::Title => fonts().title,
            FontRole::Mono => fonts().mono,
        })
        .unwrap();
        for (glyph, ch) in map {
            assert_eq!(face.charmap().map(ch).unwrap().to_u32(), u32::from(glyph));
        }
    }
}

#[test]
fn alignment_uses_the_measured_width() {
    let mut sheet = one_text("ABCD", FontRole::Mono);
    let mut x = Vec::new();
    for want in [Align::Left, Align::Center, Align::Right] {
        if let Item::Text { align, .. } = &mut sheet.pages[0].items[0] {
            *align = want;
        }
        let pdf = to_pdf(&sheet, &fonts()).unwrap();
        let content = streams(&pdf).remove(0);
        let text = String::from_utf8_lossy(&content).into_owned();
        let tokens: Vec<&str> = text.split_ascii_whitespace().collect();
        let td = tokens.iter().position(|t| *t == "Td").unwrap();
        x.push(tokens[td - 2].parse::<f64>().unwrap());
    }
    // Four glyphs of 0.6 em at 12 pt: 28.8 pt.
    assert!((x[0] - x[1] - 14.4).abs() < 0.002, "{x:?}");
    assert!((x[0] - x[2] - 28.8).abs() < 0.002, "{x:?}");
}

#[test]
fn a_long_work_sheet_stays_on_its_pages() {
    let notes = "Intelaia al centro, segno a 65 mm dal bordo sinistro. Fori sotto il centro già \
                 calcolati: non aggiungere topping. "
        .repeat(60);
    for paper in [Paper::A4, Paper::Letter] {
        let mut input = work(12, &notes);
        input.paper = paper;
        let sheet = work_sheet(&input).unwrap();
        assert!(sheet.pages.len() > 1);
        assert!(sheet.pages.iter().all(|p| p.size_mm == paper.size_mm()));
        assert_texts_on_page(&sheet, 13.9);
        assert_texts_apart(&sheet);
        let all: Vec<&str> = sheet.pages.iter().flat_map(texts).collect();
        for n in 1..=12 {
            assert!(all.contains(&format!("{n:02}").as_str()), "row {n}");
        }
        assert!(all.contains(&"14.808") && all.contains(&"63,0"));
        let words = |s: &str| s.split_whitespace().filter(|w| *w == "topping.").count();
        assert_eq!(all.iter().map(|s| words(s)).sum::<usize>(), 60);
        let last = format!("Pagina {0} di {0}", sheet.pages.len());
        assert!(texts(sheet.pages.last().unwrap()).contains(&last.as_str()));
        to_pdf(&sheet, &fonts()).unwrap();
    }
}

#[test]
fn a_typical_work_sheet_is_one_page() {
    let sheet = work_sheet(&work(5, "Taglia i salti dopo il colore 01.")).unwrap();
    assert_eq!(sheet.pages.len(), 1);
    assert_texts_on_page(&sheet, 13.9);
    assert_texts_apart(&sheet);
}

#[test]
fn a_divided_design_has_a_section_per_part() {
    let mut input = work(5, "");
    input.name = "Un nome di disegno davvero lungo che non entra in una riga sola".into();
    input.parts = (0..4)
        .map(|_| PartSection {
            design: zigzag(100.0, 60.0, 300, 2),
            block_colors: vec![0x00D8_738D, 0x002E_4F8F],
            instruction: "Sposta il telaio di 90 mm a destra e allinea le croci. ".repeat(3),
        })
        .collect();
    let sheet = work_sheet(&input).unwrap();
    assert_texts_on_page(&sheet, 13.9);
    assert_texts_apart(&sheet);
    let all: Vec<&str> = sheet.pages.iter().flat_map(texts).collect();
    for n in 1..=4 {
        assert!(all.contains(&format!("Parte {n} di 4").as_str()));
    }

    input.parts = vec![input.parts[0].clone(); 400];
    assert_eq!(work_sheet(&input), Err(PrintError::TooManyPages));
}

/// The points of the crosses drawn by the join marks: paths of two crossed
/// strokes of 6 mm.
fn crosses(page: &SheetPage) -> Vec<[f64; 2]> {
    page.items
        .iter()
        .filter_map(|i| match i {
            Item::Path { path, .. } => match path.as_slice() {
                [
                    PathEl::MoveTo(a),
                    PathEl::LineTo(b),
                    PathEl::MoveTo(_),
                    PathEl::LineTo(_),
                ] if (b[0] - a[0] - 6.0).abs() < 1e-9 => Some([a[0] + 3.0, a[1]]),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_design_larger_than_the_paper_spans_several_sheets() {
    let input = placement(zigzag(300.0, 200.0, 4000, 5), PlacementOptions::default());
    let sheet = placement_sheet(&input).unwrap();
    assert_eq!(sheet.pages.len(), 2);
    assert_texts_on_page(&sheet, 8.0);
    // Two sheets side by side: the common strip is 10 mm wide.
    let [a, b] = [crosses(&sheet.pages[0]), crosses(&sheet.pages[1])];
    assert_eq!((a.len(), b.len()), (4, 4));
    let step = 210.0 - 16.0 - TILE_OVERLAP_MM;
    for p in &a {
        assert!(
            b.iter()
                .any(|q| (p[0] - q[0] - step).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9),
            "{p:?} on the other sheet"
        );
    }
    // Put side by side, the sheets give back the 300 mm.
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    for (n, page) in sheet.pages.iter().enumerate() {
        for item in &page.items {
            if let Item::Polyline { points, .. } = item {
                for p in points {
                    assert!(p[0] >= 7.99 && p[0] <= 202.01 && p[1] >= 7.99, "{p:?}");
                    low = low.min(p[0] + step * n as f64);
                    high = high.max(p[0] + step * n as f64);
                }
            }
        }
        let number = format!("Foglio {} di 2", n + 1);
        assert!(texts(page).contains(&number.as_str()));
    }
    assert!((high - low - 300.0).abs() < 1e-6, "{low} {high}");

    let huge = placement(zigzag(5000.0, 5000.0, 100, 1), PlacementOptions::default());
    assert_eq!(placement_sheet(&huge), Err(PrintError::TooManyPages));
}

/// Centres of the needle marks: circles of 1.6 mm, not their white edge.
fn needles(page: &SheetPage) -> Vec<[f64; 2]> {
    page.items
        .iter()
        .filter_map(|i| match i {
            Item::Path {
                path,
                fill: None,
                stroke: Some(stroke),
            } if stroke.rgb != 0xFF_FFFF => match path.as_slice() {
                [PathEl::MoveTo(p), PathEl::CubicTo(..), ..] => Some([p[0] - 1.6, p[1]]),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn four_copies_have_a_centre_each() {
    for paper in [Paper::A4, Paper::Letter] {
        let options = PlacementOptions {
            copies: 4,
            paper,
            ..PlacementOptions::default()
        };
        let sheet = placement_sheet(&placement(zigzag(60.0, 80.0, 500, 3), options)).unwrap();
        assert_eq!(sheet.pages.len(), 1);
        assert_eq!(sheet.pages[0].size_mm, paper.size_mm());
        assert_texts_on_page(&sheet, 8.0);
        assert_texts_apart(&sheet);
        let [w, h] = paper.size_mm();
        let centres = needles(&sheet.pages[0]);
        let mut quarters: Vec<_> = centres
            .iter()
            .map(|c| (c[0] > w / 2.0, c[1] > h / 2.0))
            .collect();
        quarters.sort_unstable();
        quarters.dedup();
        assert_eq!((centres.len(), quarters.len()), (4, 4));

        // A design larger than a quarter prints once.
        let sheet = placement_sheet(&placement(zigzag(150.0, 80.0, 500, 3), options)).unwrap();
        assert_eq!(needles(&sheet.pages[0]).len(), 1);
    }
}

#[test]
fn one_copy_on_letter_is_centred_and_measures_50_mm() {
    let options = PlacementOptions {
        paper: Paper::Letter,
        ..PlacementOptions::default()
    };
    let sheet = placement_sheet(&placement(zigzag(93.0, 111.0, 500, 5), options)).unwrap();
    assert_texts_on_page(&sheet, 8.0);
    assert_texts_apart(&sheet);
    let page = &sheet.pages[0];
    let centre = needles(page)[0];
    assert!((centre[0] - 107.95).abs() < 1e-9 && (centre[1] - 127.7).abs() < 1e-9);
    let segments = page.items.iter().filter(|i| {
        matches!(i, Item::Path { path, .. } if matches!(path.as_slice(),
            [PathEl::MoveTo(a), PathEl::LineTo(b)]
                if a[1] == b[1] && (b[0] - a[0] - CONTROL_SEGMENT_MM).abs() < 1e-9))
    });
    assert_eq!(segments.count(), 1);
    assert!(texts(page).iter().any(|t| t.starts_with("LETTER · ")));
}

#[test]
fn options_switch_the_parts_off() {
    let bare = PlacementOptions {
        axes: false,
        hoop: false,
        ruler: false,
        labels: false,
        colors: false,
        ..PlacementOptions::default()
    };
    let mut input = placement(zigzag(40.0, 40.0, 100, 2), bare);
    input.hoop_mm = Some([400.0, 400.0]);
    let sheet = placement_sheet(&input).unwrap();
    assert_eq!(sheet.pages.len(), 1);
    assert_eq!(texts(&sheet.pages[0]).len(), 2, "the advice and the paper");
}

#[test]
fn outlines_turn_from_y_up_to_the_page() {
    let options = PlacementOptions {
        outline_only: true,
        ..PlacementOptions::default()
    };
    let mut input = placement(zigzag(40.0, 40.0, 100, 2), options);
    // The tip of the triangle is up.
    input.outlines = vec![vec![[-10.0, 0.0], [10.0, 0.0], [0.0, 30.0]]];
    let sheet = placement_sheet(&input).unwrap();
    let lines: Vec<_> = sheet.pages[0]
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Polyline { points, .. } => Some(points.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        lines,
        [vec![
            [95.0, 136.5],
            [115.0, 136.5],
            [105.0, 106.5],
            [95.0, 136.5]
        ]]
    );

    // Without outlines the stitches print in one grey.
    input.outlines.clear();
    let sheet = placement_sheet(&input).unwrap();
    for item in &sheet.pages[0].items {
        if let Item::Polyline { stroke, .. } = item {
            assert!(!COLORS.contains(&stroke.rgb));
        }
    }
}

#[test]
fn the_same_sheet_gives_the_same_bytes() {
    let make = || {
        let work = work_sheet(&work(5, "Nota")).unwrap();
        let print = placement_sheet(&placement(
            zigzag(300.0, 200.0, 900, 5),
            PlacementOptions::default(),
        ))
        .unwrap();
        [
            to_pdf(&work, &fonts()).unwrap(),
            to_pdf(&print, &fonts()).unwrap(),
        ]
    };
    let [a, b] = make();
    assert_eq!([&a, &b], [&make()[0], &make()[1]]);
    let id = |pdf: &[u8]| {
        let at = pdf.windows(3).rposition(|w| w == b"/ID").unwrap();
        pdf[at..at + 80].to_vec()
    };
    assert_ne!(id(&a), id(&b), "the identifier follows the content");
}

#[test]
fn a_broken_font_is_an_error() {
    let sheet = one_text("Ciao", FontRole::Body);
    let good = fonts();
    let mut bad_offset = good.body.to_vec();
    // Offset of the first table, beyond the end.
    bad_offset[20..24].copy_from_slice(&[0x7F; 4]);
    let cuts: [&[u8]; 5] = [
        &[],
        b"not a font",
        &good.body[..64],
        &good.body[..good.body.len() / 2],
        &bad_offset,
    ];
    for body in cuts {
        let fonts = SheetFonts { body, ..good };
        assert_eq!(
            to_pdf(&sheet, &fonts),
            Err(PrintError::Font(FontRole::Body))
        );
    }
}

#[test]
fn numbers_that_are_not_finite_are_an_error() {
    for bad in [f64::NAN, f64::INFINITY, f64::MAX] {
        let stroke = Stroke {
            rgb: 0,
            width_mm: 0.3,
            dash_mm: None,
        };
        let items = [
            Item::Polyline {
                points: vec![[0.0, 0.0], [bad, 1.0]],
                stroke,
            },
            Item::Path {
                path: vec![PathEl::MoveTo([1.0, bad])],
                fill: Some(0),
                stroke: None,
            },
            Item::Path {
                path: vec![PathEl::MoveTo([1.0, 1.0]), PathEl::LineTo([2.0, 2.0])],
                fill: None,
                stroke: Some(Stroke {
                    width_mm: bad,
                    ..stroke
                }),
            },
            Item::Text {
                at: [bad, 0.0],
                size_pt: 9.0,
                font: FontRole::Body,
                rgb: 0,
                align: Align::Left,
                text: "a".into(),
            },
        ];
        for item in items {
            let sheet = Sheet {
                title: String::new(),
                pages: vec![SheetPage {
                    size_mm: [210.0, 297.0],
                    items: vec![item],
                }],
            };
            assert_eq!(to_pdf(&sheet, &fonts()), Err(PrintError::NonFinite));
        }
    }
    let mut input = work(1, "");
    input.design.records[3].x = f64::NAN;
    assert_eq!(work_sheet(&input), Err(PrintError::NonFinite));
    let mut input = placement(zigzag(40.0, 40.0, 100, 1), PlacementOptions::default());
    input.design.records[3].y = f64::INFINITY;
    assert_eq!(placement_sheet(&input), Err(PrintError::NonFinite));
}

#[test]
fn too_many_pages_are_an_error() {
    let page = SheetPage {
        size_mm: [210.0, 297.0],
        items: Vec::new(),
    };
    let mut sheet = Sheet {
        title: String::new(),
        pages: vec![page; MAX_PAGES],
    };
    assert!(to_pdf(&sheet, &fonts()).is_ok());
    sheet.pages.push(sheet.pages[0].clone());
    assert_eq!(to_pdf(&sheet, &fonts()), Err(PrintError::TooManyPages));
}
