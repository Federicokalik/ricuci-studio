// SPDX-License-Identifier: AGPL-3.0-or-later

//! Panels of the editor (ADR 0015): header, tool bar, properties (Proprietà
//! and Sequenza), Trama slot and status bar, in the docked and in the floating
//! layout.
//!
//! [`layout`] holds the measures and the tool bar and right panel; [`glass`]
//! is the backdrop of the floating panels (slice R); [`properties`] and
//! [`sequence`] are the two tabs of the right panel (slice P).

pub mod check;
pub mod glass;
pub mod layout;
pub mod properties;
pub mod sequence;
pub mod widgets;
