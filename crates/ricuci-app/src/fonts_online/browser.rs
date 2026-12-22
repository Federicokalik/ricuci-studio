// SPDX-License-Identifier: AGPL-3.0-or-later

//! The font cache of the browser: IndexedDB, database `ricuci-fonts` (ADR
//! 0021, point 6).
//!
//! Two stores, both with the hexadecimal digest as the key: `fonts`, an object
//! with `bytes` (the file), and `index`, the description of the font as a JSON
//! text. The list reads `index` only; a file is read when a text needs it. A
//! font without its description, as version 1 of the database left it, is
//! still found by its digest. Every operation runs on its
//! own and answers with a [`BrowserEvent`]; an error of the database is an
//! answer too, never a failure of the app.

use std::sync::mpsc::{self, Receiver, Sender};

use js_sys::{JsString, Promise, Reflect, Uint8Array};
use ricuci_text::{Font, FontDigest, MAX_FONT_BYTES};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{IdbDatabase, IdbObjectStore, IdbRequest, IdbTransaction, IdbTransactionMode};

use super::Waker;
use super::cache::CachedFont;

const DATABASE: &str = "ricuci-fonts";
const FONTS: &str = "fonts";
const INDEX: &str = "index";
const VERSION: u32 = 2;
const BYTES: &str = "bytes";

/// Most descriptions read.
const MAX_ENTRIES: u32 = 10_000;

/// Longest description read, UTF-16 units: well over what the app writes.
const MAX_ENTRY_LEN: u32 = 8 * 1024;

/// An answer of the database.
#[derive(Debug)]
pub enum BrowserEvent {
    /// The descriptions of the saved fonts.
    Index(Vec<CachedFont>),
    /// The file of a font, or `None` when it is not there.
    Font {
        /// The digest that was asked for.
        digest: FontDigest,
        /// Its bytes, not checked yet.
        bytes: Option<Vec<u8>>,
    },
    /// A font could not be saved.
    NotSaved,
}

/// The database and the answers on their way.
#[derive(Debug)]
pub struct Database {
    tx: Sender<BrowserEvent>,
    rx: Receiver<BrowserEvent>,
    waker: Waker,
}

impl Database {
    /// Nothing is opened before the first operation.
    #[must_use]
    pub fn new(waker: Waker) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, waker }
    }

    /// The answers that arrived since the last call.
    #[must_use]
    pub fn poll(&self) -> Vec<BrowserEvent> {
        self.rx.try_iter().collect()
    }

    fn run<F>(&self, operation: F)
    where
        F: Future<Output = Option<BrowserEvent>> + 'static,
    {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        spawn_local(async move {
            if let Some(event) = operation.await {
                let _ = tx.send(event);
                waker.wake();
            }
        });
    }

    /// Asks for the descriptions of the saved fonts.
    pub fn read_index(&self) {
        self.run(async { Some(BrowserEvent::Index(index().await.unwrap_or_default())) });
    }

    /// Asks for the file of a font.
    pub fn get(&self, digest: FontDigest) {
        self.run(async move {
            let bytes = font(digest).await.ok().flatten();
            Some(BrowserEvent::Font { digest, bytes })
        });
    }

    /// Saves a font.
    pub fn put(&self, entry: &CachedFont, font: &Font) {
        let key = font.digest().to_hex();
        let entry = entry
            .to_saved()
            .and_then(|saved| serde_json::to_string(&saved).ok())
            .unwrap_or_default();
        let bytes = font.bytes().clone();
        self.run(async move {
            save(&key, &entry, &bytes)
                .await
                .is_err()
                .then_some(BrowserEvent::NotSaved)
        });
    }

    /// Deletes a font whose content is not the one of its key.
    pub fn delete(&self, digest: FontDigest) {
        self.run(async move {
            let _ = remove(digest).await;
            None
        });
    }
}

/// The database, created at the first use.
async fn open() -> Result<IdbDatabase, JsValue> {
    let factory = web_sys::window()
        .ok_or(JsValue::NULL)?
        .indexed_db()?
        .ok_or(JsValue::NULL)?;
    let request = factory.open_with_u32(DATABASE, VERSION)?;
    let upgraded = request.clone();
    // Kept alive until the request ends.
    let upgrade = Closure::once(move |_: JsValue| {
        // On an error the store is missing and every operation fails.
        if let Ok(database) = upgraded.result().and_then(|r| r.dyn_into::<IdbDatabase>()) {
            // A store of an earlier version stays as it is: creating it again
            // is refused, and that is fine.
            let _ = database.create_object_store(FONTS);
            let _ = database.create_object_store(INDEX);
        }
    });
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let result = finished(&request).await;
    request.set_onupgradeneeded(None);
    result?.dyn_into()
}

/// Reads `name` alone.
fn reading(database: &IdbDatabase, name: &str) -> Result<IdbObjectStore, JsValue> {
    database
        .transaction_with_str_and_mode(name, IdbTransactionMode::Readonly)?
        .object_store(name)
}

/// Changes both stores together: `fonts`, then `index`.
fn writing(
    database: &IdbDatabase,
) -> Result<(IdbTransaction, IdbObjectStore, IdbObjectStore), JsValue> {
    let names = js_sys::Array::of2(&FONTS.into(), &INDEX.into());
    let transaction =
        database.transaction_with_str_sequence_and_mode(&names, IdbTransactionMode::Readwrite)?;
    let fonts = transaction.object_store(FONTS)?;
    let index = transaction.object_store(INDEX)?;
    Ok((transaction, fonts, index))
}

/// The result of `request`, once it succeeds.
async fn finished(request: &IdbRequest) -> Result<JsValue, JsValue> {
    let promise = Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    });
    JsFuture::from(promise).await?;
    request.result()
}

/// Waits until the changes of `transaction` are saved.
async fn committed(transaction: &IdbTransaction) -> Result<(), JsValue> {
    let promise = Promise::new(&mut |resolve, reject| {
        transaction.set_oncomplete(Some(&resolve));
        transaction.set_onabort(Some(&reject));
        transaction.set_onerror(Some(&reject));
    });
    JsFuture::from(promise).await.map(|_| ())
}

async fn index() -> Result<Vec<CachedFont>, JsValue> {
    let database = open().await?;
    let result = async {
        let store = reading(&database, INDEX)?;
        let all = store.get_all_with_key_and_limit(&JsValue::UNDEFINED, MAX_ENTRIES)?;
        let values = finished(&all).await?;
        Ok(js_sys::Array::from(&values)
            .iter()
            .filter_map(|value| {
                let text: JsString = value.dyn_into().ok()?;
                // Before the text is copied.
                if text.length() > MAX_ENTRY_LEN {
                    return None;
                }
                let text = String::from(text);
                CachedFont::from_saved(serde_json::from_str(&text).ok()?)
            })
            .collect())
    }
    .await;
    database.close();
    result
}

async fn font(digest: FontDigest) -> Result<Option<Vec<u8>>, JsValue> {
    let database = open().await?;
    let result = async {
        let store = reading(&database, FONTS)?;
        let value = finished(&store.get(&digest.to_hex().into())?).await?;
        if value.is_undefined() {
            return Ok(None);
        }
        let bytes: Uint8Array = Reflect::get(&value, &BYTES.into())?.dyn_into()?;
        Ok((bytes.length() as usize <= MAX_FONT_BYTES).then(|| bytes.to_vec()))
    }
    .await;
    database.close();
    result
}

async fn save(key: &str, entry: &str, bytes: &[u8]) -> Result<(), JsValue> {
    let database = open().await?;
    let result = async {
        let value = js_sys::Object::new();
        Reflect::set(&value, &BYTES.into(), &Uint8Array::from(bytes))?;
        let (transaction, fonts, index) = writing(&database)?;
        fonts.put_with_key(&value, &key.into())?;
        index.put_with_key(&entry.into(), &key.into())?;
        committed(&transaction).await
    }
    .await;
    database.close();
    result
}

async fn remove(digest: FontDigest) -> Result<(), JsValue> {
    let database = open().await?;
    let result = async {
        let (transaction, fonts, index) = writing(&database)?;
        let key = digest.to_hex().into();
        fonts.delete(&key)?;
        index.delete(&key)?;
        committed(&transaction).await
    }
    .await;
    database.close();
    result
}
