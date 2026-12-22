// SPDX-License-Identifier: AGPL-3.0-or-later

//! The OFL fonts shipped with the app (ADR 0007, ADR 0009).
//!
//! egui's default fonts are disabled: the app uses only these files, with
//! their licences next to them in `assets/fonts/`. Instrument Serif and IBM
//! Plex Mono Regular are also lettering fonts: their single copy lives in
//! `ricuci-text` (ADR 0019).

use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId};

/// Family name of Instrument Serif, for editorial titles.
pub const SERIF: &str = "serif";
/// Family name of Instrument Sans Medium, for buttons and emphasis.
pub const SANS_MEDIUM: &str = "sans-medium";
/// Family name of IBM Plex Mono Medium, for upper-case captions.
pub const MONO_MEDIUM: &str = "mono-medium";

const SANS_REGULAR_DATA: &str = "InstrumentSans-Regular";
const SANS_MEDIUM_DATA: &str = "InstrumentSans-Medium";
const SERIF_REGULAR_DATA: &str = "InstrumentSerif-Regular";
const MONO_REGULAR_DATA: &str = "IBMPlexMono-Regular";
const MONO_MEDIUM_DATA: &str = "IBMPlexMono-Medium";

const FONT_FILES: [(&str, &[u8]); 5] = [
    (
        SANS_REGULAR_DATA,
        include_bytes!("../assets/fonts/InstrumentSans-Regular.ttf"),
    ),
    (
        SANS_MEDIUM_DATA,
        include_bytes!("../assets/fonts/InstrumentSans-Medium.ttf"),
    ),
    (
        SERIF_REGULAR_DATA,
        ricuci_text::BuiltinFont::InstrumentSerif.bytes(),
    ),
    (
        MONO_REGULAR_DATA,
        ricuci_text::BuiltinFont::IbmPlexMono.bytes(),
    ),
    (
        MONO_MEDIUM_DATA,
        include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf"),
    ),
];

/// Font definitions with only the shipped fonts.
///
/// Each family falls back to the other shipped fonts for missing glyphs.
#[must_use]
pub fn definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::empty();
    for (name, bytes) in FONT_FILES {
        defs.font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }

    let family = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    defs.families.insert(
        FontFamily::Proportional,
        family(&[SANS_REGULAR_DATA, MONO_REGULAR_DATA]),
    );
    defs.families.insert(
        FontFamily::Monospace,
        family(&[MONO_REGULAR_DATA, SANS_REGULAR_DATA]),
    );
    defs.families.insert(
        FontFamily::Name(SERIF.into()),
        family(&[SERIF_REGULAR_DATA, SANS_REGULAR_DATA, MONO_REGULAR_DATA]),
    );
    defs.families.insert(
        FontFamily::Name(SANS_MEDIUM.into()),
        family(&[SANS_MEDIUM_DATA, MONO_MEDIUM_DATA]),
    );
    defs.families.insert(
        FontFamily::Name(MONO_MEDIUM.into()),
        family(&[MONO_MEDIUM_DATA, SANS_MEDIUM_DATA]),
    );
    defs
}

/// Installs the shipped fonts on `ctx`. They apply from the next frame.
pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
}

/// Instrument Serif at `size` points.
#[must_use]
pub fn serif(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SERIF.into()))
}

/// Instrument Sans Medium at `size` points.
#[must_use]
pub fn sans_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SANS_MEDIUM.into()))
}

/// IBM Plex Mono Medium at `size` points.
#[must_use]
pub fn mono_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MONO_MEDIUM.into()))
}
