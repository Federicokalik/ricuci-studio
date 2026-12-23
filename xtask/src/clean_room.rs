// SPDX-License-Identifier: AGPL-3.0-or-later

//! Clean-room check (ADR 0002).
//!
//! Fails if the repository holds a path of the dirty room, an analysis project
//! or a program binary, or if code contains decompiler markers or dirty-room
//! paths. Documentation may name the dirty room to describe the rule, so the
//! content check covers code only: `crates/`, `xtask/`, `web/`.
//!
//! The markers are built from pieces so that this file does not match itself.

use std::path::Path;

use crate::run::repo_files;

/// Directories whose text files are searched for markers.
const CODE_DIRS: [&str; 3] = ["crates/", "xtask/", "web/"];

/// A forbidden path, with the reason shown to the user.
fn path_violation(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    let file = parts.last().copied().unwrap_or_default();
    let ext = file.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();

    if parts.first() == Some(&"re") && parts.len() > 1 {
        return Some("dirty-room folder `re/`");
    }
    if parts.iter().any(|p| p.ends_with(".cany")) || ext == "cany" {
        return Some("analysis evidence (`.cany`)");
    }
    if parts[..parts.len().saturating_sub(1)].contains(&"capture") {
        return Some("capture folder");
    }
    if lower.contains("agent-session") {
        return Some("analysis session");
    }
    if matches!(ext, "gpr" | "rep" | "gzf" | "i64" | "idb" | "bndb") {
        return Some("decompiler project");
    }
    if matches!(ext, "exe" | "dll" | "sys" | "msi") {
        return Some("program binary");
    }
    None
}

/// Text markers that must not appear in code: `(marker, needs 8 hex digits)`.
fn markers() -> Vec<(String, bool)> {
    let auto = |prefix: &str| (format!("{prefix}{}", '_'), true);
    vec![
        auto("FUN"),
        auto("DAT"),
        auto("LAB"),
        (format!("{}{}", "undefined", 4), false),
        (format!("{}{}", "undefined", 8), false),
        (format!("{}{}", "Ghi", "dra"), false),
        (format!("{}{}", "decomp", "iled"), false),
        (format!("{}{}", "investigation", ".cany"), false),
    ]
}

/// Markers found in `text`, as `(line, marker)`.
fn content_violations(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let list = markers();
    for (number, line) in text.lines().enumerate() {
        for (marker, hex) in &list {
            let mut from = 0;
            while let Some(pos) = line[from..].find(marker.as_str()) {
                let after = &line[from + pos + marker.len()..];
                let hit = !hex
                    || (after.len() >= 8
                        && after.as_bytes()[..8].iter().all(u8::is_ascii_hexdigit));
                if hit {
                    out.push((number + 1, marker.clone()));
                    break;
                }
                from += pos + marker.len();
            }
        }
    }
    out
}

/// Every violation in the repository at `root`.
fn scan(root: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    // Private words (user name, local paths of the dirty room) come from the
    // private configuration of the export (ADR 0031), which only the internal
    // repository has.
    let private = crate::export::private_words(root);
    for file in repo_files(root)? {
        if let Some(reason) = path_violation(&file) {
            out.push(format!("{file}: {reason}"));
            continue;
        }
        if !CODE_DIRS.iter().any(|d| file.starts_with(d)) {
            continue;
        }
        // Binary files (fonts, samples) are not text: skip them.
        let Ok(text) = std::fs::read_to_string(root.join(&file)) else {
            continue;
        };
        for (line, marker) in content_violations(&text) {
            out.push(format!("{file}:{line}: marker `{marker}`"));
        }
        let lower = text.to_ascii_lowercase();
        if let Some(index) = private.iter().position(|w| lower.contains(w.as_str())) {
            out.push(format!(
                "{file}: private word {} of .claude/export.txt",
                index + 1
            ));
        }
    }
    Ok(out)
}

/// `cargo xtask clean-room`.
///
/// # Errors
///
/// The violations, one per line.
pub fn run(root: &Path) -> Result<(), String> {
    let found = scan(root)?;
    if found.is_empty() {
        println!("clean-room: ok");
        Ok(())
    } else {
        Err(format!(
            "clean room violated (ADR 0002):\n  {}",
            found.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_room_paths_fail() {
        assert!(path_violation("re/notes.md").is_some());
        assert!(path_violation(&format!("docs/{}.cany/x", "investigation")).is_some());
        assert!(path_violation("samples/capture/log.txt").is_some());
        assert!(path_violation("tmp/agent-session-1.json").is_some());
        assert!(path_violation("tools/project.gpr").is_some());
        assert!(path_violation("bin/app.exe").is_some());
    }

    #[test]
    fn clean_paths_pass() {
        assert!(path_violation("README.md").is_none());
        assert!(path_violation("crates/ricuci-geom/src/lib.rs").is_none());
        assert!(path_violation("samples/pe11/10-rect-fill.pes").is_none());
        assert!(path_violation("spec/formats/pes-v11-objects.md").is_none());
        assert!(path_violation("docs/ricerca/flussi-pe-design.md").is_none());
        // A file named like a folder is not a folder.
        assert!(path_violation("src/capture").is_none());
    }

    #[test]
    fn decompiler_names_fail() {
        let text = format!("let x = {}_{};", "FUN", "00401a2f");
        assert_eq!(content_violations(&text).len(), 1);
        let text = format!("// {}{} code", "Ghi", "dra");
        assert_eq!(content_violations(&text).len(), 1);
    }

    #[test]
    fn similar_words_pass() {
        // The prefix alone, without 8 hex digits, is a normal identifier.
        let text = format!("let {}_COUNT = 3; let {}_x = 1;", "FUN", "DAT");
        assert!(content_violations(&text).is_empty());
        assert!(content_violations("fn fill_region() {}").is_empty());
    }

    #[test]
    fn this_file_does_not_match_itself() {
        assert!(content_violations(include_str!("clean_room.rs")).is_empty());
    }
}
