// SPDX-License-Identifier: AGPL-3.0-or-later

//! Safe access to the user's files for the Library scan and opening (security
//! review 1, m2): no links followed, no cloud placeholders downloaded, files
//! read from one handle within a byte cap.

use std::fs::{File, Metadata};
use std::io::Read as _;
use std::path::Path;

/// Windows `FILE_ATTRIBUTE_REPARSE_POINT`.
#[cfg(any(windows, test))]
pub(super) const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
/// Windows cloud placeholder attributes: recalling them would use the network.
#[cfg(any(windows, test))]
pub(super) const CLOUD_PLACEHOLDER_ATTRIBUTES: u32 = 0x0040_0000 | 0x0004_0000 | 0x1000;

/// Whether `attributes` mark a cloud placeholder that must not be read.
#[cfg(any(windows, test))]
#[must_use]
pub(super) fn skips_cloud_attributes(attributes: u32) -> bool {
    attributes & CLOUD_PLACEHOLDER_ATTRIBUTES != 0
}

/// Whether `attributes` mark a reparse point (link or junction).
#[cfg(any(windows, test))]
#[must_use]
pub(super) fn is_reparse_point(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Opens a regular file for reading without following links.
#[cfg(windows)]
pub(super) fn open_regular_nofollow(path: &Path) -> Option<File> {
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let attributes = metadata.file_attributes();
    if skips_cloud_attributes(attributes) || is_reparse_point(attributes) {
        return None;
    }
    Some(file)
}

/// Opens a regular file for reading without following links.
#[cfg(all(unix, not(windows)))]
pub(super) fn open_regular_nofollow(path: &Path) -> Option<File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    const O_NOFOLLOW: i32 = 0x0100;
    // Linux: the value depends on the architecture (as in the `libc`
    // crate): 0x8000 on ARM, AArch64 and PowerPC, 0x20000 on x86, RISC-V,
    // LoongArch, s390x, MIPS and SPARC. Elsewhere no flag: the checks after
    // the open stay.
    #[cfg(all(
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )
    ))]
    const O_NOFOLLOW: i32 = 0x8000;
    #[cfg(all(
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        )
    ))]
    const O_NOFOLLOW: i32 = 0x2_0000;
    #[cfg(all(
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )),
        not(any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )),
        not(any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64"
        ))
    ))]
    const O_NOFOLLOW: i32 = 0;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return None;
    }
    Some(file)
}

/// Opens a regular file for reading without following links (other systems).
#[cfg(not(any(windows, unix)))]
pub(super) fn open_regular_nofollow(path: &Path) -> Option<File> {
    let file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return None;
    }
    Some(file)
}

/// Whether `metadata` describes a file the scan must skip without opening.
#[cfg(windows)]
#[must_use]
pub(super) fn metadata_skipped(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;

    let attributes = metadata.file_attributes();
    skips_cloud_attributes(attributes) || is_reparse_point(attributes)
}

/// Whether `metadata` describes a file the scan must skip without opening.
#[cfg(not(windows))]
#[must_use]
pub(super) fn metadata_skipped(_metadata: &Metadata) -> bool {
    false
}

/// Opens a regular file safely and reads at most `cap` bytes from one handle.
pub(super) fn read_regular_bounded(path: &Path, cap: u64) -> Option<Vec<u8>> {
    // Look at the attributes without opening: a cloud placeholder must not be
    // opened at all, and a link is refused before it can be followed.
    let before = std::fs::symlink_metadata(path).ok()?;
    if !before.is_file() || before.file_type().is_symlink() || metadata_skipped(&before) {
        return None;
    }
    let file = open_regular_nofollow(path)?;
    let metadata = file.metadata().ok()?;
    if metadata_skipped(&metadata) || !metadata.is_file() || metadata.len() > cap {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes).ok()?;
    ((bytes.len() as u64) <= cap).then_some(bytes)
}
