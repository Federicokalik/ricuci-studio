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

use crate::document::{DocSettings, Document, HoopSize};
use crate::machine::Thread;
use crate::object::{
    BlockPoint, Contour, FontRef, Node, Object, ObjectBody, ObjectId, Shape, StitchSpec, TextSpec,
    TextStitch,
};
use crate::production::Production;
use crate::transform::TransformOp;
use std::collections::{HashMap, HashSet};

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
    /// Replaces the more contours of a fill shape (merge, subtract, the hole
    /// of a ring, the Nodes tool on a contour; ADR 0017, point 1).
    SetContours {
        /// A fill shape object.
        id: ObjectId,
        /// The new contours, closed.
        contours: Vec<Contour>,
    },
    /// Replaces the knockouts of a fill shape (ADR 0017, point 2).
    SetKnockouts {
        /// A fill shape object.
        id: ObjectId,
        /// The objects above whose cover is cut, each once, not `id`.
        knockouts: Vec<ObjectId>,
    },
    /// Changes the settings of the document (the switches of the check).
    SetSettings {
        /// The new settings.
        settings: DocSettings,
    },
    /// Changes the production data: fabric and work sheet fields
    /// (ADR 0023, point 6).
    SetProduction {
        /// The new data.
        production: Production,
    },
    /// Replaces the records of a stitch block (a trim added by the check).
    SetBlockPoints {
        /// A stitch block object.
        id: ObjectId,
        /// The new records.
        points: Vec<BlockPoint>,
    },
    /// Replaces the text and the stitches of a text object (ADR 0019, the
    /// lettering page); the placement stays.
    SetText {
        /// A text object.
        id: ObjectId,
        /// What is written and how.
        spec: TextSpec,
        /// How the letters are sewn.
        stitch: TextStitch,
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
    /// Replaces the whole document with a version of it (ADR 0028, point 7);
    /// its inverse carries the document it replaced.
    Restore {
        /// The document to restore; it must pass validation.
        document: Box<Document>,
    },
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
    /// More contours of a shape.
    Contours,
    /// Holes under the shapes above (automatic or from the check).
    Holes,
    /// Objects joined into one (automatic, Unisci or the check).
    Merge,
    /// A shape cut out of another (Sottrai).
    Subtract,
    /// Document settings.
    Settings,
    /// Fabric and work sheet fields.
    Production,
    /// One correction of the check.
    Fix,
    /// Every correction of the check («Correggi tutto»).
    FixAll,
    /// A text edited on the lettering page.
    Text,
    /// A version restored from the history (ADR 0028).
    Restore,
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
            Self::SetContours { .. } => CommandKind::Contours,
            Self::SetKnockouts { .. } => CommandKind::Holes,
            Self::SetSettings { .. } => CommandKind::Settings,
            Self::SetProduction { .. } => CommandKind::Production,
            Self::SetBlockPoints { .. } => CommandKind::Fix,
            Self::SetText { .. } => CommandKind::Text,
            Self::ReplaceObjects { .. } | Self::SetNextId(_) => CommandKind::Edit,
            Self::Batch(commands) => commands.first().map_or(CommandKind::Edit, Self::kind),
            Self::Restore { .. } => CommandKind::Restore,
        }
    }

    /// Estimated memory the command holds, bytes: the command itself and
    /// its objects, nodes, records, ids and texts, counted by length (the
    /// size limit of [`crate::History`]).
    #[must_use]
    pub(crate) fn held_bytes(&self) -> usize {
        let ids = |ids: &[ObjectId]| ids.len().saturating_mul(size_of::<ObjectId>());
        let own = size_of::<Self>();
        let inner = match self {
            Self::AddObjects { objects, .. } | Self::ReplaceObjects { objects } => objects
                .iter()
                .fold(0usize, |sum, o| sum.saturating_add(object_bytes(o))),
            Self::RemoveObjects { ids: list }
            | Self::Transform { ids: list, .. }
            | Self::SetStitch { ids: list, .. }
            | Self::Reorder { order: list }
            | Self::SetKnockouts {
                knockouts: list, ..
            } => ids(list),
            Self::SetThread { ids: list, thread } => ids(list).saturating_add(thread_bytes(thread)),
            Self::SetNodes { nodes, .. } => nodes.len().saturating_mul(size_of::<Node>()),
            Self::Rename { name, .. } => name.len(),
            Self::SetHoop { hoop } => hoop.name.as_ref().map_or(0, String::len),
            Self::SetContours { contours, .. } => contours_bytes(contours),
            Self::SetBlockPoints { points, .. } => {
                points.len().saturating_mul(size_of::<BlockPoint>())
            }
            Self::SetText { spec, .. } => spec.text.len().saturating_add(font_bytes(&spec.font)),
            Self::SetProduction { production } => production.text_bytes(),
            Self::SetSettings { .. } | Self::SetNextId(_) => 0,
            Self::Batch(commands) => commands
                .iter()
                .fold(0usize, |sum, c| sum.saturating_add(c.held_bytes())),
            Self::Restore { document } => document
                .objects
                .iter()
                .fold(document.production.text_bytes(), |sum, o| {
                    sum.saturating_add(object_bytes(o))
                }),
        };
        own.saturating_add(inner)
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
            let lookup: HashMap<_, _> = doc
                .objects
                .iter()
                .enumerate()
                .map(|(i, o)| (o.id, i))
                .collect();
            let mut seen = HashSet::new();
            ids.iter()
                .map(|id| {
                    if !seen.insert(*id) {
                        return Err(E::DuplicateId(*id));
                    }
                    lookup.get(id).copied().ok_or(E::UnknownObject(*id))
                })
                .collect()
        }
        fn sizes(object: &Object) -> (usize, usize) {
            match &object.body {
                ObjectBody::Shape { .. } => (object.node_count(), 0),
                ObjectBody::StitchBlock { points, .. } => (0, points.len()),
                ObjectBody::Text(_) => (0, 0),
            }
        }
        fn check_sizes(nodes: usize, points: usize) -> Result<(), E> {
            if nodes > crate::document::MAX_NODES || points > crate::document::MAX_BLOCK_POINTS {
                Err(E::TooManyNodes)
            } else {
                Ok(())
            }
        }
        /// The texts of `doc` stay within the limits once `new` takes the
        /// place of the objects `old`.
        fn check_texts(doc: &Document, old: &HashSet<ObjectId>, new: &[Object]) -> Result<(), E> {
            if !new.iter().any(|o| matches!(o.body, ObjectBody::Text(_))) {
                return Ok(());
            }
            let kept = doc.objects.iter().filter(|o| !old.contains(&o.id));
            crate::validate::texts(kept.chain(new))
        }
        fn replace(doc: &mut Document, positions: Vec<usize>, objects: Vec<Object>) -> Command {
            let old = positions
                .into_iter()
                .zip(objects)
                .map(|(i, object)| std::mem::replace(&mut doc.objects[i], object))
                .collect();
            Command::ReplaceObjects { objects: old }
        }
        match self {
            Self::Batch(commands) => {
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
                Ok(Self::Batch(inverses))
            }
            Self::Restore { document } => {
                crate::validate::document(document)?;
                let old = std::mem::replace(doc, (**document).clone());
                Ok(Self::Restore {
                    document: Box::new(old),
                })
            }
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
                let (mut nodes, mut points) = (doc.node_count(), doc.block_point_count());
                let mut next_id = doc.next_id;
                for object in objects {
                    if !seen.insert(object.id) {
                        return Err(E::DuplicateId(object.id));
                    }
                    let (n, p) = sizes(object);
                    nodes = nodes.saturating_add(n);
                    points = points.saturating_add(p);
                    check_sizes(nodes, points)?;
                    crate::validate::object(object)?;
                    next_id = next_id.max(
                        object
                            .id
                            .0
                            .checked_add(1)
                            .ok_or(E::InvalidParameter("next_id"))?,
                    );
                }
                check_texts(doc, &HashSet::new(), objects)?;
                let inverse = Self::Batch(vec![
                    Self::RemoveObjects {
                        ids: objects.iter().map(|o| o.id).collect(),
                    },
                    Self::SetNextId(doc.next_id),
                ]);
                let additions: Vec<_> = objects.to_vec();
                doc.objects.splice(*index..*index, additions);
                doc.next_id = next_id;
                Ok(inverse)
            }
            Self::RemoveObjects { ids } => {
                let mut positions = indices(doc, ids)?;
                positions.sort_unstable();
                let mut selected = positions.into_iter().peekable();
                let mut kept = Vec::with_capacity(doc.objects.len() - ids.len());
                let mut removed = Vec::with_capacity(ids.len());
                for (index, object) in std::mem::take(&mut doc.objects).into_iter().enumerate() {
                    if selected.peek() == Some(&index) {
                        selected.next();
                        removed.push(Self::AddObjects {
                            index,
                            objects: vec![object],
                        });
                    } else {
                        kept.push(object);
                    }
                }
                doc.objects = kept;
                Ok(Self::Batch(removed))
            }
            Self::Transform { ids, op } => {
                let positions = indices(doc, ids)?;
                let objects = positions
                    .iter()
                    .map(|&i| doc.objects[i].transformed(op))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(replace(doc, positions, objects))
            }
            Self::SetNodes { id, nodes, closed } => {
                let positions = indices(doc, &[*id])?;
                let i = positions[0];
                let ObjectBody::Shape { shape, .. } = &doc.objects[i].body else {
                    return Err(E::NotAShape(*id));
                };
                check_sizes(
                    doc.node_count()
                        .saturating_sub(shape.nodes.len())
                        .saturating_add(nodes.len()),
                    doc.block_point_count(),
                )?;
                let mut object = doc.objects[i].clone();
                if let ObjectBody::Shape { shape, .. } = &mut object.body {
                    *shape = Shape {
                        nodes: nodes.clone(),
                        closed: *closed,
                    };
                }
                crate::validate::object(&object)?;
                Ok(replace(doc, positions, vec![object]))
            }
            Self::SetStitch { ids, stitch } => {
                let positions = indices(doc, ids)?;
                crate::validate::stitch(stitch)?;
                let mut objects = Vec::with_capacity(positions.len());
                for &i in &positions {
                    let mut object = doc.objects[i].clone();
                    let ObjectBody::Shape {
                        stitch: current, ..
                    } = &mut object.body
                    else {
                        return Err(E::NotAShape(object.id));
                    };
                    *current = *stitch;
                    crate::validate::object(&object)?;
                    objects.push(object);
                }
                Ok(replace(doc, positions, objects))
            }
            Self::SetThread { ids, thread } => {
                let positions = indices(doc, ids)?;
                crate::validate::thread(thread)?;
                let mut objects = Vec::with_capacity(positions.len());
                for &i in &positions {
                    let mut object = doc.objects[i].clone();
                    object.thread = Some(thread.clone());
                    crate::validate::object(&object)?;
                    objects.push(object);
                }
                Ok(replace(doc, positions, objects))
            }
            Self::Rename { id, name } => {
                let i = indices(doc, &[*id])?[0];
                if name.len() > crate::validate::MAX_TEXT_BYTES {
                    return Err(E::InvalidParameter("text"));
                }
                let old = std::mem::replace(&mut doc.objects[i].name, name.clone());
                Ok(Self::Rename { id: *id, name: old })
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
                let mut at_position: Vec<usize> = (0..positions.len()).collect();
                let mut position_of = at_position.clone();
                for (target, &original) in positions.iter().enumerate() {
                    let current = position_of[original];
                    let displaced = at_position[target];
                    doc.objects.swap(target, current);
                    at_position.swap(target, current);
                    position_of[original] = target;
                    position_of[displaced] = current;
                }
                Ok(Self::Reorder { order: old })
            }
            Self::SetHoop { hoop } => {
                let max = 2.0 * ricuci_stitch::MAX_COORDINATE_MM;
                if !hoop.width_mm.is_finite()
                    || !hoop.height_mm.is_finite()
                    || hoop.width_mm < f64::MIN_POSITIVE
                    || hoop.height_mm < f64::MIN_POSITIVE
                    || hoop.width_mm > max
                    || hoop.height_mm > max
                {
                    return Err(E::InvalidParameter("hoop"));
                }
                if hoop
                    .name
                    .as_ref()
                    .is_some_and(|s| s.len() > crate::validate::MAX_TEXT_BYTES)
                {
                    return Err(E::InvalidParameter("text"));
                }
                let old = std::mem::replace(&mut doc.hoop, hoop.clone());
                Ok(Self::SetHoop { hoop: old })
            }
            Self::ReplaceObjects { objects } => {
                if objects.len() > crate::document::MAX_OBJECTS {
                    return Err(E::TooManyObjects);
                }
                let ids: Vec<_> = objects.iter().map(|o| o.id).collect();
                let positions = indices(doc, &ids)?;
                let (mut nodes, mut points) = (doc.node_count(), doc.block_point_count());
                for &i in &positions {
                    let (n, p) = sizes(&doc.objects[i]);
                    nodes -= n;
                    points -= p;
                }
                for object in objects {
                    let (n, p) = sizes(object);
                    nodes = nodes.saturating_add(n);
                    points = points.saturating_add(p);
                    check_sizes(nodes, points)?;
                    crate::validate::object(object)?;
                }
                check_texts(doc, &ids.iter().copied().collect(), objects)?;
                Ok(replace(doc, positions, objects.clone()))
            }
            Self::SetContours { id, contours } => {
                let positions = indices(doc, &[*id])?;
                let i = positions[0];
                let mut object = doc.objects[i].clone();
                let old_nodes = object.node_count();
                let ObjectBody::Shape { contours: c, .. } = &mut object.body else {
                    return Err(E::NotAShape(*id));
                };
                c.clone_from(contours);
                check_sizes(
                    doc.node_count()
                        .saturating_sub(old_nodes)
                        .saturating_add(object.node_count()),
                    doc.block_point_count(),
                )?;
                crate::validate::object(&object)?;
                Ok(replace(doc, positions, vec![object]))
            }
            Self::SetKnockouts { id, knockouts } => {
                let positions = indices(doc, &[*id])?;
                let mut object = doc.objects[positions[0]].clone();
                let ObjectBody::Shape { knockouts: k, .. } = &mut object.body else {
                    return Err(E::NotAShape(*id));
                };
                k.clone_from(knockouts);
                crate::validate::object(&object)?;
                Ok(replace(doc, positions, vec![object]))
            }
            Self::SetSettings { settings } => {
                crate::validate::settings(settings)?;
                let old = std::mem::replace(&mut doc.settings, *settings);
                Ok(Self::SetSettings { settings: old })
            }
            Self::SetProduction { production } => {
                crate::validate::production(production)?;
                let old = std::mem::replace(&mut doc.production, production.clone());
                Ok(Self::SetProduction { production: old })
            }
            Self::SetBlockPoints { id, points } => {
                let positions = indices(doc, &[*id])?;
                let mut object = doc.objects[positions[0]].clone();
                let ObjectBody::StitchBlock { points: p, .. } = &mut object.body else {
                    return Err(E::NotAStitchBlock(*id));
                };
                let old_points = p.len();
                p.clone_from(points);
                check_sizes(
                    doc.node_count(),
                    doc.block_point_count()
                        .saturating_sub(old_points)
                        .saturating_add(points.len()),
                )?;
                crate::validate::object(&object)?;
                Ok(replace(doc, positions, vec![object]))
            }
            Self::SetText { id, spec, stitch } => {
                let positions = indices(doc, &[*id])?;
                let mut object = doc.objects[positions[0]].clone();
                let ObjectBody::Text(text) = &mut object.body else {
                    return Err(E::NotAText(*id));
                };
                text.spec.clone_from(spec);
                text.stitch = *stitch;
                crate::validate::object(&object)?;
                check_texts(doc, &HashSet::from([*id]), std::slice::from_ref(&object))?;
                Ok(replace(doc, positions, vec![object]))
            }
            Self::SetNextId(value) => {
                if doc.objects.iter().any(|o| o.id.0 >= *value) {
                    return Err(E::InvalidParameter("next_id"));
                }
                let old = std::mem::replace(&mut doc.next_id, *value);
                Ok(Self::SetNextId(old))
            }
        }
    }
}

/// Estimated memory of the texts of a thread, bytes.
fn thread_bytes(thread: &Thread) -> usize {
    [
        &thread.catalog,
        &thread.description,
        &thread.brand,
        &thread.chart,
    ]
    .into_iter()
    .flatten()
    .fold(0usize, |sum, text| sum.saturating_add(text.len()))
}

/// Estimated memory of contours, bytes.
fn contours_bytes(contours: &[Contour]) -> usize {
    contours.iter().fold(0usize, |sum, c| {
        sum.saturating_add(size_of::<Contour>())
            .saturating_add(c.shape.nodes.len().saturating_mul(size_of::<Node>()))
    })
}

/// Texts of a font reference, bytes.
fn font_bytes(font: &FontRef) -> usize {
    match font {
        FontRef::Builtin(_) => 0,
        FontRef::Library {
            key, family, url, ..
        } => key
            .len()
            .saturating_add(family.len())
            .saturating_add(url.len()),
        FontRef::Local { family, .. } => family.len(),
    }
}

/// Estimated memory of an object, bytes.
fn object_bytes(object: &Object) -> usize {
    let body = match &object.body {
        ObjectBody::Shape {
            shape,
            contours,
            knockouts,
            ..
        } => shape
            .nodes
            .len()
            .saturating_mul(size_of::<Node>())
            .saturating_add(contours_bytes(contours))
            .saturating_add(knockouts.len().saturating_mul(size_of::<ObjectId>())),
        ObjectBody::StitchBlock { points, .. } => {
            points.len().saturating_mul(size_of::<BlockPoint>())
        }
        ObjectBody::Text(t) => t.spec.text.len().saturating_add(font_bytes(&t.spec.font)),
    };
    size_of::<Object>()
        .saturating_add(object.name.len())
        .saturating_add(object.thread.as_ref().map_or(0, thread_bytes))
        .saturating_add(body)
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
    /// The object is a shape, and the command needs a stitch block.
    NotAStitchBlock(ObjectId),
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
    /// The object is not a text.
    NotAText(ObjectId),
    /// A text only moves, rotates and scales proportionally (ADR 0019,
    /// point 7): free scaling and mirroring are refused.
    TextTransform(ObjectId),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownObject(id) => write!(f, "no object with id {}", id.0),
            Self::DuplicateId(id) => write!(f, "id {} is already used", id.0),
            Self::IndexOutOfRange => f.write_str("insertion index out of range"),
            Self::InvalidOrder => f.write_str("the order is not a permutation of the objects"),
            Self::NotAShape(id) => write!(f, "object {} is not a shape", id.0),
            Self::NotAStitchBlock(id) => write!(f, "object {} is not a stitch block", id.0),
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
            Self::NotAText(id) => write!(f, "object {} is not a text", id.0),
            Self::TextTransform(id) => write!(
                f,
                "object {} is a text: it only moves, rotates and scales proportionally",
                id.0
            ),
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
