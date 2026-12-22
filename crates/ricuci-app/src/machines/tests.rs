// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::PathBuf;

use super::*;

/// A data folder that does not exist yet, under the temporary folder.
fn temp_folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ricuci-machines-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn machine(id: u64) -> MachineProfile {
    MachineProfile {
        id,
        name: format!("Laboratorio {id}"),
        preset: "brother".into(),
        format: Format::Dst,
        hoops: vec![OwnedHoop {
            width_mm: 130.0,
            height_mm: 180.1,
            name: "130x180".into(),
        }],
        stitches_per_minute: DEFAULT_SPEED,
        destination: PreferredDestination::Folder(r"D:\Ricami\Clienti".into()),
    }
}

fn loaded(dir: &std::path::Path) -> MachineStore {
    let mut store = MachineStore::in_folder(dir);
    store.ensure_loaded();
    store
}

#[test]
fn machines_come_back_after_a_restart() {
    let dir = temp_folder("restart");
    let mut store = loaded(&dir);
    assert!(store.machines().is_empty());
    assert!(!dir.exists(), "reading creates nothing");

    let mut second = machine(2);
    second.destination = PreferredDestination::Usb;
    store.upsert(machine(1)).unwrap();
    store.upsert(second.clone()).unwrap();
    assert_eq!(store.current(), Some(&machine(1)));
    store.set_current(2);
    let text = fs::read_to_string(dir.join("machines.json")).unwrap();
    assert!(text.contains("\"dst\""), "{text}");

    let mut store = loaded(&dir);
    assert_eq!(store.machines(), [machine(1), second.clone()]);
    assert_eq!(store.current(), Some(&second));
    assert_eq!(store.new_id(), 3);

    second.name = "Studio".into();
    store.upsert(second.clone()).unwrap();
    store.remove(1).unwrap();
    store.remove(99).unwrap();
    let mut store = loaded(&dir);
    assert_eq!(store.machines(), [second]);
    store.remove(2).unwrap();
    assert_eq!(store.current(), None);
    assert!(loaded(&dir).machines().is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn saving_before_loading_keeps_the_saved_machines() {
    let dir = temp_folder("lazy");
    loaded(&dir).upsert(machine(1)).unwrap();
    MachineStore::in_folder(&dir).upsert(machine(2)).unwrap();
    assert_eq!(loaded(&dir).machines(), [machine(1), machine(2)]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_field_out_of_range_is_refused() {
    type Change = fn(&mut MachineProfile);
    let cases: [(&str, Change); 13] = [
        ("id", |m| m.id = 0),
        ("id", |m| m.id = u64::MAX),
        ("name", |m| m.name = "  ".into()),
        ("name", |m| m.name = "x".repeat(MAX_NAME_BYTES + 1)),
        ("preset", |m| m.preset = "wifi".into()),
        ("format", |m| m.format = Format::Jef),
        ("hoops", |m| m.hoops[0].width_mm = 0.5),
        ("hoops", |m| m.hoops[0].height_mm = f64::NAN),
        ("hoops", |m| {
            m.hoops[0].name = "x".repeat(MAX_NAME_BYTES + 1)
        }),
        ("hoops", |m| m.hoops = vec![m.hoops[0].clone(); 10_000]),
        ("stitches_per_minute", |m| m.stitches_per_minute = 2001.0),
        ("stitches_per_minute", |m| {
            m.stitches_per_minute = f64::INFINITY
        }),
        ("destination", |m| {
            m.destination = PreferredDestination::Folder("a\0b".into());
        }),
    ];
    let dir = temp_folder("range");
    let mut store = loaded(&dir);
    for (field, change) in cases {
        let mut profile = machine(1);
        change(&mut profile);
        assert_eq!(store.upsert(profile), Err(StoreError::Invalid(field)));
        assert!(store.machines().is_empty());
        assert_eq!(store.current(), None);
    }
    assert!(!dir.exists(), "nothing was saved");
}

#[test]
fn the_store_has_a_limit() {
    let mut store = MachineStore::session((1..=MAX_MACHINES as u64).map(machine).collect());
    assert_eq!(store.upsert(machine(99)), Err(StoreError::TooMany));
    assert_eq!(store.upsert(machine(5)), Ok(()));
}

#[test]
fn only_the_bad_machines_of_a_file_are_dropped() {
    let dir = temp_folder("bad-machines");
    loaded(&dir).upsert(machine(1)).unwrap();
    let path = dir.join("machines.json");
    let good: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let good = &good["machines"][0];
    let with = |key: &str, value: serde_json::Value| {
        let mut machine = good.clone();
        machine[key] = value;
        machine
    };
    let mut list = vec![
        serde_json::json!(7),
        with("id", serde_json::json!(-1)),
        with("id", serde_json::json!(u64::MAX)),
        with("name", serde_json::json!("x".repeat(500))),
        with("format", serde_json::json!("jef")),
        with("format", serde_json::json!("exe")),
        with(
            "hoops",
            serde_json::json!([{"width_mm": 1e9, "height_mm": 1, "name": ""}]),
        ),
        with("stitches_per_minute", serde_json::json!(1)),
        with("destination", serde_json::json!({"kind": "wifi"})),
        good.clone(),
        // The same id again.
        with("name", serde_json::json!("Copia")),
    ];
    list.extend((2..100).map(|id| with("id", serde_json::json!(id))));
    let text = serde_json::json!({"current": 5000, "machines": list}).to_string();
    fs::write(&path, text).unwrap();

    let store = loaded(&dir);
    assert_eq!(store.machines().len(), MAX_MACHINES);
    assert_eq!(store.machines()[0], machine(1));
    assert_eq!(store.current(), Some(&machine(1)));
    assert!(!dir.join("machines.json.bad").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_does_not_read_is_kept_aside() {
    let huge = format!("{{\"machines\":[]}}{}", " ".repeat(MAX_STORE_BYTES));
    for (tag, content) in [
        ("broken", b"{\"machines\": [".as_slice()),
        ("list", b"[]".as_slice()),
        ("deep", "[".repeat(100_000).as_bytes()),
        ("binary", &[0xFF, 0xFE, 0x00]),
        ("huge", huge.as_bytes()),
    ] {
        let dir = temp_folder(tag);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("machines.json"), content).unwrap();
        let mut store = loaded(&dir);
        assert!(store.machines().is_empty(), "{tag}");
        assert!(!dir.join("machines.json").exists(), "{tag}");
        store.upsert(machine(1)).unwrap();
        assert_eq!(fs::read(dir.join("machines.json.bad")).unwrap(), content);
        assert_eq!(loaded(&dir).machines(), [machine(1)], "{tag}");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_store_that_cannot_be_set_aside_is_not_overwritten() {
    let dir = temp_folder("stuck");
    fs::create_dir_all(dir.join("machines.json.bad/user")).unwrap();
    fs::write(dir.join("machines.json"), b"broken").unwrap();
    let mut store = loaded(&dir);
    assert_eq!(store.upsert(machine(1)), Err(StoreError::Write));
    assert!(store.machines().is_empty());
    assert_eq!(fs::read(dir.join("machines.json")).unwrap(), b"broken");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_session_never_touches_the_disk() {
    let mut store = MachineStore::session(vec![machine(1)]);
    store.ensure_loaded();
    store.upsert(machine(2)).unwrap();
    store.remove(1).unwrap();
    assert_eq!(store.current(), Some(&machine(2)));
}
