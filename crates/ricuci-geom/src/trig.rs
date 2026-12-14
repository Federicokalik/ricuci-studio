// SPDX-License-Identifier: AGPL-3.0-or-later

//! Deterministic sine and cosine (ADR 0010).
//!
//! `f64::sin_cos` calls the platform maths library, whose last bit differs
//! between MSVC, glibc and the wasm target. This version uses only IEEE-exact
//! operations (`+`, `−`, `×`, `floor`, `rem_euclid`) and fixed coefficients, so
//! every platform returns the same bits.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

const DEG_TO_RAD: f64 = PI / 180.0;
const HALF_SQRT_3: f64 = 0.866_025_403_784_438_6;

// Taylor coefficients ±1/n!, evaluated by the compiler with IEEE arithmetic.
const S3: f64 = -1.0 / 6.0;
const S5: f64 = 1.0 / 120.0;
const S7: f64 = -1.0 / 5_040.0;
const S9: f64 = 1.0 / 362_880.0;
const S11: f64 = -1.0 / 39_916_800.0;
const S13: f64 = 1.0 / 6_227_020_800.0;
const S15: f64 = -1.0 / 1_307_674_368_000.0;
const S17: f64 = 1.0 / 355_687_428_096_000.0;

const C2: f64 = -1.0 / 2.0;
const C4: f64 = 1.0 / 24.0;
const C6: f64 = -1.0 / 720.0;
const C8: f64 = 1.0 / 40_320.0;
const C10: f64 = -1.0 / 3_628_800.0;
const C12: f64 = 1.0 / 479_001_600.0;
const C14: f64 = -1.0 / 87_178_291_200.0;
const C16: f64 = 1.0 / 20_922_789_888_000.0;
const C18: f64 = -1.0 / 6_402_373_705_728_000.0;

/// Sine and cosine of an angle in degrees, the same bits on every platform.
///
/// Multiples of 90° are exact, and so are 30°, 45° and 60° and their mirrors
/// in the other quadrants. Elsewhere the error is below `1e-15`. A non-finite
/// angle gives `(NaN, NaN)`.
#[must_use]
pub fn sin_cos_deg(deg: f64) -> (f64, f64) {
    if !deg.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    let r = deg.rem_euclid(360.0);
    let quadrant = (r / 90.0).floor();
    // Exact by Sterbenz's lemma: r and 90·quadrant are within a factor of 2.
    let a = r - 90.0 * quadrant;
    let (s, c) = first_quadrant(a);
    // `quadrant` is 0, 1, 2 or 3; 4 only if `r` rounds up to 360.
    match quadrant as u8 {
        1 => (c, -s),
        2 => (-s, -c),
        3 => (-c, s),
        _ => (s, c),
    }
}

/// `a` in degrees, `0 ≤ a < 90` (or exactly 90 after rounding).
fn first_quadrant(a: f64) -> (f64, f64) {
    if a == 0.0 {
        return (0.0, 1.0);
    }
    if a == 30.0 {
        return (0.5, HALF_SQRT_3);
    }
    if a == 45.0 {
        return (FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    }
    if a == 60.0 {
        return (HALF_SQRT_3, 0.5);
    }
    if a >= 90.0 {
        return (1.0, 0.0);
    }
    if a > 45.0 {
        // Exact by Sterbenz's lemma: 45 < a < 90.
        let (s, c) = small(90.0 - a);
        return (c, s);
    }
    small(a)
}

/// Taylor series for `0 < a ≤ 45` degrees, that is `x ≤ π/4` radians.
fn small(a: f64) -> (f64, f64) {
    let x = a * DEG_TO_RAD;
    let x2 = x * x;
    let sin = x
        * (1.0
            + x2 * (S3
                + x2 * (S5
                    + x2 * (S7 + x2 * (S9 + x2 * (S11 + x2 * (S13 + x2 * (S15 + x2 * S17))))))));
    let cos = 1.0
        + x2 * (C2
            + x2 * (C4
                + x2 * (C6
                    + x2 * (C8 + x2 * (C10 + x2 * (C12 + x2 * (C14 + x2 * (C16 + x2 * C18))))))));
    (sin, cos)
}

#[cfg(test)]
mod tests {
    use super::sin_cos_deg;

    #[test]
    fn exact_angles() {
        assert_eq!(sin_cos_deg(0.0), (0.0, 1.0));
        assert_eq!(sin_cos_deg(90.0), (1.0, 0.0));
        assert_eq!(sin_cos_deg(180.0), (0.0, -1.0));
        assert_eq!(sin_cos_deg(270.0), (-1.0, 0.0));
        assert_eq!(sin_cos_deg(360.0), (0.0, 1.0));
        assert_eq!(sin_cos_deg(-90.0), (-1.0, 0.0));
        assert_eq!(sin_cos_deg(30.0).0, 0.5);
        assert_eq!(sin_cos_deg(150.0).0, 0.5);
        assert_eq!(sin_cos_deg(60.0).1, 0.5);
        let (s, c) = sin_cos_deg(45.0);
        assert_eq!(s, c);
        let (s, c) = sin_cos_deg(135.0);
        assert_eq!(s, -c);
    }

    #[test]
    // The platform functions are the reference here, not the implementation.
    #[allow(clippy::disallowed_methods)]
    fn close_to_the_platform_functions() {
        let mut worst = 0.0_f64;
        // One turn: outside it the reference itself loses precision in
        // `to_radians`.
        for tenth in 0..3600 {
            let deg = f64::from(tenth) / 10.0;
            let (s, c) = sin_cos_deg(deg);
            let (rs, rc) = deg.to_radians().sin_cos();
            worst = worst.max((s - rs).abs()).max((c - rc).abs());
        }
        assert!(worst < 1e-15, "worst error {worst:e}");
    }

    #[test]
    fn unit_length() {
        for tenth in 0..3600 {
            let (s, c) = sin_cos_deg(f64::from(tenth) / 10.0);
            assert!((s * s + c * c - 1.0).abs() < 1e-15);
        }
    }

    #[test]
    fn non_finite() {
        assert!(sin_cos_deg(f64::NAN).0.is_nan());
        assert!(sin_cos_deg(f64::INFINITY).1.is_nan());
    }

    #[test]
    fn fixed_bits() {
        // Golden values: a change here breaks every stitch hash (ADR 0010).
        assert_eq!(sin_cos_deg(75.0).0.to_bits(), 0x3FEE_E8DD_4748_BF15);
        assert_eq!(sin_cos_deg(75.0).1.to_bits(), 0x3FD0_907D_C193_0690);
    }
}
