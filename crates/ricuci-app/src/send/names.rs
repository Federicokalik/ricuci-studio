// SPDX-License-Identifier: AGPL-3.0-or-later

//! File names that are safe on every system a USB key may visit.

use std::collections::BTreeSet;

use super::{OutFile, SendError};
use crate::files::{is_forbidden_in_name, is_reserved_name};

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
/// file on a disk that ignores case, or on one that stores accents in another
/// Unicode form (macOS keeps names decomposed), are refused too: the second
/// would replace the first without asking.
pub(super) fn check_names(files: &[OutFile]) -> Result<(), SendError> {
    let mut seen = BTreeSet::new();
    for file in files {
        if !is_safe_name(&file.name) || !seen.insert(same_file_key(&file.name)) {
            return Err(SendError::BadName(file.name.clone()));
        }
    }
    Ok(())
}

/// The key under which two names are the same file: lower case, then
/// composed (NFC).
pub(crate) fn same_file_key(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    name.to_lowercase().nfc().collect()
}

pub(crate) fn is_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FILE_NAME_BYTES
        && !name.chars().any(is_forbidden_in_name)
        // Windows drops them at the end: the file would get another name.
        // This refuses `.` and `..` as well.
        && !name.ends_with(['.', ' '])
        && !name.starts_with(' ')
        && !name.to_lowercase().ends_with(TEMPORARY_SUFFIX)
        && !is_reserved_name(name)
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
            "a\u{061C}",
            "a\u{200B}b",
            "a\u{200D}b",
            "a\u{2028}b",
            "a\u{2029}b",
            "\u{FEFF}a",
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
    fn every_proposed_name_can_be_sent() {
        for name in [
            "COM¹",
            "lpt³.x",
            "NU\u{200B}L",
            "\u{FEFF} con ",
            "a\u{2028}",
            ". .",
            "",
            &"\u{1F9F5}".repeat(200),
        ] {
            let proposed = crate::files::proposed_file_name(name, ricuci_formats::Format::Pes);
            assert!(is_safe_name(&proposed), "{name:?}: {proposed:?}");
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
        // «è» composed and decomposed (e + combining grave) is one file.
        assert_eq!(
            check_names(&[file("Ros\u{e8}.pes"), file("rose\u{300}.PES")]),
            Err(SendError::BadName("rose\u{300}.PES".into()))
        );
    }
}
