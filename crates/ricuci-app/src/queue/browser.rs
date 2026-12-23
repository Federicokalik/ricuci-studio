// SPDX-License-Identifier: AGPL-3.0-or-later

//! The queue in the browser: IndexedDB `ricuci-queue` (ADR 0023, point 8).
//!
//! Two object stores: `queue`, holding the text of `queue.json` under the key
//! `queue.json`, and `copies`, holding one `{ bytes }` object per job under
//! the decimal id of the job. Every operation runs on its own and answers
//! with a [`BrowserEvent`]; an error of the database is an answer too.
//!
//! What must hold between two windows happens inside one `readwrite`
//! transaction: the archive is compared with the expected one, and the id of a
//! new copy is looked up, before anything is written. A transaction that stops
//! half way is aborted: it never commits what it did until then.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

use js_sys::{JsString, Promise, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{IdbDatabase, IdbObjectStore, IdbRequest, IdbTransaction, IdbTransactionMode};

use super::MAX_QUEUE_BYTES;
use super::archive::{self, MAX_ID, Seen, StoreData};
use super::outbox::{CopyOp, Request, SaveResult};
use super::place::{MAX_FILE_BYTES, bad_names};

const DATABASE: &str = "ricuci-queue";
const QUEUE_STORE: &str = "queue";
const COPIES_STORE: &str = "copies";
const VERSION: u32 = 1;
const QUEUE_KEY: &str = "queue.json";
const BAD_KEY: &str = "queue.json.bad";
const BYTES: &str = "bytes";

/// What reads from the IndexedDB archive.
pub(super) enum LoadResult {
    /// No archive, or one that was not valid and is now put aside; `used` are
    /// the ids that have a copy.
    Empty {
        /// Every id with a copy.
        used: Vec<u64>,
    },
    /// A valid archive and the SHA-256 of its text.
    Data(StoreData, [u8; 32]),
    /// The database did not answer: the archive may be good.
    Failed,
}

/// An answer of the database.
pub(super) enum BrowserEvent {
    /// The archive was read.
    Loaded(LoadResult),
    /// A save ended.
    Saved(SaveResult),
    /// A copy was read; `bytes` is `None` when it is not there or unreadable.
    Copy {
        /// Job whose copy was asked for.
        job: u64,
        /// The bytes of the `.ric` file.
        bytes: Option<Arc<[u8]>>,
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

/// Reads the archive; one that is not valid is put aside.
pub(super) fn load(tx: Sender<BrowserEvent>, waker: Waker) {
    spawn_local(async move {
        let result = read_archive().await.unwrap_or(LoadResult::Failed);
        let _ = tx.send(BrowserEvent::Loaded(result));
        waker.wake();
    });
}

/// Saves the archive text and the operations on the copies, all or nothing.
pub(super) fn save(request: Request, tx: Sender<BrowserEvent>, waker: Waker) {
    spawn_local(async move {
        let result = write_archive(&request).await.unwrap_or(SaveResult::Failed);
        let _ = tx.send(BrowserEvent::Saved(result));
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

/// The text of an archive value; `None` when it is not a text or is too
/// long. The length is checked before the text is copied out of JavaScript.
fn archive_text(value: &JsValue) -> Option<String> {
    let text = value.dyn_ref::<JsString>()?;
    if text.length() as usize > MAX_QUEUE_BYTES {
        return None;
    }
    Some(String::from(text)).filter(|text| text.len() <= MAX_QUEUE_BYTES)
}

fn is_nothing(value: &JsValue) -> bool {
    value.is_undefined() || value.is_null()
}

/// Every id that has a copy.
async fn copy_ids(copies: &IdbObjectStore) -> Result<Vec<u64>, JsValue> {
    let keys: js_sys::Array = finished(&copies.get_all_keys()?).await?.dyn_into()?;
    Ok(keys
        .iter()
        .filter_map(|key| key.as_string()?.parse().ok())
        .filter(|id| (1..=MAX_ID).contains(id))
        .collect())
}

/// A `readwrite` transaction on both stores.
fn writing(database: &IdbDatabase) -> Result<IdbTransaction, JsValue> {
    let names = js_sys::Array::of2(&QUEUE_STORE.into(), &COPIES_STORE.into());
    database.transaction_with_str_sequence_and_mode(&names, IdbTransactionMode::Readwrite)
}

async fn read_archive() -> Result<LoadResult, JsValue> {
    let database = open().await?;
    let result = match writing(&database) {
        Ok(transaction) => {
            let result = load_in(&transaction).await;
            if result.is_err() {
                // Refused when it has ended already: nothing to stop.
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
    let queue = transaction.object_store(QUEUE_STORE)?;
    let value = finished(&queue.get(&QUEUE_KEY.into())?).await?;
    if let Some(text) = archive_text(&value)
        && let Some(data) = archive::decode(&text)
    {
        return Ok(LoadResult::Data(
            data,
            archive::fingerprint(text.as_bytes()),
        ));
    }
    let used = copy_ids(&transaction.object_store(COPIES_STORE)?).await?;
    if !is_nothing(&value) {
        put_aside(&queue, &value).await?;
        committed(transaction).await?;
    }
    Ok(LoadResult::Empty { used })
}

/// Moves `value` under the first free `.bad` key. When all are taken every
/// value moves one key down over the oldest, the one of the first key: the
/// database has no dates.
async fn put_aside(queue: &IdbObjectStore, value: &JsValue) -> Result<(), JsValue> {
    let names: Vec<String> = bad_names(BAD_KEY).collect();
    let mut kept = Vec::with_capacity(names.len());
    let mut free = None;
    for name in &names {
        let old = finished(&queue.get(&name.into())?).await?;
        if is_nothing(&old) {
            free = Some(name);
            break;
        }
        kept.push(old);
    }
    let key = match (free, names.last()) {
        (Some(name), _) => name,
        (None, Some(last)) => {
            for (name, old) in names.iter().zip(kept.iter().skip(1)) {
                queue.put_with_key(old, &name.into())?;
            }
            last
        }
        (None, None) => return Err(JsValue::NULL),
    };
    queue.put_with_key(value, &key.into())?;
    queue.delete(&QUEUE_KEY.into())?;
    Ok(())
}

async fn write_archive(request: &Request) -> Result<SaveResult, JsValue> {
    let database = open().await?;
    let result = match writing(&database) {
        Ok(transaction) => {
            let result = save_in(&transaction, request).await;
            if !matches!(result, Ok(SaveResult::Saved)) {
                // Refused when it has ended already: nothing to stop.
                let _ = transaction.abort();
            }
            result
        }
        Err(error) => Err(error),
    };
    database.close();
    result
}

async fn save_in(transaction: &IdbTransaction, request: &Request) -> Result<SaveResult, JsValue> {
    let queue = transaction.object_store(QUEUE_STORE)?;
    let copies = transaction.object_store(COPIES_STORE)?;
    let value = finished(&queue.get(&QUEUE_KEY.into())?).await?;
    let same = if is_nothing(&value) {
        request.expected.is_none()
    } else {
        let found: Seen = archive_text(&value).map(|text| archive::fingerprint(text.as_bytes()));
        found.is_some() && found == request.expected
    };
    if !same {
        return Ok(SaveResult::Changed);
    }
    for (job, op) in &request.ops {
        let key = JsValue::from_str(&job.to_string());
        match op {
            CopyOp::Put(bytes) => {
                if !is_nothing(&finished(&copies.get_key(&key)?).await?) {
                    let used = copy_ids(&copies).await?;
                    return Ok(SaveResult::Taken { job: *job, used });
                }
                let value = js_sys::Object::new();
                Reflect::set(&value, &BYTES.into(), &Uint8Array::from(&bytes[..]))?;
                copies.put_with_key(&value, &key)?;
            }
            CopyOp::Delete => {
                copies.delete(&key)?;
            }
        }
    }
    queue.put_with_key(&JsValue::from_str(&request.text), &QUEUE_KEY.into())?;
    committed(transaction).await?;
    Ok(SaveResult::Saved)
}

async fn read_copy_bytes(job: u64) -> Result<Option<Arc<[u8]>>, JsValue> {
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
        Ok(Some(Arc::from(bytes.to_vec())))
    }
    .await;
    database.close();
    result
}
