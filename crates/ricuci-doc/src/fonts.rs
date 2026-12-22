// SPDX-License-Identifier: AGPL-3.0-or-later

//! The fonts a document can use (ADR 0019, point 9).
//!
//! The document refers to fonts ([`FontRef`]); the bytes live here. The
//! built-in fonts are always present; the app adds downloaded and local
//! fonts, by their SHA-256, when it has them (from its cache or a new
//! download). A text whose font is missing has no stitches, with the
//! reason.

use std::collections::BTreeMap;

use ricuci_text::{BuiltinFont, Font, FontDigest};

use crate::FontRef;

/// The fonts available to the stitches of a document.
#[derive(Clone, Debug)]
pub struct FontLibrary {
    builtin: Vec<(BuiltinFont, Font)>,
    added: BTreeMap<FontDigest, Font>,
}

impl Default for FontLibrary {
    fn default() -> Self {
        Self::new()
    }
}

impl FontLibrary {
    /// The built-in fonts only. A built-in font that does not read (a test
    /// checks that none fails) is left out.
    #[must_use]
    pub fn new() -> Self {
        Self {
            builtin: BuiltinFont::ALL
                .into_iter()
                .filter_map(|f| Font::builtin(f).ok().map(|font| (f, font)))
                .collect(),
            added: BTreeMap::new(),
        }
    }

    /// Adds a downloaded or local font; returns its digest. Adding the same
    /// bytes twice keeps one copy.
    pub fn add(&mut self, font: Font) -> FontDigest {
        let digest = font.digest();
        self.added.entry(digest).or_insert(font);
        digest
    }

    /// The font of `font`, when present. A library or local reference is
    /// found by its digest only.
    #[must_use]
    pub fn get(&self, font: &FontRef) -> Option<&Font> {
        match font {
            FontRef::Builtin(b) => self.builtin.iter().find(|(f, _)| f == b).map(|(_, f)| f),
            FontRef::Library { digest, .. } | FontRef::Local { digest, .. } => {
                self.added.get(digest)
            }
        }
    }

    /// Whether a font with this digest was added.
    #[must_use]
    pub fn contains(&self, digest: &FontDigest) -> bool {
        self.added.contains_key(digest)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn builtin_fonts_are_always_there_and_added_ones_by_digest() {
        let mut lib = FontLibrary::new();
        for f in BuiltinFont::ALL {
            assert!(lib.get(&FontRef::Builtin(f)).is_some(), "{f:?}");
        }
        let bytes: Arc<[u8]> = Arc::from(BuiltinFont::Caveat.bytes());
        let font = Font::from_bytes(bytes).unwrap();
        let digest = font.digest();
        let local = FontRef::Local {
            family: "Caveat".into(),
            digest,
        };
        assert!(lib.get(&local).is_none());
        assert_eq!(lib.add(font), digest);
        assert!(lib.contains(&digest));
        assert!(lib.get(&local).is_some());
    }
}
