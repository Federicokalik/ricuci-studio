// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Library in the browser: IndexedDB `ricuci-library` (ADR 0026).
//!
//! Three object stores: `meta` holds the index text under `index.json`,
//! `files` holds the bytes of each design copy, `thumbs` holds the RGBA of its
//! preview. A text that does not read is set aside under the first free
//! `index.json.bad*` key and never overwritten. Every operation answers with a
//! [`BrowserEvent`]; an error of the database is an answer too.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

use js_sys::{JsString, Promise, Reflect, Uint8Array};
use ricuci_formats::READABLE;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{IdbDatabase, IdbObjectStore, IdbRequest, IdbTransaction, IdbTransactionMode};

use super::design::{self, IndexData, MAX_DESIGN_BYTES, MAX_INDEX_BYTES, Thumbnail};

const DATABASE: &str = "ricuci-library";
const META: &str = "meta";
const FILES: &str = "files";
const THUMBS: &str = "thumbs";
const VERSION: u32 = 1;
const INDEX_KEY: &str = "index.json";
const BAD_KEY: &str = "index.json.bad";
const BYTES: &str = "bytes";
const MAX_BAD: u32 = 9;

/// What reads from the saved index.
pub(super) enum LoadResult {
    /// A valid index with its thumbnails.
    Data(IndexData),
    /// No index, or one set aside.
    Empty,
    /// The database did not answer, or an unreadable index could not be set
    /// aside: saving would lose it.
    Failed,
}

/// An answer of the database.
pub(super) enum BrowserEvent {
    /// The index was read.
    Loaded(LoadResult),
    /// The index was saved (`true`) or not.
    Saved(bool),
    /// The bytes of a design copy.
    Bytes {
        /// The design asked for.
        id: String,
        /// Its bytes, or `None` when missing or not readable.
        bytes: Option<Vec<u8>>,
    },
    /// The preview of a design, read on first view.
    Thumb {
        /// The design asked for.
        id: String,
        /// Its preview, or `None` when missing or unreadable.
        thumb: Option<Thumbnail>,
    },
}

/// Asks for a frame when an answer arrives.
#[derive(Debug, Clone, Default)]
pub(super) struct Waker(Arc<Mutex<Option<eframe::egui::Context>>>);

impl Waker {
    pub(super) fn set(&self, ctx: &eframe::egui::Context) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(ctx.clone());
    }

    fn wake(&self) {
        let ctx = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
}

/// A file read from the browser's picker.
pub(super) struct PickedDesign {
    pub(super) name: String,
    pub(super) bytes: Option<Vec<u8>>,
}

/// Reads the index.
pub(super) fn load(tx: Sender<BrowserEvent>, waker: Waker) {
    spawn_local(async move {
        let result = read_index().await.unwrap_or(LoadResult::Failed);
        let _ = tx.send(BrowserEvent::Loaded(result));
        waker.wake();
    });
}

/// Saves the index text and the operations on the copies, all or nothing.
pub(super) fn save(
    text: String,
    added: Vec<(String, Arc<[u8]>, Option<Thumbnail>)>,
    removed: Vec<String>,
    tx: Sender<BrowserEvent>,
    waker: Waker,
) {
    spawn_local(async move {
        let ok = write_all(&text, added, &removed).await.is_ok();
        let _ = tx.send(BrowserEvent::Saved(ok));
        waker.wake();
    });
}

/// Reads the bytes of the design `id`.
pub(super) fn read_bytes(id: String, tx: Sender<BrowserEvent>, waker: Waker) {
    spawn_local(async move {
        let bytes = read_design_bytes(&id).await.ok().flatten();
        let _ = tx.send(BrowserEvent::Bytes { id, bytes });
        waker.wake();
    });
}

/// Reads the preview of the design `id` on first view.
pub(super) fn read_thumb(id: String, tx: Sender<BrowserEvent>, waker: Waker) {
    spawn_local(async move {
        let thumb = read_design_thumb(&id).await.ok().flatten();
        let _ = tx.send(BrowserEvent::Thumb { id, thumb });
        waker.wake();
    });
}

/// Opens the file picker for designs and sends each readable file, within
/// [`super::MAX_BROWSER_PICK_FILES`] files and
/// [`super::MAX_BROWSER_PICK_BYTES`] bytes.
pub(super) fn pick_designs(tx: Sender<PickedDesign>, waker: Waker) {
    spawn_local(async move {
        let mut extensions: Vec<&'static str> = std::iter::once("ric")
            .chain(READABLE.iter().map(|f| f.extension()))
            .collect();
        extensions.sort_unstable();
        let picked = rfd::AsyncFileDialog::new()
            .add_filter("Ricami", &extensions)
            .pick_files()
            .await;
        let Some(handles) = picked else {
            return;
        };
        let mut count = 0usize;
        let mut total = 0u64;
        for handle in handles {
            if count >= super::MAX_BROWSER_PICK_FILES || total >= super::MAX_BROWSER_PICK_BYTES {
                break;
            }
            let name = handle.file_name();
            let declared = handle.inner().size();
            if !declared.is_finite() || declared < 0.0 {
                continue;
            }
            if declared > MAX_DESIGN_BYTES as f64 {
                continue;
            }
            let declared = declared as u64;
            if !super::pick_budget_allows(count, total, declared) {
                break;
            }
            let bytes = handle.read().await;
            let len = bytes.len() as u64;
            if !super::pick_budget_allows(count, total, len) {
                continue;
            }
            count += 1;
            total = total.saturating_add(len);
            let _ = tx.send(PickedDesign {
                name,
                bytes: Some(bytes),
            });
            waker.wake();
        }
    });
}

async fn open() -> Result<IdbDatabase, JsValue> {
    let factory = web_sys::window()
        .ok_or(JsValue::NULL)?
        .indexed_db()?
        .ok_or(JsValue::NULL)?;
    let request = factory.open_with_u32(DATABASE, VERSION)?;
    let upgraded = request.clone();
    let upgrade = Closure::once(move |_: JsValue| {
        if let Ok(database) = upgraded.result().and_then(|r| r.dyn_into::<IdbDatabase>()) {
            let _ = database.create_object_store(META);
            let _ = database.create_object_store(FILES);
            let _ = database.create_object_store(THUMBS);
        }
    });
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let result = finished(&request).await;
    request.set_onupgradeneeded(None);
    result?.dyn_into()
}

fn reading(database: &IdbDatabase, name: &str) -> Result<IdbObjectStore, JsValue> {
    database
        .transaction_with_str_and_mode(name, IdbTransactionMode::Readonly)?
        .object_store(name)
}

fn writing(database: &IdbDatabase) -> Result<IdbTransaction, JsValue> {
    let names = js_sys::Array::of3(&META.into(), &FILES.into(), &THUMBS.into());
    database.transaction_with_str_sequence_and_mode(&names, IdbTransactionMode::Readwrite)
}

async fn finished(request: &IdbRequest) -> Result<JsValue, JsValue> {
    let promise = Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    });
    JsFuture::from(promise).await?;
    request.result()
}

async fn committed(transaction: &IdbTransaction) -> Result<(), JsValue> {
    let promise = Promise::new(&mut |resolve, reject| {
        transaction.set_oncomplete(Some(&resolve));
        transaction.set_onabort(Some(&reject));
        transaction.set_onerror(Some(&reject));
    });
    JsFuture::from(promise).await.map(|_| ())
}

fn is_nothing(value: &JsValue) -> bool {
    value.is_undefined() || value.is_null()
}

/// The text of an index value, with its length checked before copying.
fn index_text(value: &JsValue) -> Option<String> {
    let text = value.dyn_ref::<JsString>()?;
    if text.length() as usize > MAX_INDEX_BYTES {
        return None;
    }
    Some(String::from(text)).filter(|s| s.len() <= MAX_INDEX_BYTES)
}

fn numbered(base: &str, n: u32) -> String {
    if n == 0 {
        base.to_owned()
    } else {
        format!("{base}.{n}")
    }
}

/// Moves the invalid value under the first free `.bad` key, or over the
/// oldest when all are taken.
async fn put_aside(meta: &IdbObjectStore, value: &JsValue) -> Result<(), JsValue> {
    let mut free = None;
    let mut kept = Vec::new();
    for n in 0..=MAX_BAD {
        let name = numbered(BAD_KEY, n);
        let old = finished(&meta.get(&name.as_str().into())?).await?;
        if is_nothing(&old) {
            free = Some(name);
            break;
        }
        kept.push((name, old));
    }
    let key = match free {
        Some(name) => name,
        None => {
            for (offset, (_, old)) in kept.iter().enumerate().skip(1) {
                let name = numbered(BAD_KEY, offset as u32 - 1);
                meta.put_with_key(old, &name.as_str().into())?;
            }
            numbered(BAD_KEY, MAX_BAD)
        }
    };
    meta.put_with_key(value, &key.as_str().into())?;
    meta.delete(&INDEX_KEY.into())?;
    Ok(())
}

async fn read_index() -> Result<LoadResult, JsValue> {
    let database = open().await?;
    let result = match writing(&database) {
        Ok(transaction) => {
            let result = load_in(&transaction).await;
            if result.is_err() {
                let _ = transaction.abort();
            }
            result
        }
        Err(error) => Err(error),
    };
    database.close();
    result
}

async fn load_in(transaction: &IdbTransaction) -> Result<LoadResult, JsValue> {
    let meta = transaction.object_store(META)?;
    let value = finished(&meta.get(&INDEX_KEY.into())?).await?;
    if is_nothing(&value) {
        return Ok(LoadResult::Empty);
    }
    let Some(text) = index_text(&value) else {
        put_aside(&meta, &value).await?;
        committed(transaction).await?;
        return Ok(LoadResult::Empty);
    };
    let Some(data) = design::decode_index(&text, None) else {
        put_aside(&meta, &value).await?;
        committed(transaction).await?;
        return Ok(LoadResult::Empty);
    };
    Ok(LoadResult::Data(data))
}

fn value_bytes(value: &JsValue, cap: usize) -> Option<Vec<u8>> {
    if is_nothing(value) {
        return None;
    }
    let bytes: Uint8Array = Reflect::get(value, &BYTES.into()).ok()?.dyn_into().ok()?;
    if bytes.length() as usize > cap {
        return None;
    }
    Some(bytes.to_vec())
}

async fn read_thumb_value(value: &JsValue) -> Result<Option<Thumbnail>, JsValue> {
    let Some(bytes) = value_bytes(value, 128 * 128 * 4) else {
        return Ok(None);
    };
    if bytes.len() % 4 != 0 {
        return Ok(None);
    }
    let pixels = bytes.len() / 4;
    let width = pixels.isqrt();
    if width == 0 || width * width != pixels || width > 128 {
        return Ok(None);
    }
    Ok(Some(Thumbnail {
        width: width as u16,
        height: width as u16,
        rgba: bytes,
    }))
}

async fn write_all(
    text: &str,
    added: Vec<(String, Arc<[u8]>, Option<Thumbnail>)>,
    removed: &[String],
) -> Result<(), JsValue> {
    let database = open().await?;
    let result = match writing(&database) {
        Ok(transaction) => {
            let result = write_in(&transaction, text, added, removed).await;
            if result.is_err() {
                let _ = transaction.abort();
            }
            result
        }
        Err(error) => Err(error),
    };
    database.close();
    result
}

async fn write_in(
    transaction: &IdbTransaction,
    text: &str,
    added: Vec<(String, Arc<[u8]>, Option<Thumbnail>)>,
    removed: &[String],
) -> Result<(), JsValue> {
    let meta = transaction.object_store(META)?;
    let files = transaction.object_store(FILES)?;
    let thumbs = transaction.object_store(THUMBS)?;
    for id in removed {
        files.delete(&id.as_str().into())?;
        thumbs.delete(&id.as_str().into())?;
    }
    for (id, bytes, thumb) in added {
        let key = JsValue::from_str(&id);
        let value = js_sys::Object::new();
        Reflect::set(&value, &BYTES.into(), &Uint8Array::from(&bytes[..]))?;
        files.add_with_key(&value, &key)?;
        if let Some(thumb) = thumb {
            let value = js_sys::Object::new();
            Reflect::set(&value, &BYTES.into(), &Uint8Array::from(&thumb.rgba[..]))?;
            thumbs.add_with_key(&value, &key)?;
        }
    }
    meta.put_with_key(&JsValue::from_str(text), &INDEX_KEY.into())?;
    committed(transaction).await
}

async fn read_design_bytes(id: &str) -> Result<Option<Vec<u8>>, JsValue> {
    let database = open().await?;
    let result = async {
        let store = reading(&database, FILES)?;
        let value = finished(&store.get(&id.into())?).await?;
        Ok(value_bytes(&value, MAX_DESIGN_BYTES as usize))
    }
    .await;
    database.close();
    result
}

async fn read_design_thumb(id: &str) -> Result<Option<Thumbnail>, JsValue> {
    let database = open().await?;
    let result = async {
        let store = reading(&database, THUMBS)?;
        let value = finished(&store.get(&id.into())?).await?;
        read_thumb_value(&value).await
    }
    .await;
    database.close();
    result
}
