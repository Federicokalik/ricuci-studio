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
//!   - otherwise `auto_holes`: every fill under the new fill, satin or text that it
//!     overlaps (more than touching) gets the new id among its knockouts
//!     ([`AutoEffect::Holes`]);
//!   - otherwise a plain [`Command::AddObjects`] ([`AutoEffect::None`]).
//!   - A running stitch never merges and never makes holes; a text never
//!     merges.
//!   - The command is one step of Undo: a [`Command::Batch`] when it does more
//!     than adding.
//!   - **Bounded** (third round of the P6 review, R1): only the fills whose
//!     box meets the cover of the new object are tested; the covers and the
//!     tests of two covers come from the [`StitchCache`] of the export and
//!     charge one budget of [`AUTO_WORK_UNITS`] for the whole call
//!     ([`crate::stitching`]: the same units, whatever the cache holds).
//!     Past the budget, or when the geometry refuses a shape, nothing is
//!     automatic: a plain addition.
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

use std::collections::HashMap;
use std::sync::Arc;

use ricuci_geom::BooleanError;

use crate::area::{TASK_UNITS, cover_box, reaches};
use crate::command::Command;
use crate::document::Document;
use crate::object::{Bounds, Contour, ContourRole, Object, ObjectBody, ObjectId, StitchSpec};
use crate::stitching::{Budget, Cover, Spent, StitchCache, same_stitch};

/// Units of boolean work of one addition ([`on_add`]), about 0.7 s in a
/// release build at most: the covers and tests of the fills under the new
/// object, most of them from the cache.
pub const AUTO_WORK_UNITS: u64 = 2 * TASK_UNITS;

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
/// automatic holes or merge of `doc.settings` (see the module contract);
/// the covers come from `cache`.
#[must_use]
pub fn on_add(doc: &Document, index: usize, object: Object, cache: &mut StitchCache) -> Addition {
    on_add_within(doc, index, object, cache, AUTO_WORK_UNITS)
}

/// As [`on_add`], with `units` of boolean work instead of
/// [`AUTO_WORK_UNITS`].
pub(crate) fn on_add_within(
    doc: &Document,
    index: usize,
    object: Object,
    cache: &mut StitchCache,
    units: u64,
) -> Addition {
    cache.lay_out(doc);
    let found = automatic(doc, index, &object, cache, &mut Budget::new(units));
    match found {
        Ok(Found::Merged(at)) => {
            let fill = &doc.objects[at];
            let (ObjectBody::Shape { shape, .. }, ObjectBody::Shape { contours, .. }) =
                (&object.body, &fill.body)
            else {
                return plain(index, object);
            };
            let mut joined = contours.clone();
            joined.push(Contour {
                shape: shape.clone(),
                role: ContourRole::Add,
            });
            Addition {
                command: Command::SetContours {
                    id: fill.id,
                    contours: joined,
                },
                effect: AutoEffect::Merged { into: fill.id },
            }
        }
        Ok(Found::Holes(at)) if !at.is_empty() => {
            let id = object.id;
            let mut commands = vec![Command::AddObjects {
                index,
                objects: vec![object],
            }];
            let mut under = Vec::with_capacity(at.len());
            for fill in at.into_iter().map(|i| &doc.objects[i]) {
                if let ObjectBody::Shape { knockouts, .. } = &fill.body {
                    let mut holes = knockouts.clone();
                    if !holes.contains(&id) {
                        holes.push(id);
                    }
                    commands.push(Command::SetKnockouts {
                        id: fill.id,
                        knockouts: holes,
                    });
                    under.push(fill.id);
                }
            }
            Addition {
                command: Command::Batch(commands),
                effect: AutoEffect::Holes { under },
            }
        }
        _ => plain(index, object),
    }
}

/// A plain addition.
fn plain(index: usize, object: Object) -> Addition {
    Addition {
        command: Command::AddObjects {
            index,
            objects: vec![object],
        },
        effect: AutoEffect::None,
    }
}

/// What [`automatic`] found, by place in the sewing order.
enum Found {
    /// Nothing to do.
    Nothing,
    /// The fill the new shape joins.
    Merged(usize),
    /// The fills under the new object, in sewing order.
    Holes(Vec<usize>),
}

/// Nothing automatic: the budget ran out or the geometry refused a shape.
struct Refused;

impl From<Spent> for Refused {
    fn from(_: Spent) -> Self {
        Self
    }
}

impl From<BooleanError> for Refused {
    fn from(_: BooleanError) -> Self {
        Self
    }
}

/// What the automatic holes or merge do with `object` added at `index`
/// (see the module contract).
fn automatic(
    doc: &Document,
    index: usize,
    object: &Object,
    cache: &mut StitchCache,
    budget: &mut Budget,
) -> Result<Found, Refused> {
    if !doc.settings.auto_merge && !doc.settings.auto_holes {
        return Ok(Found::Nothing);
    }
    let Some(cover) = cache.cover(object, budget)?? else {
        return Ok(Found::Nothing);
    };
    let own = cover.bounds.map(|(min, max)| Bounds { min, max });
    // The fills before the new object whose box meets its cover: the others
    // can neither touch nor overlap it.
    let mut near = Vec::new();
    for (i, other) in doc.objects.iter().enumerate().take(index) {
        if matches!(
            other.body,
            ObjectBody::Shape {
                stitch: StitchSpec::Fill(_),
                ..
            }
        ) && reaches(own, cover_box(other, cache.bounds(other)))
        {
            near.push(i);
        }
    }
    // Each cover once for both rules.
    let mut covers: HashMap<usize, Arc<Cover>> = HashMap::new();
    let mut cover_of = |i: usize, cache: &mut StitchCache, budget: &mut Budget| {
        if let Some(cover) = covers.get(&i) {
            return Ok::<_, Refused>(Some(Arc::clone(cover)));
        }
        let found = cache.cover(&doc.objects[i], budget)??;
        if let Some(cover) = &found {
            covers.insert(i, Arc::clone(cover));
        }
        Ok(found)
    };
    if doc.settings.auto_merge
        && let ObjectBody::Shape {
            stitch: stitch @ StitchSpec::Fill(_),
            contours,
            knockouts,
            ..
        } = &object.body
        && contours.is_empty()
        && knockouts.is_empty()
        && object.thread.is_some()
    {
        for &i in &near {
            let other = &doc.objects[i];
            let ObjectBody::Shape {
                stitch: other_stitch,
                ..
            } = &other.body
            else {
                continue;
            };
            if other.thread != object.thread || !same_stitch(stitch, other_stitch) {
                continue;
            }
            let Some(other_cover) = cover_of(i, cache, budget)? else {
                continue;
            };
            if cache.touch(&other_cover, &cover, budget)?? {
                return Ok(Found::Merged(i));
            }
        }
    }
    if !doc.settings.auto_holes {
        return Ok(Found::Nothing);
    }
    let mut under = Vec::new();
    for &i in &near {
        let Some(other_cover) = cover_of(i, cache, budget)? else {
            continue;
        };
        let common = cache.common(&other_cover, &cover, budget)??;
        if !common.area.is_empty() && common.area.area() > 0.0 {
            under.push(i);
        }
    }
    Ok(Found::Holes(under))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::Thread;
    use crate::object::Shape;
    use ricuci_geom::Vec2;
    use ricuci_stitch::FillParams;

    fn fill(id: u64, min: Vec2, max: Vec2, rgb: u32) -> Object {
        Object {
            id: ObjectId(id),
            name: String::new(),
            thread: Some(Thread::rgb(rgb)),
            body: ObjectBody::shape(
                Shape::rect(min, max),
                StitchSpec::Fill(FillParams::default()),
            ),
        }
    }

    /// Four fills in a row and a bar over the middle two: holes in those.
    fn row() -> (Document, Object) {
        let mut doc = Document::new();
        doc.objects = (0..4u64)
            .map(|k| {
                let x = k as f64 * 20.0;
                fill(k, Vec2::new(x, 0.0), Vec2::new(x + 15.0, 15.0), 1)
            })
            .collect();
        doc.next_id = 4;
        let bar = fill(4, Vec2::new(22.0, 5.0), Vec2::new(52.0, 10.0), 2);
        (doc, bar)
    }

    /// Past its budget an addition is plain, whatever the cache holds; with
    /// its budget it makes the holes, and only the fills near it are read.
    #[test]
    fn an_addition_has_one_budget() {
        let (doc, bar) = row();
        let mut budget = Budget::new(u64::MAX / 4);
        let effect = automatic(&doc, 4, &bar, &mut StitchCache::new(), &mut budget);
        let cost = u64::MAX / 4 - budget.left();
        assert!(matches!(effect, Ok(Found::Holes(ref at)) if at == &[1, 2]));
        let mut warm = StitchCache::new();
        for units in [cost - 1, cost, cost - 1] {
            let cold = on_add_within(&doc, 4, bar.clone(), &mut StitchCache::new(), units);
            let again = on_add_within(&doc, 4, bar.clone(), &mut warm, units);
            assert_eq!(cold, again, "{units} units");
            assert_eq!(
                cold.effect == AutoEffect::None,
                units < cost,
                "{units} units"
            );
        }
        // The fills far from the bar have no cover in the cache.
        assert!(!warm.has_cover(ObjectId(0)) && !warm.has_cover(ObjectId(3)));
        assert!(warm.has_cover(ObjectId(1)) && warm.has_cover(ObjectId(2)));
    }
}
