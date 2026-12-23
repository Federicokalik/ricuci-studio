// SPDX-License-Identifier: AGPL-3.0-or-later

//! Machine presets per brand (ADR 0023, point 1).
//!
//! The list follows the brand presets of the Ricuci converter (same author,
//! MIT): one primary format each, the formats the brand also reads, and the
//! hoops of the brand in [`crate::hoops`]. P9 adds the brands of the
//! checked models ([`crate::machine_models`]) and the formats they read, and
//! [`preset_for_model`] links each model to its brand.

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
pub const BRAND_PRESETS: [MachinePreset; 14] = [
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
        alternatives: &[Format::Vp3],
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
        alternatives: &[Format::Pes, Format::Exp],
        hoop_brand: Some(HoopBrand::Zenghsing),
    },
    MachinePreset {
        id: "babylock",
        brand: "Baby Lock",
        format: Format::Pes,
        alternatives: &[Format::Pec, Format::Dst],
        hoop_brand: Some(HoopBrand::Brother),
    },
    MachinePreset {
        id: "bernina",
        brand: "Bernina",
        format: Format::Exp,
        alternatives: &[Format::Dst],
        hoop_brand: None,
    },
    MachinePreset {
        id: "elna",
        brand: "Elna",
        format: Format::Jef,
        alternatives: &[Format::Dst],
        hoop_brand: Some(HoopBrand::Janome),
    },
    MachinePreset {
        id: "eversewn",
        brand: "EverSewn",
        format: Format::Zhs,
        alternatives: &[],
        hoop_brand: Some(HoopBrand::Zenghsing),
    },
    MachinePreset {
        id: "juki",
        brand: "Juki",
        format: Format::Dst,
        alternatives: &[],
        hoop_brand: None,
    },
    MachinePreset {
        id: "necchi",
        brand: "Necchi",
        format: Format::Zhs,
        alternatives: &[Format::Pes, Format::Exp, Format::Dst],
        hoop_brand: None,
    },
];

/// The preset with this id.
#[must_use]
pub fn preset(id: &str) -> Option<&'static MachinePreset> {
    BRAND_PRESETS.iter().find(|p| p.id == id)
}

/// The preset of the brand of `model`, among the ones that read its format.
#[must_use]
pub fn preset_for_model(
    model: &crate::machine_models::MachineModel,
) -> Option<&'static MachinePreset> {
    BRAND_PRESETS
        .iter()
        .find(|p| p.brand == model.brand && p.formats().any(|f| f == model.format))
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

    #[test]
    fn every_model_has_the_preset_of_its_brand() {
        for model in crate::machine_models::MACHINE_MODELS {
            let found = preset_for_model(model);
            assert!(found.is_some(), "{}", model.id);
            assert_eq!(found.map(|p| p.brand), Some(model.brand), "{}", model.id);
        }
    }
}
