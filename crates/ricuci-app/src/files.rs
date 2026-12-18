// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files on the desktop and in the browser: dialogs, drag and drop, download
//! (ADR 0012, point 6).
//!
//! Slice F fills it in (`docs/plans/P4-specs/files.md`).

use ricuci_formats::Format;

/// Name of a format in the «Salva come…» menu: the extension in capitals.
#[must_use]
pub fn format_label(format: Format) -> String {
    format.extension().to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_read_in_capitals() {
        assert_eq!(format_label(Format::Pes), "PES");
        assert_eq!(format_label(Format::Vp3), "VP3");
    }
}
