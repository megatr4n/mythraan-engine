use mythraan_ecs::World;
use mythraan_runtime::StudioTarget;
use thiserror::Error;

use super::SceneEdit;

/// The linear undo/redo history for one open studio scene.
///
/// Start a fresh history when the studio replaces the scene. Revision identities
/// are never reused within a history, including when an edit drops the redo branch.
#[derive(Default)]
pub struct SceneHistory {
    entries: Vec<Entry>,
    cursor: usize,
    latest_revision: u64,
    saved_revision: u64,
}

struct Entry {
    edit: SceneEdit,
    revision: u64,
}

/// An edit could not be recorded or replayed.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum HistoryError {
    /// The command's scene or expected authored state no longer matches.
    #[error("the scene does not match the history command")]
    Conflict,
    /// The history cannot issue another revision identity.
    #[error("scene history revisions exhausted")]
    RevisionExhausted,
}

impl SceneHistory {
    /// Returns whether an edit is available to undo.
    #[must_use]
    pub const fn can_undo(&self) -> bool {
        self.cursor != 0
    }

    /// Returns whether an edit is available to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    /// Returns whether the current revision differs from the last saved revision.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.revision() != self.saved_revision
    }

    /// Records the current revision after a successful save.
    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision();
    }

    /// Applies an edit at the frame boundary and records it on success.
    ///
    /// # Errors
    /// Returns an error if the edit conflicts with the world or revisions are exhausted.
    pub fn execute(&mut self, world: &mut World, mut edit: SceneEdit) -> Result<(), HistoryError> {
        let revision = self.next_revision()?;
        if !edit.apply(world) {
            return Err(HistoryError::Conflict);
        }
        self.append(edit, revision);
        Ok(())
    }

    /// Records an edit already applied by the studio, such as a completed drag.
    ///
    /// # Errors
    /// Returns an error if the result does not match the world or revisions are exhausted.
    pub fn record_applied(&mut self, world: &World, edit: SceneEdit) -> Result<(), HistoryError> {
        let revision = self.next_revision()?;
        if !edit.is_applied(world) {
            return Err(HistoryError::Conflict);
        }
        self.append(edit, revision);
        Ok(())
    }

    /// Undoes an edit at the frame boundary. Returns false if history is empty.
    ///
    /// # Errors
    /// Returns an error if the edit conflicts with the world. The cursor stays put.
    pub fn undo(&mut self, world: &mut World) -> Result<bool, HistoryError> {
        let Some(entry) = self
            .cursor
            .checked_sub(1)
            .and_then(|index| self.entries.get_mut(index))
        else {
            return Ok(false);
        };
        if !entry.edit.revert(world) {
            return Err(HistoryError::Conflict);
        }
        self.cursor -= 1;
        Ok(true)
    }

    /// Redoes an edit at the frame boundary. Returns false at the end of history.
    ///
    /// # Errors
    /// Returns an error if the edit conflicts with the world. The cursor stays put.
    pub fn redo(&mut self, world: &mut World) -> Result<bool, HistoryError> {
        let Some(entry) = self.entries.get_mut(self.cursor) else {
            return Ok(false);
        };
        if !entry.edit.apply(world) {
            return Err(HistoryError::Conflict);
        }
        self.cursor += 1;
        Ok(true)
    }

    fn revision(&self) -> u64 {
        self.cursor
            .checked_sub(1)
            .and_then(|index| self.entries.get(index))
            .map_or(0, |entry| entry.revision)
    }

    pub(crate) fn replay_target(&self, redo: bool) -> Option<StudioTarget> {
        let index = if redo {
            self.cursor
        } else {
            self.cursor.checked_sub(1)?
        };
        Some(self.entries.get(index)?.edit.target().clone())
    }

    fn next_revision(&self) -> Result<u64, HistoryError> {
        self.latest_revision
            .checked_add(1)
            .ok_or(HistoryError::RevisionExhausted)
    }

    fn append(&mut self, edit: SceneEdit, revision: u64) {
        self.entries.truncate(self.cursor);
        self.entries.push(Entry { edit, revision });
        self.cursor = self.entries.len();
        self.latest_revision = revision;
    }
}

#[cfg(test)]
mod tests;
