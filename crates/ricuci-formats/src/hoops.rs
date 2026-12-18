// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/hoops.ts (MIT,
// same author).

//! Hoop catalogue and fit checks. Sizes in 0.1 mm.
//!
//! The catalogue lists common first-party hoops per brand, with approximate
//! marketing sizes. It feeds [`select_smallest_hoop`] and the fit report; the
//! only format field it drives is the JEF hoop code ([`JEF_HOOPS`]).

use crate::{Extents, Hoop};

/// Machine brands of the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoopBrand {
    /// Brother home machines (PES, PEC).
    Brother,
    /// Janome (JEF): the five hoops JEF codes can declare.
    Janome,
    /// Husqvarna Viking (HUS, VIP, SHV).
    Husqvarna,
    /// Pfaff (VP3, VIP, PCS).
    Pfaff,
    /// Singer (XXX).
    Singer,
    /// Zeng Hsing OEM (ZHS).
    Zenghsing,
}

/// Every brand, in the order of the converter.
pub const BRANDS: [HoopBrand; 6] = [
    HoopBrand::Brother,
    HoopBrand::Janome,
    HoopBrand::Husqvarna,
    HoopBrand::Pfaff,
    HoopBrand::Singer,
    HoopBrand::Zenghsing,
];

impl HoopBrand {
    /// Name as the converter spells it, for example `brother`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Brother => "brother",
            Self::Janome => "janome",
            Self::Husqvarna => "husqvarna",
            Self::Pfaff => "pfaff",
            Self::Singer => "singer",
            Self::Zenghsing => "zenghsing",
        }
    }
}

/// A hoop of the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoopPreset {
    /// Width, in 0.1 mm.
    pub width: u32,
    /// Height, in 0.1 mm.
    pub height: u32,
    /// Name, for example `130x180`.
    pub name: &'static str,
}

impl HoopPreset {
    /// The preset as a [`Hoop`].
    #[must_use]
    pub fn to_hoop(self) -> Hoop {
        Hoop {
            width: self.width,
            height: self.height,
            name: Some(self.name.to_owned()),
        }
    }
}

/// A preset of `width` × `height` mm.
const fn mm(width: u32, height: u32, name: &'static str) -> HoopPreset {
    HoopPreset {
        width: width * 10,
        height: height * 10,
        name,
    }
}

const BROTHER: [HoopPreset; 4] = [
    mm(100, 100, "100x100"),
    mm(130, 180, "130x180"),
    mm(160, 260, "160x260"),
    mm(180, 300, "180x300"),
];
const JANOME: [HoopPreset; 5] = [
    mm(50, 50, "50x50"),
    mm(110, 110, "110x110"),
    mm(126, 110, "126x110"),
    mm(140, 200, "140x200"),
    mm(200, 200, "200x200"),
];
const HUSQVARNA: [HoopPreset; 4] = [
    mm(100, 100, "100x100"),
    mm(120, 120, "120x120"),
    mm(150, 240, "150x240"),
    mm(200, 360, "200x360"),
];
const PFAFF: [HoopPreset; 4] = [
    mm(80, 80, "80x80"),
    mm(120, 115, "120x115"),
    mm(140, 225, "140x225"),
    mm(200, 260, "200x260"),
];
const SINGER: [HoopPreset; 2] = [mm(100, 100, "100x100"), mm(114, 171, "114x171")];
const ZENGHSING: [HoopPreset; 2] = [mm(100, 100, "100x100"), mm(260, 160, "260x160")];

/// The hoops of `brand`.
#[must_use]
pub const fn catalog(brand: HoopBrand) -> &'static [HoopPreset] {
    match brand {
        HoopBrand::Brother => &BROTHER,
        HoopBrand::Janome => &JANOME,
        HoopBrand::Husqvarna => &HUSQVARNA,
        HoopBrand::Pfaff => &PFAFF,
        HoopBrand::Singer => &SINGER,
        HoopBrand::Zenghsing => &ZENGHSING,
    }
}

/// JEF hoop codes: the index is the code written in the JEF header.
pub const JEF_HOOPS: [HoopPreset; 5] = [
    mm(110, 110, "110x110"),
    mm(50, 50, "50x50"),
    mm(140, 200, "140x200"),
    mm(126, 110, "126x110"),
    mm(200, 200, "200x200"),
];

/// The JEF code of a hoop with exactly these dimensions.
#[must_use]
pub fn jef_hoop_code(hoop: &Hoop) -> Option<u32> {
    JEF_HOOPS
        .iter()
        .position(|h| h.width == hoop.width && h.height == hoop.height)
        .and_then(|i| u32::try_from(i).ok())
}

/// Whether the design fits the hoop once centred.
#[must_use]
pub fn fits_hoop(extents: &Extents, hoop: &Hoop) -> bool {
    fits(extents, hoop.width, hoop.height)
}

fn fits(extents: &Extents, width: u32, height: u32) -> bool {
    extents.max_x - extents.min_x <= f64::from(width)
        && extents.max_y - extents.min_y <= f64::from(height)
}

/// Result of [`check_fit`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoopFit {
    /// The design would fit once centred.
    pub fits: bool,
    /// How much the design width exceeds the hoop, 0 when it fits.
    pub overflow_x: f64,
    /// How much the design height exceeds the hoop, 0 when it fits.
    pub overflow_y: f64,
    /// It fits by size, but its current placement sticks out of a centred
    /// hoop.
    pub requires_centering: bool,
}

/// Compares the design with a hoop centred on the origin.
#[must_use]
pub fn check_fit(extents: &Extents, hoop: &Hoop) -> HoopFit {
    let width = extents.max_x - extents.min_x;
    let height = extents.max_y - extents.min_y;
    let hoop_w = f64::from(hoop.width);
    let hoop_h = f64::from(hoop.height);
    let fits = width <= hoop_w && height <= hoop_h;
    let half_w = hoop_w / 2.0;
    let half_h = hoop_h / 2.0;
    let in_place = extents.min_x >= -half_w
        && extents.max_x <= half_w
        && extents.min_y >= -half_h
        && extents.max_y <= half_h;
    HoopFit {
        fits,
        overflow_x: (width - hoop_w).max(0.0),
        overflow_y: (height - hoop_h).max(0.0),
        requires_centering: fits && !in_place,
    }
}

/// The smallest hoop (by area, then by width) that fits the design; the
/// first one of `hoops` among equals.
#[must_use]
pub fn select_smallest_hoop(extents: &Extents, hoops: &[HoopPreset]) -> Option<HoopPreset> {
    hoops
        .iter()
        .filter(|h| fits(extents, h.width, h.height))
        .min_by_key(|h| (u64::from(h.width) * u64::from(h.height), h.width))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extents(w: f64, h: f64) -> Extents {
        Extents {
            min_x: -w / 2.0,
            min_y: -h / 2.0,
            max_x: w / 2.0,
            max_y: h / 2.0,
        }
    }

    #[test]
    fn smallest_hoop_by_area_then_width() {
        let e = extents(1000.0, 1000.0);
        let best = select_smallest_hoop(&e, catalog(HoopBrand::Brother));
        assert_eq!(best.map(|h| h.name), Some("100x100"));
        let e = extents(1200.0, 1000.0);
        let best = select_smallest_hoop(&e, catalog(HoopBrand::Janome));
        assert_eq!(best.map(|h| h.name), Some("126x110"));
        let e = extents(5000.0, 5000.0);
        assert_eq!(select_smallest_hoop(&e, catalog(HoopBrand::Singer)), None);
    }

    #[test]
    fn fit_reports_overflow_and_centering() {
        let hoop = mm(100, 100, "100x100").to_hoop();
        let fit = check_fit(&extents(1200.0, 900.0), &hoop);
        assert!(!fit.fits);
        assert_eq!((fit.overflow_x, fit.overflow_y), (200.0, 0.0));
        let shifted = Extents {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 800.0,
            max_y: 800.0,
        };
        let fit = check_fit(&shifted, &hoop);
        assert!(fit.fits && fit.requires_centering);
        assert_eq!(jef_hoop_code(&mm(140, 200, "x").to_hoop()), Some(2));
        assert_eq!(jef_hoop_code(&hoop), None);
    }
}
