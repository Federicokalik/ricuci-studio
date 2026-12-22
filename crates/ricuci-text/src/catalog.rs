// SPDX-License-Identifier: AGPL-3.0-or-later

//! Online font libraries (ADR 0021): what each one is, its list of fonts,
//! and the check of a downloaded file.
//!
//! No network here (ADR 0004): the app downloads, only after the user has
//! accepted the library's terms and privacy (ADR 0021, point 3), and hands
//! the bytes to [`verify`] before [`crate::Font::from_bytes`].

use crate::{Category, TextError};

/// A font library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceId {
    /// Google Fonts, from the `google/fonts` repository at a fixed commit;
    /// the list is shipped with the app.
    GoogleFonts,
    /// Fontsource: Google Fonts and other open fonts; the list comes from
    /// its API, the files from the jsDelivr CDN with a version in the URL.
    Fontsource,
}

impl SourceId {
    /// Stable identifier, written in the `.ric` file and in the settings.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::GoogleFonts => "google-fonts",
            Self::Fontsource => "fontsource",
        }
    }

    /// The library with this identifier.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        SOURCES.iter().map(|s| s.id).find(|s| s.id() == id)
    }

    /// The rules of the library.
    #[must_use]
    pub fn source(self) -> &'static FontSource {
        match self {
            Self::GoogleFonts => &SOURCES[0],
            Self::Fontsource => &SOURCES[1],
        }
    }
}

/// The rules of a font library (ADR 0021, point 2). A new library is a new
/// entry of [`SOURCES`] that follows the same rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontSource {
    /// Identifier.
    pub id: SourceId,
    /// Name shown to the user.
    pub name: &'static str,
    /// The only hosts the app may contact for this library, over HTTPS.
    pub hosts: &'static [&'static str],
    /// Pages with the terms of use, shown before the user accepts.
    pub terms_urls: &'static [&'static str],
    /// Pages with the privacy policy, shown before the user accepts.
    pub privacy_urls: &'static [&'static str],
}

/// The libraries of the P7.
pub const SOURCES: [FontSource; 2] = [
    FontSource {
        id: SourceId::GoogleFonts,
        name: "Google Fonts",
        hosts: &["raw.githubusercontent.com"],
        terms_urls: &[
            "https://docs.github.com/en/site-policy/github-terms/github-terms-of-service",
        ],
        privacy_urls: &[
            "https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement",
        ],
    },
    FontSource {
        id: SourceId::Fontsource,
        name: "Fontsource",
        hosts: &["api.fontsource.org", "cdn.jsdelivr.net"],
        terms_urls: &["https://fontsource.org", "https://www.jsdelivr.com/terms"],
        privacy_urls: &["https://www.jsdelivr.com/terms/privacy-policy-jsdelivr-net"],
    },
];

/// Commit of `google/fonts` the shipped list was made from (`cargo xtask
/// fonts-catalog`). Every Google Fonts URL uses it, so a file never changes.
pub const GOOGLE_FONTS_COMMIT: &str = "ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9";

/// The shipped list of Google Fonts: one line per family, tab-separated:
/// family, category (`sans`, `serif`, `handwriting`, `display`,
/// `monospace`), licence (SPDX), path under `ofl/`, git blob SHA-1
/// (hexadecimal) of the file.
pub const GOOGLE_FONTS_LIST: &str = include_str!("../catalog/google-fonts.tsv");

/// The licences a library font may have (ADR 0021, point 4). Fonts with any
/// other licence are not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum License {
    /// SIL Open Font License 1.1.
    Ofl11,
    /// Apache License 2.0.
    Apache20,
    /// Ubuntu Font Licence 1.0.
    Ufl10,
    /// MIT.
    Mit,
    /// Creative Commons Zero 1.0.
    Cc010,
    /// The Unlicense.
    Unlicense,
}

impl License {
    /// The licence with this SPDX identifier (case-insensitive); `None` for a
    /// licence that is not allowed, or an expression with more licences.
    #[must_use]
    pub fn from_spdx(id: &str) -> Option<Self> {
        let id = id.trim();
        [
            ("OFL-1.1", Self::Ofl11),
            ("Apache-2.0", Self::Apache20),
            ("UFL-1.0", Self::Ufl10),
            ("MIT", Self::Mit),
            ("CC0-1.0", Self::Cc010),
            ("Unlicense", Self::Unlicense),
        ]
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(id))
        .map(|(_, l)| l)
    }

    /// SPDX identifier.
    #[must_use]
    pub const fn spdx(self) -> &'static str {
        match self {
            Self::Ofl11 => "OFL-1.1",
            Self::Apache20 => "Apache-2.0",
            Self::Ufl10 => "UFL-1.0",
            Self::Mit => "MIT",
            Self::Cc010 => "CC0-1.0",
            Self::Unlicense => "Unlicense",
        }
    }
}

/// How a downloaded file is checked before it is read (ADR 0021, point 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Integrity {
    /// Git blob SHA-1 from the shipped list (Google Fonts): the SHA-1 of
    /// `blob <length>\0<bytes>`, which covers the length too.
    GitBlob {
        /// The digest.
        sha1: [u8; 20],
    },
    /// Only the size cap: the library publishes no digest (Fontsource). The
    /// URL has a version; the document keeps the SHA-256 of the file it was
    /// made with.
    SizeCap,
}

/// One downloadable font of a library: the regular weight (400, normal) of a
/// family, or the closest one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    /// The library.
    pub source: SourceId,
    /// Library-specific key: the path under `ofl/` (Google Fonts) or the
    /// font id (Fontsource).
    pub key: String,
    /// Family name.
    pub family: String,
    /// Kind of typeface.
    pub category: Category,
    /// Licence.
    pub license: License,
}

/// A file to download, with its check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRef {
    /// HTTPS URL on one of the hosts of the library, with a commit or a
    /// version in it.
    pub url: String,
    /// The check of the bytes.
    pub integrity: Integrity,
}

/// The shipped Google Fonts list ([`GOOGLE_FONTS_LIST`]), with only the
/// allowed licences.
///
/// # Errors
///
/// [`TextError::Malformed`] for a line that does not parse (a test checks the
/// shipped list).
pub fn google_fonts() -> Result<Vec<CatalogEntry>, TextError> {
    Err(TextError::NotImplemented)
}

/// The file of a Google Fonts entry: URL at [`GOOGLE_FONTS_COMMIT`] and git
/// blob check.
///
/// # Errors
///
/// [`TextError::Malformed`] when the entry is not a Google Fonts entry of the
/// shipped list.
pub fn google_fonts_file(entry: &CatalogEntry) -> Result<FileRef, TextError> {
    let _ = entry;
    Err(TextError::NotImplemented)
}

/// The Fontsource list from the JSON of `GET https://api.fontsource.org/v1/fonts`,
/// with only the allowed licences and the families with the `latin` subset.
///
/// # Errors
///
/// [`TextError::Malformed`] for JSON that does not have the expected shape;
/// [`TextError::TooLarge`] over 16 MiB or 20 000 entries.
pub fn fontsource_list(json: &[u8]) -> Result<Vec<CatalogEntry>, TextError> {
    let _ = json;
    Err(TextError::NotImplemented)
}

/// The files of a Fontsource font from the JSON of
/// `GET https://api.fontsource.org/v1/fonts/<id>`: the TTF of weight 400 (or
/// the closest), style normal, subsets `latin` then `latin-ext` when present.
/// URLs with the npm version, on `cdn.jsdelivr.net`.
///
/// # Errors
///
/// [`TextError::Malformed`] for JSON that does not have the expected shape,
/// or a URL on another host.
pub fn fontsource_files(json: &[u8]) -> Result<Vec<FileRef>, TextError> {
    let _ = json;
    Err(TextError::NotImplemented)
}

/// The URL of the list of a library, when it is not shipped: Fontsource only.
#[must_use]
pub const fn list_url(source: SourceId) -> Option<&'static str> {
    match source {
        SourceId::GoogleFonts => None,
        SourceId::Fontsource => Some("https://api.fontsource.org/v1/fonts"),
    }
}

/// The URL of the details of a Fontsource font.
#[must_use]
pub fn fontsource_details_url(id: &str) -> Option<String> {
    let ok = !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok.then(|| format!("https://api.fontsource.org/v1/fonts/{id}"))
}

/// Whether `url` is HTTPS on one of the hosts of `source` (ADR 0021,
/// point 5): the app checks every URL it is about to fetch, and the final
/// URL after redirects.
#[must_use]
pub fn allowed_url(source: SourceId, url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    source.source().hosts.contains(&host)
}

/// Checks downloaded bytes against their [`Integrity`] and the size cap
/// ([`crate::MAX_FONT_BYTES`]).
///
/// # Errors
///
/// [`TextError::TooLarge`] over the cap; [`TextError::Integrity`] for a
/// digest that does not match.
pub fn verify(file: &FileRef, bytes: &[u8]) -> Result<(), TextError> {
    let _ = (file, bytes);
    Err(TextError::NotImplemented)
}

/// The entries whose family contains `query` (case-insensitive, ignoring
/// accents of the Latin-1 range) and, when given, of `category`; in family
/// order.
#[must_use]
pub fn search<'a>(
    entries: &'a [CatalogEntry],
    query: &str,
    category: Option<Category>,
) -> Vec<&'a CatalogEntry> {
    let _ = (entries, query, category);
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_stay_on_the_hosts_of_their_library() {
        assert!(allowed_url(
            SourceId::GoogleFonts,
            "https://raw.githubusercontent.com/google/fonts/x/ofl/a.ttf"
        ));
        assert!(!allowed_url(
            SourceId::GoogleFonts,
            "http://raw.githubusercontent.com/google/fonts/x/ofl/a.ttf"
        ));
        assert!(!allowed_url(
            SourceId::GoogleFonts,
            "https://raw.githubusercontent.com.evil.example/a.ttf"
        ));
        assert!(!allowed_url(
            SourceId::GoogleFonts,
            "https://cdn.jsdelivr.net/a.ttf"
        ));
        assert!(allowed_url(
            SourceId::Fontsource,
            "https://cdn.jsdelivr.net/a.ttf"
        ));
        assert!(!allowed_url(
            SourceId::Fontsource,
            "https://user@cdn.jsdelivr.net/a.ttf"
        ));
        assert_eq!(
            fontsource_details_url("caveat").as_deref(),
            Some("https://api.fontsource.org/v1/fonts/caveat")
        );
        assert_eq!(fontsource_details_url("../x"), None);
    }

    #[test]
    fn licences_and_sources_round_trip() {
        for s in SOURCES {
            assert_eq!(SourceId::from_id(s.id.id()), Some(s.id));
            assert_eq!(s.id.source().id, s.id);
        }
        assert_eq!(License::from_spdx("ofl-1.1"), Some(License::Ofl11));
        assert_eq!(License::from_spdx("OFL-1.1 AND CC-BY-4.0"), None);
        assert_eq!(License::from_spdx("GPL-3.0"), None);
    }
}
