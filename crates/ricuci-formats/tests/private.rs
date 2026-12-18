// SPDX-License-Identifier: AGPL-3.0-or-later

//! The private corpus of the user (real VIP and ZHS files), only on the
//! machine that has it. Decision of the user, 2026-12-18 (P3 plan): the files
//! and their golden files never enter the repository.
//!
//! - `RICUCI_PRIVATE_CORPUS`: folder of the private files. Without it the
//!   test does nothing.
//! - Golden files: `cargo xtask golden --private <folder>` writes them into
//!   `target/private-golden/`.
//!
//! Every reader and writer must match the oracle on these files too.

mod common;

use common::{Corpus, check_read, check_write, golden};
use ricuci_formats::{READABLE, WRITABLE};

#[test]
fn private_corpus_matches_the_oracle() {
    let Some(dir) = std::env::var_os("RICUCI_PRIVATE_CORPUS") else {
        eprintln!("private corpus: RICUCI_PRIVATE_CORPUS not set, skipped");
        return;
    };
    let corpus = Corpus {
        golden_root: golden::private_golden_dir(),
        private_dir: Some(dir.into()),
    };
    assert!(
        corpus.golden_root.join("MANIFEST.txt").exists(),
        "no private golden files: run `cargo xtask golden --private <folder>`"
    );
    let formats_read: Vec<_> = corpus
        .read_goldens()
        .iter()
        .map(|g| g.value("format").to_owned())
        .collect();
    for format in READABLE {
        if formats_read.iter().any(|f| f == format.extension()) {
            check_read(&corpus, format);
        }
    }
    for format in WRITABLE {
        check_write(&corpus, format);
    }
}
