// SPDX-License-Identifier: AGPL-3.0-or-later

//! Developer tooling for Ricuci Studio (ADR 0004).
//!
//! `cargo xtask <command>`:
//! - `gate`: every check that must pass before a delivery;
//! - `boundaries`: dependency rules between crates;
//! - `clean-room`: no file or marker from the dirty room (ADR 0002);
//! - `spdx`: licence header in every Rust source file;
//! - `wasm`: web bundle with trunk, in `dist/`;
//! - `smoke`: starts the native app, which closes itself after a few frames.
//! - `bench [--runs N] [file]`: repeats the frame-rate measurement of the app (release, no vsync) and prints a table.
//! - `preview`: SVG of the stitch engine cases next to the PE-DESIGN samples, in `target/preview/`.
//! - `preview-formats [<dir>]`: SVG of the machine files read by `ricuci-formats` next to the TS oracle, in `target/preview/formats/`.
//! - `convert <in> <out> [--date YYYYMMDDHHmmss] [--label <text>]`: converts a machine file to another format.
//! - `oracle`: checkout of the pinned TypeScript converter in `target/oracle/` (ADR 0011);
//! - `golden [--private <dir>]`: golden files of `ricuci-formats` from the oracle;
//! - `fonts-catalog`: the shipped list of Google Fonts, from a partial clone at a fixed commit (ADR 0021).
//! - `machines`: the table of machine models from `data/machines/models.csv` (ADR 0025).
//! - `threads`: the shipped thread catalogues from `data/threads/` (ADR 0026).
//! - `export <dir>`: the public repository, rewritten from this one (ADR 0031).
//! - `logo`: the README logo in `docs/assets/`, with the wordmark as paths.

mod bench;
mod boundaries;
mod clean_room;
mod convert;
mod export;
mod fonts_catalog;
mod gate;
mod golden;
mod logo;
mod machines;
mod oracle;
mod preview;
mod preview_formats;
mod run;
mod smoke;
mod spdx;
mod threads;
mod wasm;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <gate | boundaries | clean-room | spdx | wasm | smoke | bench | preview | preview-formats | convert | oracle | golden | fonts-catalog | machines | threads | export | logo>";

fn main() -> ExitCode {
    let root = workspace_root();
    let command = std::env::args().nth(1).unwrap_or_default();
    let result = match command.as_str() {
        "gate" => gate::run(&root),
        "boundaries" => boundaries::run(&root),
        "clean-room" => clean_room::run(&root),
        "spdx" => spdx::run(&root),
        "wasm" => wasm::run(&root),
        "smoke" => smoke::run(&root),
        "bench" => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            bench::run(&root, &rest)
        }
        "preview" => preview::run(&root),
        "preview-formats" => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            preview_formats::run(&root, &rest)
        }
        "convert" => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            convert::run(&rest)
        }
        "oracle" => oracle::run(&root),
        "fonts-catalog" => fonts_catalog::run(&root),
        "machines" => machines::run(&root),
        "threads" => threads::run(&root),
        "logo" => logo::run(&root),
        "export" => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            export::run(&root, &args)
        }
        "golden" => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            golden::run(&root, &rest)
        }
        "" | "help" | "--help" | "-h" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        other => Err(format!("unknown command `{other}`\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The workspace root: the parent of this crate.
fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map_or_else(|| manifest_dir.clone(), PathBuf::from)
}
