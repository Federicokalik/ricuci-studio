// SPDX-License-Identifier: AGPL-3.0-or-later

//! The six OFL fonts shipped with the app (ADR 0019, point 1). The files in
//! `fonts/` are the originals, unchanged; each licence is next to its font.

use crate::{Category, FontInfo};

/// A font shipped with the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BuiltinFont {
    /// Bebas Neue: capitals only, sans serif («Bastoncino»).
    BebasNeue,
    /// Pacifico: joined script («Corsivo»).
    Pacifico,
    /// Instrument Serif: serif («Classico»).
    InstrumentSerif,
    /// Playfair Display: high-contrast serif («Elegante»).
    PlayfairDisplay,
    /// Caveat: handwriting («A mano»).
    Caveat,
    /// IBM Plex Mono: monospace («Tecnico»).
    IbmPlexMono,
}

impl BuiltinFont {
    /// Every built-in font, in the order of the interface (mockup
    /// `Lettering.dc.html`).
    pub const ALL: [Self; 6] = [
        Self::BebasNeue,
        Self::Pacifico,
        Self::InstrumentSerif,
        Self::PlayfairDisplay,
        Self::Caveat,
        Self::IbmPlexMono,
    ];

    /// Stable identifier, written in the `.ric` file. Never change one.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::BebasNeue => "bebas-neue",
            Self::Pacifico => "pacifico",
            Self::InstrumentSerif => "instrument-serif",
            Self::PlayfairDisplay => "playfair-display",
            Self::Caveat => "caveat",
            Self::IbmPlexMono => "ibm-plex-mono",
        }
    }

    /// The font with this identifier.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.id() == id)
    }

    /// The font file.
    #[must_use]
    pub const fn bytes(self) -> &'static [u8] {
        match self {
            Self::BebasNeue => include_bytes!("../fonts/BebasNeue-Regular.ttf"),
            Self::Pacifico => include_bytes!("../fonts/Pacifico-Regular.ttf"),
            Self::InstrumentSerif => include_bytes!("../fonts/InstrumentSerif-Regular.ttf"),
            Self::PlayfairDisplay => include_bytes!("../fonts/PlayfairDisplay-Variable.ttf"),
            Self::Caveat => include_bytes!("../fonts/Caveat-Variable.ttf"),
            Self::IbmPlexMono => include_bytes!("../fonts/IBMPlexMono-Regular.ttf"),
        }
    }

    /// Family, kind and recommended heights (our values, mockup
    /// `Lettering.dc.html`; ADR 0019, point 5).
    #[must_use]
    pub fn info(self) -> FontInfo {
        let (family, category, min, max) = match self {
            Self::BebasNeue => ("Bebas Neue", Category::Sans, 6.0, 80.0),
            Self::Pacifico => ("Pacifico", Category::Handwriting, 10.0, 60.0),
            Self::InstrumentSerif => ("Instrument Serif", Category::Serif, 8.0, 60.0),
            Self::PlayfairDisplay => ("Playfair Display", Category::Serif, 9.0, 70.0),
            Self::Caveat => ("Caveat", Category::Handwriting, 12.0, 50.0),
            Self::IbmPlexMono => ("IBM Plex Mono", Category::Monospace, 5.0, 30.0),
        };
        FontInfo {
            family: family.to_owned(),
            category: Some(category),
            min_height_mm: min,
            max_height_mm: max,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_round_trip() {
        for font in BuiltinFont::ALL {
            assert_eq!(BuiltinFont::from_id(font.id()), Some(font));
            assert!(!font.bytes().is_empty());
            let info = font.info();
            assert!(info.min_height_mm < info.max_height_mm);
        }
        assert_eq!(BuiltinFont::from_id("arial"), None);
    }
}
