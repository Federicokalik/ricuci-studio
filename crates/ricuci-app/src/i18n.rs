// SPDX-License-Identifier: AGPL-3.0-or-later

//! User-facing texts (`docs/CONVENTIONS.md`, «Lingua»).
//!
//! - Texts live in `locales/it.toml`; tables give the dotted key, so `zoom_in`
//!   under `[view]` is the key `view.zoom_in`.
//! - Keys are always string literals in calls to [`tr`] and [`tr_args`]. The
//!   contract test `tests/i18n_contract.rs` checks that every key used is
//!   defined, that every defined key is used, and that the shipped fonts have
//!   a glyph for every character.
//! - Placeholders are written `{name}` and filled by [`tr_args`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;

/// The Italian catalogue, the only language for now.
pub const IT_TOML: &str = include_str!("../locales/it.toml");

/// Error in a text catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    /// The file is not valid TOML.
    Syntax(String),
    /// A value is neither a text nor a table.
    NotText {
        /// Dotted key of the value.
        key: String,
    },
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(msg) => write!(f, "invalid catalogue: {msg}"),
            Self::NotText { key } => write!(f, "value of `{key}` is not a text"),
        }
    }
}

impl std::error::Error for CatalogError {}

/// Parses a catalogue into dotted keys and texts.
///
/// # Errors
///
/// [`CatalogError`] if the source is not TOML or holds a value that is not a
/// text.
pub fn parse_catalog(source: &str) -> Result<BTreeMap<String, String>, CatalogError> {
    let table: toml::Table = source
        .parse()
        .map_err(|err: toml::de::Error| CatalogError::Syntax(err.to_string()))?;
    let mut out = BTreeMap::new();
    flatten("", &table, &mut out)?;
    Ok(out)
}

fn flatten(
    prefix: &str,
    table: &toml::Table,
    out: &mut BTreeMap<String, String>,
) -> Result<(), CatalogError> {
    for (name, value) in table {
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        match value {
            toml::Value::String(text) => {
                out.insert(key, text.clone());
            }
            toml::Value::Table(inner) => flatten(&key, inner, out)?,
            _ => return Err(CatalogError::NotText { key }),
        }
    }
    Ok(())
}

fn catalog() -> &'static BTreeMap<String, String> {
    static CATALOG: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        parse_catalog(IT_TOML).unwrap_or_else(|err| {
            log::error!("{err}");
            BTreeMap::new()
        })
    })
}

/// Returns the text for `key`.
///
/// A missing key returns the key itself, so the gap shows on screen; the
/// contract test keeps it from shipping.
#[must_use]
pub fn tr(key: &'static str) -> &'static str {
    catalog().get(key).map_or(key, String::as_str)
}

/// Returns the text for `key`, with each `{name}` replaced by its value.
///
/// The substitution is a single pass over the template: a value that contains
/// `{other}` stays as it is.
#[must_use]
pub fn tr_args(key: &'static str, args: &[(&str, &str)]) -> String {
    let template = tr(key);
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('}') {
            let name = &after[..close];
            if let Some((_, value)) = args.iter().find(|(key, _)| *key == name) {
                out.push_str(value);
            } else {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
            rest = &after[close + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Every key with its text, in key order.
pub fn entries() -> impl Iterator<Item = (&'static str, &'static str)> {
    catalog().iter().map(|(k, v)| (k.as_str(), v.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_give_dotted_keys() {
        let map = parse_catalog("[view]\nzoom_in = \"Ingrandisci\"\n").unwrap();
        assert_eq!(
            map.get("view.zoom_in").map(String::as_str),
            Some("Ingrandisci")
        );
    }

    #[test]
    fn non_text_values_are_rejected() {
        let err = parse_catalog("[view]\nzoom = 3\n").unwrap_err();
        assert_eq!(
            err,
            CatalogError::NotText {
                key: "view.zoom".into()
            }
        );
    }

    #[test]
    fn missing_key_returns_the_key() {
        assert_eq!(tr("missing.key_for_test"), "missing.key_for_test");
    }

    #[test]
    fn shipped_catalogue_parses() {
        assert!(parse_catalog(IT_TOML).is_ok());
    }

    #[test]
    fn a_value_with_placeholders_is_not_expanded_again() {
        let text = tr_args(
            "message.opened",
            &[
                ("file", "{stitches}.pes"),
                ("stitches", "12 punti"),
                ("colors", "1 colore"),
            ],
        );
        assert!(text.contains("{stitches}.pes"), "{text}");
        assert!(text.ends_with("12 punti, 1 colore."), "{text}");
    }

    #[test]
    fn unknown_placeholders_stay_as_they_are() {
        assert_eq!(
            tr_args("status.zoom", &[]),
            "{value} %",
            "an argument list without the value keeps the placeholder"
        );
    }
}
