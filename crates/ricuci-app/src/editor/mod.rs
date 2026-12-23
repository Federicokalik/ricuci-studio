// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor: the open document with its history, its stitches and what the
//! user is doing with it (ADR 0013, ADR 0015).
//!
//! [`Editor`] is the contract between the canvas (tools, `canvas.rs` and the
//! modules of this folder), the panels (`panels/`), the Trama (`trama.rs`)
//! and the application (`app.rs`). Every change of the document goes through
//! [`Editor::execute`] or a gesture preview, so it can be undone.
//!
//! - **Refresh.** After a change the export and the mesh are stale.
//!   [`Editor::refresh`] rebuilds them once and moves to a new generation; the
//!   application calls it once per frame, before the canvas. Shapes keep their
//!   stitches in the cache: only the changed ones are generated again.
//! - **Selection** is a list of object ids in the order the user picked them.
//!   Commands that remove objects drop them from the selection.
//! - **Sewing check** (P6, ADR 0017): [`Editor::refresh`] also runs the check;
//!   [`Editor::issues`] gives its findings, [`Editor::fix`] and
//!   [`Editor::fix_all`] apply the corrections as one step each.
//! - **New objects** go through [`Editor::add_object`], which applies the
//!   automatic holes and merges of the settings in the same step.

pub mod draw;
pub mod measure;
pub mod nodes;
pub mod overlay;
pub mod select;
pub mod tools;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ricuci_doc::auto::{self, AutoEffect};
use ricuci_doc::check::{self, Issue};
use ricuci_doc::density::DensityGrid;
use ricuci_doc::{
    Bounds, Command, CommandError, CommandKind, DocSettings, Document, History, MachineOutput,
    Object, ObjectBody, ObjectId, StitchCache, StitchError, Thread, Vec2,
};
use ricuci_formats::Format;
use ricuci_jobs::{Job, JobFonts};

use crate::actions::{self, Disabled};
use crate::mesh::{self, StitchMesh};

/// Source of the generation numbers: every rebuilt mesh gets the next one, in
/// every editor, so the renderer never mistakes two meshes.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// How much of the interface shows (ADR 0015, point 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Mode {
    /// Tools with names, quality presets.
    #[default]
    Simple,
    /// Nodes, Measure, every parameter, the Sequenza tab.
    Expert,
}

/// Where the panels sit (ADR 0015, point 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PanelStyle {
    /// Along the borders of the window.
    #[default]
    Docked,
    /// Over the hoop, as glass cards.
    Floating,
}

/// The tool of the canvas (mockup `Main.dc.html`, `TOOLS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tool {
    /// Pick, move and transform objects (V).
    #[default]
    Select,
    /// Move the view (H).
    Pan,
    /// Edit nodes and handles, Expert only (A).
    Nodes,
    /// Draw a running stitch line (R).
    Line,
    /// Draw the centre line of a satin column (S).
    Column,
    /// Draw the outline of a fill (F).
    Fill,
    /// Place a rectangle, ellipse or polygon (U).
    Shapes,
    /// Measure a distance and an angle, Expert only (M).
    Measure,
}

impl Tool {
    /// Every tool, in the order of the tool bar.
    pub const ALL: [Self; 8] = [
        Self::Select,
        Self::Pan,
        Self::Nodes,
        Self::Line,
        Self::Column,
        Self::Fill,
        Self::Shapes,
        Self::Measure,
    ];

    /// The tool shows only in the Expert mode.
    #[must_use]
    pub const fn expert_only(self) -> bool {
        matches!(self, Self::Nodes | Self::Measure)
    }

    /// The tool is available in `mode`.
    #[must_use]
    pub const fn available_in(self, mode: Mode) -> bool {
        !self.expert_only() || matches!(mode, Mode::Expert)
    }
}

/// The shape the Shapes tool places (ADR 0015, point 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShapeKind {
    /// Rectangle (square with Shift).
    #[default]
    Rectangle,
    /// Ellipse (circle with Shift).
    Ellipse,
    /// Regular convex polygon.
    Polygon,
    /// Heart (concave, P6).
    Heart,
    /// Five-pointed star (concave, P6).
    Star,
    /// Ring: an ellipse with a hole of half its size (P6, ADR 0017).
    Ring,
}

impl ShapeKind {
    /// Every shape, in the order of the tool bar.
    pub const ALL: [Self; 6] = [
        Self::Rectangle,
        Self::Ellipse,
        Self::Polygon,
        Self::Heart,
        Self::Star,
        Self::Ring,
    ];
}

/// One node of one shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeRef {
    /// The shape object.
    pub object: ObjectId,
    /// The contour: `None` for the main shape, `Some(i)` for its more
    /// contour `i` (ADR 0017, point 1).
    pub contour: Option<usize>,
    /// Index of the node.
    pub index: usize,
}

/// Where the sewing check of the current generation is (ADR 0029).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckState {
    /// Still to be made, here or by a job.
    Due,
    /// Asked with [`Editor::check_job`].
    Asked,
    /// [`Editor::issues`] are those of this generation.
    Done,
}

/// The open document and the state of the editing.
#[derive(Debug)]
pub struct Editor {
    doc: Document,
    history: History,
    cache: StitchCache,
    selection: Vec<ObjectId>,
    selected_node: Option<NodeRef>,
    /// A text the user asked to edit with a double click (the app opens the
    /// Lettering page with it).
    open_text: Option<ObjectId>,
    /// A page a panel asked to open (P8: the check opens «Dividi su più
    /// telai» and the work sheet).
    page_request: Option<crate::pages::Page>,
    /// A font the user asked to download again from the properties (the app
    /// passes it to the font libraries).
    redownload: Option<ricuci_doc::FontRef>,
    /// Active tool.
    pub tool: Tool,
    /// Simple or Expert.
    pub mode: Mode,
    /// Docked or floating panels.
    pub panels: PanelStyle,
    /// Shape of the Shapes tool.
    pub shape_kind: ShapeKind,
    /// Corners of the polygon of the Shapes tool, 3 to 12.
    pub polygon_sides: u8,
    /// New Line, Column and Fill nodes are Auto (smooth) rather than Corner.
    pub smooth_curves: bool,
    /// Thread of the next new object.
    pub new_thread: Thread,
    file_name: String,
    origin: Option<Format>,
    stale: bool,
    generation: u64,
    output: Arc<MachineOutput>,
    /// Index of each refused object in `output.skipped`: the canvas asks for
    /// every object at every frame.
    errors: HashMap<ObjectId, usize>,
    /// Stitches of each exported object (needle penetrations, as the Trama
    /// and the status bar count them).
    stitches: HashMap<ObjectId, usize>,
    mesh: Arc<StitchMesh>,
    /// Findings of the sewing check: those of the last one that ended.
    issues: Vec<Issue>,
    check: CheckState,
    /// The check runs in a job: [`Editor::refresh`] leaves it due.
    check_in_job: bool,
    /// Someone read the document of this generation before its findings came.
    read_early: bool,
    /// Density map and the generation it was built for.
    density: Option<(u64, Arc<DensityGrid>)>,
    /// Order with the fewest colour changes and the generation it was
    /// computed for (the Sequence panel asks for it at every frame).
    optimal_order: Option<(u64, Arc<Vec<ObjectId>>)>,
    /// Outlines the overlay draws, ready in the design.
    outlines: RefCell<overlay::OutlineCache>,
    /// The box of the selection, which the overlay, the tools and the
    /// properties ask for at every frame.
    selection_box: RefCell<Option<SelectionBox>>,
    /// Whether Unisci and Sottrai apply to the selection, which the command
    /// list and the properties ask for at every frame.
    joins: RefCell<Option<KeptJoins>>,
}

/// The answers of Unisci and Sottrai on a selection: why each is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Joins {
    pub merge: Result<(), Disabled>,
    pub subtract: Result<(), Disabled>,
}

/// The answers for the objects `ids` in the document of `generation`.
#[derive(Debug)]
struct KeptJoins {
    generation: u64,
    ids: Vec<ObjectId>,
    joins: Joins,
}

/// The box of the objects `ids` in the document of `generation`.
#[derive(Debug)]
struct SelectionBox {
    generation: u64,
    ids: Vec<ObjectId>,
    bounds: Option<Bounds>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

impl Editor {
    /// An editor with an empty 100 × 100 mm document.
    #[must_use]
    pub fn new() -> Self {
        Self::from_document(Document::new(), String::new(), None)
    }

    /// An editor on `doc`, opened from `file_name` (empty for a new
    /// document); `origin` is the machine format it was read from, `None` for
    /// a new document or a `.ric` file.
    #[must_use]
    pub fn from_document(doc: Document, file_name: String, origin: Option<Format>) -> Self {
        let mut editor = Self {
            doc,
            history: History::new(),
            cache: StitchCache::new(),
            selection: Vec::new(),
            selected_node: None,
            open_text: None,
            page_request: None,
            redownload: None,
            tool: Tool::default(),
            mode: Mode::default(),
            panels: PanelStyle::default(),
            shape_kind: ShapeKind::default(),
            polygon_sides: 6,
            smooth_curves: true,
            new_thread: Thread::rgb(crate::mesh::FALLBACK_PALETTE[1]),
            file_name,
            origin,
            stale: true,
            generation: 0,
            output: Arc::default(),
            errors: HashMap::new(),
            stitches: HashMap::new(),
            mesh: Arc::default(),
            issues: Vec::new(),
            check: CheckState::Due,
            check_in_job: false,
            read_early: false,
            density: None,
            optimal_order: None,
            outlines: RefCell::default(),
            selection_box: RefCell::default(),
            joins: RefCell::default(),
        };
        // The check waits for the first `refresh`: the app opens the file
        // before it says who runs it.
        editor.rebuild();
        editor
    }

    /// The document.
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Name of the file the document came from, with its extension; empty
    /// for a new document.
    #[must_use]
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// Sets the file name, after a save.
    pub fn set_file_name(&mut self, name: String) {
        self.file_name = name;
    }

    /// The machine format the document was read from.
    #[must_use]
    pub fn origin(&self) -> Option<Format> {
        self.origin
    }

    /// Applies `command` as one step of the history.
    ///
    /// # Errors
    ///
    /// The error of the command; nothing changes.
    pub fn execute(&mut self, command: Command) -> Result<(), CommandError> {
        let kind = command.kind();
        self.execute_as(command, kind)
    }

    /// Applies `command` as one step labelled `kind`.
    ///
    /// # Errors
    ///
    /// The error of the command; nothing changes.
    pub fn execute_as(&mut self, command: Command, kind: CommandKind) -> Result<(), CommandError> {
        self.history.execute_as(&mut self.doc, command, kind)?;
        self.changed();
        Ok(())
    }

    /// Undoes the last step and returns its label.
    pub fn undo(&mut self) -> Option<CommandKind> {
        match self.history.undo(&mut self.doc) {
            Ok(kind) => {
                if kind.is_some() {
                    self.changed();
                }
                kind
            }
            Err(err) => {
                log::error!("undo failed: {err}");
                None
            }
        }
    }

    /// Redoes the last undone step and returns its label.
    pub fn redo(&mut self) -> Option<CommandKind> {
        match self.history.redo(&mut self.doc) {
            Ok(kind) => {
                if kind.is_some() {
                    self.changed();
                }
                kind
            }
            Err(err) => {
                log::error!("redo failed: {err}");
                None
            }
        }
    }

    /// Label of the step Undo would undo.
    #[must_use]
    pub fn undo_kind(&self) -> Option<CommandKind> {
        self.history.undo_kind()
    }

    /// Label of the step Redo would redo.
    #[must_use]
    pub fn redo_kind(&self) -> Option<CommandKind> {
        self.history.redo_kind()
    }

    /// Shows `command` as the preview of a gesture: each call starts from the
    /// document before the gesture ([`History::preview`]).
    ///
    /// # Errors
    ///
    /// The error of the command; the document is then as before the gesture.
    pub fn preview(&mut self, command: Command) -> Result<(), CommandError> {
        let result = self.history.preview(&mut self.doc, command);
        self.changed();
        result
    }

    /// Records the gesture as one step. Returns `false` without a preview.
    pub fn commit(&mut self, kind: Option<CommandKind>) -> bool {
        self.history.commit(kind)
    }

    /// Ends the gesture and puts the document back.
    pub fn cancel(&mut self) {
        if let Err(err) = self.history.cancel(&mut self.doc) {
            log::error!("cancel failed: {err}");
        }
        self.changed();
    }

    /// A gesture preview is active.
    #[must_use]
    pub fn in_preview(&self) -> bool {
        self.history.in_preview()
    }

    /// Selected objects, in the order they were picked.
    #[must_use]
    pub fn selection(&self) -> &[ObjectId] {
        &self.selection
    }

    /// `id` is selected.
    #[must_use]
    pub fn is_selected(&self, id: ObjectId) -> bool {
        self.selection.contains(&id)
    }

    /// Selects exactly `ids` (those in the document, each once).
    pub fn set_selection(&mut self, ids: Vec<ObjectId>) {
        let mut selection: Vec<ObjectId> = Vec::with_capacity(ids.len());
        for id in ids {
            if self.doc.object(id).is_some() && !selection.contains(&id) {
                selection.push(id);
            }
        }
        if let Some(node) = self.selected_node
            && !selection.contains(&node.object)
        {
            self.selected_node = None;
        }
        self.selection = selection;
    }

    /// Adds `id` to the selection, or removes it if it is there.
    pub fn toggle_selection(&mut self, id: ObjectId) {
        let mut ids = self.selection.clone();
        if let Some(i) = ids.iter().position(|&s| s == id) {
            ids.remove(i);
        } else {
            ids.push(id);
        }
        self.set_selection(ids);
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self) {
        self.set_selection(Vec::new());
    }

    /// The node chosen with the Nodes tool.
    #[must_use]
    pub fn selected_node(&self) -> Option<NodeRef> {
        self.selected_node
    }

    /// Chooses a node (its object must be selected) or none.
    pub fn set_selected_node(&mut self, node: Option<NodeRef>) {
        self.selected_node = node.filter(|n| self.selection.contains(&n.object));
    }

    /// Asks the app to open the Lettering page on the text `id`.
    pub fn request_open_text(&mut self, id: ObjectId) {
        self.open_text = Some(id);
    }

    /// The text to open in the Lettering page, once.
    pub fn take_open_text(&mut self) -> Option<ObjectId> {
        self.open_text.take()
    }

    /// Asks the app to open `page`.
    pub fn request_page(&mut self, page: crate::pages::Page) {
        self.page_request = Some(page);
    }

    /// The page a panel asked to open, once.
    pub fn take_page_request(&mut self) -> Option<crate::pages::Page> {
        self.page_request.take()
    }

    /// Asks the app to download `font` again (a missing font of a text).
    pub fn request_redownload(&mut self, font: ricuci_doc::FontRef) {
        self.redownload = Some(font);
    }

    /// The font to download again, once.
    pub fn take_redownload(&mut self) -> Option<ricuci_doc::FontRef> {
        self.redownload.take()
    }

    /// The flattened outlines of the letters of the text `id`, in the design
    /// (mm, y up); empty for another object or a missing font.
    #[must_use]
    pub fn text_rings(&self, id: ObjectId) -> Vec<Vec<Vec2>> {
        self.doc
            .object(id)
            .map(|object| self.cache.text_rings(object))
            .unwrap_or_default()
    }

    /// The outline of `object`, an object of the document, for the overlay:
    /// flattened within `tolerance` mm, made once and kept until the object
    /// changes.
    pub(crate) fn outline(&self, object: &Object, tolerance: f64) -> Option<Arc<overlay::Outline>> {
        self.outlines.borrow_mut().get(
            object,
            tolerance,
            (!self.stale).then_some(self.generation),
            || self.doc.bounds_of_with(&self.cache, &[object.id]).is_some(),
            || self.cache.text_rings(object),
        )
    }

    /// The topmost object under `point`, texts included
    /// ([`Document::pick_with`]).
    #[must_use]
    pub fn pick(&self, point: Vec2, tolerance: f64) -> Option<ObjectId> {
        self.doc.pick_with(&self.cache, point, tolerance)
    }

    /// The objects whose box is inside `area`, texts included
    /// ([`Document::pick_rect_with`]).
    #[must_use]
    pub fn pick_rect(&self, area: Bounds) -> Vec<ObjectId> {
        self.doc.pick_rect_with(&self.cache, area)
    }

    /// The box of the objects `ids`, texts included
    /// ([`Document::bounds_of_with`]). The box of the selection is computed
    /// once per generation; while the document is ahead of its generation (a
    /// gesture before the refresh) it is computed at each call.
    #[must_use]
    pub fn bounds_of(&self, ids: &[ObjectId]) -> Option<Bounds> {
        if self.stale || ids != self.selection {
            return self.compute_bounds(ids);
        }
        let mut kept = self.selection_box.borrow_mut();
        if let Some(kept) = kept.as_ref()
            && kept.generation == self.generation
            && kept.ids == ids
        {
            return kept.bounds;
        }
        let bounds = self.compute_bounds(ids);
        *kept = Some(SelectionBox {
            generation: self.generation,
            ids: ids.to_vec(),
            bounds,
        });
        bounds
    }

    /// The box of `ids`, with one pass over the document: a search of the
    /// document for each of many objects would be quadratic.
    fn compute_bounds(&self, ids: &[ObjectId]) -> Option<Bounds> {
        if ids.len() < 8 {
            return self.doc.bounds_of_with(&self.cache, ids);
        }
        let wanted: HashSet<ObjectId> = ids.iter().copied().collect();
        self.doc
            .objects
            .iter()
            .filter(|object| wanted.contains(&object.id))
            .filter_map(|object| match object.body {
                // Only the stitch cache knows the letters.
                ObjectBody::Text(_) => self.doc.bounds_of_with(&self.cache, &[object.id]),
                _ => object.bounds(),
            })
            .reduce(Bounds::union)
    }

    /// Whether Unisci and Sottrai apply to the selection, computed once per
    /// generation and selection, as [`Self::bounds_of`].
    pub(crate) fn joins(&self) -> Joins {
        let ids = &self.selection;
        let compute = || Joins {
            merge: actions::merge_from_selection(&self.doc, ids).map(|_| ()),
            subtract: actions::subtract_from_selection(&self.doc, ids).map(|_| ()),
        };
        if self.stale {
            return compute();
        }
        let mut kept = self.joins.borrow_mut();
        if let Some(kept) = kept.as_ref()
            && kept.generation == self.generation
            && kept.ids == *ids
        {
            return kept.joins;
        }
        let joins = compute();
        *kept = Some(KeptJoins {
            generation: self.generation,
            ids: ids.clone(),
            joins,
        });
        joins
    }

    /// The fonts the texts of the document can use (ADR 0019, point 10).
    #[must_use]
    pub fn fonts(&self) -> &ricuci_doc::FontLibrary {
        self.cache.fonts()
    }

    /// Adds a downloaded or local font (ADR 0021): the texts that waited for
    /// it get their stitches at the next refresh.
    pub fn add_font(&mut self, font: ricuci_doc::Font) -> ricuci_doc::FontDigest {
        let digest = self.cache.add_font(font);
        self.stale = true;
        digest
    }

    /// Rebuilds the export and the mesh if the document changed since the last
    /// call, and returns `true` when it did. Then runs the sewing check, unless
    /// a job does ([`Self::set_check_in_job`]).
    pub fn refresh(&mut self) -> bool {
        let rebuilt = self.stale;
        if rebuilt {
            self.rebuild();
        }
        if self.check == CheckState::Due && !self.check_in_job {
            self.issues = check::check(&self.doc, &self.output, &mut self.cache);
            self.check = CheckState::Done;
        }
        rebuilt
    }

    /// The export, the mesh and the counts of the document as it is now; the
    /// findings stay the ones before.
    fn rebuild(&mut self) {
        self.stale = false;
        let output = self.doc.to_machine(&mut self.cache);
        self.cache.retain(&self.doc);
        self.outlines.get_mut().retain(&self.doc.objects);
        self.mesh = Arc::new(mesh::build_from(&output, &self.doc));
        self.errors = output
            .skipped
            .iter()
            .enumerate()
            .map(|(index, skipped)| (skipped.id, index))
            .collect();
        self.stitches = output
            .spans
            .iter()
            .map(|span| {
                let count = output
                    .design
                    .records
                    .get(span.records.clone())
                    .map_or(0, |records| {
                        records
                            .iter()
                            .filter(|r| r.command == ricuci_doc::machine::Command::Stitch)
                            .count()
                    });
                (span.id, count)
            })
            .collect();
        self.output = Arc::new(output);
        self.generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        self.check = CheckState::Due;
        self.read_early = false;
    }

    /// Whether the check runs in a job from now on (ADR 0029): the app takes
    /// it with [`Self::check_job`] and gives the findings back with
    /// [`Self::set_issues`]. Otherwise [`Self::refresh`] runs it.
    pub fn set_check_in_job(&mut self, in_job: bool) {
        if !in_job && self.check == CheckState::Asked {
            self.check = CheckState::Due;
        }
        self.check_in_job = in_job;
    }

    /// The check of this generation, to run in a job; once per generation, and
    /// `None` while the document is ahead of it.
    pub fn check_job(&mut self) -> Option<(u64, Job)> {
        if !self.check_in_job || self.stale || self.check != CheckState::Due {
            return None;
        }
        self.check = CheckState::Asked;
        let job = Job::Check {
            document: Arc::new(self.doc.clone()),
            fonts: JobFonts::of(&self.doc, self.cache.fonts()),
        };
        Some((self.generation, job))
    }

    /// The findings of the job of `generation`; `None` when it failed, and the
    /// earlier ones stay. Dropped (`false`) when the design changed meanwhile.
    pub fn set_issues(&mut self, generation: u64, issues: Option<Vec<Issue>>) -> bool {
        if generation != self.generation || self.check != CheckState::Asked {
            return false;
        }
        self.check = CheckState::Done;
        if let Some(issues) = issues {
            self.issues = issues;
        }
        if self.read_early {
            // Who keeps something made from the findings, by generation,
            // makes it again.
            self.read_early = false;
            self.generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        }
        true
    }

    /// Says that something is being made from [`Self::issues`] and kept by
    /// generation (the pages): when findings still on their way arrive, they
    /// start a new generation.
    pub fn note_issues_read(&mut self) {
        self.read_early |= self.is_checking();
    }

    /// [`Self::check_job`] has a job to give.
    #[must_use]
    pub fn check_waits(&self) -> bool {
        self.check_in_job && !self.stale && self.check == CheckState::Due
    }

    /// The findings of the document as it is now are not there yet:
    /// [`Self::issues`] are the ones before.
    #[must_use]
    pub fn is_checking(&self) -> bool {
        self.check_in_job && (self.stale || self.check != CheckState::Done)
    }

    /// Findings of the sewing check, in the order of `ricuci_doc::check`
    /// (errors first): as of the last refresh, or of the last job that ended
    /// ([`Self::is_checking`]).
    #[must_use]
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// Applies the correction of `issue` as one step («Correzione»).
    ///
    /// # Errors
    ///
    /// [`CommandError::Empty`] for an issue without a correction, and while
    /// the findings are of an earlier design: their corrections could undo the
    /// last change. The error of the command otherwise. Nothing changes on
    /// error.
    pub fn fix(&mut self, issue: &Issue) -> Result<(), CommandError> {
        if self.is_checking() {
            return Err(CommandError::Empty);
        }
        let fix = issue.fix.clone().ok_or(CommandError::Empty)?;
        self.execute_as(fix, CommandKind::Fix)
    }

    /// Applies every correction that applies as one step («Correggi tutto»).
    ///
    /// # Errors
    ///
    /// [`CommandError::Empty`] when no correction applies, and as in
    /// [`Self::fix`].
    pub fn fix_all(&mut self) -> Result<(), CommandError> {
        if self.is_checking() {
            return Err(CommandError::Empty);
        }
        let command = check::fix_all_with(&self.doc, &self.issues, self.cache.fonts())
            .ok_or(CommandError::Empty)?;
        self.execute_as(command, CommandKind::FixAll)
    }

    /// The density map of the current design (cells of
    /// [`ricuci_doc::density::DENSITY_CELL_MM`]), built once per generation.
    pub fn density(&mut self) -> Arc<DensityGrid> {
        if let Some((generation, grid)) = &self.density
            && *generation == self.generation
        {
            return Arc::clone(grid);
        }
        let grid = Arc::new(ricuci_doc::density::density_grid(
            &self.output.design,
            ricuci_doc::density::DENSITY_CELL_MM,
        ));
        self.density = Some((self.generation, Arc::clone(&grid)));
        grid
    }

    /// The order of [`ricuci_doc::order::optimal_order`] for the current
    /// document, computed once per generation with the covers of the cache.
    pub fn optimal_order(&mut self) -> Arc<Vec<ObjectId>> {
        self.refresh();
        if let Some((generation, order)) = &self.optimal_order
            && *generation == self.generation
        {
            return Arc::clone(order);
        }
        let order = Arc::new(ricuci_doc::order::optimal_order_with(
            &self.doc,
            &mut self.cache,
        ));
        self.optimal_order = Some((self.generation, Arc::clone(&order)));
        order
    }

    /// Changes the document settings (the switches of the check) as one step.
    ///
    /// # Errors
    ///
    /// The error of the command; nothing changes.
    pub fn set_settings(&mut self, settings: DocSettings) -> Result<(), CommandError> {
        self.execute_as(Command::SetSettings { settings }, CommandKind::Settings)
    }

    /// Adds `object` at the end of the sewing order with the automatic holes
    /// or merge of the settings, as one step (ADR 0017, point 3). Returns what
    /// happened, for the message with «Annulla».
    ///
    /// # Errors
    ///
    /// The error of the command; nothing changes.
    pub fn add_object(&mut self, object: Object) -> Result<AutoEffect, CommandError> {
        let addition = auto::on_add(&self.doc, self.doc.objects.len(), object, &mut self.cache);
        let kind = match addition.effect {
            AutoEffect::Merged { .. } => CommandKind::Merge,
            AutoEffect::None | AutoEffect::Holes { .. } => CommandKind::Add,
        };
        self.execute_as(addition.command, kind)?;
        Ok(addition.effect)
    }

    /// Adds `objects` in their order at the end of the sewing order, each as
    /// [`Self::add_object`] would, in one step: a monogram with its frame.
    ///
    /// # Errors
    ///
    /// The error of the command; nothing changes.
    pub fn add_objects(&mut self, objects: Vec<Object>) -> Result<(), CommandError> {
        let mut scratch = self.doc.clone();
        let mut history = History::new();
        let mut commands = Vec::with_capacity(objects.len());
        for object in objects {
            let index = scratch.objects.len();
            let addition = auto::on_add(&scratch, index, object, &mut self.cache);
            history.execute(&mut scratch, addition.command.clone())?;
            commands.push(addition.command);
        }
        self.execute_as(Command::Batch(commands), CommandKind::Add)
    }

    /// Generation of the current mesh: changes at every rebuild.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The machine design of the document, as of the last refresh.
    #[must_use]
    pub fn output(&self) -> &Arc<MachineOutput> {
        &self.output
    }

    /// The mesh of the document, as of the last refresh.
    #[must_use]
    pub fn mesh(&self) -> &Arc<StitchMesh> {
        &self.mesh
    }

    /// Stitches of the object `id` in the export, as of the last refresh;
    /// zero when it has none.
    #[must_use]
    pub fn stitch_count(&self, id: ObjectId) -> usize {
        self.stitches.get(&id).copied().unwrap_or(0)
    }

    /// Why the shape `id` has no stitches, as of the last refresh.
    #[must_use]
    pub fn stitch_error(&self, id: ObjectId) -> Option<&StitchError> {
        let index = *self.errors.get(&id)?;
        self.output.skipped.get(index).map(|s| &s.error)
    }

    /// Width and height of the hoop, mm.
    #[must_use]
    pub fn hoop_mm(&self) -> [f64; 2] {
        [self.doc.hoop.width_mm, self.doc.hoop.height_mm]
    }

    /// The document changed since the last save (or since it was opened).
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        !self.history.is_saved()
    }

    /// Remembers the current state as saved.
    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
    }

    /// The id of the document, made with `make` the first time (ADR 0028,
    /// point 1). The id is metadata: no Annulla step, the document does not
    /// become changed.
    pub fn ensure_document_id(&mut self, make: impl FnOnce() -> String) -> String {
        if let Some(id) = self
            .doc
            .id
            .as_ref()
            .filter(|id| ricuci_doc::is_document_id(id))
        {
            return id.clone();
        }
        let id = make();
        self.doc.id = Some(id.clone());
        id
    }

    /// After every change: export and mesh are stale, and the selection keeps
    /// only objects that still exist.
    fn changed(&mut self) {
        self.stale = true;
        let ids = std::mem::take(&mut self.selection);
        self.set_selection(ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_editor_has_an_empty_document_and_a_generation() {
        let editor = Editor::new();
        assert!(editor.document().objects.is_empty());
        assert_eq!(editor.hoop_mm(), [100.0, 100.0]);
        assert!(editor.generation() > 0);
        assert!(editor.mesh().instances.is_empty());
        assert!(!editor.is_dirty());
    }

    #[test]
    fn refresh_moves_to_a_new_generation_only_when_stale() {
        let mut editor = Editor::new();
        let first = editor.generation();
        assert!(!editor.refresh());
        assert_eq!(editor.generation(), first);
        editor.stale = true;
        assert!(editor.refresh());
        assert_ne!(editor.generation(), first);
    }

    #[test]
    fn the_stitch_count_of_an_object_matches_the_status_bar() {
        use ricuci_doc::{Object, ObjectBody, Shape, StitchKind, StitchSpec, Vec2};
        let mut editor = Editor::new();
        let ids = editor.document().new_ids(2);
        let objects = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let x = i as f64 * 30.0;
                let shape = Shape::rect(Vec2::new(x - 40.0, -10.0), Vec2::new(x - 20.0, 10.0));
                Object {
                    id,
                    name: format!("o{i}"),
                    thread: None,
                    body: ObjectBody::Shape {
                        shape,
                        stitch: StitchSpec::default_for(StitchKind::Fill),
                        contours: Vec::new(),
                        knockouts: Vec::new(),
                    },
                }
            })
            .collect();
        editor
            .execute(Command::AddObjects { index: 0, objects })
            .unwrap();
        editor.refresh();
        let total: usize = ids.iter().map(|&id| editor.stitch_count(id)).sum();
        assert!(editor.stitch_count(ids[0]) > 0);
        assert_eq!(total, editor.mesh().stats.stitches);
    }

    #[test]
    fn issues_are_checked_and_fixed_in_one_step() {
        use ricuci_doc::check::Rule;
        use ricuci_doc::{Node, NodeKind, ObjectBody, SatinParams, Shape, StitchSpec, Vec2};
        let mut editor = Editor::new();
        let id = editor.document().new_ids(1)[0];
        let line = Shape {
            nodes: vec![
                Node::new(Vec2::new(-20.0, 0.0), NodeKind::Corner),
                Node::new(Vec2::new(20.0, 0.0), NodeKind::Corner),
            ],
            closed: false,
        };
        let wide = StitchSpec::Satin(SatinParams {
            width: 8.0,
            ..SatinParams::default()
        });
        let object = Object {
            id,
            name: "colonna".into(),
            thread: None,
            body: ObjectBody::shape(line, wide),
        };
        assert_eq!(editor.add_object(object), Ok(AutoEffect::None));
        editor.refresh();
        assert_eq!(editor.issues().len(), 1);
        assert_eq!(editor.issues()[0].rule(), Rule::WideSatin);
        let issue = editor.issues()[0].clone();
        editor.fix(&issue).unwrap();
        editor.refresh();
        assert!(editor.issues().is_empty());
        assert_eq!(editor.undo(), Some(CommandKind::Fix));
        editor.refresh();
        assert_eq!(editor.issues().len(), 1);
        editor.fix_all().unwrap();
        assert_eq!(editor.undo_kind(), Some(CommandKind::FixAll));
        editor.refresh();
        assert_eq!(editor.fix_all(), Err(CommandError::Empty));

        let settings = DocSettings {
            auto_holes: false,
            ..editor.document().settings
        };
        editor.set_settings(settings).unwrap();
        assert!(!editor.document().settings.auto_holes);
        assert!(editor.density().counts.is_empty() || editor.density().cell_mm > 0.0);
    }

    /// An editor with `count` squares of 2 mm in a row, one each 3 mm.
    fn squares(count: usize) -> (Editor, Vec<ObjectId>) {
        use ricuci_doc::{Shape, StitchKind, StitchSpec};
        let mut editor = Editor::new();
        let ids = editor.document().new_ids(count);
        let objects = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let x = i as f64 * 3.0;
                Object {
                    id,
                    name: format!("q{i}"),
                    thread: None,
                    body: ObjectBody::shape(
                        Shape::rect(Vec2::new(x, 0.0), Vec2::new(x + 2.0, 2.0)),
                        StitchSpec::default_for(StitchKind::Running),
                    ),
                }
            })
            .collect();
        editor
            .execute(Command::AddObjects { index: 0, objects })
            .unwrap();
        editor.refresh();
        (editor, ids)
    }

    #[test]
    fn a_check_in_a_job_keeps_the_findings_before() {
        let mut editor = Editor::new();
        editor.set_check_in_job(true);
        let nodes = [-20.0, 20.0].map(|x| ricuci_doc::Node {
            pos: Vec2::new(x, 0.0),
            kind: ricuci_doc::NodeKind::Corner,
        });
        let line = ricuci_doc::Shape {
            nodes: nodes.to_vec(),
            closed: false,
        };
        let stitch = ricuci_doc::StitchSpec::Satin(ricuci_doc::SatinParams {
            width: 8.0,
            ..ricuci_doc::SatinParams::default()
        });
        let mut wide = Object {
            id: editor.document().new_ids(1)[0],
            name: "colonna".into(),
            thread: None,
            body: ObjectBody::shape(line, stitch),
        };
        editor.add_object(wide.clone()).unwrap();
        let _ = editor.refresh();
        let (first, _) = editor.check_job().unwrap();
        assert!(editor.is_checking());
        assert!(editor.check_job().is_none(), "asked once");

        // The design changes before the answer: it is dropped.
        wide.id = editor.document().new_ids(1)[0];
        editor.add_object(wide).unwrap();
        assert!(editor.check_job().is_none(), "ahead of the export");
        let _ = editor.refresh();
        assert!(!editor.set_issues(first, Some(Vec::new())));
        let (second, job) = editor.check_job().unwrap();
        let output = ricuci_jobs::run(&job, &ricuci_jobs::Cancel::new());
        let ricuci_jobs::JobOutput::Checked(issues) = output else {
            panic!("{output:?}");
        };
        assert!(!issues.is_empty());
        assert!(editor.set_issues(second, Some(issues.clone())));
        assert!(!editor.is_checking());
        assert_eq!(editor.generation(), second);
        editor.stale = true;
        editor.set_check_in_job(false);
        let _ = editor.refresh();
        assert_eq!(editor.issues(), issues);
    }

    #[test]
    fn findings_read_too_early_start_a_generation() {
        let mut editor = Editor::new();
        editor.set_check_in_job(true);
        editor.stale = true;
        let _ = editor.refresh();
        let (asked, _) = editor.check_job().unwrap();
        editor.note_issues_read();
        assert!(editor.set_issues(asked, Some(Vec::new())));
        assert_ne!(editor.generation(), asked);
        assert!(!editor.is_checking());
        assert!(editor.check_job().is_none());
    }

    #[test]
    fn nothing_is_fixed_from_old_findings() {
        let mut editor = Editor::new();
        editor.set_check_in_job(true);
        assert_eq!(editor.fix_all(), Err(CommandError::Empty));
    }

    #[test]
    fn the_box_of_the_selection_is_computed_once_per_generation() {
        let (mut editor, ids) = squares(12);
        editor.set_selection(ids.clone());
        let expected = editor.document().bounds_of(&ids);
        assert!(expected.is_some());
        assert_eq!(editor.bounds_of(&ids), expected);

        // A mark in the kept box: the next calls give it back, so they do not
        // compute.
        let mark = Some(Bounds {
            min: Vec2::new(-1.0, -1.0),
            max: Vec2::new(1.0, 1.0),
        });
        editor.selection_box.borrow_mut().as_mut().unwrap().bounds = mark;
        assert_eq!(editor.bounds_of(&ids), mark);
        assert!(!editor.refresh());
        assert_eq!(editor.bounds_of(editor.selection()), mark);
        // Other objects do not take its place.
        let few = [ids[2], ids[3]];
        assert_eq!(editor.bounds_of(&few), editor.document().bounds_of(&few));
        assert_eq!(editor.bounds_of(&ids), mark);

        // Another selection, then another generation: computed again.
        editor.set_selection(ids[..10].to_vec());
        let ten = editor.document().bounds_of(&ids[..10]);
        assert_eq!(editor.bounds_of(&ids[..10]), ten);
        editor.set_selection(ids.clone());
        assert_eq!(editor.bounds_of(&ids), expected);
        editor.selection_box.borrow_mut().as_mut().unwrap().bounds = mark;
        editor
            .execute(Command::RemoveObjects { ids: vec![ids[11]] })
            .unwrap();
        editor.refresh();
        assert_eq!(editor.bounds_of(editor.selection()), {
            editor.document().bounds_of(&ids[..11])
        });
    }

    #[test]
    fn the_answers_of_the_joins_are_computed_once_per_generation() {
        let (mut editor, ids) = squares(3);
        let direct = |editor: &Editor| Joins {
            merge: actions::merge_from_selection(&editor.doc, &editor.selection).map(|_| ()),
            subtract: actions::subtract_from_selection(&editor.doc, &editor.selection).map(|_| ()),
        };
        editor.set_selection(ids[..2].to_vec());
        let first = editor.joins();
        assert_eq!(first, direct(&editor));

        // A mark in the kept answers: the next calls do not compute.
        let mark = Joins {
            merge: Err(Disabled::NothingToRedo),
            subtract: Err(Disabled::NothingToRedo),
        };
        editor.joins.borrow_mut().as_mut().unwrap().joins = mark;
        assert_eq!(editor.joins(), mark);
        editor.set_selection(ids.clone());
        assert_eq!(editor.joins(), direct(&editor));
        editor.joins.borrow_mut().as_mut().unwrap().joins = mark;
        editor
            .execute(Command::RemoveObjects { ids: vec![ids[2]] })
            .unwrap();
        assert_eq!(editor.joins(), direct(&editor));
        editor.refresh();
        assert_eq!(editor.joins(), direct(&editor));
    }

    #[test]
    fn the_box_of_the_selection_follows_a_gesture() {
        use ricuci_doc::TransformOp;
        let (mut editor, ids) = squares(9);
        editor.set_selection(ids.clone());
        let before = editor.bounds_of(&ids).unwrap();
        for step in 1..4 {
            let delta = Vec2::new(f64::from(step) * 5.0, 1.0);
            editor
                .preview(Command::Transform {
                    ids: ids.clone(),
                    op: TransformOp::Translate(delta),
                })
                .unwrap();
            // Before the refresh of the frame and after it.
            assert_eq!(editor.bounds_of(&ids).unwrap().min, before.min + delta);
            editor.refresh();
            assert_eq!(editor.bounds_of(&ids).unwrap().min, before.min + delta);
        }
        editor.cancel();
        assert_eq!(editor.bounds_of(&ids), Some(before));
        editor.refresh();
        assert_eq!(editor.bounds_of(&ids), Some(before));
    }

    #[test]
    fn tools_of_the_expert_mode() {
        let expert: Vec<Tool> = Tool::ALL.into_iter().filter(|t| t.expert_only()).collect();
        assert_eq!(expert, [Tool::Nodes, Tool::Measure]);
        assert!(!Tool::Nodes.available_in(Mode::Simple));
        assert!(Tool::Nodes.available_in(Mode::Expert));
        assert!(Tool::Fill.available_in(Mode::Simple));
    }
}
