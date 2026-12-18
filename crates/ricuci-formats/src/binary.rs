// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/binary.ts and
// pyround.ts (MIT, same author).

//! Byte cursor and byte sink with the semantics of the converter
//! (ADR 0011, point 7), plus the JavaScript and Python number rules that
//! reach the bytes.
//!
//! - [`ByteReader`]: past the end every read gives `None` (the converter
//!   gives −1) and moves the cursor only over the bytes that exist.
//! - [`ByteWriter`]: integers are cut like JavaScript `v & 0xff` and `v >> 8`,
//!   that is modulo 2³² in two's complement. Values that may be fractional
//!   go through [`to_int32`] first.

/// JavaScript `ToInt32`: NaN and infinities give 0, otherwise the value is
/// truncated toward zero and wrapped modulo 2³² into the `i32` range.
#[must_use]
pub fn to_int32(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    const TWO_32: f64 = 4_294_967_296.0;
    const TWO_31: f64 = 2_147_483_648.0;
    let m = v.trunc().rem_euclid(TWO_32);
    let wrapped = if m >= TWO_31 { m - TWO_32 } else { m };
    // `wrapped` is an integer in [-2^31, 2^31): the cast is exact.
    wrapped as i32
}

/// JavaScript `Math.round`: halves go up, toward +∞.
#[must_use]
pub fn js_round(v: f64) -> f64 {
    let floor = v.floor();
    if v - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// Python `round()`: halves go to the even neighbour, as in the converter's
/// `pyround`.
#[must_use]
pub fn pyround(v: f64) -> f64 {
    let floor = v.floor();
    let diff = v - floor;
    if diff < 0.5 {
        floor
    } else if diff > 0.5 {
        floor + 1.0
    } else if floor % 2.0 == 0.0 {
        floor
    } else {
        floor + 1.0
    }
}

/// `s` with one ASCII character per character, for the fixed-width text
/// fields of machine headers: printable ASCII stays, accented Latin letters
/// lose the accent, anything else becomes `_`.
///
/// The converter writes these fields as UTF-8 and counts characters, so a
/// non-ASCII label shifts the header and the file no longer reads back.
#[must_use]
pub fn ascii_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ' '..='~' => c,
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'A',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'È' | 'É' | 'Ê' | 'Ë' => 'E',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'O',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
            'ç' => 'c',
            'Ç' => 'C',
            'ñ' => 'n',
            'Ñ' => 'N',
            'ý' | 'ÿ' => 'y',
            'Ý' => 'Y',
            _ => '_',
        })
        .collect()
}

/// Cursor over the bytes of a file.
#[derive(Debug, Clone)]
pub struct ByteReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
    /// A cursor at the start of `data`.
    #[must_use]
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Position of the cursor. It can be past the end.
    #[must_use]
    pub const fn pos(&self) -> usize {
        self.pos
    }

    /// Whether the cursor is at or past the end.
    #[must_use]
    pub const fn eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Bytes left after the cursor.
    #[must_use]
    pub const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Moves the cursor to `pos`, also past the end.
    pub const fn seek(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// Moves the cursor forward by `n`, also past the end.
    pub const fn skip(&mut self, n: usize) {
        self.pos = self.pos.saturating_add(n);
    }

    /// One byte; `None` past the end, without moving.
    pub fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    /// Little-endian `u16`. Like the converter, both bytes are attempted.
    pub fn u16le(&mut self) -> Option<u16> {
        let a = self.u8();
        let b = self.u8();
        Some(u16::from_le_bytes([a?, b?]))
    }

    /// Big-endian `u16`.
    pub fn u16be(&mut self) -> Option<u16> {
        let a = self.u8();
        let b = self.u8();
        Some(u16::from_be_bytes([a?, b?]))
    }

    /// Little-endian `i16`.
    pub fn i16le(&mut self) -> Option<i16> {
        self.u16le().map(|v| v as i16)
    }

    /// Big-endian `i16`.
    pub fn i16be(&mut self) -> Option<i16> {
        self.u16be().map(|v| v as i16)
    }

    /// Little-endian 24-bit unsigned value.
    pub fn u24le(&mut self) -> Option<u32> {
        let a = self.u8();
        let b = self.u8();
        let c = self.u8();
        Some(u32::from_le_bytes([a?, b?, c?, 0]))
    }

    /// Big-endian 24-bit unsigned value.
    pub fn u24be(&mut self) -> Option<u32> {
        let a = self.u8();
        let b = self.u8();
        let c = self.u8();
        Some(u32::from_be_bytes([0, a?, b?, c?]))
    }

    /// Little-endian `u32`, read as two `u16` like the converter.
    pub fn u32le(&mut self) -> Option<u32> {
        let lo = self.u16le();
        let hi = self.u16le();
        Some(u32::from(lo?) | (u32::from(hi?) << 16))
    }

    /// Big-endian `u32`, read as two `u16` like the converter.
    pub fn u32be(&mut self) -> Option<u32> {
        let hi = self.u16be();
        let lo = self.u16be();
        Some((u32::from(hi?) << 16) | u32::from(lo?))
    }

    /// Little-endian `i32`.
    pub fn i32le(&mut self) -> Option<i32> {
        self.u32le().map(|v| v as i32)
    }

    /// Big-endian `i32`.
    pub fn i32be(&mut self) -> Option<i32> {
        self.u32be().map(|v| v as i32)
    }

    /// Up to `n` bytes from the cursor; fewer at the end. The cursor moves by
    /// `n` in any case, like the converter.
    pub fn slice(&mut self, n: usize) -> &'a [u8] {
        let start = self.pos.min(self.data.len());
        let end = self.pos.saturating_add(n).min(self.data.len());
        self.skip(n);
        &self.data[start..end]
    }

    /// `n` bytes as UTF-8; invalid sequences become U+FFFD, like
    /// `TextDecoder`.
    pub fn utf8(&mut self, n: usize) -> String {
        String::from_utf8_lossy(self.slice(n)).into_owned()
    }
}

/// Growable byte sink.
#[derive(Debug, Clone, Default)]
pub struct ByteWriter {
    buf: Vec<u8>,
}

impl ByteWriter {
    /// An empty sink.
    #[must_use]
    pub const fn new() -> Self {
        Self { buf: Vec::new() }
    }

    /// Bytes written so far.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// The written bytes.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Low 8 bits of `v` (JavaScript `v & 0xff`).
    pub fn u8(&mut self, v: i64) {
        self.buf.push(v as u8);
    }

    /// `data` as is.
    pub fn bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// `count` copies of `byte`.
    pub fn fill(&mut self, byte: u8, count: usize) {
        self.buf.resize(self.buf.len() + count, byte);
    }

    /// Low 16 bits of `v`, little-endian.
    pub fn u16le(&mut self, v: i64) {
        self.bytes(&(v as u16).to_le_bytes());
    }

    /// Low 16 bits of `v`, big-endian.
    pub fn u16be(&mut self, v: i64) {
        self.bytes(&(v as u16).to_be_bytes());
    }

    /// Low 24 bits of `v`, little-endian.
    pub fn u24le(&mut self, v: i64) {
        let b = (v as u32).to_le_bytes();
        self.bytes(&b[..3]);
    }

    /// Low 24 bits of `v`, big-endian.
    pub fn u24be(&mut self, v: i64) {
        let b = (v as u32).to_be_bytes();
        self.bytes(&b[1..]);
    }

    /// Low 32 bits of `v`, little-endian.
    pub fn u32le(&mut self, v: i64) {
        self.bytes(&(v as u32).to_le_bytes());
    }

    /// Low 32 bits of `v`, big-endian.
    pub fn u32be(&mut self, v: i64) {
        self.bytes(&(v as u32).to_be_bytes());
    }

    /// One byte per UTF-16 code unit of `s`, low 8 bits (JavaScript
    /// `charCodeAt(i) & 0xff`).
    pub fn ascii(&mut self, s: &str) {
        for unit in s.encode_utf16() {
            self.buf.push(unit as u8);
        }
    }

    /// `s` as UTF-8.
    pub fn utf8(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    /// `v` rounded to `f32` (ties to even, like `DataView.setFloat32`),
    /// little-endian.
    pub fn f32le(&mut self, v: f64) {
        self.bytes(&(v as f32).to_le_bytes());
    }

    /// Overwrites two bytes at `at`, little-endian.
    pub fn patch_u16le(&mut self, at: usize, v: i64) {
        self.patch(at, &(v as u16).to_le_bytes());
    }

    /// Overwrites three bytes at `at`, little-endian.
    pub fn patch_u24le(&mut self, at: usize, v: i64) {
        let b = (v as u32).to_le_bytes();
        self.patch(at, &b[..3]);
    }

    /// Overwrites four bytes at `at`, little-endian.
    pub fn patch_u32le(&mut self, at: usize, v: i64) {
        self.patch(at, &(v as u32).to_le_bytes());
    }

    /// Overwrites four bytes at `at`, big-endian.
    pub fn patch_u32be(&mut self, at: usize, v: i64) {
        self.patch(at, &(v as u32).to_be_bytes());
    }

    fn patch(&mut self, at: usize, data: &[u8]) {
        let end = at.saturating_add(data.len());
        if let Some(slot) = self.buf.get_mut(at..end) {
            slot.copy_from_slice(data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_int32_follows_javascript() {
        assert_eq!(to_int32(0.0), 0);
        assert_eq!(to_int32(-0.0), 0);
        assert_eq!(to_int32(1.9), 1);
        assert_eq!(to_int32(-1.9), -1);
        assert_eq!(to_int32(2_147_483_648.0), -2_147_483_648);
        assert_eq!(to_int32(4_294_967_295.0), -1);
        assert_eq!(to_int32(4_294_967_296.0 + 5.0), 5);
        assert_eq!(to_int32(-4_294_967_297.0), -1);
        assert_eq!(to_int32(f64::NAN), 0);
        assert_eq!(to_int32(f64::INFINITY), 0);
        assert_eq!(to_int32(f64::NEG_INFINITY), 0);
    }

    #[test]
    fn pyround_goes_to_even_on_halves() {
        let cases = [
            (0.5, 0.0),
            (1.5, 2.0),
            (2.5, 2.0),
            (-0.5, 0.0),
            (-1.5, -2.0),
            (-2.5, -2.0),
            (2.4999, 2.0),
            (2.5001, 3.0),
            (-7.0, -7.0),
        ];
        for (v, expected) in cases {
            assert_eq!(pyround(v), expected, "pyround({v})");
        }
    }

    #[test]
    fn ascii_text_keeps_fields_one_byte_per_character() {
        assert_eq!(ascii_text("Ricuci-è"), "Ricuci-e");
        assert_eq!(ascii_text("Città Ò"), "Citta O");
        assert_eq!(ascii_text("a😀\tb"), "a__b");
        assert!(ascii_text("ééééé😀").is_ascii());
    }

    #[test]
    fn js_round_goes_up_on_halves() {
        let cases = [
            (0.5, 1.0),
            (1.5, 2.0),
            (-0.5, 0.0),
            (-1.5, -1.0),
            (2.49, 2.0),
            (-2.51, -3.0),
        ];
        for (v, expected) in cases {
            assert_eq!(js_round(v), expected, "js_round({v})");
        }
    }

    #[test]
    fn reader_gives_none_past_the_end_and_moves_only_over_real_bytes() {
        let mut r = ByteReader::new(&[0x01, 0x02, 0x03]);
        assert_eq!(r.u16le(), Some(0x0201));
        assert_eq!(r.u16le(), None);
        assert_eq!(r.pos(), 3);
        assert!(r.eof());
        assert_eq!(r.u8(), None);
        assert_eq!(r.pos(), 3);
    }

    #[test]
    fn reader_decodes_signed_and_wide_values() {
        let data = [0xff, 0xfe, 0x80, 0x00, 0x00, 0x80, 0x01, 0x02, 0x03, 0x04];
        let mut r = ByteReader::new(&data);
        r.skip(2);
        assert_eq!(r.i16le(), Some(0x0080));
        assert_eq!(r.i16be(), Some(0x0080));
        r.seek(6);
        assert_eq!(r.u32le(), Some(0x0403_0201));
        r.seek(6);
        assert_eq!(r.u32be(), Some(0x0102_0304));
        r.seek(6);
        assert_eq!(r.u24le(), Some(0x03_0201));
        r.seek(6);
        assert_eq!(r.u24be(), Some(0x01_0203));
        r.seek(0);
        assert_eq!(r.i32le(), Some(0x0080_feffu32 as i32));
    }

    #[test]
    fn reader_slices_are_clamped_but_the_cursor_moves_by_n() {
        let mut r = ByteReader::new(b"abc");
        r.skip(1);
        assert_eq!(r.slice(10), b"bc");
        assert_eq!(r.pos(), 11);
        assert_eq!(r.slice(2), b"");
        r.seek(0);
        assert_eq!(r.utf8(3), "abc");
        let mut bad = ByteReader::new(&[0x61, 0xff, 0x62]);
        assert_eq!(bad.utf8(3), "a\u{fffd}b");
    }

    #[test]
    fn writer_cuts_integers_like_javascript() {
        let mut w = ByteWriter::new();
        w.u8(0x1ff);
        w.u8(-1);
        w.u16le(-2);
        w.u16be(0x1_2345);
        w.u24le(0x0102_0304);
        w.u24be(-1);
        w.u32le(-1);
        w.u32be(0x1_0000_0002);
        assert_eq!(
            w.into_bytes(),
            vec![
                0xff, 0xff, 0xfe, 0xff, 0x23, 0x45, 0x04, 0x03, 0x02, 0xff, 0xff, 0xff, 0xff, 0xff,
                0xff, 0xff, 0x00, 0x00, 0x00, 0x02,
            ]
        );
    }

    #[test]
    fn writer_text_float_fill_and_patch() {
        let mut w = ByteWriter::new();
        w.ascii("Aè€");
        w.utf8("è");
        w.f32le(1.0);
        w.fill(0x20, 2);
        w.u32le(0);
        let at = w.len() - 4;
        w.patch_u32le(at, 0x0a0b_0c0d);
        w.patch_u16le(1000, 7); // past the end: ignored
        assert_eq!(
            w.into_bytes(),
            vec![
                0x41, 0xe8, 0xac, 0xc3, 0xa8, 0x00, 0x00, 0x80, 0x3f, 0x20, 0x20, 0x0d, 0x0c, 0x0b,
                0x0a,
            ]
        );
    }

    #[test]
    fn f32_rounds_to_nearest_even() {
        let mut w = ByteWriter::new();
        // 1 + 2^-24 is halfway between two f32 values: ties to even gives 1.
        w.f32le(1.0 + 1.0 / 16_777_216.0);
        assert_eq!(w.into_bytes(), 1.0f32.to_le_bytes().to_vec());
    }
}
