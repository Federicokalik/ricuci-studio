// SPDX-License-Identifier: AGPL-3.0-or-later

//! Document model for Ricuci Studio.
//!
//! Content:
//! - [`machine`] (P3): the machine design that `ricuci-formats` reads and
//!   writes (ADR 0011);
//! - the document (P5, ADR 0013): objects (vector shapes with stitch
//!   parameters, stitch blocks), commands with undo, the stitch cache, the
//!   export to and import from the machine design;
//! - [`native`] (P5, ADR 0014): the `.ric` file;
//! - P6 (ADR 0017): more contours and knockouts of a fill, their areas
//!   ([`area`]), automatic holes and merges ([`auto`]), the sewing check
//!   ([`check`]), the order with fewest colour changes ([`order`]) and the
//!   density map ([`density`]).
//! - P7: text objects (ADR 0019) with the fonts of [`FontLibrary`], the
//!   appliqué stitch type and its cut shape ([`applique`], ADR 0020).
//! - P8: the division on more hoops ([`split`], ADR 0022), the estimates of
//!   time and thread ([`stats`]) and the production data ([`production`],
//!   ADR 0023).
//! - P9: the identity of a document and its versions ([`versions`],
//!   ADR 0028), the import of SVG files ([`svg`], ADR 0030).
//!
//! Rules (ADR 0004, ADR 0006):
//! - the object is the source of truth; stitches are derived;
//! - model units: millimetres `f64`, y up;
//! - no UI dependency and no platform I/O (no clock, no files);
//! - the shared contract types live here and change only with the coordinator.

pub mod machine;
pub mod native;

pub mod applique;
pub mod area;
pub mod auto;
pub mod check;
pub mod density;
pub mod order;
pub mod production;
pub mod split;
pub mod stats;
pub mod svg;
pub mod text;
pub mod versions;

mod command;
mod document;
mod export;
mod fonts;
mod history;
mod import;
mod object;
mod pick;
mod shape;
mod stitching;
mod transform;
pub mod validate;

pub use command::{Command, CommandError, CommandKind};
pub use document::{
    DOCUMENT_ID_LEN, DocSettings, Document, HoopSize, MAX_BLOCK_POINTS, MAX_CONTOURS,
    MAX_DOCUMENT_STITCHES, MAX_KNOCKOUTS, MAX_NEXT_ID, MAX_NODES, MAX_OBJECT_NODES, MAX_OBJECTS,
    MAX_TEXT_CHARACTERS, MAX_TEXTS, document_id, is_document_id,
};
pub use export::{DOC_WORK_UNITS, MachineOutput, ObjectSpan, SkippedObject};
pub use fonts::FontLibrary;
pub use history::History;
pub use import::ImportError;
pub use machine::{DesignInfo, Extents, Hoop, MachineDesign, Record, Thread};
pub use object::{
    BlockKind, BlockPoint, Bounds, Contour, ContourRole, FontRef, Node, NodeKind, Object,
    ObjectBody, ObjectId, Placement, Quality, Shape, StitchKind, StitchSpec, TextObject, TextSpec,
    TextStitch,
};
pub use pick::{NodeHit, NodePart};
pub use production::{Fabric, Production};
pub use stitching::{Fingerprint, MAX_CACHED_VERTICES, StitchCache, Stitched};
pub use transform::{MirrorAxis, TransformOp};

pub use ricuci_geom::{Area, BooleanError, Path, Piece, Ring, Seg, Vec2, Vertex, flatten};
pub use ricuci_stitch::{
    AppliqueBorder, AppliqueMethod, AppliqueParams, BlanketParams, FillParams, RunningParams,
    SatinFillParams, SatinParams, StitchError, StitchPoint,
};
pub use ricuci_text::{BuiltinFont, Font, FontDigest, TextLayout};

/// Colours of the blocks whose thread the file does not give, as `0xRRGGBB`.
/// Our own set: distinct on both themes, in this order (ADR 0012).
pub const FALLBACK_PALETTE: [u32; 8] = [
    0x1F_4E_79, 0xC0_39_2B, 0x1A_7A_50, 0xC8_86_1F, 0x6C_3B_8E, 0x2E_86_AB, 0x8E_44_2D, 0x4A_4A_4A,
];
