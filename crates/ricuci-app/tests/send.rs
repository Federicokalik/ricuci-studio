// SPDX-License-Identifier: AGPL-3.0-or-later

//! Sending to a folder and in the background (ADR 0023, point 7). The disk
//! filter, the space check, a bad read-back and the machine store are tested
//! next to their code, which is private. Only temporary folders are written.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use ricuci_app::send::{Destination, OutFile, SendError, SendEvent, Sender, write_files};

fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-send-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn file(name: &str, bytes: &[u8]) -> OutFile {
    OutFile {
        name: name.into(),
        bytes: bytes.to_vec(),
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn wait(sender: &mut Sender) -> Vec<SendEvent> {
    let start = Instant::now();
    loop {
        let events = sender.poll();
        if !events.is_empty() {
            return events;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no event");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn bad_names_write_nothing() {
    let dir = temp_folder("names");
    let long = "x".repeat(300);
    for name in [
        "", ".", "..", "../a", "a/b", r"a\b", "CON", "nul.pes", "x\u{0}", &long,
    ] {
        assert_eq!(
            write_files(
                &[file("ok.pes", b"ok"), file(name, b"bad")],
                &Destination::Folder(dir.clone()),
                true,
            ),
            Err(SendError::BadName(name.into()))
        );
    }
    assert!(names_in(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_existing_file_is_listed_and_nothing_is_written() {
    let dir = temp_folder("exists");
    let destination = Destination::Folder(dir.clone());
    std::fs::write(dir.join("a.pes"), b"old a").unwrap();
    std::fs::write(dir.join("c.pes"), b"old c").unwrap();
    let files = [
        file("a.pes", b"1"),
        file("b.pes", b"2"),
        file("c.pes", b"3"),
    ];
    assert_eq!(
        write_files(&files, &destination, false),
        Err(SendError::Exists(vec!["a.pes".into(), "c.pes".into()]))
    );
    assert_eq!(names_in(&dir), ["a.pes", "c.pes"]);
    assert_eq!(std::fs::read(dir.join("a.pes")).unwrap(), b"old a");

    assert_eq!(
        write_files(&files, &destination, true).unwrap(),
        ["a.pes", "b.pes", "c.pes"]
    );
    assert_eq!(names_in(&dir), ["a.pes", "b.pes", "c.pes"]);
    for f in &files {
        assert_eq!(std::fs::read(dir.join(&f.name)).unwrap(), f.bytes);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_file_is_replaced_without_asking() {
    let dir = temp_folder("empty");
    let destination = Destination::Folder(dir.clone());
    std::fs::write(dir.join("a.pes"), b"").unwrap();
    std::fs::write(dir.join("b.pes"), b"old b").unwrap();
    let files = [file("a.pes", b"1"), file("b.pes", b"2")];
    // Only the file with something inside is listed.
    assert_eq!(
        write_files(&files, &destination, false),
        Err(SendError::Exists(vec!["b.pes".into()]))
    );
    assert_eq!(std::fs::read(dir.join("a.pes")).unwrap(), b"");

    assert_eq!(
        write_files(&files[..1], &destination, false).unwrap(),
        ["a.pes"]
    );
    assert_eq!(std::fs::read(dir.join("a.pes")).unwrap(), b"1");
    assert_eq!(names_in(&dir), ["a.pes", "b.pes"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_with_the_name_of_a_file_is_never_replaced() {
    let dir = temp_folder("folder-name");
    std::fs::create_dir(dir.join("b.pes")).unwrap();
    assert_eq!(
        write_files(
            &[file("a.pes", b"1"), file("b.pes", b"2")],
            &Destination::Folder(dir.clone()),
            true,
        ),
        Err(SendError::Write("b.pes".into()))
    );
    assert_eq!(names_in(&dir), ["b.pes"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_destination_that_is_not_there() {
    let dir = temp_folder("missing");
    let files = [file("a.pes", b"1")];
    assert_eq!(
        write_files(&files, &Destination::Folder(dir.join("no")), false),
        Err(SendError::Missing)
    );
    // A folder that exists but is not the mount point of a key.
    assert_eq!(
        write_files(&files, &Destination::Drive(dir.clone()), false),
        Err(SendError::Missing)
    );
    assert_eq!(
        write_files(&files, &Destination::Download, false),
        Err(SendError::Unsupported)
    );
    assert!(names_in(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_temporary_file_left_behind_is_replaced() {
    let dir = temp_folder("leftover");
    std::fs::write(dir.join(".a.pes.ricuci-tmp"), b"half").unwrap();
    write_files(
        &[file("a.pes", b"whole")],
        &Destination::Folder(dir.clone()),
        false,
    )
    .unwrap();
    assert_eq!(names_in(&dir), ["a.pes"]);
    assert_eq!(std::fs::read(dir.join("a.pes")).unwrap(), b"whole");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_error_in_the_middle_keeps_the_files_already_verified() {
    let dir = temp_folder("middle");
    // A folder in the way of the temporary file: the write of `b` fails on
    // every system, also where a read-only folder still takes files.
    std::fs::create_dir(dir.join(".b.pes.ricuci-tmp")).unwrap();
    let mut sender = Sender::new();
    sender.start(
        &egui::Context::default(),
        vec![
            file("a.pes", b"1"),
            file("b.pes", b"2"),
            file("c.pes", b"3"),
        ],
        Destination::Folder(dir.clone()),
        false,
    );
    assert_eq!(
        wait(&mut sender),
        [SendEvent::Failed {
            error: SendError::Write("b.pes".into()),
            written: vec!["a.pes".into()],
        }]
    );
    assert_eq!(names_in(&dir), [".b.pes.ricuci-tmp", "a.pes"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_background_send_runs_one_at_a_time() {
    let dir = temp_folder("background");
    let ctx = egui::Context::default();
    let mut sender = Sender::new();
    assert!(!sender.is_busy());
    assert!(sender.poll().is_empty());
    let start = |sender: &mut Sender, name: &str| {
        sender.start(
            &ctx,
            vec![file(name, b"1")],
            Destination::Folder(dir.clone()),
            false,
        );
    };
    start(&mut sender, "a.pes");
    assert!(sender.is_busy());
    start(&mut sender, "ignored.pes");
    let done = |name: &str| {
        [SendEvent::Done {
            names: vec![name.into()],
        }]
    };
    assert_eq!(wait(&mut sender), done("a.pes"));
    assert!(!sender.is_busy());
    start(&mut sender, "b.pes");
    assert_eq!(wait(&mut sender), done("b.pes"));
    assert_eq!(names_in(&dir), ["a.pes", "b.pes"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_files_of_200_kb() {
    let dir = temp_folder("time");
    let bytes: Vec<u8> = (0..200 * 1024u32).map(|i| (i % 251) as u8).collect();
    let files = [file("a.pes", &bytes), file("b.pes", &bytes)];
    let start = Instant::now();
    write_files(&files, &Destination::Folder(dir.clone()), false).unwrap();
    // Printed, not asserted: the target is 100 ms, a busy disk may be slower.
    println!("2 x 200 KB: {:?}", start.elapsed());
    assert_eq!(names_in(&dir), ["a.pes", "b.pes"]);
    let _ = std::fs::remove_dir_all(&dir);
}
