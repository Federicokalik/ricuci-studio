// SPDX-License-Identifier: AGPL-3.0-or-later

//! The thread charts and byte tables against `tests/golden/tables.txt`.
//! Slice K removes the `#[ignore]` when the tables are transcribed.

use crate::charts::{Chart, hus, jef, pec, pec_blank, sew, shv, vip_table};

fn chart_lines(chart: &Chart) -> Vec<String> {
    chart
        .iter()
        .enumerate()
        .map(|(i, slot)| match slot {
            None => format!("{i}\tnull"),
            Some(t) => format!(
                "{i}\tthread\t{:06x}\t={}\t={}\t",
                t.rgb, t.catalog, t.description
            ),
        })
        .collect()
}

/// The lines of one `chart` or `bytes` section of the tables.
fn section(lines: &[String], kind: &str, name: &str) -> Vec<String> {
    let head = format!("{kind}\t{name}\t");
    let start = lines
        .iter()
        .position(|l| l.starts_with(&head))
        .unwrap_or_else(|| panic!("no section {name}"));
    let len: usize = lines[start][head.len()..].parse().expect("section length");
    let rows = if kind == "bytes" {
        len.div_ceil(16)
    } else {
        len
    };
    lines[start + 1..start + 1 + rows].to_vec()
}

fn byte_lines(bytes: &[u8]) -> Vec<String> {
    bytes
        .chunks(16)
        .map(|row| {
            row.iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[test]
#[ignore = "P3 slice K: chart transcription"]
fn charts_match_the_oracle() {
    let lines = super::tables();
    for (name, chart) in [
        ("HUS_THREADS", &hus::HUS_THREADS[..]),
        ("JEF_THREADS", &jef::JEF_THREADS[..]),
        ("PEC_THREADS", &pec::PEC_THREADS[..]),
        ("SEW_THREADS", &sew::SEW_THREADS[..]),
        ("SHV_THREADS", &shv::SHV_THREADS[..]),
    ] {
        assert_eq!(chart_lines(chart), section(&lines, "chart", name), "{name}");
    }
    assert_eq!(
        byte_lines(&pec_blank::PEC_BLANK),
        section(&lines, "bytes", "PEC_BLANK"),
        "PEC_BLANK"
    );
    assert_eq!(
        byte_lines(&vip_table::VIP_COLOR_TABLE),
        section(&lines, "bytes", "VIP_COLOR_TABLE"),
        "VIP_COLOR_TABLE"
    );
}
