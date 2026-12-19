// SPDX-License-Identifier: AGPL-3.0-or-later

//! The icons of the mockup (`docs/ui/mockup/Main.dc.html`), as data.
//!
//! Each [`Icon`] is the drawing of one `<svg>` of the mockup: its viewBox and
//! its elements, copied as they are (paths verbatim). Stroke icons use the
//! text colour and a 1.6 pt stroke on the 24 grid; `dash` is the
//! `stroke-dasharray` of the mockup.

/// One element of an icon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IconPart {
    /// An SVG path, verbatim (`d` attribute).
    Path(&'static str),
    /// A rectangle (`<rect>`), with the corner radius `rx` (0 without).
    Rect {
        /// Left.
        x: f32,
        /// Top.
        y: f32,
        /// Width.
        w: f32,
        /// Height.
        h: f32,
        /// Corner radius.
        rx: f32,
    },
    /// A circle (`<circle>`).
    Circle {
        /// Centre x.
        cx: f32,
        /// Centre y.
        cy: f32,
        /// Radius.
        r: f32,
    },
}

/// One icon of the mockup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Icon {
    /// Name, snake case in English (`tool_select`, `theme_dark`, …).
    pub name: &'static str,
    /// Width and height of the viewBox.
    pub view: [f32; 2],
    /// `stroke-dasharray`, if the mockup gives one.
    pub dash: Option<[f32; 2]>,
    /// The shape is filled rather than stroked.
    pub fill: bool,
    /// The elements, in the order of the mockup.
    pub parts: &'static [IconPart],
}

/// Every icon, in the order of this file.
pub const ALL: &[Icon] = &[];
