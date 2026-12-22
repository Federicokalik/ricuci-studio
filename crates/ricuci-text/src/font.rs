// SPDX-License-Identifier: AGPL-3.0-or-later

//! A font read from bytes (ADR 0019, points 1–3).
//!
//! The bytes are untrusted: the size is checked before anything else, the
//! tables are read with `skrifa` (bounds-checked, no `unsafe` here), and the
//! per-glyph and per-layout limits of the crate apply when outlines are read.

use std::fmt;
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::{BuiltinFont, FontInfo, MAX_FONT_BYTES, TextError};

/// SHA-256 of a font file: its identity in the `.ric` file and in the
/// caches (ADR 0019, point 9; ADR 0021, point 6).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontDigest(pub [u8; 32]);

impl FontDigest {
    /// The digest of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }

    /// Lower-case hexadecimal, 64 characters: the name of the cached file.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        out
    }

    /// The digest written by [`Self::to_hex`]; `None` for anything else
    /// (wrong length, upper case, other characters).
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, [high, low]) in bytes.as_chunks::<2>().0.iter().enumerate() {
            out[i] = (nibble(*high)? << 4) | nibble(*low)?;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for FontDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FontDigest({})", self.to_hex())
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// A font ready for layout. Cheap to clone (the bytes are shared).
#[derive(Clone, Debug)]
pub struct Font {
    bytes: Arc<[u8]>,
    digest: FontDigest,
    info: FontInfo,
}

impl Font {
    /// Reads a font from untrusted bytes.
    ///
    /// The family comes from the `name` table; the category is unknown; the
    /// minimum height is computed from the thinnest stroke
    /// ([`crate::MIN_STROKE_MM`]).
    ///
    /// # Errors
    ///
    /// [`TextError::TooLarge`] over [`MAX_FONT_BYTES`]; [`TextError::Malformed`]
    /// for bytes that are not a font; [`TextError::NoOutlines`] for a font
    /// without glyph outlines.
    pub fn from_bytes(bytes: Arc<[u8]>) -> Result<Self, TextError> {
        if bytes.len() > MAX_FONT_BYTES {
            return Err(TextError::TooLarge);
        }
        skrifa::FontRef::new(&bytes).map_err(|_| TextError::Malformed)?;
        let digest = FontDigest::of(&bytes);
        // P7 slice T: family from the `name` table, outlines check, minimum
        // height from the thinnest stroke.
        let info = FontInfo {
            family: String::new(),
            category: None,
            min_height_mm: 0.0,
            max_height_mm: f64::INFINITY,
        };
        Ok(Self {
            bytes,
            digest,
            info,
        })
    }

    /// A built-in font, with its own family, category and heights.
    ///
    /// # Errors
    ///
    /// As [`Self::from_bytes`]; a test checks that every built-in font reads.
    pub fn builtin(font: BuiltinFont) -> Result<Self, TextError> {
        let mut out = Self::from_bytes(Arc::from(font.bytes()))?;
        out.info = font.info();
        Ok(out)
    }

    /// The font file.
    #[must_use]
    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// The digest of the font file.
    #[must_use]
    pub const fn digest(&self) -> FontDigest {
        self.digest
    }

    /// Family, category and recommended heights.
    #[must_use]
    pub const fn info(&self) -> &FontInfo {
        &self.info
    }

    /// The same font with another description (the category of a library
    /// font, known from the library's list).
    #[must_use]
    pub fn with_info(mut self, info: FontInfo) -> Self {
        self.info = info;
        self
    }

    /// Whether the font has an outline for `ch`.
    #[must_use]
    pub fn has_glyph(&self, ch: char) -> bool {
        use skrifa::MetadataProvider as _;
        skrifa::FontRef::new(&self.bytes)
            .ok()
            .and_then(|f| f.charmap().map(ch))
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_hex_round_trip() {
        let d = FontDigest::of(b"abc");
        assert_eq!(
            d.to_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(FontDigest::from_hex(&d.to_hex()), Some(d));
        assert_eq!(FontDigest::from_hex("BA78"), None);
        assert_eq!(FontDigest::from_hex(&d.to_hex().to_uppercase()), None);
    }

    #[test]
    fn every_builtin_font_reads() {
        for font in BuiltinFont::ALL {
            let f = Font::builtin(font).unwrap_or_else(|e| panic!("{font:?}: {e}"));
            assert!(f.has_glyph('A'), "{font:?}");
            assert!(f.has_glyph('è'), "{font:?}");
        }
    }

    #[test]
    fn garbage_and_huge_inputs_are_refused() {
        assert_eq!(
            Font::from_bytes(Arc::from(&b"not a font"[..])).err(),
            Some(TextError::Malformed)
        );
        let huge = vec![0u8; MAX_FONT_BYTES + 1];
        assert_eq!(
            Font::from_bytes(Arc::from(huge)).err(),
            Some(TextError::TooLarge)
        );
    }
}
