// SPDX-License-Identifier: AGPL-3.0-or-later

//! The normalizer against `tests/golden/normalize/`: for each source and
//! each format setting, the same records, threads and warning codes as the
//! oracle's `normalize()`. Slice A removes the `#[ignore]`.

use super::golden::{Golden, Outcome, files_under, golden_dir};
use super::settings_of;
use crate::encoder::normalize;

fn check(settings_name: &str) {
    let mut failures = Vec::new();
    let mut checked = 0;
    for path in files_under(&golden_dir().join("normalize")) {
        let g = Golden::load(&path);
        let name = g
            .get("settings")
            .and_then(|f| f.first().cloned())
            .unwrap_or_default();
        if name != settings_name {
            continue;
        }
        checked += 1;
        let source = g.value("source");
        let input = Golden::load(&golden_dir().join(g.value("input")));
        assert_eq!(g.outcome(), Outcome::Ok, "{source}: the oracle failed");
        let out = normalize(&input.design(), &settings_of(settings_name));
        let expected = g.design();
        if out.records != expected.records {
            let at = out
                .records
                .iter()
                .zip(&expected.records)
                .position(|(a, e)| a != e)
                .unwrap_or(out.records.len().min(expected.records.len()));
            failures.push(format!(
                "{source}: {} records, oracle {}; first difference at {at}",
                out.records.len(),
                expected.records.len()
            ));
        }
        let strip = |t: &[crate::Thread]| -> Vec<_> {
            t.iter()
                .map(|t| (t.rgb, t.catalog.clone(), t.description.clone()))
                .collect()
        };
        if strip(&out.threads) != strip(&expected.threads) {
            failures.push(format!(
                "{source}: threads {:?}, oracle {:?}",
                out.threads, expected.threads
            ));
        }
        let codes: Vec<&str> = out.warnings.iter().map(|w| w.code.as_str()).collect();
        if codes != g.warnings() {
            failures.push(format!(
                "{source}: warnings {codes:?}, oracle {:?}",
                g.warnings()
            ));
        }
    }
    assert!(checked > 0, "no normalize golden for {settings_name}");
    assert!(
        failures.is_empty(),
        "normalize {settings_name}:\n{}",
        failures.join("\n")
    );
}

#[test]
#[ignore = "P3 slice A: normalizer"]
fn normalize_dst() {
    check("dst");
}

#[test]
#[ignore = "P3 slice A: normalizer"]
fn normalize_exp() {
    check("exp");
}

#[test]
#[ignore = "P3 slice A: normalizer"]
fn normalize_jef() {
    check("jef");
}

#[test]
#[ignore = "P3 slice A: normalizer"]
fn normalize_pec() {
    check("pec");
}

#[test]
#[ignore = "P3 slice A: normalizer"]
fn normalize_vp3() {
    check("vp3");
}

#[test]
#[ignore = "P3 slice A: normalizer"]
fn normalize_xxx() {
    check("xxx");
}

#[test]
#[ignore = "P3 slice A: normalizer"]
fn normalize_hus() {
    check("hus");
}
