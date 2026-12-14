// SPDX-License-Identifier: AGPL-3.0-or-later
//! Running stitch generation.
use crate::{
    Kind, Path, RunningParams, StitchError, StitchPoint, Vec2,
    quant::{ModelPoint, quantize},
    ties,
};
use ricuci_geom::{divide_segment, flatten};
/// Generate a complete running-stitch object.
pub(crate) fn generate(
    path: &Path,
    params: &RunningParams,
) -> Result<Vec<StitchPoint>, StitchError> {
    if !path.is_finite() {
        return Err(StitchError::NonFinite);
    }
    for (name, value) in [
        ("pitch", params.pitch),
        ("curve_tolerance", params.curve_tolerance),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(StitchError::InvalidParameter { name });
        }
    }
    if params.passes != 1 && params.passes != 3 {
        return Err(StitchError::InvalidParameter { name: "passes" });
    }
    let mut vertices =
        flatten(path, params.curve_tolerance * 0.1).ok_or(StitchError::EmptyGeometry)?;
    ricuci_geom::reduce_vertices(&mut vertices, params.curve_tolerance);
    let mut points: Vec<Vec2> = vertices
        .iter()
        .filter(|v| v.node)
        .map(|v| v.point)
        .collect();
    if path.closed {
        let (edge, entry) = ties::entry(&points).ok_or(StitchError::EmptyGeometry)?;
        points =
            ricuci_geom::rotate_closed(&points, edge, entry).ok_or(StitchError::EmptyGeometry)?;
    }
    let first = *points.first().ok_or(StitchError::EmptyGeometry)?;
    let direction = points
        .iter()
        .skip(1)
        .find_map(|p| (*p - first).normalized())
        .ok_or(StitchError::EmptyGeometry)?;
    let mut model = vec![ModelPoint {
        point: first,
        kind: Kind::Jump,
        tie: false,
    }];
    if !params.long_tie {
        model.push(ModelPoint {
            point: first,
            kind: Kind::Stitch,
            tie: false,
        });
    }
    model.extend(
        ties::start(first, direction, params.long_tie)
            .into_iter()
            .map(|point| ModelPoint {
                point,
                kind: Kind::Stitch,
                tie: true,
            }),
    );
    for pass in 0..params.passes {
        let mut path_points = points.clone();
        if pass == 1 {
            path_points.reverse();
        }
        for w in path_points.windows(2) {
            for point in divide_segment(w[0], w[1], params.pitch) {
                model.push(ModelPoint {
                    point,
                    kind: Kind::Stitch,
                    tie: false,
                });
            }
        }
    }
    let last = *points.last().ok_or(StitchError::EmptyGeometry)?;
    let end_direction = points
        .iter()
        .rev()
        .skip(1)
        .find_map(|p| (last - *p).normalized())
        .ok_or(StitchError::EmptyGeometry)?;
    model.extend(
        ties::end(last, end_direction, 0.3)
            .into_iter()
            .map(|point| ModelPoint {
                point,
                kind: Kind::Stitch,
                tie: true,
            }),
    );
    Ok(quantize(&model))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deterministic() {
        let p = Path::rect(Vec2::ZERO, Vec2::new(30.0, 20.0));
        assert_eq!(
            generate(&p, &RunningParams::default()),
            generate(&p, &RunningParams::default())
        );
    }
}
