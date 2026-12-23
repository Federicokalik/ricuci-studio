// SPDX-License-Identifier: AGPL-3.0-or-later

//! The queue in the browser: IndexedDB `ricuci-queue` (ADR 0023, point 8).
//!
//! Two object stores: `queue`, holding the text of `queue.json` under the key
//! `queue.json`, and `copies`, holding one `{ bytes }` object per job under
//! the decimal id of the job. Every operation runs on its own and answers
//! with a [`BrowserEvent`]; an error of the database is an answer too.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

use js_sys::{JsString, Promise, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{IdbDatabase, IdbObjectStore, IdbRequest, IdbTransaction, IdbTransactionMode};

use super::MAX_QUEUE_BYTES;
use super::place::MAX_FILE_BYTES;

const DATABASE: &str = "ricuci-queue";
const QUEUE_STORE: &str = "queue";
const COPIES_STORE: &str = "copies";
const VERSION: u32 = 1;
const QUEUE_KEY: &str = "queue.json";
const BAD_KEY: &str = "queue.json.bad";
const BYTES: &str = "bytes";

/// What reads from the IndexedDB archive.
pub(super) enum LoadResult {
    /// No archive yet.
    Nothing,
    /// Its text, within the limits.
    Text(String),
    /// Something that is not an archive text.
    Unreadable,
}

/// An answer of the database.
pub(super) enum BrowserEvent {
    /// The archive was read.
    Loaded(LoadResult),
    /// A save ended; `ok` is false when the database refused it.
    Saved {
        /// Revision of the save.
        revision: u64,
        /// Saved and committed.
        ok: bool,
    },
    /// A copy was read; `bytes` is `None` when it is not there or unreadable.
    Copy {
        /// Job whose copy was asked for.
        job: u64,
        /// The bytes of the `.ric` file.
        bytes: Option<Vec<u8>>,
    },
}

/// Asks the browser for a frame when an answer arrives.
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

/// Reads the archive text.
pub(super) fn load(tx: Sender<BrowserEvent>, waker: Waker) {
    spawn_local(async move {
        let result = match read_archive().await {
            Ok(None) => LoadResult::Nothing,
            Ok(Some(text)) if text.len() <= MAX_QUEUE_BYTES => LoadResult::Text(text),
            _ => LoadResult::Unreadable,
        };
        let _ = tx.send(BrowserEvent::Loaded(result));
        waker.wake();
    });
}

/// Moves an archive text that does not read under `queue.json.bad`.
pub(super) fn set_aside(text: String, waker: Waker) {
    spawn_local(async move {
        let _ = move_aside(&text).await;
        waker.wake();
    });
}

/// Saves the archive text and the copy operations of one change.
pub(super) fn save(
    revision: u64,
    text: String,
    copies: Vec<(u64, Option<Vec<u8>>)>,
    tx: Sender<BrowserEvent>,
    waker: Waker,
) {
    spawn_local(async move {
        let ok = write_archive(&text, &copies).await.is_ok();
        let _ = tx.send(BrowserEvent::Saved { revision, ok });
        waker.wake();
    });
}

/// Reads the copy of `job`.
pub(super) fn read_copy(job: u64, tx: Sender<BrowserEvent>, waker: Waker) {
    spawn_local(async move {
        let bytes = read_copy_bytes(job).await.ok().flatten();
        let _ = tx.send(BrowserEvent::Copy { job, bytes });
        waker.wake();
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
            let _ = database.create_object_store(QUEUE_STORE);
            let _ = database.create_object_store(COPIES_STORE);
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

async fn read_archive() -> Result<Option<String>, JsValue> {
    let database = open().await?;
    let result = async {
        let store = reading(&database, QUEUE_STORE)?;
        let value = finished(&store.get(&QUEUE_KEY.into())?).await?;
        if value.is_undefined() || value.is_null() {
            return Ok(None);
        }
        let text: JsString = value.dyn_into()?;
        Ok(Some(String::from(text)))
    }
    .await;
    database.close();
    result
}

async fn move_aside(text: &str) -> Result<(), JsValue> {
    let database = open().await?;
    let result = async {
        let transaction =
            database.transaction_with_str_and_mode(QUEUE_STORE, IdbTransactionMode::Readwrite)?;
        let store = transaction.object_store(QUEUE_STORE)?;
        store.put_with_key(&JsValue::from_str(text), &BAD_KEY.into())?;
        store.delete(&QUEUE_KEY.into())?;
        committed(&transaction).await
    }
    .await;
    database.close();
    result
}

async fn write_archive(text: &str, copies: &[(u64, Option<Vec<u8>>)]) -> Result<(), JsValue> {
    let database = open().await?;
    let result = async {
        let names = if copies.is_empty() {
            js_sys::Array::of1(&QUEUE_STORE.into())
        } else {
            js_sys::Array::of2(&QUEUE_STORE.into(), &COPIES_STORE.into())
        };
        let transaction = database
            .transaction_with_str_sequence_and_mode(&names, IdbTransactionMode::Readwrite)?;
        let queue = transaction.object_store(QUEUE_STORE)?;
        queue.put_with_key(&JsValue::from_str(text), &QUEUE_KEY.into())?;
        if !copies.is_empty() {
            let store = transaction.object_store(COPIES_STORE)?;
            for (job, bytes) in copies {
                let key = JsValue::from_str(&job.to_string());
                match bytes {
                    Some(bytes) => {
                        let value = js_sys::Object::new();
                        Reflect::set(&value, &BYTES.into(), &Uint8Array::from(bytes.as_slice()))?;
                        store.put_with_key(&value, &key)?;
                    }
                    None => {
                        store.delete(&key)?;
                    }
                }
            }
        }
        committed(&transaction).await
    }
    .await;
    database.close();
    result
}

async fn read_copy_bytes(job: u64) -> Result<Option<Vec<u8>>, JsValue> {
    let database = open().await?;
    let result = async {
        let store = reading(&database, COPIES_STORE)?;
        let key = JsValue::from_str(&job.to_string());
        let value = finished(&store.get(&key)?).await?;
        if value.is_undefined() || value.is_null() {
            return Ok(None);
        }
        let bytes: Uint8Array = Reflect::get(&value, &BYTES.into())?.dyn_into()?;
        if bytes.length() as usize > MAX_FILE_BYTES {
            return Ok(None);
        }
        Ok(Some(bytes.to_vec()))
    }
    .await;
    database.close();
    result
}
