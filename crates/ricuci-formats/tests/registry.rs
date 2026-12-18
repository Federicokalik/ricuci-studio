// SPDX-License-Identifier: AGPL-3.0-or-later

//! The format registry: names, counts and detection by signature.

mod common;

use common::Corpus;
use common::golden::Golden;
use ricuci_formats::{Format, READABLE, WRITABLE, detect};

#[test]
fn thirteen_readers_and_ten_writers() {
    assert_eq!(READABLE.len(), 13);
    assert_eq!(WRITABLE.len(), 10);
    for f in WRITABLE {
        assert!(READABLE.contains(&f), "{f} is writable but not readable");
        assert!(f.can_write());
    }
    for f in [Format::Pcs, Format::Sew, Format::Shv] {
        assert!(!f.can_write(), "{f} has no writer");
    }
}

#[test]
fn names_resolve_like_the_converter() {
    assert_eq!(Format::from_name("pes"), Some(Format::Pes));
    assert_eq!(Format::from_name(".PES"), Some(Format::Pes));
    assert_eq!(Format::from_name("design.Vp3"), Some(Format::Vp3));
    assert_eq!(Format::from_name("a.b.zhs"), Some(Format::Zhs));
    assert_eq!(Format::from_name("readme.txt"), None);
    assert_eq!(Format::from_name(""), None);
    for f in READABLE {
        assert_eq!(Format::from_name(f.extension()), Some(f));
        assert_eq!(f.to_string(), f.extension());
    }
}

/// `detect` gives the format the oracle detects on every corpus file.
#[test]
#[ignore = "P3 W3: needs the signatures of slices B1, B2 and B3"]
fn detection_matches_the_oracle() {
    let corpus = Corpus::public();
    let mut failures = Vec::new();
    let goldens = corpus.read_goldens();
    for g in &goldens {
        let id = g.value("source");
        let expected = Format::from_name(g.value("detect"));
        let actual = detect(&corpus.bytes(id));
        if actual != expected {
            failures.push(format!("{id}: detect {actual:?}, oracle {expected:?}"));
        }
    }
    common::report("detect", goldens.len(), &failures);
}

/// The golden files carry the oracle they come from.
#[test]
fn golden_manifest_names_the_pinned_oracle() {
    let manifest = std::fs::read_to_string(common::golden::golden_dir().join("MANIFEST.txt"))
        .expect("MANIFEST.txt");
    assert!(manifest.starts_with(common::golden::VERSION));
    assert!(
        manifest.contains("embroidery-converter-kit\t34f4a49a5991474ec4afd7c7d4799835ed43a064"),
        "MANIFEST.txt does not name the pinned oracle (ADR 0011)"
    );
    // Parsing one golden of each kind keeps the format readable.
    let dir = common::golden::golden_dir();
    let _ = Golden::load(&dir.join("read").join("pe11").join("10-rect-fill.pes.txt"));
    let _ = Golden::load(&dir.join("sources").join("ir-trims.txt"));
}
