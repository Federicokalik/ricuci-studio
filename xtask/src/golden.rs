// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask golden [--private <dir>]`: golden files of `ricuci-formats`
//! from the pinned TypeScript oracle (ADR 0011).
//!
//! - Public mode: copies the public corpus of the oracle into
//!   `crates/ricuci-formats/tests/corpus/ts/` and writes the golden files into
//!   `crates/ricuci-formats/tests/golden/`. Both are committed.
//! - Private mode: reads every file of `<dir>` and writes the golden files into
//!   `target/private-golden/`, outside the repository. The private files never
//!   enter the repository.
//!
//! Needs git, Node and pnpm. The gate and the CI do not run this command.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::oracle;
use crate::run::{require, status};

/// Oracle modules bundled for the dump script, relative to `packages/core`.
const ENTRIES: [&str; 9] = [
    "src/index.ts",
    "src/writer-settings.ts",
    "src/charts/hus-threads.ts",
    "src/charts/jef-threads.ts",
    "src/charts/pec-blank.ts",
    "src/charts/pec-threads.ts",
    "src/charts/sew-threads.ts",
    "src/charts/shv-threads.ts",
    "src/charts/vip-table.ts",
];

/// Where the committed golden files live.
pub fn golden_dir(root: &Path) -> PathBuf {
    root.join("crates")
        .join("ricuci-formats")
        .join("tests")
        .join("golden")
}

/// Where the golden files of the private corpus live.
pub fn private_dir(root: &Path) -> PathBuf {
    root.join("target").join("private-golden")
}

/// The pnpm launcher of this platform.
fn pnpm() -> Command {
    Command::new(if cfg!(windows) { "pnpm.cmd" } else { "pnpm" })
}

/// `cargo xtask golden`, with the arguments after the command name.
///
/// # Errors
///
/// A message if a tool is missing, an argument is wrong or a step fails.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let private = match args {
        [] => None,
        [flag, dir] if flag == "--private" => Some(PathBuf::from(dir)),
        _ => return Err("usage: cargo xtask golden [--private <dir>]".to_owned()),
    };
    if let Some(dir) = &private
        && !dir.is_dir()
    {
        return Err(format!("not a directory: {}", dir.display()));
    }

    require("node", &["--version"], "https://nodejs.org")?;
    let pnpm_name = if cfg!(windows) { "pnpm.cmd" } else { "pnpm" };
    require(pnpm_name, &["--version"], "npm install -g pnpm")?;

    let oracle_dir = oracle::ensure(root)?;
    let mut install = pnpm();
    install.args([
        "install",
        "--frozen-lockfile",
        "--filter",
        "@embroidery/core",
    ]);
    status(install, &oracle_dir)?;

    let build = root.join("target").join("oracle").join("build");
    let mut bundle = pnpm();
    bundle.args(["exec", "tsup"]).args(ENTRIES).args([
        "--format",
        "esm",
        "--no-config",
        "--clean",
        "--silent",
        "-d",
    ]);
    bundle.arg(&build);
    status(bundle, &oracle_dir.join("packages").join("core"))?;

    let mut dump = Command::new("node");
    dump.arg(root.join("xtask").join("golden").join("dump.mjs"))
        .arg("--build")
        .arg(&build)
        .arg("--oracle")
        .arg(&oracle_dir)
        .arg("--repo")
        .arg(root)
        .arg("--sha")
        .arg(oracle::SHA);
    match &private {
        Some(dir) => {
            dump.arg("--out")
                .arg(private_dir(root))
                .arg("--private")
                .arg(dir);
        }
        None => {
            let corpus = root
                .join("crates")
                .join("ricuci-formats")
                .join("tests")
                .join("corpus")
                .join("ts");
            dump.arg("--out")
                .arg(golden_dir(root))
                .arg("--corpus")
                .arg(corpus);
        }
    }
    status(dump, root)
}
