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
use crate::object::{Node, Object, ObjectId, StitchSpec};
use crate::transform::TransformOp;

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
        let _ = doc;
        Err(CommandError::NotImplemented)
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
