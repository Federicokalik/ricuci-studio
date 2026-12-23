// SPDX-License-Identifier: AGPL-3.0-or-later

//! Opening and saving machine files from bytes (ADR 0012, point 6).
//!
//! The samples come from the public corpus of `ricuci-formats`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ricuci_app::document::{self, OpenError};
use ricuci_app::editor::Editor;
use ricuci_doc::native::{SaveMeta, load, save};
use ricuci_formats::{Format, TrimMode, WRITABLE, WriteOptions};

/// A file of the public corpus of `ricuci-formats`.
fn corpus(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The three formats of the DoD, with their stitch count in the golden files.
const SAMPLES: [(&str, Format, usize); 3] = [
    ("lobster.pes", Format::Pes, 9_302),
    ("octopus.dst", Format::Dst, 30_939),
    ("unicorn-6x10.jef", Format::Jef, 38_967),
];

#[test]
fn pes_dst_and_jef_open_with_their_stitches() {
    for (name, format, stitches) in SAMPLES {
        let bytes = corpus(name);
        let opened = document::open(name, &bytes).unwrap();
        assert_eq!(opened.file_name, name);
        assert_eq!(opened.format, Some(format), "{name}");
        let editor = Editor::from_document(opened.document, opened.file_name, opened.format);
        assert_eq!(editor.mesh().stats.stitches, stitches, "{name}");
        // One stitch block per colour block of the file.
        assert_eq!(
            editor.document().objects.len(),
            editor.mesh().stats.colors,
            "{name}"
        );
    }
}

#[test]
fn the_content_decides_when_the_extension_does_not() {
    // PES has a signature: a wrong extension still opens it.
    let loaded = document::open("lobster.bin", &corpus("lobster.pes")).unwrap();
    assert_eq!(loaded.format, Some(Format::Pes));
    // DST has none: without its extension it is unknown.
    assert_eq!(
        document::open("octopus", &corpus("octopus.dst")).map(|d| d.format),
        Err(OpenError::UnknownFormat)
    );
}

#[test]
fn bad_files_give_an_error() {
    let too_large = vec![0u8; ricuci_formats::MAX_INPUT_LEN + 1];
    assert_eq!(
        document::open("big.dst", &too_large).map(|d| d.format),
        Err(OpenError::TooLarge)
    );
    assert!(matches!(
        document::open("short.pes", b"#PES0001"),
        Err(OpenError::Read(_))
    ));
}

#[test]
fn exporting_an_opened_file_gives_the_bytes_of_the_writer() {
    let bytes = corpus("unicorn-6x10.jef");
    let read = ricuci_formats::read(Format::Jef, &bytes).unwrap();
    let opened = document::open("unicorn-6x10.jef", &bytes).unwrap();
    let editor = Editor::from_document(opened.document, opened.file_name, opened.format);
    let date = "20261218120000";
    for format in WRITABLE {
        let saved = document::export(editor.output(), format, "Unicorno", date);
        let expected = ricuci_formats::write(
            format,
            &read,
            &WriteOptions {
                label: Some("Unicorno".to_owned()),
                date: Some(date.to_owned()),
                hoop: None,
                trims: TrimMode::default(),
            },
        );
        assert_eq!(saved, expected, "{format}");
    }
}

/// An EXP file of `records` stitches, each moving `dx` units (0.1 mm) right.
fn exp_line(records: usize, dx: i8) -> Vec<u8> {
    std::iter::repeat_n([dx as u8, 0u8], records)
        .flatten()
        .collect()
}

#[test]
fn designs_too_large_to_show_are_refused() {
    // 1000 steps of 12.7 mm: 12.7 m wide (security review of P4, finding 1).
    assert_eq!(
        document::open("wide.exp", &exp_line(1_000, 127)).map(|d| d.format),
        Err(OpenError::DesignTooLarge)
    );
    // More records than MAX_RECORDS in a 4 MB file (finding 2).
    let many = exp_line(ricuci_formats::MAX_RECORDS + 1, 0);
    assert_eq!(
        document::open("many.exp", &many).map(|d| d.format),
        Err(OpenError::DesignTooLarge)
    );
}

#[test]
fn a_native_file_saves_and_opens_again() {
    let opened = document::open("lobster.pes", &corpus("lobster.pes")).unwrap();
    let meta = SaveMeta {
        saved_at: "2026-12-19T10:30:00Z".to_owned(),
        app: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let bytes = save(&opened.document, &meta).unwrap();
    assert!(
        bytes.starts_with(b"{\"format\":\"ricuci\""),
        "a JSON envelope"
    );
    let reopened = document::open("lobster.ric", &bytes).unwrap();
    assert_eq!(reopened.format, None);
    assert_eq!(reopened.file_name, "lobster.ric");
    assert_eq!(reopened.document, opened.document);
    assert_eq!(load(&bytes).unwrap(), opened.document);
}

#[test]
fn a_far_design_is_centred_in_a_small_hoop() {
    use ricuci_doc::machine::{Command, MachineDesign, Record};
    // 10 mm of stitches 1.2 m from the origin (finding 1: the hoop used to
    // grow with the distance from the origin).
    let design = MachineDesign {
        records: vec![
            Record::new(12_000.0, 0.0, Command::Stitch),
            Record::new(12_100.0, 0.0, Command::Stitch),
        ],
        ..MachineDesign::default()
    };
    let doc = ricuci_doc::Document::from_machine(&design, document::block_name).unwrap();
    assert_eq!([doc.hoop.width_mm, doc.hoop.height_mm], [100.0, 100.0]);
    // Moved by whole tenths so that its centre is at the origin (P5).
    let bounds = Editor::from_document(doc, "far.dst".into(), Some(Format::Dst))
        .mesh()
        .bounds_mm;
    assert_eq!(bounds, Some([-5.0, 0.0, 5.0, 0.0]));
}

const LOGO_SVG: &str = r##"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
  <rect x="2" y="2" width="30" height="20" fill="#e5482d"/>
  <circle cx="45" cy="25" r="10" fill="#2f6fdb"/>
  <path d="M 2 35 L 58 35" stroke="#121210" stroke-width="0.4" fill="none"/>
  <text x="5" y="10">Ricuci</text>
</svg>"##;

#[test]
fn an_svg_opens_as_a_new_imported_design() {
    let opened = document::open("logo.svg", LOGO_SVG.as_bytes()).unwrap();
    assert!(opened.imported);
    assert_eq!(opened.format, None);
    assert!(
        opened.document.objects.len() >= 3,
        "{}",
        opened.document.objects.len()
    );
    assert!(opened.document.hoop.width_mm >= 60.0 && opened.document.hoop.height_mm >= 40.0);
    assert!(
        opened
            .svg_warnings
            .contains(&ricuci_doc::svg::SvgWarning::TextSkipped(1))
    );
    // Without the extension, the content says it is an SVG.
    let sniffed = document::open("disegno", LOGO_SVG.as_bytes()).unwrap();
    assert!(sniffed.imported);
    assert!(matches!(
        document::open("vuoto.svg", br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#),
        Err(document::OpenError::Svg(_))
    ));
}
