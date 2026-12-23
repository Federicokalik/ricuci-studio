// SPDX-License-Identifier: AGPL-3.0-or-later

//! Production data of the document (ADR 0023, point 6): the fabric of the
//! simulation and the fields of the work sheet (ADR 0024, point 5).
//!
//! Rules:
//! - the fabric changes only the preview, never the stitches (S1 decides
//!   fabric presets for the parameters);
//! - the texts are the user's own words, at most [`MAX_FIELD_BYTES`] each and
//!   [`MAX_NOTES_BYTES`] for the notes;
//! - the `.ric` keeps them as optional fields of version 1 (ADR 0014).

/// Bytes of the stabilizer, needle and bobbin fields.
pub const MAX_FIELD_BYTES: usize = 200;
/// Bytes of the notes for the embroiderer.
pub const MAX_NOTES_BYTES: usize = 4096;

/// A fabric of the simulation: procedural, our own (ADR 0023, point 5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fabric {
    /// Plain cotton, white.
    #[default]
    Cotton,
    /// Natural linen.
    Linen,
    /// Blue denim, twill.
    Denim,
    /// Black fleece (sweatshirt).
    Fleece,
    /// Felt.
    Felt,
    /// Terry cloth (towel).
    Terry,
}

impl Fabric {
    /// Every fabric, in the order of the interface.
    pub const ALL: [Self; 6] = [
        Self::Cotton,
        Self::Linen,
        Self::Denim,
        Self::Fleece,
        Self::Felt,
        Self::Terry,
    ];

    /// Stable key of the fabric, for the `.ric` and the i18n catalogue
    /// (`fabric.<key>`).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cotton => "cotton",
            Self::Linen => "linen",
            Self::Denim => "denim",
            Self::Fleece => "fleece",
            Self::Felt => "felt",
            Self::Terry => "terry",
        }
    }

    /// The fabric with this key.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }
}

/// Production data of a design.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Production {
    /// Fabric of the simulation and of the work sheet; `None` until the user
    /// chooses one (the editor shows the plain field).
    pub fabric: Option<Fabric>,
    /// Stabilizer, for example «Strappo medio».
    pub stabilizer: String,
    /// Needle, for example «75/11».
    pub needle: String,
    /// Bobbin thread, for example «Bianca 60 wt».
    pub bobbin: String,
    /// Notes for the embroiderer.
    pub notes: String,
}

impl Production {
    /// Bytes of the texts, for the size of the history.
    #[must_use]
    pub fn text_bytes(&self) -> usize {
        self.stabilizer
            .len()
            .saturating_add(self.needle.len())
            .saturating_add(self.bobbin.len())
            .saturating_add(self.notes.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_read_back() {
        for fabric in Fabric::ALL {
            assert_eq!(Fabric::from_key(fabric.key()), Some(fabric));
        }
        assert_eq!(Fabric::from_key("silk"), None);
    }
}
