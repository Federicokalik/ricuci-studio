// SPDX-License-Identifier: AGPL-3.0-or-later

//! Husqvarna Viking and Pfaff: HUS, VIP, VP3, SEW, SHV: every reader and writer of slice B2 against the golden files
//! of the oracle (ADR 0011). A reader gives the same records, threads, hoop
//! and extents; a writer the same bytes and warning codes, or the same
//! reason when the oracle refuses. Differences kept on purpose are listed in
//! `common::EXCEPTIONS` with their reason. The slice removes each `#[ignore]`
//! as it ports the format.

mod common;

use common::{Corpus, check_read, check_write};
use ricuci_formats::Format;

#[test]
fn read_hus() {
    check_read(&Corpus::public(), Format::Hus);
}

#[test]
fn read_vip() {
    check_read(&Corpus::public(), Format::Vip);
}

#[test]
fn read_vp3() {
    check_read(&Corpus::public(), Format::Vp3);
}

#[test]
fn read_sew() {
    check_read(&Corpus::public(), Format::Sew);
}

#[test]
fn read_shv() {
    check_read(&Corpus::public(), Format::Shv);
}

#[test]
fn write_hus() {
    check_write(&Corpus::public(), Format::Hus);
}

#[test]
fn write_vip() {
    check_write(&Corpus::public(), Format::Vip);
}

#[test]
fn write_vp3() {
    check_write(&Corpus::public(), Format::Vp3);
}
