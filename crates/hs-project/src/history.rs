//! Undo and redo.

use hs_model::Project;

use crate::edit::{apply, Command};
use crate::error::ProjectError;

/// Most steps kept. Older ones are forgotten.
pub const DEFAULT_LIMIT: usize = 500;

/// One undo step: the command that reverses it, and a label for the Edit menu.
#[derive(Debug, Clone, PartialEq)]
struct Step {
    undo: Command,
    label: String,
}

/// A project with its undo history.
#[derive(Debug, Clone)]
pub struct Document {
    project: Project,
    undo: Vec<Step>,
    redo: Vec<Step>,
    limit: usize,
    /// Increases on every change, including undo and redo. Use it to refresh caches.
    revision: u64,
    /// `revision` at the last save; `None` if never saved.
    saved_revision: Option<u64>,
    /// An open gesture (a drag): the steps taken during it fold into one.
    open: Option<Open>,
}

#[derive(Debug, Clone)]
struct Open {
    label: String,
    inverses: Vec<Command>,
}

impl Document {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            undo: Vec::new(),
            redo: Vec::new(),
            limit: DEFAULT_LIMIT,
            revision: 1,
            saved_revision: Some(1),
            open: None,
        }
    }

    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_revision != Some(self.revision)
    }

    /// Call after a successful save.
    pub fn mark_saved(&mut self) {
        self.saved_revision = Some(self.revision);
    }

    pub fn can_undo(&self) -> bool {
        self.open.is_none() && !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        self.open.is_none() && !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Apply an edit as one undo step. Clears the redo list.
    pub fn edit(&mut self, label: impl Into<String>, command: Command) -> Result<(), ProjectError> {
        if command.is_noop() {
            return Ok(());
        }
        let inverse = apply(&mut self.project, command)?;
        self.revision += 1;
        self.redo.clear();
        match &mut self.open {
            Some(open) => open.inverses.push(inverse),
            None => self.push_undo(Step {
                undo: inverse,
                label: label.into(),
            }),
        }
        Ok(())
    }

    fn push_undo(&mut self, step: Step) {
        self.undo.push(step);
        if self.undo.len() > self.limit {
            let extra = self.undo.len() - self.limit;
            self.undo.drain(..extra);
        }
    }

    /// Start a gesture. Edits until [`end_gesture`](Self::end_gesture) become one undo step,
    /// but each is applied immediately so the screen follows the drag.
    pub fn begin_gesture(&mut self, label: impl Into<String>) {
        if self.open.is_none() {
            self.open = Some(Open {
                label: label.into(),
                inverses: Vec::new(),
            });
        }
    }

    /// Finish the gesture. Returns whether it changed anything.
    pub fn end_gesture(&mut self) -> bool {
        let Some(open) = self.open.take() else {
            return false;
        };
        if open.inverses.is_empty() {
            return false;
        }
        // The inverses were produced in order; undo applies them newest first.
        let mut inverses = open.inverses;
        inverses.reverse();
        self.push_undo(Step {
            undo: Command::batch(inverses),
            label: open.label,
        });
        true
    }

    /// Abandon the gesture and put everything back as it was.
    pub fn cancel_gesture(&mut self) {
        let Some(open) = self.open.take() else { return };
        for inverse in open.inverses.into_iter().rev() {
            if let Err(e) = apply(&mut self.project, inverse) {
                tracing::error!(%e, "could not cancel a gesture");
            }
            self.revision += 1;
        }
    }

    pub fn in_gesture(&self) -> bool {
        self.open.is_some()
    }

    pub fn undo(&mut self) -> Result<String, ProjectError> {
        if self.open.is_some() {
            return Err(ProjectError::Rejected(
                "finish the current drag first".into(),
            ));
        }
        let step = self.undo.pop().ok_or(ProjectError::NothingTo("undo"))?;
        match apply(&mut self.project, step.undo.clone()) {
            Ok(redo) => {
                self.revision += 1;
                self.redo.push(Step {
                    undo: redo,
                    label: step.label.clone(),
                });
                Ok(step.label)
            }
            Err(e) => {
                // Keep the step so the user can try again after fixing the cause.
                self.undo.push(step);
                Err(e)
            }
        }
    }

    pub fn redo(&mut self) -> Result<String, ProjectError> {
        if self.open.is_some() {
            return Err(ProjectError::Rejected(
                "finish the current drag first".into(),
            ));
        }
        let step = self.redo.pop().ok_or(ProjectError::NothingTo("redo"))?;
        match apply(&mut self.project, step.undo.clone()) {
            Ok(undo) => {
                self.revision += 1;
                self.undo.push(Step {
                    undo,
                    label: step.label.clone(),
                });
                Ok(step.label)
            }
            Err(e) => {
                self.redo.push(step);
                Err(e)
            }
        }
    }

    /// Swap the project without touching the history. Only for tests that need an undo to fail.
    #[doc(hidden)]
    pub fn replace_project_keeping_history_for_test(&mut self, project: Project) {
        self.project = project;
    }

    /// Forget the history (after opening a different project).
    pub fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.open = None;
    }

    /// Replace the whole project, e.g. after restoring an autosave. Clears the history.
    pub fn replace(&mut self, project: Project) {
        self.project = project;
        self.clear_history();
        self.revision += 1;
    }
}
