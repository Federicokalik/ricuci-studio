// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machine presets per brand (ADR 0023, point 1).
//!
//! The list follows the brand presets of the Ricuci converter (same author,
//! MIT): one primary format each, the formats the brand also reads, and the
//! hoops of the brand in [`crate::hoops`]. The 109 models arrive with the
//! first start of P9.

use crate::Format;
use crate::hoops::{self, HoopBrand, HoopPreset};

/// A machine preset of one brand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachinePreset {
    /// Stable id, for example `brother`.
    pub id: &'static str,
    /// Brand name, not translated.
    pub brand: &'static str,
    /// Primary format.
    pub format: Format,
    /// Other formats the brand reads, after the primary one.
    pub alternatives: &'static [Format],
    /// Brand of the hoop catalogue; `None` for the industrial formats
    /// without hoops (DST, EXP).
    pub hoop_brand: Option<HoopBrand>,
}

impl MachinePreset {
    /// Primary format first, then the alternatives.
    pub fn formats(&self) -> impl Iterator<Item = Format> + '_ {
        std::iter::once(self.format).chain(self.alternatives.iter().copied())
    }

    /// The hoops of the brand, smallest first as the catalogue lists them.
    #[must_use]
    pub fn hoops(&self) -> &'static [HoopPreset] {
        self.hoop_brand.map_or(&[], hoops::catalog)
    }
}

/// The presets, in the order of the converter.
pub const BRAND_PRESETS: [MachinePreset; 8] = [
    MachinePreset {
        id: "brother",
        brand: "Brother",
        format: Format::Pes,
        alternatives: &[Format::Pec, Format::Dst],
        hoop_brand: Some(HoopBrand::Brother),
    },
    MachinePreset {
        id: "janome",
        brand: "Janome",
        format: Format::Jef,
        alternatives: &[Format::Dst],
        hoop_brand: Some(HoopBrand::Janome),
    },
    MachinePreset {
        id: "husqvarna",
        brand: "Husqvarna Viking",
        format: Format::Vip,
        alternatives: &[Format::Vp3, Format::Hus],
        hoop_brand: Some(HoopBrand::Husqvarna),
    },
    MachinePreset {
        id: "pfaff",
        brand: "Pfaff",
        format: Format::Vp3,
        alternatives: &[Format::Vip],
        hoop_brand: Some(HoopBrand::Pfaff),
    },
    MachinePreset {
        id: "singer",
        brand: "Singer",
        format: Format::Xxx,
        alternatives: &[],
        hoop_brand: Some(HoopBrand::Singer),
    },
    MachinePreset {
        id: "tajima",
        brand: "Tajima",
        format: Format::Dst,
        alternatives: &[],
        hoop_brand: None,
    },
    MachinePreset {
        id: "melco",
        brand: "Melco",
        format: Format::Exp,
        alternatives: &[Format::Dst],
        hoop_brand: None,
    },
    MachinePreset {
        id: "zenghsing",
        brand: "Zeng Hsing",
        format: Format::Zhs,
        alternatives: &[],
        hoop_brand: Some(HoopBrand::Zenghsing),
    },
];

/// The preset with this id.
#[must_use]
pub fn preset(id: &str) -> Option<&'static MachinePreset> {
    BRAND_PRESETS.iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_writes_its_formats_and_ids_are_unique() {
        for (i, p) in BRAND_PRESETS.iter().enumerate() {
            assert!(p.formats().all(Format::can_write), "{}", p.id);
            assert_eq!(preset(p.id), Some(&BRAND_PRESETS[i]));
        }
        assert_eq!(preset("wifi"), None);
    }
}
