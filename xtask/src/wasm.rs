// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask wasm`: release web bundle with trunk (ADR 0003), in `dist/`.

use std::path::Path;
use std::process::Command;

use crate::run::{require, status};

/// Builds the bundle and lists its files.
///
/// # Errors
///
/// A message if trunk is missing or the build fails.
pub fn run(root: &Path) -> Result<(), String> {
    require("trunk", &["--version"], "cargo install trunk --locked")?;
    let mut command = Command::new("trunk");
    command.args(["build", "--release"]);
    status(command, &root.join("web"))?;

    let dist = root.join("dist");
    let entries = std::fs::read_dir(&dist).map_err(|err| format!("cannot read dist/: {err}"))?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
        files.push((entry.file_name().to_string_lossy().into_owned(), size));
    }
    files.sort();
    let has = |ext: &str| files.iter().any(|(name, _)| name.ends_with(ext));
    for (name, size) in &files {
        println!("dist/{name:<48} {:>10.1} KiB", *size as f64 / 1024.0);
    }
    if has("index.html") && has(".wasm") && has(".js") {
        println!("wasm: ok");
        Ok(())
    } else {
        Err("dist/ lacks index.html, .wasm or .js".to_owned())
    }
}
