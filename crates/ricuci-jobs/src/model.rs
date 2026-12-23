// SPDX-License-Identifier: AGPL-3.0-or-later

//! The findings of the check in bytes: an [`Issue`] carries the command that
//! fixes it, so every type of a [`Command`] is here.

use ricuci_doc::check::{Detail, Issue, NoFix, Rule, Severity};
use ricuci_doc::{
    AppliqueBorder, AppliqueMethod, AppliqueParams, BlockKind, BlockPoint, BuiltinFont, Command,
    Contour, ContourRole, DocSettings, Fabric, FillParams, FontRef, HoopSize, MirrorAxis, Node,
    NodeKind, Object, ObjectBody, ObjectId, Placement, Production, RunningParams, SatinFillParams,
    SatinParams, Shape, StitchError, StitchSpec, TextLayout, TextObject, TextSpec, TextStitch,
    Thread, TransformOp,
};
use ricuci_text::catalog::SourceId;

use crate::JobError;
use crate::wire::{Reader, Wire, Writer, wire_enum, wire_struct};

impl Wire for ObjectId {
    fn put(&self, out: &mut Writer<'_>) {
        self.0.put(out);
    }
    fn get(input: &mut Reader<'_>) -> Result<Self, JobError> {
        u64::get(input).map(Self)
    }
}

wire_struct!(Issue {
    detail,
    severity,
    objects,
    at,
    fix,
    no_fix,
});
wire_enum!(Severity {
    0 => Info,
    1 => Warning,
    2 => Error,
});
wire_enum!(Rule {
    0 => Layers,
    1 => WideSatin,
    2 => JumpWithoutTrim,
    3 => ColorChanges,
    4 => OutsideHoop,
    5 => SeparateTwins,
    6 => NotStitched,
    7 => SmallText,
    8 => MissingFont,
    9 => MissingGlyphs,
    10 => Unfinished,
});
wire_enum!(NoFix {
    0 => DesignTooLarge,
    1 => EngineRefused,
    2 => TooMuchWork,
    3 => TooManyPoints,
    4 => FontMissing,
    5 => GlyphsMissing,
});
wire_enum!(Detail {
    0 => Layers { layers, area_mm2 },
    1 => WideSatin { width_mm },
    2 => JumpWithoutTrim { length_mm, count },
    3 => ColorChanges { now, best },
    4 => OutsideHoop { by_mm },
    5 => SeparateTwins { objects },
    6 => NotStitched { error },
    7 => SmallText { height_mm, min_mm },
    8 => MissingFont { family },
    9 => MissingGlyphs { chars },
    10 => Unfinished { rules },
});
wire_enum!(open StitchError {
    0 => InvalidParameter { name },
    1 => EmptyGeometry,
    2 => NonFinite,
    3 => OpenRegion,
    4 => TooLarge,
});

wire_enum!(Command {
    0 => AddObjects { index, objects },
    1 => RemoveObjects { ids },
    2 => Transform { ids, op },
    3 => SetNodes { id, nodes, closed },
    4 => SetStitch { ids, stitch },
    5 => SetThread { ids, thread },
    6 => Rename { id, name },
    7 => Reorder { order },
    8 => SetHoop { hoop },
    9 => SetContours { id, contours },
    10 => SetKnockouts { id, knockouts },
    11 => SetSettings { settings },
    12 => SetProduction { production },
    13 => SetBlockPoints { id, points },
    14 => SetText { id, spec, stitch },
    15 => ReplaceObjects { objects },
    16 => SetNextId(id),
    17 => Batch(commands),
    18 => Restore { document },
});
wire_enum!(TransformOp {
    0 => Translate(by),
    1 => Scale { center, sx, sy },
    2 => Rotate { center, deg },
    3 => Mirror { axis, center },
});
wire_enum!(MirrorAxis {
    0 => Horizontal,
    1 => Vertical,
});

wire_struct!(Object {
    id,
    name,
    thread,
    body,
});
wire_struct!(Thread {
    rgb,
    catalog,
    description,
    brand,
    chart,
});
wire_enum!(ObjectBody {
    0 => Shape { shape, stitch, contours, knockouts },
    1 => StitchBlock { points, color_change_at },
    2 => Text(text),
});
wire_struct!(Shape { nodes, closed });
wire_struct!(Node { pos, kind });
wire_enum!(NodeKind {
    0 => Auto,
    1 => Curve { handle_in, handle_out },
    2 => Corner,
});
wire_struct!(Contour { shape, role });
wire_enum!(ContourRole {
    0 => Add,
    1 => Cut,
});
wire_struct!(BlockPoint { pos, kind });
wire_enum!(BlockKind {
    0 => Stitch,
    1 => Jump,
    2 => Trim,
    3 => Stop,
});

wire_struct!(TextObject {
    spec,
    stitch,
    placement,
});
wire_struct!(Placement { origin, angle_deg });
wire_struct!(TextSpec {
    text,
    font,
    height_mm,
    spacing_mm,
    kerning,
    layout,
    tie_letters,
});
wire_enum!(TextLayout {
    0 => Line { curvature },
    1 => Monogram,
});
wire_enum!(FontRef {
    0 => Builtin(font),
    1 => Library { source, key, family, url, digest },
    2 => Local { family, digest },
});
wire_enum!(BuiltinFont {
    0 => BebasNeue,
    1 => Pacifico,
    2 => InstrumentSerif,
    3 => PlayfairDisplay,
    4 => Caveat,
    5 => IbmPlexMono,
});
wire_enum!(SourceId {
    0 => GoogleFonts,
    1 => Fontsource,
});
wire_enum!(TextStitch {
    0 => Satin(params),
    1 => Fill(params),
    2 => Running(params),
});

wire_enum!(StitchSpec {
    0 => Running(params),
    1 => Satin(params),
    2 => Fill(params),
    3 => Applique(params),
});
wire_struct!(RunningParams {
    pitch,
    passes,
    curve_tolerance,
    long_tie,
});
wire_struct!(SatinParams {
    width,
    density,
    underlay,
    half_stitch,
    split_mm,
});
wire_struct!(FillParams {
    density,
    angle_deg,
    pitch,
    frequency,
    pull_comp,
    underlay,
    underlay_spacing,
    underlay_inset,
});
wire_struct!(SatinFillParams {
    density,
    underlay,
    pull_comp,
    split_mm,
    angle_deg,
});
wire_struct!(AppliqueParams {
    method,
    border,
    border_width,
    density,
    auto_stops,
});
wire_enum!(AppliqueMethod {
    0 => TrimInHoop,
    1 => PreCut,
});
wire_enum!(AppliqueBorder {
    0 => Satin,
    1 => Blanket,
    2 => Zigzag,
});

wire_struct!(HoopSize {
    width_mm,
    height_mm,
    name,
    declared,
});
wire_struct!(DocSettings {
    trim_jump_mm,
    overlap_mm,
    auto_holes,
    auto_merge,
});
wire_struct!(Production {
    fabric,
    stabilizer,
    needle,
    bobbin,
    notes,
});
wire_enum!(Fabric {
    0 => Cotton,
    1 => Linen,
    2 => Denim,
    3 => Fleece,
    4 => Felt,
    5 => Terry,
});
