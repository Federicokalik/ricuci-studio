// SPDX-License-Identifier: AGPL-3.0-or-later

//! The document: objects in sewing order, hoop, texts and settings
//! (ADR 0013, point 1).

use crate::machine::DesignInfo;
use crate::object::{Object, ObjectBody, ObjectId};

/// Most objects in a document.
pub const MAX_OBJECTS: usize = 10_000;

/// Most generated records across the document.
pub const MAX_DOCUMENT_STITCHES: usize = 2_000_000;

/// Most nodes in one shape.
pub const MAX_OBJECT_NODES: usize = 5_000;

/// Largest next object id.
pub const MAX_NEXT_ID: u64 = 1 << 53;

/// Most nodes in a document, every shape together.
pub const MAX_NODES: usize = 200_000;

/// Most records in a document, every stitch block together. Same limit as the
/// app sets on opened files (P4).
pub const MAX_BLOCK_POINTS: usize = 2_000_000;

/// Hoop of the document, centred on the origin.
#[derive(Clone, Debug, PartialEq)]
pub struct HoopSize {
    /// Width, mm.
    pub width_mm: f64,
    /// Height, mm.
    pub height_mm: f64,
    /// Name, for example `130x180`.
    pub name: Option<String>,
    /// The hoop is written into exported files. `false` when the hoop only
    /// frames a file that declared none, so the export stays as the file was.
    pub declared: bool,
}

impl HoopSize {
    /// Smallest hoop the editor shows, mm (P4).
    pub const MIN_MM: f64 = 100.0;

    /// A declared hoop of `width_mm` × `height_mm`.
    #[must_use]
    pub const fn new(width_mm: f64, height_mm: f64) -> Self {
        Self {
            width_mm,
            height_mm,
            name: None,
            declared: true,
        }
    }
}

impl Default for HoopSize {
    /// 100 × 100 mm, the hoop of a new design.
    fn default() -> Self {
        Self::new(Self::MIN_MM, Self::MIN_MM)
    }
}

/// Settings of the document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocSettings {
    /// Between two objects with the same thread, a jump longer than this gets
    /// a trim before it, mm (ADR 0013, point 9; to be checked with S1).
    pub trim_jump_mm: f64,
}

impl Default for DocSettings {
    fn default() -> Self {
        Self { trim_jump_mm: 2.0 }
    }
}

/// The document.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Document {
    /// Objects in sewing order.
    pub objects: Vec<Object>,
    /// Hoop.
    pub hoop: HoopSize,
    /// Texts written into the formats that keep them.
    pub info: DesignInfo,
    /// Settings.
    pub settings: DocSettings,
    /// The id of the next new object. Only [`crate::Command`]s change it.
    pub next_id: u64,
}

impl Document {
    /// An empty document with a 100 × 100 mm hoop.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The object `id`.
    #[must_use]
    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// Position of the object `id` in the sewing order.
    #[must_use]
    pub fn index_of(&self, id: ObjectId) -> Option<usize> {
        self.objects.iter().position(|o| o.id == id)
    }

    /// The ids that `count` new objects get, in order. The document does not
    /// change: the [`crate::Command::AddObjects`] that adds them moves
    /// [`Self::next_id`] past them.
    #[must_use]
    pub fn new_ids(&self, count: usize) -> Vec<ObjectId> {
        (0..count)
            .map_while(|i| self.next_id.checked_add(u64::try_from(i).ok()?))
            .take_while(|id| *id < MAX_NEXT_ID)
            .map(ObjectId)
            .collect()
    }

    /// Nodes of every shape.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.objects
            .iter()
            .map(|o| match &o.body {
                ObjectBody::Shape { shape, .. } => shape.nodes.len(),
                ObjectBody::StitchBlock { .. } => 0,
            })
            .sum()
    }

    /// Records of every stitch block.
    #[must_use]
    pub fn block_point_count(&self) -> usize {
        self.objects
            .iter()
            .map(|o| match &o.body {
                ObjectBody::Shape { .. } => 0,
                ObjectBody::StitchBlock { points, .. } => points.len(),
            })
            .sum()
    }
}
