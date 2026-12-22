// SPDX-License-Identifier: AGPL-3.0-or-later

//! Online font libraries (ADR 0021): what each one is, its list of fonts,
//! and the check of a downloaded file.
//!
//! No network here (ADR 0004): the app downloads, only after the user has
//! accepted the library's terms and privacy (ADR 0021, point 3), and hands
//! the bytes to [`verify`] before [`crate::Font::from_bytes`].

use serde_json::Value;
use sha1::{Digest as _, Sha1};

use crate::{Category, MAX_FONT_BYTES, TextError};

/// Largest Fontsource list read, bytes (16 MiB).
const MAX_LIST_BYTES: usize = 16 * 1024 * 1024;

/// Most entries of a Fontsource list.
const MAX_LIST_ENTRIES: usize = 20_000;

/// The weight the libraries offer: regular.
const REGULAR_WEIGHT: u16 = 400;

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

/// One line of [`GOOGLE_FONTS_LIST`].
struct GoogleRow<'a> {
    family: &'a str,
    category: Category,
    license: &'a str,
    path: &'a str,
    sha1: [u8; 20],
}

impl<'a> GoogleRow<'a> {
    fn parse(line: &'a str) -> Result<Self, TextError> {
        let mut fields = line.split('\t');
        let mut next = || {
            fields
                .next()
                .filter(|f| !f.is_empty())
                .ok_or(TextError::Malformed)
        };
        let (family, category, license, path, sha1) = (next()?, next()?, next()?, next()?, next()?);
        let category = match category {
            "sans" => Category::Sans,
            "serif" => Category::Serif,
            "handwriting" => Category::Handwriting,
            "display" => Category::Display,
            "monospace" => Category::Monospace,
            _ => return Err(TextError::Malformed),
        };
        if fields.next().is_some() || path.split('/').any(|p| matches!(p, "" | "." | "..")) {
            return Err(TextError::Malformed);
        }
        Ok(Self {
            family,
            category,
            license,
            path,
            sha1: parse_sha1(sha1).ok_or(TextError::Malformed)?,
        })
    }
}

fn parse_sha1(text: &str) -> Option<[u8; 20]> {
    if text.len() != 40 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// A repository path in a URL: `[` and `]` of the variable fonts, and any
/// other character that is not plain, as `%XX`.
fn percent_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~,".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The shipped Google Fonts list ([`GOOGLE_FONTS_LIST`]), with only the
/// allowed licences.
///
/// # Errors
///
/// [`TextError::Malformed`] for a line that does not parse (a test checks the
/// shipped list).
pub fn google_fonts() -> Result<Vec<CatalogEntry>, TextError> {
    let mut out = Vec::new();
    for line in GOOGLE_FONTS_LIST.lines() {
        let row = GoogleRow::parse(line)?;
        if let Some(license) = License::from_spdx(row.license) {
            out.push(CatalogEntry {
                source: SourceId::GoogleFonts,
                key: row.path.to_owned(),
                family: row.family.to_owned(),
                category: row.category,
                license,
            });
        }
    }
    Ok(out)
}

/// The file of a Google Fonts entry: URL at [`GOOGLE_FONTS_COMMIT`] and git
/// blob check.
///
/// # Errors
///
/// [`TextError::Malformed`] when the entry is not a Google Fonts entry of the
/// shipped list.
pub fn google_fonts_file(entry: &CatalogEntry) -> Result<FileRef, TextError> {
    if entry.source != SourceId::GoogleFonts {
        return Err(TextError::Malformed);
    }
    for line in GOOGLE_FONTS_LIST.lines() {
        let row = GoogleRow::parse(line)?;
        if row.path == entry.key {
            let path = percent_encode(row.path);
            return Ok(FileRef {
                url: format!(
                    "https://raw.githubusercontent.com/google/fonts/{GOOGLE_FONTS_COMMIT}/ofl/{path}"
                ),
                integrity: Integrity::GitBlob { sha1: row.sha1 },
            });
        }
    }
    Err(TextError::Malformed)
}

/// The Fontsource list from the JSON of `GET https://api.fontsource.org/v1/fonts`,
/// with only the allowed licences and the families with the `latin` subset.
///
/// # Errors
///
/// [`TextError::Malformed`] for JSON that does not have the expected shape;
/// [`TextError::TooLarge`] over 16 MiB or 20 000 entries.
pub fn fontsource_list(json: &[u8]) -> Result<Vec<CatalogEntry>, TextError> {
    let list = parse_json(json)?;
    let list = list.as_array().ok_or(TextError::Malformed)?;
    if list.len() > MAX_LIST_ENTRIES {
        return Err(TextError::TooLarge);
    }
    let mut out = Vec::new();
    for font in list {
        let id = text_field(font, "id")?;
        let family = text_field(font, "family")?;
        let category = text_field(font, "category")?;
        let subsets = font
            .get("subsets")
            .and_then(Value::as_array)
            .ok_or(TextError::Malformed)?;
        // No licence is a licence that is not allowed.
        let license = font
            .get("license")
            .and_then(Value::as_str)
            .and_then(License::from_spdx);
        let (Some(license), Some(category)) = (license, fontsource_category(category)) else {
            continue;
        };
        let latin = subsets.iter().any(|s| s.as_str() == Some("latin"));
        // An id outside the known alphabet has no details URL.
        if latin && fontsource_details_url(id).is_some() {
            out.push(CatalogEntry {
                source: SourceId::Fontsource,
                key: id.to_owned(),
                family: family.to_owned(),
                category,
                license,
            });
        }
    }
    Ok(out)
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
    let font = parse_json(json)?;
    let version = text_field(&font, "npmVersion")?;
    let variants = font
        .get("variants")
        .and_then(Value::as_object)
        .ok_or(TextError::Malformed)?;
    // The closest weight to the regular one; the lighter of two as close.
    let (_, subsets) = variants
        .iter()
        .filter_map(|(weight, styles)| {
            let weight: u16 = weight.parse().ok()?;
            let subsets = styles.get("normal")?;
            ttf_url(subsets, "latin")?;
            Some(((weight.abs_diff(REGULAR_WEIGHT), weight), subsets))
        })
        .min_by_key(|(key, _)| *key)
        .ok_or(TextError::Malformed)?;
    let versioned = format!("@{version}/");
    ["latin", "latin-ext"]
        .into_iter()
        .filter_map(|subset| ttf_url(subsets, subset))
        .map(|url| {
            let plain = url.bytes().all(|b| b.is_ascii_graphic());
            if plain && allowed_url(SourceId::Fontsource, url) && url.contains(&versioned) {
                Ok(FileRef {
                    url: url.to_owned(),
                    integrity: Integrity::SizeCap,
                })
            } else {
                Err(TextError::Malformed)
            }
        })
        .collect()
}

fn parse_json(json: &[u8]) -> Result<Value, TextError> {
    if json.len() > MAX_LIST_BYTES {
        return Err(TextError::TooLarge);
    }
    serde_json::from_slice(json).map_err(|_| TextError::Malformed)
}

/// A field that must be a string with something in it.
fn text_field<'a>(value: &'a Value, name: &str) -> Result<&'a str, TextError> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(TextError::Malformed)
}

/// `None` for the kinds that are not shown (`other`, `icons`).
fn fontsource_category(name: &str) -> Option<Category> {
    match name {
        "sans-serif" => Some(Category::Sans),
        "serif" | "slab-serif" => Some(Category::Serif),
        "handwriting" => Some(Category::Handwriting),
        "display" => Some(Category::Display),
        "monospace" => Some(Category::Monospace),
        _ => None,
    }
}

fn ttf_url<'a>(subsets: &'a Value, subset: &str) -> Option<&'a str> {
    subsets.get(subset)?.get("url")?.get("ttf")?.as_str()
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
    if bytes.len() > MAX_FONT_BYTES {
        return Err(TextError::TooLarge);
    }
    match file.integrity {
        Integrity::SizeCap => Ok(()),
        Integrity::GitBlob { sha1 } => {
            let mut hasher = Sha1::new();
            hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
            hasher.update(bytes);
            if hasher.finalize()[..] == sha1[..] {
                Ok(())
            } else {
                Err(TextError::Integrity)
            }
        }
    }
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
    let query = fold(query.trim());
    let mut found: Vec<(String, &CatalogEntry)> = entries
        .iter()
        .filter(|e| category.is_none_or(|c| e.category == c))
        .map(|e| (fold(&e.family), e))
        .filter(|(family, _)| family.contains(&query))
        .collect();
    found.sort_by(|a, b| (&a.0, &a.1.family).cmp(&(&b.0, &b.1.family)));
    found.into_iter().map(|(_, e)| e).collect()
}

/// Lower case without the accents of the Latin-1 letters.
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        // Combining accents, for a query typed in decomposed form.
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' | 'ø' => 'o',
            'ù'..='ü' => 'u',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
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

    #[test]
    fn google_urls_encode_the_brackets() {
        let list = google_fonts().unwrap();
        let entry = list.iter().find(|e| e.family == "Caveat").unwrap();
        let file = google_fonts_file(entry).unwrap();
        assert_eq!(
            file.url,
            format!(
                "https://raw.githubusercontent.com/google/fonts/{GOOGLE_FONTS_COMMIT}/ofl/caveat/Caveat%5Bwght%5D.ttf"
            )
        );
        for entry in &list {
            let path = percent_encode(&entry.key);
            assert!(path.bytes().all(|b| b.is_ascii_graphic()) && !path.contains('['));
        }
        let mut other = entry.clone();
        other.key = "caveat/Other.ttf".into();
        assert_eq!(google_fonts_file(&other), Err(TextError::Malformed));
        other = entry.clone();
        other.source = SourceId::Fontsource;
        assert_eq!(google_fonts_file(&other), Err(TextError::Malformed));
    }

    #[test]
    fn bad_google_lines_are_refused() {
        let sha = "2ecf01bdec7b6a8568825da840897f9b0aee8a86";
        let ok = format!("A\tsans\tOFL-1.1\ta/A.ttf\t{sha}");
        assert!(GoogleRow::parse(&ok).is_ok());
        for bad in [
            String::new(),
            "A\tsans\tOFL-1.1\ta/A.ttf".into(),
            format!("{ok}\tx"),
            ok.replace("sans", "slab"),
            ok.replace("a/A", "../A"),
            ok.replace("2ecf", "+ecf"),
            ok.replace("2ecf", "é\u{e9}"),
        ] {
            assert!(GoogleRow::parse(&bad).is_err(), "{bad}");
        }
    }

    fn font(id: &str, category: &str, license: &str, subset: &str) -> String {
        format!(
            r#"{{"id":"{id}","family":"F {id}","subsets":["{subset}"],"weights":[400],
               "styles":["normal"],"category":"{category}","license":"{license}","type":"google"}}"#
        )
    }

    #[test]
    fn fontsource_list_keeps_what_the_app_can_show() {
        let json = format!(
            "[{}]",
            [
                font("caveat", "handwriting", "OFL-1.1", "latin"),
                font("slab", "slab-serif", "Apache-2.0", "latin"),
                font("paid", "sans-serif", "Commercial", "latin"),
                font("icons", "icons", "OFL-1.1", "latin"),
                font("greek", "serif", "OFL-1.1", "greek"),
                font("../up", "serif", "OFL-1.1", "latin"),
            ]
            .join(",")
        );
        let list = fontsource_list(json.as_bytes()).unwrap();
        let keys: Vec<_> = list.iter().map(|e| (e.key.as_str(), e.category)).collect();
        assert_eq!(
            keys,
            vec![("caveat", Category::Handwriting), ("slab", Category::Serif)]
        );
        assert_eq!(list[0].license, License::Ofl11);
    }

    #[test]
    fn fontsource_list_checks_shape_and_size() {
        for bad in ["", "{}", "[1]", r#"[{"id":"a"}]"#] {
            assert_eq!(
                fontsource_list(bad.as_bytes()),
                Err(TextError::Malformed),
                "{bad}"
            );
        }
        let long = format!("[{}1]", "1,".repeat(MAX_LIST_ENTRIES));
        assert_eq!(fontsource_list(long.as_bytes()), Err(TextError::TooLarge));
        let big = vec![b' '; MAX_LIST_BYTES + 1];
        assert_eq!(fontsource_list(&big), Err(TextError::TooLarge));
    }

    fn details(variants: &str) -> String {
        format!(r#"{{"id":"x","family":"X","npmVersion":"5.3.1","variants":{{{variants}}}}}"#)
    }

    fn variant(weight: u16, subset: &str, base: &str) -> String {
        format!(
            r#""{weight}":{{"normal":{{"{subset}":{{"url":{{"ttf":"{base}/{subset}-{weight}-normal.ttf"}}}}}}}}"#
        )
    }

    const CDN: &str = "https://cdn.jsdelivr.net/fontsource/fonts/x@5.3.1";

    #[test]
    fn fontsource_files_are_the_closest_weight_latin_first() {
        let json = details(&[variant(300, "latin", CDN), variant(500, "latin", CDN)].join(","));
        let files = fontsource_files(json.as_bytes()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].url, format!("{CDN}/latin-300-normal.ttf"));
        assert_eq!(files[0].integrity, Integrity::SizeCap);

        let both = format!(
            r#""400":{{"normal":{{"latin-ext":{{"url":{{"ttf":"{CDN}/latin-ext-400-normal.ttf"}}}},
               "latin":{{"url":{{"ttf":"{CDN}/latin-400-normal.ttf"}}}}}}}}"#
        );
        let files = fontsource_files(details(&both).as_bytes()).unwrap();
        let urls: Vec<_> = files.iter().map(|f| f.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                format!("{CDN}/latin-400-normal.ttf"),
                format!("{CDN}/latin-ext-400-normal.ttf")
            ]
        );
    }

    #[test]
    fn fontsource_files_refuse_other_hosts_and_floating_versions() {
        for base in [
            "https://evil.example/x@5.3.1",
            "http://cdn.jsdelivr.net/x@5.3.1",
            "https://cdn.jsdelivr.net/fontsource/fonts/x@latest",
            "https://cdn.jsdelivr.net/fontsource/fonts/x y@5.3.1",
        ] {
            let json = details(&variant(400, "latin", base));
            assert_eq!(
                fontsource_files(json.as_bytes()),
                Err(TextError::Malformed),
                "{base}"
            );
        }
        let greek = details(&variant(400, "greek", CDN));
        assert_eq!(
            fontsource_files(greek.as_bytes()),
            Err(TextError::Malformed)
        );
    }

    #[test]
    fn verify_checks_the_blob_digest_and_the_cap() {
        // `printf 'hello\n' | git hash-object --stdin`
        let sha1 = parse_sha1("ce013625030ba8dba906f756967f9e9ca394464a").unwrap();
        let blob = FileRef {
            url: String::new(),
            integrity: Integrity::GitBlob { sha1 },
        };
        assert_eq!(verify(&blob, b"hello\n"), Ok(()));
        assert_eq!(verify(&blob, b"hello"), Err(TextError::Integrity));
        let cap = FileRef {
            integrity: Integrity::SizeCap,
            ..blob
        };
        assert_eq!(verify(&cap, b"anything"), Ok(()));
        let huge = vec![0; MAX_FONT_BYTES + 1];
        assert_eq!(verify(&cap, &huge), Err(TextError::TooLarge));
    }

    #[test]
    fn search_ignores_case_and_accents_and_sorts() {
        let entry = |family: &str, category| CatalogEntry {
            source: SourceId::Fontsource,
            key: family.into(),
            family: family.into(),
            category,
            license: License::Mit,
        };
        let list = [
            entry("Zeta Càffè", Category::Sans),
            entry("caffe Uno", Category::Serif),
            entry("Altro", Category::Sans),
        ];
        let names = |q: &str, c| -> Vec<&str> {
            search(&list, q, c)
                .iter()
                .map(|e| e.family.as_str())
                .collect()
        };
        assert_eq!(names("CAFFÈ", None), vec!["caffe Uno", "Zeta Càffè"]);
        assert_eq!(
            names("caffe\u{300}", Some(Category::Sans)),
            vec!["Zeta Càffè"]
        );
        assert_eq!(names("", None), vec!["Altro", "caffe Uno", "Zeta Càffè"]);
    }
}
