// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading files and folders for the batch conversion, off the interface
//! thread on the desktop. Links are never followed, cloud placeholders are
//! skipped without reading, the depth, the entries of each folder, the files
//! and the total bytes are bounded, and a scan can be cancelled (review P9,
//! G1, m7, m8).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use crate::files::{FileError, MAX_PICKED_BYTES, MAX_PICKED_FILES, PickedFile};
#[cfg(not(target_arch = "wasm32"))]
use ricuci_formats::READABLE;

/// Deepest folder level read below the chosen one.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const MAX_DEPTH: usize = 8;

/// Most entries read from a single folder.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const MAX_ENTRIES_PER_DIR: usize = 10_000;

/// Most folders visited by one scan.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const MAX_DIRS: usize = 10_000;

/// Limits of one scan; the default is the production one, tests use smaller
/// values.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy)]
pub(super) struct ScanLimits {
    pub(super) max_depth: usize,
    pub(super) max_files: usize,
    pub(super) max_total_bytes: u64,
    pub(super) max_entries_per_dir: usize,
    pub(super) max_dirs: usize,
    pub(super) max_input_bytes: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_depth: MAX_DEPTH,
            max_files: MAX_PICKED_FILES,
            max_total_bytes: MAX_PICKED_BYTES,
            max_entries_per_dir: MAX_ENTRIES_PER_DIR,
            max_dirs: MAX_DIRS,
            max_input_bytes: ricuci_formats::MAX_INPUT_LEN as u64,
        }
    }
}

/// A message from a scanning thread.
#[derive(Debug)]
pub(super) struct Scanned {
    /// Number of the request, to drop an answer of a scan left behind.
    pub(super) id: u64,
    /// The readable files found, in name order.
    pub(super) files: Vec<PickedFile>,
    /// Some files or entries were left out because of a limit.
    pub(super) truncated: bool,
    /// Files left in the cloud because reading them would download them.
    pub(super) cloud_skipped: usize,
    /// The scan stopped because it was cancelled.
    pub(super) cancelled: bool,
}

/// Whether `name` has an extension Ricuci reads.
#[cfg(not(target_arch = "wasm32"))]
fn readable_extension(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    READABLE
        .iter()
        .any(|format| format.extension().eq_ignore_ascii_case(extension))
}

/// The Windows attributes of a cloud placeholder (review P9, m7). Only
/// Windows has them; the tests check the bits everywhere.
#[cfg(all(not(target_arch = "wasm32"), any(windows, test)))]
fn is_cloud_flags(attributes: u32) -> bool {
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    attributes
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

/// `true` for a Windows cloud placeholder (review P9, m7): reading it would
/// make the system download it from the cloud, without the user asking.
#[cfg(not(target_arch = "wasm32"))]
fn is_cloud_placeholder(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        is_cloud_flags(metadata.file_attributes())
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

/// `true` for a folder whose list is only in the cloud: opening it would ask
/// the network for it. The other two attributes speak of the content of files.
#[cfg(not(target_arch = "wasm32"))]
fn is_cloud_folder(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
        metadata.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_OPEN != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

/// `true` when `metadata` is a symbolic link or a junction (a name
/// surrogate on Windows). `file_type().is_symlink()` covers both.
#[cfg(not(target_arch = "wasm32"))]
fn is_link(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

/// Opens `path` without following a reparse point at its name (review P9,
/// m7).
#[cfg(not(target_arch = "wasm32"))]
fn open_no_follow(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // ARM, 32 and 64 bit, has its own value: there 0o400000 is
        // O_LARGEFILE.
        const O_NOFOLLOW: i32 = if cfg!(any(target_arch = "arm", target_arch = "aarch64")) {
            0o100_000
        } else {
            0o400_000
        };
        options.custom_flags(O_NOFOLLOW);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        const O_NOFOLLOW: i32 = 0x0100;
        options.custom_flags(O_NOFOLLOW);
    }
    options.open(path)
}

/// Why reading a scanned file stopped.
#[cfg(not(target_arch = "wasm32"))]
enum ScanRead {
    Ok(Vec<u8>),
    Cloud,
    Cancelled,
    Error(FileError),
}

/// Reads one regular file up to `limit` bytes, in chunks, stopping when
/// `cancel` is set.
#[cfg(not(target_arch = "wasm32"))]
fn read_limited(path: &std::path::Path, limit: u64, cancel: &AtomicBool) -> ScanRead {
    use std::io::Read as _;

    let Ok(mut file) = open_no_follow(path) else {
        return ScanRead::Error(FileError::DiskRead);
    };
    let Ok(metadata) = file.metadata() else {
        return ScanRead::Error(FileError::DiskRead);
    };
    if !metadata.is_file() {
        return ScanRead::Error(FileError::DiskRead);
    }
    if is_cloud_placeholder(&metadata) {
        return ScanRead::Cloud;
    }
    if metadata.len() > limit {
        return ScanRead::Error(FileError::TooLarge);
    }
    let capacity = usize::try_from(metadata.len()).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return ScanRead::Cancelled;
        }
        match file.read(&mut buffer) {
            Ok(0) => return ScanRead::Ok(bytes),
            Ok(count) => {
                if u64::try_from(bytes.len().saturating_add(count)).unwrap_or(u64::MAX) > limit {
                    return ScanRead::Error(FileError::TooLarge);
                }
                bytes.extend_from_slice(&buffer[..count]);
            }
            Err(_) => return ScanRead::Error(FileError::DiskRead),
        }
    }
}

/// Reads again a file already in the list, with the rules of the scan.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_again(
    path: &std::path::Path,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, FileError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| FileError::DiskRead)?;
    if !metadata.is_file() || is_cloud_placeholder(&metadata) {
        return Err(FileError::DiskRead);
    }
    match read_limited(path, ricuci_formats::MAX_INPUT_LEN as u64, cancel) {
        ScanRead::Ok(bytes) => Ok(bytes),
        ScanRead::Error(error) => Err(error),
        ScanRead::Cloud | ScanRead::Cancelled => Err(FileError::DiskRead),
    }
}

/// State of a walk on the desktop.
#[cfg(not(target_arch = "wasm32"))]
struct Walk<'a> {
    limits: ScanLimits,
    out: Vec<PickedFile>,
    truncated: bool,
    cloud_skipped: usize,
    total_bytes: u64,
    dirs: usize,
    cancel: &'a AtomicBool,
    cancelled: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Walk<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Reads `path`, keeping the total and per-file budgets.
    fn add_file(&mut self, path: &std::path::Path, extension_filter: bool) {
        let name = crate::files::file_name_of_path(path);
        if extension_filter && !readable_extension(&name) {
            return;
        }
        if self.out.len() >= self.limits.max_files {
            self.truncated = true;
            return;
        }
        let metadata = match std::fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(_) => return,
        };
        if is_link(&metadata) || !metadata.is_file() {
            return;
        }
        if is_cloud_placeholder(&metadata) {
            self.cloud_skipped += 1;
            return;
        }
        let size = metadata.len();
        let bytes = if size > self.limits.max_input_bytes
            || self.total_bytes.saturating_add(size) > self.limits.max_total_bytes
        {
            Err(FileError::TooLarge)
        } else {
            match read_limited(path, self.limits.max_input_bytes, self.cancel) {
                ScanRead::Ok(bytes) => {
                    self.total_bytes = self.total_bytes.saturating_add(bytes.len() as u64);
                    Ok(bytes)
                }
                ScanRead::Cloud => {
                    self.cloud_skipped += 1;
                    return;
                }
                ScanRead::Cancelled => {
                    self.cancelled = true;
                    return;
                }
                ScanRead::Error(error) => Err(error),
            }
        };
        self.out.push(PickedFile {
            name,
            bytes,
            path: Some(path.to_path_buf()),
        });
    }

    fn walk_dir(&mut self, dir: &std::path::Path, depth: usize) {
        if self.cancelled() {
            self.cancelled = true;
            return;
        }
        if depth > self.limits.max_depth {
            return;
        }
        if self.dirs >= self.limits.max_dirs {
            self.truncated = true;
            return;
        }
        self.dirs += 1;
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let limit = self.limits.max_entries_per_dir;
        let mut entries: Vec<_> = read.filter_map(Result::ok).take(limit + 1).collect();
        if entries.len() > limit {
            entries.truncate(limit);
            self.truncated = true;
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if self.cancelled() {
                self.cancelled = true;
                return;
            }
            if self.out.len() >= self.limits.max_files {
                self.truncated = true;
                return;
            }
            let path = entry.path();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if is_link(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                if is_cloud_folder(&metadata) {
                    self.cloud_skipped += 1;
                } else if depth < self.limits.max_depth {
                    self.walk_dir(&path, depth + 1);
                }
            } else if metadata.is_file() {
                self.add_file(&path, true);
            }
        }
    }
}

/// Starts reading the folder `root` on its own thread. Returns `false` when
/// `root` is not a folder.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn_folder(
    root: std::path::PathBuf,
    id: u64,
    tx: Sender<Scanned>,
    cancel: Arc<AtomicBool>,
) -> bool {
    spawn_folder_with_limits(root, id, tx, cancel, ScanLimits::default())
}

/// Like [`spawn_folder`] with chosen limits, for the tests.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn_folder_with_limits(
    root: std::path::PathBuf,
    id: u64,
    tx: Sender<Scanned>,
    cancel: Arc<AtomicBool>,
    limits: ScanLimits,
) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(&root) else {
        return false;
    };
    if !metadata.is_dir() || is_link(&metadata) {
        return false;
    }
    std::thread::spawn(move || {
        let mut walk = Walk {
            limits,
            out: Vec::new(),
            truncated: false,
            cloud_skipped: 0,
            total_bytes: 0,
            dirs: 0,
            cancel: &cancel,
            cancelled: false,
        };
        walk.walk_dir(&root, 0);
        let _ = tx.send(Scanned {
            id,
            files: walk.out,
            truncated: walk.truncated,
            cloud_skipped: walk.cloud_skipped,
            cancelled: walk.cancelled,
        });
    });
    true
}

/// Starts reading dropped paths on their own thread: folders are walked like
/// [`spawn_folder`], single files are read as they are.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn_paths(
    paths: Vec<std::path::PathBuf>,
    id: u64,
    tx: Sender<Scanned>,
    cancel: Arc<AtomicBool>,
) {
    spawn_paths_with_limits(paths, id, tx, cancel, ScanLimits::default());
}

/// Like [`spawn_paths`] with chosen limits, for the tests.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn_paths_with_limits(
    paths: Vec<std::path::PathBuf>,
    id: u64,
    tx: Sender<Scanned>,
    cancel: Arc<AtomicBool>,
    limits: ScanLimits,
) {
    std::thread::spawn(move || {
        let mut walk = Walk {
            limits,
            out: Vec::new(),
            truncated: false,
            cloud_skipped: 0,
            total_bytes: 0,
            dirs: 0,
            cancel: &cancel,
            cancelled: false,
        };
        for path in paths {
            if walk.cancelled() {
                walk.cancelled = true;
                break;
            }
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if is_link(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                walk.walk_dir(&path, 0);
            } else if metadata.is_file() {
                walk.add_file(&path, false);
            }
        }
        let _ = tx.send(Scanned {
            id,
            files: walk.out,
            truncated: walk.truncated,
            cloud_skipped: walk.cloud_skipped,
            cancelled: walk.cancelled,
        });
    });
}

/// Whether a browser file of `size` bytes may be read, given the bytes
/// already read in `total` (review P9, m8): the browser gives the size
/// before any read.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn drop_file_allowed(size: Option<f64>, total: u64) -> bool {
    let limit = ricuci_formats::MAX_INPUT_LEN as f64;
    size.is_some_and(|size| {
        size.is_finite()
            && size >= 0.0
            && size <= limit
            && total.saturating_add(size as u64) <= MAX_PICKED_BYTES
    })
}

/// Reads bytes dropped in the browser on its own task. The size comes from
/// the browser before reading, like `files::pick_files`; the total bytes are
/// bounded by [`MAX_PICKED_BYTES`] (review P9, m8).
#[cfg(target_arch = "wasm32")]
pub(super) fn spawn_dropped_web(
    handles: Vec<eframe::egui::DroppedFileHandle>,
    id: u64,
    tx: Sender<Scanned>,
    cancel: Arc<AtomicBool>,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let mut files = Vec::new();
        let mut truncated = false;
        let mut total: u64 = 0;
        let mut cancelled = false;
        for handle in handles {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            if files.len() >= MAX_PICKED_FILES {
                truncated = true;
                break;
            }
            let name = handle
                .path()
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let size = handle.web_file().map(|file| file.size());
            let bytes = if !drop_file_allowed(size, total) {
                Err(FileError::TooLarge)
            } else {
                let size_bytes = size.unwrap_or(0.0) as u64;
                total = total.saturating_add(size_bytes);
                match handle.bytes_async().await {
                    Ok(bytes)
                        if bytes.len() > ricuci_formats::MAX_INPUT_LEN
                            || total > MAX_PICKED_BYTES =>
                    {
                        Err(FileError::TooLarge)
                    }
                    Ok(bytes) => {
                        total = total
                            .saturating_sub(size_bytes)
                            .saturating_add(bytes.len() as u64);
                        Ok(bytes)
                    }
                    Err(_) => Err(FileError::DiskRead),
                }
            };
            files.push(PickedFile {
                name,
                bytes,
                path: None,
            });
        }
        let _ = tx.send(Scanned {
            id,
            files,
            truncated,
            cloud_skipped: 0,
            cancelled,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn folder_scan_stops_at_depth_eight_and_skips_other_extensions() {
        let root = std::env::temp_dir().join(format!("ricuci-convert-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut dir = root.clone();
        for level in 0..=9 {
            std::fs::write(dir.join(format!("livello{level}.dst")), b"x").unwrap();
            std::fs::write(dir.join(format!("nota{level}.txt")), b"x").unwrap();
            dir = dir.join("giu");
            std::fs::create_dir_all(&dir).unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(spawn_folder(root.clone(), 7, tx, cancel));
        let scanned = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(scanned.id, 7);
        assert!(!scanned.truncated);
        assert!(!scanned.cancelled);
        // Levels 0..=8 are read, level 9 is beyond the limit.
        assert_eq!(scanned.files.len(), 9, "{:?}", scanned.files);
        for file in &scanned.files {
            assert!(file.name.ends_with(".dst"), "{}", file.name);
        }
        let names: std::collections::BTreeSet<String> =
            scanned.files.iter().map(|f| f.name.clone()).collect();
        for level in 0..=8 {
            assert!(names.contains(&format!("livello{level}.dst")));
        }
        assert!(!names.contains("livello9.dst"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn readable_extensions_are_the_thirteen_formats() {
        for format in READABLE {
            assert!(readable_extension(&format!("a.{}", format.extension())));
            assert!(readable_extension(&format!(
                "a.{}",
                format.extension().to_uppercase()
            )));
        }
        assert!(!readable_extension("a.ric"));
        assert!(!readable_extension("a.txt"));
        assert_eq!(READABLE.len(), 13);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn limits_on_entries_bytes_and_cancellation_hold() {
        let root =
            std::env::temp_dir().join(format!("ricuci-convert-scan-limits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for i in 0..6 {
            std::fs::write(root.join(format!("f{i}.dst")), vec![b'x'; 100]).unwrap();
        }

        // Entries per folder.
        let (tx, rx) = std::sync::mpsc::channel();
        let limits = ScanLimits {
            max_entries_per_dir: 3,
            ..ScanLimits::default()
        };
        assert!(spawn_folder_with_limits(
            root.clone(),
            1,
            tx,
            Arc::new(AtomicBool::new(false)),
            limits
        ));
        let scanned = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(scanned.files.len(), 3);
        assert!(scanned.truncated);

        // Total bytes: the files that do not fit come back as TooLarge without
        // being read.
        let (tx, rx) = std::sync::mpsc::channel();
        let limits = ScanLimits {
            max_total_bytes: 150,
            ..ScanLimits::default()
        };
        assert!(spawn_folder_with_limits(
            root.clone(),
            2,
            tx,
            Arc::new(AtomicBool::new(false)),
            limits
        ));
        let scanned = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(scanned.files.len(), 6);
        let ok = scanned.files.iter().filter(|f| f.bytes.is_ok()).count();
        let too_large = scanned
            .files
            .iter()
            .filter(|f| f.bytes == Err(FileError::TooLarge))
            .count();
        assert_eq!((ok, too_large), (1, 5));

        // Cancelled before starting: nothing read, cancelled flag set.
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(true));
        assert!(spawn_folder(root.clone(), 3, tx, cancel));
        let scanned = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(scanned.cancelled);
        assert!(scanned.files.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cloud_attributes_are_recognized() {
        for bit in [0x0040_0000_u32, 0x0004_0000, 0x1000] {
            assert!(is_cloud_flags(bit));
            assert!(is_cloud_flags(bit | 0x20));
        }
        assert!(!is_cloud_flags(0x20));
        assert!(!is_cloud_flags(0));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn dropped_paths_share_the_per_file_budget() {
        let root =
            std::env::temp_dir().join(format!("ricuci-convert-scan-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let big = root.join("grande.dst");
        std::fs::write(&big, vec![b'x'; 200]).unwrap();
        let small = root.join("piccolo.dst");
        std::fs::write(&small, b"x").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let limits = ScanLimits {
            max_input_bytes: 100,
            ..ScanLimits::default()
        };
        spawn_paths_with_limits(
            vec![big, small],
            9,
            tx,
            Arc::new(AtomicBool::new(false)),
            limits,
        );
        let scanned = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(scanned.id, 9);
        assert_eq!(scanned.files.len(), 2);
        assert_eq!(scanned.files[0].bytes, Err(FileError::TooLarge));
        assert!(scanned.files[1].bytes.is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn browser_drop_checks_size_and_total_before_reading() {
        // A huge file and a file over the total budget are refused without
        // reading; a small one is accepted.
        assert!(!drop_file_allowed(Some(3.0 * 1024.0 * 1024.0 * 1024.0), 0));
        assert!(!drop_file_allowed(Some(17.0 * 1024.0 * 1024.0), 0));
        assert!(drop_file_allowed(Some(1024.0), 0));
        assert!(!drop_file_allowed(None, 0));
        assert!(!drop_file_allowed(Some(-1.0), 0));
        assert!(!drop_file_allowed(Some(f64::NAN), 0));
        assert!(drop_file_allowed(Some(1.0), MAX_PICKED_BYTES - 1));
        assert!(!drop_file_allowed(Some(2.0), MAX_PICKED_BYTES - 1));
    }
}
