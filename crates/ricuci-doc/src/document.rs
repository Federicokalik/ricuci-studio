// SPDX-License-Identifier: AGPL-3.0-or-later

//! The document: objects in sewing order, hoop, texts and settings
//! (ADR 0013, point 1).

use crate::machine::DesignInfo;
use crate::object::{Object, ObjectBody, ObjectId};
use crate::production::Production;

/// Most objects in a document.
pub const MAX_OBJECTS: usize = 10_000;

/// Most generated records across the document.
pub const MAX_DOCUMENT_STITCHES: usize = 2_000_000;

/// Most nodes in one shape.
pub const MAX_OBJECT_NODES: usize = 5_000;

/// Most more contours of one fill shape (ADR 0017).
pub const MAX_CONTOURS: usize = 64;

/// Most knockouts of one fill shape (ADR 0017).
pub const MAX_KNOCKOUTS: usize = 64;

/// Most text objects in a document (P7 security review). With
/// [`MAX_TEXT_CHARACTERS`] it bounds what is read of the texts at every
/// update, stitches or not.
pub const MAX_TEXTS: usize = 1_000;

/// Most characters in a document, every text together: 200 texts of the
/// greatest length.
pub const MAX_TEXT_CHARACTERS: usize = 40_000;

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
    /// How far a fill goes under the edge of a knockout above it, mm
    /// (ADR 0017, point 2; our value, to be checked with S1).
    pub overlap_mm: f64,
    /// A new shape over fills makes knockouts in them (ADR 0017, point 3).
    pub auto_holes: bool,
    /// A new fill touching a fill with the same thread and parameters joins
    /// it (ADR 0017, point 3).
    pub auto_merge: bool,
}

impl DocSettings {
    /// Largest overlap under a knockout, mm.
    pub const MAX_OVERLAP_MM: f64 = 5.0;

    /// The settings of a design read from a machine file: automatic holes and
    /// merges off.
    #[must_use]
    pub fn imported() -> Self {
        Self {
            auto_holes: false,
            auto_merge: false,
            ..Self::default()
        }
    }
}

impl Default for DocSettings {
    /// The settings of a new design: automatic holes and merges on.
    fn default() -> Self {
        Self {
            trim_jump_mm: 2.0,
            overlap_mm: 0.4,
            auto_holes: true,
            auto_merge: true,
        }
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
    /// Fabric and work sheet fields (ADR 0023, point 6).
    pub production: Production,
    /// The id of the next new object. Only [`crate::Command`]s change it.
    pub next_id: u64,
    /// Identity of the document across saves, for its version history
    /// (ADR 0028, point 2): 32 lowercase hex digits (128 random bits from the
    /// app, see [`document_id`]). `None` until the app gives one.
    pub id: Option<String>,
}

/// Length of a [`Document::id`], characters.
pub const DOCUMENT_ID_LEN: usize = 32;

/// The [`Document::id`] of 16 random bytes: 32 lowercase hex digits.
#[must_use]
pub fn document_id(random: [u8; 16]) -> String {
    use std::fmt::Write as _;
    let mut id = String::with_capacity(DOCUMENT_ID_LEN);
    for byte in random {
        // Writing to a `String` cannot fail.
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// `id` is a valid [`Document::id`].
#[must_use]
pub fn is_document_id(id: &str) -> bool {
    id.len() == DOCUMENT_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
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

    /// Nodes of every shape, more contours included.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.objects.iter().map(Object::node_count).sum()
    }

    /// Records of every stitch block.
    #[must_use]
    pub fn block_point_count(&self) -> usize {
        self.objects
            .iter()
            .map(|o| match &o.body {
                ObjectBody::Shape { .. } | ObjectBody::Text(_) => 0,
                ObjectBody::StitchBlock { points, .. } => points.len(),
            })
            .sum()
    }
}
