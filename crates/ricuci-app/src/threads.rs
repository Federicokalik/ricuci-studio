// SPDX-License-Identifier: AGPL-3.0-or-later

//! The thread palette of the editor (ADR 0015, point 6): our own colours with
//! Italian names. The thread library of the brands arrives with P9.

use ricuci_doc::Thread;

use crate::i18n::tr;

/// Our palette: catalogue key and colour as `0xRRGGBB`.
pub const PALETTE: [(&str, u32); 12] = [
    ("thread.coral", 0x00D9_4F45),
    ("thread.orange", 0x00E0_8A2E),
    ("thread.ochre", 0x00D9_A033),
    ("thread.leaf", 0x0055_7F49),
    ("thread.sea", 0x003B_9A86),
    ("thread.sky", 0x004A_90C2),
    ("thread.navy", 0x002E_4F8F),
    ("thread.lavender", 0x009C_8BD0),
    ("thread.antique_rose", 0x00D8_738D),
    ("thread.dark_rose", 0x00B0_4866),
    ("thread.brown", 0x006B_4A2F),
    ("thread.stone", 0x006E_6A61),
];

/// Colour at `index` of the palette, wrapping around.
#[must_use]
pub const fn rgb(index: usize) -> u32 {
    PALETTE[index % PALETTE.len()].1
}

/// Number of colours in the palette.
#[must_use]
pub const fn len() -> usize {
    PALETTE.len()
}

/// The translated name of the colour at `index`.
#[must_use]
pub fn name(index: usize) -> &'static str {
    match index % PALETTE.len() {
        0 => tr("thread.coral"),
        1 => tr("thread.orange"),
        2 => tr("thread.ochre"),
        3 => tr("thread.leaf"),
        4 => tr("thread.sea"),
        5 => tr("thread.sky"),
        6 => tr("thread.navy"),
        7 => tr("thread.lavender"),
        8 => tr("thread.antique_rose"),
        9 => tr("thread.dark_rose"),
        10 => tr("thread.brown"),
        _ => tr("thread.stone"),
    }
}

/// The thread at `index` of the palette (wrapping around), with its translated
/// name as description.
#[must_use]
pub fn thread(index: usize) -> Thread {
    Thread {
        description: Some(name(index).to_owned()),
        ..Thread::rgb(rgb(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_has_a_name_and_a_description() {
        assert_eq!(len(), 12);
        for index in 0..len() {
            let thread = thread(index);
            assert_eq!(thread.description.as_deref(), Some(name(index)));
            assert!(!name(index).is_empty());
            assert_eq!(thread.rgb, rgb(index));
        }
    }

    #[test]
    fn indices_wrap_around() {
        assert_eq!(thread(len()).rgb, thread(0).rgb);
        assert_eq!(name(len()), name(0));
    }
}
