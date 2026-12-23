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
        ("hoops", |m| {
            m.hoops = vec![m.hoops[0].clone(); MAX_HOOPS + 1]
        }),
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
fn only_the_bad_machines_of_a_file_are_left_out() {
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

    let mut store = loaded(&dir);
    assert_eq!(store.machines().len(), MAX_MACHINES);
    assert_eq!(store.machines()[0], machine(1));
    assert_eq!(store.current(), Some(&machine(1)));
    assert!(!dir.join("machines.json.bad").exists());

    // A save keeps every entry: the machines, then the others in their order.
    store.set_current(2);
    let saved = saved_machines(&dir);
    let (read, unread): (Vec<_>, Vec<_>) = list.into_iter().enumerate().partition(|(i, _)| {
        // The good one is the tenth, the next 31 follow its copy.
        *i == 9 || (11..11 + MAX_MACHINES - 1).contains(i)
    });
    let expected: Vec<_> = read.into_iter().chain(unread).map(|(_, m)| m).collect();
    assert_eq!(saved, expected);
    let _ = fs::remove_dir_all(&dir);
}

#[allow(clippy::unwrap_used)]
fn saved_machines(dir: &std::path::Path) -> Vec<serde_json::Value> {
    let text = fs::read_to_string(dir.join("machines.json")).unwrap();
    let store: serde_json::Value = serde_json::from_str(&text).unwrap();
    store["machines"].as_array().unwrap().clone()
}

#[test]
fn a_machine_of_another_version_survives_every_save() {
    let dir = temp_folder("other-version");
    let mut store = loaded(&dir);
    store.upsert(machine(1)).unwrap();
    store.upsert(machine(2)).unwrap();
    let path = dir.join("machines.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let mut future = saved["machines"][0].clone();
    future["id"] = serde_json::json!(7);
    future["preset"] = serde_json::json!("marca-nuova");
    future["laser"] = serde_json::json!({"watt": 0.1, "on": [true, null]});
    let mut hoops = saved["machines"][0].clone();
    hoops["id"] = serde_json::json!(5);
    hoops["hoops"] = serde_json::json!(vec![hoops["hoops"][0].clone(); MAX_HOOPS + 1]);
    let list = saved["machines"].as_array_mut().unwrap();
    list.insert(0, future.clone());
    list.insert(1, hoops.clone());
    fs::write(&path, saved.to_string()).unwrap();

    let mut store = loaded(&dir);
    assert_eq!(store.machines(), [machine(1), machine(2)]);
    assert_eq!(store.new_id(), 8, "the id of an unread machine is taken");
    store.set_current(2);
    assert_eq!(saved_machines(&dir)[2..], [future.clone(), hoops.clone()]);
    store.upsert(machine(8)).unwrap();
    store.remove(1).unwrap();

    let mut store = loaded(&dir);
    assert_eq!(store.machines(), [machine(2), machine(8)]);
    store.remove(2).unwrap();
    store.remove(8).unwrap();
    assert_eq!(saved_machines(&dir), [future, hoops]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unread_machines_that_fit_only_without_spaces_can_be_saved() {
    let dir = temp_folder("compact");
    let mut store = loaded(&dir);
    store.upsert(machine(1)).unwrap();
    store.upsert(machine(2)).unwrap();
    let path = dir.join("machines.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let odd = serde_json::json!({"values": vec![1; 100_000]});
    saved["machines"].as_array_mut().unwrap().push(odd.clone());
    fs::write(&path, saved.to_string()).unwrap();

    let mut store = loaded(&dir);
    store.upsert(machine(3)).unwrap();
    assert_eq!(
        loaded(&dir).machines(),
        [machine(1), machine(2), machine(3)]
    );
    assert_eq!(saved_machines(&dir)[3], odd);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_machine_takes_up_to_the_most_hoops() {
    let mut full = machine(1);
    full.hoops = vec![full.hoops[0].clone(); MAX_HOOPS];
    let mut store = MachineStore::session(Vec::new());
    assert_eq!(store.upsert(full.clone()), Ok(()));
    full.hoops.push(full.hoops[0].clone());
    assert_eq!(store.upsert(full), Err(StoreError::Invalid("hoops")));
}

#[test]
fn a_new_id_is_always_valid() {
    let mut store = MachineStore::session(vec![machine(1), machine(storage::MAX_ID)]);
    assert_eq!(store.new_id(), 2);
    assert_eq!(store.upsert(machine(2)), Ok(()));
    assert_eq!(store.new_id(), 3);
}

#[test]
fn files_kept_aside_do_not_replace_each_other() {
    use std::time::{Duration, SystemTime};

    let dir = temp_folder("many-bad");
    fs::create_dir_all(&dir).unwrap();
    let bad = |n: usize| match n {
        0 => dir.join("machines.json.bad"),
        n => dir.join(format!("machines.json.bad.{n}")),
    };
    for n in 0..10 {
        fs::write(dir.join("machines.json"), format!("broken {n}")).unwrap();
        loaded(&dir);
    }
    for n in 0..10 {
        assert_eq!(fs::read_to_string(bad(n)).unwrap(), format!("broken {n}"));
        // Number 4 is the oldest.
        let age = if n == 4 { 9000 } else { 1000 + n as u64 };
        let file = fs::File::options().write(true).open(bad(n)).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(age))
            .unwrap();
    }
    fs::write(dir.join("machines.json"), "broken 10").unwrap();
    loaded(&dir);
    assert!(!dir.join("machines.json").exists());
    for n in 0..10 {
        let content = if n == 4 { 10 } else { n };
        assert_eq!(
            fs::read_to_string(bad(n)).unwrap(),
            format!("broken {content}")
        );
    }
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
    for n in 1..=9 {
        fs::create_dir_all(dir.join(format!("machines.json.bad.{n}/user"))).unwrap();
    }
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

#[test]
fn unknown_fields_of_a_read_machine_survive_a_save() {
    let dir = temp_folder("extra-fields");
    let mut store = loaded(&dir);
    store.upsert(machine(1)).unwrap();
    store.upsert(machine(2)).unwrap();
    let path = dir.join("machines.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    saved["machines"][0]["laser"] = serde_json::json!({"watt": 0.1, "on": [true, null]});
    saved["machines"][0]["note"] = serde_json::json!("dal 2027");
    fs::write(&path, saved.to_string()).unwrap();

    let mut store = loaded(&dir);
    assert_eq!(
        store.machines(),
        [machine(1), machine(2)],
        "the machine is read"
    );
    let mut renamed = machine(1);
    renamed.name = "Laboratorio grande".into();
    store.upsert(renamed.clone()).unwrap();
    let after = saved_machines(&dir);
    assert_eq!(after[0]["name"], "Laboratorio grande");
    assert_eq!(after[0]["laser"], saved["machines"][0]["laser"]);
    assert_eq!(after[0]["note"], "dal 2027");
    assert!(after[1].get("laser").is_none(), "only on its own machine");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn every_checked_model_makes_a_valid_machine() {
    for model in ricuci_formats::machine_models::MACHINE_MODELS {
        let machine = MachineProfile::from_model(1, model);
        assert!(machine.is_some(), "{}", model.id);
        let machine = machine.unwrap();
        assert_eq!(storage::validate(&machine), Ok(()), "{}", model.id);
        assert_eq!(
            machine.hoops.len(),
            model.single_hoops().count().min(MAX_HOOPS),
            "{}",
            model.id
        );
        let mut store = MachineStore::session(Vec::new());
        assert_eq!(store.upsert(machine), Ok(()), "{}", model.id);
    }
}
