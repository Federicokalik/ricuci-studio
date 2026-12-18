// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every writer against the golden files of the oracle (ADR 0011): same
//! bytes and warning codes for each source and option set, or the same
//! reason when the oracle refuses. One test per format; the slice that ports
//! a writer removes its `#[ignore]`.

mod common;

use common::{Corpus, check_write};
use ricuci_formats::Format;

#[test]
#[ignore = "P3 slice B3: ZHS writer"]
fn zhs() {
    check_write(&Corpus::public(), Format::Zhs);
}

#[test]
#[ignore = "P3 slice B1: DST writer"]
fn dst() {
    check_write(&Corpus::public(), Format::Dst);
}

#[test]
#[ignore = "P3 slice B1: EXP writer"]
fn exp() {
    check_write(&Corpus::public(), Format::Exp);
}

#[test]
#[ignore = "P3 slice B3: JEF writer"]
fn jef() {
    check_write(&Corpus::public(), Format::Jef);
}

#[test]
#[ignore = "P3 slice B1: PEC writer"]
fn pec() {
    check_write(&Corpus::public(), Format::Pec);
}

#[test]
#[ignore = "P3 slice B1: PES writer"]
fn pes() {
    check_write(&Corpus::public(), Format::Pes);
}

#[test]
#[ignore = "P3 slice B2: VP3 writer"]
fn vp3() {
    check_write(&Corpus::public(), Format::Vp3);
}

#[test]
#[ignore = "P3 slice B2: HUS writer"]
fn hus() {
    check_write(&Corpus::public(), Format::Hus);
}

#[test]
#[ignore = "P3 slice B2: VIP writer"]
fn vip() {
    check_write(&Corpus::public(), Format::Vip);
}

#[test]
#[ignore = "P3 slice B3: XXX writer"]
fn xxx() {
    check_write(&Corpus::public(), Format::Xxx);
}
