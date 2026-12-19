// SPDX-License-Identifier: AGPL-3.0-or-later

//! Determinism (ADR 0006, ADR 0010): every case gives the same stitches on
//! every run and on every platform. The reference hashes were fixed by the
//! coordinator at the end of the P2; a change in the engine that moves a
//! single stitch changes them. Update them only on purpose, in the same
//! commit as the change, and say why.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::cases::{
    ROTATED_FILL_ANGLE, curve_22, ellipse_30x20, rect_30x20, rect_60x40, rect_rotated_30, region,
};
use common::metrics::fnv1a;
use ricuci_stitch::{
    FillParams, RunningParams, SatinParams, StitchError, StitchPoint, fill, running, satin_line,
};

type Generate = fn() -> Result<Vec<StitchPoint>, StitchError>;

/// Case name, generator and reference hash (FNV-1a 64 of `x`, `y`, kind).
const CASES: [(&str, Generate, u64); 15] = [
    (
        "19",
        || running(&rect_30x20(), &RunningParams::default()),
        0x8581_a71e_2235_21a0,
    ),
    (
        "19b",
        || {
            running(
                &rect_30x20(),
                &RunningParams {
                    pitch: 3.0,
                    ..RunningParams::default()
                },
            )
        },
        0x56eb_051c_70f7_0e82,
    ),
    (
        "22",
        || running(&curve_22(), &RunningParams::default()),
        0x1149_4e39_d0f3_9f88,
    ),
    (
        "20",
        || satin_line(&rect_30x20(), &SatinParams::default()),
        0x61d0_ed28_12a8_3a5a,
    ),
    (
        "20b",
        || {
            satin_line(
                &rect_30x20(),
                &SatinParams {
                    width: 4.0,
                    ..SatinParams::default()
                },
            )
        },
        0x92db_a082_b13f_22a5,
    ),
    (
        "20c",
        || {
            satin_line(
                &rect_30x20(),
                &SatinParams {
                    underlay: false,
                    ..SatinParams::default()
                },
            )
        },
        0x8901_2a5b_891c_aa18,
    ),
    (
        "20d",
        || {
            satin_line(
                &rect_30x20(),
                &SatinParams {
                    density: 6.0,
                    ..SatinParams::default()
                },
            )
        },
        0xb58d_af56_aceb_bf7e,
    ),
    (
        "10",
        || fill(&region(rect_30x20()), &FillParams::default()),
        0xb273_8154_fcae_8b9a,
    ),
    (
        "11",
        || {
            fill(
                &region(rect_30x20()),
                &FillParams {
                    density: 6.0,
                    ..FillParams::default()
                },
            )
        },
        0x4be6_b843_8865_fea6,
    ),
    (
        "12",
        || {
            fill(
                &region(rect_30x20()),
                &FillParams {
                    angle_deg: 90.0,
                    ..FillParams::default()
                },
            )
        },
        // P6: ultima riga a 90° fino al bordo (P2, Resta aperto).
        0xaa4c_c233_088a_3170,
    ),
    (
        "13",
        || {
            fill(
                &region(rect_30x20()),
                &FillParams {
                    underlay: false,
                    ..FillParams::default()
                },
            )
        },
        0xdad9_58ec_ab07_fbb3,
    ),
    (
        "14",
        || {
            fill(
                &region(rect_30x20()),
                &FillParams {
                    pull_comp: 0.4,
                    ..FillParams::default()
                },
            )
        },
        0x993c_e5f4_ddde_6338,
    ),
    (
        "17",
        || {
            fill(
                &region(rect_rotated_30()),
                &FillParams {
                    angle_deg: ROTATED_FILL_ANGLE,
                    ..FillParams::default()
                },
            )
        },
        0x4922_a865_a46d_4bad,
    ),
    (
        "18",
        || fill(&region(rect_60x40()), &FillParams::default()),
        0xd1a7_e5ea_7fef_f8f7,
    ),
    (
        "21",
        || fill(&region(ellipse_30x20()), &FillParams::default()),
        0x9d57_820c_e6e3_53ee,
    ),
];

#[test]
fn two_runs_give_the_same_stitches() {
    for (name, generate, _) in CASES {
        let a = generate().unwrap();
        let b = generate().unwrap();
        assert_eq!(a, b, "case {name}");
        assert_eq!(fnv1a(&a), fnv1a(&b), "case {name}");
    }
}

#[test]
fn hashes_match_the_reference() {
    let mut wrong = Vec::new();
    for (name, generate, expected) in CASES {
        let hash = fnv1a(&generate().unwrap());
        if hash != expected {
            wrong.push(format!(
                "case {name}: 0x{hash:016x}, expected 0x{expected:016x}"
            ));
        }
    }
    assert!(wrong.is_empty(), "hashes changed:\n{}", wrong.join("\n"));
}
