// SPDX-License-Identifier: AGPL-3.0-or-later

//! The three views of the stitches (ADR 0012, point 4).

use eframe::egui::Key;

use crate::i18n::tr;

/// How the canvas draws the stitches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewMode {
    /// Thread with width and shading, jumps hidden.
    #[default]
    Realistic,
    /// One-pixel lines, needle points and dashed jumps.
    Stitches,
    /// The path of the stitches as a thin line. On objects (P5): their
    /// outlines.
    Outlines,
}

impl ViewMode {
    /// The views in the order of the switch.
    pub const ALL: [Self; 3] = [Self::Realistic, Self::Stitches, Self::Outlines];

    /// Visible label of the switch: «Realistica», «Punti», «Contorni».
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Realistic => tr("view.realistic"),
            Self::Stitches => tr("view.stitches"),
            Self::Outlines => tr("view.outlines"),
        }
    }

    /// Accessible name of the switch button: «Vista realistica», ….
    #[must_use]
    pub fn accessible_name(self) -> &'static str {
        match self {
            Self::Realistic => tr("view.realistic_name"),
            Self::Stitches => tr("view.stitches_name"),
            Self::Outlines => tr("view.outlines_name"),
        }
    }

    /// The key that selects the view: 1, 2, 3, as in the mockup.
    #[must_use]
    pub const fn key(self) -> Key {
        match self {
            Self::Realistic => Key::Num1,
            Self::Stitches => Key::Num2,
            Self::Outlines => Key::Num3,
        }
    }

    /// The value the shader receives in its uniform.
    #[must_use]
    pub const fn shader_mode(self) -> u32 {
        match self {
            Self::Realistic => 0,
            Self::Stitches => 1,
            Self::Outlines => 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_view_has_its_own_key_and_mode() {
        let keys: std::collections::BTreeSet<_> =
            ViewMode::ALL.iter().map(|v| v.key() as u32).collect();
        let modes: std::collections::BTreeSet<_> =
            ViewMode::ALL.iter().map(|v| v.shader_mode()).collect();
        assert_eq!(keys.len(), 3);
        assert_eq!(modes.len(), 3);
    }

    #[test]
    fn the_labels_are_the_ones_of_the_mockup() {
        assert_eq!(ViewMode::Realistic.label(), "Realistica");
        assert_eq!(ViewMode::Stitches.label(), "Punti");
        assert_eq!(ViewMode::Outlines.label(), "Contorni");
    }
}
