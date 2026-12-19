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

pub mod draw;
pub mod measure;
pub mod nodes;
pub mod overlay;
pub mod select;
pub mod tools;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ricuci_doc::{
    Command, CommandError, CommandKind, Document, History, MachineOutput, ObjectId, StitchCache,
    StitchError, Thread,
};
use ricuci_formats::Format;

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
}

/// One node of one shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeRef {
    /// The shape object.
    pub object: ObjectId,
    /// Index of the node.
    pub index: usize,
}

/// The open document and the state of the editing.
#[derive(Debug)]
pub struct Editor {
    doc: Document,
    history: History,
    cache: StitchCache,
    selection: Vec<ObjectId>,
    selected_node: Option<NodeRef>,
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
        };
        editor.refresh();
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

    /// Rebuilds the export and the mesh if the document changed since the last
    /// call. Returns `true` when it did.
    pub fn refresh(&mut self) -> bool {
        if !self.stale {
            return false;
        }
        self.stale = false;
        let output = self.doc.to_machine(&mut self.cache);
        self.cache.retain(&self.doc);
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
        true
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
    fn tools_of_the_expert_mode() {
        let expert: Vec<Tool> = Tool::ALL.into_iter().filter(|t| t.expert_only()).collect();
        assert_eq!(expert, [Tool::Nodes, Tool::Measure]);
        assert!(!Tool::Nodes.available_in(Mode::Simple));
        assert!(Tool::Nodes.available_in(Mode::Expert));
        assert!(Tool::Fill.available_in(Mode::Simple));
    }
}
