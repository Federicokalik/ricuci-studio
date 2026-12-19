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
use crate::object::{Contour, ContourRole, Object, ObjectBody, ObjectId, StitchSpec};
use crate::stitching::Fingerprint;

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
}

/// The command that adds `object` at `index` of the sewing order, with the
/// automatic holes or merge of `doc.settings` (see the module contract).
#[must_use]
pub fn on_add(doc: &Document, index: usize, object: Object) -> Addition {
    let plain = || Addition {
        command: Command::AddObjects {
            index,
            objects: vec![object.clone()],
        },
        effect: AutoEffect::None,
    };
    let ObjectBody::Shape {
        shape,
        stitch,
        contours,
        knockouts,
    } = &object.body
    else {
        return plain();
    };
    let Ok(Some(cover)) = object.coverage() else {
        return plain();
    };
    if doc.settings.auto_merge
        && matches!(stitch, StitchSpec::Fill(_))
        && contours.is_empty()
        && knockouts.is_empty()
        && object.thread.is_some()
    {
        for other in doc.objects.iter().take(index) {
            let ObjectBody::Shape {
                shape: base,
                stitch: base_stitch,
                contours: existing,
                ..
            } = &other.body
            else {
                continue;
            };
            if !matches!(base_stitch, StitchSpec::Fill(_)) || other.thread != object.thread {
                continue;
            }
            // Compare stitch parameters by bits without requiring floating-point equality.
            if Fingerprint::of(base, stitch) != Fingerprint::of(base, base_stitch) {
                continue;
            }
            let Ok(Some(other_cover)) = other.coverage() else {
                return plain();
            };
            match cover.touches_or_overlaps(&other_cover) {
                Ok(true) => {
                    let mut joined = existing.clone();
                    joined.push(Contour {
                        shape: shape.clone(),
                        role: ContourRole::Add,
                    });
                    return Addition {
                        command: Command::SetContours {
                            id: other.id,
                            contours: joined,
                        },
                        effect: AutoEffect::Merged { into: other.id },
                    };
                }
                Ok(false) => {}
                Err(_) => return plain(),
            }
        }
    }
    if !doc.settings.auto_holes {
        return plain();
    }
    let mut commands = vec![Command::AddObjects {
        index,
        objects: vec![object.clone()],
    }];
    let mut under = Vec::new();
    for other in doc.objects.iter().take(index) {
        let ObjectBody::Shape {
            stitch: StitchSpec::Fill(_),
            knockouts,
            ..
        } = &other.body
        else {
            continue;
        };
        let Ok(Some(other_cover)) = other.coverage() else {
            return plain();
        };
        match cover.intersection(&other_cover) {
            Ok(area) if !area.is_empty() && area.area() > 0.0 => {
                let mut holes = knockouts.clone();
                if !holes.contains(&object.id) {
                    holes.push(object.id);
                }
                commands.push(Command::SetKnockouts {
                    id: other.id,
                    knockouts: holes,
                });
                under.push(other.id);
            }
            Ok(_) => {}
            Err(_) => return plain(),
        }
    }
    if under.is_empty() {
        plain()
    } else {
        Addition {
            command: Command::Batch(commands),
            effect: AutoEffect::Holes { under },
        }
    }
}

/// Unisci: the command that joins the fills `ids` (see the module contract).
///
/// # Errors
///
/// The [`Refusal`] with its reason.
pub fn merge_command(doc: &Document, ids: &[ObjectId]) -> Result<Command, Refusal> {
    if ids.len() < 2 || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
        return Err(Refusal::WrongCount);
    }
    let selected: Vec<&Object> = doc.objects.iter().filter(|o| ids.contains(&o.id)).collect();
    if selected.len() != ids.len() {
        return Err(Refusal::NotAFill(
            *ids.iter()
                .find(|id| doc.object(**id).is_none())
                .unwrap_or(&ids[0]),
        ));
    }
    let mut joined = Vec::new();
    for (i, object) in selected.iter().enumerate() {
        let ObjectBody::Shape {
            shape,
            stitch: StitchSpec::Fill(_),
            contours,
            knockouts,
        } = &object.body
        else {
            return Err(Refusal::NotAFill(object.id));
        };
        if !shape.closed {
            return Err(Refusal::Open(object.id));
        }
        if i == 0 {
            joined.clone_from(contours);
            continue;
        }
        if !knockouts.is_empty() || contours.iter().any(|c| c.role == ContourRole::Cut) {
            return Err(Refusal::HasContours(object.id));
        }
        joined.push(Contour {
            shape: shape.clone(),
            role: ContourRole::Add,
        });
        joined.extend(contours.iter().cloned());
    }
    let first = selected[0].id;
    let removed: Vec<_> = selected.iter().skip(1).map(|o| o.id).collect();
    let mut commands = vec![Command::SetContours {
        id: first,
        contours: joined,
    }];
    commands.extend(rewrite_holes(doc, &removed, Some(first)));
    commands.push(Command::RemoveObjects { ids: removed });
    Ok(Command::Batch(commands))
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
    if top == bottom {
        return Err(Refusal::WrongCount);
    }
    let upper = doc.object(top).ok_or(Refusal::NotAFill(top))?;
    let lower = doc.object(bottom).ok_or(Refusal::NotAFill(bottom))?;
    let ObjectBody::Shape {
        shape,
        contours,
        knockouts,
        ..
    } = &upper.body
    else {
        return Err(Refusal::NotAFill(top));
    };
    if !shape.closed {
        return Err(Refusal::Open(top));
    }
    if !contours.is_empty() || !knockouts.is_empty() {
        return Err(Refusal::HasContours(top));
    }
    let ObjectBody::Shape {
        stitch: StitchSpec::Fill(_),
        contours: existing,
        ..
    } = &lower.body
    else {
        return Err(Refusal::NotAFill(bottom));
    };
    let a = upper
        .coverage()
        .map_err(Refusal::Geometry)?
        .ok_or(Refusal::NotAFill(top))?;
    let b = lower
        .coverage()
        .map_err(Refusal::Geometry)?
        .ok_or(Refusal::NotAFill(bottom))?;
    if a.intersection(&b).map_err(Refusal::Geometry)?.area() <= 0.0 {
        return Err(Refusal::NoOverlap);
    }
    let mut contours = existing.clone();
    contours.push(Contour {
        shape: shape.clone(),
        role: ContourRole::Cut,
    });
    let mut commands = vec![Command::SetContours {
        id: bottom,
        contours,
    }];
    commands.extend(rewrite_holes(doc, &[top], None));
    commands.push(Command::RemoveObjects { ids: vec![top] });
    Ok(Command::Batch(commands))
}

fn rewrite_holes(
    doc: &Document,
    removed: &[ObjectId],
    replacement: Option<ObjectId>,
) -> Vec<Command> {
    let mut commands = Vec::new();
    for object in &doc.objects {
        if removed.contains(&object.id) {
            continue;
        }
        let ObjectBody::Shape { knockouts, .. } = &object.body else {
            continue;
        };
        if !knockouts.iter().any(|id| removed.contains(id)) {
            continue;
        }
        let mut updated = Vec::new();
        for id in knockouts {
            let id = if removed.contains(id) {
                replacement
            } else {
                Some(*id)
            };
            if let Some(id) = id
                && id != object.id
                && !updated.contains(&id)
            {
                updated.push(id);
            }
        }
        commands.push(Command::SetKnockouts {
            id: object.id,
            knockouts: updated,
        });
    }
    commands
}
