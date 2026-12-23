// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writes and verifies the files on the desktop.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::path::{Component, Path, PathBuf};

use super::names::{check_names, temporary_name};
use super::{Destination, OutFile, SPACE_MARGIN, SendError, drives};

/// Reads a written file back; the tests replace it to simulate a bad disk.
type ReadBack<'a> = &'a dyn Fn(&Path) -> io::Result<Vec<u8>>;

/// Writes `files` in order. `written` receives the name of each file once it
/// is verified, also when a later one fails.
pub(super) fn run(
    files: &[OutFile],
    destination: &Destination,
    replace: bool,
    written: &mut Vec<String>,
) -> Result<(), SendError> {
    check_names(files)?;
    let folder = match destination {
        Destination::Download => return Err(SendError::Unsupported),
        Destination::Folder(folder) => folder,
        Destination::Drive(mount) => {
            let drive = drives::list()
                .into_iter()
                .find(|d| d.mount == *mount)
                .ok_or(SendError::Missing)?;
            check_space(files, drive.free_bytes)?;
            mount
        }
    };
    write_all(files, folder, replace, written, &|path| fs::read(path))
}

/// Refuses files that would leave less than [`SPACE_MARGIN`] on a drive.
fn check_space(files: &[OutFile], free: u64) -> Result<(), SendError> {
    let needed = files.iter().fold(SPACE_MARGIN, |sum, file| {
        sum.saturating_add(file.bytes.len() as u64)
    });
    if needed > free {
        return Err(SendError::NoSpace { needed, free });
    }
    Ok(())
}

fn write_all(
    files: &[OutFile],
    folder: &Path,
    replace: bool,
    written: &mut Vec<String>,
    read_back: ReadBack<'_>,
) -> Result<(), SendError> {
    if !folder.is_dir() {
        return Err(SendError::Missing);
    }
    let mut existing = Vec::new();
    for file in files {
        // Not `exists`: a broken link is there too.
        match fs::symlink_metadata(inside(folder, &file.name)?) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(refused(folder, &file.name)),
            Ok(metadata) if is_leftover(&metadata) => {}
            Ok(_) if !replace => existing.push(file.name.clone()),
            // A folder is never replaced by a file.
            Ok(metadata) if metadata.is_dir() => return Err(refused(folder, &file.name)),
            Ok(_) => {}
        }
    }
    if !existing.is_empty() {
        return Err(SendError::Exists(existing));
    }
    for file in files {
        write_one(file, folder, replace, read_back).map_err(|error| match error {
            // Another program made the file after the check above. `Exists`
            // promises that nothing was written.
            SendError::Exists(_) if !written.is_empty() => SendError::Write(file.name.clone()),
            error => error,
        })?;
        written.push(file.name.clone());
    }
    Ok(())
}

/// An empty file is no design: a send that was cut short left it to keep the
/// name (see [`write_one`]). It is replaced without asking.
fn is_leftover(metadata: &fs::Metadata) -> bool {
    metadata.is_file() && metadata.len() == 0
}

/// Temporary file, `sync_all`, rename, `sync_all` of the file under its final
/// name, read back and compare. An error leaves
/// neither the temporary file nor an unverified file.
fn write_one(
    file: &OutFile,
    folder: &Path,
    replace: bool,
    read_back: ReadBack<'_>,
) -> Result<(), SendError> {
    let path = inside(folder, &file.name)?;
    let temporary = inside(folder, &temporary_name(&file.name))?;
    write_temporary(&temporary, &file.bytes).map_err(|_| refused(folder, &file.name))?;

    // A rename replaces what it finds. Without `replace`, take the name first
    // with an empty file of ours: this fails when the name is in use, so a
    // file that appeared after the check is safe. (A hard link would do it in
    // one step, but the file systems of USB keys have none.)
    let mut placeholder = false;
    if !replace {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => placeholder = true,
            Err(e)
                if e.kind() == ErrorKind::AlreadyExists
                    && fs::symlink_metadata(&path).is_ok_and(|m| is_leftover(&m)) => {}
            Err(e) => {
                let _ = fs::remove_file(&temporary);
                return Err(if e.kind() == ErrorKind::AlreadyExists {
                    SendError::Exists(vec![file.name.clone()])
                } else {
                    refused(folder, &file.name)
                });
            }
        }
    }
    if fs::rename(&temporary, &path).is_err() {
        let _ = fs::remove_file(&temporary);
        if placeholder {
            let _ = fs::remove_file(&path);
        }
        return Err(refused(folder, &file.name));
    }
    // Windows syncs only a file that is open for writing.
    let synced = OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|f| f.sync_all());
    if synced.is_err() {
        let _ = fs::remove_file(&path);
        return Err(refused(folder, &file.name));
    }
    // The new name is in the folder, which has its own cache on Unix. Not
    // every file system can sync a folder: the read below still decides.
    #[cfg(unix)]
    let _ = fs::File::open(folder).and_then(|f| f.sync_all());

    if read_back(&path).is_ok_and(|bytes| bytes == file.bytes) {
        return Ok(());
    }
    let _ = fs::remove_file(&path);
    Err(if folder.is_dir() {
        SendError::Verify(file.name.clone())
    } else {
        SendError::Missing
    })
}

/// Writes a new temporary file down to the disk; removes it on an error.
fn write_temporary(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // `create_new` never follows a link out of the folder.
    let create = || OpenOptions::new().write(true).create_new(true).open(path);
    let mut file = match create() {
        // Left by a send that was cut short: the name is only ours.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            fs::remove_file(path)?;
            create()?
        }
        other => other?,
    };
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// `folder` joined with `name`, only when that adds exactly one plain
/// component.
fn inside(folder: &Path, name: &str) -> Result<PathBuf, SendError> {
    let path = folder.join(name);
    let mut added = path.components();
    let same_folder = folder.components().all(|c| added.next() == Some(c));
    let one_name = matches!(added.next(), Some(Component::Normal(n)) if n == name);
    if same_folder && one_name && added.next().is_none() {
        Ok(path)
    } else {
        Err(SendError::BadName(name.to_owned()))
    }
}

/// The disk refused an operation: the destination went away, or it is there
/// and cannot take the file.
fn refused(folder: &Path, name: &str) -> SendError {
    if folder.is_dir() {
        SendError::Write(name.to_owned())
    } else {
        SendError::Missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ricuci-write-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(name: &str, len: usize) -> OutFile {
        OutFile {
            name: name.into(),
            bytes: vec![7; len],
        }
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn space_counts_the_margin() {
        let files = [file("a", 100), file("b", 50)];
        let needed = SPACE_MARGIN + 150;
        assert_eq!(check_space(&files, needed), Ok(()));
        assert_eq!(
            check_space(&files, needed - 1),
            Err(SendError::NoSpace {
                needed,
                free: needed - 1
            })
        );
    }

    #[test]
    fn a_joined_path_stays_in_the_folder() {
        let folder = std::env::temp_dir();
        assert_eq!(inside(&folder, "a.pes"), Ok(folder.join("a.pes")));
        for name in ["", ".", "..", "../a", "a/b", "/a"] {
            assert_eq!(
                inside(&folder, name),
                Err(SendError::BadName(name.into())),
                "{name}"
            );
        }
    }

    #[test]
    fn a_file_that_reads_back_different_is_removed() {
        for replace in [false, true] {
            let dir = temp_folder(&format!("verify-{replace}"));
            let mut written = Vec::new();
            let result = write_all(
                &[file("a.pes", 9), file("b.pes", 9), file("c.pes", 9)],
                &dir,
                replace,
                &mut written,
                &|path| {
                    let mut bytes = fs::read(path)?;
                    if path.ends_with("b.pes") {
                        bytes[4] ^= 1;
                    }
                    Ok(bytes)
                },
            );
            assert_eq!(result, Err(SendError::Verify("b.pes".into())));
            assert_eq!(written, ["a.pes"]);
            assert_eq!(names_in(&dir), ["a.pes"]);
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_folder_that_disappears_is_missing() {
        let dir = temp_folder("pulled");
        let mut written = Vec::new();
        let result = write_all(
            &[file("a.pes", 9), file("b.pes", 9)],
            &dir,
            false,
            &mut written,
            &|path| {
                let bytes = fs::read(path);
                if path.ends_with("a.pes") {
                    fs::remove_dir_all(&dir)?;
                }
                bytes
            },
        );
        assert_eq!(result, Err(SendError::Missing));
        assert_eq!(written, ["a.pes"]);
    }

    #[test]
    fn an_empty_file_that_appears_after_the_check_is_replaced() {
        let dir = temp_folder("race-empty");
        fs::write(dir.join("a.pes"), b"").unwrap();
        let sent = file("a.pes", 9);
        assert_eq!(write_one(&sent, &dir, false, &|p| fs::read(p)), Ok(()));
        assert_eq!(fs::read(dir.join("a.pes")).unwrap(), sent.bytes);
        assert_eq!(names_in(&dir), ["a.pes"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_appears_after_the_check_is_kept() {
        let dir = temp_folder("race");
        fs::write(dir.join("a.pes"), b"user").unwrap();
        let result = write_one(&file("a.pes", 9), &dir, false, &|p| fs::read(p));
        assert_eq!(result, Err(SendError::Exists(vec!["a.pes".into()])));
        assert_eq!(fs::read(dir.join("a.pes")).unwrap(), b"user");
        assert_eq!(names_in(&dir), ["a.pes"]);

        // The same in the middle of a send: `Exists` would say that nothing
        // was written.
        let late = dir.join("c.pes");
        let mut written = Vec::new();
        let result = write_all(
            &[file("b.pes", 9), file("c.pes", 9)],
            &dir,
            false,
            &mut written,
            &|path| {
                fs::write(&late, b"user")?;
                fs::read(path)
            },
        );
        assert_eq!(result, Err(SendError::Write("c.pes".into())));
        assert_eq!(written, ["b.pes"]);
        assert_eq!(fs::read(&late).unwrap(), b"user");
        assert_eq!(names_in(&dir), ["a.pes", "b.pes", "c.pes"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
