// SPDX-License-Identifier: AGPL-3.0-or-later

//! Janome, Singer, Pfaff PCS and Zeng Hsing: JEF, XXX, PCS, ZHS: every reader and writer of slice B3 against the golden files
//! of the oracle (ADR 0011). A reader gives the same records, threads, hoop
//! and extents; a writer the same bytes and warning codes, or the same
//! reason when the oracle refuses. Differences kept on purpose are listed in
//! `common::EXCEPTIONS` with their reason. The slice removes each `#[ignore]`
//! as it ports the format.

mod common;

use common::{Corpus, check_read, check_write};
use ricuci_formats::Format;

#[test]
fn read_jef() {
    check_read(&Corpus::public(), Format::Jef);
}

#[test]
fn read_xxx() {
    check_read(&Corpus::public(), Format::Xxx);
}

#[test]
fn read_pcs() {
    check_read(&Corpus::public(), Format::Pcs);
}

#[test]
fn read_zhs() {
    check_read(&Corpus::public(), Format::Zhs);
}

#[test]
fn write_jef() {
    check_write(&Corpus::public(), Format::Jef);
}

#[test]
fn write_xxx() {
    check_write(&Corpus::public(), Format::Xxx);
}

#[test]
fn write_zhs() {
    check_write(&Corpus::public(), Format::Zhs);
}
