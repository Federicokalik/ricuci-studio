// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tests of the Library module: drawer and imported catalogues saved in a
//! temporary folder, the background scan of a temporary folder (valid, broken
//! and too large files, links not followed), a changed file read again and the
//! user's files left untouched.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ricuci_doc::{BlockKind, BlockPoint, Document, Object, ObjectBody, Thread, Vec2};
use ricuci_formats::Format;
use ricuci_threads::ImportError;

use super::design::THUMB_SIDE;
use super::*;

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
