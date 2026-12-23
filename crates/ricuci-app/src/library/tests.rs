// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the Library module: drawer and imported catalogues saved in a
//! temporary folder, the background scan of a temporary folder (valid, broken
//! and too large files, links not followed), a changed file read again and the
//! user's files left untouched.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ricuci_doc::{BlockKind, BlockPoint, Document, Object, ObjectBody, Thread, Vec2};
use ricuci_formats::Format;
use ricuci_threads::ImportError;

use super::design::{self, THUMB_SIDE};
use super::*;
use crate::machines::{MachineProfile, OwnedHoop, PreferredDestination};

struct Temp {
    path: PathBuf,
}

impl Temp {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("ricuci-library-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn corpus(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ricuci-formats/tests/corpus/ts")
        .join(name);
    std::fs::read(path).unwrap()
}

fn wait_scan(library: &mut Library) {
    let ctx = eframe::egui::Context::default();
    let start = Instant::now();
    while library.is_scanning() {
        library.poll(&ctx);
        if start.elapsed() > Duration::from_secs(20) {
            panic!("scan did not end in time");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    library.poll(&ctx);
}

fn small_native() -> Vec<u8> {
    let mut doc = Document::new();
    let ids = doc.new_ids(1);
    doc.next_id = ids[0].0 + 1;
    doc.objects.push(Object {
        id: ids[0],
        name: "Prova".into(),
        thread: Some(Thread::rgb(0x00E5_482D)),
        body: ObjectBody::StitchBlock {
            points: vec![
                BlockPoint {
                    pos: Vec2::new(0.0, 0.0),
                    kind: BlockKind::Stitch,
                },
                BlockPoint {
                    pos: Vec2::new(6.0, 0.0),
                    kind: BlockKind::Stitch,
                },
                BlockPoint {
                    pos: Vec2::new(6.0, 3.0),
                    kind: BlockKind::Stitch,
                },
            ],
            color_change_at: None,
        },
    });
    ricuci_doc::native::save(
        &doc,
        &ricuci_doc::native::SaveMeta {
            saved_at: "2026-01-01T00:00:00Z".into(),
            app: "test".into(),
        },
    )
    .unwrap()
}

#[cfg(unix)]
fn make_file_link(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn make_file_link(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[cfg(not(any(unix, windows)))]
fn make_file_link(_target: &Path, _link: &Path) -> bool {
    false
}

#[cfg(unix)]
fn make_dir_link(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn make_dir_link(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}

#[cfg(not(any(unix, windows)))]
fn make_dir_link(_target: &Path, _link: &Path) -> bool {
    false
}

// The tests below use only temporary folders: `Library::in_folder` keeps
// `threads.json` and `libreria/` there and never touches the real data folder.

#[test]
fn drawer_and_shopping_list_survive_a_restart() {
    let temp = Temp::new("drawer");
    let data = temp.path.join("data");
    let mut library = Library::in_folder(&data, &[]);
    assert!(library.owned().is_empty());
    assert!(library.owned_colors().is_empty());

    library
        .add_to_drawer("madeira-polyneon", "1147", "Rosa antico", 0x00D8_738D)
        .unwrap();
    library
        .set_quantity("madeira-polyneon", "1147", 0x00D8_738D, 3)
        .unwrap();
    library
        .set_almost_finished("madeira-polyneon", "1147", 0x00D8_738D, true)
        .unwrap();
    library.add_shopping_item("Aghi 75").unwrap();
    assert_eq!(library.owned_colors(), vec![0x00D8_738D]);
    let text = library.shopping_text();
    assert!(text.contains("1147"), "{text}");
    assert!(text.contains("Aghi 75"), "{text}");
    assert_eq!(library.shopping_list().len(), 2);

    drop(library);
    let mut again = Library::in_folder(&data, &[]);
    assert_eq!(again.owned().len(), 1);
    assert_eq!(again.owned()[0].quantity, 3);
    assert!(again.owned()[0].almost_finished);
    assert_eq!(again.shopping_list().len(), 2);
    assert_eq!(again.owned_colors(), vec![0x00D8_738D]);
    assert!(again.shopping_text().contains("Aghi 75"));

    again.remove_shopping_item(0).unwrap();
    assert_eq!(again.shopping_list().len(), 1);
    again
        .set_quantity("madeira-polyneon", "1147", 0x00D8_738D, 0)
        .unwrap();
    assert!(again.owned().is_empty());
    assert!(again.owned_colors().is_empty());
    drop(again);
    let third = Library::in_folder(&data, &[]);
    assert!(third.owned().is_empty());
    assert!(third.shopping_list().is_empty());
}

#[test]
fn an_imported_catalogue_is_saved_searched_and_removed() {
    let temp = Temp::new("catalog");
    let data = temp.path.join("data");
    let mut library = Library::in_folder(&data, &[]);
    let gpl = "GIMP Palette\nName: Prova\nColumns: 3\n#\n229  72  45\t1147 Rosso Ricuci\n 18  18  16\tNero\n";
    let name = library.import_catalog("prova.gpl", gpl.as_bytes()).unwrap();
    assert_eq!(name, "Prova");
    assert_eq!(library.user_catalogs().len(), 1);
    assert_eq!(library.user_catalogs()[0].entries.len(), 2);
    assert_eq!(library.user_catalogs()[0].entries[0].rgb, 0x00E5_482D);

    let csv = "code;name;hex\n10;Blu Porto;#102030\n";
    assert_eq!(
        library.import_catalog("mio.csv", csv.as_bytes()).unwrap(),
        "mio"
    );
    assert_eq!(library.user_catalogs().len(), 2);

    let found = library.search_threads("Rosso Ricuci", ThreadFilter::default(), 10);
    assert!(found.total >= 1);
    assert!(
        found
            .hits
            .iter()
            .any(|hit| hit.catalog == CatalogRef::User(0))
    );

    assert_eq!(
        library.import_catalog("rotto.gpl", &[0xFF, 0xFE]),
        Err(LibraryError::Import(ImportError::NotText))
    );

    drop(library);
    let mut again = Library::in_folder(&data, &[]);
    assert_eq!(again.user_catalogs().len(), 2);
    assert_eq!(again.user_catalogs()[0].name, "Prova");
    again.remove_catalog("Prova").unwrap();
    assert_eq!(again.user_catalogs().len(), 1);
    assert_eq!(again.user_catalogs()[0].name, "mio");
    drop(again);
    let third = Library::in_folder(&data, &[]);
    assert_eq!(third.user_catalogs().len(), 1);
    assert_eq!(third.user_catalogs()[0].name, "mio");
}

#[test]
fn a_corrupt_store_is_set_aside_and_never_overwritten() {
    let temp = Temp::new("corrupt");
    let data = temp.path.join("data");
    let lib_folder = data.join("libreria");
    std::fs::create_dir_all(&lib_folder).unwrap();
    std::fs::write(lib_folder.join("index.json"), b"non un indice").unwrap();
    let _library = Library::in_folder(&data, &[]);
    assert_eq!(
        std::fs::read(lib_folder.join("index.json.bad")).unwrap(),
        b"non un indice"
    );
    assert!(!lib_folder.join("index.json").exists());

    std::fs::write(lib_folder.join("index.json"), b"ancora rotto").unwrap();
    let _second = Library::in_folder(&data, &[]);
    assert_eq!(
        std::fs::read(lib_folder.join("index.json.bad")).unwrap(),
        b"non un indice"
    );
    assert_eq!(
        std::fs::read(lib_folder.join("index.json.bad.1")).unwrap(),
        b"ancora rotto"
    );

    std::fs::write(data.join("threads.json"), b"{rotto").unwrap();
    let mut library = Library::in_folder(&data, &[]);
    assert!(library.owned().is_empty());
    assert_eq!(
        std::fs::read(data.join("threads.json.bad")).unwrap(),
        b"{rotto"
    );
    library
        .add_to_drawer("x", "1", "Filo", 0x00FF_0000)
        .unwrap();
    assert_eq!(
        std::fs::read(data.join("threads.json.bad")).unwrap(),
        b"{rotto",
        "the broken text is never overwritten"
    );
}

#[test]
fn scanning_reads_valid_files_skips_broken_and_leaves_the_users_files_intact() {
    let temp = Temp::new("scan");
    let data = temp.path.join("data");
    let root = temp.path.join("ricami");
    let outside = temp.path.join("fuori");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let lobster = corpus("lobster.pes");
    std::fs::write(root.join("lobster.pes"), &lobster).unwrap();
    std::fs::write(root.join("rotto.pes"), b"questo non e un ricamo").unwrap();
    let native = small_native();
    std::fs::write(root.join("piccolo.ric"), &native).unwrap();
    let big_path = root.join("grande.pes");
    let big = std::fs::File::create(&big_path).unwrap();
    big.set_len(MAX_DESIGN_BYTES + 1).unwrap();
    drop(big);
    // A valid file outside the scan folder, reached only by links.
    std::fs::write(outside.join("nascosto.pes"), &lobster).unwrap();

    let file_link_ok = make_file_link(&outside.join("nascosto.pes"), &root.join("collegato.pes"));
    let dir_link_ok = make_dir_link(&outside, &root.join("cartella-collegata"));
    if !file_link_ok {
        println!("symlinks not permitted on this system: file link test skipped");
    }
    if !dir_link_ok {
        println!("directory symlinks not permitted on this system: folder link test skipped");
    }

    let files = ["lobster.pes", "rotto.pes", "piccolo.ric"];
    let before: Vec<(Vec<u8>, std::time::SystemTime)> = files
        .iter()
        .map(|name| {
            let path = root.join(name);
            (
                std::fs::read(&path).unwrap(),
                std::fs::metadata(&path).unwrap().modified().unwrap(),
            )
        })
        .collect();
    let before_names: std::collections::BTreeSet<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let outside_before = (
        std::fs::read(outside.join("nascosto.pes")).unwrap(),
        std::fs::metadata(outside.join("nascosto.pes"))
            .unwrap()
            .modified()
            .unwrap(),
    );

    let folders = vec![root.to_string_lossy().into_owned()];
    let mut library = Library::in_folder(&data, &folders);
    wait_scan(&mut library);
    let designs = library.designs();
    assert_eq!(
        designs.len(),
        2,
        "{:?}",
        designs.iter().map(|d| &d.name).collect::<Vec<_>>()
    );
    let names: Vec<&str> = designs.iter().map(|d| d.name.as_str()).collect();
    assert!(names.contains(&"lobster"));
    assert!(names.contains(&"piccolo"));
    if file_link_ok {
        assert!(!names.contains(&"collegato"), "a file link was followed");
    }
    if dir_link_ok {
        assert!(!names.contains(&"nascosto"), "a folder link was followed");
    }
    let lobster_entry = designs.iter().find(|d| d.name == "lobster").unwrap();
    assert_eq!(lobster_entry.format, DesignFormat::Machine(Format::Pes));
    assert_eq!(lobster_entry.stitches, 9_302);
    assert!(lobster_entry.size_mm[0] > 0.0 && lobster_entry.size_mm[1] > 0.0);
    assert!(!lobster_entry.colors.is_empty());
    let thumb = lobster_entry.thumbnail.as_ref().unwrap();
    assert_eq!(
        (usize::from(thumb.width), usize::from(thumb.height)),
        (THUMB_SIDE, THUMB_SIDE)
    );
    assert_eq!(thumb.rgba.len(), THUMB_SIDE * THUMB_SIDE * 4);
    assert!(thumb.rgba.chunks(4).any(|pixel| pixel[3] != 0));
    let native_entry = designs.iter().find(|d| d.name == "piccolo").unwrap();
    assert_eq!(native_entry.format, DesignFormat::Native);
    assert!(native_entry.stitches >= 2);

    let lib_folder = data.join("libreria");
    assert!(lib_folder.join("index.json").is_file());
    let thumbs: Vec<_> = std::fs::read_dir(lib_folder.join("thumbs"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(thumbs.len(), 2);
    assert!(
        thumbs
            .iter()
            .all(|e| e.path().extension().is_some_and(|ext| ext == "rgba"))
    );

    // The user's files were only read.
    for (name, (bytes, modified)) in files.iter().zip(before.iter()) {
        let path = root.join(name);
        assert_eq!(&std::fs::read(&path).unwrap(), bytes, "{name} changed");
        assert_eq!(
            &std::fs::metadata(&path).unwrap().modified().unwrap(),
            modified,
            "{name} date changed"
        );
    }
    let after_names: std::collections::BTreeSet<String> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        before_names, after_names,
        "files added to the user's folder"
    );
    assert_eq!(
        (
            std::fs::read(outside.join("nascosto.pes")).unwrap(),
            std::fs::metadata(outside.join("nascosto.pes"))
                .unwrap()
                .modified()
                .unwrap()
        ),
        outside_before
    );

    // A changed file is read again.
    let old_stitches = lobster_entry.stitches;
    let new_bytes = corpus("longjump.pes");
    let mut file = std::fs::File::create(root.join("lobster.pes")).unwrap();
    file.write_all(&new_bytes).unwrap();
    drop(file);
    library.rescan();
    wait_scan(&mut library);
    let changed = library
        .designs()
        .iter()
        .find(|d| d.name == "lobster")
        .unwrap()
        .clone();
    assert_eq!(changed.file_bytes, new_bytes.len() as u64);
    let expected = ricuci_formats::read(Format::Pes, &new_bytes).unwrap();
    let expected_stitches =
        ricuci_doc::stats::stats(&expected, &ricuci_doc::stats::ThreadUse::default()).stitches;
    assert_eq!(changed.stitches, expected_stitches);
    assert_ne!(changed.stitches, old_stitches);
}

#[test]
fn unread_entries_of_the_index_are_kept_when_it_is_written_again() {
    let temp = Temp::new("kept");
    let data = temp.path.join("data");
    let root = temp.path.join("ricami");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("lobster.pes"), corpus("lobster.pes")).unwrap();
    let folders = vec![root.to_string_lossy().into_owned()];
    let mut library = Library::in_folder(&data, &folders);
    wait_scan(&mut library);
    assert_eq!(library.designs().len(), 1);
    drop(library);

    let index_path = data.join("libreria").join("index.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
    value["entries"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"futuro": true, "cosa": "di un'altra versione"}));
    std::fs::write(&index_path, serde_json::to_string(&value).unwrap()).unwrap();

    let mut again = Library::in_folder(&data, &folders);
    wait_scan(&mut again);
    assert_eq!(again.designs().len(), 1);
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
    let entries = saved["entries"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.get("futuro").and_then(serde_json::Value::as_bool) == Some(true)),
        "the unread entry was not written back"
    );
}

fn machine_with_hoop(id: u64, name: &str, width: f64, height: f64) -> MachineProfile {
    MachineProfile {
        id,
        name: name.into(),
        preset: "brother".into(),
        format: Format::Pes,
        hoops: vec![OwnedHoop {
            name: format!("{width}x{height}"),
            width_mm: width,
            height_mm: height,
        }],
        stitches_per_minute: 700.0,
        destination: PreferredDestination::Usb,
    }
}

fn index_entry_json(id: &str, path: Option<&str>) -> serde_json::Value {
    let mut value = serde_json::json!({
        "id": id,
        "name": "disegno",
        "file_name": "disegno.pes",
        "folder": "",
        "format": "pes",
        "size_mm": [10.0, 20.0],
        "stitches": 12,
        "colors": [255],
        "file_bytes": 100,
        "modified": 1,
        "fits_machines": false,
    });
    if let Some(path) = path {
        value["path"] = serde_json::Value::String(path.to_owned());
    }
    value
}

#[test]
fn browser_ids_do_not_restart_and_legacy_ids_are_counted() {
    let a = design::unique_browser_id(b"stessi byte", 1.0, 1);
    let b = design::unique_browser_id(b"stessi byte", 1.0, 2);
    let c = design::unique_browser_id(b"stessi byte", 2.0, 1);
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert!(a.starts_with("b-"));
    assert_eq!(a.len(), 66);
    assert!(a[2..].bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_ne!(design::unique_browser_id(b"altri byte", 1.0, 1), a);

    let entry = DesignEntry {
        id: "b-12".into(),
        name: "x".into(),
        file_name: "x.pes".into(),
        folder: String::new(),
        path: None,
        format: DesignFormat::Machine(Format::Pes),
        size_mm: [1.0, 1.0],
        stitches: 1,
        colors: Vec::new(),
        file_bytes: 1,
        modified: 0,
        fits_machines: false,
        thumbnail: None,
    };
    let kept = vec![
        serde_json::json!({"id": "b-40"}),
        serde_json::json!({"nested": {"id": "b-7"}}),
    ];
    assert_eq!(design::max_legacy_id(&[entry], &kept), 40);

    // No index save before the initial load answered; choices wait and merge.
    assert!(!web_can_save(false, false, false, true));
    assert!(web_can_save(true, false, false, true));
    assert!(!web_can_save(true, false, true, true));
    assert!(!web_can_save(true, true, false, true));
    assert!(!web_can_save(true, false, false, false));
    let loaded = DesignEntry {
        id: "b-load".into(),
        name: "caricato".into(),
        file_name: "caricato.pes".into(),
        folder: String::new(),
        path: None,
        format: DesignFormat::Machine(Format::Pes),
        size_mm: [1.0, 1.0],
        stitches: 1,
        colors: Vec::new(),
        file_bytes: 1,
        modified: 0,
        fits_machines: false,
        thumbnail: None,
    };
    let pending = DesignEntry {
        id: "b-pick".into(),
        name: "scelto".into(),
        ..loaded.clone()
    };
    let duplicate = DesignEntry {
        id: "b-load".into(),
        name: "doppione".into(),
        ..loaded.clone()
    };
    let mut pending_added: PendingAdded = vec![
        ("b-pick".into(), Arc::from(&[1u8][..]), None),
        ("b-load".into(), Arc::from(&[2u8][..]), None),
    ];
    let ids: std::collections::HashSet<String> = ["b-pick", "b-load"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let merged = merge_pending_designs(
        vec![loaded],
        vec![pending.clone(), duplicate],
        &ids,
        &mut pending_added,
    );
    assert_eq!(
        merged
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        ["b-load", "b-pick"]
    );
    assert_eq!(pending_added.len(), 1);
    assert_eq!(pending_added[0].0, "b-pick");
}

#[test]
fn browser_pick_budget_and_byte_cache_are_bounded() {
    assert!(pick_budget_allows(0, 0, 1));
    assert!(pick_budget_allows(MAX_BROWSER_PICK_FILES - 1, 0, 1));
    assert!(!pick_budget_allows(MAX_BROWSER_PICK_FILES, 0, 1));
    assert!(pick_budget_allows(0, MAX_BROWSER_PICK_BYTES - 10, 10));
    assert!(!pick_budget_allows(0, MAX_BROWSER_PICK_BYTES - 10, 11));
    assert!(!pick_budget_allows(0, u64::MAX, 1));
    assert!(!pick_budget_allows(0, 0, MAX_DESIGN_BYTES + 1));

    let mut cache = ByteCache::new(8, 10);
    cache.insert("a".into(), Arc::from(&[1u8; 4][..]));
    cache.insert("b".into(), Arc::from(&[2u8; 4][..]));
    assert!(cache.contains("a") && cache.contains("b"));
    assert_eq!(cache.get("a").unwrap()[0], 1);
    // «a» was used last: inserting «c» evicts «b».
    cache.insert("c".into(), Arc::from(&[3u8; 4][..]));
    assert!(cache.contains("a"));
    assert!(!cache.contains("b"));
    assert!(cache.contains("c"));
    assert_eq!(cache.entries.len(), 2);
    assert!(cache.get("b").is_none());
    cache.remove("a");
    assert!(!cache.contains("a"));

    let mut by_entries = ByteCache::new(1024, 2);
    by_entries.insert("a".into(), Arc::from(&[0u8; 1][..]));
    by_entries.insert("b".into(), Arc::from(&[0u8; 1][..]));
    by_entries.insert("c".into(), Arc::from(&[0u8; 1][..]));
    assert!(!by_entries.contains("a"));
    assert!(by_entries.contains("b") && by_entries.contains("c"));

    let mut skipping = ByteCache::new(3, 5);
    skipping.insert("grande".into(), Arc::from(&[0u8; 4][..]));
    assert!(!skipping.contains("grande"));
}

#[test]
fn links_and_cloud_attributes_are_not_read() {
    let temp = Temp::new("nofollow");
    let file = temp.path.join("buono.pes");
    std::fs::write(&file, b"contenuto").unwrap();
    assert_eq!(
        super::fs::read_regular_bounded(&file, 1024).unwrap(),
        b"contenuto"
    );
    let link = temp.path.join("collegato.pes");
    if make_file_link(&file, &link) {
        assert!(super::fs::open_regular_nofollow(&link).is_none());
        assert!(super::fs::read_regular_bounded(&link, 1024).is_none());
    } else {
        println!("symlinks not permitted on this system: no-follow open test skipped");
    }
    // The cloud placeholder attributes skip the file without reading it.
    assert!(super::fs::skips_cloud_attributes(0x0040_0000));
    assert!(super::fs::skips_cloud_attributes(0x0004_0000));
    assert!(super::fs::skips_cloud_attributes(0x0000_1000));
    assert!(!super::fs::skips_cloud_attributes(0x0000_0080));
    assert!(super::fs::is_reparse_point(0x0000_0400));
    assert!(!super::fs::is_reparse_point(0));
    #[cfg(windows)]
    println!("cloud placeholder attributes cannot be set in the test: predicate tested directly");
}

#[test]
fn scan_limits_mark_the_scan_incomplete() {
    let temp = Temp::new("limits");
    let root = temp.path.join("ricami");
    std::fs::create_dir_all(&root).unwrap();
    let lobster = corpus("lobster.pes");
    for index in 0..5 {
        std::fs::write(root.join(format!("file{index}.pes")), &lobster).unwrap();
    }
    let folders = vec![root.to_string_lossy().into_owned()];
    let counters = super::scan::Counters::new(super::scan::Waker::default());
    let entries = super::scan::scan_with_limits(
        &folders,
        None,
        &counters,
        &super::scan::Limits {
            depth: 8,
            files: 100,
            folders: 100,
            entries_per_folder: 3,
        },
    );
    assert!(counters.truncated.load(Ordering::Relaxed));
    assert_eq!(entries.len(), 3);

    // Too many folders: only the root and one subfolder are visited.
    let dirs = temp.path.join("cartelle");
    for name in ["a", "b", "c"] {
        let sub = dirs.join(name);
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("file.pes"), &lobster).unwrap();
    }
    let counters = super::scan::Counters::new(super::scan::Waker::default());
    let entries = super::scan::scan_with_limits(
        &[dirs.to_string_lossy().into_owned()],
        None,
        &counters,
        &super::scan::Limits {
            depth: 8,
            files: 100,
            folders: 2,
            entries_per_folder: 100,
        },
    );
    assert!(counters.truncated.load(Ordering::Relaxed));
    assert_eq!(entries.len(), 1);

    // Depth limit.
    let deep = temp.path.join("profondo");
    std::fs::create_dir_all(deep.join("a").join("b")).unwrap();
    std::fs::write(deep.join("a").join("b").join("file.pes"), &lobster).unwrap();
    let counters = super::scan::Counters::new(super::scan::Waker::default());
    let entries = super::scan::scan_with_limits(
        &[deep.to_string_lossy().into_owned()],
        None,
        &counters,
        &super::scan::Limits {
            depth: 1,
            files: 100,
            folders: 100,
            entries_per_folder: 100,
        },
    );
    assert!(entries.is_empty());
    let counters = super::scan::Counters::new(super::scan::Waker::default());
    let entries = super::scan::scan_with_limits(
        &[deep.to_string_lossy().into_owned()],
        None,
        &counters,
        &super::scan::Limits {
            depth: 2,
            files: 100,
            folders: 100,
            entries_per_folder: 100,
        },
    );
    assert_eq!(entries.len(), 1);
}

#[test]
fn index_paths_must_stay_under_the_configured_folders() {
    let temp = Temp::new("paths");
    let root = temp.path.join("ricami");
    let sibling = temp.path.join("ricami2");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    let allowed = root.join("buono.pes").to_string_lossy().into_owned();
    let outside = sibling.join("fuori.pes").to_string_lossy().into_owned();
    let mismatch = temp.path.join("altro.pes").to_string_lossy().into_owned();
    let escaping = format!("{}/../fuori.pes", root.to_string_lossy().replace('\\', "/"));
    let index = serde_json::json!({
        "version": 1,
        "entries": [
            index_entry_json(&allowed, Some(&allowed)),
            index_entry_json(&outside, Some(&outside)),
            index_entry_json(&mismatch, Some(&allowed)),
            index_entry_json(&escaping, Some(&escaping)),
            index_entry_json("relativo.pes", None),
        ]
    });
    let folders = vec![root.to_string_lossy().into_owned()];
    let decoded = design::decode_index(&index.to_string(), Some(&folders)).unwrap();
    assert_eq!(decoded.entries.len(), 1);
    assert_eq!(decoded.entries[0].id, allowed);
    assert_eq!(decoded.kept.len(), 4);
    assert!(decoded.entries[0].thumbnail.is_none());

    // Recheck before opening: a tampered path is not read.
    let data = temp.path.join("data");
    let mut library = Library::in_folder(&data, &folders);
    wait_scan(&mut library);
    library.designs = vec![DesignEntry {
        id: outside.clone(),
        name: "fuori".into(),
        file_name: "fuori.pes".into(),
        folder: root.to_string_lossy().into_owned(),
        path: Some(outside.clone()),
        format: DesignFormat::Machine(Format::Pes),
        size_mm: [10.0, 10.0],
        stitches: 1,
        colors: Vec::new(),
        file_bytes: 1,
        modified: 0,
        fits_machines: false,
        thumbnail: None,
    }];
    assert!(library.design_path(&outside).is_none());
    assert!(library.design_bytes(&outside).is_none());
}

#[test]
fn duplicate_index_entries_are_kept_once_and_thumbnails_load_on_first_view() {
    let temp = Temp::new("lazy");
    let data = temp.path.join("data");
    let root = temp.path.join("ricami");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("lobster.pes"), corpus("lobster.pes")).unwrap();
    let folders = vec![root.to_string_lossy().into_owned()];
    let mut library = Library::in_folder(&data, &folders);
    wait_scan(&mut library);
    assert_eq!(library.designs().len(), 1);
    let id = library.designs()[0].id.clone();
    assert!(library.designs()[0].thumbnail.is_some());
    drop(library);

    // At startup the index is read without reading any thumbnail file.
    let mut restarted = Library::in_folder(&data, &folders);
    assert_eq!(restarted.designs().len(), 1);
    assert!(
        restarted.designs()[0].thumbnail.is_none(),
        "the thumbnail must not be read at startup"
    );
    let thumb = restarted.design_thumbnail(&id).unwrap();
    assert_eq!(
        (usize::from(thumb.width), usize::from(thumb.height)),
        (THUMB_SIDE, THUMB_SIDE)
    );
    assert_eq!(thumb.rgba.len(), THUMB_SIDE * THUMB_SIDE * 4);
    wait_scan(&mut restarted);

    // Duplicate ids: only the first entry is valid, the second stays kept.
    let allowed = root.join("a.pes").to_string_lossy().into_owned();
    let index = serde_json::json!({
        "version": 1,
        "entries": [
            index_entry_json(&allowed, Some(&allowed)),
            index_entry_json(&allowed, Some(&allowed)),
            index_entry_json(&allowed, Some(&allowed)),
        ]
    });
    let decoded = design::decode_index(&index.to_string(), Some(&folders)).unwrap();
    assert_eq!(decoded.entries.len(), 1);
    assert_eq!(decoded.kept.len(), 2);
}

#[test]
fn fits_machines_is_computed_in_the_scan_and_saved_in_the_index() {
    let temp = Temp::new("fits");
    let data = temp.path.join("data");
    let root = temp.path.join("ricami");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("lobster.pes"), corpus("lobster.pes")).unwrap();
    let folders = vec![root.to_string_lossy().into_owned()];
    let mut library = Library::in_folder(&data, &folders);
    library.set_machines(&[machine_with_hoop(1, "Grande", 500.0, 500.0)]);
    wait_scan(&mut library);
    let entry = library.designs().first().unwrap();
    assert!(entry.fits_machines);
    assert!(fits_hoop_mm([93.0, 111.0], 130.0, 180.0));
    assert!(fits_hoop_mm([111.0, 93.0], 130.0, 180.0));
    assert!(fits_hoop_mm([111.0, 95.0], 100.0, 130.0));
    assert!(!fits_hoop_mm([111.0, 120.0], 100.0, 130.0));
    assert!(!fits_hoop_mm([120.0, 120.0], 100.0, 130.0));
    let index_path = data.join("libreria").join("index.json");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
    assert_eq!(
        saved["entries"][0]["fits_machines"],
        serde_json::json!(true)
    );

    library.set_machines(&[machine_with_hoop(1, "Piccola", 10.0, 10.0)]);
    wait_scan(&mut library);
    assert!(!library.designs()[0].fits_machines);
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
    assert_eq!(
        saved["entries"][0]["fits_machines"],
        serde_json::json!(false)
    );
}
