// SPDX-License-Identifier: AGPL-3.0-or-later

//! Running external commands.

use std::path::Path;
use std::process::Command;

/// `cargo`, as chosen by the running cargo.
pub fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

/// Runs `command` in `dir` with inherited output.
///
/// # Errors
///
/// A message if the command cannot start or exits with an error.
pub fn status(mut command: Command, dir: &Path) -> Result<(), String> {
    let shown = format!("{command:?}");
    let status = command
        .current_dir(dir)
        .status()
        .map_err(|err| format!("cannot start {shown}: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{shown} failed ({status})"))
    }
}

/// Checks that `program --version` runs; otherwise returns `hint`.
///
/// # Errors
///
/// `hint` with the program name if it is missing.
pub fn require(program: &str, args: &[&str], hint: &str) -> Result<(), String> {
    let ok = Command::new(program)
        .args(args)
        .output()
        .is_ok_and(|out| out.status.success());
    if ok {
        Ok(())
    } else {
        Err(format!("`{program}` not found. Install it: {hint}"))
    }
}

/// Files of the repository that git tracks or would track: tracked files plus
/// untracked files that `.gitignore` does not exclude.
///
/// # Errors
///
/// A message if git fails.
pub fn repo_files(root: &Path) -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .current_dir(root)
        .output()
        .map_err(|err| format!("cannot run git: {err}"))?;
    if !out.status.success() {
        return Err(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let mut files: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect();
    files.sort();
    files.dedup();
    // Deleted but still tracked files are listed too: keep only existing ones.
    files.retain(|f| root.join(f).is_file());
    Ok(files)
}
