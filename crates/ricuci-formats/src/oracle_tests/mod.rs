// SPDX-License-Identifier: AGPL-3.0-or-later

//! Unit tests of the internal modules against the oracle (ADR 0011): tables
//! (`tests/golden/tables.txt`) and normalizer output (`tests/golden/normalize/`).
//! The format modules are tested through the public API, in `tests/`.

#[path = "../../tests/common/golden.rs"]
pub(crate) mod golden;

mod base;
mod charts;

use crate::encoder::EncoderSettings;
use crate::{hoops, settings};

/// Lines of `tests/golden/tables.txt`.
pub(crate) fn tables() -> Vec<String> {
    let path = golden::golden_dir().join("tables.txt");
    let text = std::fs::read_to_string(&path).expect("tables.txt");
    text.lines().map(str::to_owned).collect()
}

/// Encoder settings of a format name of the oracle (`dst`, `pec`, …).
pub(crate) fn settings_of(name: &str) -> EncoderSettings {
    match name {
        "dst" => settings::DST,
        "exp" => settings::EXP,
        "jef" => settings::JEF,
        "pec" => settings::PEC,
        "vp3" => settings::VP3,
        "xxx" => settings::XXX,
        "hus" => settings::HUS,
        other => panic!("no settings for `{other}`"),
    }
}

fn settings_line(name: &str, s: &EncoderSettings) -> String {
    let n = |v: f64| {
        if v.is_infinite() {
            "inf".to_owned()
        } else {
            v.to_string()
        }
    };
    format!(
        "settings\t{name}\tmaxStitch={}\tmaxJump={}\tfullJump={}\tround={}\texplicitTrim={}",
        n(s.max_stitch),
        n(s.max_jump),
        s.full_jump,
        s.round,
        s.explicit_trim
    )
}

#[test]
fn settings_match_the_oracle() {
    let lines = tables();
    let mut seen = 0;
    for line in lines.iter().filter(|l| l.starts_with("settings\t")) {
        let name = line.split('\t').nth(1).expect("name");
        assert_eq!(&settings_line(name, &settings_of(name)), line);
        seen += 1;
    }
    assert_eq!(seen, 7);
    assert_eq!(settings::PES, settings::PEC);
    assert_eq!(settings::VIP, settings::HUS);
}

#[test]
fn hoops_match_the_oracle() {
    let lines = tables();
    let mut expected = Vec::new();
    let mut jef = Vec::new();
    for line in &lines {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "hoop" => expected.push(format!("{}\t{}\t{}\t{}", f[1], f[2], f[3], f[4])),
            "jefhoop" => jef.push(format!("{}\t{}\t{}\t{}", f[1], f[2], f[3], f[4])),
            _ => {}
        }
    }
    let actual: Vec<String> = hoops::BRANDS
        .iter()
        .flat_map(|&b| {
            hoops::catalog(b)
                .iter()
                .map(move |h| format!("{}\t{}\t{}\t={}", b.name(), h.width, h.height, h.name))
        })
        .collect();
    assert_eq!(actual, expected);
    let actual_jef: Vec<String> = hoops::JEF_HOOPS
        .iter()
        .enumerate()
        .map(|(code, h)| format!("{code}\t{}\t{}\t={}", h.width, h.height, h.name))
        .collect();
    assert_eq!(actual_jef, jef);
}
