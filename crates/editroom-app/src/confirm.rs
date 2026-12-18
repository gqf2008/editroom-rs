//! The unsaved-changes confirmation flow shared by New, Open, drag-and-drop
//! Open and Close Tab: a pure state machine so the decision ("ask or not,
//! and what does Save/Discard/Cancel do with the pending action?") is
//! testable without a window.

use std::path::PathBuf;

/// The action that was requested while the project had unsaved changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingAction {
    NewProject,
    OpenProject(PathBuf),
    CloseTab,
}

/// What the caller should do next after a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowStep {
    /// No unsaved change stood in the way: perform the action now.
    Proceed(PendingAction),
    /// The project is dirty: show the Save / Discard / Cancel panel.
    Confirm,
}

#[derive(Default, Clone)]
pub struct UnsavedFlow {
    pending: Option<PendingAction>,
}

impl UnsavedFlow {
    /// A New/Open/Close request: proceed immediately when clean, otherwise
    /// remember it and ask.
    pub fn request(&mut self, action: PendingAction, dirty: bool) -> FlowStep {
        if dirty {
            self.pending = Some(action);
            FlowStep::Confirm
        } else {
            FlowStep::Proceed(action)
        }
    }

    /// The action waiting on the confirmation panel.
    pub fn pending(&self) -> Option<&PendingAction> {
        self.pending.as_ref()
    }

    pub fn is_open(&self) -> bool {
        self.pending.is_some()
    }

    /// Save was chosen: the caller saves, then performs the returned action.
    pub fn save(&mut self) -> Option<PendingAction> {
        self.pending.take()
    }

    /// Discard was chosen: perform the returned action without saving.
    pub fn discard(&mut self) -> Option<PendingAction> {
        self.pending.take()
    }

    /// Cancel: forget the request; nothing is replaced or closed.
    pub fn cancel(&mut self) {
        self.pending = None;
    }
}

/// The pending action after a Save As prompt opened by the unsaved-changes
/// panel. Armed only when that panel's Save has to ask for a path, and
/// disarmed on any cancellation, so a later ordinary Save As can never run a
/// stale action.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct SaveAsFlow {
    after: Option<PendingAction>,
}

impl SaveAsFlow {
    /// The unsaved panel's Save needs a path first: remember the action to
    /// run once that Save As completes.
    pub fn arm(&mut self, action: PendingAction) {
        self.after = Some(action);
    }

    /// The Save As prompt was cancelled (Cancel button, Escape or an empty
    /// path): forget the pending action.
    pub fn cancel(&mut self) {
        self.after = None;
    }

    /// A save finished: hand back the pending action (once).
    pub fn take_after_save(&mut self) -> Option<PendingAction> {
        self.after.take()
    }

    /// A save failed: hand the action back so the prompt can be restored.
    pub fn take_for_recovery(&mut self) -> Option<PendingAction> {
        self.after.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_projects_proceed_and_dirty_ones_ask() {
        let mut flow = UnsavedFlow::default();
        assert_eq!(
            flow.request(PendingAction::NewProject, false),
            FlowStep::Proceed(PendingAction::NewProject)
        );
        assert!(!flow.is_open());
        assert_eq!(
            flow.request(PendingAction::OpenProject("/tmp/a.room".into()), true),
            FlowStep::Confirm
        );
        assert_eq!(
            flow.pending(),
            Some(&PendingAction::OpenProject("/tmp/a.room".into()))
        );
    }

    #[test]
    fn cancel_keeps_the_request_unperformed_and_clear() {
        let mut flow = UnsavedFlow::default();
        assert_eq!(
            flow.request(PendingAction::NewProject, true),
            FlowStep::Confirm
        );
        flow.cancel();
        assert!(!flow.is_open());
        assert_eq!(flow.discard(), None);
        assert_eq!(flow.save(), None);
    }

    #[test]
    fn save_and_discard_both_hand_the_action_back_once() {
        let mut flow = UnsavedFlow::default();
        flow.request(PendingAction::CloseTab, true);
        assert_eq!(flow.save(), Some(PendingAction::CloseTab));
        assert!(!flow.is_open(), "consumed exactly once");
        assert_eq!(flow.save(), None);

        flow.request(PendingAction::NewProject, true);
        assert_eq!(flow.discard(), Some(PendingAction::NewProject));
        assert!(!flow.is_open());
    }

    #[test]
    fn cancelling_save_as_disarms_the_pending_action() {
        let mut flow = UnsavedFlow::default();
        assert_eq!(
            flow.request(PendingAction::NewProject, true),
            FlowStep::Confirm
        );
        assert_eq!(flow.save(), Some(PendingAction::NewProject));

        // Save was chosen for a project with no path: the Save As prompt is
        // armed with the New Project action, then cancelled (Cancel button,
        // Escape or empty path).
        let mut save_as = SaveAsFlow::default();
        save_as.arm(PendingAction::NewProject);
        save_as.cancel();
        // A later ordinary Save As completes: the cancelled action must not
        // run.
        assert_eq!(save_as.take_after_save(), None);

        // The normal path still hands the action back exactly once.
        save_as.arm(PendingAction::OpenProject("/tmp/b.room".into()));
        assert_eq!(
            save_as.take_after_save(),
            Some(PendingAction::OpenProject("/tmp/b.room".into()))
        );
        assert_eq!(save_as.take_after_save(), None);
    }
}
