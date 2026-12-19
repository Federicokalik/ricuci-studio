// SPDX-License-Identifier: AGPL-3.0-or-later

//! Inputs of the test cases (`spec/DIRETTIVE-MOTORE.md` §8.3), in mm with y
//! up. They reproduce the shapes of the PE-DESIGN samples in `samples/pe11/`.

use ricuci_geom::{Path, Region, Seg, Vec2, sin_cos_deg};

/// Base rectangle, 30 × 20 mm, centred on the origin (samples 10–16, 19, 20).
pub fn rect_30x20() -> Path {
    Path::rect(Vec2::new(-15.0, -10.0), Vec2::new(15.0, 10.0))
}

/// Base rectangle scaled to 200 %: 60 × 40 mm (sample 18).
pub fn rect_60x40() -> Path {
    Path::rect(Vec2::new(-30.0, -20.0), Vec2::new(30.0, 20.0))
}

/// Base rectangle rotated by 30° counter-clockwise about its centre (sample
/// 17). Its fill angle is 45° + 30° = 75°.
pub fn rect_rotated_30() -> Path {
    let (sin, cos) = sin_cos_deg(30.0);
    rect_30x20().map(|p| p.rotated(sin, cos))
}

/// Fill angle of sample 17: the rows rotate with the object.
pub const ROTATED_FILL_ANGLE: f64 = 75.0;

/// Ellipse 30 × 20 mm centred on the origin (sample 21).
pub fn ellipse_30x20() -> Path {
    Path::ellipse(Vec2::ZERO, 15.0, 10.0)
}

/// Area of the ellipse 30 × 20, mm².
pub const ELLIPSE_AREA: f64 = std::f64::consts::PI * 15.0 * 10.0;

/// Open curve with 4 nodes, about 24 × 13 mm (sample 22).
///
/// Three cubic Bézier curves fitted by least squares to the public stitch
/// points of sample 22 (largest distance 0.14 mm), with horizontal tangents
/// at the two inner nodes.
pub fn curve_22() -> Path {
    Path {
        start: Vec2::new(1.9, -11.0),
        segs: vec![
            Seg::Cubic(
                Vec2::new(-2.22, -6.81),
                Vec2::new(0.92, 0.0),
                Vec2::new(6.2, 0.0),
            ),
            Seg::Cubic(
                Vec2::new(14.05, 0.0),
                Vec2::new(10.32, -12.9),
                Vec2::new(16.5, -12.9),
            ),
            Seg::Cubic(
                Vec2::new(23.44, -12.9),
                Vec2::new(26.01, -6.4),
                Vec2::new(21.9, -1.7),
            ),
        ],
        closed: false,
    }
}

/// Region bounded by a closed path.
pub fn region(outer: Path) -> Region {
    Region::new(outer)
}

/// The path moved by `(dx, dy)` mm.
pub fn translated(path: &Path, dx: f64, dy: f64) -> Path {
    path.map(|p| p + Vec2::new(dx, dy))
}
