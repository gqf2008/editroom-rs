//! The unsaved-changes confirmation flow shared by New, Open, drag-and-drop
//! Open and Close Tab: a pure state machine so the decision ("ask or not,
//! and what does Save/Discard/Cancel do with the pending action?") is
//! testable without a window.

use std::path::PathBuf;

/// The action that was requested while the project had unsaved changes.
///
/// `CloseWindow` (the red window button) and `QuitApp` (the Quit menu item /
/// ⌘Q) use the same Save / Discard / Cancel panel: the request is refused
/// while anything is dirty, and Save / Discard resume it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingAction {
    NewProject,
    OpenProject(PathBuf),
    CloseTab,
    /// Close the tab with this slot id (a tab's × button / Close Tab).
    CloseTabId(u64),
    /// Close every tab except the one with this slot id (`Close Other Tabs`).
    CloseOthers(u64),
    CloseWindow,
    QuitApp,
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

/// What a window-close / app-quit request should do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitStep {
    /// Every tab is clean: close the window / quit now.
    Proceed,
    /// Show the Save / Discard / Cancel panel on this tab (switching to it
    /// first when it is not the active one), keeping the request pending.
    Confirm(usize),
}

/// Decides whether a close-window / quit request may proceed: any tab with
/// unsaved edits (across *all* tabs, not only the active one) refuses the
/// exit and asks on the active tab when it is dirty, otherwise on the first
/// dirty tab. Pure so the multi-tab behaviour is unit tested without a window.
pub fn plan_exit(dirty_tabs: &[usize], active_tab: usize) -> ExitStep {
    if dirty_tabs.is_empty() {
        return ExitStep::Proceed;
    }
    if dirty_tabs.contains(&active_tab) {
        ExitStep::Confirm(active_tab)
    } else {
        ExitStep::Confirm(dirty_tabs.iter().copied().min().unwrap_or(active_tab))
    }
}

/// Identifies the project tab that armed a pending continuation: its slot id
/// and the workspace's session generation (bumped when the active session is
/// swapped). A continuation armed on one tab can never run on another or
/// after a tab switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabBinding {
    pub tab_id: u64,
    pub generation: u64,
}

/// The pending action after a Save As prompt opened by the unsaved-changes
/// panel, bound to the tab/generation that armed it. Disarmed on any
/// cancellation or tab switch, so a later ordinary Save As can never run a
/// stale action.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct SaveAsFlow {
    after: Option<(TabBinding, PendingAction)>,
}

impl SaveAsFlow {
    /// The unsaved panel's Save needs a path first: remember the action to
    /// run once that Save As completes, bound to the originating tab.
    pub fn arm(&mut self, action: PendingAction, binding: TabBinding) {
        self.after = Some((binding, action));
    }

    /// Cancels any armed continuation (Cancel button, Escape, empty path,
    /// or switching/opening/closing a tab).
    pub fn cancel(&mut self) {
        self.after = None;
    }

    /// Whether any continuation is armed (for the external-termination
    /// safety net: a Save As or a save in flight may still resume the exit).
    pub fn is_armed(&self) -> bool {
        self.after.is_some()
    }

    /// Whether a continuation is armed for exactly `binding`.
    pub fn is_armed_for(&self, binding: TabBinding) -> bool {
        self.after
            .as_ref()
            .is_some_and(|(armed, _)| *armed == binding)
    }

    /// A save finished on `binding`: hand back the pending action (once)
    /// only if the save belongs to the tab/generation that armed it.
    pub fn take_after_save(&mut self, binding: TabBinding) -> Option<PendingAction> {
        if self.is_armed_for(binding) {
            self.after.take().map(|(_, action)| action)
        } else {
            None
        }
    }

    /// A save failed on `binding`: hand the action back so the prompt can be
    /// restored (still only for the originating tab/generation).
    pub fn take_for_recovery(&mut self, binding: TabBinding) -> Option<PendingAction> {
        if self.is_armed_for(binding) {
            self.after.take().map(|(_, action)| action)
        } else {
            None
        }
    }
}

/// What to do after a save completed with a possible armed continuation:
/// only the originating tab/generation may resume it, and the dirty state is
/// re-checked — edits made while the save was in flight must prompt the
/// Save / Discard / Cancel panel again instead of being silently lost.
pub fn resume_after_save(
    flow: &mut SaveAsFlow,
    binding: TabBinding,
    dirty: bool,
    unsaved: &mut UnsavedFlow,
) -> Option<FlowStep> {
    let action = flow.take_after_save(binding)?;
    Some(unsaved.request(action, dirty))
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
        let origin = TabBinding {
            tab_id: 1,
            generation: 4,
        };
        let other_tab = TabBinding {
            tab_id: 2,
            generation: 4,
        };
        let later_generation = TabBinding {
            tab_id: 1,
            generation: 5,
        };
        let mut save_as = SaveAsFlow::default();
        assert!(!save_as.is_armed());
        save_as.arm(PendingAction::NewProject, origin);
        assert!(save_as.is_armed());
        save_as.cancel();
        assert!(!save_as.is_armed());
        // A later ordinary Save As completes: the cancelled action must not
        // run.
        assert_eq!(save_as.take_after_save(origin), None);

        // The normal path still hands the action back exactly once, and only
        // to the tab/generation that armed it.
        save_as.arm(PendingAction::OpenProject("/tmp/b.room".into()), origin);
        assert_eq!(save_as.take_after_save(other_tab), None);
        assert_eq!(save_as.take_after_save(later_generation), None);
        assert!(
            save_as.is_armed_for(origin),
            "a foreign save never consumes it"
        );
        assert_eq!(
            save_as.take_after_save(origin),
            Some(PendingAction::OpenProject("/tmp/b.room".into()))
        );
        assert_eq!(save_as.take_after_save(origin), None);
    }

    #[test]
    fn editing_during_a_save_makes_close_ask_again_instead_of_losing_edits() {
        // The user picked Save on the Close prompt, the Save As path was
        // asked for, the save completed — and in between they edited again.
        let origin = TabBinding {
            tab_id: 7,
            generation: 2,
        };
        let mut unsaved = UnsavedFlow::default();
        assert_eq!(
            unsaved.request(PendingAction::CloseTab, true),
            FlowStep::Confirm
        );
        let action = unsaved.save().expect("Save chosen");
        assert_eq!(action, PendingAction::CloseTab);

        let mut save_as = SaveAsFlow::default();
        save_as.arm(action, origin);
        // Save finished, but the document is dirty again: the Close must not
        // proceed — the panel comes back with the same pending action.
        let step = resume_after_save(&mut save_as, origin, true, &mut unsaved);
        assert_eq!(step, Some(FlowStep::Confirm));
        assert_eq!(unsaved.pending(), Some(&PendingAction::CloseTab));
        assert!(!save_as.is_armed_for(origin), "consumed once");
        // A save from another tab or after a switch does nothing at all.
        let mut unsaved2 = UnsavedFlow::default();
        let mut other = SaveAsFlow::default();
        other.arm(PendingAction::NewProject, origin);
        assert_eq!(
            resume_after_save(
                &mut other,
                TabBinding {
                    tab_id: 8,
                    generation: 2
                },
                false,
                &mut unsaved2
            ),
            None
        );
        assert!(unsaved2.pending().is_none());
        assert!(other.is_armed_for(origin));
        // Clean after the save: the continuation proceeds.
        let mut clean_unsaved = UnsavedFlow::default();
        let mut clean = SaveAsFlow::default();
        clean.arm(PendingAction::CloseTab, origin);
        assert_eq!(
            resume_after_save(&mut clean, origin, false, &mut clean_unsaved),
            Some(FlowStep::Proceed(PendingAction::CloseTab))
        );
    }

    #[test]
    fn clean_window_close_or_quit_proceeds_without_a_prompt() {
        assert_eq!(plan_exit(&[], 0), ExitStep::Proceed);
        assert_eq!(plan_exit(&[], 3), ExitStep::Proceed);
    }

    #[test]
    fn dirty_window_close_refuses_and_prompts_on_the_active_tab() {
        // Dirty active tab → refuse + panel, remembered as a pending CloseWindow.
        assert_eq!(plan_exit(&[1], 1), ExitStep::Confirm(1));
        let mut unsaved = UnsavedFlow::default();
        assert_eq!(
            unsaved.request(PendingAction::CloseWindow, true),
            FlowStep::Confirm
        );
        assert_eq!(unsaved.pending(), Some(&PendingAction::CloseWindow));

        // Cancel: stays open, nothing pending.
        unsaved.cancel();
        assert!(!unsaved.is_open());
        assert_eq!(plan_exit(&[1], 1), ExitStep::Confirm(1));

        // Discard: the exit runs now.
        unsaved.request(PendingAction::CloseWindow, true);
        assert_eq!(unsaved.discard(), Some(PendingAction::CloseWindow));

        // Save: the exit runs after Saved reports the project clean.
        unsaved.request(PendingAction::CloseWindow, true);
        let action = unsaved.save().expect("Save chosen");
        let origin = TabBinding {
            tab_id: 1,
            generation: 1,
        };
        let mut save_as = SaveAsFlow::default();
        save_as.arm(action, origin);
        assert_eq!(
            resume_after_save(&mut save_as, origin, false, &mut unsaved),
            Some(FlowStep::Proceed(PendingAction::CloseWindow))
        );
    }

    #[test]
    fn dirty_quit_app_uses_the_same_panel_and_save_resumes_it() {
        let mut unsaved = UnsavedFlow::default();
        assert_eq!(
            unsaved.request(PendingAction::QuitApp, true),
            FlowStep::Confirm
        );
        let action = unsaved.save().expect("Save chosen");
        assert_eq!(action, PendingAction::QuitApp);
        let origin = TabBinding {
            tab_id: 2,
            generation: 3,
        };
        let mut save_as = SaveAsFlow::default();
        save_as.arm(action, origin);
        // Edited while the save was in flight: the panel returns instead of
        // quitting with unsaved edits.
        assert_eq!(
            resume_after_save(&mut save_as, origin, true, &mut unsaved),
            Some(FlowStep::Confirm)
        );
        assert_eq!(unsaved.pending(), Some(&PendingAction::QuitApp));
        // Clean after the save: the quit proceeds.
        let mut clean_unsaved = UnsavedFlow::default();
        let mut clean = SaveAsFlow::default();
        clean.arm(PendingAction::QuitApp, origin);
        assert_eq!(
            resume_after_save(&mut clean, origin, false, &mut clean_unsaved),
            Some(FlowStep::Proceed(PendingAction::QuitApp))
        );
        // A failed save restores the quit prompt instead of dropping it.
        let mut failed = SaveAsFlow::default();
        failed.arm(PendingAction::QuitApp, origin);
        assert_eq!(
            failed.take_for_recovery(origin),
            Some(PendingAction::QuitApp)
        );
    }

    #[test]
    fn multi_tab_close_prompts_the_active_dirty_tab_then_the_next_one() {
        // Tabs 0..3; tab 2 dirty, tab 0 (active) clean: the panel must come
        // up on tab 2, never silently close tab 0 with tab 2's edits lost.
        assert_eq!(plan_exit(&[2], 0), ExitStep::Confirm(2));
        // Active dirty plus another dirty: the active tab is asked first.
        assert_eq!(plan_exit(&[0, 2], 0), ExitStep::Confirm(0));
        // Active saved, tab 2 still dirty: ask on tab 2 next.
        assert_eq!(plan_exit(&[2], 0), ExitStep::Confirm(2));
        // Tab 2 saved as well: everything clean → close.
        assert_eq!(plan_exit(&[], 0), ExitStep::Proceed);
        // The lowest dirty tab is chosen deterministically when the active
        // tab is clean and several others are dirty.
        assert_eq!(plan_exit(&[3, 1], 0), ExitStep::Confirm(1));
        // A single dirty inactive tab with the active tab at the end.
        assert_eq!(plan_exit(&[0], 2), ExitStep::Confirm(0));
    }
}
