// SPDX-License-Identifier: AGPL-3.0-or-later

//! Untrusted input (ADR 0011, point 9): a reader returns a design or an
//! error, never a panic, on
//! - every file of the corpus, of any format;
//! - prefixes of its own files (every length up to 64 bytes, then up to 256
//!   lengths spread over the file);
//! - 200 copies of each of its own files with 1–4 random bytes changed, from
//!   a fixed seed.
//!
//! A panic fails the test. A reader that loops forever stops the run.

mod common;

use ricuci_formats::{Format, read};

/// Random numbers with a fixed seed (xorshift64*), the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Prefix lengths tried on a file of `len` bytes.
fn prefix_lengths(len: usize) -> Vec<usize> {
    let mut out: Vec<usize> = (0..=len.min(64)).collect();
    if len > 64 {
        let steps = 256;
        out.extend((1..=steps).map(|i| 64 + (len - 64) * i / steps));
    }
    out.dedup();
    out
}

fn check(format: Format) {
    let files = common::corpus_files();
    assert!(!files.is_empty(), "no corpus file");
    let mut rng = Rng(0x5249_4355_4349_0003 ^ format as u64);
    let mut own = 0;
    for (_id, file_format, bytes) in &files {
        // Any file, whatever its format.
        let _ = read(format, bytes);
        if *file_format != format {
            continue;
        }
        own += 1;
        for len in prefix_lengths(bytes.len()) {
            let _ = read(format, &bytes[..len]);
        }
        if bytes.is_empty() {
            continue;
        }
        for _ in 0..200 {
            let mut copy = bytes.clone();
            for _ in 0..=rng.below(4) {
                let at = rng.below(copy.len());
                copy[at] = rng.next() as u8;
            }
            let _ = read(format, &copy);
        }
    }
    assert!(own > 0, "no corpus file of format {format}");
}

#[test]
fn dst() {
    check(Format::Dst);
}

#[test]
fn exp() {
    check(Format::Exp);
}

#[test]
fn hus() {
    check(Format::Hus);
}

#[test]
fn jef() {
    check(Format::Jef);
}

#[test]
fn pcs() {
    check(Format::Pcs);
}

#[test]
fn pec() {
    check(Format::Pec);
}

#[test]
fn pes() {
    check(Format::Pes);
}

#[test]
fn sew() {
    check(Format::Sew);
}

#[test]
fn shv() {
    check(Format::Shv);
}

#[test]
fn vip() {
    check(Format::Vip);
}

#[test]
fn vp3() {
    check(Format::Vp3);
}

#[test]
fn xxx() {
    check(Format::Xxx);
}

#[test]
fn zhs() {
    check(Format::Zhs);
}
