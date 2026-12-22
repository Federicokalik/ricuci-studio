// SPDX-License-Identifier: AGPL-3.0-or-later

//! The removable disks of the computer.

use std::path::{Path, PathBuf};

use sysinfo::{DiskRefreshKind, Disks};

use super::Drive;

/// What the system says about a disk.
#[derive(Clone, Debug)]
struct DiskInfo {
    mount: PathBuf,
    name: String,
    free_bytes: u64,
    total_bytes: u64,
    removable: bool,
    read_only: bool,
}

/// The disks a send may write to, read now.
pub(super) fn list() -> Vec<Drive> {
    // Only the sizes: the kind and the counters would open every device.
    let kind = DiskRefreshKind::nothing().with_storage();
    let Ok(disks) = Disks::new_with_refreshed_list_specifics(kind) else {
        return Vec::new();
    };
    let infos = disks.iter().map(|disk| DiskInfo {
        mount: disk.mount_point().to_path_buf(),
        name: disk.name().to_string_lossy().into_owned(),
        free_bytes: disk.available_space(),
        total_bytes: disk.total_space(),
        removable: disk.is_removable(),
        read_only: disk.is_read_only(),
    });
    select(infos, &system_folder())
}

/// A folder of the system disk: the Windows folder, or `/`.
fn system_folder() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
    } else {
        PathBuf::from("/")
    }
}

/// Keeps the removable, writable disks with an absolute mount point, without
/// the one that holds `system`.
fn select(disks: impl IntoIterator<Item = DiskInfo>, system: &Path) -> Vec<Drive> {
    disks
        .into_iter()
        .filter(|d| {
            d.removable && !d.read_only && d.mount.is_absolute() && !system.starts_with(&d.mount)
        })
        .map(|d| {
            // Linux gives the device instead of a label.
            let label = if d.name.trim().is_empty() || d.name.starts_with("/dev/") {
                d.mount.to_string_lossy().into_owned()
            } else {
                d.name
            };
            Drive {
                mount: d.mount,
                label,
                free_bytes: d.free_bytes,
                total_bytes: d.total_bytes,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const PATHS: [&str; 4] = [r"C:\", r"E:\", r"F:\", r"C:\Windows"];
    #[cfg(not(windows))]
    const PATHS: [&str; 4] = ["/", "/media/ana/RICUCI", "/media/ana/B", "/"];

    fn disk(mount: &str, name: &str) -> DiskInfo {
        DiskInfo {
            mount: mount.into(),
            name: name.into(),
            free_bytes: 10,
            total_bytes: 20,
            removable: true,
            read_only: false,
        }
    }

    #[test]
    fn only_removable_writable_disks_stay() {
        let [system_disk, key, other, system] = PATHS;
        let fixed = DiskInfo {
            removable: false,
            ..disk(other, "Dati")
        };
        let locked = DiskInfo {
            read_only: true,
            ..disk(other, "Bloccata")
        };
        let found = select(
            [
                // The system may run from a key: still never a destination.
                disk(system_disk, "Sistema"),
                fixed,
                locked,
                disk("media", "Relativa"),
                disk("", "Smontata"),
                disk(key, "RICUCI"),
            ],
            Path::new(system),
        );
        assert_eq!(
            found,
            vec![Drive {
                mount: key.into(),
                label: "RICUCI".into(),
                free_bytes: 10,
                total_bytes: 20,
            }]
        );
    }

    #[test]
    fn a_disk_without_a_label_shows_its_mount_point() {
        let [_, key, other, system] = PATHS;
        let found = select([disk(key, ""), disk(other, "/dev/sdb1")], Path::new(system));
        let labels: Vec<&str> = found.iter().map(|d| d.label.as_str()).collect();
        assert_eq!(labels, [key, other]);
    }

    #[test]
    fn the_system_disk_is_never_listed() {
        let system = system_folder();
        assert!(list().iter().all(|d| !system.starts_with(&d.mount)));
    }
}
