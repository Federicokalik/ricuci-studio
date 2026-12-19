// SPDX-License-Identifier: AGPL-3.0-or-later

//! Imported machine files survive native save and restore.

#![allow(clippy::unwrap_used)]

use ricuci_doc::{
    Document, StitchCache,
    machine::Command,
    native::{self, SaveMeta},
};
use ricuci_formats::Format;

#[test]
fn imported_corpus_preserves_records_and_native_roundtrip() {
    let files: [(Format, &[u8]); 3] = [
        (
            Format::Pes,
            include_bytes!("../../ricuci-formats/tests/corpus/ts/multicolor.pes"),
        ),
        (
            Format::Dst,
            include_bytes!("../../ricuci-formats/tests/corpus/ts/multicolor.dst"),
        ),
        (
            Format::Jef,
            include_bytes!("../../ricuci-formats/tests/corpus/ts/multicolor.jef"),
        ),
    ];
    for (format, bytes) in files {
        let design = ricuci_formats::read(format, bytes).unwrap();
        let doc = Document::from_machine(&design, |n| format!("Block {n}")).unwrap();
        let output = doc.to_machine(&mut StitchCache::new()).design;
        let expected: Vec<_> = design
            .records
            .iter()
            .copied()
            .filter(|r| r.command != Command::End)
            .collect();
        assert_eq!(output.records, expected, "{format}");
        let meta = SaveMeta {
            saved_at: "2026-12-19T10:30:00Z".into(),
            app: "test".into(),
        };
        let restored = native::load(&native::save(&doc, &meta).unwrap()).unwrap();
        assert_eq!(restored, doc, "{format}");
        assert_eq!(
            restored.to_machine(&mut StitchCache::new()).design,
            output,
            "{format}"
        );
    }
}
