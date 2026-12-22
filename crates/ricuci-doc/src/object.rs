// SPDX-License-Identifier: AGPL-3.0-or-later

//! Objects of the document (ADR 0013): vector shapes with their stitch
//! parameters, and stitch blocks imported from machine files. A fill shape
//! can have more contours and holes linked to the objects above it
//! (ADR 0017). A text is a live object with its font and parameters
//! (ADR 0019); an appliqué is a stitch type of a closed shape (ADR 0020).
//!
//! Units: millimetres, `f64`, y pointing **up** (ADR 0006).

use ricuci_geom::Vec2;
use ricuci_stitch::{AppliqueParams, FillParams, RunningParams, SatinFillParams, SatinParams};
use ricuci_text::catalog::SourceId;
use ricuci_text::{BuiltinFont, FontDigest, TextLayout};

use crate::machine::Thread;

/// Identifier of an object. Given by the document counter
/// ([`crate::Document::next_id`]): never random, never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub u64);

/// One object of the design: one idea of the user (ADR 0006).
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// Identifier, unique in the document.
    pub id: ObjectId,
    /// Name shown in the interface, for example `Riempimento 3`.
    pub name: String,
    /// Thread. `None` only for blocks imported from a file without colours
    /// (DST, EXP): the preview gives them [`crate::FALLBACK_PALETTE`].
    pub thread: Option<Thread>,
    /// Geometry and stitches.
    pub body: ObjectBody,
}

/// What an object is made of.
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectBody {
    /// A vector shape stitched with its parameters.
    Shape {
        /// Geometry: the main contour.
        shape: Shape,
        /// Stitch type and parameters.
        stitch: StitchSpec,
        /// More closed contours, added to the shape or cut from it
        /// (ADR 0017, point 1). Only on a fill; empty otherwise.
        contours: Vec<Contour>,
        /// Objects above this one whose cover, shrunk by
        /// [`crate::DocSettings::overlap_mm`], is cut from this fill
        /// (ADR 0017, point 2). Only on a fill; ids of missing objects, or of
        /// objects that are not above, are ignored.
        knockouts: Vec<ObjectId>,
    },
    /// Stitches read from a machine file, one block per colour block.
    StitchBlock {
        /// The records of the block, in mm with y up, in sewing order.
        points: Vec<BlockPoint>,
        /// Position of the `ColorChange` record that came before this block in
        /// the file, kept to write the file back unchanged. `None` for the
        /// first block.
        color_change_at: Option<Vec2>,
    },
    /// A text with its font and parameters (ADR 0019, point 7).
    Text(TextObject),
}

impl Object {
    /// Nodes of the shape and of its more contours; 0 for a stitch block.
    #[must_use]
    pub fn node_count(&self) -> usize {
        match &self.body {
            ObjectBody::Shape {
                shape, contours, ..
            } => contours.iter().fold(shape.nodes.len(), |n, c| {
                n.saturating_add(c.shape.nodes.len())
            }),
            ObjectBody::StitchBlock { .. } | ObjectBody::Text(_) => 0,
        }
    }
}

impl ObjectBody {
    /// A shape with no more contours and no knockouts.
    #[must_use]
    pub const fn shape(shape: Shape, stitch: StitchSpec) -> Self {
        Self::Shape {
            shape,
            stitch,
            contours: Vec::new(),
            knockouts: Vec::new(),
        }
    }
}

/// A text object (ADR 0019, point 7): the source of truth is the text with
/// its font and parameters; outlines and stitches are derived.
#[derive(Clone, Debug, PartialEq)]
pub struct TextObject {
    /// What is written and how.
    pub spec: TextSpec,
    /// How the letters are sewn.
    pub stitch: TextStitch,
    /// Where the layout frame goes in the design.
    pub placement: Placement,
}

/// What a text object writes (ADR 0019, points 3–6).
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpec {
    /// The text, at most [`ricuci_text::MAX_TEXT_CHARS`] characters.
    pub text: String,
    /// The font.
    pub font: FontRef,
    /// Capital height, mm.
    pub height_mm: f64,
    /// Space added after every letter, mm; may be negative.
    pub spacing_mm: f64,
    /// Pair kerning from the font.
    pub kerning: bool,
    /// Line (straight or arc) or monogram.
    pub layout: TextLayout,
    /// Tie and trim between two letters when the jump is longer than
    /// [`crate::DocSettings::trim_jump_mm`] («Fissaggio tra le lettere»).
    pub tie_letters: bool,
}

/// The font of a text, by reference: the `.ric` file never holds font bytes
/// (ADR 0019, point 9).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FontRef {
    /// A font shipped with the app.
    Builtin(BuiltinFont),
    /// A font downloaded from a library (ADR 0021).
    Library {
        /// The library.
        source: SourceId,
        /// Library key of the font ([`ricuci_text::catalog::CatalogEntry::key`]).
        key: String,
        /// Family name, shown when the font is missing.
        family: String,
        /// The URL it was downloaded from, with a commit or a version.
        url: String,
        /// SHA-256 of the file the document was made with.
        digest: FontDigest,
    },
    /// A font from the user's computer.
    Local {
        /// Family name, shown when the font is missing.
        family: String,
        /// SHA-256 of the file.
        digest: FontDigest,
    },
}

/// How the letters of a text are sewn (ADR 0019, point 8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextStitch {
    /// Satin with a direction per zone of each letter.
    Satin(SatinFillParams),
    /// Row fill of each letter.
    Fill(FillParams),
    /// Running stitch along every outline of each letter.
    Running(RunningParams),
}

/// Where the layout frame of a text goes: the origin of the frame (the
/// middle of the baseline) and a rotation around it. Moving, rotating and
/// uniform scaling change this and the height; mirroring and free scaling
/// are refused (ADR 0019, point 7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Design position of the frame origin, mm.
    pub origin: Vec2,
    /// Rotation, degrees, counter-clockwise.
    pub angle_deg: f64,
}

/// One more contour of a fill shape (ADR 0017, point 1).
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    /// The contour; it must be closed.
    pub shape: Shape,
    /// Added to the cover or cut from it.
    pub role: ContourRole,
}

/// What a [`Contour`] does to the cover of its object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContourRole {
    /// Joined to the cover (Unisci, automatic merge).
    Add,
    /// Cut from the cover (Sottrai, the hole of a ring).
    Cut,
}

/// One record of a stitch block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockPoint {
    /// Position, mm, y up.
    pub pos: Vec2,
    /// What the machine does there.
    pub kind: BlockKind,
}

/// The machine commands a stitch block keeps. Colour changes separate the
/// blocks; `End` is added on export.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    /// Needle down.
    Stitch,
    /// Move without stitching.
    Jump,
    /// Cut the thread.
    Trim,
    /// Stop the machine, same thread.
    Stop,
}

/// A vector path made of nodes (ADR 0013, point 3).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shape {
    /// Nodes, in drawing order.
    pub nodes: Vec<Node>,
    /// The last node joins the first.
    pub closed: bool,
}

/// One node of a [`Shape`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    /// Position, mm.
    pub pos: Vec2,
    /// How the path passes through the node.
    pub kind: NodeKind,
}

impl Node {
    /// A node of the given kind.
    #[must_use]
    pub const fn new(pos: Vec2, kind: NodeKind) -> Self {
        Self { pos, kind }
    }
}

/// How the path passes through a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeKind {
    /// Smooth curve with a computed tangent: (next − previous) / 6.
    Auto,
    /// Curve with the user's handles, relative to the node.
    Curve {
        /// Handle towards the previous node.
        handle_in: Vec2,
        /// Handle towards the next node.
        handle_out: Vec2,
    },
    /// Sharp corner: straight towards the neighbours unless their handles
    /// bend the segment.
    Corner,
}

/// The stitch type of a shape with its parameters (ADR 0013, point 4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StitchSpec {
    /// Running stitch along the path.
    Running(RunningParams),
    /// Satin column centred on the path.
    Satin(SatinParams),
    /// Row fill of the closed path.
    Fill(FillParams),
    /// Appliqué on the closed path: placement, stops, tack-down, border
    /// (ADR 0020).
    Applique(AppliqueParams),
}

/// The stitch type without parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StitchKind {
    /// Running stitch.
    Running,
    /// Satin column.
    Satin,
    /// Row fill.
    Fill,
    /// Appliqué (ADR 0020). Not in [`Self::ALL`]: the appliqué page sets it,
    /// not the stitch-type menu.
    Applique,
}

impl StitchKind {
    /// The kinds of the stitch-type menu, in the order of the interface.
    pub const ALL: [Self; 3] = [Self::Running, Self::Satin, Self::Fill];
}

/// Quality presets of the Simple mode (ADR 0015, point 4). Our own values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Quality {
    /// Fewer stitches.
    Light,
    /// Fabric profile 0.
    Standard,
    /// More stitches.
    Dense,
}

impl Quality {
    /// Every preset, in the order of the interface.
    pub const ALL: [Self; 3] = [Self::Light, Self::Standard, Self::Dense];

    /// Satin and fill density of the preset, lines per mm.
    #[must_use]
    pub fn density(self) -> f64 {
        let base = FillParams::default().density;
        match self {
            Self::Light => base * 0.85,
            Self::Standard => base,
            Self::Dense => base * 1.15,
        }
    }

    /// Running stitch length of the preset, mm.
    #[must_use]
    pub const fn running_pitch(self) -> f64 {
        match self {
            Self::Light => 2.5,
            Self::Standard => 2.0,
            Self::Dense => 1.6,
        }
    }
}

impl StitchSpec {
    /// The default parameters (fabric profile 0) of `kind`.
    #[must_use]
    pub fn default_for(kind: StitchKind) -> Self {
        match kind {
            StitchKind::Running => Self::Running(RunningParams::default()),
            StitchKind::Satin => Self::Satin(SatinParams::default()),
            StitchKind::Fill => Self::Fill(FillParams::default()),
            StitchKind::Applique => Self::Applique(AppliqueParams::default()),
        }
    }

    /// The stitch type.
    #[must_use]
    pub const fn kind(&self) -> StitchKind {
        match self {
            Self::Running(_) => StitchKind::Running,
            Self::Satin(_) => StitchKind::Satin,
            Self::Fill(_) => StitchKind::Fill,
            Self::Applique(_) => StitchKind::Applique,
        }
    }

    /// Whether the type suits a shape: a fill and an appliqué need a closed
    /// shape.
    #[must_use]
    pub const fn allowed_on(&self, closed: bool) -> bool {
        closed || !matches!(self, Self::Fill(_) | Self::Applique(_))
    }

    /// The parameters with the density (satin, fill) or the stitch length
    /// (running) of `quality`; the other parameters are kept.
    #[must_use]
    pub fn with_quality(self, quality: Quality) -> Self {
        match self {
            Self::Running(p) => Self::Running(RunningParams {
                pitch: quality.running_pitch(),
                ..p
            }),
            Self::Satin(p) => Self::Satin(SatinParams {
                density: quality.density(),
                ..p
            }),
            Self::Fill(p) => Self::Fill(FillParams {
                density: quality.density(),
                ..p
            }),
            Self::Applique(p) => Self::Applique(AppliqueParams {
                density: quality.density(),
                ..p
            }),
        }
    }

    /// The preset whose value the parameters have exactly, or `None`
    /// («Personalizzata»).
    #[must_use]
    pub fn quality(&self) -> Option<Quality> {
        Quality::ALL.into_iter().find(|q| match self {
            Self::Running(p) => p.pitch == q.running_pitch(),
            Self::Satin(p) => p.density == q.density(),
            Self::Fill(p) => p.density == q.density(),
            Self::Applique(p) => p.density == q.density(),
        })
    }
}

/// Axis-aligned bounding box, mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Bottom-left corner.
    pub min: Vec2,
    /// Top-right corner.
    pub max: Vec2,
}

impl Bounds {
    /// The box of one point.
    #[must_use]
    pub const fn point(p: Vec2) -> Self {
        Self { min: p, max: p }
    }

    /// The box grown to contain `p`.
    #[must_use]
    pub fn including(self, p: Vec2) -> Self {
        Self {
            min: Vec2::new(self.min.x.min(p.x), self.min.y.min(p.y)),
            max: Vec2::new(self.max.x.max(p.x), self.max.y.max(p.y)),
        }
    }

    /// The smallest box containing both.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        self.including(other.min).including(other.max)
    }

    /// Width, mm.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.max.x - self.min.x
    }

    /// Height, mm.
    #[must_use]
    pub fn height(&self) -> f64 {
        self.max.y - self.min.y
    }

    /// Centre.
    #[must_use]
    pub fn center(&self) -> Vec2 {
        Vec2::new(
            (self.min.x + self.max.x) / 2.0,
            (self.min.y + self.max.y) / 2.0,
        )
    }

    /// `p` is inside or on the border.
    #[must_use]
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }

    /// `other` is entirely inside this box.
    #[must_use]
    pub fn contains_bounds(&self, other: &Self) -> bool {
        self.contains(other.min) && self.contains(other.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_presets_round_trip() {
        for kind in StitchKind::ALL {
            for q in Quality::ALL {
                let spec = StitchSpec::default_for(kind).with_quality(q);
                assert_eq!(spec.quality(), Some(q), "{kind:?} {q:?}");
                assert_eq!(spec.kind(), kind);
            }
        }
        // Profile 0 is the Standard preset.
        for kind in StitchKind::ALL {
            assert_eq!(
                StitchSpec::default_for(kind).quality(),
                Some(Quality::Standard)
            );
        }
        let custom = StitchSpec::Fill(FillParams {
            density: 5.0,
            ..FillParams::default()
        });
        assert_eq!(custom.quality(), None);
    }

    #[test]
    fn a_fill_needs_a_closed_shape() {
        assert!(!StitchSpec::default_for(StitchKind::Fill).allowed_on(false));
        assert!(StitchSpec::default_for(StitchKind::Fill).allowed_on(true));
        assert!(StitchSpec::default_for(StitchKind::Running).allowed_on(false));
        assert!(StitchSpec::default_for(StitchKind::Satin).allowed_on(false));
    }

    #[test]
    fn bounds_grow_and_contain() {
        let b = Bounds::point(Vec2::new(1.0, 2.0)).including(Vec2::new(-3.0, 5.0));
        assert_eq!(b.min, Vec2::new(-3.0, 2.0));
        assert_eq!(b.max, Vec2::new(1.0, 5.0));
        assert_eq!((b.width(), b.height()), (4.0, 3.0));
        assert_eq!(b.center(), Vec2::new(-1.0, 3.5));
        assert!(b.contains(Vec2::new(0.0, 3.0)));
        assert!(!b.contains(Vec2::new(2.0, 3.0)));
        let inner = Bounds::point(Vec2::new(0.0, 3.0));
        assert!(b.contains_bounds(&inner));
        assert_eq!(b.union(inner), b);
    }
}
