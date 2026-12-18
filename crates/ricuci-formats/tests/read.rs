// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every reader against the golden files of the oracle (ADR 0011): same
//! records, threads, hoop and extents, or an exception with its reason in
//! `common::EXCEPTIONS`. One test per format; the slice that ports a reader
//! removes its `#[ignore]`.

mod common;

use common::{Corpus, check_read};
use ricuci_formats::Format;

#[test]
#[ignore = "P3 slice B2: VIP reader"]
fn vip() {
    check_read(&Corpus::public(), Format::Vip);
}

#[test]
#[ignore = "P3 slice B3: ZHS reader"]
fn zhs() {
    check_read(&Corpus::public(), Format::Zhs);
}

#[test]
#[ignore = "P3 slice B1: DST reader"]
fn dst() {
    check_read(&Corpus::public(), Format::Dst);
}

#[test]
#[ignore = "P3 slice B1: EXP reader"]
fn exp() {
    check_read(&Corpus::public(), Format::Exp);
}

#[test]
#[ignore = "P3 slice B3: JEF reader"]
fn jef() {
    check_read(&Corpus::public(), Format::Jef);
}

#[test]
#[ignore = "P3 slice B1: PEC reader"]
fn pec() {
    check_read(&Corpus::public(), Format::Pec);
}

#[test]
#[ignore = "P3 slice B1: PES reader"]
fn pes() {
    check_read(&Corpus::public(), Format::Pes);
}

#[test]
#[ignore = "P3 slice B2: VP3 reader"]
fn vp3() {
    check_read(&Corpus::public(), Format::Vp3);
}

#[test]
#[ignore = "P3 slice B2: HUS reader"]
fn hus() {
    check_read(&Corpus::public(), Format::Hus);
}

#[test]
#[ignore = "P3 slice B3: XXX reader"]
fn xxx() {
    check_read(&Corpus::public(), Format::Xxx);
}

#[test]
#[ignore = "P3 slice B2: SEW reader"]
fn sew() {
    check_read(&Corpus::public(), Format::Sew);
}

#[test]
#[ignore = "P3 slice B2: SHV reader"]
fn shv() {
    check_read(&Corpus::public(), Format::Shv);
}

#[test]
#[ignore = "P3 slice B3: PCS reader"]
fn pcs() {
    check_read(&Corpus::public(), Format::Pcs);
}
