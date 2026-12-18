// SPDX-License-Identifier: AGPL-3.0-or-later

//! Opening and saving machine files from bytes (ADR 0012, point 6).
//!
//! The samples come from the public corpus of `ricuci-formats`. Slice F
//! removes the `#[ignore]` (`docs/plans/P4-specs/files.md`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ricuci_app::document::{self, OpenError};
use ricuci_app::mesh;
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
#[ignore = "P4 F: open"]
fn pes_dst_and_jef_open_with_their_stitches() {
    for (name, format, stitches) in SAMPLES {
        let bytes = corpus(name);
        let loaded = document::open(name, &bytes).unwrap();
        assert_eq!(loaded.file_name, name);
        assert_eq!(loaded.format, Some(format), "{name}");
        assert_eq!(loaded.mesh.stats.stitches, stitches, "{name}");
        let expected = mesh::build(&ricuci_formats::read(format, &bytes).unwrap());
        assert_eq!(*loaded.mesh, expected, "{name}");
    }
}

#[test]
#[ignore = "P4 F: open"]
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
#[ignore = "P4 F: open"]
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
#[ignore = "P4 F: save"]
fn saving_gives_the_bytes_of_the_writer() {
    let loaded = document::open("unicorn-6x10.jef", &corpus("unicorn-6x10.jef")).unwrap();
    let date = "20261218120000";
    for format in WRITABLE {
        let saved = document::save(&loaded, format, "Unicorno", date);
        let expected = ricuci_formats::write(
            format,
            &loaded.design,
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
