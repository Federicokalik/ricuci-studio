// SPDX-License-Identifier: AGPL-3.0-or-later

//! The consent of the user, library by library (ADR 0021, point 3).
//!
//! Nothing is downloaded from a library before «Accetto». The choice is kept
//! in `<data folder>/fonts-consent.json` on the desktop and in `localStorage`
//! in the browser, as a JSON list of library identifiers. Whatever does not
//! read as such a list counts as no consent.

use std::collections::BTreeSet;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use ricuci_text::catalog::SourceId;

/// Name of the file in the data folder of the app.
#[cfg(not(target_arch = "wasm32"))]
pub const FILE_NAME: &str = "fonts-consent.json";

/// Key in the `localStorage` of the browser.
#[cfg(target_arch = "wasm32")]
pub const STORAGE_KEY: &str = "ricuci.fonts.consent";

/// Largest consent file read, in bytes.
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILE_BYTES: usize = 64 * 1024;

/// Where the choice is kept.
#[derive(Debug, Clone)]
enum Store {
    /// Only until the app closes.
    Session,
    /// A file on the desktop.
    #[cfg(not(target_arch = "wasm32"))]
    File(PathBuf),
    /// The `localStorage` of the browser.
    #[cfg(target_arch = "wasm32")]
    Browser,
}

/// The libraries whose terms and privacy the user accepted.
#[derive(Debug)]
pub struct Consent {
    store: Store,
    /// `None` until the first use: creating the app reads no file.
    accepted: Option<BTreeSet<SourceId>>,
}

impl Consent {
    /// The consent kept by the platform.
    #[must_use]
    pub fn platform() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let store = super::cache::data_dir()
            .map_or(Store::Session, |folder| Store::File(folder.join(FILE_NAME)));
        #[cfg(target_arch = "wasm32")]
        let store = Store::Browser;
        Self {
            store,
            accepted: None,
        }
    }

    /// A consent that lasts until the app closes (tests).
    #[must_use]
    pub const fn session() -> Self {
        Self {
            store: Store::Session,
            accepted: None,
        }
    }

    /// The consent kept in the data folder `folder`.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn in_folder(folder: &std::path::Path) -> Self {
        Self {
            store: Store::File(folder.join(FILE_NAME)),
            accepted: None,
        }
    }

    fn accepted(&mut self) -> &mut BTreeSet<SourceId> {
        let store = &self.store;
        self.accepted
            .get_or_insert_with(|| read(store).map(|text| parse(&text)).unwrap_or_default())
    }

    /// Whether the user accepted `source`.
    pub fn is_given(&mut self, source: SourceId) -> bool {
        self.accepted().contains(&source)
    }

    /// Records «Accetto» for `source`. `false` when the choice could not be
    /// saved: it then holds until the app closes.
    pub fn give(&mut self, source: SourceId) -> bool {
        self.accepted().insert(source);
        self.save()
    }

    /// Takes the consent for `source` back. `false` when the saved choice
    /// could not be changed: the consent may come back at the next start.
    pub fn revoke(&mut self, source: SourceId) -> bool {
        self.accepted().remove(&source);
        self.save()
    }

    fn save(&mut self) -> bool {
        let text = to_json(self.accepted());
        match &self.store {
            Store::Session => true,
            #[cfg(not(target_arch = "wasm32"))]
            Store::File(path) => {
                if let Some(folder) = path.parent()
                    && std::fs::create_dir_all(folder).is_err()
                {
                    return false;
                }
                crate::files::write_atomic(path, text.as_bytes()).is_ok()
            }
            #[cfg(target_arch = "wasm32")]
            Store::Browser => {
                local_storage().is_some_and(|s| s.set_item(STORAGE_KEY, &text).is_ok())
            }
        }
    }
}

fn read(store: &Store) -> Option<String> {
    match store {
        Store::Session => None,
        #[cfg(not(target_arch = "wasm32"))]
        Store::File(path) => super::cache::read_capped(path, MAX_FILE_BYTES)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok()),
        #[cfg(target_arch = "wasm32")]
        Store::Browser => local_storage()?.get_item(STORAGE_KEY).ok()?,
    }
}

#[cfg(target_arch = "wasm32")]
fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn to_json(accepted: &BTreeSet<SourceId>) -> String {
    let ids: Vec<&str> = accepted.iter().map(|s| s.id()).collect();
    // A list of texts always serializes; an empty text would be no consent.
    serde_json::to_string(&ids).unwrap_or_default()
}

/// The libraries of a saved list; unknown identifiers are left out.
fn parse(text: &str) -> BTreeSet<SourceId> {
    serde_json::from_str::<Vec<String>>(text)
        .unwrap_or_default()
        .iter()
        .filter_map(|id| SourceId::from_id(id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anything_that_is_not_a_list_is_no_consent() {
        for text in [
            "",
            "true",
            "{\"google-fonts\":true}",
            "\"google-fonts\"",
            "[1, null]",
        ] {
            assert!(parse(text).is_empty(), "{text}");
        }
        let all = BTreeSet::from([SourceId::GoogleFonts, SourceId::Fontsource]);
        assert_eq!(parse(&to_json(&all)), all);
        assert_eq!(
            parse("[\"fontsource\", \"other\"]"),
            BTreeSet::from([SourceId::Fontsource])
        );
    }
}
