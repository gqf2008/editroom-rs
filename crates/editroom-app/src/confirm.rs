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
}
