// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/writer-settings.ts
// (MIT, same author), in turn the constants of the pyembroidery writers (MIT,
// see NOTICE).

//! Normalizer settings of each writer: the `MAX_STITCH_DISTANCE`,
//! `MAX_JUMP_DISTANCE`, `FULL_JUMP` and `ROUND` constants of the pyembroidery
//! writers. Distances in 0.1 mm.

use crate::encoder::EncoderSettings;

const fn settings(max: f64, full_jump: bool, round: bool) -> EncoderSettings {
    EncoderSettings {
        max_stitch: max,
        max_jump: max,
        full_jump,
        round,
        explicit_trim: false,
    }
}

/// DST.
pub(crate) const DST: EncoderSettings = settings(121.0, false, true);
/// EXP.
pub(crate) const EXP: EncoderSettings = settings(127.0, true, true);
/// JEF.
pub(crate) const JEF: EncoderSettings = settings(127.0, true, true);
/// PEC.
pub(crate) const PEC: EncoderSettings = settings(2047.0, true, true);
/// PES: the same as PEC.
pub(crate) const PES: EncoderSettings = PEC;
/// VP3: jumps up to 320 mm, stitches up to 25.5 mm, no rounding.
pub(crate) const VP3: EncoderSettings = EncoderSettings {
    max_stitch: 255.0,
    max_jump: 3200.0,
    full_jump: false,
    round: false,
    explicit_trim: false,
};
/// XXX: signed 8-bit deltas with 0x7D–0x7F reserved for control codes.
pub(crate) const XXX: EncoderSettings = settings(124.0, false, true);
/// HUS: signed 8-bit delta streams.
pub(crate) const HUS: EncoderSettings = settings(127.0, true, true);
/// VIP: the same as HUS.
pub(crate) const VIP: EncoderSettings = HUS;
