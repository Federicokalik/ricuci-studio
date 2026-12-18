// SPDX-License-Identifier: AGPL-3.0-or-later

//! Regression tests for the security review of P3 (ADR 0011, point 9):
//! crafted inputs that made a reader or a writer allocate gigabytes, run in
//! quadratic time or write a file that does not read back. Each one must now
//! end quickly, with a result or a clear error.
//!
//! The time limits are generous (debug build, shared machines): the old code
//! took from tens of seconds to hours on the same inputs, or ran out of
//! memory.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use ricuci_formats::{
    Command, Format, MachineDesign, ReadError, Record, Thread, UnsupportedReason, WriteError,
    WriteOptions, read, write,
};

/// Runs `f` and fails if it takes longer than `limit`.
fn within<T>(what: &str, limit: Duration, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    let took = start.elapsed();
    assert!(took < limit, "{what}: {took:?}, limit {limit:?}");
    out
}

const QUICK: Duration = Duration::from_secs(20);

fn design(records: Vec<Record>) -> MachineDesign {
    MachineDesign {
        records,
        threads: vec![Thread::rgb(0x123456)],
        ..MachineDesign::default()
    }
}

// ---------------------------------------------------------------------------
// EmbCompress streams with single-value trees: every token costs 0 bits.
// ---------------------------------------------------------------------------

struct Bits {
    bytes: Vec<u8>,
    n: usize,
}

impl Bits {
    fn put(&mut self, v: u32, bits: usize) {
        for i in (0..bits).rev() {
            if self.n.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (v >> i) & 1 == 1 {
                self.bytes[self.n / 8] |= 1 << (7 - self.n % 8);
            }
            self.n += 1;
        }
    }

    fn header(&mut self, remaining: u32, ch: u32) {
        self.put(remaining, 16);
        self.put(0, 5);
        self.put(0, 5);
        self.put(0, 9);
        self.put(ch, 9);
        self.put(0, 5);
        self.put(0, 5);
    }
}

/// A tiny stream that expands to at least `n` copies of `lit`.
fn bomb_stream(lit: u8, n: usize) -> Vec<u8> {
    let mut w = Bits {
        bytes: Vec::new(),
        n: 0,
    };
    w.header(1, u32::from(lit));
    for _ in 0..(n / (65535 * 256) + 2) {
        w.header(65535, 509);
    }
    w.bytes.extend_from_slice(&[0, 0]);
    w.bytes
}

#[test]
fn vip_decompression_bomb_is_refused() {
    let count = 60_000_000usize;
    let s = bomb_stream(0x80, count);
    let a = 0x30usize;
    let b = a + s.len();
    let mut d = vec![0u8; a];
    d[0..4].copy_from_slice(&[0x5d, 0xfc, 0x90, 0x01]);
    d[4..8].copy_from_slice(&(count as i32).to_le_bytes());
    d[20..24].copy_from_slice(&(a as i32).to_le_bytes());
    d[24..28].copy_from_slice(&(b as i32).to_le_bytes());
    d[28..32].copy_from_slice(&(b as i32).to_le_bytes());
    d.extend_from_slice(&s);
    let result = within("VIP bomb", QUICK, || read(Format::Vip, &d));
    assert_eq!(result, Err(ReadError::TooLarge));
}

#[test]
fn hus_decompression_bomb_is_refused() {
    let count = 67_000_000usize;
    let streams = [
        bomb_stream(0x80, count),
        bomb_stream(1, count),
        bomb_stream(1, count),
    ];
    let a = 0x2ausize;
    let b = a + streams[0].len();
    let c = b + streams[1].len();
    let mut d = vec![0u8; a];
    d[4..8].copy_from_slice(&(count as i32).to_le_bytes());
    d[20..24].copy_from_slice(&(a as i32).to_le_bytes());
    d[24..28].copy_from_slice(&(b as i32).to_le_bytes());
    d[28..32].copy_from_slice(&(c as i32).to_le_bytes());
    for s in &streams {
        d.extend_from_slice(s);
    }
    let result = within("HUS bomb", QUICK, || read(Format::Hus, &d));
    assert_eq!(result, Err(ReadError::TooLarge));
}

// ---------------------------------------------------------------------------
// Readers that used to run in quadratic time.
// ---------------------------------------------------------------------------

#[test]
fn dst_jump_clipping_and_trims_are_linear() {
    let mut clip = vec![0x20u8; 512];
    for _ in 0..200_000 {
        clip.extend_from_slice(&[0, 0, 0x03]);
        clip.extend_from_slice(&[0, 0, 0x83]);
    }
    let d = within("DST clipping", QUICK, || read(Format::Dst, &clip)).unwrap();
    assert_eq!(d.records.len(), 200_000);

    let mut trims = vec![0x20u8; 512];
    for _ in 0..100_000 {
        trims.extend_from_slice(&[0, 0, 0x03]);
        trims.extend_from_slice(&[0x01, 0, 0x83]);
        trims.extend_from_slice(&[0x01, 0, 0x83]);
        trims.extend_from_slice(&[0x02, 0, 0x83]);
    }
    let d = within("DST trims", QUICK, || read(Format::Dst, &trims)).unwrap();
    assert!(d.records.iter().any(|r| r.command == Command::Trim));
}

#[test]
fn jef_stops_on_empty_slots_are_linear() {
    let n = 200_000usize;
    let mut d = vec![0u8; 116];
    d[0..4].copy_from_slice(&((116 + 4 * n) as u32).to_le_bytes());
    d[24..28].copy_from_slice(&(n as u32).to_le_bytes());
    d.extend(std::iter::repeat_n(0u8, 4 * n));
    for _ in 0..n {
        d.extend_from_slice(&[0x80, 0x01, 0, 0]);
    }
    // Any outcome is fine; the time is the test.
    let _ = within("JEF stops", QUICK, || read(Format::Jef, &d));
}

#[test]
fn pes_duplicate_colours_are_linear() {
    let (t, cc) = (65_535usize, 65_535usize);
    let mut d = Vec::new();
    d.extend_from_slice(b"#PES0060");
    d.extend_from_slice(&[0; 8]);
    d.extend_from_slice(&[0; 5]);
    d.extend_from_slice(&[0; 36]);
    d.push(0);
    d.extend_from_slice(&[0; 30]);
    d.extend_from_slice(&(t as u16).to_le_bytes());
    for _ in 0..t {
        d.extend_from_slice(&[0, 0x12, 0x34, 0x56, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    let off = d.len();
    d[8..12].copy_from_slice(&(off as u32).to_le_bytes());
    d.extend_from_slice(&[0; 48]);
    d.extend_from_slice(&[0, 0]);
    d.extend(std::iter::repeat_n(0u8, 0x1d0));
    d.extend_from_slice(&[0; 16]);
    for _ in 0..cc {
        d.extend_from_slice(&[0xfe, 0xb0, 0, 0, 0]);
    }
    d.extend_from_slice(&[0xff, 0]);
    let result = within("PES duplicate colours", QUICK, || read(Format::Pes, &d));
    assert!(result.is_ok());
}

#[test]
fn pes_v11_huge_palette_string_falls_back() {
    let units = 1_000_000usize;
    let mut d = Vec::new();
    d.extend_from_slice(b"#PES0110");
    d.extend_from_slice(&[0; 8]);
    d.extend_from_slice(&[0; 5]);
    d.extend_from_slice(&[0; 14]);
    d.push(0);
    d.extend_from_slice(&[0; 46]);
    d.push(0);
    d.extend_from_slice(&[0; 34]);
    d.extend_from_slice(&[0; 6]);
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&[0xff, 0xfe, 0xff, 0]);
    d.extend_from_slice(&[0x12, 0x34, 0x56, 0]);
    d.extend_from_slice(&0u32.to_le_bytes());
    d.extend_from_slice(&[0xff, 0xfe, 0xff, 0xff, 0xff, 0xff]);
    d.extend_from_slice(&(units as u32).to_le_bytes());
    for _ in 0..units {
        d.extend_from_slice(&0xd800u16.to_le_bytes());
    }
    d.extend_from_slice(&[0xff, 0xfe, 0xff, 0, 0xff, 0xfe, 0xff, 0]);
    let off = d.len();
    d[8..12].copy_from_slice(&(off as u32).to_le_bytes());
    d.extend_from_slice(&[0; 48]);
    d.push(255);
    d.extend(std::iter::repeat_n(5u8, 256));
    d.extend(std::iter::repeat_n(0u8, 0x1d0 - 255));
    d.extend_from_slice(&[0; 14]);
    d.extend_from_slice(&[0xff, 0]);
    let design = within("PES v11 palette", QUICK, || read(Format::Pes, &d)).unwrap();
    // The palette is refused: threads come from the PEC chart, like the oracle.
    assert!(design.threads.iter().all(|t| t.description.is_some()));
}

// ---------------------------------------------------------------------------
// Writers: huge coordinates, many records, quadratic loops.
// ---------------------------------------------------------------------------

#[test]
fn far_coordinates_are_refused_quickly() {
    for x in [1e7, 1e15, 1e300] {
        for format in [
            Format::Dst,
            Format::Vp3,
            Format::Zhs,
            Format::Xxx,
            Format::Hus,
        ] {
            let d = design(vec![
                Record::new(0.0, 0.0, Command::Stitch),
                Record::new(x, 0.0, Command::Stitch),
            ]);
            let result = within("far stitch", QUICK, || {
                write(format, &d, &WriteOptions::default())
            });
            assert_eq!(
                result.map(|w| w.bytes.len()),
                Err(WriteError::Unsupported(UnsupportedReason::TooLarge)),
                "{format} at x = {x}"
            );
        }
    }
}

#[test]
fn split_moves_stop_at_the_record_limit() {
    // 5 000 alternating jumps of 200 m: within the coordinate limit, but
    // split into steps of 12.1 mm they pass two million records.
    let mut records = vec![Record::new(0.0, 0.0, Command::Stitch)];
    for i in 0..5_000 {
        let x = if i % 2 == 0 { 999_999.0 } else { -999_999.0 };
        records.push(Record::new(x, 0.0, Command::Jump));
    }
    records.push(Record::new(0.0, 0.0, Command::Stitch));
    let result = within("split moves", QUICK, || {
        write(Format::Dst, &design(records), &WriteOptions::default())
    });
    assert_eq!(
        result.map(|w| w.bytes.len()),
        Err(WriteError::Unsupported(UnsupportedReason::TooManyRecords))
    );
}

#[test]
fn zhs_writer_stops_early_on_long_jumps_and_many_trims() {
    let mut records = vec![Record::new(0.0, 0.0, Command::Stitch)];
    for i in 0..200_000 {
        let x = if i % 2 == 0 { 32_767.0 } else { -32_767.0 };
        records.push(Record::new(x, 0.0, Command::Jump));
    }
    records.push(Record::new(0.0, 0.0, Command::Stitch));
    let result = within("ZHS jumps", QUICK, || {
        write(Format::Zhs, &design(records), &WriteOptions::default())
    });
    assert_eq!(
        result.map(|w| w.bytes.len()),
        Err(WriteError::Unsupported(UnsupportedReason::TooManyRecords))
    );

    let mut trims = vec![Record::new(0.0, 0.0, Command::Stitch)];
    trims.extend(std::iter::repeat_n(
        Record::new(0.0, 0.0, Command::Trim),
        200_000,
    ));
    let w = within("ZHS trims", QUICK, || {
        write(Format::Zhs, &design(trims), &WriteOptions::default())
    })
    .unwrap();
    assert!(!w.bytes.is_empty());
}

#[test]
fn many_stops_before_colour_blocks_are_linear() {
    let mut records = vec![Record::new(0.0, 0.0, Command::Stitch)];
    records.extend(std::iter::repeat_n(
        Record::new(0.0, 0.0, Command::Stop),
        100_000,
    ));
    for _ in 0..100_000 {
        records.push(Record::new(0.0, 0.0, Command::ColorChange));
        records.push(Record::new(0.0, 0.0, Command::Stitch));
    }
    let result = within("PEC stops", QUICK, || {
        write(Format::Pec, &design(records), &WriteOptions::default())
    });
    assert!(result.is_ok());
}

// ---------------------------------------------------------------------------
// Texts: a written file must read back.
// ---------------------------------------------------------------------------

#[test]
fn non_ascii_and_long_labels_read_back() {
    let d = design(vec![
        Record::new(0.0, 0.0, Command::Stitch),
        Record::new(12.0, -8.0, Command::Stitch),
    ]);
    for (format, label) in [
        (Format::Pec, "ééééé".to_owned()),
        (Format::Pes, "Città di Roma".to_owned()),
        (Format::Pec, "😀😀😀😀😀".to_owned()),
        (Format::Dst, "x".repeat(600)),
        (Format::Dst, "Ricamo è".to_owned()),
    ] {
        let options = WriteOptions {
            label: Some(label.clone()),
            ..WriteOptions::default()
        };
        let w = write(format, &d, &options).unwrap();
        let back = read(format, &w.bytes).unwrap();
        assert_eq!(back.records, d.records, "{format} label {label:?}");
    }
}

#[test]
fn vp3_thread_names_with_accents_read_back() {
    for name in ["Rose", "Rosé", "Verde ò"] {
        let d = MachineDesign {
            records: vec![
                Record::new(10.0, 20.0, Command::Stitch),
                Record::new(30.0, 40.0, Command::Stitch),
            ],
            threads: vec![Thread {
                description: Some(name.into()),
                ..Thread::rgb(0x123456)
            }],
            ..MachineDesign::default()
        };
        let w = write(Format::Vp3, &d, &WriteOptions::default()).unwrap();
        let back = read(Format::Vp3, &w.bytes).unwrap();
        assert_eq!(back.threads.len(), 1, "{name}");
        assert!(
            back.threads[0]
                .description
                .as_deref()
                .is_some_and(str::is_ascii)
        );
    }
}
