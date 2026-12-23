// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask wasm`: release web bundle with trunk (ADR 0003), in `dist/`:
//! the app and the worker of its jobs (ADR 0029).
//!
//! The paths of the build machine stay out of the bundle (P1 → P8): the
//! user's home folder (cargo registry, rustup toolchain) is remapped to `~`
//! with `--remap-path-prefix`, and the build fails if a `.wasm` still
//! holds it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::run::{require, status};

/// The user's home folder: `USERPROFILE` on Windows, `HOME` elsewhere.
fn home() -> Option<PathBuf> {
    ["USERPROFILE", "HOME"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find(|p| p.is_absolute())
}

/// `RUSTFLAGS` with the home folder remapped, after the flags already set.
fn rustflags(home: &Path) -> OsString {
    let mut flags = std::env::var_os("RUSTFLAGS").unwrap_or_default();
    if !flags.is_empty() {
        flags.push(" ");
    }
    flags.push("--remap-path-prefix=");
    flags.push(home.as_os_str());
    flags.push("=~");
    flags
}

/// The spellings of `home` a path inside the binary can take: as is, and
/// with the other separator.
fn spellings(home: &Path) -> Vec<Vec<u8>> {
    let text = home.to_string_lossy().into_owned();
    let mut out = vec![text.clone().into_bytes()];
    for (from, to) in [('\\', '/'), ('/', '\\')] {
        let other = text.replace(from, &to.to_string());
        if other != text {
            out.push(other.into_bytes());
        }
    }
    out
}

/// Whether `bytes` holds any of `needles`.
fn holds(bytes: &[u8], needles: &[Vec<u8>]) -> bool {
    needles
        .iter()
        .any(|n| !n.is_empty() && bytes.windows(n.len()).any(|w| w == n.as_slice()))
}

/// The files the bundle needs, by the start and the end of their names: trunk
/// adds a hash to those of the app and not to those of the worker.
const NEEDED: [(&str, &str); 6] = [
    ("index", ".html"),
    ("ricuci-app", ".js"),
    ("ricuci-app", "_bg.wasm"),
    ("ricuci-worker", ".js"),
    ("ricuci-worker_loader", ".js"),
    ("ricuci-worker", "_bg.wasm"),
];

/// The entries of [`NEEDED`] that no file of `names` matches.
fn missing(names: &[&str]) -> Vec<String> {
    NEEDED
        .iter()
        .filter(|(start, end)| {
            !names
                .iter()
                .any(|name| name.starts_with(start) && name.ends_with(end))
        })
        .map(|(start, end)| format!("{start}*{end}"))
        .collect()
}

/// Builds the bundle, checks it holds no home path and lists its files.
///
/// # Errors
///
/// A message if trunk is missing, the build fails or a home path is left.
pub fn run(root: &Path) -> Result<(), String> {
    require("trunk", &["--version"], "cargo install trunk --locked")?;
    let home = home().ok_or("no home folder: set USERPROFILE or HOME")?;
    let mut command = Command::new("trunk");
    command.args(["build", "--release"]);
    command.env("RUSTFLAGS", rustflags(&home));
    status(command, &root.join("web"))?;

    let dist = root.join("dist");
    let entries = std::fs::read_dir(&dist).map_err(|err| format!("cannot read dist/: {err}"))?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
        files.push((entry.file_name().to_string_lossy().into_owned(), size));
    }
    files.sort();
    for (name, size) in &files {
        println!("dist/{name:<48} {:>10.1} KiB", *size as f64 / 1024.0);
    }
    let needles = spellings(&home);
    for (name, _) in files.iter().filter(|(name, _)| name.ends_with(".wasm")) {
        let bytes = std::fs::read(dist.join(name)).map_err(|err| format!("{name}: {err}"))?;
        if holds(&bytes, &needles) {
            return Err(format!("dist/{name} holds the home folder path"));
        }
    }
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    let missing = missing(&names);
    if missing.is_empty() {
        println!("wasm: ok, app and worker, no home folder path");
        Ok(())
    } else {
        Err(format!("dist/ lacks {}", missing.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worker_is_needed_too() {
        let all = [
            "index.html",
            "ricuci-app-1a2b.js",
            "ricuci-app-1a2b_bg.wasm",
            "ricuci-worker.js",
            "ricuci-worker_bg.wasm",
            "ricuci-worker_loader.js",
        ];
        assert!(missing(&all).is_empty());
        assert_eq!(missing(&all[..5]), ["ricuci-worker_loader*.js"]);
        assert_eq!(missing(&all[..3]).len(), 3);
    }

    #[test]
    fn both_separators_are_searched() {
        let s = spellings(Path::new("C:\\Users\\ana"));
        assert!(s.contains(&b"C:\\Users\\ana".to_vec()));
        assert!(s.contains(&b"C:/Users/ana".to_vec()));
        assert!(holds(b"..C:/Users/ana/.cargo/registry..", &s));
        assert!(!holds(b"~/.cargo/registry", &s));
    }
}
