// SPDX-License-Identifier: AGPL-3.0-or-later

//! Saved form of the production queue (ADR 0023, point 8).
//!
//! `queue.json` holds the orders, the jobs with their summaries and the next
//! ids; the copies of the designs live in one `.ric` per job (desktop) or in
//! the copies store of the browser, tied to its job by the SHA-256 of its
//! bytes. Reading is untrusted input, never a panic: entries out of the
//! limits are not read, and are kept as they are (at most [`MAX_KEPT`] of
//! each kind) and written back, so that a newer version or a repair finds
//! them again.

use ricuci_doc::Thread;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{
    Job, JobSummary, MAX_JOBS, MAX_NAME_BYTES, MAX_ORDERS, MAX_TEXT_BYTES, Order, QueueError,
};

/// Largest id: every JSON reader keeps it exact.
pub(super) const MAX_ID: u64 = 1 << 53;
/// Most pieces of one job.
pub(super) const MAX_PIECES: u32 = 1_000_000;
/// Most threads in one summary.
pub(super) const MAX_THREADS: usize = 1024;
/// Largest side of a design summary, mm.
const MAX_SIZE_MM: f64 = 10_000.0;
/// Longest estimated time of one piece, s (one year).
const MAX_PIECE_S: f64 = 366.0 * 24.0 * 3600.0;
/// Most stitches in one summary.
const MAX_STITCHES: usize = 100_000_000;
/// Most orders, and most jobs, kept as they are without being read.
pub(super) const MAX_KEPT: usize = 1000;

/// SHA-256 of an archive text; `None` when there is no archive.
pub(super) type Seen = Option<[u8; 32]>;

/// SHA-256 of an archive text.
pub(super) fn fingerprint(text: &[u8]) -> [u8; 32] {
    Sha256::digest(text).into()
}

/// SHA-256 of a copy, 64 lowercase hexadecimal digits.
pub(super) fn copy_hash(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn is_copy_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// First job id past every copy in `used`: a fresh archive never takes over
/// the copies an earlier one left. Past the largest id it starts again from
/// 1, and saving a copy skips the ids that are taken.
pub(super) fn id_after(used: impl Iterator<Item = u64>) -> u64 {
    match used.max() {
        Some(top) if top < MAX_ID => top + 1,
        _ => 1,
    }
}

/// The store in memory as it is saved.
#[derive(Clone, Debug)]
pub(super) struct StoreData {
    pub(super) orders: Vec<Order>,
    pub(super) jobs: Vec<Job>,
    pub(super) next_order: u64,
    pub(super) next_job: u64,
    /// Saved orders that were not read, as they are; written after the others.
    pub(super) kept_orders: Vec<serde_json::Value>,
    /// Saved jobs that were not read, as they are.
    pub(super) kept_jobs: Vec<serde_json::Value>,
}

impl Default for StoreData {
    fn default() -> Self {
        Self {
            orders: Vec::new(),
            jobs: Vec::new(),
            next_order: 1,
            next_job: 1,
            kept_orders: Vec::new(),
            kept_jobs: Vec::new(),
        }
    }
}

#[derive(Serialize)]
struct SavedStore<'a> {
    next_order: u64,
    next_job: u64,
    orders: Vec<Entry<'a, SavedOrder<'a>>>,
    jobs: Vec<Entry<'a, SavedJob<'a>>>,
}

/// A saved entry: read and written again, or kept as it was.
#[derive(Serialize)]
#[serde(untagged)]
enum Entry<'a, T> {
    Read(T),
    Kept(&'a serde_json::Value),
}

/// The id of a kept entry, if it has a usable one.
fn kept_id(value: &serde_json::Value) -> Option<u64> {
    value
        .get("id")?
        .as_u64()
        .filter(|id| (1..=MAX_ID).contains(id))
}

#[derive(Serialize)]
struct SavedOrder<'a> {
    id: u64,
    client: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    due: Option<&'a str>,
    color: u32,
}

#[derive(Serialize)]
struct SavedJob<'a> {
    id: u64,
    order: u64,
    design: &'a str,
    pieces: u32,
    done: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    machine: Option<u64>,
    notes: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    copy_sha256: Option<&'a str>,
    summary: SavedSummary<'a>,
}

#[derive(Serialize)]
struct SavedSummary<'a> {
    size_mm: [f64; 2],
    stitches: usize,
    threads: Vec<SavedThread<'a>>,
    piece_s: f64,
}

#[derive(Serialize)]
struct SavedThread<'a> {
    rgb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    brand: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chart: Option<&'a str>,
}

/// The archive as it is read: a malformed store returns `None`, a single bad
/// entry drops only itself.
#[derive(Deserialize)]
struct LooseStore {
    #[serde(default)]
    next_order: serde_json::Value,
    #[serde(default)]
    next_job: serde_json::Value,
    orders: Vec<serde_json::Value>,
    jobs: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct SavedOrderIn {
    id: u64,
    client: String,
    #[serde(default)]
    due: Option<String>,
    color: u32,
}

#[derive(Deserialize)]
struct SavedJobIn {
    id: u64,
    order: u64,
    design: String,
    pieces: u32,
    done: u32,
    #[serde(default)]
    machine: Option<u64>,
    #[serde(default)]
    notes: String,
    /// Anything but a hash reads as a missing copy.
    #[serde(default)]
    copy_sha256: serde_json::Value,
    summary: SavedSummaryIn,
}

#[derive(Deserialize)]
struct SavedSummaryIn {
    size_mm: [f64; 2],
    stitches: usize,
    threads: Vec<SavedThreadIn>,
    piece_s: f64,
}

#[derive(Deserialize)]
struct SavedThreadIn {
    rgb: u32,
    #[serde(default)]
    catalog: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    brand: Option<String>,
    #[serde(default)]
    chart: Option<String>,
}

/// The JSON text of the store; `None` only if serialisation fails.
pub(super) fn encode(data: &StoreData) -> Option<String> {
    let orders = data
        .orders
        .iter()
        .map(|o| {
            Entry::Read(SavedOrder {
                id: o.id,
                client: &o.client,
                due: o.due.as_deref(),
                color: o.color,
            })
        })
        .chain(data.kept_orders.iter().map(Entry::Kept))
        .collect();
    let jobs = data
        .jobs
        .iter()
        .map(|j| {
            Entry::Read(SavedJob {
                id: j.id,
                order: j.order,
                design: &j.design,
                pieces: j.pieces,
                done: j.done,
                machine: j.machine,
                notes: &j.notes,
                copy_sha256: j.copy_sha256.as_deref(),
                summary: SavedSummary {
                    size_mm: j.summary.size_mm,
                    stitches: j.summary.stitches,
                    threads: j
                        .summary
                        .threads
                        .iter()
                        .map(|t| SavedThread {
                            rgb: t.rgb,
                            catalog: t.catalog.as_deref(),
                            description: t.description.as_deref(),
                            brand: t.brand.as_deref(),
                            chart: t.chart.as_deref(),
                        })
                        .collect(),
                    piece_s: j.summary.piece_s,
                },
            })
        })
        .chain(data.kept_jobs.iter().map(Entry::Kept))
        .collect();
    serde_json::to_string(&SavedStore {
        next_order: data.next_order,
        next_job: data.next_job,
        orders,
        jobs,
    })
    .ok()
}

/// Reads a saved archive: the valid entries within the limits, and the others
/// kept as they are (module rules); `None` when the text is not an archive at
/// all.
pub(super) fn decode(text: &str) -> Option<StoreData> {
    let store: LooseStore = serde_json::from_str(text).ok()?;
    let keep = |kept: &mut Vec<serde_json::Value>, value: serde_json::Value| {
        if kept.len() < MAX_KEPT {
            kept.push(value);
        }
    };
    let mut orders: Vec<Order> = Vec::new();
    let mut kept_orders = Vec::new();
    for value in store.orders {
        let order = serde_json::from_value::<SavedOrderIn>(value.clone())
            .ok()
            .map(|saved| Order {
                id: saved.id,
                client: saved.client,
                due: saved.due,
                color: saved.color,
            })
            .filter(|order| {
                validate_order(order).is_ok()
                    && orders.len() < MAX_ORDERS
                    && !orders.iter().any(|o| o.id == order.id)
            });
        match order {
            Some(order) => orders.push(order),
            None => keep(&mut kept_orders, value),
        }
    }
    let mut jobs: Vec<Job> = Vec::new();
    let mut kept_jobs = Vec::new();
    for value in store.jobs {
        let job = serde_json::from_value::<SavedJobIn>(value.clone())
            .ok()
            .map(job_from_saved)
            .filter(|job| {
                validate_job(job).is_ok()
                    && jobs.len() < MAX_JOBS
                    && orders.iter().any(|o| o.id == job.order)
                    && !jobs.iter().any(|j| j.id == job.id)
            });
        match job {
            Some(job) => jobs.push(job),
            None => keep(&mut kept_jobs, value),
        }
    }
    // New ids go past the kept entries too: a kept job may still have its
    // copy, and a kept order may come back.
    let max_order = orders
        .iter()
        .map(|o| o.id)
        .chain(kept_orders.iter().filter_map(kept_id))
        .max()
        .unwrap_or(0);
    let max_job = jobs
        .iter()
        .map(|j| j.id)
        .chain(kept_jobs.iter().filter_map(kept_id))
        .max()
        .unwrap_or(0);
    let saved_next = |value: &serde_json::Value| value.as_u64().filter(|v| *v <= MAX_ID);
    let next_after = |max: u64, saved: Option<u64>| {
        let floor = max.saturating_add(1);
        saved.filter(|v| *v >= 1).map_or(floor, |v| v.max(floor))
    };
    Some(StoreData {
        next_order: next_after(max_order, saved_next(&store.next_order)),
        next_job: next_after(max_job, saved_next(&store.next_job)),
        orders,
        jobs,
        kept_orders,
        kept_jobs,
    })
}

fn job_from_saved(saved: SavedJobIn) -> Job {
    Job {
        id: saved.id,
        order: saved.order,
        design: saved.design,
        pieces: saved.pieces,
        done: saved.done,
        machine: saved.machine,
        notes: saved.notes,
        copy_sha256: saved
            .copy_sha256
            .as_str()
            .filter(|hash| is_copy_hash(hash))
            .map(str::to_owned),
        summary: JobSummary {
            size_mm: saved.summary.size_mm,
            stitches: saved.summary.stitches,
            threads: saved
                .summary
                .threads
                .into_iter()
                .map(thread_from_saved)
                .collect(),
            piece_s: saved.summary.piece_s,
        },
    }
}

fn thread_from_saved(saved: SavedThreadIn) -> Thread {
    Thread {
        rgb: saved.rgb,
        catalog: saved.catalog,
        description: saved.description,
        brand: saved.brand,
        chart: saved.chart,
    }
}

/// Checks an order against the limits of the store.
pub(super) fn validate_order(order: &Order) -> Result<(), QueueError> {
    let id_ok = (1..=MAX_ID).contains(&order.id);
    if !id_ok {
        return Err(QueueError::Invalid("id"));
    }
    if !text(&order.client, MAX_NAME_BYTES, false) || order.client.trim().is_empty() {
        return Err(QueueError::Invalid("client"));
    }
    if let Some(due) = &order.due
        && !valid_day(due)
    {
        return Err(QueueError::Invalid("due"));
    }
    if order.color > 0x00FF_FFFF {
        return Err(QueueError::Invalid("color"));
    }
    Ok(())
}

/// Checks a job against the limits of the store.
pub(super) fn validate_job(job: &Job) -> Result<(), QueueError> {
    if !(1..=MAX_ID).contains(&job.id) {
        return Err(QueueError::Invalid("id"));
    }
    if !(1..=MAX_ID).contains(&job.order) {
        return Err(QueueError::Invalid("order"));
    }
    if !text(&job.design, MAX_NAME_BYTES, false) || job.design.trim().is_empty() {
        return Err(QueueError::Invalid("design"));
    }
    if job.pieces == 0 || job.pieces > MAX_PIECES {
        return Err(QueueError::Invalid("pieces"));
    }
    if job.done > job.pieces {
        return Err(QueueError::Invalid("done"));
    }
    if let Some(machine) = job.machine
        && !(1..=MAX_ID).contains(&machine)
    {
        return Err(QueueError::Invalid("machine"));
    }
    if !text(&job.notes, MAX_TEXT_BYTES, true) {
        return Err(QueueError::Invalid("notes"));
    }
    if job.copy_sha256.as_deref().is_some_and(|h| !is_copy_hash(h)) {
        return Err(QueueError::Invalid("copy_sha256"));
    }
    validate_summary(&job.summary)
}

fn validate_summary(summary: &JobSummary) -> Result<(), QueueError> {
    let side = |mm: f64| mm.is_finite() && (0.0..=MAX_SIZE_MM).contains(&mm);
    if !side(summary.size_mm[0]) || !side(summary.size_mm[1]) {
        return Err(QueueError::Invalid("summary"));
    }
    if summary.stitches > MAX_STITCHES {
        return Err(QueueError::Invalid("summary"));
    }
    if !summary.piece_s.is_finite() || !(0.0..=MAX_PIECE_S).contains(&summary.piece_s) {
        return Err(QueueError::Invalid("summary"));
    }
    if summary.threads.len() > MAX_THREADS {
        return Err(QueueError::Invalid("summary"));
    }
    for thread in &summary.threads {
        if thread.rgb > 0x00FF_FFFF {
            return Err(QueueError::Invalid("summary"));
        }
        for field in [
            thread.catalog.as_deref(),
            thread.description.as_deref(),
            thread.brand.as_deref(),
            thread.chart.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if !text(field, MAX_TEXT_BYTES, false) {
                return Err(QueueError::Invalid("summary"));
            }
        }
    }
    Ok(())
}

/// `text` within `max` bytes and without control characters; a multiline text
/// may hold newlines and tabs.
pub(super) fn text(text: &str, max: usize, multiline: bool) -> bool {
    text.len() <= max
        && !text
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\t')))
}

/// `YYYY-MM-DD` with a real calendar day.
pub(super) fn valid_day(day: &str) -> bool {
    parse_day(day).is_some()
}

/// Day of the month, month and year of `YYYY-MM-DD`.
pub(super) fn parse_day(day: &str) -> Option<(u32, u32, i32)> {
    let bytes = day.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        day.get(range).and_then(|part| part.parse::<u32>().ok())
    };
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day_of_month = number(8..10)?;
    let year = i32::try_from(year).ok()?;
    if !(1..=12).contains(&month) || day_of_month == 0 {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (day_of_month <= days).then_some((day_of_month, month, year))
}
