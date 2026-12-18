// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tajima and Brother: DST, EXP, PEC, PES: every reader and writer of slice B1 against the golden files
//! of the oracle (ADR 0011). A reader gives the same records, threads, hoop
//! and extents; a writer the same bytes and warning codes, or the same
//! reason when the oracle refuses. Differences kept on purpose are listed in
//! `common::EXCEPTIONS` with their reason. The slice removes each `#[ignore]`
//! as it ports the format.

mod common;

use common::{Corpus, check_read, check_write};
use ricuci_formats::Format;

#[test]
fn read_dst() {
    check_read(&Corpus::public(), Format::Dst);
}

#[test]
fn read_exp() {
    check_read(&Corpus::public(), Format::Exp);
}

#[test]
fn read_pec() {
    check_read(&Corpus::public(), Format::Pec);
}

#[test]
fn read_pes() {
    check_read(&Corpus::public(), Format::Pes);
}

#[test]
fn write_dst() {
    check_write(&Corpus::public(), Format::Dst);
}

#[test]
fn write_exp() {
    check_write(&Corpus::public(), Format::Exp);
}

#[test]
fn write_pec() {
    check_write(&Corpus::public(), Format::Pec);
}

#[test]
fn write_pes() {
    check_write(&Corpus::public(), Format::Pes);
}
