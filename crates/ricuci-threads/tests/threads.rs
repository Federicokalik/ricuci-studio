// SPDX-License-Identifier: AGPL-3.0-or-later

//! Thread catalogues and colour distance (ADR 0026).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;

use ricuci_threads::{
    CATALOGS, CatalogView, ImportError, Lab, MAX_USER_FILE_BYTES, Match, UserCatalog, UserEntry,
    delta_e, equivalents, lab, nearest, parse_csv, parse_gpl,
};

const NOTICE: &str = include_str!("../../../NOTICE");

/// Pairs of the CIEDE2000 test data published by Sharma, Wu and Dalal
/// (2005), with the expected ΔE00 to four decimals.
/// Two CIELAB colours and their expected ΔE00.
type Pair = ((f64, f64, f64), (f64, f64, f64), f64);

const SHARMA: [Pair; 8] = [
    ((50.0, 2.6772, -79.7751), (50.0, 0.0, -82.7485), 2.0425),
    ((50.0, 3.1571, -77.2803), (50.0, 0.0, -82.7485), 2.8615),
    ((50.0, 2.8361, -74.0200), (50.0, 0.0, -82.7485), 3.4412),
    ((50.0, 0.0, 0.0), (50.0, -1.0, 2.0), 2.3669),
    ((50.0, 2.5, 0.0), (73.0, 25.0, -18.0), 27.1492),
    ((50.0, 2.5, 0.0), (61.0, -5.0, 29.0), 22.8977),
    ((50.0, 2.5, 0.0), (56.0, -27.0, -3.0), 31.9030),
    ((50.0, 2.5, 0.0), (58.0, 24.0, 15.0), 19.4535),
];

fn lab_of((l, a, b): (f64, f64, f64)) -> Lab {
    Lab { l, a, b }
}

#[test]
fn ciede2000_matches_the_published_pairs() {
    for (x, y, expected) in SHARMA {
        let d = delta_e(lab_of(x), lab_of(y));
        assert!(
            (d - expected).abs() < 5e-5,
            "{x:?} {y:?}: {d} != {expected}"
        );
        let back = delta_e(lab_of(y), lab_of(x));
        assert!((back - d).abs() < 1e-12, "symmetric");
    }
    assert_eq!(
        delta_e(lab_of((50.0, 10.0, -10.0)), lab_of((50.0, 10.0, -10.0))),
        0.0
    );
}

#[test]
fn srgb_white_and_black_are_the_ends_of_lightness() {
    let white = lab(0x00FF_FFFF);
    assert!(
        (white.l - 100.0).abs() < 0.01 && white.a.abs() < 0.01 && white.b.abs() < 0.01,
        "{white:?}"
    );
    let black = lab(0);
    assert!(
        black.l.abs() < 1e-9 && black.a.abs() < 1e-9 && black.b.abs() < 1e-9,
        "{black:?}"
    );
    let red = lab(0x00FF_0000);
    assert!(
        (red.l - 53.24).abs() < 0.05 && (red.a - 80.09).abs() < 0.1,
        "{red:?}"
    );
}

#[test]
fn the_quality_of_a_match_has_three_steps() {
    assert_eq!(Match::of(0.0), Match::Equal);
    assert_eq!(Match::of(2.99), Match::Equal);
    assert_eq!(Match::of(3.0), Match::Near);
    assert_eq!(Match::of(6.99), Match::Near);
    assert_eq!(Match::of(7.0), Match::Far);
}

#[test]
fn the_nearest_owned_thread_wins_and_ties_keep_the_first() {
    let owned = [0x0000_00FF, 0x00FF_0000, 0x00FE_0000, 0x00FF_0000];
    let (i, d) = nearest(0x00FF_0000, &owned).unwrap();
    assert_eq!(i, 1);
    assert_eq!(d, 0.0);
    assert_eq!(nearest(0x00FF_0000, &[]), None);
}

#[test]
fn equivalents_are_sorted_within_each_catalogue() {
    let one = UserCatalog {
        name: "Il mio cassetto".into(),
        entries: vec![
            UserEntry {
                code: "1".into(),
                name: "Blu".into(),
                rgb: 0x0000_00FF,
            },
            UserEntry {
                code: "2".into(),
                name: "Rosso".into(),
                rgb: 0x00FF_0000,
            },
            UserEntry {
                code: "3".into(),
                name: "Rosso scuro".into(),
                rgb: 0x00C0_0000,
            },
        ],
    };
    let catalogs: [&dyn CatalogView; 1] = [&one];
    let found = equivalents(0x00F0_0000, &catalogs, 2);
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].catalog, found[0].entry), (0, 1));
    assert_eq!((found[1].catalog, found[1].entry), (0, 2));
    assert!(found[0].delta <= found[1].delta);
    assert_eq!(found[0].quality, Match::of(found[0].delta));
    assert_eq!(
        equivalents(0x00F0_0000, &catalogs, 2),
        found,
        "deterministic"
    );
}

#[test]
fn user_catalogues_are_read_as_untrusted_data() {
    let gpl = "GIMP Palette\nName: Il mio cassetto\nColumns: 4\n#\n229  72  45\t1147 Rosso Ricuci\n 18  18  16\tNero\n";
    let catalog = parse_gpl(gpl.as_bytes()).unwrap();
    assert_eq!(catalog.name, "Il mio cassetto");
    assert_eq!(catalog.entries.len(), 2);
    assert_eq!(catalog.entries[0].rgb, 0x00E5_482D);
    assert_eq!(catalog.entries[0].code, "1147");
    assert_eq!(catalog.entries[0].name, "Rosso Ricuci");
    let csv = "code;name;hex\n1147;Rosso Ricuci;#E5482D\n";
    let catalog = parse_csv("Cassetto", csv.as_bytes()).unwrap();
    assert_eq!(catalog.entries[0].rgb, 0x00E5_482D);
    assert_eq!(
        parse_gpl(&vec![b' '; MAX_USER_FILE_BYTES + 1]),
        Err(ImportError::TooLarge)
    );
    assert_eq!(parse_gpl(&[0xFF, 0xFE, 0x00]), Err(ImportError::NotText));
    assert_eq!(
        parse_gpl(b"GIMP Palette\nName: x\n"),
        Err(ImportError::Empty)
    );
    assert!(parse_csv("x", b"code;name;hex\n1;a;#GGGGGG\n").is_err());
}

#[test]
fn the_shipped_catalogues_are_complete_and_cited() {
    assert!(!CATALOGS.is_empty());
    let mut ids = BTreeSet::new();
    for catalog in CATALOGS {
        assert!(ids.insert(catalog.id), "{} twice", catalog.id);
        assert!(!catalog.entries.is_empty(), "{}", catalog.id);
        assert!(!catalog.source.licence.is_empty(), "{}", catalog.id);
        assert!(
            NOTICE.contains(catalog.source.name),
            "{}: source {} not in NOTICE",
            catalog.id,
            catalog.source.name
        );
        for entry in catalog.entries {
            assert!(entry.rgb <= 0x00FF_FFFF, "{}: {entry:?}", catalog.id);
            assert!(
                !entry.code.is_empty() || !entry.name.is_empty(),
                "{}",
                catalog.id
            );
        }
    }
}

#[test]
fn imported_columns_and_long_text_are_bounded() {
    let long = "\u{e9}".repeat(150);
    for separator in [",", ";"] {
        let csv = format!(
            "name{separator}b{separator}code{separator}r{separator}g\n{long}{separator}3{separator}42{separator}1{separator}2\n"
        );
        let result = parse_csv(&long, csv.as_bytes()).unwrap();
        assert_eq!(result.entries[0].rgb, 0x010203);
        assert_eq!(result.entries[0].name.len(), 200);
        assert_eq!(result.name.len(), 200);
    }
    let palette = format!("GIMP Palette\nColumns: odd\nName: {long}\n  1   2 3   123 {long}\n");
    let result = parse_gpl(palette.as_bytes()).unwrap();
    assert_eq!(result.entries[0].code, "123");
    assert_eq!(result.entries[0].name.len(), 200);
}

#[test]
fn large_catalogue_lookup_measurement() {
    let catalogs: Vec<UserCatalog> = (0..50)
        .map(|catalog| UserCatalog {
            name: format!("bench-{catalog}"),
            entries: (0..500)
                .map(|i| UserEntry {
                    code: String::new(),
                    name: String::new(),
                    rgb: ((catalog * 500 + i) * 317) & 0x00ff_ffff,
                })
                .collect(),
        })
        .collect();
    let views: Vec<&dyn CatalogView> = catalogs.iter().map(|c| c as &dyn CatalogView).collect();
    let start = std::time::Instant::now();
    let found = equivalents(0x456789, &views, 1);
    eprintln!("50 x 500 catalogue lookup: {:?}", start.elapsed());
    assert_eq!(found.len(), 50);
}

#[test]
fn nearest_lab_agrees_with_nearest() {
    let owned = [0x0000_00FF, 0x00F0_1010, 0x00F0_1010, 0x0011_2233];
    let labs = owned.map(ricuci_threads::lab);
    for rgb in [0, 0x00FF_0000, 0x0012_3456, 0x00FF_FFFF] {
        assert_eq!(
            ricuci_threads::nearest_lab(ricuci_threads::lab(rgb), &labs),
            nearest(rgb, &owned)
        );
    }
    let (first, _) = ricuci_threads::nearest_lab(labs[2], &labs).unwrap();
    assert_eq!(first, 1, "the first one on a tie");
    assert_eq!(ricuci_threads::nearest_lab(labs[0], &[]), None);
}
