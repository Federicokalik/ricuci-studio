// SPDX-License-Identifier: AGPL-3.0-or-later

//! Automatic holes and merges, and the Unisci and Sottrai commands
//! (ADR 0017, points 1 and 3).
//!
//! # Contract
//!
//! - [`on_add`] gives the command that adds a new object, with what the
//!   settings ask:
//!   - `auto_merge`: if the new object is a fill that touches or overlaps a
//!     fill with the same thread and the same stitch parameters, the new
//!     shape becomes an `Add` contour of that fill (the first in sewing
//!     order) and no object is added ([`AutoEffect::Merged`]);
//!   - otherwise `auto_holes`: every fill under the new fill or satin that it
//!     overlaps (more than touching) gets the new id among its knockouts
//!     ([`AutoEffect::Holes`]);
//!   - otherwise a plain [`Command::AddObjects`] ([`AutoEffect::None`]).
//!   - A running stitch never merges and never makes holes.
//!   - The command is one step of Undo: a [`Command::Batch`] when it does more
//!     than adding.
//! - [`merge_command`] (Unisci): fills only; the first in sewing order keeps
//!   its thread and parameters, the others' main shapes and `Add` contours
//!   become its `Add` contours, the others are removed and the knockouts that
//!   named them name the first. Refused for an object with `Cut` contours or
//!   knockouts of its own, other than the first.
//! - [`subtract_command`] (Sottrai): the closed shape `top` becomes a `Cut`
//!   contour of the fill `bottom` and is removed. Refused when `top` has
//!   contours, is open, or does not overlap `bottom`.
//! - Every refusal has a reason ([`Refusal`]) that the app shows (ADR 0015:
//!   a disabled command says why).

use ricuci_geom::BooleanError;

use crate::command::Command;
use crate::document::Document;
use crate::object::{Object, ObjectId};

/// What [`on_add`] did besides adding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoEffect {
    /// A plain addition.
    None,
    /// The new shape joined this fill; no object was added.
    Merged {
        /// The fill that received the shape.
        into: ObjectId,
    },
    /// The new object cuts these fills under it.
    Holes {
        /// The fills that got a knockout, in sewing order.
        under: Vec<ObjectId>,
    },
}

/// The command of an addition and what it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Addition {
    /// One step of Undo.
    pub command: Command,
    /// What the app tells the user («Foro sotto…», «Unito a…»).
    pub effect: AutoEffect,
}

/// Why Unisci or Sottrai is not possible; the app shows the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// Unisci needs two objects or more; Sottrai exactly two.
    WrongCount,
    /// The object is not a fill shape.
    NotAFill(ObjectId),
    /// The shape is open.
    Open(ObjectId),
    /// The object already has contours or knockouts of its own.
    HasContours(ObjectId),
    /// The two shapes do not overlap.
    NoOverlap,
    /// The geometry refused the shapes (limits of untrusted input).
    Geometry(BooleanError),
    /// Not written yet (P6 contract skeleton, removed with slice D).
    NotImplemented,
}

/// The command that adds `object` at `index` of the sewing order, with the
/// automatic holes or merge of `doc.settings` (see the module contract).
#[must_use]
pub fn on_add(doc: &Document, index: usize, object: Object) -> Addition {
    let _ = doc;
    Addition {
        command: Command::AddObjects {
            index,
            objects: vec![object],
        },
        effect: AutoEffect::None,
    }
}

/// Unisci: the command that joins the fills `ids` (see the module contract).
///
/// # Errors
///
/// The [`Refusal`] with its reason.
pub fn merge_command(doc: &Document, ids: &[ObjectId]) -> Result<Command, Refusal> {
    let _ = (doc, ids);
    Err(Refusal::NotImplemented)
}

/// Sottrai: the command that cuts the shape `top` out of the fill `bottom`
/// (see the module contract).
///
/// # Errors
///
/// The [`Refusal`] with its reason.
pub fn subtract_command(
    doc: &Document,
    top: ObjectId,
    bottom: ObjectId,
) -> Result<Command, Refusal> {
    let _ = (doc, top, bottom);
    Err(Refusal::NotImplemented)
}
