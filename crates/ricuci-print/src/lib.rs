// SPDX-License-Identifier: AGPL-3.0-or-later

//! Work sheets and 1:1 placement prints as PDF (ADR 0024).
//!
//! Content:
//! - the page model: [`Sheet`] of [`SheetPage`]s in millimetres, origin top
//!   left, y down, with [`Item`]s (paths, polylines, text);
//! - the layouts: [`work_sheet`] (A4 work sheet, ADR 0024 point 5) and
//!   [`placement_sheet`] (1:1 placement print, point 6), from inputs the app
//!   fills; every visible text arrives from the app's catalogue
//!   ([`WorkSheetLabels`], [`PlacementLabels`]);
//! - [`to_pdf`]: the PDF with the app's fonts embedded (point 2).
//!
//! Rules (ADR 0004, ADR 0024):
//! - no UI, no platform I/O, no clock; compiles for `wasm32-unknown-unknown`;
//! - **scale**: 1 mm = 72 / 25.4 pt exactly; `/PrintScaling /None`;
//! - **determinism**: same sheet and fonts, same bytes (no date, `/ID` from
//!   a digest of the content);
//! - a content larger than the paper spans several sheets with a 10 mm
//!   overlap, join marks and the sheet number (point 4);
//! - machine designs come in 0.1 mm with y down (ADR 0011); on paper the
//!   design keeps its orientation, its origin on the needle centre.

use ricuci_doc::MachineDesign;

/// Points per millimetre: 72 / 25.4.
pub const PT_PER_MM: f64 = 72.0 / 25.4;
/// Length of the control segment of a 1:1 print, mm.
pub const CONTROL_SEGMENT_MM: f64 = 50.0;
/// Overlap of two sheets of a content larger than the paper, mm.
pub const TILE_OVERLAP_MM: f64 = 10.0;
/// Most pages of one sheet.
pub const MAX_PAGES: usize = 64;

/// Paper size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Paper {
    /// 210 × 297 mm.
    #[default]
    A4,
    /// 215.9 × 279.4 mm.
    Letter,
}

impl Paper {
    /// Width and height, portrait, mm.
    #[must_use]
    pub const fn size_mm(self) -> [f64; 2] {
        match self {
            Self::A4 => [210.0, 297.0],
            Self::Letter => [215.9, 279.4],
        }
    }
}

/// A colour as `0xRRGGBB`.
pub type Rgb = u32;

/// How a line is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// Colour.
    pub rgb: Rgb,
    /// Width, mm.
    pub width_mm: f64,
    /// Dash and gap, mm; `None` for a solid line.
    pub dash_mm: Option<[f64; 2]>,
}

/// One element of a path, page mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    /// Starts a subpath.
    MoveTo([f64; 2]),
    /// Straight segment.
    LineTo([f64; 2]),
    /// Cubic Bézier: two controls and the end.
    CubicTo([f64; 2], [f64; 2], [f64; 2]),
    /// Closes the subpath.
    Close,
}

/// Which of the app's fonts a text uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontRole {
    /// Interface text (Instrument Sans).
    #[default]
    Body,
    /// Editorial titles (Instrument Serif).
    Title,
    /// Numbers, sizes, upper-case labels (IBM Plex Mono).
    Mono,
}

/// Horizontal alignment of a text on its anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    /// The anchor is the left end.
    #[default]
    Left,
    /// The anchor is the centre.
    Center,
    /// The anchor is the right end.
    Right,
}

/// What a page holds, in drawing order.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A path, filled and/or stroked.
    Path {
        /// Elements, page mm.
        path: Vec<PathEl>,
        /// Fill colour (non-zero rule).
        fill: Option<Rgb>,
        /// Outline.
        stroke: Option<Stroke>,
    },
    /// Connected straight segments: the stitches of a colour block.
    Polyline {
        /// Points, page mm.
        points: Vec<[f64; 2]>,
        /// How it is drawn.
        stroke: Stroke,
    },
    /// One line of text.
    Text {
        /// Anchor on the baseline, page mm.
        at: [f64; 2],
        /// Size, pt.
        size_pt: f64,
        /// Font.
        font: FontRole,
        /// Colour.
        rgb: Rgb,
        /// Where the anchor is.
        align: Align,
        /// The text; a character the font lacks prints as `?`.
        text: String,
    },
}

/// One page.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPage {
    /// Width and height, mm.
    pub size_mm: [f64; 2],
    /// Content, in drawing order.
    pub items: Vec<Item>,
}

/// A document of pages.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sheet {
    /// Title of the PDF (the design name).
    pub title: String,
    /// Pages, in order.
    pub pages: Vec<SheetPage>,
}

/// The app's fonts, as TrueType or OpenType bytes (ADR 0024, point 2).
#[derive(Clone, Copy, Debug)]
pub struct SheetFonts<'a> {
    /// Instrument Sans.
    pub body: &'a [u8],
    /// Instrument Serif.
    pub title: &'a [u8],
    /// IBM Plex Mono.
    pub mono: &'a [u8],
}

/// One thread of the table of the work sheet and of the colour sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadRow {
    /// Colour.
    pub rgb: Rgb,
    /// Name, for example «Rosa antico».
    pub name: String,
    /// Catalogue code, empty when unknown.
    pub code: String,
    /// Stitches of the block.
    pub stitches: usize,
    /// Top thread, m.
    pub meters: f64,
}

/// Visible texts of the work sheet, from the app's catalogue.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WorkSheetLabels {
    /// Running head, for example «RICUCI · SCHEDA DI LAVORO».
    pub head: String,
    /// Column «#».
    pub number: String,
    /// Column «Filo».
    pub thread: String,
    /// Column «Codice».
    pub code: String,
    /// Column «Punti».
    pub stitches: String,
    /// Column «Metri».
    pub meters: String,
    /// Heading of the notes, «NOTE PER CHI RICAMA».
    pub notes: String,
    /// Heading of a part, with `{n}` and `{count}`, «Parte {n} di {count}».
    pub part: String,
    /// Footer with `{page}` and `{pages}`.
    pub page: String,
}

/// One part of a divided design on the work sheet (ADR 0022).
#[derive(Clone, Debug, PartialEq)]
pub struct PartSection {
    /// The part's file, centred on its hoop.
    pub design: MachineDesign,
    /// How to move the hoop from the previous part, already worded by the
    /// app («Sposta il telaio di 90 mm a destra…»).
    pub instruction: String,
}

/// What the work sheet shows (ADR 0024, point 5).
#[derive(Clone, Debug, PartialEq)]
pub struct WorkSheetInput {
    /// Paper.
    pub paper: Paper,
    /// Visible texts.
    pub labels: WorkSheetLabels,
    /// Design name, the title.
    pub name: String,
    /// Line under the title: file name and date.
    pub subtitle: String,
    /// The design, for the thumbnail.
    pub design: MachineDesign,
    /// Thread colours for the thumbnail, one per colour block; a block
    /// without one uses the fallback palette.
    pub block_colors: Vec<Rgb>,
    /// Label and value pairs: sizes, stitches, time, machine, hoop, fabric,
    /// stabilizer, needle, bobbin.
    pub specs: Vec<(String, String)>,
    /// The table of the threads, in sewing order.
    pub threads: Vec<ThreadRow>,
    /// Notes for the embroiderer; may be empty.
    pub notes: String,
    /// The parts of a divided design; empty otherwise.
    pub parts: Vec<PartSection>,
}

/// Where the design goes on the garment (ADR 0024, point 6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Garment {
    /// Left chest.
    #[default]
    Chest,
    /// Pocket.
    Pocket,
    /// Back.
    Back,
    /// Sleeve.
    Sleeve,
    /// Cap.
    Cap,
    /// Free: the axes only.
    Free,
}

/// What the 1:1 print draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlacementOptions {
    /// Outlines only, less ink.
    pub outline_only: bool,
    /// Axes through the needle centre.
    pub axes: bool,
    /// The sewing field of the hoop.
    pub hoop: bool,
    /// The 50 mm control segment.
    pub ruler: bool,
    /// Captions and the «up» arrow.
    pub labels: bool,
    /// The colour sequence.
    pub colors: bool,
    /// Templates per sheet: 1 or 4.
    pub copies: u8,
    /// Paper.
    pub paper: Paper,
}

impl Default for PlacementOptions {
    /// The defaults of the mockup: everything but «outlines only», one copy,
    /// A4.
    fn default() -> Self {
        Self {
            outline_only: false,
            axes: true,
            hoop: true,
            ruler: true,
            labels: true,
            colors: true,
            copies: 1,
            paper: Paper::A4,
        }
    }
}

/// Visible texts of the 1:1 print, from the app's catalogue.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PlacementLabels {
    /// «▲ ALTO».
    pub up: String,
    /// «centro ago».
    pub needle_center: String,
    /// «50 mm · controllo».
    pub control: String,
    /// «Stampa al 100 %, senza adattare alla pagina».
    pub print_at_100: String,
    /// Footer with `{paper}`, «A4 · 210 × 297 MM · SCALA 1:1».
    pub paper_line: String,
    /// Footer with `{page}` and `{pages}` for content on several sheets.
    pub page: String,
}

/// What the 1:1 print shows.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementInput {
    /// Options.
    pub options: PlacementOptions,
    /// Visible texts.
    pub labels: PlacementLabels,
    /// Design name and the line under it (sizes, stitches, hoop, garment).
    pub caption: [String; 2],
    /// Where it goes: a hint worded by the app.
    pub garment: Garment,
    /// The design, origin on the needle centre.
    pub design: MachineDesign,
    /// Thread colours, one per colour block.
    pub block_colors: Vec<Rgb>,
    /// Closed outlines of the objects, design mm (y up, origin on the
    /// needle centre), for «outlines only»; empty to outline the stitches.
    pub outlines: Vec<Vec<[f64; 2]>>,
    /// Sewing field of the hoop, mm, centred on the needle.
    pub hoop_mm: Option<[f64; 2]>,
}

/// Why a PDF could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrintError {
    /// A font cannot be read: which role.
    Font(FontRole),
    /// A coordinate or size is not finite.
    NonFinite,
    /// More than [`MAX_PAGES`] pages.
    TooManyPages,
    /// Placeholder of the P8 contracts (W0); removed at the end of the phase.
    NotImplemented,
}

impl std::fmt::Display for PrintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Font(role) => write!(f, "the {role:?} font cannot be read"),
            Self::NonFinite => f.write_str("a coordinate is not a finite number"),
            Self::TooManyPages => write!(f, "more than {MAX_PAGES} pages"),
            Self::NotImplemented => f.write_str("not implemented yet"),
        }
    }
}

impl std::error::Error for PrintError {}

/// The A4 work sheet (ADR 0024, point 5).
///
/// # Errors
///
/// [`PrintError::TooManyPages`] for a design divided in too many parts.
pub fn work_sheet(input: &WorkSheetInput) -> Result<Sheet, PrintError> {
    // W0 placeholder of the P8 contracts: slice R writes the body.
    let _ = input;
    Err(PrintError::NotImplemented)
}

/// The 1:1 placement print (ADR 0024, point 6), on several sheets when the
/// content is larger than the paper.
///
/// # Errors
///
/// [`PrintError::TooManyPages`] when the content needs too many sheets.
pub fn placement_sheet(input: &PlacementInput) -> Result<Sheet, PrintError> {
    // W0 placeholder of the P8 contracts: slice R writes the body.
    let _ = input;
    Err(PrintError::NotImplemented)
}

/// The PDF of `sheet` with `fonts` embedded (ADR 0024, points 2–4).
///
/// # Errors
///
/// [`PrintError`] for a font that cannot be read or a non-finite
/// coordinate.
pub fn to_pdf(sheet: &Sheet, fonts: &SheetFonts<'_>) -> Result<Vec<u8>, PrintError> {
    // W0 placeholder of the P8 contracts: slice R writes the body.
    let _ = (sheet, fonts);
    Err(PrintError::NotImplemented)
}
