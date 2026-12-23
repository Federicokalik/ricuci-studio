// SPDX-License-Identifier: AGPL-3.0-or-later

//! The native `.ric` file (ADR 0014): JSON UTF-8 with `serde_json`.
//!
//! # Contract
//!
//! - Envelope: `{"format":"ricuci","version":1,"saved_at":…,"app":…,
//!   "document":{…}}`, compact, with a final newline.
//! - The file types are private mirrors of the model (`…File` structs with
//!   `serde` derives), so the model does not depend on `serde` and the file
//!   can change version on its own.
//! - Same document and same [`SaveMeta`], same bytes. `load(save(doc))`
//!   equals `doc`; `save(load(bytes))` gives `bytes` back for a file this
//!   version wrote.
//! - `f64` are written in the shortest form that reads back equal, and read
//!   back bit for bit (`float_roundtrip`). `-0.0` stays `-0.0`.
//! - Reading is untrusted input: size limit first, then JSON, then the limits
//!   of ADR 0013 and the ranges of the engine parameters. Unknown fields are
//!   ignored. No panic on any input.
//! - P7 (ADR 0019, ADR 0020): text objects (`"text"` body, font by reference,
//!   never font bytes) and the appliqué stitch type; same major version. An
//!   app of the P6 refuses a file with them (unknown variant).

use std::fmt;

use crate::document::Document;

/// Current major version of the format.
pub const VERSION: u32 = 1;

/// Largest file [`load`] reads, bytes.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;

/// What the app writes into the envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveMeta {
    /// Save time, UTC, ISO 8601 (`2026-12-19T10:30:00Z`). The app reads the
    /// clock; this crate does not.
    pub saved_at: String,
    /// Version of the app, for example `0.1.0`.
    pub app: String,
}

/// Why a file could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NativeError {
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge,
    /// Not JSON, or JSON of another program (`format` is not `"ricuci"`).
    NotRicuci,
    /// A major version this app does not read.
    UnsupportedVersion(u32),
    /// The JSON does not match the format: the message of the parser, with
    /// line and column.
    Malformed(String),
    /// The content breaks a limit or a range; the reason, in English.
    Invalid(String),
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the file is too large"),
            Self::NotRicuci => f.write_str("not a Ricuci file"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported file version {v}"),
            Self::Malformed(m) => write!(f, "malformed file: {m}"),
            Self::Invalid(m) => write!(f, "invalid file: {m}"),
        }
    }
}

impl std::error::Error for NativeError {}

/// The bytes of the `.ric` file of `doc`.
/// # Errors
///
/// Returns an error if the document is invalid or cannot be serialized or reopened.
pub fn save(doc: &Document, meta: &SaveMeta) -> Result<Vec<u8>, NativeError> {
    crate::validate::document(doc).map_err(|e| NativeError::Invalid(e.to_string()))?;
    let file = EnvelopeFile {
        format: "ricuci".into(),
        version: VERSION,
        saved_at: meta.saved_at.clone(),
        app: meta.app.clone(),
        document: doc.into(),
    };
    let mut bytes = serde_json::to_vec(&file).map_err(|e| NativeError::Malformed(e.to_string()))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_FILE_BYTES {
        return Err(NativeError::TooLarge);
    }
    Ok(bytes)
}

/// The document of a `.ric` file.
///
/// # Errors
///
/// [`NativeError`] for a file that is too large, not ours, of another major
/// version, malformed, or beyond the limits.
pub fn load(bytes: &[u8]) -> Result<Document, NativeError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(NativeError::TooLarge);
    }
    let header: HeaderFile =
        serde_json::from_slice(bytes).map_err(|e| NativeError::Malformed(e.to_string()))?;
    if header.format.as_deref() != Some("ricuci") {
        return Err(NativeError::NotRicuci);
    }
    let version = header
        .version
        .ok_or_else(|| NativeError::Malformed("missing version".into()))?;
    if version != VERSION {
        return Err(NativeError::UnsupportedVersion(version));
    }
    let file: EnvelopeFile =
        serde_json::from_slice(bytes).map_err(|e| NativeError::Malformed(e.to_string()))?;
    let doc: Document = file.document.into();
    crate::validate::document(&doc).map_err(|e| NativeError::Invalid(e.to_string()))?;
    Ok(doc)
}

use crate::document::{DocSettings, HoopSize};
use crate::machine::{DesignInfo, Thread};
use crate::object::{
    BlockKind, BlockPoint, Contour, ContourRole, FontRef, Node, NodeKind, Object, ObjectBody,
    ObjectId, Placement, Shape, StitchSpec, TextObject, TextSpec, TextStitch,
};
use crate::production::{Fabric, Production};
use ricuci_stitch::{
    AppliqueBorder, AppliqueMethod, AppliqueParams, FillParams, RunningParams, SatinFillParams,
    SatinParams, Vec2,
};
use ricuci_text::catalog::SourceId;
use ricuci_text::{BuiltinFont, FontDigest, TextLayout};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct HeaderFile {
    format: Option<String>,
    version: Option<u32>,
}
#[derive(Serialize, Deserialize)]
struct EnvelopeFile {
    format: String,
    version: u32,
    saved_at: String,
    app: String,
    document: DocumentFile,
}
#[derive(Serialize, Deserialize)]
struct DocumentFile {
    objects: Vec<ObjectFile>,
    hoop: HoopFile,
    info: InfoFile,
    settings: SettingsFile,
    next_id: u64,
    /// P8 (ADR 0023, point 6): absent when empty, so older files and the
    /// files of designs without production data keep their bytes.
    #[serde(default, skip_serializing_if = "ProductionFile::is_empty")]
    production: ProductionFile,
    /// P9 (ADR 0028, point 2): absent until the app gives the document an
    /// id, so older files keep their bytes. A malformed id reads as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
}
/// Production data. A fabric key this version does not know reads as none.
#[derive(Serialize, Deserialize, Default)]
struct ProductionFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fabric: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    stabilizer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    needle: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    bobbin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notes: String,
}
impl ProductionFile {
    fn is_empty(&self) -> bool {
        self.fabric.is_none()
            && self.stabilizer.is_empty()
            && self.needle.is_empty()
            && self.bobbin.is_empty()
            && self.notes.is_empty()
    }
}
impl From<&Production> for ProductionFile {
    fn from(p: &Production) -> Self {
        Self {
            fabric: p.fabric.map(|f| f.key().to_owned()),
            stabilizer: p.stabilizer.clone(),
            needle: p.needle.clone(),
            bobbin: p.bobbin.clone(),
            notes: p.notes.clone(),
        }
    }
}
impl From<ProductionFile> for Production {
    fn from(p: ProductionFile) -> Self {
        Self {
            fabric: p.fabric.as_deref().and_then(Fabric::from_key),
            stabilizer: p.stabilizer,
            needle: p.needle,
            bobbin: p.bobbin,
            notes: p.notes,
        }
    }
}
#[derive(Serialize, Deserialize)]
struct ObjectFile {
    id: u64,
    name: String,
    thread: Option<ThreadFile>,
    body: BodyFile,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BodyFile {
    Shape {
        shape: ShapeFile,
        stitch: StitchFile,
        // P6 (ADR 0017): absent in the files of the P5 and when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        contours: Vec<ContourFile>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        knockouts: Vec<u64>,
    },
    StitchBlock {
        points: Vec<PointFile>,
        color_change_at: Option<VecFile>,
    },
    // P7 (ADR 0019).
    Text(TextFile),
}
#[derive(Serialize, Deserialize)]
struct TextFile {
    text: String,
    font: FontFile,
    height_mm: f64,
    spacing_mm: f64,
    kerning: bool,
    layout: LayoutFile,
    tie_letters: bool,
    stitch: TextStitchFile,
    origin: VecFile,
    angle_deg: f64,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FontFile {
    Builtin(BuiltinFile),
    Library {
        source: SourceFile,
        key: String,
        family: String,
        url: String,
        sha256: DigestFile,
    },
    Local {
        family: String,
        sha256: DigestFile,
    },
}
/// A built-in font by its stable id; an unknown id does not load.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct BuiltinFile(BuiltinFont);
impl TryFrom<String> for BuiltinFile {
    type Error = String;
    fn try_from(id: String) -> Result<Self, String> {
        BuiltinFont::from_id(&id)
            .map(Self)
            .ok_or_else(|| format!("unknown built-in font `{id}`"))
    }
}
impl From<BuiltinFile> for String {
    fn from(f: BuiltinFile) -> Self {
        f.0.id().to_owned()
    }
}
/// A font library by its stable id.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct SourceFile(SourceId);
impl TryFrom<String> for SourceFile {
    type Error = String;
    fn try_from(id: String) -> Result<Self, String> {
        SourceId::from_id(&id)
            .map(Self)
            .ok_or_else(|| format!("unknown font library `{id}`"))
    }
}
impl From<SourceFile> for String {
    fn from(f: SourceFile) -> Self {
        f.0.id().to_owned()
    }
}
/// SHA-256, 64 lower-case hexadecimal digits.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct DigestFile(FontDigest);
impl TryFrom<String> for DigestFile {
    type Error = String;
    fn try_from(hex: String) -> Result<Self, String> {
        FontDigest::from_hex(&hex)
            .map(Self)
            .ok_or_else(|| "malformed font digest".to_owned())
    }
}
impl From<DigestFile> for String {
    fn from(f: DigestFile) -> Self {
        f.0.to_hex()
    }
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LayoutFile {
    Line { curvature: f64 },
    Monogram,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TextStitchFile {
    Satin(SatinFillFile),
    Fill(FillFile),
    Running(RunningFile),
}
#[derive(Serialize, Deserialize)]
struct SatinFillFile {
    density: f64,
    underlay: bool,
    pull_comp: f64,
    split_mm: Option<f64>,
    /// Written only when it is not zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    angle_deg: f64,
}
#[derive(Serialize, Deserialize)]
struct AppliqueFile {
    method: AppliqueMethodFile,
    border: AppliqueBorderFile,
    border_width: f64,
    density: f64,
    auto_stops: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AppliqueMethodFile {
    TrimInHoop,
    PreCut,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AppliqueBorderFile {
    Satin,
    Blanket,
    Zigzag,
}
#[derive(Serialize, Deserialize)]
struct ContourFile {
    shape: ShapeFile,
    role: ContourRoleFile,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ContourRoleFile {
    Add,
    Cut,
}
#[derive(Serialize, Deserialize)]
struct ShapeFile {
    nodes: Vec<NodeFile>,
    closed: bool,
}
#[derive(Serialize, Deserialize)]
struct NodeFile {
    pos: VecFile,
    kind: NodeKindFile,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NodeKindFile {
    Auto,
    Curve {
        handle_in: VecFile,
        handle_out: VecFile,
    },
    Corner,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StitchFile {
    Running(RunningFile),
    Satin(SatinFile),
    Fill(FillFile),
    // P7 (ADR 0020).
    Applique(AppliqueFile),
}
#[derive(Serialize, Deserialize)]
struct VecFile {
    x: f64,
    y: f64,
}
#[derive(Serialize, Deserialize)]
struct PointFile(f64, f64, KindFile);
#[derive(Serialize, Deserialize)]
enum KindFile {
    #[serde(rename = "s")]
    Stitch,
    #[serde(rename = "j")]
    Jump,
    #[serde(rename = "t")]
    Trim,
    #[serde(rename = "p")]
    Stop,
}

#[derive(Serialize, Deserialize)]
struct HoopFile {
    width_mm: f64,
    height_mm: f64,
    name: Option<String>,
    declared: bool,
}
impl From<HoopSize> for HoopFile {
    fn from(v: HoopSize) -> Self {
        Self {
            width_mm: v.width_mm,
            height_mm: v.height_mm,
            name: v.name,
            declared: v.declared,
        }
    }
}
impl From<HoopFile> for HoopSize {
    fn from(v: HoopFile) -> Self {
        Self {
            width_mm: v.width_mm,
            height_mm: v.height_mm,
            name: v.name,
            declared: v.declared,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct InfoFile {
    name: Option<String>,
    category: Option<String>,
    author: Option<String>,
    keywords: Option<String>,
    comments: Option<String>,
}
impl From<DesignInfo> for InfoFile {
    fn from(v: DesignInfo) -> Self {
        Self {
            name: v.name,
            category: v.category,
            author: v.author,
            keywords: v.keywords,
            comments: v.comments,
        }
    }
}
impl From<InfoFile> for DesignInfo {
    fn from(v: InfoFile) -> Self {
        Self {
            name: v.name,
            category: v.category,
            author: v.author,
            keywords: v.keywords,
            comments: v.comments,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SettingsFile {
    trim_jump_mm: f64,
    // P6 (ADR 0017): a file of the P5 has the default overlap and the
    // automatic holes and merges off.
    #[serde(default = "default_overlap_mm")]
    overlap_mm: f64,
    #[serde(default)]
    auto_holes: bool,
    #[serde(default)]
    auto_merge: bool,
}
#[allow(clippy::trivially_copy_pass_by_ref)] // The signature serde asks for.
fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

fn default_overlap_mm() -> f64 {
    DocSettings::default().overlap_mm
}
impl From<DocSettings> for SettingsFile {
    fn from(v: DocSettings) -> Self {
        Self {
            trim_jump_mm: v.trim_jump_mm,
            overlap_mm: v.overlap_mm,
            auto_holes: v.auto_holes,
            auto_merge: v.auto_merge,
        }
    }
}
impl From<SettingsFile> for DocSettings {
    fn from(v: SettingsFile) -> Self {
        Self {
            trim_jump_mm: v.trim_jump_mm,
            overlap_mm: v.overlap_mm,
            auto_holes: v.auto_holes,
            auto_merge: v.auto_merge,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ThreadFile {
    rgb: u32,
    catalog: Option<String>,
    description: Option<String>,
    brand: Option<String>,
    chart: Option<String>,
}
impl From<Thread> for ThreadFile {
    fn from(v: Thread) -> Self {
        Self {
            rgb: v.rgb,
            catalog: v.catalog,
            description: v.description,
            brand: v.brand,
            chart: v.chart,
        }
    }
}
impl From<ThreadFile> for Thread {
    fn from(v: ThreadFile) -> Self {
        Self {
            rgb: v.rgb,
            catalog: v.catalog,
            description: v.description,
            brand: v.brand,
            chart: v.chart,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct RunningFile {
    pitch: f64,
    passes: u8,
    curve_tolerance: f64,
    long_tie: bool,
}
impl From<RunningParams> for RunningFile {
    fn from(v: RunningParams) -> Self {
        Self {
            pitch: v.pitch,
            passes: v.passes,
            curve_tolerance: v.curve_tolerance,
            long_tie: v.long_tie,
        }
    }
}
impl From<RunningFile> for RunningParams {
    fn from(v: RunningFile) -> Self {
        Self {
            pitch: v.pitch,
            passes: v.passes,
            curve_tolerance: v.curve_tolerance,
            long_tie: v.long_tie,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SatinFile {
    width: f64,
    density: f64,
    underlay: bool,
    half_stitch: bool,
    // P6 (ADR 0017): absent in the files of the P5 and when off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    split_mm: Option<f64>,
}
impl From<SatinParams> for SatinFile {
    fn from(v: SatinParams) -> Self {
        Self {
            width: v.width,
            density: v.density,
            underlay: v.underlay,
            half_stitch: v.half_stitch,
            split_mm: v.split_mm,
        }
    }
}
impl From<SatinFile> for SatinParams {
    fn from(v: SatinFile) -> Self {
        Self {
            width: v.width,
            density: v.density,
            underlay: v.underlay,
            half_stitch: v.half_stitch,
            split_mm: v.split_mm,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FillFile {
    density: f64,
    angle_deg: f64,
    pitch: f64,
    frequency: f64,
    pull_comp: f64,
    underlay: bool,
    underlay_spacing: f64,
    underlay_inset: f64,
}
impl From<FillParams> for FillFile {
    fn from(v: FillParams) -> Self {
        Self {
            density: v.density,
            angle_deg: v.angle_deg,
            pitch: v.pitch,
            frequency: v.frequency,
            pull_comp: v.pull_comp,
            underlay: v.underlay,
            underlay_spacing: v.underlay_spacing,
            underlay_inset: v.underlay_inset,
        }
    }
}
impl From<FillFile> for FillParams {
    fn from(v: FillFile) -> Self {
        Self {
            density: v.density,
            angle_deg: v.angle_deg,
            pitch: v.pitch,
            frequency: v.frequency,
            pull_comp: v.pull_comp,
            underlay: v.underlay,
            underlay_spacing: v.underlay_spacing,
            underlay_inset: v.underlay_inset,
        }
    }
}

impl From<Vec2> for VecFile {
    fn from(v: Vec2) -> Self {
        Self { x: v.x, y: v.y }
    }
}
impl From<VecFile> for Vec2 {
    fn from(v: VecFile) -> Self {
        Self::new(v.x, v.y)
    }
}
impl From<&Document> for DocumentFile {
    fn from(d: &Document) -> Self {
        Self {
            objects: d.objects.iter().cloned().map(Into::into).collect(),
            hoop: d.hoop.clone().into(),
            info: d.info.clone().into(),
            settings: d.settings.into(),
            next_id: d.next_id,
            production: (&d.production).into(),
            id: d.id.clone(),
        }
    }
}
impl From<DocumentFile> for Document {
    fn from(d: DocumentFile) -> Self {
        Self {
            objects: d.objects.into_iter().map(Into::into).collect(),
            hoop: d.hoop.into(),
            info: d.info.into(),
            settings: d.settings.into(),
            next_id: d.next_id,
            production: d.production.into(),
            id: d.id.filter(|id| crate::document::is_document_id(id)),
        }
    }
}
impl From<Object> for ObjectFile {
    fn from(o: Object) -> Self {
        Self {
            id: o.id.0,
            name: o.name,
            thread: o.thread.map(Into::into),
            body: match o.body {
                ObjectBody::Shape {
                    shape,
                    stitch,
                    contours,
                    knockouts,
                } => BodyFile::Shape {
                    shape: shape.into(),
                    stitch: stitch.into(),
                    contours: contours.into_iter().map(Into::into).collect(),
                    knockouts: knockouts.into_iter().map(|id| id.0).collect(),
                },
                ObjectBody::StitchBlock {
                    points,
                    color_change_at,
                } => BodyFile::StitchBlock {
                    points: points.into_iter().map(Into::into).collect(),
                    color_change_at: color_change_at.map(Into::into),
                },
                ObjectBody::Text(t) => BodyFile::Text(t.into()),
            },
        }
    }
}
impl From<ObjectFile> for Object {
    fn from(o: ObjectFile) -> Self {
        Self {
            id: ObjectId(o.id),
            name: o.name,
            thread: o.thread.map(Into::into),
            body: match o.body {
                BodyFile::Shape {
                    shape,
                    stitch,
                    contours,
                    knockouts,
                } => ObjectBody::Shape {
                    shape: shape.into(),
                    stitch: stitch.into(),
                    contours: contours.into_iter().map(Into::into).collect(),
                    knockouts: knockouts.into_iter().map(ObjectId).collect(),
                },
                BodyFile::StitchBlock {
                    points,
                    color_change_at,
                } => ObjectBody::StitchBlock {
                    points: points.into_iter().map(Into::into).collect(),
                    color_change_at: color_change_at.map(Into::into),
                },
                BodyFile::Text(t) => ObjectBody::Text(t.into()),
            },
        }
    }
}
impl From<Contour> for ContourFile {
    fn from(c: Contour) -> Self {
        Self {
            shape: c.shape.into(),
            role: match c.role {
                ContourRole::Add => ContourRoleFile::Add,
                ContourRole::Cut => ContourRoleFile::Cut,
            },
        }
    }
}
impl From<ContourFile> for Contour {
    fn from(c: ContourFile) -> Self {
        Self {
            shape: c.shape.into(),
            role: match c.role {
                ContourRoleFile::Add => ContourRole::Add,
                ContourRoleFile::Cut => ContourRole::Cut,
            },
        }
    }
}
impl From<Shape> for ShapeFile {
    fn from(s: Shape) -> Self {
        Self {
            nodes: s.nodes.into_iter().map(Into::into).collect(),
            closed: s.closed,
        }
    }
}
impl From<ShapeFile> for Shape {
    fn from(s: ShapeFile) -> Self {
        Self {
            nodes: s.nodes.into_iter().map(Into::into).collect(),
            closed: s.closed,
        }
    }
}
impl From<Node> for NodeFile {
    fn from(n: Node) -> Self {
        Self {
            pos: n.pos.into(),
            kind: match n.kind {
                NodeKind::Auto => NodeKindFile::Auto,
                NodeKind::Corner => NodeKindFile::Corner,
                NodeKind::Curve {
                    handle_in,
                    handle_out,
                } => NodeKindFile::Curve {
                    handle_in: handle_in.into(),
                    handle_out: handle_out.into(),
                },
            },
        }
    }
}
impl From<NodeFile> for Node {
    fn from(n: NodeFile) -> Self {
        Self {
            pos: n.pos.into(),
            kind: match n.kind {
                NodeKindFile::Auto => NodeKind::Auto,
                NodeKindFile::Corner => NodeKind::Corner,
                NodeKindFile::Curve {
                    handle_in,
                    handle_out,
                } => NodeKind::Curve {
                    handle_in: handle_in.into(),
                    handle_out: handle_out.into(),
                },
            },
        }
    }
}
impl From<StitchSpec> for StitchFile {
    fn from(s: StitchSpec) -> Self {
        match s {
            StitchSpec::Running(p) => Self::Running(p.into()),
            StitchSpec::Satin(p) => Self::Satin(p.into()),
            StitchSpec::Fill(p) => Self::Fill(p.into()),
            StitchSpec::Applique(p) => Self::Applique(p.into()),
        }
    }
}
impl From<StitchFile> for StitchSpec {
    fn from(s: StitchFile) -> Self {
        match s {
            StitchFile::Running(p) => Self::Running(p.into()),
            StitchFile::Satin(p) => Self::Satin(p.into()),
            StitchFile::Fill(p) => Self::Fill(p.into()),
            StitchFile::Applique(p) => Self::Applique(p.into()),
        }
    }
}
impl From<TextObject> for TextFile {
    fn from(t: TextObject) -> Self {
        Self {
            text: t.spec.text,
            font: match t.spec.font {
                FontRef::Builtin(f) => FontFile::Builtin(BuiltinFile(f)),
                FontRef::Library {
                    source,
                    key,
                    family,
                    url,
                    digest,
                } => FontFile::Library {
                    source: SourceFile(source),
                    key,
                    family,
                    url,
                    sha256: DigestFile(digest),
                },
                FontRef::Local { family, digest } => FontFile::Local {
                    family,
                    sha256: DigestFile(digest),
                },
            },
            height_mm: t.spec.height_mm,
            spacing_mm: t.spec.spacing_mm,
            kerning: t.spec.kerning,
            layout: match t.spec.layout {
                TextLayout::Line { curvature } => LayoutFile::Line { curvature },
                TextLayout::Monogram => LayoutFile::Monogram,
            },
            tie_letters: t.spec.tie_letters,
            stitch: match t.stitch {
                TextStitch::Satin(p) => TextStitchFile::Satin(SatinFillFile {
                    density: p.density,
                    underlay: p.underlay,
                    pull_comp: p.pull_comp,
                    split_mm: p.split_mm,
                    angle_deg: p.angle_deg,
                }),
                TextStitch::Fill(p) => TextStitchFile::Fill(p.into()),
                TextStitch::Running(p) => TextStitchFile::Running(p.into()),
            },
            origin: t.placement.origin.into(),
            angle_deg: t.placement.angle_deg,
        }
    }
}
impl From<TextFile> for TextObject {
    fn from(t: TextFile) -> Self {
        Self {
            spec: TextSpec {
                text: t.text,
                font: match t.font {
                    FontFile::Builtin(f) => FontRef::Builtin(f.0),
                    FontFile::Library {
                        source,
                        key,
                        family,
                        url,
                        sha256,
                    } => FontRef::Library {
                        source: source.0,
                        key,
                        family,
                        url,
                        digest: sha256.0,
                    },
                    FontFile::Local { family, sha256 } => FontRef::Local {
                        family,
                        digest: sha256.0,
                    },
                },
                height_mm: t.height_mm,
                spacing_mm: t.spacing_mm,
                kerning: t.kerning,
                layout: match t.layout {
                    LayoutFile::Line { curvature } => TextLayout::Line { curvature },
                    LayoutFile::Monogram => TextLayout::Monogram,
                },
                tie_letters: t.tie_letters,
            },
            stitch: match t.stitch {
                TextStitchFile::Satin(p) => TextStitch::Satin(SatinFillParams {
                    density: p.density,
                    underlay: p.underlay,
                    pull_comp: p.pull_comp,
                    split_mm: p.split_mm,
                    angle_deg: p.angle_deg,
                }),
                TextStitchFile::Fill(p) => TextStitch::Fill(p.into()),
                TextStitchFile::Running(p) => TextStitch::Running(p.into()),
            },
            placement: Placement {
                origin: t.origin.into(),
                angle_deg: t.angle_deg,
            },
        }
    }
}
impl From<AppliqueParams> for AppliqueFile {
    fn from(v: AppliqueParams) -> Self {
        Self {
            method: match v.method {
                AppliqueMethod::TrimInHoop => AppliqueMethodFile::TrimInHoop,
                AppliqueMethod::PreCut => AppliqueMethodFile::PreCut,
            },
            border: match v.border {
                AppliqueBorder::Satin => AppliqueBorderFile::Satin,
                AppliqueBorder::Blanket => AppliqueBorderFile::Blanket,
                AppliqueBorder::Zigzag => AppliqueBorderFile::Zigzag,
            },
            border_width: v.border_width,
            density: v.density,
            auto_stops: v.auto_stops,
        }
    }
}
impl From<AppliqueFile> for AppliqueParams {
    fn from(v: AppliqueFile) -> Self {
        Self {
            method: match v.method {
                AppliqueMethodFile::TrimInHoop => AppliqueMethod::TrimInHoop,
                AppliqueMethodFile::PreCut => AppliqueMethod::PreCut,
            },
            border: match v.border {
                AppliqueBorderFile::Satin => AppliqueBorder::Satin,
                AppliqueBorderFile::Blanket => AppliqueBorder::Blanket,
                AppliqueBorderFile::Zigzag => AppliqueBorder::Zigzag,
            },
            border_width: v.border_width,
            density: v.density,
            auto_stops: v.auto_stops,
        }
    }
}
impl From<BlockPoint> for PointFile {
    fn from(p: BlockPoint) -> Self {
        Self(
            p.pos.x,
            p.pos.y,
            match p.kind {
                BlockKind::Stitch => KindFile::Stitch,
                BlockKind::Jump => KindFile::Jump,
                BlockKind::Trim => KindFile::Trim,
                BlockKind::Stop => KindFile::Stop,
            },
        )
    }
}
impl From<PointFile> for BlockPoint {
    fn from(p: PointFile) -> Self {
        Self {
            pos: Vec2::new(p.0, p.1),
            kind: match p.2 {
                KindFile::Stitch => BlockKind::Stitch,
                KindFile::Jump => BlockKind::Jump,
                KindFile::Trim => BlockKind::Trim,
                KindFile::Stop => BlockKind::Stop,
            },
        }
    }
}
