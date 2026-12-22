// SPDX-License-Identifier: AGPL-3.0-or-later

//! The appliqué of a closed shape (ADR 0020): its stitches come from
//! `ricuci_stitch::applique`; this module adds the cut shape for a cutting
//! plotter.

use std::fmt::Write as _;

use ricuci_geom::{Path, Seg, Vec2};

use crate::object::{Object, ObjectBody, Shape, StitchSpec};

/// The cut shape of an appliqué object as an SVG document (ADR 0020,
/// point 5): every ring of the object (main shape, then its cut contours)
/// as one path, in millimetres with y down, numbers with 3 decimals, no fill,
/// a hairline stroke, the document sized to the rings with a 1 mm margin.
/// `None` for an object that is not an appliqué, or without any ring.
#[must_use]
pub fn cut_svg(object: &Object) -> Option<String> {
    let ObjectBody::Shape {
        shape,
        stitch: StitchSpec::Applique(_),
        contours,
        ..
    } = &object.body
    else {
        return None;
    };
    let paths: Vec<Path> = std::iter::once(shape)
        .chain(contours.iter().map(|c| &c.shape))
        .filter_map(Shape::to_path)
        .collect();
    let (min, max) = bounds(&paths)?;
    let margin = 1.0;
    let (x0, y0) = (min.x - margin, -max.y - margin);
    let (w, h) = (max.x - min.x + 2.0 * margin, max.y - min.y + 2.0 * margin);
    let mut d = String::new();
    for path in &paths {
        let _ = write!(d, "M{} ", point(path.start));
        for seg in &path.segs {
            match *seg {
                Seg::Line(p) => {
                    let _ = write!(d, "L{} ", point(p));
                }
                Seg::Cubic(a, b, c) => {
                    let _ = write!(d, "C{} {} {} ", point(a), point(b), point(c));
                }
            }
        }
        d.push_str("Z ");
    }
    let d = d.trim_end();
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"{x0} {y0} {w} {h}\">\n<path d=\"{d}\" fill=\"none\" stroke=\"#000000\" stroke-width=\"0.1\"/>\n</svg>\n",
        w = number(w),
        h = number(h),
        x0 = number(x0),
        y0 = number(y0),
    ))
}

/// A point in SVG units: millimetres, y down.
fn point(p: Vec2) -> String {
    format!("{},{}", number(p.x), number(-p.y))
}

/// Three decimals, no trailing zeros, no `-0`.
fn number(v: f64) -> String {
    let text = format!("{:.3}", v);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" || text.is_empty() {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

/// Box of every point and control point of `paths`.
fn bounds(paths: &[Path]) -> Option<(Vec2, Vec2)> {
    let mut points = paths.iter().flat_map(|p| {
        std::iter::once(p.start).chain(p.segs.iter().flat_map(|s| match *s {
            Seg::Line(e) => [e, e, e],
            Seg::Cubic(a, b, c) => [a, b, c],
        }))
    });
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| {
        (
            Vec2::new(lo.x.min(p.x), lo.y.min(p.y)),
            Vec2::new(hi.x.max(p.x), hi.y.max(p.y)),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{Contour, ContourRole, ObjectId};
    use ricuci_stitch::{AppliqueParams, FillParams};

    fn object(stitch: StitchSpec, contours: Vec<Contour>) -> Object {
        Object {
            id: ObjectId(1),
            name: "Appliqué 1".into(),
            thread: None,
            body: ObjectBody::Shape {
                shape: Shape::rect(Vec2::new(0.0, 0.0), Vec2::new(10.0, 5.0)),
                stitch,
                contours,
                knockouts: Vec::new(),
            },
        }
    }

    #[test]
    fn the_cut_shape_is_one_path_in_millimetres_with_y_down() {
        let svg = cut_svg(&object(
            StitchSpec::Applique(AppliqueParams::default()),
            vec![Contour {
                shape: Shape::rect(Vec2::new(2.0, 1.0), Vec2::new(4.0, 3.0)),
                role: ContourRole::Cut,
            }],
        ))
        .unwrap();
        assert!(svg.contains("width=\"12mm\" height=\"7mm\" viewBox=\"-1 -6 12 7\""));
        assert_eq!(svg.matches('Z').count(), 2, "{svg}");
        assert!(svg.contains("M0,0 "), "{svg}");
        assert!(svg.contains("10,-5"), "{svg}");
        assert!(!svg.contains("-0,") && !svg.contains("-0 "), "{svg}");
        assert_eq!(
            svg,
            cut_svg(&object(
                StitchSpec::Applique(AppliqueParams::default()),
                vec![Contour {
                    shape: Shape::rect(Vec2::new(2.0, 1.0), Vec2::new(4.0, 3.0)),
                    role: ContourRole::Cut,
                }],
            ))
            .unwrap()
        );
    }

    #[test]
    fn only_an_applique_has_a_cut_shape() {
        assert_eq!(
            cut_svg(&object(StitchSpec::Fill(FillParams::default()), Vec::new())),
            None
        );
    }
}
