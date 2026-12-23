// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machine models of the first start (ADR 0025): the generated table matches
//! `data/machines/models.csv` and every model is usable.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;

use ricuci_formats::machine_models::{MACHINE_MODELS, ModelStatus};

const CSV: &str = include_str!("../../../data/machines/models.csv");

/// The rows of the CSV, without the header: `id, brand, label, format,
/// hoops, status, sources, checked, notes`.
fn rows() -> Vec<Vec<&'static str>> {
    let mut lines = CSV.lines();
    assert_eq!(
        lines.next(),
        Some("id,brand,label,format,hoops,status,sources,checked,notes")
    );
    lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let cells: Vec<_> = l.split(',').collect();
            assert_eq!(cells.len(), 9, "{l}");
            cells
        })
        .collect()
}

#[test]
fn the_table_matches_the_data() {
    let rows = rows();
    assert_eq!(
        MACHINE_MODELS.len(),
        rows.len(),
        "run `cargo xtask machines`"
    );
    for (model, row) in MACHINE_MODELS.iter().zip(&rows) {
        assert_eq!(model.id, row[0]);
        assert_eq!(model.brand, row[1]);
        assert_eq!(model.label, row[2]);
        assert_eq!(model.format.extension(), row[3], "{}", model.id);
        let hoops: Vec<String> = model
            .hoops
            .iter()
            .map(|h| {
                let mark = if model.is_multi_position(h) { "*" } else { "" };
                format!("{mark}{}x{}:{}", h.width / 10, h.height / 10, h.name)
            })
            .collect();
        assert_eq!(hoops.join("|"), row[4], "{}", model.id);
        let status = match row[5] {
            "confirmed" => ModelStatus::Confirmed,
            "one-source" => ModelStatus::OneSource,
            "unverified" => ModelStatus::Unverified,
            other => panic!("{}: status {other}", model.id),
        };
        assert_eq!(model.status, status);
        assert_eq!(model.sources.join(" "), row[6], "{}", model.id);
        assert_eq!(model.checked, row[7]);
    }
}

#[test]
fn every_model_is_usable() {
    let mut ids = BTreeSet::new();
    for model in MACHINE_MODELS {
        assert!(ids.insert(model.id), "{} twice", model.id);
        assert!(model.format.can_write(), "{}", model.id);
        assert!(!model.hoops.is_empty(), "{}", model.id);
        for hoop in model.hoops {
            assert!(hoop.width > 0 && hoop.height > 0, "{}: {hoop:?}", model.id);
            assert!(
                hoop.width % 10 == 0 && hoop.height % 10 == 0,
                "{}: whole mm",
                model.id
            );
        }
        assert!(model.largest_hoop().is_some());
        if model.status != ModelStatus::Unverified {
            assert!(
                !model.sources.is_empty(),
                "{}: a checked model has sources",
                model.id
            );
        }
        let date = model.checked.as_bytes();
        assert!(
            date.len() == 10 && date[4] == b'-' && date[7] == b'-',
            "{}: {}",
            model.id,
            model.checked
        );
    }
}

#[test]
fn the_converter_models_are_all_there() {
    // The models of the converter, checked again (duplicates merged), plus
    // the new ones of 2024–2026.
    assert!(MACHINE_MODELS.len() >= 150, "{}", MACHINE_MODELS.len());
    let brands: BTreeSet<_> = MACHINE_MODELS.iter().map(|m| m.brand).collect();
    for brand in [
        "Baby Lock",
        "Bernina",
        "Brother",
        "Elna",
        "Husqvarna Viking",
        "Janome",
        "Necchi",
        "Pfaff",
        "Singer",
    ] {
        assert!(brands.contains(brand), "{brand}");
    }
}

#[test]
fn multi_position_hoops_are_not_single_fields() {
    let pe800 = MACHINE_MODELS
        .iter()
        .find(|m| m.id == "brother-pe800")
        .expect("PE800");
    let sa445 = pe800
        .hoops
        .iter()
        .find(|h| h.width == 1300 && h.height == 3000)
        .expect("the 5x12 hoop");
    assert!(pe800.is_multi_position(sa445));
    let largest = pe800.largest_hoop().expect("a hoop");
    assert_eq!((largest.width, largest.height), (1300, 1800));
    assert!(pe800.single_hoops().all(|h| !pe800.is_multi_position(h)));
    // Every marked name is a hoop of its model.
    for model in MACHINE_MODELS {
        for name in model.multi_position {
            assert!(
                model.hoops.iter().any(|h| h.name == *name),
                "{}: {name}",
                model.id
            );
        }
    }
}
