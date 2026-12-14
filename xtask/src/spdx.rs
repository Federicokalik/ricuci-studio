// SPDX-License-Identifier: AGPL-3.0-or-later

//! Licence header check (ADR 0007, `docs/CONVENTIONS.md`, «Licenze»).

use std::path::Path;

use crate::run::repo_files;

/// First line of every Rust source file.
pub const HEADER: &str = "// SPDX-License-Identifier: AGPL-3.0-or-later";

/// `true` if `text` starts with the header, ignoring a UTF-8 BOM.
fn has_header(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .lines()
        .next()
        .is_some_and(|line| line.trim_end() == HEADER)
}

/// `cargo xtask spdx`.
///
/// # Errors
///
/// The files without the header.
pub fn run(root: &Path) -> Result<(), String> {
    let mut missing = Vec::new();
    let mut checked = 0;
    for file in repo_files(root)? {
        if !file.ends_with(".rs") {
            continue;
        }
        checked += 1;
        let text = std::fs::read_to_string(root.join(&file))
            .map_err(|err| format!("cannot read {file}: {err}"))?;
        if !has_header(&text) {
            missing.push(file);
        }
    }
    if missing.is_empty() {
        println!("spdx: ok ({checked} Rust files)");
        Ok(())
    } else {
        Err(format!(
            "first line must be `{HEADER}` in:\n  {}",
            missing.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_detected() {
        assert!(has_header(&format!("{HEADER}\n\nfn main() {{}}\n")));
        assert!(has_header(&format!("\u{feff}{HEADER}\r\n")));
        assert!(!has_header("fn main() {}\n"));
        assert!(!has_header(&format!("\n{HEADER}\n")));
    }
}
