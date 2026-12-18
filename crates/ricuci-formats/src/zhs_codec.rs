// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/zhs-codec.ts (MIT,
// same author).

//! ZHS delta codec; original work of the converter.

/// Decodes the interleaved signed deltas, including the range extension.
pub(crate) fn decode_delta(b1: u8, b2: u8) -> (i32, i32) {
    fn extend(v: u8) -> i32 {
        let n = i32::from(v as i8);
        if n >= 63 {
            n + 1
        } else if n <= -63 {
            n - 1
        } else {
            n
        }
    }
    (
        extend((b1 & 0x55) | (b2 & 0xaa)),
        extend((b2 & 0x55) | (b1 & 0xaa)),
    )
}

pub(crate) fn encode_delta(dx: i32, dy: i32) -> (u8, u8) {
    fn adjust(v: i32) -> u8 {
        (if v >= 64 {
            v - 1
        } else if v <= -64 {
            v + 1
        } else {
            v
        }) as u8
    }
    let (x, y) = (adjust(dx), adjust(dy));
    ((x & 0x55) | (y & 0xaa), (x & 0xaa) | (y & 0x55))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_skips_sixty_three() {
        assert_eq!(decode_delta(0x15, 0x2a), (64, 0));
        assert_eq!(decode_delta(0x41, 0x80), (-64, 0));
    }

    #[test]
    fn every_encodable_axis_round_trips() {
        for x in -129..=128 {
            if x == -63 || x == 63 {
                continue;
            }
            for y in -129..=128 {
                if y == -63 || y == 63 {
                    continue;
                }
                let (a, b) = encode_delta(x, y);
                assert_eq!(decode_delta(a, b), (x, y));
            }
        }
    }
}
