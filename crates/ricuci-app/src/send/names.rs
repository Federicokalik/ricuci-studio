// SPDX-License-Identifier: AGPL-3.0-or-later

//! File names that are safe on every system a USB key may visit.

use std::collections::BTreeSet;

use super::{OutFile, SendError};

/// Longest file name, bytes.
const MAX_FILE_NAME_BYTES: usize = 200;

/// Ending of the temporary files.
const TEMPORARY_SUFFIX: &str = ".ricuci-tmp";

/// Name of the temporary file of `name`, in the same folder.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn temporary_name(name: &str) -> String {
    format!(".{name}{TEMPORARY_SUFFIX}")
}

/// Checks every name before anything is written. Two names that are the same
/// file on a disk that ignores case are refused too: the second would replace
/// the first without asking.
pub(super) fn check_names(files: &[OutFile]) -> Result<(), SendError> {
    let mut seen = BTreeSet::new();
    for file in files {
        if !is_safe_name(&file.name) || !seen.insert(file.name.to_lowercase()) {
            return Err(SendError::BadName(file.name.clone()));
        }
    }
    Ok(())
}

fn is_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FILE_NAME_BYTES
        && !name.chars().any(is_forbidden)
        // Windows drops them at the end: the file would get another name.
        // This refuses `.` and `..` as well.
        && !name.ends_with(['.', ' '])
        && !name.starts_with(' ')
        && !name.to_lowercase().ends_with(TEMPORARY_SUFFIX)
        && !is_reserved(name)
}

/// Control characters, what Windows forbids (the separators and `:`, which
/// opens a drive or a hidden stream) and the invisible direction marks.
fn is_forbidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// The names Windows keeps for devices, in any case, with any extension.
fn is_reserved(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    base.strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|port| {
            let mut chars = port.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
                && chars.next().is_none()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names_and_look_alikes() {
        for name in [
            "con",
            "CON.pes",
            "nul .pes",
            "com1.dst",
            "LPT9",
            "COM¹.pes",
            "a:b",
            "a.",
            " a",
            ".a.ricuci-tmp",
            "a\u{202E}sep",
        ] {
            assert!(!is_safe_name(name), "{name:?}");
        }
        for name in [
            "Rosa canina.pes",
            "console.pes",
            "COM10.pes",
            "è 漢.vp3",
            ".a.pes",
        ] {
            assert!(is_safe_name(name), "{name:?}");
        }
    }

    #[test]
    fn the_same_file_twice_is_refused() {
        let file = |name: &str| OutFile {
            name: name.into(),
            bytes: Vec::new(),
        };
        assert_eq!(
            check_names(&[file("Rosa.pes"), file("rosa.PES")]),
            Err(SendError::BadName("rosa.PES".into()))
        );
        assert_eq!(check_names(&[file("a.pes"), file("b.pes")]), Ok(()));
    }
}
