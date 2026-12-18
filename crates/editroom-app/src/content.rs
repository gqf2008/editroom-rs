//! The window's layout: the title bar (one tab + Export), the upper row
//! (media · viewer · inspector), the separators, and the timeline panel
//! below — ContentView.swift:15–55 with the mock's sizes.
//!
//! This is also where the shell's interactions live: the command table's
//! keys and menu actions, timeline mouse handling (select, marquee, scrub,
//! cut tool, trim drag), the transport and toolbar buttons, the media
//! library's click / double-click, drag-and-drop of files, the in-app path
//! prompt, and the export sheet.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{
    App, Bounds, ClickEvent, Context, ExternalPaths, FocusHandle, Global, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window, div, prelude::*, px,
};

use editroom_editor::CommandContext;
use editroom_editor::commands::ShellRequest;
use editroom_editor::interaction::{
    HitTarget, RULER_HEIGHT as INTERACTION_RULER_HEIGHT, TimelineGeometry, TrimDrag, TrimKind,
    cut_at_with, hit_test, marquee, scrub_time, selectable_group, snap_targets,
};

use crate::backend::BackendHandle;
use crate::confirm::{PendingAction, SaveAsFlow};
use crate::state::{DialogKind, DialogState, TextFocus, Tool, UiState};
use crate::theme;
use crate::view_model::{ExportPhase, WorkspaceView};
use crate::{cli, inspector, library, preview, timeline, widgets};

/// The backend handle as an app global, so the capture path and quitting can
/// reach it without walking the view tree.
pub struct ShellGlobal {
    pub backend: BackendHandle,
    /// Quit / window-closed observers; dropping a `Subscription` would
    /// unregister them, so the shell keeps them alive with the app.
    pub _observers: std::cell::RefCell<Vec<gpui::Subscription>>,
}

impl Global for ShellGlobal {}

/// A menu item's action: runs the command with this id from the shared
/// command table (`editroom_editor::commands`).
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = editroom, no_json)]
pub struct CommandAction {
    pub id: &'static str,
}

/// What a click in the shell asks for. Most map onto a command of the
/// command table (the same table the menus and keys use).
#[derive(Clone, Debug)]
pub enum UiAction {
    Command(&'static str),
    SelectAsset(u64),
    AddAsset(u64),
    Focus(TextFocus),
    DialogSubmit,
    DialogCancel,
    ConfirmSave,
    ConfirmDiscard,
    ConfirmCancel,
    ExportStart,
    ExportOverwriteReplace,
    ExportOverwriteCancel,
    ExportCancel,
    ExportClose,
}

/// A click handler that runs `action` on the workspace.
pub fn action_listener(
    cx: &mut Context<Workspace>,
    action: UiAction,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(
        move |this: &mut Workspace, _event: &ClickEvent, window, cx| {
            this.handle_action(action.clone(), window, cx);
        },
    )
}

fn rgb(hex: u32) -> gpui::Hsla {
    theme::c(hex)
}

/// What the pointer is dragging in the timeline.
enum DragState {
    None,
    Trim {
        drag: TrimDrag,
        preview: f64,
    },
    Marquee {
        start: (f64, f64),
        base: Vec<editroom_editor::ClipId>,
        extend: bool,
    },
    Scrub,
}

/// The root view's state. It pulls from the backend each render and lays out
/// the whole window.
pub struct Workspace {
    pub backend: BackendHandle,
    pub ui: UiState,
    pub focus_handle: FocusHandle,
    drag: DragState,
    /// The last backend status shown, so a newly reported error overrides a
    /// stale UI toast.
    seen_backend_status: Option<String>,
    /// The action to run once a Save As prompt (opened by the unsaved panel
    /// for a project that has no file yet) succeeded; disarmed when that
    /// prompt is cancelled so a later ordinary Save As cannot run it.
    save_as_after: SaveAsFlow,
}

impl Workspace {
    pub fn new(backend: BackendHandle, ui: UiState, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        // A ~30 fps tick so background decode results, playback frames and
        // export progress show up without needing an input event first. It
        // stops when the view is dropped (the weaker entity update errors).
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.drain_backend_events(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            backend,
            ui,
            focus_handle,
            drag: DragState::None,
            seen_backend_status: None,
            save_as_after: SaveAsFlow::default(),
        }
    }

    fn set_status(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.ui.status = Some(message.into());
        cx.notify();
    }

    // ---- actions, commands and shell requests ---------------------------

    pub(crate) fn handle_action(
        &mut self,
        action: UiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            UiAction::Command(id) => self.run_command(id, window, cx),
            UiAction::SelectAsset(id) => {
                self.ui.selected_library = Some(id);
                cx.notify();
            }
            UiAction::AddAsset(id) => {
                let result = self.backend.with(|backend| backend.append_asset(id));
                match result {
                    Ok(()) => {
                        self.ui.selected_library = Some(id);
                        self.ui.status = None;
                    }
                    Err(error) => {
                        eprintln!("editroom-app: append failed: {error}");
                        self.set_status(error, cx);
                    }
                }
                cx.notify();
            }
            UiAction::Focus(focus) => {
                self.ui.text_focus = focus;
                cx.notify();
            }
            UiAction::DialogSubmit => self.submit_dialog(window, cx),
            UiAction::DialogCancel => {
                if self.ui.dialog.is_some() {
                    // Cancelling any path dialog aborts an armed Save As
                    // continuation (e.g. the Save As opened by the unsaved
                    // panel's Save).
                    self.save_as_after.cancel();
                }
                self.ui.dialog = None;
                self.ui.text_focus = TextFocus::None;
                cx.notify();
            }
            UiAction::ConfirmSave => self.confirm_save(cx),
            UiAction::ConfirmDiscard => {
                if let Some(action) = self.ui.unsaved.discard() {
                    self.perform_pending(action, cx);
                }
                cx.notify();
            }
            UiAction::ConfirmCancel => {
                self.ui.unsaved.cancel();
                self.save_as_after.cancel();
                cx.notify();
            }
            UiAction::ExportStart => self.start_export_from_panel(window, cx),
            UiAction::ExportOverwriteReplace => {
                if let Some(path) = self.ui.export_overwrite.take() {
                    self.begin_export(path, true, cx);
                }
                cx.notify();
            }
            UiAction::ExportOverwriteCancel => {
                self.ui.export_overwrite = None;
                cx.notify();
            }
            UiAction::ExportCancel => {
                self.backend.with(|backend| backend.cancel_export());
                self.set_status("Cancelling export…", cx);
            }
            UiAction::ExportClose => {
                self.ui.export_open = false;
                if self.ui.text_focus == TextFocus::ExportPath {
                    self.ui.text_focus = TextFocus::None;
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn run_command(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.backend.snapshot();
        let context = CommandContext {
            playhead: snapshot.transport.position,
            selection: self.backend.with(|backend| backend.selection()),
            pointer: self.ui.pointer,
        };
        let result = self
            .backend
            .with(|backend| backend.run_command(id, &context));
        match result {
            Ok(outcome) => {
                if let Some(at) = outcome.playhead {
                    self.backend.with(|backend| backend.seek(at));
                }
                if let Some(request) = outcome.shell {
                    self.handle_shell(request, &snapshot, window, cx);
                }
            }
            Err(error) => {
                eprintln!("editroom-app: command {id} failed: {error}");
                self.set_status(error, cx);
            }
        }
        cx.notify();
    }

    fn handle_shell(
        &mut self,
        request: ShellRequest,
        snapshot: &WorkspaceView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            ShellRequest::NewProject => {
                self.request_action(PendingAction::NewProject, cx);
            }
            ShellRequest::OpenProject => {
                self.ui.dialog = Some(DialogState {
                    kind: DialogKind::Open,
                    text: String::new(),
                });
                self.ui.text_focus = TextFocus::DialogPath;
                cx.notify();
            }
            ShellRequest::SaveAs => {
                // A fresh, ordinary Save As starts without a pending action.
                self.save_as_after.cancel();
                let text = self
                    .backend
                    .with(|backend| backend.project_path())
                    .map(|path| path.display().to_string())
                    .unwrap_or_default();
                self.ui.dialog = Some(DialogState {
                    kind: DialogKind::SaveAs,
                    text,
                });
                self.ui.text_focus = TextFocus::DialogPath;
                cx.notify();
            }
            ShellRequest::ImportMedia => {
                self.ui.dialog = Some(DialogState {
                    kind: DialogKind::Import,
                    text: String::new(),
                });
                self.ui.text_focus = TextFocus::DialogPath;
                cx.notify();
            }
            ShellRequest::ShowExport => self.open_export_panel(cx),
            ShellRequest::CloseTab => {
                self.request_action(PendingAction::CloseTab, cx);
            }
            ShellRequest::TogglePlay => {
                self.backend.with(|backend| backend.toggle_play());
                cx.notify();
            }
            ShellRequest::ToggleLoop => {
                self.backend.with(|backend| backend.toggle_loop());
                cx.notify();
            }
            ShellRequest::ToggleFullScreenViewer => {
                window.toggle_fullscreen();
                cx.notify();
            }
            ShellRequest::SelectTool => {
                self.ui.tool = Tool::Select;
                cx.notify();
            }
            ShellRequest::CutTool => {
                self.ui.tool = Tool::Cut;
                cx.notify();
            }
            ShellRequest::ToggleSnapping => {
                self.ui.snapping = !self.ui.snapping;
                cx.notify();
            }
            ShellRequest::ToggleStickyEdges => {
                // Sticky edges are not implemented yet: keep the chip off and
                // say so instead of silently reporting a trim that never moved
                // the neighbours.
                self.ui.sticky = false;
                self.set_status(
                    "Sticky Edges are not implemented in this build; trims use the ordinary edge trim",
                    cx,
                );
            }
            ShellRequest::ToggleSkimming => {
                self.ui.skimming = !self.ui.skimming;
                cx.notify();
            }
            ShellRequest::ToggleAudioScrubbing => {
                self.ui.audio_scrubbing = false;
                self.set_status("Audio Scrubbing is not implemented in this build", cx);
            }
            ShellRequest::ToggleFilmstrips => {
                self.ui.filmstrips = !self.ui.filmstrips;
                cx.notify();
            }
            ShellRequest::ZoomIn | ShellRequest::ZoomOut | ShellRequest::ZoomToFit => {
                let duration = snapshot.timeline.duration.max(0.1);
                let visible = self.ui.zoom_seconds.unwrap_or(duration).max(0.1);
                match request {
                    ShellRequest::ZoomIn => {
                        self.ui.zoom_seconds = Some((visible / 1.4).max(0.25));
                    }
                    ShellRequest::ZoomOut => {
                        self.ui.zoom_seconds = Some((visible * 1.4).min(duration * 4.0).max(0.25));
                    }
                    _ => self.ui.zoom_seconds = None,
                }
                cx.notify();
            }
            ShellRequest::RevealInMedia(asset) => {
                if self.backend.with(|backend| backend.reveal_asset(asset)) {
                    self.set_status("Revealed in Media", cx);
                } else {
                    self.set_status("The clip's library item is missing", cx);
                }
            }
            ShellRequest::EditMarker(_) => {
                self.set_status(
                    "A marker is already at the playhead (marker editing panel not implemented)",
                    cx,
                );
            }
        }
    }

    fn open_export_panel(&mut self, cx: &mut Context<Self>) {
        self.ui.export_open = true;
        if self.ui.export_path.trim().is_empty() {
            let path = self
                .backend
                .with(|backend| backend.default_export_path())
                .unwrap_or_else(|| cli::default_export_path(None, "Untitled"));
            self.ui.export_path = path.display().to_string();
        }
        self.ui.text_focus = TextFocus::ExportPath;
        cx.notify();
    }

    fn start_export_from_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.ui.export_path.trim().trim_matches('"').to_string();
        if raw.is_empty() {
            self.set_status("Give an output path first", cx);
            return;
        }
        let path = PathBuf::from(&raw);
        self.ui.text_focus = TextFocus::None;
        if path.exists() {
            // Existing target: ask before replacing it.
            self.ui.export_overwrite = Some(path);
            cx.notify();
            return;
        }
        self.begin_export(path, false, cx);
    }

    fn begin_export(&mut self, path: PathBuf, overwrite: bool, cx: &mut Context<Self>) {
        let result = self
            .backend
            .with(|backend| backend.start_export_with(path, overwrite));
        match result {
            Ok(()) => {
                self.ui.text_focus = TextFocus::None;
                self.ui.status = None;
                cx.notify();
            }
            Err(error) => {
                eprintln!("editroom-app: export failed to start: {error}");
                self.set_status(format!("Export failed to start: {error}"), cx);
            }
        }
    }

    fn submit_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.ui.dialog.take() else {
            return;
        };
        self.ui.text_focus = TextFocus::None;
        let raw = dialog.text.trim().trim_matches('"').to_string();
        match dialog.kind {
            DialogKind::Open => {
                if raw.is_empty() {
                    self.set_status("Open cancelled: no path given", cx);
                    return;
                }
                self.request_action(PendingAction::OpenProject(PathBuf::from(&raw)), cx);
            }
            DialogKind::SaveAs => {
                if raw.is_empty() {
                    self.save_as_after.cancel();
                    self.set_status("Save cancelled: no path given", cx);
                    return;
                }
                match self
                    .backend
                    .with(|backend| backend.save_to(Some(Path::new(&raw))))
                {
                    Ok(path) => {
                        // The write happens on the backend's worker thread;
                        // the Saved event runs any pending action.
                        self.set_status(format!("Saving {}…", path.display()), cx);
                    }
                    Err(error) => {
                        eprintln!("editroom-app: save failed: {error}");
                        self.set_status(format!("Save failed: {error}"), cx);
                        if let Some(action) = self.save_as_after.take_for_recovery() {
                            let _ = self.ui.unsaved.request(action, true);
                        }
                    }
                }
            }
            DialogKind::Import => {
                let paths: Vec<PathBuf> = raw
                    .split(';')
                    .map(|part| part.trim().trim_matches('"'))
                    .filter(|part| !part.is_empty())
                    .map(PathBuf::from)
                    .collect();
                if paths.is_empty() {
                    self.set_status("Import cancelled: no path given", cx);
                    return;
                }
                match self.backend.with(|backend| backend.import(&paths)) {
                    Ok(()) => self.set_status("Importing…", cx),
                    Err(error) => {
                        eprintln!("editroom-app: import failed: {error}");
                        self.set_status(format!("Import failed: {error}"), cx);
                    }
                }
            }
        }
    }

    // ---- unsaved changes and deferred project actions --------------------

    /// A New / Open / Close request: runs when the project is clean, else
    /// raises the Save / Discard / Cancel panel and keeps the action pending.
    fn request_action(&mut self, action: PendingAction, cx: &mut Context<Self>) {
        let dirty = self.backend.with(|backend| backend.is_dirty());
        match self.ui.unsaved.request(action, dirty) {
            crate::confirm::FlowStep::Proceed(action) => self.perform_pending(action, cx),
            crate::confirm::FlowStep::Confirm => {
                self.ui.dialog = None;
                self.ui.text_focus = TextFocus::None;
                cx.notify();
            }
        }
    }

    fn perform_pending(&mut self, action: PendingAction, cx: &mut Context<Self>) {
        match action {
            PendingAction::NewProject => match self.backend.with(|backend| backend.new_project()) {
                Ok(()) => {
                    self.drag = DragState::None;
                    self.ui.tool = Tool::Select;
                    self.backend.with(|backend| backend.seek(0.0));
                    self.set_status("New project", cx);
                }
                Err(error) => {
                    eprintln!("editroom-app: new project failed: {error}");
                    self.set_status(format!("New project failed: {error}"), cx);
                }
            },
            PendingAction::OpenProject(path) => self.open_path(&path, cx),
            PendingAction::CloseTab => {
                self.set_status(
                    "Single-window editor: closing a tab is not implemented (use ⌘W close / ⌘Q quit)",
                    cx,
                );
            }
        }
    }

    fn open_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        match self.backend.with(|backend| backend.open(path)) {
            Ok(()) => {
                self.drag = DragState::None;
                self.ui.tool = Tool::Select;
                self.ui.selected_marker = None;
                self.set_status(format!("Opening {}…", path.display()), cx);
                // The project is read on a worker thread; the Opened event
                // resets the playhead after the new editor is installed.
            }
            Err(error) => {
                eprintln!("editroom-app: open failed: {error}");
                self.set_status(format!("Open failed: {error}"), cx);
            }
        }
    }

    /// The unsaved panel's Save: save to the project's file and then run the
    /// pending action; a project with no file yet asks for a path first.
    fn confirm_save(&mut self, cx: &mut Context<Self>) {
        if self.ui.unsaved.pending().is_none() {
            return;
        }
        let has_path = self
            .backend
            .with(|backend| backend.project_path())
            .is_some();
        if !has_path {
            let action = self.ui.unsaved.save().expect("pending action");
            self.save_as_after.arm(action);
            self.ui.dialog = Some(DialogState {
                kind: DialogKind::SaveAs,
                text: String::new(),
            });
            self.ui.text_focus = TextFocus::DialogPath;
            cx.notify();
            return;
        }
        let action = self.ui.unsaved.save().expect("pending action");
        match self.backend.with(|backend| backend.save_to(None)) {
            Ok(path) => {
                // The Save runs on a worker thread; its Saved event runs the
                // pending action once the file is durably in place.
                self.save_as_after.arm(action);
                self.set_status(format!("Saving {}…", path.display()), cx);
            }
            Err(error) => {
                eprintln!("editroom-app: save failed: {error}");
                self.set_status(format!("Save failed: {error}"), cx);
                let _ = self.ui.unsaved.request(action, true);
            }
        }
    }

    /// Drains the background file-operation events (opened/saved/imported)
    /// that the backend collected while refresh() polled its worker.
    fn drain_backend_events(&mut self, cx: &mut Context<Self>) {
        let _ = self.backend.snapshot();
        let events = self.backend.with(|backend| backend.take_events());
        for event in events {
            match event {
                crate::backend::BackendEvent::Opened(_) => {
                    self.drag = DragState::None;
                    self.ui.tool = Tool::Select;
                    self.ui.selected_marker = None;
                    self.backend.with(|backend| backend.seek(0.0));
                }
                crate::backend::BackendEvent::Saved(_) => {
                    if let Some(action) = self.save_as_after.take_after_save() {
                        self.perform_pending(action, cx);
                    }
                }
                crate::backend::BackendEvent::SaveFailed(_) => {
                    if let Some(action) = self.save_as_after.take_for_recovery() {
                        let _ = self.ui.unsaved.request(action, true);
                    }
                }
                crate::backend::BackendEvent::OpenFailed(_)
                | crate::backend::BackendEvent::Imported { .. } => {}
            }
        }
    }

    // ---- keyboard --------------------------------------------------------

    pub(crate) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        if self.ui.unsaved.is_open() {
            match keystroke.key.as_str() {
                "escape" => {
                    self.ui.unsaved.cancel();
                    cx.notify();
                }
                "enter" => self.confirm_save(cx),
                _ => {}
            }
            return;
        }
        let typing_target = if self.ui.dialog.is_some() {
            TextFocus::DialogPath
        } else {
            self.ui.text_focus
        };
        if text_input_consumes(
            typing_target,
            keystroke.modifiers.platform || keystroke.modifiers.control,
        ) {
            let _ = self.edit_text(typing_target, keystroke, window, cx);
            return;
        }
        // A click-selected marker is deleted with plain ⌫ / ⌦ (the clip
        // selection, when any, keeps the delete command's meaning).
        if typing_target == TextFocus::None
            && self.ui.selected_marker.is_some()
            && !keystroke.modifiers.platform
            && !keystroke.modifiers.control
            && !keystroke.modifiers.shift
            && matches!(keystroke.key.as_str(), "backspace" | "delete")
            && self.backend.with(|backend| backend.selection().is_empty())
        {
            if let Some(marker) = self.ui.selected_marker.take() {
                match self.backend.with(|backend| backend.delete_marker(marker)) {
                    Ok(()) => self.set_status("Marker deleted", cx),
                    Err(error) => self.set_status(format!("Delete marker failed: {error}"), cx),
                }
            }
            cx.notify();
            return;
        }
        if let Some(id) = command_for_keystroke(keystroke) {
            self.run_command(id, window, cx);
        }
    }

    /// Handles one keystroke in the focused text field. Returns false when
    /// the key is not text input (so it may still run as a shortcut).
    fn edit_text(
        &mut self,
        target: TextFocus,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = keystroke.key.as_str();
        match key {
            "escape" => {
                if self.ui.dialog.is_some() {
                    // Escaping the Save As prompt cancels the continuation
                    // armed by the unsaved panel's Save.
                    self.save_as_after.cancel();
                    self.ui.dialog = None;
                } else if self.ui.export_open && target == TextFocus::ExportPath {
                    self.ui.export_open = false;
                }
                self.ui.text_focus = TextFocus::None;
                cx.notify();
                true
            }
            "enter" => {
                match target {
                    TextFocus::DialogPath => self.submit_dialog(window, cx),
                    TextFocus::ExportPath => self.start_export_from_panel(window, cx),
                    _ => {
                        self.ui.text_focus = TextFocus::None;
                        cx.notify();
                    }
                }
                true
            }
            "backspace" | "delete" => {
                if let Some(field) = self.text_field_mut(target) {
                    field.pop();
                }
                cx.notify();
                true
            }
            "space" => {
                if !keystroke.modifiers.platform && !keystroke.modifiers.control {
                    if let Some(field) = self.text_field_mut(target) {
                        field.push(' ');
                    }
                    cx.notify();
                    return true;
                }
                false
            }
            _ => {
                if keystroke.modifiers.platform || keystroke.modifiers.control {
                    return false;
                }
                if let Some(text) = &keystroke.key_char
                    && !text.chars().any(|c| c.is_control())
                {
                    if let Some(field) = self.text_field_mut(target) {
                        field.push_str(text);
                    }
                    cx.notify();
                    return true;
                }
                false
            }
        }
    }

    fn text_field_mut(&mut self, target: TextFocus) -> Option<&mut String> {
        match target {
            TextFocus::Search => Some(&mut self.ui.search),
            TextFocus::DialogPath => self.ui.dialog.as_mut().map(|dialog| &mut dialog.text),
            TextFocus::ExportPath => Some(&mut self.ui.export_path),
            TextFocus::None => None,
        }
    }

    // ---- timeline mouse --------------------------------------------------

    fn lanes_local(&self, x: Pixels, y: Pixels) -> Option<(f64, f64, f32)> {
        let bounds = (*self.ui.lane_bounds.lock().ok()?)?;
        let lx = f32::from(x - bounds.origin.x) as f64;
        let ly = f32::from(y - bounds.origin.y) as f64;
        let width = f32::from(bounds.size.width);
        Some((lx, ly + INTERACTION_RULER_HEIGHT, width))
    }

    fn ruler_local(&self, x: Pixels) -> Option<(f64, f32)> {
        let bounds = (*self.ui.ruler_bounds.lock().ok()?)?;
        let lx = f32::from(x - bounds.origin.x) as f64;
        let width = f32::from(bounds.size.width);
        Some((lx, width))
    }

    fn geometry_for(
        &self,
        snapshot: &editroom_editor::TimelineSnapshot,
        lane_width: f32,
    ) -> TimelineGeometry {
        let duration = snapshot.duration;
        let pps = self.ui.pps(lane_width, duration);
        let mut geometry =
            TimelineGeometry::for_timeline(snapshot, pps, theme::TRACK_ROW_HEIGHT as f64);
        geometry.scroll_x = self.ui.scroll_x_seconds * pps;
        geometry
    }

    fn playhead_for(&self) -> f64 {
        self.backend.snapshot().transport.position
    }

    pub(crate) fn on_lanes_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        self.ui.text_focus = TextFocus::None;
        self.ui.selected_marker = None;
        let Some((lx, ly, width)) = self.lanes_local(event.position.x, event.position.y) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            self.set_status(
                "Open or create a project to edit its timeline (⌘N new, ⌘O open)",
                cx,
            );
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let playhead = self.playhead_for();
        let point = (lx, ly);
        let pointer_time = geometry.time(lx);

        if self.ui.tool == Tool::Cut {
            let snapping = self.ui.snapping && !event.modifiers.platform;
            if let Some((clip, at)) = cut_at_with(&snapshot, &geometry, point, playhead, snapping)
                && let Err(error) = self.backend.with(|backend| backend.split_clip(clip, at))
            {
                eprintln!("editroom-app: split failed: {error}");
                self.set_status(format!("Split failed: {error}"), cx);
            }
            cx.notify();
            return;
        }

        let hit = hit_test(&geometry, &snapshot, point, playhead);
        match hit {
            HitTarget::Clip { clip }
            | HitTarget::FadeHandle { clip, .. }
            | HitTarget::GainLine { clip }
            | HitTarget::ClipLinkDot { clip } => {
                self.backend
                    .with(|backend| backend.apply_click(clip, event.modifiers.shift));
            }
            HitTarget::ClipEdge { clip, edge } => {
                let extend = event.modifiers.shift;
                let selected = self.backend.with(|backend| backend.selection());
                if !selected.contains(&clip) {
                    self.backend
                        .with(|backend| backend.apply_click(clip, extend));
                }
                let selection = self.backend.with(|backend| backend.selection());
                let group = selectable_group(&snapshot, &selection);
                let mut drag = TrimDrag::begin_group(&group, clip, edge, pointer_time);
                if self.ui.sticky {
                    drag = drag.with_kind(TrimKind::Sticky);
                }
                let edge_time = snapshot
                    .clips
                    .iter()
                    .find(|row| row.id == clip)
                    .map(|row| match edge {
                        editroom_editor::Edge::Head => row.start,
                        editroom_editor::Edge::Tail => row.end(),
                    })
                    .unwrap_or(pointer_time);
                self.ui.trim_preview = Some(edge_time);
                self.drag = DragState::Trim {
                    drag,
                    preview: edge_time,
                };
            }
            HitTarget::TrackEmpty { .. } => {
                let base = if event.modifiers.shift {
                    self.backend.with(|backend| backend.selection())
                } else {
                    self.backend.with(|backend| backend.clear_selection());
                    Vec::new()
                };
                self.drag = DragState::Marquee {
                    start: (lx, ly),
                    base,
                    extend: event.modifiers.shift,
                };
            }
            HitTarget::Marker(id) => {
                if let Some(marker) = snapshot.markers.iter().find(|marker| marker.id == id) {
                    self.backend.with(|backend| backend.seek(marker.time));
                    self.ui.selected_marker = Some(id);
                    self.set_status(
                        format!("Marker \"{}\" selected: ⌫ deletes it", marker.name),
                        cx,
                    );
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn on_lanes_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((lx, ly, width)) = self.lanes_local(event.position.x, event.position.y) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let pointer_time = geometry.time(lx);
        self.ui.pointer = Some((pointer_time, ly));
        let snapping = self.ui.snapping && !event.modifiers.platform;
        match &mut self.drag {
            DragState::Trim { drag, preview } => {
                let playhead = self.backend.snapshot().transport.position;
                let targets = snap_targets(&snapshot, drag.group());
                let step = drag.update_with(
                    &snapshot,
                    &geometry,
                    pointer_time,
                    &targets,
                    playhead,
                    snapping,
                );
                *preview = step.to;
                self.ui.trim_preview = Some(step.to);
            }
            DragState::Marquee { .. } => {}
            DragState::Scrub => {}
            DragState::None => {
                // Skimming (on by default in the original): hovering the
                // lanes previews the frame under the pointer while paused.
                if self.ui.skimming && !self.backend.with(|backend| backend.is_playing()) {
                    let t = pointer_time.clamp(0.0, snapshot.duration.max(0.0));
                    if (t - self.playhead_for()).abs() > 1e-3 {
                        self.backend.with(|backend| backend.seek(t));
                    }
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn on_lanes_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = std::mem::replace(&mut self.drag, DragState::None);
        self.ui.trim_preview = None;
        match drag {
            DragState::Trim { drag, .. } => self.finish_trim(drag, cx),
            DragState::Marquee {
                start,
                base,
                extend,
            } => {
                let Some((lx, ly, width)) = self.lanes_local(event.position.x, event.position.y)
                else {
                    cx.notify();
                    return;
                };
                let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
                    return;
                };
                let geometry = self.geometry_for(&snapshot, width);
                let ids = marquee(&snapshot, &geometry, start, (lx, ly), &base, extend);
                self.backend.with(|backend| backend.set_selection(ids));
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn on_lanes_up_out(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = std::mem::replace(&mut self.drag, DragState::None);
        self.ui.trim_preview = None;
        if let DragState::Trim { drag, .. } = drag {
            self.finish_trim(drag, cx);
        }
        cx.notify();
    }

    fn finish_trim(&mut self, drag: TrimDrag, cx: &mut Context<Self>) {
        if drag.kind() == TrimKind::Sticky {
            self.set_status(
                "Sticky trim reports where the edge would land; applying it is not implemented",
                cx,
            );
            return;
        }
        let grabbed = drag.clip();
        let group = drag.group().to_vec();
        if let Some(edit) = drag.finish() {
            let mut order = Vec::with_capacity(group.len().max(1));
            order.push(edit.clip);
            for id in group {
                if id != grabbed && id != edit.clip {
                    order.push(id);
                }
            }
            if let Err(error) = self
                .backend
                .with(|backend| backend.trim_group(&order, edit.edge, edit.to))
            {
                eprintln!("editroom-app: trim failed: {error}");
                self.set_status(format!("Trim failed: {error}"), cx);
            }
        }
    }

    pub(crate) fn on_ruler_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        self.ui.text_focus = TextFocus::None;
        self.ui.selected_marker = None;
        let Some((lx, width)) = self.ruler_local(event.position.x) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let playhead = self.playhead_for();
        match hit_test(&geometry, &snapshot, (lx, 0.0), playhead) {
            HitTarget::Marker(id) => {
                if let Some(marker) = snapshot.markers.iter().find(|marker| marker.id == id) {
                    self.backend.with(|backend| backend.seek(marker.time));
                    self.ui.selected_marker = Some(id);
                    self.set_status(
                        format!("Marker \"{}\" selected: ⌫ deletes it", marker.name),
                        cx,
                    );
                }
            }
            HitTarget::RangeEdge { is_in } => {
                let target = if is_in {
                    snapshot.in_point
                } else {
                    snapshot.out_point
                };
                if let Some(t) = target {
                    self.backend.with(|backend| backend.seek(t));
                }
            }
            HitTarget::Ruler | HitTarget::Playhead => {
                let snapping = self.ui.snapping && !event.modifiers.platform;
                let t = scrub_time(&snapshot, &geometry, lx, snapping);
                self.backend.with(|backend| backend.seek(t));
                self.drag = DragState::Scrub;
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn on_ruler_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.drag, DragState::Scrub) {
            return;
        }
        let Some((lx, width)) = self.ruler_local(event.position.x) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let snapping = self.ui.snapping && !event.modifiers.platform;
        let t = scrub_time(&snapshot, &geometry, lx, snapping);
        self.backend.with(|backend| backend.seek(t));
        cx.notify();
    }

    pub(crate) fn on_ruler_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.drag, DragState::Scrub) {
            self.drag = DragState::None;
            cx.notify();
        }
    }

    pub(crate) fn on_drop_paths(
        &mut self,
        paths: &ExternalPaths,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dropped = paths.paths();
        if dropped.is_empty() {
            return;
        }
        if let Some(project) = dropped
            .iter()
            .find(|path| editroom_editor::is_project_file(path))
        {
            let project = project.clone();
            self.request_action(PendingAction::OpenProject(project), cx);
            return;
        }
        let media: Vec<PathBuf> = dropped
            .iter()
            .filter(|path| editroom_editor::import::is_media_path(path) || path.is_file())
            .cloned()
            .collect();
        if media.is_empty() {
            self.set_status("No supported media files in the drop", cx);
            return;
        }
        match self.backend.with(|backend| backend.import(&media)) {
            Ok(()) => self.set_status("Importing…", cx),
            Err(error) => {
                eprintln!("editroom-app: import failed: {error}");
                self.set_status(format!("Import failed: {error}"), cx);
            }
        }
    }
}

/// Whether a keystroke while `typing_target` is focused belongs to the text
/// field and must not fall through to timeline commands. The original's
/// typesText rule: only keys without ⌘ or ⌃ type text, except while a dialog
/// is up, where every key goes to its text field. Text input consumes every
/// such key — including ←/→/Home/End and ⌫.
fn text_input_consumes(typing_target: TextFocus, platform_shortcut: bool) -> bool {
    typing_target != TextFocus::None
        && (typing_target == TextFocus::DialogPath || !platform_shortcut)
}

/// Maps a keystroke to the command whose shortcut it matches, on the shared
/// command table (`CommandSpec::shortcuts`, GPUI keystroke spelling with
/// `cmd-` for the platform modifier on macOS, `ctrl-` elsewhere).
fn command_for_keystroke(keystroke: &gpui::Keystroke) -> Option<&'static str> {
    let key = keystroke.key.to_ascii_lowercase();
    for spec in editroom_editor::commands::commands() {
        for shortcut in spec.shortcuts {
            let Ok(parsed) = gpui::Keystroke::parse(shortcut) else {
                continue;
            };
            let mut modifiers = parsed.modifiers;
            if !cfg!(target_os = "macos") && modifiers.platform {
                modifiers.platform = false;
                modifiers.control = true;
            }
            if modifiers == keystroke.modifiers && parsed.key.eq_ignore_ascii_case(&key) {
                return Some(spec.id.0);
            }
        }
    }
    None
}

impl Render for Workspace {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        if !self.focus_handle.is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        let snapshot: WorkspaceView = self.backend.snapshot();
        self.ui.project_name = snapshot.project_name.clone();
        // A backend error must not be hidden behind an old UI toast ("Opened
        // …"): whenever the backend reports a new status, it wins.
        if snapshot.status != self.seen_backend_status {
            self.seen_backend_status = snapshot.status.clone();
            if let Some(error) = &snapshot.status {
                self.ui.status = Some(error.clone());
            }
        }
        let status = self.ui.status.clone().or_else(|| snapshot.status.clone());
        let search = self.ui.search.clone();
        let searching = self.ui.text_focus == TextFocus::Search;
        let items: Vec<_> = if search.trim().is_empty() {
            snapshot.library.clone()
        } else {
            let needle = search.to_lowercase();
            snapshot
                .library
                .iter()
                .filter(|item| item.name.to_lowercase().contains(&needle))
                .cloned()
                .collect()
        };
        let dialog = self.ui.dialog.clone();
        let export_open = self.ui.export_open;

        let mut root = div()
            .id("workspace")
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|this: &mut Workspace, action: &CommandAction, window, cx| {
                    this.run_command(action.id, window, cx);
                }),
            )
            .on_key_down(
                cx.listener(|this: &mut Workspace, event: &KeyDownEvent, window, cx| {
                    this.on_key_down(event, window, cx);
                }),
            )
            .on_drop::<ExternalPaths>(cx.listener(
                |this: &mut Workspace, paths: &ExternalPaths, window, cx| {
                    this.on_drop_paths(paths, window, cx);
                },
            ))
            .size_full()
            .relative()
            .bg(rgb(theme::DARK.bg))
            .text_color(rgb(theme::DARK.text))
            .font_family(theme::SANS)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(title_bar(&snapshot, cx))
            .child(upper_row(&snapshot, &items, searching, &mut self.ui, cx))
            .child(horizontal_splitter(&mut self.ui))
            .child(timeline::timeline_panel(
                &snapshot.timeline,
                &self.ui,
                snapshot.transport.position,
                cx,
            ));
        if let Some(text) = status {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(26.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(720.0))
                            .px(px(14.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .bg(rgb(theme::DARK.raised))
                            .border_1()
                            .border_color(theme::ink(theme::DARK.stroke_alpha))
                            .text_size(px(11.5))
                            .text_color(rgb(theme::DARK.text))
                            .child(text),
                    ),
            );
        }
        if export_open {
            root = root.child(export_overlay(&snapshot, &self.ui, cx));
        }
        if let Some(dialog) = dialog {
            root = root.child(dialog_overlay(&dialog, &self.ui, cx));
        }
        if let Some(pending) = self.ui.unsaved.pending().cloned() {
            root = root.child(confirm_overlay(&pending, &self.ui, cx));
        }
        if let Some(path) = self.ui.export_overwrite.clone() {
            root = root.child(overwrite_overlay(&path, cx));
        }
        root
    }
}

/// The 52pt title bar we draw ourselves (the window is opened with a
/// transparent title bar and the native titlebar/traffic lights are hidden;
/// we draw the three window dots). The app name is centred on the *window*
/// (the native unified toolbar centres the window title there: the
/// reference's "Editroom" centre sits at x = W/2), so it is an overlay at the
/// bar's centre rather than a flex item between the side groups (which would
/// put it off-centre by half the difference of the two groups' widths).
///
/// An editor-backed project shows the project's title there (with a dot
/// while it has unsaved changes); the demo shell keeps the app name.
fn title_bar(snapshot: &WorkspaceView, cx: &mut Context<Workspace>) -> impl IntoElement {
    let title = if snapshot.editable {
        if snapshot.saved {
            snapshot.project_name.clone()
        } else {
            format!("{} •", snapshot.project_name)
        }
    } else {
        "Editroom".to_string()
    };
    div()
        .h(px(theme::TITLEBAR_HEIGHT))
        .flex_none()
        .relative()
        .bg(rgb(theme::DARK.panel))
        .border_b_1()
        .border_color(rgb(theme::HAIRLINE_SOLID))
        .flex()
        .items_center()
        .pl(px(16.0))
        .pr(px(12.0))
        .gap(px(14.0))
        // The window buttons, drawn in place of the native ones (the native
        // titlebar is hidden at window creation).
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .pr(px(10.0))
                .child(traffic_light(0xFF5F57))
                .child(traffic_light(0xFEBC2E))
                .child(traffic_light(0x28C840)),
        )
        .child(div().flex_1())
        .child(
            // The Magic pill: wand + label in a grey capsule.
            div()
                .h(px(28.0))
                .px(px(12.0))
                .mr(px(8.0))
                .rounded_full()
                .bg(rgb(theme::DARK.button))
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(crate::icons::icon(
                    crate::icons::Icon::Wand,
                    12.0,
                    rgb(theme::DARK.text_dim),
                ))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::DARK.text))
                        .child("Magic"),
                ),
        )
        .child(
            widgets::pill_prominent("Export")
                .id("export-button")
                .on_click(action_listener(cx, UiAction::Command("export"))),
        )
        .child(
            // Centred on the window, not on the space left between the
            // traffic lights and the right-hand pills.
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(theme::TITLEBAR_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child(title),
                ),
        )
}

/// One 12px window-button dot, in the macOS colors.
fn traffic_light(color: u32) -> impl IntoElement {
    div().size(px(12.0)).rounded_full().bg(rgb(color))
}

/// The upper row: media · splitter · viewer · hairline · inspector. Each
/// boundary is one 1pt line: the library and inspector panels carry no
/// border of their own (ContentView: Splitter after the library, Hairline
/// before the inspector) so a line is never drawn twice.
fn upper_row(
    snapshot: &WorkspaceView,
    items: &[crate::view_model::LibraryItemView],
    searching: bool,
    ui: &mut UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(library::library_panel(
            items,
            &ui.search,
            ui.library_width,
            searching,
            cx,
        ))
        .child(vertical_splitter())
        .child(preview::preview_panel(
            &snapshot.transport,
            snapshot.empty,
            cx,
        ))
        .child(widgets::hairline_v())
        .child(inspector::inspector_panel(
            &snapshot.inspector,
            snapshot.empty,
        ))
}

/// The vertical splitter between Media and the viewer: a 1pt line this stage
/// (dragging lands with the interactions). `Splitter(vertical: true)` in the
/// original, filled with `Theme.stroke`.
fn vertical_splitter() -> impl IntoElement {
    div()
        .w(px(1.0))
        .h_full()
        .bg(theme::ink(theme::DARK.stroke_alpha))
}

/// The horizontal splitter between the upper row and the timeline.
fn horizontal_splitter(_ui: &mut UiState) -> impl IntoElement {
    div().h(px(1.0)).w_full().bg(rgb(theme::HAIRLINE_SOLID))
}

/// A text field's look in the overlay sheets: a rounded dark box with the
/// text and a blinking-style cursor bar while focused.
fn field_box(text: &str, focused: bool) -> gpui::Div {
    let shown = if focused {
        format!("{text}|")
    } else if text.is_empty() {
        " ".to_string()
    } else {
        text.to_string()
    };
    div()
        .h(px(30.0))
        .w_full()
        .px(px(10.0))
        .rounded(px(7.0))
        .bg(rgb(theme::DARK.field))
        .border_1()
        .border_color(if focused {
            rgb(theme::DARK.accent)
        } else {
            theme::ink(theme::DARK.stroke_alpha)
        })
        .flex()
        .items_center()
        .text_size(px(12.0))
        .text_color(rgb(theme::DARK.text))
        .child(shown)
}

fn card_button(
    label: &'static str,
    id: &'static str,
    action: UiAction,
    prominent: bool,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let button = if prominent {
        widgets::pill_prominent(label)
    } else {
        div()
            .h(px(28.0))
            .px(px(14.0))
            .rounded_full()
            .bg(rgb(theme::DARK.button))
            .text_size(px(12.0))
            .text_color(rgb(theme::DARK.text))
            .flex()
            .items_center()
            .child(label)
    };
    button.id(id).on_click(action_listener(cx, action))
}

/// The in-app path prompt (Open / Save As / Import): GPUI has no native file
/// dialog and the shell adds no dialog dependency, so paths come from the
/// CLI, drag-and-drop, or here.
fn dialog_overlay(dialog: &DialogState, ui: &UiState, cx: &mut Context<Workspace>) -> gpui::Div {
    let (title, hint) = match dialog.kind {
        DialogKind::Open => (
            "Open Project",
            "Path to a .room or .cutplay file (Enter to open, Esc to cancel)",
        ),
        DialogKind::SaveAs => (
            "Save Project As",
            "Path to save the .room project to (Enter to save, Esc to cancel)",
        ),
        DialogKind::Import => (
            "Import Media",
            "Media path(s), separated by ';' (Enter to import, Esc to cancel)",
        ),
    };
    let focused = ui.text_focus == TextFocus::DialogPath;
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(520.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::DARK.panel))
                .border_1()
                .border_color(theme::ink(theme::DARK.stroke_alpha))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    field_box(&dialog.text, focused)
                        .id("dialog-field")
                        .on_click(action_listener(cx, UiAction::Focus(TextFocus::DialogPath))),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::DARK.text_faint))
                        .child(hint),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            "Cancel",
                            "dialog-cancel",
                            UiAction::DialogCancel,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            "OK",
                            "dialog-ok",
                            UiAction::DialogSubmit,
                            true,
                            cx,
                        )),
                ),
        )
}

/// The export overwrite panel: replacing an existing file needs an explicit
/// confirmation.
fn overwrite_overlay(path: &Path, cx: &mut Context<Workspace>) -> gpui::Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(480.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::DARK.panel))
                .border_1()
                .border_color(theme::ink(theme::DARK.stroke_alpha))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Replace Existing File?"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child(format!("{} already exists. Replace it?", path.display())),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            "Cancel",
                            "overwrite-cancel",
                            UiAction::ExportOverwriteCancel,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            "Replace",
                            "overwrite-replace",
                            UiAction::ExportOverwriteReplace,
                            true,
                            cx,
                        )),
                ),
        )
}

/// The unsaved-changes panel (New / Open / Close): Save, Discard or Cancel.
fn confirm_overlay(
    pending: &PendingAction,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let what = match pending {
        PendingAction::NewProject => "starting a new project".to_string(),
        PendingAction::OpenProject(path) => format!("opening {}", path.display()),
        PendingAction::CloseTab => "closing this project".to_string(),
    };
    let name = if ui.project_name.is_empty() {
        "This project".to_string()
    } else {
        ui.project_name.clone()
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(480.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::DARK.panel))
                .border_1()
                .border_color(theme::ink(theme::DARK.stroke_alpha))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Unsaved Changes"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child(format!(
                            "{name} has unsaved changes. Save them before {what}?"
                        )),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            "Cancel",
                            "confirm-cancel",
                            UiAction::ConfirmCancel,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            "Discard",
                            "confirm-discard",
                            UiAction::ConfirmDiscard,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            "Save",
                            "confirm-save",
                            UiAction::ConfirmSave,
                            true,
                            cx,
                        )),
                ),
        )
}

/// The export sheet: output path, Start / Cancel, progress bar, and the
/// result of the last export.
fn export_overlay(
    snapshot: &WorkspaceView,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let focused = ui.text_focus == TextFocus::ExportPath;
    let mut card = div()
        .w(px(540.0))
        .p(px(18.0))
        .rounded(px(12.0))
        .bg(rgb(theme::DARK.panel))
        .border_1()
        .border_color(theme::ink(theme::DARK.stroke_alpha))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("Export"),
        )
        .child(
            field_box(&ui.export_path, focused)
                .id("export-field")
                .on_click(action_listener(cx, UiAction::Focus(TextFocus::ExportPath))),
        );
    match &snapshot.export {
        Some(export) => {
            let progress = export.progress.clamp(0.0, 1.0) as f32;
            let (phase_text, running) = match &export.phase {
                ExportPhase::Running => (
                    format!("Exporting to {} … {:.0}%", export.output, progress * 100.0),
                    true,
                ),
                ExportPhase::Done(note) => (format!("{} — {note}", export.output), false),
                ExportPhase::Failed(error) => (format!("Failed: {error}"), false),
            };
            card = card
                .child(
                    div()
                        .w_full()
                        .h(px(8.0))
                        .rounded(px(4.0))
                        .bg(rgb(theme::DARK.field))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(progress))
                                .bg(rgb(theme::DARK.accent)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::DARK.text_dim))
                        .child(phase_text),
                );
            let mut buttons = div().flex().justify_end().gap(px(8.0));
            if running {
                buttons = buttons.child(card_button(
                    "Cancel",
                    "export-cancel",
                    UiAction::ExportCancel,
                    false,
                    cx,
                ));
            } else {
                buttons = buttons.child(card_button(
                    "Start",
                    "export-start",
                    UiAction::ExportStart,
                    true,
                    cx,
                ));
            }
            buttons = buttons.child(card_button(
                "Close",
                "export-close",
                UiAction::ExportClose,
                false,
                cx,
            ));
            card = card.child(buttons);
        }
        None => {
            card = card
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::DARK.text_faint))
                        .child("Enter an output path (default: beside the project, or ~/Movies)"),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            "Start",
                            "export-start",
                            UiAction::ExportStart,
                            true,
                            cx,
                        ))
                        .child(card_button(
                            "Close",
                            "export-close",
                            UiAction::ExportClose,
                            false,
                            cx,
                        )),
                );
        }
    }
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(card)
}

// The splitter drag and the panel-size setters land with the interactions;
// the setters are already here (`set_library_width`, `set_timeline_height`)
// so the drag handlers only call them.
#[allow(dead_code)]
fn _uses(_: Bounds<Pixels>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_focus_consumes_keys_that_would_otherwise_run_commands() {
        // Search focus: plain arrows/Home/End/⌫ stay in the text field …
        for target in [
            TextFocus::Search,
            TextFocus::ExportPath,
            TextFocus::DialogPath,
        ] {
            assert!(text_input_consumes(target, false), "{target:?}");
        }
        // … while ⌘ shortcuts still run outside a dialog.
        assert!(!text_input_consumes(TextFocus::Search, true));
        assert!(!text_input_consumes(TextFocus::ExportPath, true));
        // A dialog takes every key.
        assert!(text_input_consumes(TextFocus::DialogPath, true));
        // No focus: nothing is consumed.
        assert!(!text_input_consumes(TextFocus::None, false));
        assert!(!text_input_consumes(TextFocus::None, true));
    }
}
