// SPDX-License-Identifier: AGPL-3.0-or-later

//! Undo and redo (ADR 0013, point 7).
//!
//! # Contract
//!
//! - Each step keeps the command, its inverse and a [`CommandKind`].
//! - **Undo** applies the inverse. **Redo** applies the original command
//!   again: by determinism it gives the same document as the first time.
//! - A new command after an Undo drops the steps to redo.
//! - At most [`History::LIMIT`] steps, and at most [`History::MAX_BYTES`]
//!   of memory held by the steps to undo and to redo, estimated from the
//!   objects, nodes, records and ids of their commands; past either limit
//!   the oldest steps go. The last step always stays (one step is at most a
//!   few hundred MB: [`crate::MAX_BLOCK_POINTS`] records twice).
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
    undo: Vec<Step>,
    redo: Vec<Step>,
    preview: Option<Step>,
    current: u64,
    saved: u64,
    serial: u64,
    /// Estimated bytes of the steps in `undo` and `redo`.
    held: usize,
}

#[derive(Clone, Debug)]
struct Step {
    command: Command,
    inverse: Command,
    kind: CommandKind,
    before: u64,
    after: u64,
    /// Estimated bytes of `command` and `inverse`.
    bytes: usize,
}

impl History {
    fn record(&mut self, command: Command, inverse: Command, kind: CommandKind) {
        self.serial = self.serial.wrapping_add(1);
        let bytes = command.held_bytes().saturating_add(inverse.held_bytes());
        let step = Step {
            command,
            inverse,
            kind,
            before: self.current,
            after: self.serial,
            bytes,
        };
        self.current = step.after;
        for dropped in self.redo.drain(..) {
            self.held = self.held.saturating_sub(dropped.bytes);
        }
        self.held = self.held.saturating_add(step.bytes);
        self.undo.push(step);
        let mut oldest = 0;
        while self.undo.len() - oldest > 1
            && (self.undo.len() - oldest > Self::LIMIT || self.held > Self::MAX_BYTES)
        {
            self.held = self.held.saturating_sub(self.undo[oldest].bytes);
            oldest += 1;
        }
        self.undo.drain(..oldest);
    }

    /// Most steps kept.
    pub const LIMIT: usize = 500;

    /// Most memory held by the steps, estimated (see the module rules).
    pub const MAX_BYTES: usize = 256 << 20;

    /// Estimated memory held by the steps to undo and to redo, bytes.
    #[must_use]
    pub fn held_bytes(&self) -> usize {
        self.held
    }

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
        self.cancel(doc)?;
        let inverse = command.apply(doc)?;
        self.record(command, inverse, kind);
        Ok(())
    }

    /// Undoes the last step and returns its label; `None` with nothing to
    /// undo.
    ///
    /// # Errors
    ///
    /// The error of the inverse command, which a correct history never gives.
    pub fn undo(&mut self, doc: &mut Document) -> Result<Option<CommandKind>, CommandError> {
        self.cancel(doc)?;
        if let Some(step) = self.undo.last() {
            step.inverse.apply(doc)?;
            let step = self.undo.pop().ok_or(CommandError::Empty)?;
            self.current = step.before;
            let kind = step.kind;
            self.redo.push(step);
            Ok(Some(kind))
        } else {
            Ok(None)
        }
    }

    /// Redoes the last undone step and returns its label; `None` with nothing
    /// to redo.
    ///
    /// # Errors
    ///
    /// The error of the command, which a correct history never gives.
    pub fn redo(&mut self, doc: &mut Document) -> Result<Option<CommandKind>, CommandError> {
        self.cancel(doc)?;
        if let Some(step) = self.redo.last() {
            step.command.apply(doc)?;
            let step = self.redo.pop().ok_or(CommandError::Empty)?;
            self.current = step.after;
            let kind = step.kind;
            self.undo.push(step);
            Ok(Some(kind))
        } else {
            Ok(None)
        }
    }

    /// Label of the step that Undo would undo.
    #[must_use]
    pub fn undo_kind(&self) -> Option<CommandKind> {
        self.undo.last().map(|s| s.kind)
    }

    /// Label of the step that Redo would redo.
    #[must_use]
    pub fn redo_kind(&self) -> Option<CommandKind> {
        self.redo.last().map(|s| s.kind)
    }

    /// Shows `command` as the preview of a gesture (see the module rules).
    ///
    /// # Errors
    ///
    /// The error of the command; the document is then as before the gesture
    /// and no preview is active.
    pub fn preview(&mut self, doc: &mut Document, command: Command) -> Result<(), CommandError> {
        self.cancel(doc)?;
        let inverse = command.apply(doc)?;
        let kind = command.kind();
        self.preview = Some(Step {
            command,
            inverse,
            kind,
            before: self.current,
            after: self.current,
            // Counted when the preview becomes a step.
            bytes: 0,
        });
        Ok(())
    }

    /// Records the active preview as one step labelled `kind` (or the kind of
    /// its command). Returns `false` without a preview.
    pub fn commit(&mut self, kind: Option<CommandKind>) -> bool {
        if let Some(step) = self.preview.take() {
            self.record(step.command, step.inverse, kind.unwrap_or(step.kind));
            true
        } else {
            false
        }
    }

    /// Ends the active preview and puts the document back as it was before
    /// the gesture.
    ///
    /// # Errors
    ///
    /// The error of the inverse command, which a correct history never gives.
    pub fn cancel(&mut self, doc: &mut Document) -> Result<(), CommandError> {
        if let Some(step) = &self.preview {
            step.inverse.apply(doc)?;
        }
        self.preview = None;
        Ok(())
    }

    /// A gesture preview is active.
    #[must_use]
    pub fn in_preview(&self) -> bool {
        self.preview.is_some()
    }

    /// Remembers the current step as saved.
    pub fn mark_saved(&mut self) {
        self.saved = self.current;
    }

    /// The document is at the step of the last save (true for a new history).
    #[must_use]
    pub fn is_saved(&self) -> bool {
        self.preview.is_none() && self.current == self.saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_history_is_saved() {
        let history = History::new();
        assert!(history.is_saved());
        assert_eq!(history.undo_kind(), None);
        assert_eq!(history.redo_kind(), None);
    }
}
