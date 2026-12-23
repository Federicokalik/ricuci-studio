// SPDX-License-Identifier: AGPL-3.0-or-later

//! The version history in the browser: IndexedDB `ricuci-versions`.
//!
//! Two object stores: `index`, holding the text of `index.json` under the
//! document id, and `snapshots`, holding one `{ bytes }` object per version
//! under `<doc id>/<seq>`. Reading a document happens on first use; writes are
//! one `readwrite` transaction over both stores, so a version file and the
//! index that lists it are committed together. An index that does not parse
//! is put aside under `<doc id>.bad` (`.bad.1`, …) and never overwritten.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use js_sys::{JsString, Promise, Reflect, Uint8Array};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{IdbDatabase, IdbObjectStore, IdbRequest, IdbTransaction, IdbTransactionMode};

use super::index::{self, MAX_INDEX_BYTES, MAX_SNAPSHOT_BYTES};

const DATABASE: &str = "ricuci-versions";
const INDEX_STORE: &str = "index";
const SNAPSHOTS_STORE: &str = "snapshots";
const VERSION: u32 = 1;
const BYTES: &str = "bytes";
/// Largest number of broken indexes put aside: ten in all.
const MAX_BAD: u32 = 9;

/// What reads from the stored index of a document.
pub(super) enum LoadResult {
    /// A valid index text; snapshots are read one at a time when needed.
    Data {
        /// The text of `index.json`.
        text: String,
    },
    /// No index yet, or one that was not valid and is now put aside.
    Empty,
    /// The database did not answer: the index may be good.
    Failed,
}

/// An answer of the database.
pub(super) enum Event {
    /// The index of a document was read.
    Loaded {
        /// Document whose versions were asked for.
        doc_id: String,
        /// What was read.
        result: LoadResult,
    },
    /// The snapshot of one version was read; `bytes` is `None` when it is
    /// not there or unreadable.
    Snapshot {
        /// Document of the version.
        doc_id: String,
        /// Version whose snapshot was asked for.
        seq: u64,
        /// The snapshot bytes.
        bytes: Option<Vec<u8>>,
    },
}

/// Asks the browser for a frame when an answer arrives.
#[derive(Debug, Clone, Default)]
pub(super) struct Waker(Arc<Mutex<Option<eframe::egui::Context>>>);

impl Waker {
    /// The context to repaint when an answer arrives.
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

/// The browser side of the store.
#[derive(Debug)]
pub(super) struct Web {
    tx: Sender<Event>,
    rx: Receiver<Event>,
    waker: Waker,
}

impl Default for Web {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            tx,
            rx,
            waker: Waker::default(),
        }
    }
}

impl Web {
    /// Requests the frame that shows new answers.
    pub(super) fn set_context(&self, ctx: &eframe::egui::Context) {
        self.waker.set(ctx);
    }

    /// Answers that arrived since the last call.
    pub(super) fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    /// Reads the index and the snapshots of `doc_id`.
    pub(super) fn load(&self, doc_id: String) {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        spawn_local(async move {
            let result = read_doc(&doc_id).await.unwrap_or(LoadResult::Failed);
            let _ = tx.send(Event::Loaded { doc_id, result });
            waker.wake();
        });
    }

    /// Reads the snapshot of version `seq` of `doc_id`.
    pub(super) fn request_snapshot(&self, doc_id: String, seq: u64) {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        spawn_local(async move {
            let bytes = read_snapshot(&doc_id, seq).await.ok().flatten();
            let _ = tx.send(Event::Snapshot { doc_id, seq, bytes });
            waker.wake();
        });
    }

    /// Writes the new index, the new snapshot and the removed snapshots of
    /// `doc_id` in one transaction.
    pub(super) fn write(
        &self,
        doc_id: String,
        text: String,
        snapshot: Option<(u64, Arc<[u8]>)>,
        removed: Vec<u64>,
    ) {
        let waker = self.waker.clone();
        spawn_local(async move {
            if write_doc(&doc_id, &text, snapshot, &removed).await.is_err() {
                log::warn!("versions: the browser refused a save of {doc_id}");
            }
            waker.wake();
        });
    }

    /// Writes only the index of `doc_id`.
    pub(super) fn write_index(&self, doc_id: String, text: String) {
        let waker = self.waker.clone();
        spawn_local(async move {
            if write_doc(&doc_id, &text, None, &[]).await.is_err() {
                log::warn!("versions: the browser refused an index of {doc_id}");
            }
            waker.wake();
        });
    }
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
            let _ = database.create_object_store(INDEX_STORE);
            let _ = database.create_object_store(SNAPSHOTS_STORE);
        }
    });
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let result = finished(&request).await;
    request.set_onupgradeneeded(None);
    result?.dyn_into()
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

fn writing(database: &IdbDatabase) -> Result<IdbTransaction, JsValue> {
    let names = js_sys::Array::of2(&INDEX_STORE.into(), &SNAPSHOTS_STORE.into());
    database.transaction_with_str_sequence_and_mode(&names, IdbTransactionMode::Readwrite)
}

fn is_nothing(value: &JsValue) -> bool {
    value.is_undefined() || value.is_null()
}

/// The text of an index value; `None` when it is not a short enough text.
fn index_text(value: &JsValue) -> Option<String> {
    let text = value.dyn_ref::<JsString>()?;
    if text.length() as usize > MAX_INDEX_BYTES {
        return None;
    }
    Some(String::from(text)).filter(|text| text.len() <= MAX_INDEX_BYTES)
}

fn snapshot_key(doc_id: &str, seq: u64) -> String {
    format!("{doc_id}/{seq}")
}

fn bad_key(doc_id: &str, n: u32) -> String {
    if n == 0 {
        format!("{doc_id}.bad")
    } else {
        format!("{doc_id}.bad.{n}")
    }
}

async fn read_doc(doc_id: &str) -> Result<LoadResult, JsValue> {
    let database = open().await?;
    let result = match writing(&database) {
        Ok(transaction) => {
            let result = read_doc_in(&transaction, doc_id).await;
            if result.is_err() {
                let _ = transaction.abort();
            } else {
                let _ = committed(&transaction).await;
            }
            result
        }
        Err(error) => Err(error),
    };
    database.close();
    result
}

async fn read_doc_in(transaction: &IdbTransaction, doc_id: &str) -> Result<LoadResult, JsValue> {
    let index_store = transaction.object_store(INDEX_STORE)?;
    let value = finished(&index_store.get(&JsValue::from_str(doc_id))?).await?;
    let decoded = index_text(&value).and_then(|text| index::decode(&text).map(|_| text));
    let Some(text) = decoded else {
        if !is_nothing(&value) {
            put_aside(&index_store, doc_id, &value).await?;
        }
        return Ok(LoadResult::Empty);
    };
    Ok(LoadResult::Data { text })
}

/// Reads the snapshot of one version.
async fn read_snapshot(doc_id: &str, seq: u64) -> Result<Option<Vec<u8>>, JsValue> {
    let database = open().await?;
    let result = async {
        let store = database
            .transaction_with_str_and_mode(SNAPSHOTS_STORE, IdbTransactionMode::Readonly)?
            .object_store(SNAPSHOTS_STORE)?;
        let key = JsValue::from_str(&snapshot_key(doc_id, seq));
        let value = finished(&store.get(&key)?).await?;
        Ok(snapshot_bytes(&value))
    }
    .await;
    database.close();
    result
}

fn snapshot_bytes(value: &JsValue) -> Option<Vec<u8>> {
    if is_nothing(value) {
        return None;
    }
    let bytes: Uint8Array = Reflect::get(value, &BYTES.into()).ok()?.dyn_into().ok()?;
    if bytes.length() as usize > MAX_SNAPSHOT_BYTES {
        return None;
    }
    Some(bytes.to_vec())
}

/// Moves `value` under the first free `.bad` key, or over the oldest of the
/// ten when all are taken.
async fn put_aside(
    index_store: &IdbObjectStore,
    doc_id: &str,
    value: &JsValue,
) -> Result<(), JsValue> {
    let names: Vec<String> = (0..=MAX_BAD).map(|n| bad_key(doc_id, n)).collect();
    let mut kept = Vec::with_capacity(names.len());
    let mut free = None;
    for name in &names {
        let old = finished(&index_store.get(&JsValue::from_str(name))?).await?;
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
                index_store.put_with_key(old, &JsValue::from_str(name))?;
            }
            last
        }
        (None, None) => return Err(JsValue::NULL),
    };
    index_store.put_with_key(value, &JsValue::from_str(key))?;
    index_store.delete(&JsValue::from_str(doc_id))?;
    Ok(())
}

async fn write_doc(
    doc_id: &str,
    text: &str,
    snapshot: Option<(u64, Arc<[u8]>)>,
    removed: &[u64],
) -> Result<(), JsValue> {
    let database = open().await?;
    let result = async {
        let transaction = writing(&database)?;
        let outcome = async {
            if let Some((seq, bytes)) = snapshot {
                let store = transaction.object_store(SNAPSHOTS_STORE)?;
                let value = js_sys::Object::new();
                Reflect::set(&value, &BYTES.into(), &Uint8Array::from(&bytes[..]))?;
                store.put_with_key(&value, &JsValue::from_str(&snapshot_key(doc_id, seq)))?;
            }
            if !removed.is_empty() {
                let store = transaction.object_store(SNAPSHOTS_STORE)?;
                for seq in removed {
                    store.delete(&JsValue::from_str(&snapshot_key(doc_id, *seq)))?;
                }
            }
            let index_store = transaction.object_store(INDEX_STORE)?;
            index_store.put_with_key(&JsValue::from_str(text), &JsValue::from_str(doc_id))?;
            committed(&transaction).await
        }
        .await;
        if outcome.is_err() {
            let _ = transaction.abort();
        }
        outcome
    }
    .await;
    database.close();
    result
}
