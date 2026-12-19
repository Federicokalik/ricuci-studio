// SPDX-License-Identifier: AGPL-3.0-or-later

//! Commands: every change of the document goes through one, so that it can be
//! undone (ADR 0006, ADR 0013 point 5).
//!
//! # Contract
//!
//! - [`Command::apply`] changes the document and returns the inverse command.
//! - On error the document is unchanged.
//! - The inverse restores the exact values: for a change of geometry or
//!   parameters it is a [`Command::ReplaceObjects`] with the objects as they
//!   were, never the opposite operation (adding and then subtracting a
//!   distance does not always give the same `f64`).
//! - Applying the same command to the same document gives the same document,
//!   bit for bit (ADR 0006).

use std::fmt;

use crate::document::{Document, HoopSize};
use crate::machine::Thread;
use crate::object::{Node, Object, ObjectBody, ObjectId, Shape, StitchSpec};
use crate::transform::TransformOp;
use std::collections::HashSet;

/// One change of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Inserts `objects` at `index` of the sewing order, in their order. Their
    /// ids must be new; [`Document::next_id`] moves past the largest.
    AddObjects {
        /// Position of the first new object, at most the number of objects.
        index: usize,
        /// The objects, with their ids ([`Document::new_ids`]).
        objects: Vec<Object>,
    },
    /// Removes the objects.
    RemoveObjects {
        /// Objects to remove, each once.
        ids: Vec<ObjectId>,
    },
    /// Moves, scales, rotates or mirrors the objects (ADR 0013, point 6).
    Transform {
        /// Objects to transform.
        ids: Vec<ObjectId>,
        /// The operation.
        op: TransformOp,
    },
    /// Replaces the nodes of a shape (Nodes tool, drawing).
    SetNodes {
        /// A shape object.
        id: ObjectId,
        /// The new nodes.
        nodes: Vec<Node>,
        /// The shape is closed.
        closed: bool,
    },
    /// Gives the shapes a stitch type with its parameters.
    SetStitch {
        /// Shape objects.
        ids: Vec<ObjectId>,
        /// Type and parameters; a fill needs closed shapes.
        stitch: StitchSpec,
    },
    /// Gives the objects a thread.
    SetThread {
        /// Objects.
        ids: Vec<ObjectId>,
        /// The thread.
        thread: Thread,
    },
    /// Renames an object.
    Rename {
        /// The object.
        id: ObjectId,
        /// The new name.
        name: String,
    },
    /// Changes the sewing order.
    Reorder {
        /// Every id of the document, each once, in the new order.
        order: Vec<ObjectId>,
    },
    /// Changes the hoop.
    SetHoop {
        /// The new hoop.
        hoop: HoopSize,
    },
    /// Replaces objects by id with the given copies: the inverse of the
    /// changes of geometry and parameters.
    ReplaceObjects {
        /// Objects whose id is in the document.
        objects: Vec<Object>,
    },
    /// Sets [`Document::next_id`]: the inverse of [`Command::AddObjects`]
    /// carries it, so that Undo gives back the same document.
    SetNextId(u64),
    /// Several commands as one step, in order. If one fails, the ones before
    /// it are undone and the document is unchanged.
    Batch(Vec<Command>),
}

/// The label of a step of the history. The app translates it
/// (`undo.<kind>` in the catalogue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandKind {
    /// New objects (drawing, shapes).
    Add,
    /// Copies of objects.
    Duplicate,
    /// Pasted objects.
    Paste,
    /// Deleted objects.
    Remove,
    /// Moved objects.
    Move,
    /// Resized objects.
    Scale,
    /// Rotated objects.
    Rotate,
    /// Mirrored objects.
    Mirror,
    /// Edited nodes.
    EditNodes,
    /// Stitch type or parameters.
    Stitch,
    /// Quality preset.
    Quality,
    /// Thread.
    Thread,
    /// Name.
    Rename,
    /// Sewing order.
    Reorder,
    /// Hoop.
    Hoop,
    /// Anything else (inverses, batches).
    Edit,
}

impl Command {
    /// The default label of the command.
    #[must_use]
    pub fn kind(&self) -> CommandKind {
        match self {
            Self::AddObjects { .. } => CommandKind::Add,
            Self::RemoveObjects { .. } => CommandKind::Remove,
            Self::Transform { op, .. } => match op {
                TransformOp::Translate(_) => CommandKind::Move,
                TransformOp::Scale { .. } => CommandKind::Scale,
                TransformOp::Rotate { .. } => CommandKind::Rotate,
                TransformOp::Mirror { .. } => CommandKind::Mirror,
            },
            Self::SetNodes { .. } => CommandKind::EditNodes,
            Self::SetStitch { .. } => CommandKind::Stitch,
            Self::SetThread { .. } => CommandKind::Thread,
            Self::Rename { .. } => CommandKind::Rename,
            Self::Reorder { .. } => CommandKind::Reorder,
            Self::SetHoop { .. } => CommandKind::Hoop,
            Self::ReplaceObjects { .. } | Self::SetNextId(_) => CommandKind::Edit,
            Self::Batch(commands) => commands.first().map_or(CommandKind::Edit, Self::kind),
        }
    }

    /// Applies the command and returns its inverse.
    ///
    /// # Errors
    ///
    /// [`CommandError`] when the command does not fit the document; the
    /// document is then unchanged.
    pub fn apply(&self, doc: &mut Document) -> Result<Self, CommandError> {
        use CommandError as E;
        fn indices(doc: &Document, ids: &[ObjectId]) -> Result<Vec<usize>, E> {
            if ids.is_empty() {
                return Err(E::Empty);
            }
            let mut seen = HashSet::new();
            ids.iter()
                .map(|id| {
                    if !seen.insert(*id) {
                        return Err(E::DuplicateId(*id));
                    }
                    doc.index_of(*id).ok_or(E::UnknownObject(*id))
                })
                .collect()
        }
        if let Self::Batch(commands) = self {
            if commands.is_empty() {
                return Err(E::Empty);
            }
            let mut inverses = Vec::new();
            for command in commands {
                match command.apply(doc) {
                    Ok(inverse) => inverses.push(inverse),
                    Err(error) => {
                        for inverse in inverses.iter().rev() {
                            inverse.apply(doc)?;
                        }
                        return Err(error);
                    }
                }
            }
            inverses.reverse();
            return Ok(Self::Batch(inverses));
        }
        crate::validate::document(doc)?;
        let sizes = |object: &Object| match &object.body {
            ObjectBody::Shape { shape, .. } => (shape.nodes.len(), 0),
            ObjectBody::StitchBlock { points, .. } => (0, points.len()),
        };
        let (mut nodes, mut points) = (doc.node_count(), doc.block_point_count());
        match self {
            Self::AddObjects { objects, .. } => {
                if objects.len() > crate::document::MAX_OBJECTS.saturating_sub(doc.objects.len()) {
                    return Err(E::TooManyObjects);
                }
                for object in objects {
                    let (n, p) = sizes(object);
                    nodes = nodes.saturating_add(n);
                    points = points.saturating_add(p);
                }
            }
            Self::ReplaceObjects { objects } => {
                if objects.len() > crate::document::MAX_OBJECTS {
                    return Err(E::TooManyObjects);
                }
                let ids: Vec<_> = objects.iter().map(|o| o.id).collect();
                let positions = indices(doc, &ids)?;
                for (i, object) in positions.into_iter().zip(objects) {
                    let (old_n, old_p) = sizes(&doc.objects[i]);
                    let (n, p) = sizes(object);
                    nodes = nodes.saturating_sub(old_n).saturating_add(n);
                    points = points.saturating_sub(old_p).saturating_add(p);
                }
            }
            Self::SetNodes {
                id,
                nodes: new_nodes,
                ..
            } => {
                if let Some(object) = doc.object(*id) {
                    let (old, _) = sizes(object);
                    nodes = nodes.saturating_sub(old).saturating_add(new_nodes.len());
                }
            }
            Self::Rename { name, .. } if name.len() > crate::validate::MAX_TEXT_BYTES => {
                return Err(E::InvalidParameter("text"));
            }
            Self::SetThread { thread, .. } => crate::validate::thread(thread)?,
            Self::SetHoop { hoop }
                if hoop
                    .name
                    .as_ref()
                    .is_some_and(|s| s.len() > crate::validate::MAX_TEXT_BYTES) =>
            {
                return Err(E::InvalidParameter("text"));
            }
            _ => {}
        }
        if nodes > crate::document::MAX_NODES || points > crate::document::MAX_BLOCK_POINTS {
            return Err(E::TooManyNodes);
        }
        let mut next = doc.clone();
        let inverse = match self {
            Self::AddObjects { index, objects } => {
                if objects.is_empty() {
                    return Err(E::Empty);
                }
                if *index > doc.objects.len() {
                    return Err(E::IndexOutOfRange);
                }
                if objects.len() > crate::document::MAX_OBJECTS.saturating_sub(doc.objects.len()) {
                    return Err(E::TooManyObjects);
                }
                let mut seen: HashSet<_> = doc.objects.iter().map(|o| o.id).collect();
                let mut max = doc.next_id;
                for o in objects {
                    if !seen.insert(o.id) {
                        return Err(E::DuplicateId(o.id));
                    }
                    crate::validate::object(o)?;
                    max = max.max(
                        o.id.0
                            .checked_add(1)
                            .ok_or(E::InvalidParameter("next_id"))?,
                    );
                }
                next.objects.splice(*index..*index, objects.iter().cloned());
                next.next_id = max;
                Self::Batch(vec![
                    Self::RemoveObjects {
                        ids: objects.iter().map(|o| o.id).collect(),
                    },
                    Self::SetNextId(doc.next_id),
                ])
            }
            Self::RemoveObjects { ids } => {
                let mut positions = indices(doc, ids)?;
                positions.sort_unstable();
                let inverse = positions
                    .iter()
                    .map(|&i| Self::AddObjects {
                        index: i,
                        objects: vec![doc.objects[i].clone()],
                    })
                    .collect();
                for i in positions.into_iter().rev() {
                    next.objects.remove(i);
                }
                Self::Batch(inverse)
            }
            Self::Transform { ids, op } => {
                let positions = indices(doc, ids)?;
                let mut old = Vec::new();
                for i in positions {
                    old.push(doc.objects[i].clone());
                    next.objects[i] = doc.objects[i].transformed(op)?;
                }
                Self::ReplaceObjects { objects: old }
            }
            Self::SetNodes { id, nodes, closed } => {
                let i = indices(doc, &[*id])?[0];
                if nodes.len() > crate::document::MAX_NODES {
                    return Err(E::TooManyNodes);
                }
                let ObjectBody::Shape { shape, .. } = &mut next.objects[i].body else {
                    return Err(E::NotAShape(*id));
                };
                *shape = Shape {
                    nodes: nodes.clone(),
                    closed: *closed,
                };
                crate::validate::object(&next.objects[i])?;
                Self::ReplaceObjects {
                    objects: vec![doc.objects[i].clone()],
                }
            }
            Self::SetStitch { ids, stitch } => {
                let positions = indices(doc, ids)?;
                crate::validate::stitch(stitch)?;
                let mut old = Vec::new();
                for i in positions {
                    let ObjectBody::Shape {
                        stitch: current, ..
                    } = &mut next.objects[i].body
                    else {
                        return Err(E::NotAShape(doc.objects[i].id));
                    };
                    *current = *stitch;
                    crate::validate::object(&next.objects[i])?;
                    old.push(doc.objects[i].clone());
                }
                Self::ReplaceObjects { objects: old }
            }
            Self::SetThread { ids, thread } => {
                let positions = indices(doc, ids)?;
                crate::validate::thread(thread)?;
                let mut old = Vec::new();
                for i in positions {
                    old.push(doc.objects[i].clone());
                    next.objects[i].thread = Some(thread.clone());
                    crate::validate::object(&next.objects[i])?;
                }
                Self::ReplaceObjects { objects: old }
            }
            Self::Rename { id, name } => {
                let i = indices(doc, &[*id])?[0];
                next.objects[i].name.clone_from(name);
                crate::validate::object(&next.objects[i])?;
                Self::Rename {
                    id: *id,
                    name: doc.objects[i].name.clone(),
                }
            }
            Self::Reorder { order } => {
                if order.is_empty() {
                    return Err(E::Empty);
                }
                if order.len() != doc.objects.len() {
                    return Err(E::InvalidOrder);
                }
                let positions = indices(doc, order).map_err(|_| E::InvalidOrder)?;
                let old = doc.objects.iter().map(|o| o.id).collect();
                next.objects = positions
                    .into_iter()
                    .map(|i| doc.objects[i].clone())
                    .collect();
                Self::Reorder { order: old }
            }
            Self::SetHoop { hoop } => {
                next.hoop = hoop.clone();
                Self::SetHoop {
                    hoop: doc.hoop.clone(),
                }
            }
            Self::ReplaceObjects { objects } => {
                let ids: Vec<_> = objects.iter().map(|o| o.id).collect();
                let positions = indices(doc, &ids)?;
                let mut old = Vec::new();
                for (i, object) in positions.into_iter().zip(objects) {
                    crate::validate::object(object)?;
                    old.push(doc.objects[i].clone());
                    next.objects[i] = object.clone();
                }
                Self::ReplaceObjects { objects: old }
            }
            Self::SetNextId(value) => {
                next.next_id = *value;
                Self::SetNextId(doc.next_id)
            }
            Self::Batch(_) => return Err(E::Empty),
        };
        crate::validate::document(&next)?;
        *doc = next;
        Ok(inverse)
    }
}

/// Why a command was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandError {
    /// No object with this id.
    UnknownObject(ObjectId),
    /// The id is already in the document, or twice in the command.
    DuplicateId(ObjectId),
    /// The insertion index is past the end.
    IndexOutOfRange,
    /// The order is not a permutation of the document's objects.
    InvalidOrder,
    /// The object is a stitch block, and the command needs a shape.
    NotAShape(ObjectId),
    /// The stitch type does not suit the shape (a fill on an open shape).
    StitchNotAllowed(ObjectId),
    /// Stitch blocks cannot be scaled: the density would change.
    ScaleStitchBlock(ObjectId),
    /// A shape needs at least two nodes, three if closed.
    TooFewNodes,
    /// A parameter is out of range, zero, negative or not finite.
    InvalidParameter(&'static str),
    /// A coordinate is not finite or beyond
    /// [`ricuci_stitch::MAX_COORDINATE_MM`].
    OutOfRange,
    /// More than [`crate::MAX_OBJECTS`] objects.
    TooManyObjects,
    /// More than [`crate::MAX_NODES`] nodes.
    TooManyNodes,
    /// The command has no objects to work on.
    Empty,
    /// Not written yet (P5 contract skeleton).
    NotImplemented,
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownObject(id) => write!(f, "no object with id {}", id.0),
            Self::DuplicateId(id) => write!(f, "id {} is already used", id.0),
            Self::IndexOutOfRange => f.write_str("insertion index out of range"),
            Self::InvalidOrder => f.write_str("the order is not a permutation of the objects"),
            Self::NotAShape(id) => write!(f, "object {} is not a shape", id.0),
            Self::StitchNotAllowed(id) => {
                write!(f, "the stitch type does not suit object {}", id.0)
            }
            Self::ScaleStitchBlock(id) => {
                write!(f, "object {} is a stitch block and cannot be scaled", id.0)
            }
            Self::TooFewNodes => f.write_str("too few nodes for a shape"),
            Self::InvalidParameter(name) => write!(f, "invalid parameter `{name}`"),
            Self::OutOfRange => f.write_str("a coordinate is out of range"),
            Self::TooManyObjects => f.write_str("too many objects"),
            Self::TooManyNodes => f.write_str("too many nodes"),
            Self::Empty => f.write_str("the command has no objects"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for CommandError {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_batch_is_refused() {
        let mut doc = Document::new();
        assert_eq!(
            Command::Batch(vec![]).apply(&mut doc),
            Err(CommandError::Empty)
        );
        assert_eq!(doc, Document::new());
    }
}
