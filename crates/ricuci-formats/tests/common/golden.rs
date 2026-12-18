// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reader of the golden files written by `xtask/golden/dump.mjs` (ADR 0011).
//!
//! Shared by the integration tests and by the unit tests of the crate
//! (`src/oracle_tests/`), so it uses only `std` and `ricuci_doc`.
//!
//! Format, one item per line, fields separated by tabs:
//! - `ricuci-golden 1` first;
//! - `key<TAB>value…` header lines (`source`, `format`, `result`, `thread`,
//!   `hoop`, `extents`, `options`, `warnings`, `bytes`, …);
//! - `records<TAB>N`, then N lines `x y L` with the command letter
//!   `S` stitch, `J` jump, `T` trim, `C` colour change, `H` stop, `E` end.
//!
//! String fields are empty when absent and `=` plus the escaped text when
//! present (`\\`, `\t`, `\n`, `\r`).

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use ricuci_doc::machine::{Command, Hoop, MachineDesign, Record, Thread};

/// First line of every golden file.
pub const VERSION: &str = "ricuci-golden 1";

/// `crates/ricuci-formats`.
pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The workspace root.
pub fn workspace_root() -> PathBuf {
    crate_dir().join("..").join("..")
}

/// The committed golden files.
pub fn golden_dir() -> PathBuf {
    crate_dir().join("tests").join("golden")
}

/// The golden files of the private corpus (`cargo xtask golden --private`).
pub fn private_golden_dir() -> PathBuf {
    workspace_root().join("target").join("private-golden")
}

/// One parsed golden file.
#[derive(Debug, Clone)]
pub struct Golden {
    /// Where it was read from.
    pub path: PathBuf,
    /// Header lines, in order: key and fields.
    pub lines: Vec<(String, Vec<String>)>,
    /// The records section, if any.
    pub records: Vec<Record>,
}

/// Outcome recorded by the oracle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The oracle succeeded.
    Ok,
    /// The oracle threw: error class and reason (empty if none).
    Error { kind: String, reason: String },
}

/// Writer options of a write golden, without the types of `ricuci-formats`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GoldenOptions {
    /// `label`.
    pub label: Option<String>,
    /// `date`.
    pub date: Option<String>,
    /// `hoop`.
    pub hoop: Option<Hoop>,
    /// `trims=pause`.
    pub trims_pause: bool,
}

impl Golden {
    /// Parses the file at `path`.
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        Self::parse(path, &text)
    }

    /// Parses `text`.
    pub fn parse(path: &Path, text: &str) -> Self {
        let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
        let first = lines.next().unwrap_or_default();
        assert_eq!(first, VERSION, "{}: not a golden file", path.display());
        let mut header = Vec::new();
        let mut records = Vec::new();
        while let Some(line) = lines.next() {
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split('\t').map(str::to_owned);
            let key = fields.next().unwrap_or_default();
            let values: Vec<String> = fields.collect();
            if key == "records" {
                let n: usize = values[0].parse().expect("record count");
                records.reserve(n);
                for _ in 0..n {
                    let rec = lines.next().expect("missing record line");
                    records.push(parse_record(rec));
                }
            }
            header.push((key, values));
        }
        Self {
            path: path.to_owned(),
            lines: header,
            records,
        }
    }

    /// Fields of the first line with `key`.
    pub fn get(&self, key: &str) -> Option<&[String]> {
        self.lines
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_slice())
    }

    /// First field of the first line with `key`.
    pub fn value(&self, key: &str) -> &str {
        self.get(key)
            .and_then(|v| v.first())
            .map_or("", String::as_str)
    }

    /// Fields of every line with `key`.
    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a [String]> + 'a {
        self.lines
            .iter()
            .filter(move |(k, _)| k == key)
            .map(|(_, v)| v.as_slice())
    }

    /// The `result` line.
    pub fn outcome(&self) -> Outcome {
        let fields = self.get("result").expect("result line");
        match fields.first().map(String::as_str) {
            Some("ok") => Outcome::Ok,
            Some("error") => Outcome::Error {
                kind: fields.get(1).cloned().unwrap_or_default(),
                reason: fields.get(2).cloned().unwrap_or_default(),
            },
            other => panic!("{}: bad result {other:?}", self.path.display()),
        }
    }

    /// Hoop, threads and records as a design (no texts: the oracle has none).
    pub fn design(&self) -> MachineDesign {
        let hoop = self.get("hoop").map(|f| Hoop {
            width: f[0].parse().expect("hoop width"),
            height: f[1].parse().expect("hoop height"),
            name: field(f.get(2).map_or("", String::as_str)),
        });
        let threads = self
            .all("thread")
            .map(|f| Thread {
                rgb: u32::from_str_radix(&f[0], 16).expect("thread rgb"),
                catalog: field(&f[1]),
                description: field(&f[2]),
                brand: None,
                chart: field(f.get(3).map_or("", String::as_str)),
            })
            .collect();
        MachineDesign {
            records: self.records.clone(),
            threads,
            hoop,
            info: ricuci_doc::machine::DesignInfo::default(),
        }
    }

    /// The `extents` line: min x, min y, max x, max y.
    pub fn extents(&self) -> Option<[f64; 4]> {
        self.get("extents").map(|f| {
            let n = |i: usize| f[i].parse::<f64>().expect("extent");
            [n(0), n(1), n(2), n(3)]
        })
    }

    /// The `options` line of a write golden.
    pub fn options(&self) -> GoldenOptions {
        let mut o = GoldenOptions::default();
        for part in self.get("options").unwrap_or_default() {
            if let Some(rest) = part.strip_prefix("label") {
                o.label = field(rest);
            } else if let Some(rest) = part.strip_prefix("date") {
                o.date = field(rest);
            } else if let Some(rest) = part.strip_prefix("hoop=") {
                let (size, name) = rest.split_once('=').map_or((rest, ""), |(s, n)| (s, n));
                let (w, h) = size.split_once('x').expect("hoop size");
                o.hoop = Some(Hoop {
                    width: w.parse().expect("hoop width"),
                    height: h.parse().expect("hoop height"),
                    name: if name.is_empty() {
                        None
                    } else {
                        Some(unescape(name))
                    },
                });
            } else if part == "trims=pause" {
                o.trims_pause = true;
            }
        }
        o
    }

    /// Warning codes of a write or normalize golden.
    pub fn warnings(&self) -> Vec<String> {
        self.get("warnings")
            .map(<[String]>::to_vec)
            .unwrap_or_default()
    }
}

fn parse_record(line: &str) -> Record {
    let mut parts = line.split(' ');
    let x: f64 = parts.next().and_then(|v| v.parse().ok()).expect("record x");
    let y: f64 = parts.next().and_then(|v| v.parse().ok()).expect("record y");
    let command = match parts.next() {
        Some("S") => Command::Stitch,
        Some("J") => Command::Jump,
        Some("T") => Command::Trim,
        Some("C") => Command::ColorChange,
        Some("H") => Command::Stop,
        Some("E") => Command::End,
        other => panic!("bad command letter {other:?} in `{line}`"),
    };
    Record::new(x, y, command)
}

/// A string field: `None` when empty, the unescaped text after `=` otherwise.
pub fn field(raw: &str) -> Option<String> {
    raw.strip_prefix('=').map(unescape)
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Every golden file under `dir`, recursively, sorted by path.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "txt") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_threads_records_and_escapes() {
        let text = "ricuci-golden 1\nsource\tts/x.pes\nresult\tok\n\
                    hoop\t1000\t1000\t=100x100\n\
                    thread\tff0000\t=5\t=Red\\tDark\t\n\
                    extents\t0\t-1.5\t3\t0\nrecords\t2\n0 0 J\n3 -1.5 S\n";
        let g = Golden::parse(Path::new("x"), text);
        assert_eq!(g.value("source"), "ts/x.pes");
        assert_eq!(g.outcome(), Outcome::Ok);
        let d = g.design();
        assert_eq!(d.threads[0].description.as_deref(), Some("Red\tDark"));
        assert_eq!(d.threads[0].chart, None);
        assert_eq!(d.hoop.as_ref().map(|h| h.width), Some(1000));
        assert_eq!(d.records[1], Record::new(3.0, -1.5, Command::Stitch));
        assert_eq!(g.extents(), Some([0.0, -1.5, 3.0, 0.0]));
    }
}
