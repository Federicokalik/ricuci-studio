// SPDX-License-Identifier: AGPL-3.0-or-later

//! Harness of the golden tests (ADR 0011): corpus, comparison, exceptions.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod golden;

use std::path::PathBuf;

use golden::{Golden, Outcome};
use ricuci_formats::{
    Command, Format, MachineDesign, Record, TrimMode, WriteError, WriteOptions, read, write,
};

// ---------------------------------------------------------------------------
// Exceptions
// ---------------------------------------------------------------------------

/// Part of a result that an exception leaves out of the comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// Thread list of a read.
    Threads,
    /// Bytes of a write: the test compares the re-read records instead.
    Bytes,
    /// Records of a read: a colour change may be a stop and the reverse;
    /// positions and every other command must match.
    StopForColorChange,
    /// Bytes of a write with a non-ASCII label: Ricuci writes the label as
    /// ASCII. The file must read back to the records the oracle reads from
    /// its own default-variant file (the label changes no stitch).
    Label,
}

/// A known, wanted difference from the oracle (ADR 0011, point 8).
#[derive(Debug, Clone, Copy)]
pub struct Exception {
    /// Prefix of the corpus id (reads) or of the golden stem (writes); with a
    /// leading `*`, a suffix.
    pub source: &'static str,
    /// What is not compared.
    pub what: What,
    /// Why, for the reader of the test.
    pub reason: &'static str,
}

/// Every difference from the oracle that Ricuci keeps on purpose.
pub const EXCEPTIONS: &[Exception] = &[
    Exception {
        source: "pe11/",
        what: What::Threads,
        reason: "the TS v0.4.0 has no #PES0110 branch and takes v11 threads from the PEC \
                 chart; Ricuci reads the v11 palette (spec/formats/pes-v11-objects.md §2). \
                 tests/pes_v11.rs checks these threads",
    },
    Exception {
        source: "pe11/46-applique.pes",
        what: What::StopForColorChange,
        reason: "the three appliqué pseudo-threads of the v11 palette all have colour 0, \
                 so the duplicate-colour rule of the converter turns the changes between \
                 them into stops; with PEC chart threads (TS) they stay colour changes. \
                 Both stop the machine",
    },
    Exception {
        source: "*.custom.pec",
        what: What::Label,
        reason: "TS bug: the label `Ricuci-è` goes out as UTF-8 and shifts the PEC header \
                 by one byte, so the oracle cannot read its own file back. Ricuci writes \
                 the label as ASCII (`Ricuci-e`)",
    },
    Exception {
        source: "*.custom.pes",
        what: What::Label,
        reason: "TS bug: same label shift as PEC, in the PEC block of the PES file",
    },
    Exception {
        source: "*.custom.dst",
        what: What::Label,
        reason: "the converter writes the label as UTF-8 and does not cut it at 16 \
                 characters, so long labels overflow the 512-byte header. Ricuci writes \
                 ASCII, at most 16 characters",
    },
];

/// Whether `id` has an exception for `what`.
pub fn excepted(id: &str, what: What) -> bool {
    EXCEPTIONS.iter().any(|e| {
        e.what == what
            && match e.source.strip_prefix('*') {
                Some(suffix) => id.ends_with(suffix),
                None => id.starts_with(e.source),
            }
    })
}

// ---------------------------------------------------------------------------
// Corpus
// ---------------------------------------------------------------------------

/// Where corpus ids point to.
#[derive(Debug, Clone)]
pub struct Corpus {
    /// Root of the golden files (`write/…` ids live there).
    pub golden_root: PathBuf,
    /// Folder of the private corpus, for `private/…` ids.
    pub private_dir: Option<PathBuf>,
}

impl Corpus {
    /// The committed corpus.
    pub fn public() -> Self {
        Self {
            golden_root: golden::golden_dir(),
            private_dir: None,
        }
    }

    /// Path of a corpus id: `ts/…`, `pe11/…`, `write/…` or `private/…`.
    pub fn path(&self, id: &str) -> PathBuf {
        let (head, rest) = id.split_once('/').expect("corpus id");
        match head {
            "ts" => golden::crate_dir()
                .join("tests")
                .join("corpus")
                .join("ts")
                .join(rest),
            "pe11" => golden::workspace_root()
                .join("samples")
                .join("pe11")
                .join(rest),
            "write" => self.golden_root.join("write").join(rest),
            "private" => self
                .private_dir
                .as_ref()
                .expect("private corpus folder")
                .join(rest),
            other => panic!("unknown corpus prefix `{other}`"),
        }
    }

    /// Bytes of a corpus id.
    pub fn bytes(&self, id: &str) -> Vec<u8> {
        let path = self.path(id);
        std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
    }

    /// Every read golden whose source file is here.
    pub fn read_goldens(&self) -> Vec<Golden> {
        let samples = private_samples();
        let goldens: Vec<Golden> = golden::files_under(&self.golden_root.join("read"))
            .iter()
            .map(|p| Golden::load(p))
            .collect();
        let total = goldens.len();
        let kept: Vec<Golden> = goldens
            .into_iter()
            .filter(|g| samples || !g.value("source").starts_with("pe11/"))
            .collect();
        if kept.len() < total {
            note_skipped_samples();
        }
        kept
    }

    /// Every write golden (the `.txt` next to each written file).
    pub fn write_goldens(&self) -> Vec<Golden> {
        golden::files_under(&self.golden_root.join("write"))
            .iter()
            .map(|p| Golden::load(p))
            .collect()
    }
}

/// Whether the private samples of `samples/pe11/` are here. They are not in
/// the public repository (ADR 0031, point 9): the tests that need them skip.
pub fn private_samples() -> bool {
    golden::workspace_root()
        .join("samples")
        .join("pe11")
        .is_dir()
}

/// Says once per test binary that the private samples are skipped.
pub fn note_skipped_samples() {
    static NOTED: std::sync::Once = std::sync::Once::new();
    NOTED.call_once(|| {
        eprintln!("samples/pe11 is missing (private, ADR 0031): its checks are skipped");
    });
}

/// Every machine file of the public corpus and every file the oracle wrote,
/// with the format of its extension: what the robustness test feeds to the
/// readers.
pub fn corpus_files() -> Vec<(String, Format, Vec<u8>)> {
    let corpus = Corpus::public();
    let dirs = [
        (
            "ts",
            golden::crate_dir().join("tests").join("corpus").join("ts"),
        ),
        (
            "pe11",
            golden::workspace_root().join("samples").join("pe11"),
        ),
        ("write", corpus.golden_root.join("write")),
    ];
    let mut out = Vec::new();
    for (prefix, dir) in dirs {
        if prefix == "pe11" && !private_samples() {
            note_skipped_samples();
            continue;
        }
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("cannot list {}: {e}", dir.display()))
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        for name in names {
            let Some(format) = Format::from_name(&name).filter(|_| name.contains('.')) else {
                continue;
            };
            let id = format!("{prefix}/{name}");
            let bytes = corpus.bytes(&id);
            out.push((id, format, bytes));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Comparison
// ---------------------------------------------------------------------------

/// Differences between a read design and the golden, as readable lines.
pub fn compare_read(id: &str, actual: &MachineDesign, g: &Golden) -> Vec<String> {
    let expected = g.design();
    let mut diffs = Vec::new();
    if actual.records.len() != expected.records.len() {
        diffs.push(format!(
            "{id}: {} records, oracle {}",
            actual.records.len(),
            expected.records.len()
        ));
    }
    let loose = excepted(id, What::StopForColorChange);
    let same = |a: &Record, e: &Record| {
        let pause = |c: Command| matches!(c, Command::Stop | Command::ColorChange);
        a == e || (loose && a.x == e.x && a.y == e.y && pause(a.command) && pause(e.command))
    };
    if let Some(i) = actual
        .records
        .iter()
        .zip(&expected.records)
        .position(|(a, e)| !same(a, e))
    {
        diffs.push(format!(
            "{id}: record {i} is {:?}, oracle {:?}",
            actual.records[i], expected.records[i]
        ));
    }
    if !excepted(id, What::Threads) {
        let strip = |d: &MachineDesign| -> Vec<_> {
            d.threads
                .iter()
                .map(|t| {
                    (
                        t.rgb,
                        t.catalog.clone(),
                        t.description.clone(),
                        t.chart.clone(),
                    )
                })
                .collect()
        };
        if strip(actual) != strip(&expected) {
            diffs.push(format!(
                "{id}: threads {:?}, oracle {:?}",
                actual.threads, expected.threads
            ));
        }
    }
    if actual.hoop != expected.hoop {
        diffs.push(format!(
            "{id}: hoop {:?}, oracle {:?}",
            actual.hoop, expected.hoop
        ));
    }
    if let Some([x0, y0, x1, y1]) = g.extents() {
        let e = actual.extents();
        if [e.min_x, e.min_y, e.max_x, e.max_y] != [x0, y0, x1, y1] {
            diffs.push(format!(
                "{id}: extents {e:?}, oracle {:?}",
                [x0, y0, x1, y1]
            ));
        }
    }
    diffs
}

/// Fails with the collected differences, if any.
pub fn report(what: &str, checked: usize, failures: &[String]) {
    assert!(checked > 0, "{what}: no golden file found");
    if !failures.is_empty() {
        let shown: Vec<&String> = failures.iter().take(20).collect();
        panic!(
            "{what}: {} differences from the oracle over {checked} files (first 20):\n{}",
            failures.len(),
            shown
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

/// Reads every golden of `format` and compares with the oracle.
pub fn check_read(corpus: &Corpus, format: Format) {
    let mut failures = Vec::new();
    let mut checked = 0;
    for g in corpus.read_goldens() {
        if g.value("format") != format.extension() {
            continue;
        }
        checked += 1;
        let id = g.value("source").to_owned();
        let bytes = corpus.bytes(&id);
        match (g.outcome(), read(format, &bytes)) {
            (Outcome::Ok, Ok(design)) => failures.extend(compare_read(&id, &design, &g)),
            (Outcome::Error { .. }, Err(_)) => {}
            (Outcome::Ok, Err(e)) => failures.push(format!("{id}: error `{e}`, oracle reads it")),
            (Outcome::Error { kind, .. }, Ok(_)) => {
                failures.push(format!("{id}: read, oracle fails with {kind}"));
            }
        }
    }
    report(&format!("read {format}"), checked, &failures);
}

/// Writer options of a write golden.
pub fn options(g: &Golden) -> WriteOptions {
    let o = g.options();
    WriteOptions {
        label: o.label,
        date: o.date,
        hoop: o.hoop,
        trims: if o.trims_pause {
            TrimMode::Pause
        } else {
            TrimMode::Drop
        },
    }
}

/// Writes every write golden of `format` and compares with the oracle.
pub fn check_write(corpus: &Corpus, format: Format) {
    let mut failures = Vec::new();
    let mut checked = 0;
    for g in corpus.write_goldens() {
        if g.value("format") != format.extension() {
            continue;
        }
        checked += 1;
        let stem = g
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("stem")
            .to_owned();
        let input = Golden::load(&corpus.golden_root.join(g.value("input")));
        let design = input.design();
        let result = write(format, &design, &options(&g));
        match (g.outcome(), result) {
            (Outcome::Ok, Ok(written)) => {
                let expected_bytes = std::fs::read(corpus.golden_root.join("write").join(&stem))
                    .expect("golden bytes");
                if written.bytes != expected_bytes {
                    if excepted(&stem, What::Bytes) {
                        failures.extend(compare_reread(corpus, &stem, format, &written.bytes));
                    } else if excepted(&stem, What::Label) {
                        let default = stem.replace(".custom.", ".default.");
                        failures.extend(compare_reread(corpus, &default, format, &written.bytes));
                    } else {
                        let at = written
                            .bytes
                            .iter()
                            .zip(&expected_bytes)
                            .position(|(a, b)| a != b)
                            .unwrap_or(written.bytes.len().min(expected_bytes.len()));
                        failures.push(format!(
                            "{stem}: {} bytes, oracle {}; first difference at {at:#x}",
                            written.bytes.len(),
                            expected_bytes.len()
                        ));
                    }
                }
                let codes: Vec<&str> = written.warnings.iter().map(|w| w.code.as_str()).collect();
                if codes != g.warnings() {
                    failures.push(format!(
                        "{stem}: warnings {codes:?}, oracle {:?}",
                        g.warnings()
                    ));
                }
            }
            (Outcome::Error { reason, .. }, Err(WriteError::Unsupported(r))) => {
                if r.as_str() != reason {
                    failures.push(format!("{stem}: reason {}, oracle {reason}", r.as_str()));
                }
            }
            (Outcome::Error { kind, reason }, Ok(_)) => {
                failures.push(format!(
                    "{stem}: written, oracle fails with {kind} {reason}"
                ));
            }
            (Outcome::Error { kind, reason }, Err(e)) => {
                failures.push(format!("{stem}: error `{e}`, oracle {kind} {reason}"));
            }
            (Outcome::Ok, Err(e)) => failures.push(format!("{stem}: error `{e}`, oracle writes")),
        }
    }
    report(&format!("write {format}"), checked, &failures);
}

/// For a byte exception: the bytes Ricuci wrote, read back by Ricuci, must
/// give the records the oracle read back from its own bytes.
fn compare_reread(corpus: &Corpus, stem: &str, format: Format, bytes: &[u8]) -> Vec<String> {
    let reread = corpus
        .golden_root
        .join("read")
        .join("write")
        .join(format!("{stem}.txt"));
    if !reread.exists() {
        return vec![format!(
            "{stem}: byte exception without an oracle read-back"
        )];
    }
    let g = Golden::load(&reread);
    match read(format, bytes) {
        Ok(design) if design.records == g.records => Vec::new(),
        Ok(_) => vec![format!("{stem}: re-read records differ from the oracle")],
        Err(e) => vec![format!("{stem}: cannot re-read: {e}")],
    }
}
