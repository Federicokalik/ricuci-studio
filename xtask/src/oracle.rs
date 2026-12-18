// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask oracle`: checkout of the pinned TypeScript converter, the
//! oracle of `ricuci-formats` (ADR 0005, ADR 0011), in `target/oracle/`.
//!
//! Workers read its sources there: only `packages/core/{src,test}` and
//! `docs/*.md`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::run::{require, status};

/// Public repository of the converter.
const URL: &str = "https://github.com/Federicokalik/embroidery-converter-kit.git";
/// Release tag of the oracle.
const TAG: &str = "v0.4.0";
/// Commit of the tag: the only accepted oracle (ADR 0011).
pub const SHA: &str = "34f4a49a5991474ec4afd7c7d4799835ed43a064";

/// Directory of the checkout.
pub fn dir(root: &Path) -> PathBuf {
    root.join("target")
        .join("oracle")
        .join("embroidery-converter-kit")
}

/// Clones the oracle if missing, then checks that it is the pinned commit.
///
/// # Errors
///
/// A message if git is missing, the clone fails or the checkout is another
/// commit.
pub fn ensure(root: &Path) -> Result<PathBuf, String> {
    require("git", &["--version"], "https://git-scm.com/downloads")?;
    let dir = dir(root);
    if !dir.join(".git").exists() {
        let parent = dir
            .parent()
            .ok_or_else(|| "oracle directory has no parent".to_owned())?;
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
        let mut clone = Command::new("git");
        clone
            .args(["clone", "--quiet", "--depth", "1", "--branch", TAG])
            // Same bytes on every platform: no line-ending conversion.
            .args(["--config", "core.autocrlf=false", URL])
            .arg(&dir);
        status(clone, parent)?;
    }
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&dir)
        .output()
        .map_err(|err| format!("cannot run git: {err}"))?;
    let head = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if head == SHA {
        Ok(dir)
    } else {
        Err(format!(
            "the oracle in {} is at `{head}`, expected `{SHA}`; delete the folder and retry",
            dir.display()
        ))
    }
}

/// `cargo xtask oracle`.
///
/// # Errors
///
/// See [`ensure`].
pub fn run(root: &Path) -> Result<(), String> {
    let dir = ensure(root)?;
    println!("oracle: {} at {SHA}", dir.display());
    Ok(())
}
