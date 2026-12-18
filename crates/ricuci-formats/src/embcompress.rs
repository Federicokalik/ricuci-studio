// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/embcompress.ts (MIT, same
// author), in turn a port of pyembroidery EmbCompress.py (MIT, see NOTICE).

//! EmbCompress (Greg-Hus) decompressor, stored-block compressor and signed reinterpretations.
//!
#![allow(dead_code)] // Used by format readers and writers as they are ported.

use crate::ReadError;

/// Largest output of [`expand`]: no real design comes near it.
const MAX_OUTPUT: usize = 64 * 1024 * 1024;

fn corrupt() -> ReadError {
    ReadError::Corrupt {
        what: "EmbCompress stream",
    }
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}
impl Bits<'_> {
    // The oracle pads lookahead with zeroes; the outer loop still ends at input end.
    fn peek(&self, n: usize) -> u32 {
        let mut v = 0;
        for bit in 0..n {
            let p = self.pos.saturating_add(bit);
            v = (v << 1) | u32::from(self.data.get(p / 8).copied().unwrap_or(0) >> (7 - p % 8) & 1);
        }
        v
    }
    fn pop(&mut self, n: usize) -> u32 {
        let v = self.peek(n);
        self.pos = self.pos.saturating_add(n);
        v
    }
    fn variable(&mut self) -> usize {
        let mut n = self.pop(3) as usize;
        if n == 7 {
            for _ in 0..13 {
                if self.pop(1) == 0 {
                    break;
                }
                n += 1;
            }
        }
        n
    }
}
struct Huffman {
    table: Vec<usize>,
    lengths: Vec<usize>,
    width: usize,
    default: usize,
}
impl Huffman {
    fn single(value: usize) -> Self {
        Self {
            table: Vec::new(),
            lengths: Vec::new(),
            width: 0,
            default: value,
        }
    }
    fn build(lengths: Vec<usize>) -> Result<Self, ReadError> {
        let width = lengths.iter().copied().max().unwrap_or(0);
        if width > 16 {
            return Err(corrupt());
        }
        // Lookups index below 2^width only: entries past that (an
        // over-subscribed code, which the converter accepts) are never read,
        // so the table stops there.
        let full = 1usize << width;
        let mut table = Vec::new();
        for bit in 1..=width {
            for (index, &length) in lengths.iter().enumerate() {
                if length == bit && table.len() < full {
                    let size = (1usize << (width - bit)).min(full - table.len());
                    table.resize(table.len() + size, index);
                }
            }
        }
        Ok(Self {
            table,
            lengths,
            width,
            default: 0,
        })
    }
    fn lookup(&self, bits: &mut Bits<'_>) -> Result<usize, ReadError> {
        if self.lengths.is_empty() {
            return Ok(self.default);
        }
        if self.width > 16 {
            return Err(corrupt());
        }
        let idx = (bits.peek(16) >> (16 - self.width)) as usize;
        let value = *self.table.get(idx).ok_or_else(corrupt)?;
        bits.pop(self.lengths[value]);
        Ok(value)
    }
}
fn length_tree(bits: &mut Bits<'_>) -> Result<Huffman, ReadError> {
    let count = bits.pop(5) as usize;
    if count == 0 {
        return Ok(Huffman::single(bits.pop(5) as usize));
    }
    let mut lengths = vec![0; count];
    let mut i = 0;
    while i < count {
        if i == 3 {
            i += bits.pop(2) as usize;
        }
        if i >= count {
            return Err(corrupt());
        }
        lengths[i] = bits.variable();
        i += 1;
    }
    Huffman::build(lengths)
}
fn character_tree(bits: &mut Bits<'_>, lengths_tree: &Huffman) -> Result<Huffman, ReadError> {
    let count = bits.pop(9) as usize;
    if count == 0 {
        return Ok(Huffman::single(bits.pop(9) as usize));
    }
    let mut lengths = vec![0; count];
    let mut i = 0;
    while i < count {
        let n = lengths_tree.lookup(bits)?;
        match n {
            0 => i += 1,
            1 => i += 3 + bits.pop(4) as usize,
            2 => i += 20 + bits.pop(9) as usize,
            _ => {
                lengths[i] = n - 2;
                i += 1;
            }
        }
    }
    Huffman::build(lengths)
}
fn distance_tree(bits: &mut Bits<'_>) -> Result<Huffman, ReadError> {
    let count = bits.pop(5) as usize;
    if count == 0 {
        return Ok(Huffman::single(bits.pop(5) as usize));
    }
    let mut lengths = vec![0; count];
    for n in &mut lengths {
        *n = bits.variable();
    }
    Huffman::build(lengths)
}

/// Expand a stream, including the oracle's possible final token beyond `size`.
/// Invalid trees, back-references and excessive output return an error.
pub(crate) fn expand(data: &[u8], size: Option<usize>) -> Result<Vec<u8>, ReadError> {
    let mut bits = Bits { data, pos: 0 };
    let mut out = Vec::new();
    let mut remaining = 0usize;
    let mut chars = Huffman::single(0);
    let mut distances = Huffman::single(0);
    // Output bound. With a size, the converter stops after the first token
    // past it (at most 256 bytes more). Without one, a token of at least one
    // bit copies at most 256 bytes, so 2048 bytes per input byte. Zero-bit
    // tokens (single-value trees) and absurd sizes stop at MAX_OUTPUT.
    let limit = size
        .map_or_else(
            || data.len().saturating_mul(2048),
            |n| n.saturating_add(256),
        )
        .min(MAX_OUTPUT);
    while bits.pos < data.len().saturating_mul(8) && size.is_none_or(|n| out.len() <= n) {
        if remaining == 0 {
            remaining = bits.pop(16) as usize;
            let lengths = length_tree(&mut bits)?;
            chars = character_tree(&mut bits, &lengths)?;
            distances = distance_tree(&mut bits)?;
            if remaining == 0 {
                remaining = 1;
            }
        }
        remaining -= 1;
        let c = chars.lookup(&mut bits)?;
        if c <= 255 {
            if out.len() >= limit {
                return Err(ReadError::TooLarge);
            }
            out.push(c as u8);
        } else if c == 510 {
            break;
        } else {
            if c > 509 {
                return Err(corrupt());
            }
            let n = c - 253;
            let d = distances.lookup(&mut bits)?;
            if d > 16 {
                return Err(corrupt());
            }
            let back = if d == 0 {
                1
            } else {
                (1usize << (d - 1)) + bits.pop(d - 1) as usize + 1
            };
            if back > out.len() {
                return Err(corrupt());
            }
            if out.len().saturating_add(n) > limit {
                return Err(ReadError::TooLarge);
            }
            for _ in 0..n {
                out.push(out[out.len() - back]);
            }
        }
    }
    Ok(out)
}

/// Encode a stored block; blocks over 65535 bytes are rejected.
pub(crate) fn compress(data: &[u8]) -> Result<Vec<u8>, ReadError> {
    let size = u16::try_from(data.len()).map_err(|_| ReadError::TooLarge)?;
    let mut out = Vec::with_capacity(data.len() + 6);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(&[0x02, 0xa0, 0x01, 0xfe]);
    out.extend_from_slice(data);
    Ok(out)
}
/// Reinterpret the low byte as signed.
pub(crate) const fn signed8(v: u8) -> i8 {
    v as i8
}
/// Reinterpret the low word as signed.
pub(crate) const fn signed16(v: u16) -> i16 {
    v as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stored_roundtrip() {
        for n in [0, 1, 255, 256, 1024] {
            let data: Vec<u8> = (0..n).map(|i| i as u8).collect();
            let packed = compress(&data).unwrap();
            let decoded = expand(&packed, Some(n)).unwrap();
            assert_eq!(&decoded[..n], data);
        }
    }
    #[test]
    fn invalid_and_signed() {
        assert!(compress(&vec![0; 65536]).is_err());
        assert_eq!(signed8(255), -1);
        assert_eq!(signed16(65535), -1);
        for data in [vec![255], vec![0, 0, 0, 0, 0, 0]] {
            let _ = expand(&data, None);
        }
    }
}
