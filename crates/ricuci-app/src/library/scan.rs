// SPDX-License-Identifier: AGPL-3.0-or-later

//! The desktop scan of the design folders (ADR 0026, point 5).
//!
//! One background thread walks the configured folders, never follows links,
//! stops at [`super::MAX_SCAN_DEPTH`] and [`super::MAX_SCAN_FILES`], skips
//! files over [`design::MAX_DESIGN_BYTES`] and reads every candidate file with
//! the format readers. A file already in the saved index with the same path,
//! size and modification time is kept without reading it again.
//!
//! The user's files are only opened for reading.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};

use super::MAX_SCAN_DEPTH;
use super::MAX_SCAN_FILES;
use super::design::{self, DesignEntry, MAX_DESIGN_BYTES};

/// What the scan thread found.
pub(super) struct ScanOutcome {
    pub(super) entries: Vec<DesignEntry>,
}

/// Asks the interface for a frame when the scan moves or ends.
#[derive(Clone, Default)]
pub(super) struct Waker(Arc<Mutex<Option<eframe::egui::Context>>>);

impl std::fmt::Debug for Waker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waker")
    }
}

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

/// Counters shared with the interface while the thread runs.
#[derive(Clone, Debug, Default)]
pub(super) struct Counters {
    pub(super) scanned: Arc<AtomicUsize>,
    pub(super) found: Arc<AtomicUsize>,
    pub(super) truncated: Arc<AtomicBool>,
    waker: Waker,
}

impl Counters {
    fn new(waker: Waker) -> Self {
        Self {
            scanned: Arc::new(AtomicUsize::new(0)),
            found: Arc::new(AtomicUsize::new(0)),
            truncated: Arc::new(AtomicBool::new(false)),
            waker,
        }
    }
}

/// Reads a regular file of at most [`MAX_DESIGN_BYTES`] from one handle.
fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_DESIGN_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_DESIGN_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_DESIGN_BYTES).then_some(bytes)
}

fn modified_nanos(metadata: &std::fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |duration| {
            u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
        })
}

/// Starts the scan on a background thread. `lib_dir` is `<data>/libreria`
/// (with `thumbs/` inside) or `None` for memory only.
pub(super) fn start(
    folders: Vec<String>,
    previous: Vec<DesignEntry>,
    lib_dir: Option<PathBuf>,
    waker: Waker,
) -> Option<(Receiver<ScanOutcome>, Counters)> {
    let (tx, rx) = mpsc::channel();
    let counters = Counters::new(waker);
    let worker = counters.clone();
    let spawned = std::thread::Builder::new()
        .name("ricuci-library-scan".to_owned())
        .spawn(move || {
            let outcome = run(&folders, previous, lib_dir.as_deref(), &worker);
            let _ = tx.send(outcome);
            worker.waker.wake();
        });
    spawned.ok().map(|_| (rx, counters))
}

fn run(
    folders: &[String],
    previous: Vec<DesignEntry>,
    lib_dir: Option<&Path>,
    counters: &Counters,
) -> ScanOutcome {
    let mut cached: HashMap<String, DesignEntry> = previous
        .into_iter()
        .map(|entry| (entry.id.clone(), entry))
        .collect();
    let thumb_dir = lib_dir.map(|dir| dir.join("thumbs"));
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut considered = 0usize;
    let mut last_wake = std::time::Instant::now();
    'roots: for folder in folders {
        let root = Path::new(folder);
        let Ok(root_meta) = std::fs::symlink_metadata(root) else {
            continue;
        };
        if !root_meta.is_dir() || root_meta.file_type().is_symlink() {
            continue;
        }
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
        let mut stack_index = 0usize;
        while stack_index < stack.len() {
            let (dir, depth) = stack[stack_index].clone();
            stack_index += 1;
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<_> = read.flatten().collect();
            children.sort_by_key(|entry| entry.file_name());
            for entry in children {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    if depth < MAX_SCAN_DEPTH {
                        stack.push((entry.path(), depth + 1));
                    }
                    continue;
                }
                if !file_type.is_file() {
                    continue;
                }
                let path = entry.path();
                let file_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let ext = path
                    .extension()
                    .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if design::DesignFormat::from_extension(&ext).is_none() {
                    continue;
                }
                if considered >= MAX_SCAN_FILES {
                    counters.truncated.store(true, Ordering::Relaxed);
                    break 'roots;
                }
                considered += 1;
                counters.scanned.fetch_add(1, Ordering::Relaxed);
                if last_wake.elapsed() >= std::time::Duration::from_millis(100) {
                    last_wake = std::time::Instant::now();
                    counters.waker.wake();
                }
                let id = path.to_string_lossy().into_owned();
                if !seen.insert(id.clone()) {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() || metadata.len() > MAX_DESIGN_BYTES {
                    continue;
                }
                let size = metadata.len();
                let modified = modified_nanos(&metadata);
                if let Some(prev) = cached.get(&id)
                    && prev.file_bytes == size
                    && prev.modified == modified
                    && prev.thumbnail.is_some()
                {
                    let mut kept = prev.clone();
                    kept.folder = folder.clone();
                    entries.push(kept);
                    counters.found.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let Some(bytes) = read_bounded(&path) else {
                    continue;
                };
                if bytes.len() as u64 != size {
                    // The file changed between the metadata and the read: its
                    // key would lie, so it is read again at the next scan.
                    continue;
                }
                let indexed = design::entry_from_bytes(
                    &id,
                    &file_name,
                    folder,
                    Some(&id),
                    &bytes,
                    size,
                    modified,
                    thumb_dir.as_deref(),
                );
                if let Some(entry) = indexed {
                    entries.push(entry);
                    counters.found.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }
    cached.clear();
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    ScanOutcome { entries }
}
