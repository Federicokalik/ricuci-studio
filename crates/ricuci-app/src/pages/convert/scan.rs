// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading files and folders for the batch conversion, off the interface
//! thread on the desktop. Links are never followed, the depth is limited to
//! [`MAX_DEPTH`] and the files to [`MAX_PICKED_FILES`].

use std::sync::mpsc::Sender;

#[cfg(target_arch = "wasm32")]
use crate::files::FileError;
use crate::files::{MAX_PICKED_FILES, PickedFile};
#[cfg(not(target_arch = "wasm32"))]
use ricuci_formats::READABLE;

/// Deepest folder level read below the chosen one.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const MAX_DEPTH: usize = 8;

/// A message from a scanning thread.
#[derive(Debug)]
pub(super) struct Scanned {
    /// Number of the request, to drop an answer of a scan left behind.
    pub(super) id: u64,
    /// The readable files found, in name order.
    pub(super) files: Vec<PickedFile>,
    /// Some files were left out because of the limit.
    pub(super) truncated: bool,
}

/// Whether `name` has an extension Ricuci reads.
#[cfg(not(target_arch = "wasm32"))]
fn readable_extension(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    READABLE
        .iter()
        .any(|format| format.extension().eq_ignore_ascii_case(extension))
}

/// `true` for a link or a Windows reparse point (a junction, for example).
#[cfg(not(target_arch = "wasm32"))]
fn is_link(metadata: &std::fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// Reads `path` as a picked file; failed reads stay in the list with their
/// error.
#[cfg(not(target_arch = "wasm32"))]
fn picked_file(path: &std::path::Path) -> PickedFile {
    PickedFile {
        name: crate::files::file_name_of_path(path),
        bytes: crate::files::read_path(path),
        path: Some(path.to_path_buf()),
    }
}

/// Reads every readable file under `dir`, at most [`MAX_PICKED_FILES`].
#[cfg(not(target_arch = "wasm32"))]
fn walk_dir(dir: &std::path::Path, depth: usize, out: &mut Vec<PickedFile>, truncated: &mut bool) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if out.len() >= MAX_PICKED_FILES {
            *truncated = true;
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
            if depth < MAX_DEPTH {
                walk_dir(&path, depth + 1, out, truncated);
            }
        } else if metadata.is_file() {
            let name = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            if readable_extension(&name) {
                out.push(picked_file(&path));
                if out.len() >= MAX_PICKED_FILES {
                    *truncated = true;
                    return;
                }
            }
        }
    }
}

/// Starts reading the folder `root` on its own thread. Returns `false` when
/// `root` is not a folder.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn_folder(root: std::path::PathBuf, id: u64, tx: Sender<Scanned>) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(&root) else {
        return false;
    };
    if !metadata.is_dir() || is_link(&metadata) {
        return false;
    }
    std::thread::spawn(move || {
        let mut files = Vec::new();
        let mut truncated = false;
        walk_dir(&root, 0, &mut files, &mut truncated);
        let _ = tx.send(Scanned {
            id,
            files,
            truncated,
        });
    });
    true
}

/// Starts reading dropped paths on their own thread: folders are walked like
/// [`spawn_folder`], single files are read as they are.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn_paths(paths: Vec<std::path::PathBuf>, id: u64, tx: Sender<Scanned>) {
    std::thread::spawn(move || {
        let mut files = Vec::new();
        let mut truncated = false;
        for path in paths {
            if files.len() >= MAX_PICKED_FILES {
                truncated = true;
                break;
            }
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if is_link(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                walk_dir(&path, 0, &mut files, &mut truncated);
            } else if metadata.is_file() {
                files.push(picked_file(&path));
            }
        }
        let _ = tx.send(Scanned {
            id,
            files,
            truncated,
        });
    });
}

/// Reads bytes dropped in the browser on its own task.
#[cfg(target_arch = "wasm32")]
pub(super) fn spawn_dropped_web(
    handles: Vec<eframe::egui::DroppedFileHandle>,
    id: u64,
    tx: Sender<Scanned>,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let mut files = Vec::new();
        let mut truncated = false;
        for handle in handles {
            if files.len() >= MAX_PICKED_FILES {
                truncated = true;
                break;
            }
            let name = handle
                .path()
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let bytes = match handle.bytes_async().await {
                Ok(bytes) if bytes.len() > ricuci_formats::MAX_INPUT_LEN => {
                    Err(FileError::TooLarge)
                }
                Ok(bytes) => Ok(bytes),
                Err(_) => Err(FileError::DiskRead),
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
        });
    });
}

/// Formats that a folder scan lets through, for the tests.
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_arch = "wasm32"))]
    use ricuci_formats::READABLE;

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
        assert!(spawn_folder(root.clone(), 7, tx));
        let scanned = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(scanned.id, 7);
        assert!(!scanned.truncated);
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
}
