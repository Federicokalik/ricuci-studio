// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/writers/pec-
// graphics.ts (MIT, same author), in turn a port of pyembroidery PecGraphics.py
// (MIT, see NOTICE).

//! PEC thumbnail graphics.
use crate::Record;

pub(crate) fn draw(
    bounds: (f64, f64, f64, f64),
    points: &[Record],
    graphic: &mut [u8],
    buffer: f64,
) {
    let (left, top, right, bottom) = bounds;
    let mut width = right - left;
    let mut height = bottom - top;
    if width == 0.0 {
        width = 1.0;
    }
    if height == 0.0 {
        height = 1.0;
    }
    let scale = ((48.0 - buffer) / width).min((38.0 - buffer) / height);
    let tx = -(right + left) / 2.0 * scale + 24.0;
    let ty = -(bottom + top) / 2.0 * scale + 19.0;
    for p in points {
        let x = (p.x * scale + tx).floor() as i64;
        let y = (p.y * scale + ty).floor() as i64;
        let mut i = y.saturating_mul(6).saturating_add(x / 8);
        if i < 0 {
            i += graphic.len() as i64;
        }
        if let Some(b) = usize::try_from(i).ok().and_then(|i| graphic.get_mut(i)) {
            *b |= 1 << x.rem_euclid(8);
        }
    }
}
