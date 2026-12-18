//! Undo/redo: a snapshot stack with labels.
//!
//! One user operation is one `push` (taken before the change, like the
//! original's `EditorModel.mutate`); `undo` restores the previous snapshot
//! and returns the label of the step it undid.

use crate::Project;

/// Snapshot history. Both stacks are capped: pushing past the limit drops
/// the oldest step.
#[derive(Debug, Clone)]
pub struct History {
    limit: usize,
    undo_stack: Vec<(String, Project)>,
    redo_stack: Vec<(String, Project)>,
}

/// The default cap (original: the editor keeps no fixed cap; P1 picks 100).
pub const DEFAULT_LIMIT: usize = 100;

impl Default for History {
    fn default() -> Self {
        History::new()
    }
}

impl History {
    /// A history holding up to [`DEFAULT_LIMIT`] steps.
    pub fn new() -> History {
        History::with_limit(DEFAULT_LIMIT)
    }

    /// A history with a custom cap; at least one step is always kept.
    pub fn with_limit(limit: usize) -> History {
        History {
            limit: limit.max(1),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// The cap.
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Records the project as it is **before** the next change, labelling the
    /// step. Any redoable steps are dropped, as in the original.
    pub fn push(&mut self, project: &Project, label: impl Into<String>) {
        self.undo_stack.push((label.into(), project.clone()));
        self.redo_stack.clear();
        while self.undo_stack.len() > self.limit {
            self.undo_stack.remove(0);
        }
    }

    /// Restores the previous snapshot into `project`, keeping the current
    /// state for `redo`. Returns the label of the step that was undone.
    pub fn undo(&mut self, project: &mut Project) -> Option<&str> {
        let (label, snapshot) = self.undo_stack.pop()?;
        let current = std::mem::replace(project, snapshot);
        self.redo_stack.push((label, current));
        self.redo_stack.last().map(|(label, _)| label.as_str())
    }

    /// Re-applies the step last undone, restoring into `project`. Returns
    /// the label of the step that was redone.
    pub fn redo(&mut self, project: &mut Project) -> Option<&str> {
        let (label, snapshot) = self.redo_stack.pop()?;
        let current = std::mem::replace(project, snapshot);
        self.undo_stack.push((label, current));
        while self.undo_stack.len() > self.limit {
            self.undo_stack.remove(0);
        }
        self.undo_stack.last().map(|(label, _)| label.as_str())
    }

    /// Whether there is a step to undo.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether there is a step to redo.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// The undo stack's labels, oldest first.
    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.undo_stack.iter().map(|(label, _)| label.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::History;
    use crate::Project;

    #[test]
    fn undo_redo_round_trip_with_labels() {
        let mut project = Project::new(1920, 1080, 30.0);
        let mut history = History::new();
        assert!(!history.can_undo());

        history.push(&project, "set size");
        project.width = 3840;
        assert!(history.can_undo());

        assert_eq!(history.undo(&mut project), Some("set size"));
        assert_eq!(project.width, 1920);
        assert!(history.can_redo());

        assert_eq!(history.redo(&mut project), Some("set size"));
        assert_eq!(project.width, 3840);
        assert!(!history.can_redo());
        assert_eq!(history.undo(&mut project), Some("set size"));
    }

    #[test]
    fn pushing_drops_the_redo_tail() {
        let mut project = Project::new(1920, 1080, 30.0);
        let mut history = History::new();
        history.push(&project, "one");
        project.width = 100;
        assert_eq!(history.undo(&mut project), Some("one"));
        history.push(&project, "two");
        assert!(!history.can_redo(), "a new step invalidates redo");
    }

    #[test]
    fn the_stack_caps_at_the_limit() {
        let mut project = Project::new(1920, 1080, 30.0);
        let mut history = History::with_limit(3);
        for step in 0..5 {
            history.push(&project, format!("step {step}"));
        }
        assert_eq!(history.labels().count(), 3);
        assert_eq!(
            history.labels().collect::<Vec<_>>(),
            vec!["step 2", "step 3", "step 4"],
            "the oldest steps fell off"
        );
        let mut undone = Vec::new();
        while let Some(label) = history.undo(&mut project) {
            undone.push(label.to_string());
        }
        assert_eq!(undone, vec!["step 4", "step 3", "step 2"]);
        assert!(!history.can_undo());
    }
}
