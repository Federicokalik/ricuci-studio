// SPDX-License-Identifier: AGPL-3.0-or-later

//! Undo and redo (ADR 0013, point 7).
//!
//! # Contract
//!
//! - Each step keeps the command, its inverse and a [`CommandKind`].
//! - **Undo** applies the inverse. **Redo** applies the original command
//!   again: by determinism it gives the same document as the first time.
//! - A new command after an Undo drops the steps to redo.
//! - At most [`History::LIMIT`] steps; the oldest go.
//! - **Preview of a gesture** (drag, handles, sliders): [`History::preview`]
//!   applies a command without a step, undoing the previous preview first,
//!   so each call starts from the document before the gesture.
//!   [`History::commit`] records the last preview as one step;
//!   [`History::cancel`] puts the document back. `execute`, `undo` and `redo`
//!   during a preview first cancel it.
//! - **Saved state**: [`History::mark_saved`] remembers the current step;
//!   [`History::is_saved`] tells whether the document is back there.

use crate::command::{Command, CommandError, CommandKind};
use crate::document::Document;

/// The undo and redo stacks of one document.
#[derive(Clone, Debug, Default)]
pub struct History {
    _private: (),
}

impl History {
    /// Most steps kept.
    pub const LIMIT: usize = 500;

    /// An empty history, saved.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies `command` and records a step labelled with
    /// [`Command::kind`].
    ///
    /// # Errors
    ///
    /// The error of the command; the document and the history are unchanged.
    pub fn execute(&mut self, doc: &mut Document, command: Command) -> Result<(), CommandError> {
        let kind = command.kind();
        self.execute_as(doc, command, kind)
    }

    /// Applies `command` and records a step labelled `kind`.
    ///
    /// # Errors
    ///
    /// The error of the command; the document and the history are unchanged.
    pub fn execute_as(
        &mut self,
        doc: &mut Document,
        command: Command,
        kind: CommandKind,
    ) -> Result<(), CommandError> {
        let _ = (doc, command, kind);
        Err(CommandError::NotImplemented)
    }

    /// Undoes the last step and returns its label; `None` with nothing to
    /// undo.
    ///
    /// # Errors
    ///
    /// The error of the inverse command, which a correct history never gives.
    pub fn undo(&mut self, doc: &mut Document) -> Result<Option<CommandKind>, CommandError> {
        let _ = doc;
        Ok(None)
    }

    /// Redoes the last undone step and returns its label; `None` with nothing
    /// to redo.
    ///
    /// # Errors
    ///
    /// The error of the command, which a correct history never gives.
    pub fn redo(&mut self, doc: &mut Document) -> Result<Option<CommandKind>, CommandError> {
        let _ = doc;
        Ok(None)
    }

    /// Label of the step that Undo would undo.
    #[must_use]
    pub fn undo_kind(&self) -> Option<CommandKind> {
        None
    }

    /// Label of the step that Redo would redo.
    #[must_use]
    pub fn redo_kind(&self) -> Option<CommandKind> {
        None
    }

    /// Shows `command` as the preview of a gesture (see the module rules).
    ///
    /// # Errors
    ///
    /// The error of the command; the document is then as before the gesture
    /// and no preview is active.
    pub fn preview(&mut self, doc: &mut Document, command: Command) -> Result<(), CommandError> {
        let _ = (doc, command);
        Err(CommandError::NotImplemented)
    }

    /// Records the active preview as one step labelled `kind` (or the kind of
    /// its command). Returns `false` without a preview.
    pub fn commit(&mut self, kind: Option<CommandKind>) -> bool {
        let _ = kind;
        false
    }

    /// Ends the active preview and puts the document back as it was before
    /// the gesture.
    ///
    /// # Errors
    ///
    /// The error of the inverse command, which a correct history never gives.
    pub fn cancel(&mut self, doc: &mut Document) -> Result<(), CommandError> {
        let _ = doc;
        Ok(())
    }

    /// A gesture preview is active.
    #[must_use]
    pub fn in_preview(&self) -> bool {
        false
    }

    /// Remembers the current step as saved.
    pub fn mark_saved(&mut self) {}

    /// The document is at the step of the last save (true for a new history).
    #[must_use]
    pub fn is_saved(&self) -> bool {
        true
    }
}
