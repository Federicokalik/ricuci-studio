// SPDX-License-Identifier: AGPL-3.0-or-later

//! The desktop scan of the design folders (ADR 0026, point 5; security
//! review 1, m2, m3, m5 and m6).
//!
//! One background thread walks the configured folders with a [`VecDeque`],
//! never follows links (open handles use `FILE_FLAG_OPEN_REPARSE_POINT` /
//! `O_NOFOLLOW`; every folder must stay canonically under its configured
//! root), skips cloud placeholders without reading them, stops at the depth,
//! folder, entries-per-folder and file limits (marking the scan incomplete)
//! and skips files over [`design::MAX_DESIGN_BYTES`]. A file already in the
//! saved index with the same path, size and modification time is kept without
//! reading it again; its preview is loaded here or on first view.
//!
//! The user's files are only opened for reading.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::MAX_SCAN_DEPTH;
use super::MAX_SCAN_ENTRIES_PER_FOLDER;
use super::MAX_SCAN_FILES;
use super::MAX_SCAN_FOLDERS;
use super::design::{self, DesignEntry, MAX_DESIGN_BYTES};
use super::fs;

/// What the scan thread found.
pub(super) struct ScanOutcome {
    pub(super) entries: Vec<DesignEntry>,
}

/// The limits of one scan; tests use smaller ones.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    pub(super) depth: usize,
    pub(super) files: usize,
    pub(super) folders: usize,
    pub(super) entries_per_folder: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            depth: MAX_SCAN_DEPTH,
            files: MAX_SCAN_FILES,
            folders: MAX_SCAN_FOLDERS,
            entries_per_folder: MAX_SCAN_ENTRIES_PER_FOLDER,
        }
    }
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
    pub(super) fn new(waker: Waker) -> Self {
        Self {
            scanned: Arc::new(AtomicUsize::new(0)),
            found: Arc::new(AtomicUsize::new(0)),
            truncated: Arc::new(AtomicBool::new(false)),
            waker,
        }
    }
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
/// (with `thumbs/` inside) or `None` for memory only. `hoops` are the sizes
/// in mm of the user's machine hoops, for the saved compatibility.
pub(super) fn start(
    folders: Vec<String>,
    previous: Vec<DesignEntry>,
    lib_dir: Option<PathBuf>,
    hoops: Vec<(f64, f64)>,
    waker: Waker,
) -> Option<(Receiver<ScanOutcome>, Counters)> {
    let (tx, rx) = mpsc::channel();
    let counters = Counters::new(waker);
    let worker = counters.clone();
    let spawned = std::thread::Builder::new()
        .name("ricuci-library-scan".to_owned())
        .spawn(move || {
            let outcome = run_with_limits(
                &folders,
                previous,
                lib_dir.as_deref(),
                &worker,
                &hoops,
                &Limits::default(),
            );
            let _ = tx.send(outcome);
            worker.waker.wake();
        });
    spawned.ok().map(|_| (rx, counters))
}

fn run_with_limits(
    folders: &[String],
    previous: Vec<DesignEntry>,
    lib_dir: Option<&Path>,
    counters: &Counters,
    hoops: &[(f64, f64)],
    limits: &Limits,
) -> ScanOutcome {
    let mut cached: HashMap<String, DesignEntry> = previous
        .into_iter()
        .map(|entry| (entry.id.clone(), entry))
        .collect();
    let thumb_dir = lib_dir.map(|dir| dir.join("thumbs"));
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut considered = 0usize;
    let mut folders_visited = 0usize;
    let mut last_wake = Instant::now();
    let mut truncated = false;
    'roots: for folder in folders {
        let root = Path::new(folder);
        let Ok(root_meta) = std::fs::symlink_metadata(root) else {
            continue;
        };
        if !root_meta.is_dir()
            || root_meta.file_type().is_symlink()
            || fs::metadata_skipped(&root_meta)
        {
            continue;
        }
        let Ok(root_canonical) = std::fs::canonicalize(root) else {
            continue;
        };
        let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
        queue.push_back((root.to_path_buf(), 0));
        while let Some((dir, depth)) = queue.pop_front() {
            if folders_visited >= limits.folders {
                truncated = true;
                break 'roots;
            }
            folders_visited += 1;
            let Ok(canonical_dir) = std::fs::canonicalize(&dir) else {
                continue;
            };
            if !canonical_dir.starts_with(&root_canonical) {
                continue;
            }
            let Ok(read) = std::fs::read_dir(&canonical_dir) else {
                continue;
            };
            let mut children = Vec::new();
            let mut over_entries = false;
            for child in read {
                let Ok(child) = child else {
                    continue;
                };
                if children.len() >= limits.entries_per_folder {
                    over_entries = true;
                    break;
                }
                children.push(child);
            }
            // The folder must still resolve below the configured root after
            // the listing (security review 1, m2).
            let Ok(recheck) = std::fs::canonicalize(&canonical_dir) else {
                continue;
            };
            if !recheck.starts_with(&root_canonical) {
                continue;
            }
            children.sort_by_key(|entry| entry.file_name());
            for entry in children {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_symlink() {
                    continue;
                }
                let logical = dir.join(entry.file_name());
                if file_type.is_dir() {
                    if depth < limits.depth {
                        queue.push_back((logical, depth + 1));
                    }
                    continue;
                }
                if !file_type.is_file() {
                    continue;
                }
                let file_name = entry.file_name().to_string_lossy().into_owned();
                let ext = Path::new(&file_name)
                    .extension()
                    .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if design::DesignFormat::from_extension(&ext).is_none() {
                    continue;
                }
                if considered >= limits.files {
                    truncated = true;
                    break 'roots;
                }
                considered += 1;
                counters.scanned.fetch_add(1, Ordering::Relaxed);
                if last_wake.elapsed() >= Duration::from_millis(100) {
                    last_wake = Instant::now();
                    counters.waker.wake();
                }
                let id = logical.to_string_lossy().into_owned();
                if !seen.insert(id.clone()) {
                    continue;
                }
                if let Ok(meta) = entry.metadata()
                    && fs::metadata_skipped(&meta)
                {
                    continue;
                }
                let Some(file) = fs::open_regular_nofollow(&logical) else {
                    continue;
                };
                let Ok(metadata) = file.metadata() else {
                    continue;
                };
                if fs::metadata_skipped(&metadata)
                    || !metadata.is_file()
                    || metadata.len() > MAX_DESIGN_BYTES
                {
                    continue;
                }
                let size = metadata.len();
                let modified = modified_nanos(&metadata);
                if let Some(prev) = cached.get(&id)
                    && prev.file_bytes == size
                    && prev.modified == modified
                {
                    let mut kept = prev.clone();
                    kept.folder = folder.clone();
                    kept.fits_machines = design::fits_any_hoop(kept.size_mm, hoops);
                    if kept.thumbnail.is_none()
                        && let Some(dir) = thumb_dir.as_deref()
                        && let Some(thumb) =
                            design::read_thumb_file(&dir.join(design::thumb_file_name(&id)))
                    {
                        kept.thumbnail = Some(thumb);
                    }
                    entries.push(kept);
                    counters.found.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let mut bytes = Vec::new();
                let reader = &file;
                if reader
                    .take(MAX_DESIGN_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .is_err()
                    || bytes.len() as u64 > MAX_DESIGN_BYTES
                {
                    continue;
                }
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
                if let Some(mut entry) = indexed {
                    entry.fits_machines = design::fits_any_hoop(entry.size_mm, hoops);
                    entries.push(entry);
                    counters.found.fetch_add(1, Ordering::Relaxed);
                }
            }
            if over_entries {
                truncated = true;
                break 'roots;
            }
        }
    }
    cached.clear();
    if truncated {
        counters.truncated.store(true, Ordering::Relaxed);
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    ScanOutcome { entries }
}

/// Runs one scan synchronously with custom limits (tests).
#[cfg(test)]
pub(super) fn scan_with_limits(
    folders: &[String],
    lib_dir: Option<&Path>,
    counters: &Counters,
    limits: &Limits,
) -> Vec<DesignEntry> {
    run_with_limits(folders, Vec::new(), lib_dir, counters, &[], limits).entries
}
