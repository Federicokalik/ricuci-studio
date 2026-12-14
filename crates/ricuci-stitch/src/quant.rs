// SPDX-License-Identifier: AGPL-3.0-or-later
//! Model-to-machine quantisation.
use crate::{Kind, StitchPoint, Vec2};
/// Model point and whether it belongs to a tie.
#[derive(Clone, Copy)]
pub(crate) struct ModelPoint {
    pub point: Vec2,
    pub kind: Kind,
    pub tie: bool,
}
/// Quantise once and remove consecutive duplicate stitches except ties.
pub(crate) fn quantize(points: &[ModelPoint]) -> Vec<StitchPoint> {
    let mut out: Vec<StitchPoint> = Vec::new();
    for p in points {
        let q = StitchPoint::from_mm(p.point, p.kind);
        if !p.tie
            && q.kind == Kind::Stitch
            && out
                .last()
                .is_some_and(|last| last.kind == Kind::Stitch && last.x == q.x && last.y == q.y)
        {
            continue;
        }
        out.push(q);
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_ties() {
        let p = ModelPoint {
            point: Vec2::ZERO,
            kind: Kind::Stitch,
            tie: false,
        };
        let t = ModelPoint { tie: true, ..p };
        assert_eq!(quantize(&[p, p, t]).len(), 2);
    }
}
