//! The window's layout: the title bar (one tab + Export), the upper row
//! (media · viewer · inspector), the separators, and the timeline panel
//! below — ContentView.swift:15–55 with the mock's sizes.
//!
//! This is also where the shell's interactions live: the command table's
//! keys and menu actions, timeline mouse handling (select, marquee, scrub,
//! cut tool, trim drag), the transport and toolbar buttons, the media
//! library's click / double-click, drag-and-drop of files, the in-app path
//! prompt, and the export sheet.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use gpui::{
    App, Bounds, ClickEvent, Context, ExternalPaths, FocusHandle, Global, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, Window, div,
    prelude::*, px,
};

use editroom_editor::CommandContext;
use editroom_editor::commands::{ShellRequest, TabStep};
use editroom_editor::interaction::{
    FINE_SNAP_PIXELS, HitTarget, RULER_HEIGHT as INTERACTION_RULER_HEIGHT, TimelineGeometry,
    TrimDrag, TrimKind, cut_at_with, gain_db, gain_norm, hit_test, marquee, scrub_time,
    selectable_group, snap_frame, snap_targets,
};

use crate::actions::{
    CaptionStyleChange, FadeTarget, GradeField, InspectorAction, SliderAction, WheelKind,
};
use crate::backend::BackendHandle;
use crate::confirm::{
    ExitStep, PendingAction, SaveAsFlow, TabBinding, plan_exit, resume_after_save,
};
use crate::context_menu::OpenMenu;
use crate::i18n::{self, Key};
use crate::state;
use crate::state::{
    CaptionColorTarget, DeleteConfirm, DeleteTarget, DialogKind, DialogState, FadePreview,
    GainPreview, MediaLibraryLayout, MovePreview, Panel, SettingsEdit, TextFocus, Tool, UiState,
};
use crate::text_input;
use crate::theme;
use crate::view_model::{
    ClipKind, ExportPhase, MARKER_TINTS, MarkerView, TrackId as ViewTrackId, WorkspaceView,
};
use crate::{cli, inspector, library, preview, timeline, widgets};

/// The backend handle as an app global, so the capture path and quitting can
/// reach it without walking the view tree.
pub struct ShellGlobal {
    pub backend: BackendHandle,
    /// Every project tab's backend (the active tab's included), refreshed
    /// each render, so the close / quit observers shut all of them down
    /// rather than only the handle captured at startup.
    pub all_backends: std::cell::RefCell<Vec<BackendHandle>>,
    /// `--stats`: print the player statistics on stderr once before quitting.
    pub print_stats: bool,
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
#[derive(Clone, Debug, PartialEq)]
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
    Inspector(InspectorAction),
    TogglePanel(Panel),
    MagicPlan,
    MagicApply,
    MagicCancel,
    /// Validate one provider row (configuration; local endpoints also probe
    /// their TCP port).
    MagicCheckProvider(String),
    SearchSelect(u64),
    RelinkStart(u64),
    ExportStep(u8, i32),
    ExportToggle(u8),
    ExportCustom(u8, i32),
    /// Toggle a bool key of the settings file from the Settings panel.
    SettingToggle(&'static str),
    /// Start editing a string/number key of the settings file.
    SettingFocus(&'static str),
    /// Commit the Settings panel's active text edit (Enter).
    SettingCommit,
    /// Reset one settings key to its default (removes it from the file).
    SettingReset(&'static str),
    /// Step an enumerated string key (`app.theme`) by `delta` and write it.
    SettingCycle(&'static str, i32),
    /// Activate a project tab by index.
    SwitchTab(usize),
    /// Close one tab by its slot id (the tab's × button / Close Tab menu).
    CloseTab(u64),
    /// Close every tab except the one with this slot id (`Close Other Tabs`).
    CloseOthers(u64),
    /// Pick a viewer zoom level (Fit = None) from the Fit pill's menu.
    SetViewerZoom(Option<f64>),
    /// Open the marker panel for a marker row (view id).
    OpenMarker(u64),
    /// Pick a marker tint by its index in `MARKER_TINTS`.
    SetMarkerTint(u8),
    /// Delete the marker the panel is showing.
    DeleteMarker,
    // ---- media library item / folder menus (issue 36) --------------------
    /// Match Sequence to Clip for a library item (video only, one undo step).
    MatchSequence(u64),
    /// Show a library item's file in the platform file manager.
    RevealAsset(u64),
    /// Reload a library item's metadata from its file on disk.
    ReloadAsset(u64),
    /// Delete a library item: asks first when timeline clips use it.
    DeleteAsset(u64),
    /// The delete confirmation's Delete / Cancel buttons.
    ConfirmDelete,
    CancelDelete,
    /// Reveal a linked folder in the platform file manager.
    RevealFolder(String),
    /// Open a folder in the Media panel (enter it).
    OpenFolder(String),
    /// Delete a folder in the Media panel: asks first when timeline clips
    /// use items in it.
    DeleteFolder(String),
    /// Open the Locate Folder dialog for a missing linked folder (its old
    /// path).
    LocateFolderStart(String),
    /// Reload Folder from Disk: syncs the linked folder with the disk and
    /// probes its items again.
    ReloadFolder(String),
    /// Go back one folder in the Media panel (or to the top).
    LibraryFolderUp,
    /// Switch the Media panel's layout to index 0 (thumbnails) or 1 (list).
    SetMediaLayout(u8),
    /// Toggle the Media panel between thumbnails and list.
    CycleMediaLayout,
    /// Open or close a context menu entry's submenu (index in the menu).
    ToggleSubmenu(usize),
    // ---- track header inline rename and menu (issue 36) ------------------
    /// Start editing a track's name in its header.
    StartRenameTrack(u64),
    /// Clear a track's name.
    ClearTrackName(u64),
    /// Duck a track under another audio track (`None` stops ducking).
    DuckTrack {
        track: u64,
        under: Option<u64>,
    },
    /// Set a track's duck amount in dB.
    DuckAmount {
        track: u64,
        db: f64,
    },
    /// Delete a track (and its clips); the last track of a kind stays.
    DeleteTrack(u64),
    // ---- caption track (issue 35) ----------------------------------------
    /// The caption header's click: show the caption style in the inspector
    /// (`EditorModel.focusCaptions`).
    CaptionFocusHeader,
    /// One caption style change (the inspector's caption panel).
    CaptionStyle(CaptionStyleChange),
    /// Style › Reset: `Backend::reset_caption_style` (keeps shadow/x/y).
    CaptionResetStyle,
    /// Shadow › Reset (`shadow = None`).
    CaptionShadowReset,
    /// Transform › Reset (`x = None`, `y = restY`).
    CaptionTransformReset,
    /// Show or hide the caption track (the C1 eye / menu).
    CaptionHidden(bool),
    /// Delete the caption track (the C1 header's menu).
    CaptionRemoveTrack,
    /// Open or close the caption font picker popover (the Style › Font
    /// button, the original `FontPicker`).
    CaptionFontPicker,
    /// Pick a font family from the open picker ("" is the system font).
    CaptionPickFont(String),
    /// Commit one caption colour hex field's draft (its Apply button carries
    /// the colour it edits, so a click never writes another field's draft).
    CaptionColorApply(CaptionColorTarget),
    /// Focus one caption colour hex field (`Text` / `Word highlight` /
    /// `Outline` / shadow `Color`).
    CaptionFocusColor(CaptionColorTarget),
    /// Open or close a caption colour row's palette popover.
    CaptionColorPicker(CaptionColorTarget),
    /// Pick a swatch of the open colour palette (`actions::CAPTION_PALETTE`
    /// index).
    CaptionPickSwatch(CaptionColorTarget, u8),
    /// The caption block menu's Edit Caption: pick the block, seek to its
    /// middle and focus the inspector's text field.
    CaptionEditBlock(String),
    /// The caption block menu's Delete Caption(s): empty the picked blocks'
    /// words (one undo step).
    CaptionDeleteSelected,
    /// The caption block menu's Remove Captions from Clip: take captions
    /// off the block's clip (and its linked twin), one undo step.
    CaptionRemoveFromClip(u64),
    /// Toggle one caption inspector section open or closed.
    CaptionToggleSection(CaptionSection),
}

/// Which caption inspector section a click folds or unfolds (Caption and
/// Style start open; Shadow and Transform fold by default, like the
/// original).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionSection {
    Caption,
    Style,
    Shadow,
    Transform,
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

/// Whether running `action` leaves the open context menu up: only toggling
/// a submenu does; every other entry closes it first.
pub(crate) fn menu_stays_open(action: &UiAction) -> bool {
    matches!(action, UiAction::ToggleSubmenu(_))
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
    /// Dragging a box on the caption track (`TimelineCanvas.Drag.captionMarquee`):
    /// the press origin in content coordinates (lanes x + scroll, lanes y +
    /// scroll; y includes no ruler: content y) and the selection ids added
    /// to (`⇧` keeps the base).
    CaptionMarquee {
        origin: (f64, f64),
        base: Vec<String>,
    },
    /// A press in the focused caption text field (issue 43): the press placed
    /// the cursor (and, with ⇧, extended the selection); pointer moves move
    /// the cursor to the hit offset while the anchor stays put, selecting.
    /// The last pointer position (window coordinates) is kept so the 33 ms
    /// tick can scroll the 1–4 line window while the pointer is held above
    /// or below the field (issue 44). Ends on mouse-up (or a release over the
    /// lanes).
    CaptionText {
        pointer: (f32, f32),
    },
    Scrub,
    Move {
        clips: Vec<editroom_editor::ClipId>,
        origin_time: f64,
        moved: bool,
    },
    /// Dragging a clip's fade handle: which fade, the clip's start/duration,
    /// the fade lengths before the drag, and the clip's view id for preview.
    Fade {
        clip: editroom_editor::ClipId,
        view_id: u64,
        fade_in: bool,
        start: f64,
        duration: f64,
        original: (f64, f64),
    },
    /// Dragging an audio clip's gain line: the pointer y and gain fraction at
    /// drag start, the clip rect height, the original dB and the view id.
    Gain {
        clip: editroom_editor::ClipId,
        view_id: u64,
        start_y: f64,
        start_norm: f64,
        height: f64,
        original: f64,
    },
    /// Pressing the lanes' +Video / +Audio strip: a click (released within
    /// `NEW_TRACK_CLICK_SLOP` of the press) adds the track, a drag does not.
    NewTrackZone {
        audio: bool,
        start: (f64, f64),
    },
    /// Dragging an audio track header's gain pill sideways (`GainPill`).
    TrackGain {
        track: ViewTrackId,
        start_x: f32,
        start_db: f64,
    },
    /// Dragging the Media | viewer splitter.
    VerticalSplit {
        start_x: f32,
        start_width: f32,
    },
    /// Dragging the upper row | timeline splitter.
    HorizontalSplit {
        start_y: f32,
        start_height: f32,
    },
    Slider {
        id: &'static str,
        action: SliderAction,
        bounds: Bounds<Pixels>,
    },
    Wheel {
        kind: WheelKind,
        bounds: Bounds<Pixels>,
    },
    /// Dragging the export sheet's crop window: the centre at drag start, the
    /// pointer position (box coordinates) where the drag began, and the two
    /// aspects the crop geometry needs.
    Reframe {
        start: (f64, f64),
        origin: (f32, f32),
        project_aspect: f64,
        crop_aspect: f64,
    },
    /// A marker flag pressed on the ruler: a click opens its panel, a drag
    /// of `MARKER_DRAG_THRESHOLD` px or more moves it (original `Drag.marker`,
    /// `TimelineCanvas.swift:691–701`). `origin_x`/`width` are the ruler's
    /// left edge and width, so a drag leaving the ruler still maps to time.
    Marker {
        id: editroom_editor::MarkerId,
        start_x: f64,
        origin_x: f32,
        width: f32,
        moved: bool,
    },
}

/// How far (in window x) a marker flag must move before a press becomes a
/// drag (`TimelineCanvas.swift:692`: `abs(p.x - startX) < 3` is not a drag).
const MARKER_DRAG_THRESHOLD: f64 = 3.0;

/// How long a live marker rename waits without input before committing
/// itself (original `live(autoCommit: true)`'s 0.8 s timer,
/// `EditorModel.swift:1014-1016`).
const MARKER_LIVE_COMMIT_IDLE: Duration = Duration::from_millis(800);

/// One project tab that is not currently active: its own editor session
/// (document, undo stack, caches, playback) and its own view state.
struct TabSlot {
    /// Stable identity of this tab slot (never reused while the app runs).
    id: u64,
    backend: Option<BackendHandle>,
    ui: Option<UiState>,
    title: String,
    dirty: bool,
}

// Test-only: GPUI render tests render a real `Workspace` in parallel with
// the unit tests that expect the process-wide English default. While set
// (on the rendering thread), `Workspace::render` keeps its hands off the
// process-wide settings-driven theme and language globals.
#[cfg(test)]
thread_local! {
    static TEST_RENDER_KEEPS_GLOBALS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The root view's state. It pulls from the backend each render and lays out
/// the whole window.
pub struct Workspace {
    pub backend: BackendHandle,
    pub ui: UiState,
    /// The window's focus handle (created in `new`); `None` only in tests
    /// that drive the exit state machine without a GPUI app.
    pub focus_handle: Option<FocusHandle>,
    drag: DragState,
    /// The last backend status shown, so a newly reported error overrides a
    /// stale UI toast.
    seen_backend_status: Option<String>,
    /// The action to run once a Save As prompt (opened by the unsaved panel
    /// for a project that has no file yet) succeeded; disarmed when that
    /// prompt is cancelled so a later ordinary Save As cannot run it.
    save_as_after: SaveAsFlow,
    /// The settings stamp the toolbar toggles were last synced to (hot
    /// reload: an external edit of the settings file moves it and the next
    /// render picks the new app.* values up).
    settings_stamp: Option<editroom_settings::Stamp>,
    /// Project tabs. The active tab's session lives in `backend` / `ui`;
    /// its slot sits at `tabs[active_tab]` with `None` backend/ui, and the
    /// other slots carry their own `EditorBackend` (own `Editor` session,
    /// undo stack, caches and playback) and `UiState`.
    tabs: Vec<TabSlot>,
    active_tab: usize,
    /// Next tab slot id.
    next_tab_id: u64,
    /// Bumped whenever the active tab session changes (switch / close /
    /// open): a continuation armed before the change can never fire after.
    tab_generation: u64,
    /// The clip whose inspector detail was shown last frame (clears a stale
    /// LUT error when the selection changes).
    shown_lut_clip: Option<u64>,
    /// Whether the window's `windowShouldClose:` hook has been installed (the
    /// red button asks the unsaved flow instead of closing blindly).
    close_hook_installed: bool,
    /// The window this workspace renders into, remembered on the first frame
    /// so the async `Saved` continuation can close/quits through
    /// `AnyWindowHandle::update` without waiting for a render frame.
    window_handle: Option<gpui::AnyWindowHandle>,
    /// Fallback for an approved close-window / quit when no window handle is
    /// known yet; every user-facing path performs the exit synchronously.
    pending_exit: Option<WindowExit>,
    /// An external termination request (Dock Quit, logout/shutdown, another
    /// process's `NSRunningApplication.terminate()`, `NSApp terminate:`) was
    /// deferred with `NSTerminateLater` (issue 26): the unsaved panel is
    /// showing and AppKit is owed exactly one `replyToApplicationShouldTerminate:`.
    external_termination: bool,
    /// Window activation observer: coming back to the foreground triggers a
    /// background `syncFolders` (original `didBecomeActive`).
    activation_observer: Option<gpui::Subscription>,
}

/// An approved exit. It is performed immediately where a `Window`/`App` is in
/// hand — never deferred to a render frame, because a minimized, hidden or
/// fully occluded window has its display link paused and never renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowExit {
    /// Close the window (`window.remove_window()`); the last window closing
    /// quits the process through the window-closed observer.
    Close,
    /// Quit the application (`crate::quit_app`).
    Quit,
}

/// What the unsaved panel's Discard runs now: an exit action closes/quits
/// immediately in the handler; a tab/project action runs through the normal
/// pending-action path.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DiscardOutcome {
    Exit(WindowExit),
    Action(PendingAction),
    Nothing,
}

/// Pointer travel (points) above which a press/release on the focused caption
/// text field is a drag rather than a click: GPUI's div click synthesis uses
/// the same 2 pt `DRAG_THRESHOLD` (gpui-0.3.0 `elements/div.rs`). The focused
/// click listener ignores moved clicks so double/triple-click drags keep
/// their extended selection.
const CAPTION_CLICK_DRAG_THRESHOLD: f32 = 2.0;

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
                        // The 0.8 s idle auto-commit of a live marker rename
                        // runs on the same tick (original `live(autoCommit:)`).
                        this.tick_marker_idle_commit(std::time::Instant::now());
                        this.tick_caption_text_autoscroll();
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
        let mut workspace = Self {
            backend,
            ui,
            focus_handle: Some(focus_handle),
            drag: DragState::None,
            seen_backend_status: None,
            save_as_after: SaveAsFlow::default(),
            settings_stamp: None,
            tabs: vec![TabSlot {
                id: 1,
                backend: None,
                ui: None,
                title: String::new(),
                dirty: false,
            }],
            active_tab: 0,
            next_tab_id: 2,
            tab_generation: 1,
            shown_lut_clip: None,
            close_hook_installed: false,
            window_handle: None,
            pending_exit: None,
            external_termination: false,
            activation_observer: None,
        };
        workspace.sync_settings_from_file();
        workspace
    }

    /// Pulls the `app.*` switches from the settings file into the toolbar
    /// state. Cheap when nothing changed (the stamp is compared); an
    /// external edit of the file moves the stamp, so the next render shows
    /// the new value without a restart.
    pub(crate) fn sync_settings_from_file(&mut self) {
        #[cfg(test)]
        if TEST_RENDER_KEEPS_GLOBALS.with(|flag| flag.get()) {
            return;
        }
        let snap = editroom_settings::Settings::current().snapshot();
        if self.settings_stamp == Some(snap.stamp) {
            return;
        }
        self.settings_stamp = Some(snap.stamp);
        use editroom_settings::keys;
        self.ui.snapping = snap.bool(keys::app::SNAPPING);
        self.ui.skimming = snap.bool(keys::app::SKIMMING);
        self.ui.filmstrips = snap.bool(keys::app::FILMSTRIPS);
        self.ui.audio_scrubbing = snap.bool(keys::app::AUDIO_SCRUBBING);
        // export.fcpxmlEnabled: the FCPXML format disappears (falls back to
        // video) the moment the switch is turned off, hot like the rest.
        let fcpxml_enabled = snap.bool(keys::export::FCPXML_ENABLED);
        let before = self.ui.export_opts.format;
        self.ui
            .export_opts
            .clamp_to_available_formats(fcpxml_enabled);
        if self.ui.export_opts.format != before || before == 2 {
            self.follow_export_extension_with(fcpxml_enabled);
        }
        self.ui.media_layout = MediaLibraryLayout::parse(&snap.string(keys::app::MEDIA_LAYOUT));
        // app.theme: re-read with the last known OS appearance; the render
        // loop refreshes the OS appearance itself every frame.
        theme::sync_from_settings(theme::system_is_dark());
        // app.language: fixed choices or `system` (OS preferred languages);
        // the next frame and the 150 ms menu poll pick the change up.
        i18n::set_current(i18n::language_from_settings());
    }

    /// Writes one bool switch of the settings file (the toolbar chips and
    /// the Settings panel both come here) and reports the outcome on the
    /// status line; a write error (e.g. a corrupt file) is shown, never
    /// swallowed.
    pub(crate) fn toggle_setting_bool(&mut self, key: &'static str, label: &str) {
        let _ = self.toggle_setting_bool_checked(key, label);
    }

    fn toggle_setting_bool_checked(
        &mut self,
        key: &'static str,
        label: &str,
    ) -> Result<bool, String> {
        let result = crate::settings_ui::toggle_bool(editroom_settings::Settings::current(), key);
        match &result {
            Ok(on) => {
                self.set_toast(crate::tf!(
                    i18n::t(if *on {
                        Key::StatusSettingOn
                    } else {
                        Key::StatusSettingOff
                    }),
                    label
                ));
            }
            Err(error) => {
                eprintln!("editroom-app: setting {key}: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusSettingError), key, error));
            }
        }
        self.sync_settings_from_file();
        result
    }

    /// Commits the Settings panel's active text edit to the settings file.
    fn commit_settings_edit(&mut self) {
        let Some(edit) = self.ui.settings_edit.clone() else {
            self.ui.text_focus = TextFocus::None;
            return;
        };
        match crate::settings_ui::commit_text(
            editroom_settings::Settings::current(),
            edit.key,
            &edit.text,
        ) {
            Ok(()) => {
                self.set_toast(crate::tf!(i18n::t(Key::StatusSettingSaved), edit.key));
                self.ui.settings_edit = None;
                self.ui.text_focus = TextFocus::None;
                self.sync_settings_from_file();
            }
            Err(error) => {
                eprintln!("editroom-app: setting {}: {error}", edit.key);
                self.set_toast(crate::tf!(
                    i18n::t(Key::StatusSettingError),
                    edit.key,
                    error
                ));
                // Keep the edit open so the value can be corrected.
            }
        }
    }

    /// Shows a status toast and clears the hold flag: every new message
    /// replaces the previous one's persistence.
    fn set_toast(&mut self, message: impl Into<String>) {
        self.ui.status = Some(message.into());
        self.ui.status_hold = false;
    }

    /// The one persistent toast (a Sticky trim confirmation survived the
    /// following pure edit commands on `main`); every other path uses
    /// [`Self::set_toast`] / [`Self::clear_toast`].
    fn set_hold_toast(&mut self, message: impl Into<String>) {
        self.ui.status = Some(message.into());
        self.ui.status_hold = true;
    }

    /// Clears the status toast (and its hold flag).
    fn clear_toast(&mut self) {
        self.ui.status = None;
        self.ui.status_hold = false;
    }

    fn set_status(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.set_toast(message);
        cx.notify();
    }

    // ---- actions, commands and shell requests ---------------------------

    pub(crate) fn handle_action(
        &mut self,
        action: UiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Any menu entry closes the open context menu before it runs; only
        // expanding a submenu keeps it open.
        if !menu_stays_open(&action) {
            self.close_context_menu_core();
        }
        match action {
            UiAction::Command(id) => self.run_command(id, window, cx),
            UiAction::SelectAsset(id) => {
                self.ui.selected_library = Some(id);
                self.backend.with(|backend| backend.select_library(id));
                cx.notify();
            }
            UiAction::AddAsset(id) => {
                let result = self.backend.with(|backend| backend.append_asset(id));
                match result {
                    Ok(()) => {
                        self.ui.selected_library = Some(id);
                        self.clear_toast();
                    }
                    Err(error) => {
                        eprintln!("editroom-app: append failed: {error}");
                        self.set_status(error, cx);
                    }
                }
                cx.notify();
            }
            UiAction::Focus(focus) => {
                // Seed the inspector's edit buffers from the selected clip so
                // the first keystroke continues from what is shown.
                if matches!(
                    focus,
                    TextFocus::TextString | TextFocus::TextFont | TextFocus::TextColor
                ) && let Some(text) = self
                    .backend
                    .snapshot()
                    .inspector
                    .detail
                    .and_then(|detail| detail.text)
                {
                    match focus {
                        TextFocus::TextString => self.ui.text_string = text.string,
                        TextFocus::TextFont => self.ui.text_font = text.font_name,
                        TextFocus::TextColor => {
                            self.ui.text_color = crate::inspector::color_to_hex(text.color)
                        }
                        _ => {}
                    }
                }
                // The caption text field seeds from the picked block and
                // starts a caption live session (see `focus_caption_text_core`).
                if focus == TextFocus::CaptionText {
                    self.focus_caption_text_core();
                    cx.notify();
                    return;
                }
                if focus == TextFocus::CaptionFontSearch && !self.ui.caption_font_picker_open {
                    // The font picker's search field only exists while its
                    // popover is open.
                    return;
                }
                if focus == TextFocus::LutPath
                    && self.ui.lut_path.is_empty()
                    && let Some(look) = self
                        .backend
                        .snapshot()
                        .inspector
                        .detail
                        .and_then(|detail| detail.grade.look)
                        .filter(|look| crate::actions::look_is_lut(look))
                {
                    self.ui.lut_path = look;
                }
                self.set_text_focus_core(focus);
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
                self.ui.locate_folder = None;
                self.set_text_focus_core(TextFocus::None);
                self.reconcile_external_termination();
                cx.notify();
            }
            UiAction::ConfirmSave => self.confirm_save(cx),
            UiAction::ConfirmDiscard => match self.discard_pending() {
                // Discard closes the window / quits right here: no render
                // frame is needed, so it works while the window is minimized
                // or occluded.
                DiscardOutcome::Exit(exit) => self.perform_exit_now(exit, window, &mut *cx),
                DiscardOutcome::Action(action) => {
                    self.confirm_discard_core(action);
                    cx.notify();
                }
                DiscardOutcome::Nothing => cx.notify(),
            },
            UiAction::ConfirmCancel => {
                self.cancel_unsaved_confirmation();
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
                self.set_status(i18n::t(Key::StatusExportCancelling), cx);
            }
            UiAction::ExportClose => {
                self.ui.export_open = false;
                if self.ui.text_focus == TextFocus::ExportPath {
                    self.set_text_focus_core(TextFocus::None);
                }
                cx.notify();
            }
            UiAction::Inspector(action) => {
                self.apply_inspector_action(action);
                cx.notify();
            }
            UiAction::TogglePanel(panel) => {
                self.ui.panel = if self.ui.panel == panel {
                    Panel::None
                } else {
                    panel
                };
                // Opening a side panel takes the foreground: the marker
                // panel (and its live rename) and popup menus close first.
                if self.ui.panel != Panel::None {
                    self.close_popups_core();
                }
                if self.ui.panel != Panel::None && self.ui.editing_marker.is_some() {
                    self.close_marker_panel_core();
                }
                if self.ui.panel == Panel::Magic {
                    self.set_text_focus_core(TextFocus::MagicPrompt);
                } else if self.ui.text_focus == TextFocus::MagicPrompt {
                    self.set_text_focus_core(TextFocus::None);
                }
                cx.notify();
            }
            UiAction::MagicPlan => {
                let prompt = self.ui.magic_prompt.clone();
                match self.backend.with(|backend| backend.magic_plan(&prompt)) {
                    Ok(()) => self.set_toast(i18n::t(Key::StatusMagicPlanReady)),
                    Err(error) => {
                        eprintln!("editroom-app: magic plan failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusMagicError), error));
                    }
                }
                cx.notify();
            }
            UiAction::MagicApply => {
                match self.backend.with(|backend| backend.magic_apply()) {
                    Ok(()) => {}
                    Err(error) => {
                        eprintln!("editroom-app: magic apply failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusMagicError), error));
                    }
                }
                cx.notify();
            }
            UiAction::MagicCancel => {
                self.backend.with(|backend| backend.magic_cancel());
                self.set_toast(i18n::t(Key::StatusMagicCancelled));
                cx.notify();
            }
            UiAction::MagicCheckProvider(name) => {
                match self
                    .backend
                    .with(|backend| backend.magic_check_provider(&name))
                {
                    Ok(message) => self.set_toast(message),
                    Err(error) => {
                        eprintln!("editroom-app: magic provider {name}: {error}");
                        self.set_toast(crate::tf!(
                            i18n::t(Key::StatusMagicProviderError),
                            name,
                            error
                        ));
                    }
                }
                cx.notify();
            }
            UiAction::SearchSelect(id) => {
                self.ui.selected_library = Some(id);
                self.backend.with(|backend| backend.select_library(id));
                cx.notify();
            }
            UiAction::RelinkStart(id) => {
                self.close_popups_core();
                self.ui.relink_library = Some(id);
                self.ui.dialog = Some(DialogState {
                    kind: DialogKind::Relink,
                    text: String::new(),
                });
                self.set_text_focus_core(TextFocus::DialogPath);
                cx.notify();
            }
            UiAction::ExportStep(field, delta) => {
                self.cycle_export_option(field, delta);
                cx.notify();
            }
            UiAction::ExportToggle(field) => {
                match field {
                    0 => self.ui.export_opts.range_only = !self.ui.export_opts.range_only,
                    1 => self.ui.export_opts.include_audio = !self.ui.export_opts.include_audio,
                    _ => {
                        self.ui.export_opts.true_peak = match self.ui.export_opts.true_peak {
                            None => Some(-1.0),
                            Some(v) if v < -1.8 => Some(-2.0),
                            Some(v) if v < -1.2 => Some(-1.5),
                            Some(_) => None,
                        };
                    }
                }
                cx.notify();
            }
            UiAction::ExportCustom(which, delta) => {
                let opts = &mut self.ui.export_opts;
                if which == 0 {
                    opts.custom_width =
                        (opts.custom_width as i32 + delta * 120).clamp(240, 7680) as u32;
                } else {
                    opts.custom_height =
                        (opts.custom_height as i32 + delta * 120).clamp(240, 7680) as u32;
                }
                cx.notify();
            }
            UiAction::SettingToggle(key) => {
                if let Some(spec) = editroom_settings::keys::lookup(key)
                    && spec.kind == editroom_settings::Kind::Bool
                {
                    self.toggle_setting_bool(spec.name, spec.name);
                }
                cx.notify();
            }
            UiAction::SettingFocus(key) => {
                if let Some(spec) = editroom_settings::keys::lookup(key)
                    && spec.kind != editroom_settings::Kind::Bool
                {
                    let current = editroom_settings::Settings::current().get(spec.name);
                    self.ui.settings_edit = Some(SettingsEdit {
                        key: spec.name,
                        text: crate::settings_ui::value_text(&current),
                    });
                    self.set_text_focus_core(TextFocus::SettingsEdit);
                }
                cx.notify();
            }
            UiAction::SettingCommit => {
                self.commit_settings_edit();
                cx.notify();
            }
            UiAction::SwitchTab(index) => {
                self.switch_tab(index);
                cx.notify();
            }
            UiAction::CloseTab(tab_id) => {
                self.close_tab_menu_core();
                self.request_close_tab_core(tab_id);
                cx.notify();
            }
            UiAction::CloseOthers(tab_id) => {
                self.close_tab_menu_core();
                self.request_close_others_core(tab_id);
                cx.notify();
            }
            UiAction::SetViewerZoom(zoom) => {
                self.set_viewer_zoom_core(zoom);
                cx.notify();
            }
            UiAction::SettingCycle(key, delta) => {
                if let Some(spec) = editroom_settings::keys::lookup(key) {
                    let result = if spec.name == editroom_settings::keys::app::LANGUAGE {
                        crate::settings_ui::cycle_language(
                            editroom_settings::Settings::current(),
                            delta,
                        )
                    } else if spec.name == editroom_settings::keys::app::MEDIA_LAYOUT {
                        crate::settings_ui::cycle_media_layout(
                            editroom_settings::Settings::current(),
                            delta,
                        )
                    } else {
                        crate::settings_ui::cycle_theme(
                            editroom_settings::Settings::current(),
                            delta,
                        )
                    };
                    match result {
                        Ok(next) => {
                            self.sync_settings_from_file();
                            self.set_toast(crate::tf!(
                                i18n::t(Key::StatusSettingEqual),
                                spec.name,
                                next
                            ));
                        }
                        Err(error) => {
                            eprintln!("editroom-app: setting {}: {error}", spec.name);
                            self.set_toast(crate::tf!(
                                i18n::t(Key::StatusSettingError),
                                spec.name,
                                error
                            ));
                        }
                    }
                }
                cx.notify();
            }
            UiAction::SettingReset(key) => {
                if let Some(spec) = editroom_settings::keys::lookup(key) {
                    match editroom_settings::Settings::current().reset(spec.name) {
                        Ok(()) => {
                            self.set_toast(crate::tf!(i18n::t(Key::StatusSettingReset), spec.name));
                        }
                        Err(error) => {
                            eprintln!("editroom-app: setting {}: {error}", spec.name);
                            self.set_toast(crate::tf!(
                                i18n::t(Key::StatusSettingError),
                                spec.name,
                                error
                            ));
                        }
                    }
                    self.sync_settings_from_file();
                }
                cx.notify();
            }
            UiAction::OpenMarker(view) => {
                self.select_marker_row_core(view);
                cx.notify();
            }
            UiAction::SetMarkerTint(tint) => {
                self.set_marker_tint_core(tint);
                cx.notify();
            }
            UiAction::DeleteMarker => {
                if let Some(id) = self.ui.editing_marker {
                    self.delete_marker_core(id);
                }
                cx.notify();
            }
            UiAction::MatchSequence(id) => {
                match self.backend.with(|backend| backend.match_sequence(id)) {
                    Ok(()) => self.clear_toast(),
                    Err(error) => {
                        eprintln!("editroom-app: match sequence failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusMatchSequenceFailed), error));
                    }
                }
                cx.notify();
            }
            UiAction::RevealAsset(id) => {
                if let Err(error) = self.backend.with(|backend| backend.show_in_finder(id)) {
                    self.set_toast(crate::tf!(i18n::t(Key::StatusShowInFinderFailed), error));
                }
                cx.notify();
            }
            UiAction::ReloadAsset(id) => {
                self.reload_asset_core(id);
                cx.notify();
            }
            UiAction::DeleteAsset(id) => {
                self.delete_asset_or_confirm_core(id);
                cx.notify();
            }
            UiAction::ConfirmDelete => {
                self.confirm_delete_core();
                cx.notify();
            }
            UiAction::CancelDelete => {
                self.ui.pending_delete = None;
                cx.notify();
            }
            UiAction::RevealFolder(path) => {
                if let Err(error) = self.backend.with(|backend| backend.reveal_folder(&path)) {
                    self.set_toast(crate::tf!(i18n::t(Key::StatusShowInFinderFailed), error));
                }
                cx.notify();
            }
            UiAction::OpenFolder(path) => {
                // Opening a folder is a folder switch: re-probe its subtree
                // (the rows it shows) and the linked roots on the next frame.
                self.ui.dir_cache.forget_under(&path);
                self.backend
                    .with(|backend| backend.invalidate_folder_status());
                self.ui.media_folder = Some(path);
                self.ui.selected_library = None;
                if self.ui.text_focus == TextFocus::Search {
                    self.set_text_focus_core(TextFocus::None);
                }
                cx.notify();
            }
            UiAction::LibraryFolderUp => {
                self.library_folder_up_core();
                cx.notify();
            }
            UiAction::DeleteFolder(path) => {
                self.delete_folder_or_confirm_core(&path);
                cx.notify();
            }
            UiAction::LocateFolderStart(path) => {
                self.start_locate_folder_core(&path);
                cx.notify();
            }
            UiAction::ReloadFolder(path) => {
                self.reload_folder_core(&path);
                cx.notify();
            }
            UiAction::SetMediaLayout(index) => {
                let value = if index == 1 { "list" } else { "thumbnails" };
                self.write_media_layout_core(value);
                cx.notify();
            }
            UiAction::CycleMediaLayout => {
                let key = editroom_settings::keys::app::MEDIA_LAYOUT;
                match crate::settings_ui::cycle_media_layout(
                    editroom_settings::Settings::current(),
                    1,
                ) {
                    Ok(next) => {
                        self.sync_settings_from_file();
                        self.set_toast(crate::tf!(i18n::t(Key::StatusSettingEqual), key, next));
                    }
                    Err(error) => {
                        eprintln!("editroom-app: setting {key}: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusSettingError), key, error));
                    }
                }
                cx.notify();
            }
            UiAction::ToggleSubmenu(index) => {
                self.toggle_submenu_core(index);
                cx.notify();
            }
            UiAction::StartRenameTrack(id) => {
                self.start_track_rename_core(id);
                cx.notify();
            }
            UiAction::ClearTrackName(id) => {
                self.rename_track_core(id, "");
                cx.notify();
            }
            UiAction::DuckTrack { track, under } => {
                self.duck_track_core(track, under, None);
                cx.notify();
            }
            UiAction::DuckAmount { track, db } => {
                let current_under = self
                    .backend
                    .snapshot()
                    .timeline
                    .tracks
                    .iter()
                    .find(|row| row.id == track)
                    .and_then(|row| row.duck_under);
                self.duck_track_core(track, current_under, Some(db));
                cx.notify();
            }
            UiAction::DeleteTrack(id) => {
                match self.backend.with(|backend| backend.remove_track(id)) {
                    Ok(()) => self.clear_toast(),
                    Err(error) => {
                        eprintln!("editroom-app: delete track failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusTrackDeleteFailed), error));
                    }
                }
                cx.notify();
            }
            UiAction::CaptionFocusHeader => {
                self.focus_captions_core();
                cx.notify();
            }
            UiAction::CaptionStyle(change) => {
                self.apply_caption_style_change_core(change);
                cx.notify();
            }
            UiAction::CaptionResetStyle => {
                self.caption_reset_style_core();
                cx.notify();
            }
            UiAction::CaptionShadowReset => {
                self.apply_caption_style_change_core(CaptionStyleChange::ShadowReset);
                cx.notify();
            }
            UiAction::CaptionTransformReset => {
                self.apply_caption_style_change_core(CaptionStyleChange::TransformReset);
                cx.notify();
            }
            UiAction::CaptionHidden(hidden) => {
                self.caption_hidden_core(hidden);
                cx.notify();
            }
            UiAction::CaptionRemoveTrack => {
                self.remove_caption_track_core();
                cx.notify();
            }
            UiAction::CaptionFontPicker => {
                if self.ui.caption_font_picker_open {
                    self.close_caption_font_picker_core();
                } else {
                    let fonts = window.text_system().all_font_names();
                    self.open_caption_font_picker_core(fonts);
                }
                cx.notify();
            }
            UiAction::CaptionPickFont(family) => {
                self.caption_pick_font_core(&family);
                cx.notify();
            }
            UiAction::CaptionColorApply(target) => {
                self.caption_color_apply_core(target);
                cx.notify();
            }
            UiAction::CaptionFocusColor(target) => {
                self.caption_focus_color_core(target);
                cx.notify();
            }
            UiAction::CaptionColorPicker(target) => {
                self.toggle_caption_color_picker_core(target);
                cx.notify();
            }
            UiAction::CaptionPickSwatch(target, index) => {
                self.caption_pick_swatch_core(target, usize::from(index));
                cx.notify();
            }
            UiAction::CaptionEditBlock(id) => {
                self.caption_edit_block_core(&id);
                cx.notify();
            }
            UiAction::CaptionDeleteSelected => {
                self.delete_selected_captions_core();
                cx.notify();
            }
            UiAction::CaptionRemoveFromClip(clip) => {
                self.remove_captions_from_clip_core(clip);
                cx.notify();
            }
            UiAction::CaptionToggleSection(section) => {
                match section {
                    CaptionSection::Caption => {
                        self.ui.caption_caption_open = !self.ui.caption_caption_open
                    }
                    CaptionSection::Style => {
                        self.ui.caption_style_open = !self.ui.caption_style_open
                    }
                    CaptionSection::Shadow => {
                        self.ui.caption_shadow_open = !self.ui.caption_shadow_open
                    }
                    CaptionSection::Transform => {
                        self.ui.caption_transform_open = !self.ui.caption_transform_open
                    }
                }
                cx.notify();
            }
        }
    }

    /// Records the active tab's title/dirty for the tab strip (the active
    /// session itself stays in `backend`/`ui`).
    fn snapshot_current_tab_meta(&mut self) {
        let snapshot = self.backend.snapshot();
        if let Some(slot) = self.tabs.get_mut(self.active_tab) {
            slot.title = snapshot.project_name.clone();
            slot.dirty = !snapshot.saved;
        }
    }

    /// The binding a pending continuation armed right now would carry.
    fn current_binding(&self) -> TabBinding {
        TabBinding {
            tab_id: self.tabs.get(self.active_tab).map(|s| s.id).unwrap_or(0),
            generation: self.tab_generation,
        }
    }

    /// Switches to the tab at `index`: the current session (its `Editor`
    /// with undo history, caches and playback, plus its view state) is put
    /// into its slot and the target's is taken out — nothing is recreated
    /// and nothing is lost. The tab being left settles its pending edits,
    /// stops skimming/scrubbing and drops every transient interaction state
    /// (drag previews, hover/skim highlights, open prompts) so nothing
    /// half-dragged is committed or comes back as a ghost when the tab is
    /// revisited. An in-flight drag is abandoned without committing: lane
    /// drags never touched the backend, and a marker drag's live edits are
    /// rolled back (original `discardLive`); a marker rename already
    /// committed when its panel closed just above.
    pub(crate) fn switch_tab(&mut self, index: usize) {
        self.switch_tab_core(index);
        self.reconcile_external_termination();
    }

    /// The tab-switch body without the external-termination safety net:
    /// `request_exit_core` picks the next dirty tab with it and sets the
    /// quit prompt right after, so an internal exit switch must not answer
    /// a deferred external termination NO in between.
    fn switch_tab_core(&mut self, index: usize) {
        if index == self.active_tab || index >= self.tabs.len() {
            return;
        }
        // Leaving: close the marker panel (committing a live rename), commit
        // an open gain-pill edit, silence the skimmer/scrub and pause
        // playback; drop any armed continuation/prompt so a stale save event
        // cannot fire for another tab.
        self.close_marker_panel_core();
        if self.ui.track_gain_edit.is_some() {
            self.commit_track_gain_edit_core();
        }
        if self.ui.renaming_track.is_some() {
            self.commit_track_rename_core();
        }
        // Leaving the caption text field commits what was typed (blur
        // commits in the original field) so the tab switch never drops it.
        if self.ui.text_focus == TextFocus::CaptionText {
            self.commit_caption_text_edit_core();
            self.ui.text_focus = TextFocus::None;
        }
        // A marker drag caught mid-way is rolled back, not committed: the
        // inactive tab holds no half drag in its document or undo history.
        self.backend.with(|backend| backend.discard_live_edit());
        self.clear_skim();
        suspend_backend(&self.backend);
        self.save_as_after.cancel();
        self.ui.unsaved.cancel();
        let snapshot = self.backend.snapshot();
        if let Some(slot) = self.tabs.get_mut(self.active_tab) {
            slot.title = snapshot.project_name.clone();
            slot.dirty = !snapshot.saved;
            clear_transient_ui(&mut self.ui);
            slot.backend = Some(self.backend.clone());
            slot.ui = Some(std::mem::take(&mut self.ui));
        }
        let slot = &mut self.tabs[index];
        self.backend = slot
            .backend
            .take()
            .expect("an inactive tab always has a backend");
        self.ui = slot.ui.take().unwrap_or_default();
        self.active_tab = index;
        self.tab_generation = self.tab_generation.wrapping_add(1).max(1);
        // Defensive: an inactive tab should already be paused, but never
        // resume a session with a second player sounding.
        suspend_backend(&self.backend);
        // Entering a tab is a folder-state refresh point for its linked
        // folders too (the disk may have changed while the tab was behind);
        // the Media panel's own cache is cleared by `clear_transient_ui`.
        self.backend
            .with(|backend| backend.invalidate_folder_status());
        // Transient interaction state never crosses tabs (also cleans a
        // tab that was left before its state was archived cleaned).
        self.drag = DragState::None;
        self.seen_backend_status = None;
        self.shown_lut_clip = None;
        clear_transient_ui(&mut self.ui);
        self.settings_stamp = None;
    }

    /// Picks a viewer zoom (Fit = None) from the Fit pill's menu and closes
    /// the menu (original `TransportBar`'s zoom menu: Fit / 25 / 50 / 100 /
    /// 200 %).
    pub(crate) fn set_viewer_zoom_core(&mut self, zoom: Option<f64>) {
        self.ui.viewer_zoom = zoom;
        self.close_viewer_zoom_menu_core();
    }

    /// Whether a modal flow or the export sheet owns the foreground: popup
    /// menus (viewer zoom, tab context menu) and the marker panel must not
    /// open over them (their actions could overwrite a pending close/quit).
    fn popups_blocked_by_modal(&self) -> bool {
        self.ui.unsaved.is_open()
            || self.ui.pending_delete.is_some()
            || self.ui.dialog.is_some()
            || self.ui.export_open
    }

    /// The Fit pill pressed in the transport bar: settles what a click
    /// elsewhere would (close the marker panel — committing a live rename —
    /// commit an open gain-pill edit, close the tab menu), then toggles the
    /// viewer zoom menu. The pill stops event propagation so the root's
    /// mouse-down handler does not close the menu it just opened.
    pub(crate) fn fit_pill_press_core(&mut self) {
        self.close_marker_panel_core();
        if self.ui.track_gain_edit.is_some() {
            self.commit_track_gain_edit_core();
        }
        if self.ui.text_focus == TextFocus::TrackName {
            self.commit_track_rename_core();
        }
        self.close_popups_core();
        self.toggle_viewer_zoom_menu_core();
    }

    /// Opens or closes the viewer zoom menu (the Fit pill's press).
    pub(crate) fn toggle_viewer_zoom_menu_core(&mut self) {
        if self.ui.viewer_zoom_menu_open {
            self.close_viewer_zoom_menu_core();
        } else {
            if self.popups_blocked_by_modal() {
                return;
            }
            self.close_popups_core();
            self.ui.viewer_zoom_menu_open = true;
        }
    }

    /// Closes the viewer zoom menu and drops its recorded bounds.
    pub(crate) fn close_viewer_zoom_menu_core(&mut self) {
        self.ui.viewer_zoom_menu_open = false;
        if let Ok(mut bounds) = self.ui.viewer_zoom_menu_bounds.lock() {
            *bounds = None;
        }
    }

    /// Opens the tab strip's context menu for `tab_id` at window `(x, y)`
    /// (original `TabItem.contextMenu`: Close Tab / Close Other Tabs).
    pub(crate) fn open_tab_menu_core(&mut self, tab_id: u64, x: f32, y: f32) {
        if self.tab_index_by_id(tab_id).is_none() || self.popups_blocked_by_modal() {
            return;
        }
        // Opening the menu settles what a click elsewhere would, like the
        // root's mouse-down handler does for left clicks.
        self.close_marker_panel_core();
        if self.ui.track_gain_edit.is_some() {
            self.commit_track_gain_edit_core();
        }
        if self.ui.text_focus == TextFocus::TrackName {
            self.commit_track_rename_core();
        }
        self.close_popups_core();
        self.ui.tab_menu = Some(state::TabMenuState { tab_id, x, y });
    }

    /// The "N more tabs" menu entries: the hidden tabs in tab order,
    /// labelled like their chips (title plus the unsaved dot). Selecting one
    /// runs `UiAction::SwitchTab` (which closes the menu like every entry).
    pub(crate) fn tab_overflow_menu_items(
        &self,
        hidden: &[usize],
    ) -> Vec<crate::context_menu::MenuItem> {
        use crate::context_menu::{MenuEntry, MenuItem};
        hidden
            .iter()
            .filter_map(|&index| {
                let slot = self.tabs.get(index)?;
                let shown = i18n::project_title(&slot.title);
                let label = if slot.dirty {
                    format!("{shown} •")
                } else {
                    shown
                };
                Some(MenuItem::Entry(
                    MenuEntry::new(format!("tab-more-{index}"), label)
                        .action(UiAction::SwitchTab(index)),
                ))
            })
            .collect()
    }

    /// Opens the "N more tabs" menu at window `(x, y)`: settles what a click
    /// elsewhere would (marker panel, gain-pill edit, inline track rename,
    /// the other popup menus) and opens the shared context menu, like the
    /// tab strip's right-click menu does.
    pub(crate) fn open_tab_overflow_menu_core(&mut self, hidden: &[usize], x: f32, y: f32) {
        if self.popups_blocked_by_modal() {
            return;
        }
        self.close_marker_panel_core();
        if self.ui.track_gain_edit.is_some() {
            self.commit_track_gain_edit_core();
        }
        if self.ui.text_focus == TextFocus::TrackName {
            self.commit_track_rename_core();
        }
        let items = self.tab_overflow_menu_items(hidden);
        if items.is_empty() {
            return;
        }
        self.open_context_menu_core("tab-more", x, y, items);
    }

    /// Closes the tab strip's context menu and drops its recorded bounds.
    pub(crate) fn close_tab_menu_core(&mut self) {
        self.ui.tab_menu = None;
        if let Ok(mut bounds) = self.ui.tab_menu_bounds.lock() {
            *bounds = None;
        }
    }

    /// Closes any open popup menu (context menu, viewer zoom, tab context
    /// menu, caption font picker / colour palette): opening another overlay
    /// or modal takes the foreground, so no popup may paint over it.
    fn close_popups_core(&mut self) {
        self.close_context_menu_core();
        self.close_viewer_zoom_menu_core();
        self.close_tab_menu_core();
        self.close_caption_font_picker_core();
        self.close_caption_color_picker_core();
    }

    /// Opens a new empty project in a tab of its own (File › New).
    pub(crate) fn open_new_tab(&mut self) {
        self.snapshot_current_tab_meta();
        let backend = BackendHandle::new(Box::new(crate::backend::EditorBackend::new(
            editroom_editor::Editor::empty(),
        )));
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.wrapping_add(1).max(1);
        self.tabs.push(TabSlot {
            id,
            backend: Some(backend),
            ui: Some(UiState::new()),
            title: "Untitled".to_string(),
            dirty: false,
        });
        let index = self.tabs.len() - 1;
        self.switch_tab(index);
    }

    /// Opens `path` in a new tab (when the active tab already holds a
    /// project; an empty tab is filled in place) and makes it active.
    fn open_project_in_new_tab(&mut self, path: &Path) {
        self.snapshot_current_tab_meta();
        let backend = BackendHandle::new(Box::new(crate::backend::EditorBackend::new(
            editroom_editor::Editor::empty(),
        )));
        let title = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Untitled")
            .to_string();
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.wrapping_add(1).max(1);
        self.tabs.push(TabSlot {
            id,
            backend: Some(backend),
            ui: Some(UiState::new()),
            title,
            dirty: false,
        });
        let index = self.tabs.len() - 1;
        self.switch_tab(index);
        self.open_path_core(path);
    }

    /// The index of the tab slot with slot id `id`, if it is still open.
    fn tab_index_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|slot| slot.id == id)
    }

    /// Whether the tab at `index` has unsaved edits: the active tab's live
    /// backend is asked; an inactive tab's own backend is asked when it
    /// still holds one (falling back to the dirty flag recorded when left).
    fn tab_dirty(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|slot| {
            if index == self.active_tab {
                self.backend.with(|backend| backend.is_dirty())
            } else {
                match &slot.backend {
                    Some(handle) => handle.with(|backend| backend.is_dirty()),
                    None => slot.dirty,
                }
            }
        })
    }

    /// Removes the tab at `index` (the last tab stays: close the window to
    /// quit). Pauses and silences the tab; when it was the active tab the
    /// next (or previous) tab becomes active, carrying its own session and a
    /// cleaned view state. Returns false when nothing was removed.
    fn remove_tab_at(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() || self.tabs.len() <= 1 {
            return false;
        }
        if index == self.active_tab {
            // The tab being closed: settle pending edits, silence its
            // skimmer/scrub and pause it before it is dropped; cancel any
            // continuation armed on it.
            self.close_marker_panel_core();
            if self.ui.track_gain_edit.is_some() {
                self.commit_track_gain_edit_core();
            }
            if self.ui.text_focus == TextFocus::CaptionText {
                self.commit_caption_text_edit_core();
                self.ui.text_focus = TextFocus::None;
            }
            // A marker drag caught mid-way is rolled back (discardLive), so
            // closing the tab commits no half drag.
            self.backend.with(|backend| backend.discard_live_edit());
            self.clear_skim();
            suspend_backend(&self.backend);
            self.save_as_after.cancel();
            self.ui.unsaved.cancel();
            self.tabs.remove(index);
            let next = if index >= self.tabs.len() {
                self.tabs.len() - 1
            } else {
                index
            };
            let slot = &mut self.tabs[next];
            self.backend = slot
                .backend
                .take()
                .expect("an inactive tab always has a backend");
            self.ui = slot.ui.take().unwrap_or_default();
            self.active_tab = next;
            self.tab_generation = self.tab_generation.wrapping_add(1).max(1);
            // Defensive: never come back to a tab with a leftover player/scrub.
            suspend_backend(&self.backend);
            // Closing the active tab switches to another one: a folder-state
            // refresh point for the linked folders (same as `switch_tab`).
            self.backend
                .with(|backend| backend.invalidate_folder_status());
            self.drag = DragState::None;
            self.seen_backend_status = None;
            self.shown_lut_clip = None;
            clear_transient_ui(&mut self.ui);
            self.settings_stamp = None;
        } else {
            // An inactive tab: its own backend is paused and dropped; the
            // active session, drag and view state stay untouched.
            if let Some(slot) = self.tabs.get(index)
                && let Some(handle) = &slot.backend
            {
                suspend_backend(handle);
            }
            self.tabs.remove(index);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
        }
        // Closing the active tab dropped its pending prompt (and armed
        // continuation) above: answer a deferred external termination NO so
        // AppKit never waits on a dropped panel (the render safety net would
        // not run while the window is occluded).
        self.reconcile_external_termination();
        true
    }

    /// Announces a closed tab on the status line.
    fn toast_closed_tab(&mut self, removed_index: usize) {
        self.set_toast(crate::tf!(
            i18n::t_plural(
                Key::StatusClosedTabOne,
                Key::StatusClosedTabOther,
                self.tabs.len()
            ),
            removed_index + 1,
            self.tabs.len()
        ));
    }

    /// Closes the active tab (the last tab stays: close the window to quit).
    fn close_active_tab(&mut self) {
        if self.tabs.len() <= 1 {
            self.set_toast(i18n::t(Key::StatusLastTab));
            return;
        }
        let removed = self.active_tab;
        if self.remove_tab_at(removed) {
            self.toast_closed_tab(removed);
        }
    }

    /// Closes the tab with slot id `tab_id` without prompting (the caller
    /// has already resolved unsaved edits or knows the tab is clean).
    pub(crate) fn close_tab_by_id_core(&mut self, tab_id: u64) {
        let Some(index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        if self.tabs.len() <= 1 {
            self.set_toast(i18n::t(Key::StatusLastTab));
            return;
        }
        if self.remove_tab_at(index) {
            self.toast_closed_tab(index);
        }
    }

    /// Closes the tab with slot id `tab_id` (the tab's × button and the
    /// context menu's Close Tab): a clean tab closes at once; a dirty one
    /// switches to itself and raises the Save / Discard / Cancel panel.
    pub(crate) fn request_close_tab_core(&mut self, tab_id: u64) {
        let Some(index) = self.tab_index_by_id(tab_id) else {
            return;
        };
        if self.tabs.len() <= 1 {
            self.set_toast(i18n::t(Key::StatusLastTab));
            return;
        }
        self.close_popups_core();
        if self.tab_dirty(index) {
            if index != self.active_tab {
                self.switch_tab(index);
            }
            self.ui.dialog = None;
            self.set_text_focus_core(TextFocus::None);
            self.save_as_after.cancel();
            let _ = self
                .ui
                .unsaved
                .request(PendingAction::CloseTabId(tab_id), true);
            self.reconcile_external_termination();
        } else {
            self.close_tab_by_id_core(tab_id);
        }
    }

    /// `Close Other Tabs` (original `closeOthers(than:)`): closes every tab
    /// except `keep_id`. Dirty other tabs are prompted one at a time (switch
    /// to the dirty tab, Save / Discard / Cancel) before the rest close.
    pub(crate) fn request_close_others_core(&mut self, keep_id: u64) {
        if self.tab_index_by_id(keep_id).is_none() {
            return;
        }
        self.close_popups_core();
        self.plan_close_others_core(keep_id);
    }

    /// Continues a Close Other Tabs request after one tab was saved or
    /// discarded: prompts the next dirty other tab, or closes every other
    /// tab and activates the kept one.
    fn plan_close_others_core(&mut self, keep_id: u64) {
        let Some(keep_index) = self.tab_index_by_id(keep_id) else {
            return;
        };
        let dirty: Vec<usize> = (0..self.tabs.len())
            .filter(|&index| index != keep_index && self.tab_dirty(index))
            .collect();
        if let Some(&index) = dirty.first() {
            if index != self.active_tab {
                self.switch_tab(index);
            }
            self.ui.dialog = None;
            self.set_text_focus_core(TextFocus::None);
            self.save_as_after.cancel();
            let _ = self
                .ui
                .unsaved
                .request(PendingAction::CloseOthers(keep_id), true);
            self.reconcile_external_termination();
            return;
        }
        // Every other tab is clean: close them from the end, then activate
        // the tab that was kept.
        let mut index = self.tabs.len();
        while index > 0 {
            index -= 1;
            if self.tabs[index].id != keep_id {
                self.remove_tab_at(index);
            }
        }
        if let Some(keep_index) = self.tab_index_by_id(keep_id)
            && keep_index != self.active_tab
        {
            self.switch_tab(keep_index);
        }
    }

    fn cycle_export_option(&mut self, field: u8, delta: i32) {
        if field == 5 || field == 6 {
            // Crop-centre steppers: 0.05 a step, clamped so the crop window
            // stays inside the picture (the same limits the drag uses).
            let snapshot = self.backend.snapshot();
            let probe =
                self.ui
                    .export_opts
                    .to_request(PathBuf::new(), false, fcpxml_export_enabled());
            let (out_w, out_h) = probe.output_size(snapshot.project_width, snapshot.project_height);
            let (pa, oa) = (
                snapshot.project_width as f64 / snapshot.project_height.max(1) as f64,
                out_w as f64 / out_h.max(1) as f64,
            );
            let geometry = state::reframe_geometry(
                pa,
                oa,
                state::EXPORT_PREVIEW_W,
                state::EXPORT_PREVIEW_H,
                self.ui.export_opts.reframe,
            );
            let limits =
                state::reframe_limits(pa, oa, state::EXPORT_PREVIEW_W, state::EXPORT_PREVIEW_H);
            let step = f64::from(delta) * 0.05;
            let center = &mut self.ui.export_opts.reframe;
            if field == 5 {
                center.0 = (geometry.center.0 + step).clamp(limits.0, limits.1);
            } else {
                center.1 = (geometry.center.1 + step).clamp(limits.2, limits.3);
            }
            return;
        }
        let fcpxml_enabled = fcpxml_export_enabled();
        let cycle = |value: usize, len: usize, delta: i32| -> usize {
            ((value as i32 + delta).rem_euclid(len as i32)) as usize
        };
        let mut format_changed = false;
        {
            let opts = &mut self.ui.export_opts;
            opts.clamp_to_available_formats(fcpxml_enabled);
            match field {
                0 => {
                    // The Format menu: the video containers, then WAV Audio,
                    // then FCPXML Timeline when export.fcpxmlEnabled is on.
                    let count = if fcpxml_enabled { 6 } else { 5 };
                    let current = match opts.format {
                        1 => 4,
                        2 => 5,
                        _ => opts.container.min(3),
                    };
                    let next = cycle(current, count, delta);
                    if next < 4 {
                        opts.format = 0;
                        opts.container = next;
                    } else if next == 4 {
                        opts.format = 1;
                    } else {
                        opts.format = 2;
                    }
                    format_changed = true;
                }
                1 if opts.format == 0 => opts.select_shape(cycle(opts.shape, 4, delta)),
                2 if opts.format == 0 => {
                    const HEIGHTS: [Option<u32>; 6] = [
                        None,
                        Some(2160),
                        Some(1440),
                        Some(1080),
                        Some(720),
                        Some(480),
                    ];
                    let idx = HEIGHTS.iter().position(|h| *h == opts.height).unwrap_or(0);
                    opts.height = HEIGHTS[cycle(idx, HEIGHTS.len(), delta)];
                }
                3 if opts.format == 0 => opts.quality = cycle(opts.quality, 2, delta),
                4 if opts.format != 2 => opts.loudness = cycle(opts.loudness, 4, delta),
                _ => {}
            }
        }
        if format_changed {
            self.follow_export_extension_with(fcpxml_enabled);
        }
    }

    /// Keeps the export path's extension in step with the **effective**
    /// format (after the `export.fcpxmlEnabled` gate): the video container,
    /// `.wav` for WAV Audio or `.fcpxml` for FCPXML Timeline (the original's
    /// `settings.fileExtension` pinned after the name). Never leaves a
    /// `.fcpxml` path behind for a video export.
    fn follow_export_extension_with(&mut self, fcpxml_enabled: bool) {
        let extension = self.ui.export_opts.output_extension(fcpxml_enabled);
        self.ui.export_path = state::with_export_extension(&self.ui.export_path, extension);
    }

    pub(crate) fn apply_inspector_action(&mut self, action: InspectorAction) {
        let touches_lut = matches!(&action, InspectorAction::SetLut { .. })
            || matches!(&action, InspectorAction::Look(Some(look))
                if crate::actions::look_is_lut(look));
        let result = self
            .backend
            .with(|backend| backend.inspector_apply(&action));
        if touches_lut {
            self.ui.lut_error = result.as_ref().err().cloned();
            if result.is_ok() {
                match &action {
                    InspectorAction::SetLut { path: Some(path) } => {
                        self.ui.lut_path = path.trim().to_string();
                    }
                    InspectorAction::SetLut { path: None } => self.ui.lut_path.clear(),
                    InspectorAction::Look(Some(look)) if crate::actions::look_is_lut(look) => {
                        self.ui.lut_path = look.trim().to_string();
                    }
                    _ => {}
                }
            }
        }
        match result {
            Ok(message) => {
                self.set_toast(message);
                self.ui.slider_draft = None;
                self.ui.wheel_draft = None;
            }
            Err(error) => {
                eprintln!("editroom-app: inspector: {error}");
                self.set_toast(error);
                self.ui.slider_draft = None;
                self.ui.wheel_draft = None;
            }
        }
    }

    // ---- caption track (issue 35) ----------------------------------------

    /// The single picked caption block, if exactly one is picked and still
    /// exists (`InspectorView.swift:124–140`: the Caption text section only
    /// shows for one block).
    fn caption_single_block(
        &self,
        view: &WorkspaceView,
    ) -> Option<crate::view_model::CaptionBlockView> {
        if self.ui.caption_selection.len() != 1 {
            return None;
        }
        let id = &self.ui.caption_selection[0];
        view.captions.blocks.iter().find(|b| &b.id == id).cloned()
    }

    /// Picks captions on the caption track; the clips are let go (original
    /// `EditorModel.selectCaptions`, `EditorModel.swift:2459–2464`).
    pub(crate) fn select_captions_core(&mut self, ids: Vec<String>) {
        if !self.backend.with(|backend| backend.selection()).is_empty() {
            self.backend.with(|backend| backend.clear_selection());
        }
        self.ui.caption_selection = ids;
        self.ui.captions_focused = false;
    }

    /// Clicking elsewhere on the timeline lets go of captions (original
    /// `releaseCaptions`).
    pub(crate) fn release_captions_core(&mut self) {
        self.ui.caption_selection.clear();
        self.ui.captions_focused = false;
    }

    /// The caption track's header's click: the inspector shows the caption
    /// style; clips and picked captions are let go (original `focusCaptions`,
    /// `EditorModel.swift:2472–2477`).
    pub(crate) fn focus_captions_core(&mut self) {
        self.set_text_focus_core(TextFocus::None);
        if !self.backend.with(|backend| backend.selection()).is_empty() {
            self.backend.with(|backend| backend.clear_selection());
        }
        self.ui.caption_selection.clear();
        self.ui.captions_focused = true;
        self.ui.caption_edit_request = None;
    }

    /// Starts retyping the picked caption's words (`UiAction::Focus(CaptionText)`
    /// / the field's click): seeds the buffer from the block, seeks to the
    /// block's middle when the playhead is outside it (original
    /// `CaptionTextField.onChange(of: focused)`), and closes any earlier live
    /// caption edit so typing is one undo step.
    pub(crate) fn focus_caption_text_core(&mut self) {
        let view = self.backend.snapshot();
        let Some(block) = self.caption_single_block(&view) else {
            return;
        };
        if self.ui.text_focus == TextFocus::CaptionText
            && self.ui.caption_edit_block.as_deref() == Some(block.id.as_str())
        {
            return;
        }
        // Leaving another caption text field commits it (blur commits).
        if self.ui.text_focus == TextFocus::CaptionText {
            self.commit_caption_text_edit_core();
        }
        self.set_text_focus_core(TextFocus::CaptionText);
        let playhead = view.transport.position;
        if playhead < block.start || playhead >= block.end {
            self.backend
                .with(|backend| backend.seek((block.start + block.end) / 2.0));
        }
        self.backend.with(|backend| backend.end_live_edit());
        self.ui.caption_text.set_text(block.text.clone());
        self.ui.caption_edit_block = Some(block.id.clone());
        self.ui.caption_edit_request = None;
    }

    /// Mouse-down on the focused caption text field (issue 43): the press
    /// point (window coordinates) becomes a byte offset through the field's
    /// last painted bounds and the same wrap / visible-line geometry the
    /// inspector paints. A plain click places the cursor there (collapsing a
    /// selection); ⇧-click extends the selection from its anchor (or the old
    /// cursor). The press also arms a drag so pointer moves select.
    pub(crate) fn caption_text_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left || self.ui.script_mode {
            return;
        }
        let x = f32::from(event.position.x);
        let y = f32::from(event.position.y);
        let handled = if event.click_count == 1 {
            self.caption_text_down_core(x, y, event.modifiers.shift)
        } else {
            self.caption_text_down_click_core(x, y, event.modifiers.shift, event.click_count)
        };
        if handled {
            cx.notify();
        }
    }

    /// The unfocused caption text field's click (issue 44): a click focuses
    /// the field (seeding it from the picked block, as
    /// [`Workspace::focus_caption_text_core`] does) and puts the cursor at
    /// the clicked position — or selects the word / logical line on a
    /// double / triple click — through the same geometry the focused field
    /// uses. A keyboard-generated click (no pointer position) keeps the old
    /// focus-only behavior (cursor at the end). The edit and blur-commit
    /// semantics are unchanged: focusing only seeds the buffer, and a
    /// blur still commits what was typed as one undo step.
    pub(crate) fn on_caption_text_click(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        if self.ui.script_mode {
            // Scripted sessions never send mouse clicks; keep the old
            // focus action's effect if one is synthesized anyway.
            self.focus_caption_text_core();
            cx.notify();
            return;
        }
        let click_count = match event {
            ClickEvent::Mouse(mouse) => mouse.down.click_count,
            _ => 1,
        };
        let position = event
            .mouse_position()
            .map(|point| (f32::from(point.x), f32::from(point.y)));
        if self.caption_text_focus_click_core(position, click_count) {
            cx.notify();
        }
    }

    /// [`Workspace::on_caption_text_click`] without the GPUI types (tests).
    /// Returns true when the focus or the cursor/selection changed.
    ///
    /// The bounds come from the last paint of the **unfocused** field (this
    /// listener belongs to that element, even when a quick second click
    /// still lands on the old frame after the first click focused the
    /// field), so both the click placement and the word/line selection use
    /// the unfocused `.line_clamp(4)` geometry: its window always starts at
    /// the first display line. The focused field's cursor-following window
    /// would map row 0 to line `total - 4` after the buffer was seeded with
    /// the cursor at the end (review P1).
    pub(crate) fn caption_text_focus_click_core(
        &mut self,
        position: Option<(f32, f32)>,
        click_count: usize,
    ) -> bool {
        let already_focused =
            self.ui.text_focus == TextFocus::CaptionText && self.ui.caption_edit_block.is_some();
        if already_focused {
            // The click landed on the unfocused field painted before the
            // first click's focus frame (e.g. the second press of a quick
            // double-click): apply the word/line selection; a single click
            // is the focused field's own mouse-down handler.
            if click_count < 2 {
                return false;
            }
        } else {
            self.focus_caption_text_core();
            if self.ui.text_focus != TextFocus::CaptionText {
                return false;
            }
        }
        let Some((x, y)) = position else {
            return !already_focused;
        };
        let Some(bounds) = self
            .ui
            .caption_field_bounds
            .lock()
            .ok()
            .and_then(|bounds| bounds.get("caption-text-field").copied())
        else {
            return !already_focused;
        };
        if !point_in(bounds, px(x), px(y)) {
            // The recorded bounds are stale (the field moved/resized since
            // the last paint): do not select at a wrong offset (review
            // P2-2). The first click has already focused and seeded the
            // buffer; a single click leaves the cursor at its end.
            return !already_focused;
        }
        self.caption_text_select_at_core(bounds, x, y, false, click_count, true);
        true
    }

    /// The focused caption text field's click listener (review P2-3): the
    /// mouse-down handler already handles plain clicks, drags and
    /// double/triple-click word/line selection; this covers a quick
    /// double/triple click whose press hit the old unfocused frame but whose
    /// click landed on the newly focused hitbox (the old Focus action only
    /// early-returned there, losing the word selection). Uses the focused
    /// field's cursor-following window. A single click is a no-op; a missing
    /// seed still focuses like the old action.
    ///
    /// A click whose press/release moved farther than
    /// [`CAPTION_CLICK_DRAG_THRESHOLD`] is a drag, not a click: GPUI still
    /// fires the click listener when the element has no `on_drag` listener
    /// to take the pending press, so without this guard a double/triple
    /// click followed by a drag would re-select one word/line at the release
    /// point and collapse the dragged selection (review P2 regression).
    pub(crate) fn on_caption_text_focused_click(
        &mut self,
        event: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        let (click_count, moved) = match event {
            ClickEvent::Mouse(mouse) => {
                let dx = f32::from(mouse.up.position.x) - f32::from(mouse.down.position.x);
                let dy = f32::from(mouse.up.position.y) - f32::from(mouse.down.position.y);
                (
                    mouse.down.click_count,
                    dx * dx + dy * dy > CAPTION_CLICK_DRAG_THRESHOLD * CAPTION_CLICK_DRAG_THRESHOLD,
                )
            }
            _ => (1, false),
        };
        if moved {
            // The drag selection was applied by the move/up handlers; the
            // release click must not collapse it back to a word/line.
            return;
        }
        let position = event
            .mouse_position()
            .map(|point| (f32::from(point.x), f32::from(point.y)));
        if self.caption_text_focused_click_core(position, click_count) {
            cx.notify();
        }
    }

    /// [`Workspace::on_caption_text_focused_click`] without the GPUI types
    /// (tests). Returns true when the focus or selection changed.
    pub(crate) fn caption_text_focused_click_core(
        &mut self,
        position: Option<(f32, f32)>,
        click_count: usize,
    ) -> bool {
        if self.ui.text_focus != TextFocus::CaptionText || self.ui.caption_edit_block.is_none() {
            // Mirrors the old Focus action when the buffer was not seeded.
            self.focus_caption_text_core();
            return true;
        }
        if click_count < 2 {
            // A single click is the focused field's mouse-down handler.
            return false;
        }
        let Some((x, y)) = position else {
            return false;
        };
        let Some(bounds) = self
            .ui
            .caption_field_bounds
            .lock()
            .ok()
            .and_then(|bounds| bounds.get("caption-text-field").copied())
        else {
            return false;
        };
        if !point_in(bounds, px(x), px(y)) {
            return false;
        }
        self.caption_text_select_at_core(bounds, x, y, false, click_count, false);
        true
    }

    /// Places the caret/selection for a click at window point `(x, y)`
    /// inside the caption text field's `bounds`: a single click places the
    /// caret (with `extend` keeping the press/⇧ anchor), a double-click
    /// selects the word under the pointer's character cell, a triple-click
    /// selects the logical line. `from_top` chooses the geometry: `true`
    /// for the unfocused `.line_clamp(4)` box (first display lines only,
    /// see [`Workspace::caption_text_focus_click_core`]), `false` for the
    /// focused field's cursor-following visible window.
    fn caption_text_select_at_core(
        &mut self,
        bounds: Bounds<Pixels>,
        x: f32,
        y: f32,
        extend: bool,
        click_count: usize,
        from_top: bool,
    ) {
        let rel_x = x - f32::from(bounds.origin.x);
        let rel_y = y - f32::from(bounds.origin.y);
        let offset = if from_top {
            inspector::caption_text_hit_from_top(&self.ui.caption_text, rel_x, rel_y)
        } else {
            inspector::caption_text_hit(&self.ui.caption_text, rel_x, rel_y)
        };
        if click_count >= 3 {
            self.ui.caption_text.select_line_at(offset);
        } else if click_count == 2 {
            // Word selection starts from the character cell under the
            // pointer (not the nearest boundary) so either half of a letter
            // selects its word.
            let char_start = if from_top {
                inspector::caption_text_char_hit_from_top(&self.ui.caption_text, rel_x, rel_y)
            } else {
                inspector::caption_text_char_hit(&self.ui.caption_text, rel_x, rel_y)
            };
            match char_start {
                Some(char_start) => {
                    self.ui.caption_text.select_word_at(char_start);
                }
                None => self.ui.caption_text.place_cursor(offset, false),
            }
        } else {
            self.ui.caption_text.place_cursor(offset, extend);
        }
    }

    /// [`Workspace::caption_text_mouse_down`] without the GPUI types (also
    /// drives the tests). Returns true when the press hit the focused caption
    /// text field. A plain press places the cursor; a second press selects
    /// the word under the pointer and a third the logical line (issue 44).
    pub(crate) fn caption_text_down_core(&mut self, x: f32, y: f32, extend: bool) -> bool {
        self.caption_text_down_click_core(x, y, extend, 1)
    }

    fn caption_text_down_click_core(
        &mut self,
        x: f32,
        y: f32,
        extend: bool,
        click_count: usize,
    ) -> bool {
        if self.ui.text_focus != TextFocus::CaptionText {
            return false;
        }
        let Some(bounds) = self
            .ui
            .caption_field_bounds
            .lock()
            .ok()
            .and_then(|bounds| bounds.get("caption-text-field").copied())
        else {
            return false;
        };
        if !point_in(bounds, px(x), px(y)) {
            return false;
        }
        self.caption_text_select_at_core(bounds, x, y, extend, click_count, false);
        self.drag = DragState::CaptionText { pointer: (x, y) };
        true
    }

    /// One pointer move during a caption text selection drag: place the
    /// cursor at the offset under `(x, y)` while keeping the press / ⇧
    /// anchor, so the selection follows the pointer (the hit clamps to the
    /// field's first/last visible rows and line ends). Also remembers the
    /// pointer so [`Workspace::tick_caption_text_autoscroll`] can scroll the
    /// visible lines while it is held outside the field. Returns true when
    /// the cursor or selection moved.
    pub(crate) fn caption_text_drag_core(&mut self, x: f32, y: f32) -> bool {
        let DragState::CaptionText { pointer } = &mut self.drag else {
            return false;
        };
        *pointer = (x, y);
        let Some(bounds) = self
            .ui
            .caption_field_bounds
            .lock()
            .ok()
            .and_then(|bounds| bounds.get("caption-text-field").copied())
        else {
            return false;
        };
        let offset = self.caption_text_offset_at(&self.ui.caption_text, bounds, x, y);
        let before = (self.ui.caption_text.cursor, self.ui.caption_text.anchor);
        self.ui.caption_text.place_cursor(offset, true);
        (self.ui.caption_text.cursor, self.ui.caption_text.anchor) != before
    }

    /// Drag auto-scroll for the caption text field (issue 44), run from the
    /// 33 ms tick: while a selection drag holds the pointer above or below
    /// the field, move the caret one display line in that direction
    /// (keeping the drag anchor, so the selection grows) — the 1–4 line
    /// visible window follows the caret, scrolling the text. Returns true
    /// when the caret moved. Inactive outside a drag, when the field is not
    /// focused (review P2-1: a drag interrupted by a blur must not keep
    /// moving the caption buffer), inside the field's vertical extent, at
    /// the first/last line, and in script mode.
    pub(crate) fn tick_caption_text_autoscroll(&mut self) -> bool {
        if self.ui.script_mode || self.ui.text_focus != TextFocus::CaptionText {
            return false;
        }
        let (x, y) = match &self.drag {
            DragState::CaptionText { pointer } => *pointer,
            _ => return false,
        };
        let Some(bounds) = self
            .ui
            .caption_field_bounds
            .lock()
            .ok()
            .and_then(|bounds| bounds.get("caption-text-field").copied())
        else {
            return false;
        };
        let top = f32::from(bounds.origin.y);
        let bottom = top + f32::from(bounds.size.height);
        let direction = if y > bottom {
            1_isize
        } else if y < top {
            -1_isize
        } else {
            return false;
        };
        self.caption_text_scroll_line_core(bounds, x, direction)
    }

    /// One display-line step of [`Workspace::tick_caption_text_autoscroll`]:
    /// move the caret to the line `direction` away from the caret's line,
    /// at the nearest character boundary to the pointer's x, extending the
    /// selection. The caret never leaves the text (the new line must be in
    /// range), so the visible window cannot scroll past the first/last line.
    fn caption_text_scroll_line_core(
        &mut self,
        bounds: Bounds<Pixels>,
        x: f32,
        direction: isize,
    ) -> bool {
        let input = &self.ui.caption_text;
        let lines = text_input::wrapped_lines(
            &input.text,
            inspector::CAPTION_TEXT_WRAP_WIDTH,
            inspector::caption_char_width,
        );
        let Some(index) = text_input::line_index_at(&lines, input.cursor) else {
            return false;
        };
        let Some(target) = index
            .checked_add_signed(direction)
            .filter(|&target| target < lines.len())
        else {
            return false;
        };
        let text_x = x
            - f32::from(bounds.origin.x)
            - (inspector::CAPTION_TEXT_BORDER + inspector::CAPTION_TEXT_PAD_X);
        let offset = inspector::caption_text_offset_on_line(&input.text, lines[target], text_x);
        let before = (input.cursor, input.anchor);
        self.ui.caption_text.place_cursor(offset, true);
        (self.ui.caption_text.cursor, self.ui.caption_text.anchor) != before
    }

    /// The byte offset under window point `(x, y)` for the caption text
    /// field laid out at `bounds` (field-relative through
    /// `inspector::caption_text_hit`).
    fn caption_text_offset_at(
        &self,
        input: &text_input::TextInput,
        bounds: Bounds<Pixels>,
        x: f32,
        y: f32,
    ) -> usize {
        let rel_x = x - f32::from(bounds.origin.x);
        let rel_y = y - f32::from(bounds.origin.y);
        inspector::caption_text_hit(input, rel_x, rel_y)
    }

    /// A double-click on a caption block (or the script driver): pick it,
    /// move the playhead to its middle and ask the inspector's text field to
    /// take it (original `TimelineCanvas.swift:574–583`).
    pub(crate) fn request_caption_edit_core(&mut self, block_id: &str) {
        let view = self.backend.snapshot();
        let Some(block) = view
            .captions
            .blocks
            .iter()
            .find(|b| b.id == block_id)
            .cloned()
        else {
            return;
        };
        self.select_captions_core(vec![block_id.to_string()]);
        self.backend
            .with(|backend| backend.seek((block.start + block.end) / 2.0));
        self.ui.caption_edit_request = Some(block_id.to_string());
    }

    /// The inspector takes a pending edit request when its Caption text field
    /// shows that block (original `CaptionTextField.takeRequest`): focus the
    /// field, seed it and move the playhead onto the caption if it is
    /// elsewhere. A request for a block that is gone is dropped.
    pub(crate) fn take_caption_edit_request_core(&mut self) {
        let Some(id) = self.ui.caption_edit_request.clone() else {
            return;
        };
        let view = self.backend.snapshot();
        let Some(block) = view.captions.blocks.iter().find(|b| b.id == id).cloned() else {
            self.ui.caption_edit_request = None;
            return;
        };
        if self.caption_single_block(&view).map(|b| b.id) != Some(id.clone()) {
            // The field only exists for a single picked caption; keep the
            // request until that caption is the one picked.
            return;
        }
        self.ui.caption_edit_request = None;
        if self.ui.text_focus == TextFocus::CaptionText
            && self.ui.caption_edit_block.as_deref() == Some(id.as_str())
        {
            return;
        }
        if self.ui.text_focus == TextFocus::CaptionText {
            self.commit_caption_text_edit_core();
        }
        self.set_text_focus_core(TextFocus::CaptionText);
        let playhead = view.transport.position;
        if playhead < block.start || playhead >= block.end {
            self.backend
                .with(|backend| backend.seek((block.start + block.end) / 2.0));
        }
        self.backend.with(|backend| backend.end_live_edit());
        self.ui.caption_text.set_text(block.text.clone());
        self.ui.caption_edit_block = Some(id);
    }

    /// One keystroke in the caption text field: the words show at once
    /// (original `EditorModel.typeCaptionText`, `EditorModel.swift:2491–2496`).
    /// Empty text waits for more typing rather than removing the caption.
    fn caption_text_typed_core(&mut self) {
        if self.ui.text_focus != TextFocus::CaptionText {
            return;
        }
        let Some(id) = self.ui.caption_edit_block.clone() else {
            return;
        };
        let text = self.ui.caption_text.text.clone();
        if text.trim().is_empty() {
            return;
        }
        if let Err(error) = self
            .backend
            .with(|backend| backend.set_caption_text(&id, &text))
        {
            eprintln!("editroom-app: caption text failed: {error}");
            self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
        }
    }

    /// Ends typing in the caption text field (Enter or blur): what was typed
    /// is one undo step; emptied, the caption's words are left out (original
    /// `CaptionTextField.commit`: `discardLive()` then `setCaptionText(b, "")`).
    pub(crate) fn commit_caption_text_edit_core(&mut self) {
        let Some(id) = self.ui.caption_edit_block.take() else {
            return;
        };
        let text = self.ui.caption_text.text.clone();
        self.ui.caption_text.set_text("");
        if text.trim().is_empty() {
            self.backend.with(|backend| backend.discard_live_edit());
            match self
                .backend
                .with(|backend| backend.set_caption_text(&id, ""))
            {
                Ok(()) => {
                    self.backend.with(|backend| backend.end_live_edit());
                    self.clear_toast_after_edit();
                }
                Err(error) => {
                    eprintln!("editroom-app: caption text commit failed: {error}");
                    self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
                }
            }
        } else {
            self.backend.with(|backend| backend.end_live_edit());
        }
    }

    /// Esc in the caption text field: the live typing is rolled back and the
    /// block's original words return (original `onExitCommand`).
    pub(crate) fn cancel_caption_text_edit_core(&mut self) {
        if self.ui.caption_edit_block.take().is_some() {
            self.backend.with(|backend| backend.discard_live_edit());
        }
        let view = self.backend.snapshot();
        self.ui.caption_text.set_text(
            self.caption_single_block(&view)
                .map(|b| b.text)
                .unwrap_or_default(),
        );
        self.set_text_focus_core(TextFocus::None);
    }

    /// Leaves the picked captions' words out (`EditorModel.deleteSelectedCaptions`,
    /// `EditorModel.swift:2480–2485`): every picked block's text is emptied in
    /// one undo step (one live caption session).
    pub(crate) fn delete_selected_captions_core(&mut self) {
        if self.ui.caption_selection.is_empty() {
            return;
        }
        let view = self.backend.snapshot();
        let ids: Vec<String> = view
            .captions
            .blocks
            .iter()
            .filter(|b| self.ui.caption_selection.contains(&b.id))
            .map(|b| b.id.clone())
            .collect();
        if ids.is_empty() {
            self.ui.caption_selection.clear();
            return;
        }
        // An open text edit shares the live caption session: commit it
        // first so the delete is a step of its own (original `mutate`
        // commits the live edit).
        self.commit_caption_text_edit_if_focused();
        self.backend.with(|backend| backend.end_live_edit());
        let mut failed: Option<String> = None;
        for id in &ids {
            if let Err(error) = self
                .backend
                .with(|backend| backend.set_caption_text(id, ""))
            {
                eprintln!("editroom-app: delete caption failed: {error}");
                failed = Some(error);
                break;
            }
        }
        self.backend.with(|backend| backend.end_live_edit());
        self.ui.caption_selection.clear();
        match failed {
            Some(error) => {
                self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
            }
            None => self.clear_toast_after_edit(),
        }
    }

    /// The style a caption slider's `ratio` asks for, computed against the
    /// current snapshot style (the drag's draft value 0…1 -> change).
    fn caption_slider_style(
        &self,
        action: crate::actions::CaptionSlider,
        ratio: f64,
    ) -> Option<(editroom_project::CaptionStyle, CaptionStyleChange)> {
        let view = self.backend.snapshot();
        if !view.captions.present {
            return None;
        }
        let change = inspector::caption_slider_change(
            action,
            ratio.clamp(0.0, 1.0),
            &view.captions.style,
            f64::from(view.project_width),
            f64::from(view.project_height),
        );
        let mut style = view.captions.style.clone();
        crate::actions::apply_caption_style_change(&mut style, &change);
        Some((style, change))
    }

    /// Writes the slider's draft style through the backend's live caption
    /// session (no undo step is recorded until the release). Errors are
    /// reported once per failed write, like every other caption edit.
    fn caption_slider_write_live(&mut self, style: editroom_project::CaptionStyle) {
        if let Err(error) = self
            .backend
            .with(|backend| backend.set_caption_style(style))
        {
            eprintln!("editroom-app: caption style failed: {error}");
            self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
        } else {
            self.clear_toast_after_edit();
        }
    }

    /// A caption slider drag starts: any open caption text edit is committed
    /// first (so the words and the style never share a step), the previous
    /// live session closes, and the draft value is applied live so the
    /// preview follows the knob immediately.
    pub(crate) fn caption_slider_start_core(
        &mut self,
        action: crate::actions::CaptionSlider,
        ratio: f64,
    ) {
        self.commit_caption_text_edit_if_focused();
        self.backend.with(|backend| backend.end_live_edit());
        self.caption_slider_move_core(action, ratio);
    }

    /// One drag move: apply the draft style live (the editor coalesces it
    /// into the open `"caption"` live session; no `end_live_edit`, so no
    /// per-frame undo step).
    pub(crate) fn caption_slider_move_core(
        &mut self,
        action: crate::actions::CaptionSlider,
        ratio: f64,
    ) {
        let Some((style, _)) = self.caption_slider_style(action, ratio) else {
            return;
        };
        self.caption_slider_write_live(style);
    }

    /// The drag releases: apply the final ratio and close the live session
    /// so the whole drag is one undo step (original `onEditing` →
    /// `commitLive`). A press released at the same value records no step.
    pub(crate) fn caption_slider_release_core(
        &mut self,
        action: crate::actions::CaptionSlider,
        ratio: f64,
    ) {
        if let Some((style, _)) = self.caption_slider_style(action, ratio) {
            let result = self
                .backend
                .with(|backend| backend.set_caption_style(style));
            self.backend.with(|backend| backend.end_live_edit());
            match result {
                Ok(()) => self.clear_toast_after_edit(),
                Err(error) => {
                    eprintln!("editroom-app: caption style failed: {error}");
                    self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
                }
            }
        } else {
            self.backend.with(|backend| backend.end_live_edit());
        }
    }

    /// The C1 eye / menu: shows or hides the caption track (one undo step).
    pub(crate) fn caption_hidden_core(&mut self, hidden: bool) {
        self.commit_caption_text_edit_if_focused();
        match self
            .backend
            .with(|backend| backend.set_captions_hidden(hidden))
        {
            Ok(()) => self.clear_toast_after_edit(),
            Err(error) => {
                eprintln!("editroom-app: caption hide failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
            }
        }
    }

    /// Delete Caption Track (the C1 header's menu): removes the track, every
    /// clip's captions and every word fix in one undo step (original
    /// `EditorModel.removeCaptionTrack`), and lets go of the caption UI state.
    pub(crate) fn remove_caption_track_core(&mut self) {
        self.commit_caption_text_edit_if_focused();
        match self.backend.with(|backend| backend.remove_caption_track()) {
            Ok(()) => {
                self.ui.caption_selection.clear();
                self.ui.captions_focused = false;
                self.ui.caption_edit_request = None;
                self.ui.caption_edit_block = None;
                self.ui.caption_text.set_text("");
                self.clear_toast_after_edit();
            }
            Err(error) => {
                eprintln!("editroom-app: remove caption track failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
            }
        }
    }

    /// Blur-commits an open caption text edit before any unrelated caption
    /// edit (a style control, Reset, hide/show, Delete, Apply): the text
    /// typing and the other edit share the editor's live `"caption"` session,
    /// so committing the typing first makes them two undo steps and stops an
    /// Esc afterwards from discarding only the text while the style change
    /// stays (or vice versa).
    fn commit_caption_text_edit_if_focused(&mut self) {
        if self.ui.text_focus == TextFocus::CaptionText {
            self.commit_caption_text_edit_core();
            self.ui.text_focus = TextFocus::None;
        }
    }

    /// Applies one discrete caption style change to the snapshot's style
    /// through `Backend::set_caption_style` and closes the live session so
    /// the edit is an undo step of its own. Caption slider drags are the
    /// exception: they preview live through the backend's live caption
    /// session and commit once on release (`caption_slider_start_core` /
    /// `caption_slider_move_core` / `caption_slider_release_core`), closer
    /// to the original's live `onEditing` → `commitLive`. An open caption
    /// text edit is committed first so the words and the style never merge
    /// into one undo step.
    pub(crate) fn apply_caption_style_change_core(&mut self, change: CaptionStyleChange) {
        self.commit_caption_text_edit_if_focused();
        let view = self.backend.snapshot();
        if !view.captions.present {
            return;
        }
        let mut style = view.captions.style.clone();
        crate::actions::apply_caption_style_change(&mut style, &change);
        let result = self
            .backend
            .with(|backend| backend.set_caption_style(style));
        self.backend.with(|backend| backend.end_live_edit());
        match result {
            Ok(()) => self.clear_toast_after_edit(),
            Err(error) => {
                eprintln!("editroom-app: caption style failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
            }
        }
    }

    /// Style › Reset: `Backend::reset_caption_style` (the original
    /// `plainStyle`: the default look, keeping shadow/x/y; one undo step).
    pub(crate) fn caption_reset_style_core(&mut self) {
        self.commit_caption_text_edit_if_focused();
        match self.backend.with(|backend| backend.reset_caption_style()) {
            Ok(()) => self.clear_toast_after_edit(),
            Err(error) => {
                eprintln!("editroom-app: caption style reset failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
            }
        }
    }

    /// Opens the caption font picker popover with the platform's font
    /// families (original `FontPicker`: System first, then the families),
    /// resets its search and scroll and puts the keyboard in the search
    /// field.
    pub(crate) fn open_caption_font_picker_core(&mut self, fonts: Vec<String>) {
        if self.popups_blocked_by_modal() {
            return;
        }
        self.close_popups_core();
        self.close_marker_panel_core();
        self.ui.caption_fonts = fonts;
        self.ui.caption_font_query.clear();
        self.ui.caption_font_scroll = 0.0;
        self.ui.caption_font_picker_open = true;
        self.set_text_focus_core(TextFocus::CaptionFontSearch);
    }

    /// Closes the caption font picker popover (a pick, Esc, or a click
    /// outside it) and drops its search field's focus.
    pub(crate) fn close_caption_font_picker_core(&mut self) {
        self.ui.caption_font_picker_open = false;
        self.ui.caption_font_query.clear();
        self.ui.caption_font_scroll = 0.0;
        if let Ok(mut bounds) = self.ui.caption_font_picker_bounds.lock() {
            *bounds = None;
        }
        if self.ui.text_focus == TextFocus::CaptionFontSearch {
            self.ui.text_focus = TextFocus::None;
        }
    }

    /// Picks a font family in the picker (original `FontPicker.onPick`):
    /// "" / "System" goes back to the heavy system font (`font_name = None`);
    /// any other name is the family, even when the platform does not list
    /// it (the unknown name stays shown on the button). One undo step; the
    /// popover closes.
    pub(crate) fn caption_pick_font_core(&mut self, family: &str) {
        let name = family.trim();
        let change =
            CaptionStyleChange::Font(if name.is_empty() || name.eq_ignore_ascii_case("system") {
                None
            } else {
                Some(name.to_string())
            });
        self.apply_caption_style_change_core(change);
        self.close_caption_font_picker_core();
    }

    /// Whether a caption colour row's swatch is inert because the part it
    /// colours is off (`InspectorView.swift`'s dimmed well): Word highlight
    /// and Outline are only pickable while their eye is on.
    pub(crate) fn caption_color_target_dim(&self, target: CaptionColorTarget) -> bool {
        let style = self.backend.snapshot().captions.style;
        match target {
            CaptionColorTarget::Highlight => !style.highlight,
            CaptionColorTarget::Outline => !style.outline,
            CaptionColorTarget::Text | CaptionColorTarget::Shadow => false,
        }
    }

    /// Opens or closes a caption colour row's palette popover. Opening takes
    /// the foreground (like the other popovers): menus, the marker panel and
    /// the font picker close first; a dimmed target cannot open.
    pub(crate) fn toggle_caption_color_picker_core(&mut self, target: CaptionColorTarget) {
        if self.ui.caption_color_picker == Some(target) {
            self.close_caption_color_picker_core();
            return;
        }
        if self.popups_blocked_by_modal() || self.caption_color_target_dim(target) {
            return;
        }
        self.close_popups_core();
        self.close_marker_panel_core();
        self.ui.caption_color_picker = Some(target);
    }

    /// Closes the caption colour palette popover.
    pub(crate) fn close_caption_color_picker_core(&mut self) {
        self.ui.caption_color_picker = None;
        if let Ok(mut bounds) = self.ui.caption_color_picker_bounds.lock() {
            *bounds = None;
        }
    }

    /// Picks a palette swatch for `target` (the open palette's row click):
    /// applies the colour as one undo step (original `ColorPicker` onChange
    /// with `settles: true`) and closes the palette.
    pub(crate) fn caption_pick_swatch_core(&mut self, target: CaptionColorTarget, index: usize) {
        if self.ui.caption_color_picker != Some(target) {
            return;
        }
        let Some((color, _)) = crate::actions::caption_palette_color(index) else {
            return;
        };
        let change = caption_color_change(target, color);
        self.apply_caption_style_change_core(change);
        self.close_caption_color_picker_core();
    }

    /// The caption block menu's Edit Caption (original context menu): pick
    /// the block, move the playhead to its middle and focus the inspector's
    /// text field.
    pub(crate) fn caption_edit_block_core(&mut self, block_id: &str) {
        self.request_caption_edit_core(block_id);
        self.take_caption_edit_request_core();
    }

    /// The caption block menu's Remove Captions from Clip (original
    /// `EditorModel.removeCaptions(from: [b.clipID])`): takes captions off
    /// the block's clip (and what is linked to it), one undo step. The
    /// caption track goes when no captioned clip is left; the caption UI
    /// state is cleared to match.
    pub(crate) fn remove_captions_from_clip_core(&mut self, clip_view_id: u64) {
        self.commit_caption_text_edit_if_focused();
        match self
            .backend
            .with(|backend| backend.remove_captions_from_clip(clip_view_id))
        {
            Ok(_) => {
                let view = self.backend.snapshot();
                self.sync_caption_state_from_snapshot(&view);
                self.clear_toast_after_edit();
            }
            Err(error) => {
                eprintln!("editroom-app: remove captions from clip failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionEditFailed), error));
            }
        }
    }

    /// Seeds the caption colour hex field from the track style and focuses
    /// it (`Text` / `Word highlight` / `Outline` / shadow `Color`).
    pub(crate) fn caption_focus_color_core(&mut self, target: CaptionColorTarget) {
        if self.ui.text_focus == TextFocus::CaptionColor && self.ui.caption_color_target == target {
            // A click inside the already focused field keeps the draft.
            return;
        }
        let style = self.backend.snapshot().captions.style;
        let color = match target {
            CaptionColorTarget::Text => style.text_color,
            CaptionColorTarget::Highlight => style.highlight_color,
            CaptionColorTarget::Outline => style.outline_color,
            CaptionColorTarget::Shadow => style
                .shadow
                .map(|shadow| shadow.color)
                .unwrap_or(editroom_project::Rgba::BLACK),
        };
        self.ui.caption_color_target = target;
        self.ui.caption_color =
            crate::inspector::color_to_hex((color.r, color.g, color.b, color.a));
        self.set_text_focus_core(TextFocus::CaptionColor);
    }

    /// Applies the caption colour hex field's draft to `target` (the field
    /// the user is editing, carried by Enter or the row's Apply button). Only
    /// the focused field for that same target is applied: clicking another
    /// row's Apply (or an Apply without focus) is a no-op instead of writing
    /// the wrong colour field or an empty buffer. An invalid hex string is
    /// reported and leaves the style alone.
    pub(crate) fn caption_color_apply_core(&mut self, target: CaptionColorTarget) {
        if self.ui.text_focus != TextFocus::CaptionColor || self.ui.caption_color_target != target {
            return;
        }
        let text = self.ui.caption_color.trim().to_string();
        let Some((r, g, b, a)) = crate::inspector::parse_hex_color(&text) else {
            eprintln!("editroom-app: invalid caption colour {text:?}");
            self.set_toast(crate::tf!(i18n::t(Key::StatusCaptionColorInvalid), text));
            return;
        };
        let color = editroom_project::Rgba { r, g, b, a };
        let change = caption_color_change(target, color);
        self.apply_caption_style_change_core(change);
    }

    /// Keeps the caption view state in step with the document (original
    /// `EditorModel.didChange`, `EditorModel.swift:1083–1089` plus the
    /// `selection` observer's release of captions): picked captions that
    /// disappeared are dropped, picking clips clears captions, and a caption
    /// track that went away closes the caption fields.
    pub(crate) fn sync_caption_state_from_snapshot(&mut self, view: &WorkspaceView) {
        if !view.captions.present {
            self.ui.caption_selection.clear();
            self.ui.captions_focused = false;
            self.ui.caption_edit_request = None;
            self.ui.caption_edit_block = None;
            if matches!(
                self.ui.text_focus,
                TextFocus::CaptionText | TextFocus::CaptionFontSearch | TextFocus::CaptionColor
            ) {
                self.ui.text_focus = TextFocus::None;
            }
            self.close_caption_font_picker_core();
            self.close_caption_color_picker_core();
            return;
        }
        let clip_selected = view.timeline.clips.iter().any(|clip| clip.selected);
        if clip_selected && (self.ui.captions_focused || !self.ui.caption_selection.is_empty()) {
            self.ui.caption_selection.clear();
            self.ui.captions_focused = false;
        }
        let ids: std::collections::HashSet<&str> =
            view.captions.blocks.iter().map(|b| b.id.as_str()).collect();
        self.ui
            .caption_selection
            .retain(|id| ids.contains(id.as_str()));
        if let Some(request) = &self.ui.caption_edit_request
            && !ids.contains(request.as_str())
        {
            self.ui.caption_edit_request = None;
        }
        if let Some(editing) = self.ui.caption_edit_block.clone()
            && !ids.contains(editing.as_str())
        {
            // The caption vanished (undo, a delete, a fix): drop the edit
            // without touching the document.
            self.ui.caption_edit_block = None;
            self.ui.caption_text.set_text("");
            if self.ui.text_focus == TextFocus::CaptionText {
                self.ui.text_focus = TextFocus::None;
            }
        }
    }

    pub(crate) fn run_command(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_command_core(id, Some(window));
        cx.notify();
    }

    /// Runs one command of the shared table: enabled gate, run, outcome
    /// (playhead / shell request / tab), with errors on the status line.
    pub(crate) fn run_command_core(&mut self, id: &'static str, window: Option<&mut Window>) {
        let snapshot = self.backend.snapshot();
        let context = CommandContext {
            playhead: snapshot.transport.position,
            selection: self.backend.with(|backend| backend.selection()),
            pointer: self.ui.pointer,
        };
        // Delete with picked captions (and no picked clips) removes those
        // captions' words (original `EditorModel.deleteSelection`,
        // `EditorModel.swift:2154–2155`).
        if id == "delete" && context.selection.is_empty() && !self.ui.caption_selection.is_empty() {
            self.clear_skim();
            self.delete_selected_captions_core();
            return;
        }
        if !self
            .backend
            .with(|backend| backend.command_enabled(id, &context))
        {
            let removing = self
                .backend
                .with(|backend| backend.captions_removing(&context));
            let title = i18n::command_title(i18n::current(), id, removing);
            self.set_toast(crate::tf!(i18n::t(Key::StatusCommandUnavailable), title));
            return;
        }
        // Ripple trim preview: highlight the stretch Q/W is about to remove.
        if matches!(id, "rippleTrimStart" | "rippleTrimEnd") {
            let head = id == "rippleTrimStart";
            self.ui.ripple_preview = self
                .backend
                .with(|backend| backend.ripple_range(context.playhead, head));
        } else {
            self.ui.ripple_preview = None;
        }
        let result = self
            .backend
            .with(|backend| backend.run_command(id, &context));
        match result {
            Ok(outcome) => {
                if let Some(at) = outcome.playhead {
                    self.backend.with(|backend| backend.seek(at));
                }
                if let Some(request) = outcome.shell {
                    self.handle_shell_core(request, &snapshot, window);
                }
                if let Some(step) = outcome.tab {
                    let len = self.tabs.len();
                    if len <= 1 {
                        let which = match step {
                            TabStep::Previous => {
                                i18n::command_title(i18n::current(), "previousTab", false)
                            }
                            TabStep::Next => i18n::command_title(i18n::current(), "nextTab", false),
                        };
                        self.set_toast(crate::tf!(i18n::t(Key::StatusOnlyOneTab), which));
                    } else {
                        let next = match step {
                            TabStep::Previous => (self.active_tab + len - 1) % len,
                            TabStep::Next => (self.active_tab + 1) % len,
                        };
                        self.switch_tab(next);
                        self.set_toast(crate::tf!(
                            i18n::t(Key::StatusTabOf),
                            self.active_tab + 1,
                            self.tabs.len()
                        ));
                    }
                }
                if outcome.shell.is_none() && outcome.tab.is_none() && outcome.playhead.is_none() {
                    // A pure edit: clear stale error toasts. The structured
                    // `status_hold` (sticky trim) replaces the old English
                    // prefix check, which broke once the toast was localized.
                    if self.ui.status.is_some() && !self.ui.status_hold {
                        self.clear_toast();
                    }
                }
            }
            Err(error) => {
                eprintln!("editroom-app: command {id} failed: {error}");
                self.set_toast(error);
            }
        }
        // Undo/redo or Clear All Markers can remove or rename the marker the
        // panel is showing: keep the panel in step with the document.
        if self.ui.editing_marker.is_some() {
            let snapshot = self.backend.snapshot();
            self.sync_marker_panel_from_snapshot(&snapshot);
        }
    }

    fn handle_shell_core(
        &mut self,
        request: ShellRequest,
        snapshot: &WorkspaceView,
        window: Option<&mut Window>,
    ) {
        match request {
            ShellRequest::NewProject => {
                self.request_action_core(PendingAction::NewProject);
            }
            ShellRequest::OpenProject => {
                self.close_popups_core();
                self.ui.dialog = Some(DialogState {
                    kind: DialogKind::Open,
                    text: String::new(),
                });
                self.set_text_focus_core(TextFocus::DialogPath);
            }
            ShellRequest::SaveAs => {
                // A fresh, ordinary Save As starts without a pending action.
                self.close_popups_core();
                self.save_as_after.cancel();
                self.reconcile_external_termination();
                let text = self
                    .backend
                    .with(|backend| backend.project_path())
                    .map(|path| path.display().to_string())
                    .unwrap_or_default();
                self.ui.dialog = Some(DialogState {
                    kind: DialogKind::SaveAs,
                    text,
                });
                self.set_text_focus_core(TextFocus::DialogPath);
            }
            ShellRequest::ImportMedia => {
                self.close_popups_core();
                self.ui.dialog = Some(DialogState {
                    kind: DialogKind::Import,
                    text: String::new(),
                });
                self.set_text_focus_core(TextFocus::DialogPath);
            }
            ShellRequest::ShowExport => self.open_export_panel(),
            ShellRequest::CloseTab => {
                self.request_action_core(PendingAction::CloseTab);
            }
            ShellRequest::TogglePlay => {
                self.backend.with(|backend| backend.toggle_play());
            }
            ShellRequest::ToggleLoop => {
                self.backend.with(|backend| backend.toggle_loop());
            }
            ShellRequest::ToggleFullScreenViewer => match window {
                Some(window) => window.toggle_fullscreen(),
                None => self.set_toast(i18n::t(Key::StatusFullscreenNeedsWindow)),
            },
            ShellRequest::SelectTool => {
                self.ui.tool = Tool::Select;
            }
            ShellRequest::CutTool => {
                self.ui.tool = Tool::Cut;
            }
            ShellRequest::ToggleSnapping => {
                self.toggle_setting_bool(
                    editroom_settings::keys::app::SNAPPING,
                    i18n::t(Key::CommandSnapping),
                );
            }
            ShellRequest::ToggleStickyEdges => {
                self.ui.sticky = !self.ui.sticky;
                self.set_toast(i18n::t(if self.ui.sticky {
                    Key::StatusStickyOn
                } else {
                    Key::StatusStickyOff
                }));
            }
            ShellRequest::ToggleSkimming => {
                self.toggle_setting_bool(
                    editroom_settings::keys::app::SKIMMING,
                    i18n::t(Key::CommandSkimming),
                );
            }
            ShellRequest::ToggleAudioScrubbing => {
                self.toggle_setting_bool(
                    editroom_settings::keys::app::AUDIO_SCRUBBING,
                    i18n::t(Key::CommandAudioScrubbing),
                );
            }
            ShellRequest::ToggleFilmstrips => {
                self.toggle_setting_bool(
                    editroom_settings::keys::app::FILMSTRIPS,
                    i18n::t(Key::CommandThumbnails),
                );
            }
            ShellRequest::ZoomIn | ShellRequest::ZoomOut | ShellRequest::ZoomToFit => {
                self.zoom_request(request, snapshot.transport.position);
            }
            ShellRequest::RevealInMedia(asset) => {
                if self.backend.with(|backend| backend.reveal_asset(asset)) {
                    self.set_toast(i18n::t(Key::StatusRevealed));
                } else {
                    self.set_toast(i18n::t(Key::StatusLibraryItemMissing));
                }
            }
            ShellRequest::CutToBeat => {
                let message = match self.backend.with(|backend| backend.cut_to_beats()) {
                    Ok(message) => message,
                    Err(error) => error,
                };
                self.set_toast(message);
            }
            ShellRequest::EditMarker(id) => {
                // Add Marker on an existing marker: open its panel
                // (original `addMarker` sets `editingMarker = here.id`).
                self.open_marker_panel_core(id);
            }
        }
    }

    /// Zoom around the playhead: the time under the playhead stays at the
    /// same screen position while the view zooms in/out (and the scroll
    /// clamps so the timeline never scrolls past its start).
    fn zoom_request(&mut self, request: ShellRequest, playhead: f64) {
        let lane_width = self
            .ui
            .lane_bounds
            .lock()
            .ok()
            .and_then(|b| b.map(|b| f32::from(b.size.width)))
            .unwrap_or(960.0)
            .max(1.0);
        let snapshot_duration = self
            .backend
            .with(|backend| backend.timeline())
            .map(|t| t.duration)
            .unwrap_or(1.0)
            .max(0.1);
        let before_visible = self.ui.zoom_seconds.unwrap_or(snapshot_duration).max(0.1);
        let pps_before = self.ui.pps(lane_width, snapshot_duration);
        let screen_x = (playhead - self.ui.scroll_x_seconds) * pps_before;
        let after_visible = match request {
            ShellRequest::ZoomIn => (before_visible / 1.4).max(0.25),
            ShellRequest::ZoomOut => (before_visible * 1.4)
                .min(snapshot_duration * 4.0)
                .max(0.25),
            _ => {
                self.ui.zoom_seconds = None;
                self.ui.scroll_x_seconds = 0.0;
                self.clear_hover_gain();
                return;
            }
        };
        self.ui.zoom_seconds = Some(after_visible);
        let pps_after = self.ui.pps(lane_width, snapshot_duration);
        if pps_after > 0.0 {
            let max_scroll = (snapshot_duration - after_visible).max(0.0);
            self.ui.scroll_x_seconds = (playhead - screen_x / pps_after).clamp(0.0, max_scroll);
        }
        self.clear_hover_gain();
    }

    fn open_export_panel(&mut self) {
        self.ui.export_open = true;
        // The export sheet takes the foreground; close a side panel, the
        // marker panel and any popup menu so they cannot cover the sheet or
        // keep the keyboard.
        self.ui.panel = Panel::None;
        self.close_popups_core();
        self.close_marker_panel_core();
        if self.ui.text_focus == TextFocus::MagicPrompt {
            self.set_text_focus_core(TextFocus::None);
        }
        // FCPXML is only offered while export.fcpxmlEnabled is on (the
        // original ExportSheet's setUp falls back to MP4). The setting is
        // read hot: an external edit applies on the next open/render.
        let fcpxml_enabled = fcpxml_export_enabled();
        self.ui
            .export_opts
            .clamp_to_available_formats(fcpxml_enabled);
        if self.ui.export_path.trim().is_empty() {
            let path = self
                .backend
                .with(|backend| backend.default_export_path())
                .unwrap_or_else(|| cli::default_export_path(None, "Untitled"));
            self.ui.export_path = path.display().to_string();
        }
        self.follow_export_extension_with(fcpxml_enabled);
        // `--export-vertical` is the original's flag: the sheet opens on the
        // vertical shape with its crop centred at (0.3, 0.5)
        // (ExportSheet.swift:366). `--export-reframe X,Y` (our extension) then
        // names the centre explicitly.
        if self.ui.export_vertical {
            self.ui.export_opts.select_shape(1);
            self.ui.export_opts.reframe = (0.3, 0.5);
        }
        if let Some((x, y)) = self.ui.export_reframe {
            let x = if x.is_finite() {
                x.clamp(0.0, 1.0)
            } else {
                0.5
            };
            let y = if y.is_finite() {
                y.clamp(0.0, 1.0)
            } else {
                0.5
            };
            self.ui.export_opts.reframe = (x, y);
        }
        self.set_text_focus_core(TextFocus::ExportPath);
    }

    fn start_export_from_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.start_export_from_panel_core();
        cx.notify();
    }

    fn start_export_from_panel_core(&mut self) {
        let fcpxml_enabled = fcpxml_export_enabled();
        self.start_export_from_panel_core_with(fcpxml_enabled);
    }

    /// The export-sheet Start path with the `export.fcpxmlEnabled` value
    /// supplied. Clamps the format first so a switch turned off while FCPXML
    /// was selected falls back to video *and* rewrites the path extension
    /// before the overwrite check and the request are built.
    fn start_export_from_panel_core_with(&mut self, fcpxml_enabled: bool) {
        self.ui
            .export_opts
            .clamp_to_available_formats(fcpxml_enabled);
        self.follow_export_extension_with(fcpxml_enabled);
        let raw = self.ui.export_path.trim().trim_matches('"').to_string();
        if raw.is_empty() {
            self.set_toast(i18n::t(Key::StatusGiveOutputPath));
            return;
        }
        let path = PathBuf::from(&raw);
        self.set_text_focus_core(TextFocus::None);
        if path.exists() {
            // Existing target: ask before replacing it.
            self.ui.export_overwrite = Some(path);
            return;
        }
        let _ = self.begin_export_core_with(path, false, fcpxml_enabled);
    }

    fn begin_export(&mut self, path: PathBuf, overwrite: bool, cx: &mut Context<Self>) {
        let _ = self.begin_export_core(path, overwrite);
        cx.notify();
    }

    fn begin_export_core(&mut self, path: PathBuf, overwrite: bool) -> Result<(), String> {
        let fcpxml_enabled = fcpxml_export_enabled();
        self.begin_export_core_with(path, overwrite, fcpxml_enabled)
    }

    fn begin_export_core_with(
        &mut self,
        path: PathBuf,
        overwrite: bool,
        fcpxml_enabled: bool,
    ) -> Result<(), String> {
        self.ui
            .export_opts
            .clamp_to_available_formats(fcpxml_enabled);
        // Keep both the sheet's path field and the requested target in step
        // with the effective format (a stale FCPXML selection with the
        // switch off becomes the video container, never `.fcpxml`).
        let extension = self.ui.export_opts.output_extension(fcpxml_enabled);
        self.ui.export_path = state::with_export_extension(&self.ui.export_path, extension);
        let path_text = path.to_string_lossy().into_owned();
        let path = PathBuf::from(state::with_export_extension(&path_text, extension));
        // The original ExportSheet's start() checks: a WAV needs sound on
        // the timeline and an FCPXML export needs clips. Report them as the
        // visible failure toast instead of starting a doomed job.
        let failure = {
            let snapshot = self.backend.snapshot();
            match self.ui.export_opts.format_key(fcpxml_enabled) {
                "wav"
                    if !snapshot
                        .timeline
                        .clips
                        .iter()
                        .any(|clip| clip.kind == ClipKind::Audio) =>
                {
                    Some(i18n::t(Key::ExportNoAudio).to_string())
                }
                "fcpxml" if snapshot.timeline.clips.is_empty() => {
                    Some(i18n::t(Key::ExportNothingOnTimeline).to_string())
                }
                _ => None,
            }
        };
        if let Some(message) = failure {
            self.set_toast(crate::tf!(i18n::t(Key::StatusExportStartFailed), &message));
            return Err(message);
        }
        let request = self
            .ui
            .export_opts
            .to_request(path, overwrite, fcpxml_enabled);
        let result = self
            .backend
            .with(|backend| backend.start_export_request(request));
        match result {
            Ok(()) => {
                self.set_text_focus_core(TextFocus::None);
                self.clear_toast();
                Ok(())
            }
            Err(error) => {
                eprintln!("editroom-app: export failed to start: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusExportStartFailed), error));
                Err(error)
            }
        }
    }

    fn submit_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.submit_dialog_core();
        cx.notify();
    }

    pub(crate) fn submit_dialog_core(&mut self) {
        let Some(dialog) = self.ui.dialog.take() else {
            return;
        };
        self.set_text_focus_core(TextFocus::None);
        let raw = dialog.text.trim().trim_matches('"').to_string();
        match dialog.kind {
            DialogKind::Open => {
                if raw.is_empty() {
                    self.set_toast(i18n::t(Key::StatusOpenCancelled));
                    return;
                }
                self.request_action_core(PendingAction::OpenProject(PathBuf::from(&raw)));
            }
            DialogKind::SaveAs => {
                if raw.is_empty() {
                    self.save_as_after.cancel();
                    self.reconcile_external_termination();
                    self.set_toast(i18n::t(Key::StatusSaveCancelled));
                    return;
                }
                match self
                    .backend
                    .with(|backend| backend.save_to(Some(Path::new(&raw))))
                {
                    Ok(path) => {
                        self.set_toast(crate::tf!(i18n::t(Key::StatusSaving), path.display()));
                    }
                    Err(error) => {
                        eprintln!("editroom-app: save failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusSaveFailed), error));
                        let binding = self.current_binding();
                        if let Some(action) = self.save_as_after.take_for_recovery(binding) {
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
                    self.set_toast(i18n::t(Key::StatusImportCancelled));
                    return;
                }
                match self.backend.with(|backend| backend.import(&paths)) {
                    Ok(()) => self.set_toast(i18n::t(Key::StatusImporting)),
                    Err(error) => {
                        eprintln!("editroom-app: import failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusImportFailed), error));
                    }
                }
            }
            DialogKind::Relink => {
                let Some(library_id) = self.ui.relink_library.take() else {
                    self.set_toast(i18n::t(Key::StatusRelinkCancelledItem));
                    return;
                };
                if raw.is_empty() {
                    self.set_toast(i18n::t(Key::StatusRelinkCancelledPath));
                    return;
                }
                match self
                    .backend
                    .with(|backend| backend.relink(library_id, Path::new(&raw)))
                {
                    Ok(()) => {
                        self.set_toast(crate::tf!(i18n::t(Key::StatusRelinked), raw));
                    }
                    Err(error) => {
                        eprintln!("editroom-app: relink failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusRelinkFailed), error));
                    }
                }
            }
            DialogKind::LocateFolder => {
                let Some(old) = self.ui.locate_folder.take() else {
                    self.set_toast(i18n::t(Key::StatusLocateFolderCancelled));
                    return;
                };
                if raw.is_empty() {
                    self.set_toast(i18n::t(Key::StatusLocateFolderCancelled));
                    return;
                }
                let absolute =
                    std::path::absolute(Path::new(&raw)).unwrap_or_else(|_| PathBuf::from(&raw));
                let new_text =
                    editroom_project::folders::standardized_path(&absolute.to_string_lossy());
                match self
                    .backend
                    .with(|backend| backend.locate_folder(&old, Path::new(&new_text)))
                {
                    Ok(()) => self.set_toast(i18n::t(Key::StatusRelocatingFolder)),
                    Err(error) => {
                        eprintln!("editroom-app: locate folder failed: {error}");
                        self.set_toast(crate::tf!(i18n::t(Key::StatusLocateFolderFailed), error));
                    }
                }
            }
        }
    }

    // ---- unsaved changes and deferred project actions --------------------

    /// A New / Open / Close request: runs when the project is clean, else
    /// raises the Save / Discard / Cancel panel and keeps the action pending.
    fn request_action(&mut self, action: PendingAction, cx: &mut Context<Self>) {
        self.request_action_core(action);
        cx.notify();
    }

    fn request_action_core(&mut self, action: PendingAction) {
        self.close_popups_core();
        let dirty = self.backend.with(|backend| backend.is_dirty());
        match self.ui.unsaved.request(action, dirty) {
            crate::confirm::FlowStep::Proceed(action) => self.perform_pending_core(action),
            crate::confirm::FlowStep::Confirm => {
                self.ui.dialog = None;
                self.set_text_focus_core(TextFocus::None);
                // Replacing an open dialog (e.g. a Save As armed by the
                // panel) must not leave its continuation armed.
                self.save_as_after.cancel();
            }
        }
        // A new prompt may have replaced a pending external quit: answer
        // AppKit NO if nothing is left that will resume it.
        self.reconcile_external_termination();
    }

    fn perform_pending_core(&mut self, action: PendingAction) {
        match action {
            PendingAction::NewProject => {
                self.open_new_tab();
                self.ui.tool = Tool::Select;
                self.ui.selected_marker = None;
                self.set_toast(crate::tf!(
                    i18n::t_plural(
                        Key::StatusNewProjectOne,
                        Key::StatusNewProjectOther,
                        self.tabs.len()
                    ),
                    self.active_tab + 1,
                    self.tabs.len()
                ));
            }
            PendingAction::OpenProject(path) => {
                // Resolve before a new tab can replace the active project: a
                // relative path resolves beside the project that is open now
                // (or home for an unsaved one), not the fresh tab's empty
                // project.
                let Some(resolved) = self.resolve_open_target(&path) else {
                    return;
                };
                let empty = self.backend.snapshot().empty;
                if empty {
                    self.open_path_core(&resolved);
                } else {
                    self.open_project_in_new_tab(&resolved);
                }
            }
            PendingAction::CloseTab => self.close_active_tab(),
            PendingAction::CloseTabId(tab_id) => self.close_tab_by_id_core(tab_id),
            PendingAction::CloseOthers(keep_id) => self.plan_close_others_core(keep_id),
            // Exit actions are performed synchronously where a Window/App are
            // in hand (Quit listener, ConfirmDiscard, the Saved continuation).
            // If one ever reaches this tab/project-action path, keep it as
            // the render fallback instead of dropping it.
            PendingAction::CloseWindow => self.pending_exit = Some(WindowExit::Close),
            PendingAction::QuitApp => self.pending_exit = Some(WindowExit::Quit),
        }
    }

    /// Performs the pending action after the panel's Discard. For `Close
    /// Other Tabs` the active tab is the dirty tab the panel was about, so
    /// it closes without saving first and then the remaining other tabs
    /// continue to be planned (more dirty tabs prompt, clean ones close).
    pub(crate) fn confirm_discard_core(&mut self, action: PendingAction) {
        if let PendingAction::CloseOthers(keep) = &action {
            let keep = *keep;
            let active_id = self.tabs.get(self.active_tab).map(|slot| slot.id);
            if let Some(id) = active_id
                && id != keep
            {
                self.close_tab_by_id_core(id);
            }
            self.perform_pending_core(PendingAction::CloseOthers(keep));
        } else {
            self.perform_pending_core(action);
        }
    }

    /// Indices of every tab with unsaved edits. The active tab's live backend
    /// is asked; an inactive tab's own backend is asked when it still holds
    /// one (falling back to the dirty flag recorded when it was left).
    fn dirty_tabs(&self) -> Vec<usize> {
        (0..self.tabs.len())
            .filter(|&index| self.tab_dirty(index))
            .collect()
    }

    /// The window exit an unsaved-panel action stands for, if any.
    fn exit_for_action(action: &PendingAction) -> Option<WindowExit> {
        match action {
            PendingAction::CloseWindow => Some(WindowExit::Close),
            PendingAction::QuitApp => Some(WindowExit::Quit),
            _ => None,
        }
    }

    /// Performs an approved exit immediately through the platform window /
    /// app. No render frame is needed, so a minimized, hidden or fully
    /// occluded window still closes / the app still quits. `external` marks
    /// an exit that answers a deferred external termination (`NSTerminateLater`):
    /// AppKit's reply is sent instead of a second `NSApp terminate:`.
    fn perform_exit(exit: WindowExit, external: bool, window: &mut Window, app: &mut App) {
        match exit {
            WindowExit::Close => window.remove_window(),
            WindowExit::Quit => {
                if external {
                    crate::quit_after_external_termination(app);
                } else {
                    crate::quit_app(app);
                }
            }
        }
    }

    /// Takes the external-termination flag for an exit about to run: only a
    /// Quit consumes it, a Close leaves it alone.
    fn take_external_termination(&mut self, exit: WindowExit) -> bool {
        if exit == WindowExit::Quit && self.external_termination {
            self.external_termination = false;
            true
        } else {
            false
        }
    }

    /// Performs an approved exit now, routing an external termination through
    /// AppKit's reply (see `perform_exit`).
    fn perform_exit_now(&mut self, exit: WindowExit, window: &mut Window, app: &mut App) {
        let external = self.take_external_termination(exit);
        Self::perform_exit(exit, external, window, app);
    }

    /// Performs an approved exit from a context without a `Window` in hand
    /// (the async `Saved` continuation): updates the remembered window handle
    /// directly. Returns false when no handle is known yet (the caller falls
    /// back to `pending_exit` on the next render).
    fn perform_exit_from_context(&mut self, exit: WindowExit, cx: &mut Context<Self>) -> bool {
        let external = exit == WindowExit::Quit && self.external_termination;
        if let Some(handle) = self.window_handle
            && handle
                .update(cx, |_, window, app| {
                    Self::perform_exit(exit, external, window, app)
                })
                .is_ok()
        {
            if external {
                self.external_termination = false;
            }
            return true;
        }
        // No window handle yet: the render fallback performs the exit and
        // takes `external_termination` then.
        self.pending_exit = Some(exit);
        false
    }

    /// A close-window / quit request (red button, Quit menu, ⌘Q): returns the
    /// exit to perform now when every tab is clean; otherwise raises the
    /// Save / Discard / Cancel panel on the tab `plan_exit` picked (switching
    /// to it first) and returns `None` with the request pending in
    /// `ui.unsaved`. Pure of GPUI so the decision is unit tested.
    fn request_exit_core(&mut self, action: PendingAction) -> Option<WindowExit> {
        let exit = Self::exit_for_action(&action)?;
        self.close_popups_core();
        let dirty = self.dirty_tabs();
        match plan_exit(&dirty, self.active_tab) {
            ExitStep::Proceed => Some(exit),
            ExitStep::Confirm(tab) => {
                if tab != self.active_tab {
                    self.switch_tab_core(tab);
                }
                // The panel is now up for this tab; Save / Discard resume
                // the exit, Cancel leaves the window and the edits alone.
                let _ = self.ui.unsaved.request(action, true);
                self.ui.dialog = None;
                self.set_text_focus_core(TextFocus::None);
                // Replacing an open dialog must not leave a Save As
                // continuation armed.
                self.save_as_after.cancel();
                None
            }
        }
    }

    /// Decides an external termination request (Dock Quit, logout/shutdown,
    /// `NSApp terminate:`, another process's `terminate()`): `false` lets
    /// AppKit terminate now (nothing is dirty); `true` defers it
    /// (`NSTerminateLater`) and raises the same Save / Discard / Cancel panel
    /// as ⌘Q, on the tab `plan_exit` picks and replacing any prompt that was
    /// open (the quit request came last). Pure of GPUI so it is unit tested.
    pub(crate) fn begin_external_termination_core(&mut self) -> bool {
        if self.dirty_tabs().is_empty() {
            // Nothing to lose: let AppKit terminate now. A stale prompt with
            // no dirty tab is dropped.
            if self.ui.unsaved.is_open() {
                self.ui.unsaved.cancel();
                self.save_as_after.cancel();
            }
            return false;
        }
        match self.request_exit_core(PendingAction::QuitApp) {
            None => {
                self.external_termination = true;
                true
            }
            Some(_) => false,
        }
    }

    /// The GPUI side of an external termination request (main thread): see
    /// `begin_external_termination_core`.
    pub(crate) fn begin_external_termination(&mut self, cx: &mut Context<Self>) -> bool {
        let defer = self.begin_external_termination_core();
        cx.notify();
        defer
    }

    /// Answers a deferred external termination with NO: the quit was cancelled
    /// or superseded, the window and edits stay.
    fn abandon_external_termination(&mut self) {
        if !self.external_termination {
            return;
        }
        self.external_termination = false;
        if !editroom_platform::reply_macos_termination(false) {
            eprintln!("editroom-app: external termination reply ignored: no pending request");
        }
    }

    /// Cancels the unsaved panel's pending request (Cancel button / Escape);
    /// a deferred external termination is answered NO.
    fn cancel_unsaved_confirmation(&mut self) {
        self.ui.unsaved.cancel();
        self.save_as_after.cancel();
        self.abandon_external_termination();
    }

    /// Safety net for a deferred external termination whose flow was dropped
    /// without an exit (a prompt replaced or cancelled elsewhere, a tab
    /// switch, an aborted Save As): AppKit is owed exactly one reply, so when
    /// no quit prompt is pending and no save continuation is armed, answer NO
    /// rather than leaving `NSTerminateLater` unanswered forever.
    fn reconcile_external_termination(&mut self) {
        if !self.external_termination || self.pending_exit.is_some() {
            return;
        }
        let pending_quit = matches!(self.ui.unsaved.pending(), Some(PendingAction::QuitApp));
        if pending_quit || self.save_as_after.is_armed() {
            return;
        }
        eprintln!("editroom-app: external termination flow was dropped; cancelling the quit");
        self.abandon_external_termination();
    }

    /// After the panel's Save completed on the active tab: re-plan the exit
    /// across every tab. Another dirty tab switches to it and asks again;
    /// only when all tabs are clean does the window close / the app quit —
    /// and that exit runs immediately, not on the next render.
    fn resume_exit_after_save(&mut self, action: PendingAction, cx: &mut Context<Self>) {
        match self.request_exit_core(action) {
            Some(exit) => {
                if !self.perform_exit_from_context(exit, cx) {
                    cx.notify();
                }
            }
            None => cx.notify(),
        }
    }

    /// What the panel's Discard runs now (pure). Exit actions are performed
    /// immediately by the `ConfirmDiscard` handler.
    fn discard_pending(&mut self) -> DiscardOutcome {
        match self.ui.unsaved.discard() {
            Some(action) => match Self::exit_for_action(&action) {
                Some(exit) => DiscardOutcome::Exit(exit),
                None => DiscardOutcome::Action(action),
            },
            None => DiscardOutcome::Nothing,
        }
    }

    /// What `windowShouldClose:` (the red button) answers: true lets AppKit
    /// close the window; false keeps it open. A dirty project raises the
    /// unsaved panel on the tab that needs an answer; an already open prompt
    /// (e.g. a pending Open) is kept, not replaced. No GPUI context needed.
    fn on_window_should_close_core(&mut self) -> bool {
        match plan_exit(&self.dirty_tabs(), self.active_tab) {
            ExitStep::Proceed => true,
            ExitStep::Confirm(_) => {
                if !self.ui.unsaved.is_open() {
                    let _ = self.request_exit_core(PendingAction::CloseWindow);
                }
                false
            }
        }
    }

    /// The `windowShouldClose:` hook wrapper: answer + repaint the panel.
    fn on_window_should_close(&mut self, cx: &mut Context<Self>) -> bool {
        let allow = self.on_window_should_close_core();
        cx.notify();
        allow
    }

    /// The Quit menu item / ⌘Q (also driven by `main.rs`'s global fallback
    /// when no window is active, e.g. minimized/hidden): clean → quit now
    /// through `quit_app`; dirty → raise the unsaved panel. Never waits for a
    /// render frame.
    pub(crate) fn quit_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.unsaved.is_open() {
            // An answer is already pending in the panel; do not discard it.
            cx.notify();
            return;
        }
        match self.request_exit_core(PendingAction::QuitApp) {
            Some(exit) => self.perform_exit_now(exit, window, &mut *cx),
            None => cx.notify(),
        }
    }

    /// Resolves an open target to an absolute path under the app's Open
    /// rule (beside the current project's file, or home for an unsaved
    /// project; absolute paths unchanged — never the process cwd). A
    /// failure is logged and shown as a toast, returning `None`.
    fn resolve_open_target(&mut self, path: &Path) -> Option<PathBuf> {
        match editroom_editor::resolve_open_path(
            self.backend
                .with(|backend| backend.project_path())
                .as_deref(),
            path,
        ) {
            Ok(resolved) => Some(resolved),
            Err(error) => {
                let message = error.to_string();
                eprintln!("editroom-app: open failed: {message}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusOpenFailed), message));
                None
            }
        }
    }

    pub(crate) fn open_path_core(&mut self, path: &Path) {
        // In-app opens: an absolute path (CLI/script paths already resolved,
        // dropped files) is used as given; a relative one resolves beside
        // the current project's file, or in the home folder for an unsaved
        // project — never the process cwd (issue 41, same rule as Save As).
        let Some(resolved) = self.resolve_open_target(path) else {
            return;
        };
        match self.backend.with(|backend| backend.open(&resolved)) {
            Ok(()) => {
                self.drag = DragState::None;
                self.ui.fade_preview = None;
                self.ui.gain_preview = None;
                self.ui.track_gain_preview = None;
                self.ui.tool = Tool::Select;
                self.ui.selected_marker = None;
                self.clear_marker_panel_state();
                self.set_toast(crate::tf!(i18n::t(Key::StatusOpening), resolved.display()));
            }
            Err(error) => {
                eprintln!("editroom-app: open failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusOpenFailed), error));
            }
        }
    }

    /// The unsaved panel's Save: save to the project's file and then run the
    /// pending action; a project with no file yet asks for a path first.
    fn confirm_save(&mut self, cx: &mut Context<Self>) {
        self.confirm_save_core();
        cx.notify();
    }

    fn confirm_save_core(&mut self) {
        if self.ui.unsaved.pending().is_none() {
            return;
        }
        let has_path = self
            .backend
            .with(|backend| backend.project_path())
            .is_some();
        if !has_path {
            let action = self.ui.unsaved.save().expect("pending action");
            let binding = self.current_binding();
            self.save_as_after.arm(action, binding);
            self.close_popups_core();
            self.ui.dialog = Some(DialogState {
                kind: DialogKind::SaveAs,
                text: String::new(),
            });
            self.set_text_focus_core(TextFocus::DialogPath);
            return;
        }
        let action = self.ui.unsaved.save().expect("pending action");
        match self.backend.with(|backend| backend.save_to(None)) {
            Ok(path) => {
                let binding = self.current_binding();
                self.save_as_after.arm(action, binding);
                self.set_toast(crate::tf!(i18n::t(Key::StatusSaving), path.display()));
            }
            Err(error) => {
                eprintln!("editroom-app: save failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusSaveFailed), error));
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
                    self.ui.fade_preview = None;
                    self.ui.gain_preview = None;
                    self.ui.track_gain_preview = None;
                    self.ui.tool = Tool::Select;
                    self.ui.selected_marker = None;
                    self.clear_marker_panel_state();
                    self.backend.with(|backend| backend.seek(0.0));
                }
                crate::backend::BackendEvent::Saved(_) => {
                    // Only the tab/generation that armed the continuation may
                    // resume it, and the dirty state is re-checked: an edit
                    // made while the save was in flight brings the Save /
                    // Discard / Cancel panel back instead of being lost.
                    let binding = self.current_binding();
                    let dirty = self.backend.with(|backend| backend.is_dirty());
                    match resume_after_save(
                        &mut self.save_as_after,
                        binding,
                        dirty,
                        &mut self.ui.unsaved,
                    ) {
                        Some(crate::confirm::FlowStep::Proceed(action)) => match action {
                            // A close/quit resumes its own plan across all
                            // tabs (another dirty tab prompts next) instead
                            // of closing right away.
                            PendingAction::CloseWindow | PendingAction::QuitApp => {
                                self.resume_exit_after_save(action, cx);
                            }
                            other => self.perform_pending_core(other),
                        },
                        Some(crate::confirm::FlowStep::Confirm) => {
                            self.ui.dialog = None;
                            self.set_text_focus_core(TextFocus::None);
                        }
                        None => {}
                    }
                }
                crate::backend::BackendEvent::SaveFailed(_) => {
                    let binding = self.current_binding();
                    if let Some(action) = self.save_as_after.take_for_recovery(binding) {
                        let _ = self.ui.unsaved.request(action, true);
                    }
                }
                crate::backend::BackendEvent::Folder(event) => {
                    self.handle_folder_event_core(event);
                }
                crate::backend::BackendEvent::Imported { .. } => {
                    self.handle_imported_event_core();
                }
                crate::backend::BackendEvent::OpenFailed(_) => {}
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
        self.handle_key_core(&event.keystroke, Some(window), Some(&mut *cx));
        cx.notify();
    }

    /// The real key handler (the window's `on_key_down` and the E2E script
    /// both go through here).
    pub(crate) fn handle_key_core(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: Option<&mut Window>,
        app: Option<&mut gpui::App>,
    ) {
        if self.ui.unsaved.is_open() {
            // The original alert's "Don't Save" key equivalent
            // (⌘D, `EditorModel.swift:3097-3099`) runs Discard, unless a
            // dialog or a focused text field owns the keyboard right now.
            if self.ui.dialog.is_none()
                && self.ui.text_focus == TextFocus::None
                && confirm_discard_keystroke(keystroke)
            {
                match self.discard_pending() {
                    // With a window and app in hand the exit runs right here,
                    // on the same `perform_exit` as the Discard button's
                    // `UiAction::ConfirmDiscard` handler. The script driver
                    // passes neither: park the exit in `pending_exit` so the
                    // next render performs it.
                    DiscardOutcome::Exit(exit) => match (window, app) {
                        (Some(window), Some(app)) => self.perform_exit_now(exit, window, app),
                        _ => self.pending_exit = Some(exit),
                    },
                    DiscardOutcome::Action(action) => self.confirm_discard_core(action),
                    DiscardOutcome::Nothing => {}
                }
                return;
            }
            match keystroke.key.as_str() {
                "escape" => {
                    self.cancel_unsaved_confirmation();
                }
                "enter" => self.confirm_save_core(),
                _ => {}
            }
            return;
        }
        if self.ui.pending_delete.is_some() {
            match keystroke.key.as_str() {
                "escape" => self.ui.pending_delete = None,
                "enter" => self.confirm_delete_core(),
                _ => {}
            }
            return;
        }
        // Esc closes an open popup menu (context menu / viewer zoom / tab
        // context menu) before ordinary text input consumes it: a focused
        // Search box, gain-pill edit or inline track rename would otherwise
        // swallow Esc and leave the menu open. The unsaved and delete panels
        // above keep their own Esc; dialogs and the export sheet never
        // coexist with an open popup.
        if (self.ui.context_menu.is_some()
            || self.ui.viewer_zoom_menu_open
            || self.ui.tab_menu.is_some()
            || self.ui.caption_font_picker_open
            || self.ui.caption_color_picker.is_some())
            && keystroke.key.eq_ignore_ascii_case("escape")
            && !keystroke.modifiers.platform
            && !keystroke.modifiers.control
            && !keystroke.modifiers.shift
        {
            self.close_context_menu_core();
            self.close_viewer_zoom_menu_core();
            self.close_tab_menu_core();
            self.close_caption_font_picker_core();
            self.close_caption_color_picker_core();
            return;
        }
        let typing_target = if self.ui.dialog.is_some() {
            TextFocus::DialogPath
        } else {
            self.ui.text_focus
        };
        // Clipboard shortcuts in the caption text field (⌘/Ctrl C, X, V, A)
        // edit the buffer instead of reaching the timeline's clip copy/cut/
        // paste/select-all commands.
        let command_mod = keystroke.modifiers.platform || keystroke.modifiers.control;
        if typing_target == TextFocus::CaptionText && command_mod && !keystroke.modifiers.alt {
            match keystroke.key.to_ascii_lowercase().as_str() {
                "a" => {
                    self.ui.caption_text.select_all();
                    return;
                }
                "c" => {
                    self.caption_copy_core(app);
                    return;
                }
                "x" => {
                    self.caption_cut_core(app);
                    return;
                }
                "v" => {
                    self.caption_paste_core(app);
                    return;
                }
                _ => {}
            }
        }
        if text_input_consumes(typing_target, command_mod) {
            let _ = self.edit_text_core(typing_target, keystroke, window);
            return;
        }
        // Esc closes an open marker panel next and runs nothing else (the
        // original's transient popover).
        if self.ui.editing_marker.is_some()
            && keystroke.key.eq_ignore_ascii_case("escape")
            && !keystroke.modifiers.platform
            && !keystroke.modifiers.control
            && !keystroke.modifiers.shift
        {
            self.close_marker_panel_core();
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
                self.delete_marker_core(marker);
            }
            return;
        }
        if let Some(id) = command_for_keystroke(keystroke) {
            self.run_command_core(id, window);
        }
    }

    /// Handles one keystroke in the focused text field. Returns false when
    /// the key is not text input (so it may still run as a shortcut).
    fn edit_text_core(
        &mut self,
        target: TextFocus,
        keystroke: &gpui::Keystroke,
        window: Option<&mut Window>,
    ) -> bool {
        if target == TextFocus::CaptionText {
            return self.edit_caption_text_key(keystroke);
        }
        let key = keystroke.key.as_str();
        match key {
            "escape" => {
                if target == TextFocus::TrackName {
                    self.cancel_track_rename_core();
                    return true;
                }
                if target == TextFocus::CaptionText {
                    self.cancel_caption_text_edit_core();
                    return true;
                }
                if target == TextFocus::MarkerName {
                    self.close_marker_panel_core();
                    return true;
                }
                if target == TextFocus::TrackGain {
                    self.cancel_track_gain_edit_core();
                    return true;
                }
                if self.ui.dialog.is_some() {
                    self.save_as_after.cancel();
                    self.ui.dialog = None;
                    self.ui.locate_folder = None;
                } else if self.ui.export_open && target == TextFocus::ExportPath {
                    self.ui.export_open = false;
                }
                self.reconcile_external_termination();
                self.ui.settings_edit = None;
                self.set_text_focus_core(TextFocus::None);
                true
            }
            "enter" => {
                match target {
                    TextFocus::SettingsEdit => self.commit_settings_edit(),
                    TextFocus::DialogPath => self.submit_dialog_core(),
                    TextFocus::ExportPath => self.start_export_from_panel_core(),
                    TextFocus::LutPath => {
                        self.set_text_focus_core(TextFocus::None);
                        let path = self.ui.lut_path.trim().to_string();
                        if !path.is_empty() {
                            self.apply_inspector_action(InspectorAction::SetLut {
                                path: Some(path),
                            });
                        }
                    }
                    TextFocus::MagicPrompt => {
                        let prompt = self.ui.magic_prompt.clone();
                        match self.backend.with(|backend| backend.magic_plan(&prompt)) {
                            Ok(()) => self.set_toast(i18n::t(Key::StatusMagicPlanReadyShort)),
                            Err(error) => {
                                self.set_toast(crate::tf!(i18n::t(Key::StatusMagicError), error))
                            }
                        }
                    }
                    TextFocus::TextString => {
                        self.set_text_focus_core(TextFocus::None);
                        let value = self.ui.text_string.clone();
                        self.apply_inspector_action(InspectorAction::SetTextString(value));
                    }
                    TextFocus::TextFont => {
                        self.set_text_focus_core(TextFocus::None);
                        let value = self.ui.text_font.trim().to_string();
                        self.apply_inspector_action(InspectorAction::SetTextFont(value));
                    }
                    TextFocus::TextColor => {
                        self.set_text_focus_core(TextFocus::None);
                        let value = self.ui.text_color.trim().to_string();
                        self.apply_inspector_action(InspectorAction::SetTextColorHex(value));
                    }
                    TextFocus::MarkerName => {
                        // Original `.onSubmit { model.editingMarker = nil }`:
                        // Enter closes the marker panel.
                        self.close_marker_panel_core();
                    }
                    TextFocus::TrackGain => self.commit_track_gain_edit_core(),
                    TextFocus::TrackName => {
                        // Enter keeps the typed track name.
                        self.commit_track_rename_core();
                    }
                    TextFocus::CaptionFontSearch => {
                        // Original FontList: Enter picks the first match.
                        let system = i18n::t(Key::InspectorCaptionFontSystem);
                        let choices = inspector::caption_font_choices(
                            &self.ui.caption_fonts,
                            &self.ui.caption_font_query,
                            system,
                        );
                        if let Some(first) = choices.first() {
                            let family = first.clone();
                            self.caption_pick_font_core(&family);
                        }
                    }
                    TextFocus::CaptionColor => {
                        let target = self.ui.caption_color_target;
                        self.caption_color_apply_core(target);
                        self.set_text_focus_core(TextFocus::None);
                    }
                    _ => {
                        self.set_text_focus_core(TextFocus::None);
                    }
                }
                let _ = window;
                true
            }
            "backspace" | "delete" => {
                if let Some(field) = self.text_field_mut(target) {
                    field.pop();
                }
                if target == TextFocus::MarkerName {
                    self.sync_marker_name_edit();
                }
                if target == TextFocus::CaptionFontSearch {
                    self.ui.caption_font_scroll = 0.0;
                }
                true
            }
            "space" => {
                if !keystroke.modifiers.platform && !keystroke.modifiers.control {
                    if let Some(field) = self.text_field_mut(target) {
                        field.push(' ');
                    }
                    if target == TextFocus::MarkerName {
                        self.sync_marker_name_edit();
                    }
                    if target == TextFocus::CaptionFontSearch {
                        self.ui.caption_font_scroll = 0.0;
                    }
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
                    if target == TextFocus::MarkerName {
                        self.sync_marker_name_edit();
                    }
                    if target == TextFocus::CaptionFontSearch {
                        self.ui.caption_font_scroll = 0.0;
                    }
                    return true;
                }
                false
            }
        }
    }

    /// One keystroke in the caption text field (`TextFocus::CaptionText`).
    /// Cursor movement, selection, newlines (⇧↩) and editing operate on the
    /// multi-line `TextInput`; every edit that changes the buffer runs the
    /// live `set_caption_text` path. Plain ↩ keeps the original `.onSubmit`
    /// commit, Esc discards the draft (original `onExitCommand`), and ⇧+↑/
    /// ↓/←/→/Home/End extend the selection.
    fn edit_caption_text_key(&mut self, keystroke: &gpui::Keystroke) -> bool {
        let key = keystroke.key.as_str();
        let extend = keystroke.modifiers.shift;
        let command_mod = keystroke.modifiers.platform || keystroke.modifiers.control;
        match key {
            "escape" => {
                self.cancel_caption_text_edit_core();
                true
            }
            "enter" => {
                if extend && !command_mod {
                    // ⇧↩ inserts a line break (plain ↩ submits, as the
                    // original CaptionTextField's `.onSubmit` does).
                    if self.ui.caption_text.insert("\n") {
                        self.caption_text_typed_core();
                    }
                } else if !command_mod {
                    self.set_text_focus_core(TextFocus::None);
                    self.commit_caption_text_edit_core();
                } else {
                    return false;
                }
                true
            }
            "left" | "right" if !command_mod => {
                let left = key == "left";
                self.ui.caption_text.move_horizontal(left, extend);
                true
            }
            "home" | "end" if !command_mod => {
                let start = key == "home";
                self.ui.caption_text.move_line_edge(start, extend);
                true
            }
            "up" | "down" if !command_mod && !keystroke.modifiers.alt => {
                let lines = self.caption_text_lines();
                self.ui
                    .caption_text
                    .move_vertical(key == "down", extend, &lines);
                true
            }
            "backspace" if !command_mod => {
                if self.ui.caption_text.backspace() {
                    self.caption_text_typed_core();
                }
                true
            }
            "delete" if !command_mod => {
                if self.ui.caption_text.delete_forward() {
                    self.caption_text_typed_core();
                }
                true
            }
            "space" if !command_mod => {
                if self.ui.caption_text.insert(" ") {
                    self.caption_text_typed_core();
                }
                true
            }
            _ => {
                if command_mod {
                    // Other ⌘/Ctrl shortcuts (⌘Z undo, ⌘S save, …) are the
                    // shell's commands; copy/cut/paste/select-all were
                    // handled before the text-input check.
                    return false;
                }
                if let Some(text) = &keystroke.key_char
                    && !text.chars().any(|c| c.is_control())
                    && self.ui.caption_text.insert(text)
                {
                    self.caption_text_typed_core();
                    return true;
                }
                false
            }
        }
    }

    /// The caption text field's display lines (the same wrap the inspector
    /// paints).
    fn caption_text_lines(&self) -> Vec<(usize, usize)> {
        text_input::wrapped_lines(
            &self.ui.caption_text.text,
            inspector::CAPTION_TEXT_WRAP_WIDTH,
            inspector::caption_char_width,
        )
    }

    /// Copies the caption text field's selection (⌘C). The real app writes
    /// the OS clipboard; without an `App` (script driver, unit tests) the
    /// shell's own clipboard buffer stands in.
    fn caption_copy_core(&mut self, app: Option<&mut gpui::App>) {
        let Some(selected) = self.ui.caption_text.selected_text().map(str::to_string) else {
            return;
        };
        self.ui.text_clipboard = Some(selected.clone());
        if let Some(app) = app {
            app.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
        }
    }

    /// Cuts the caption text field's selection (⌘X).
    fn caption_cut_core(&mut self, app: Option<&mut gpui::App>) {
        if self.ui.caption_text.selection().is_none() {
            return;
        }
        if let Some(cut) = self.ui.caption_text.cut() {
            self.ui.text_clipboard = Some(cut.clone());
            if let Some(app) = app {
                app.write_to_clipboard(gpui::ClipboardItem::new_string(cut));
            }
            self.caption_text_typed_core();
        }
    }

    /// Pastes into the caption text field (⌘V), replacing any selection.
    /// The shell's internal clipboard is only the fallback when there is no
    /// GPUI app (unit tests / script driver); in the real app a non-text
    /// system clipboard pastes nothing rather than stale internal text.
    fn caption_paste_core(&mut self, app: Option<&mut gpui::App>) {
        let (has_app, system) = match app {
            Some(app) => (true, app.read_from_clipboard().and_then(|item| item.text())),
            None => (false, None),
        };
        let pasted = caption_paste_text(has_app, system, self.ui.text_clipboard.clone());
        if let Some(text) = pasted
            && self.ui.caption_text.insert(&text)
        {
            self.caption_text_typed_core();
        }
    }

    fn text_field_mut(&mut self, target: TextFocus) -> Option<&mut String> {
        match target {
            TextFocus::Search => Some(&mut self.ui.search),
            TextFocus::DialogPath => self.ui.dialog.as_mut().map(|dialog| &mut dialog.text),
            TextFocus::ExportPath => Some(&mut self.ui.export_path),
            TextFocus::LutPath => Some(&mut self.ui.lut_path),
            TextFocus::MagicPrompt => Some(&mut self.ui.magic_prompt),
            TextFocus::SettingsEdit => self.ui.settings_edit.as_mut().map(|edit| &mut edit.text),
            TextFocus::TextString => Some(&mut self.ui.text_string),
            TextFocus::TextFont => Some(&mut self.ui.text_font),
            TextFocus::TextColor => Some(&mut self.ui.text_color),
            TextFocus::MarkerName => Some(&mut self.ui.marker_name),
            TextFocus::TrackGain => self.ui.track_gain_edit.as_mut().map(|(_, text)| text),
            TextFocus::TrackName => Some(&mut self.ui.track_name),
            TextFocus::CaptionText => None,
            TextFocus::CaptionFontSearch => Some(&mut self.ui.caption_font_query),
            TextFocus::CaptionColor => Some(&mut self.ui.caption_color),
            TextFocus::None => None,
        }
    }

    // ---- inspector drags -------------------------------------------------

    pub(crate) fn inspector_slider_down(
        &mut self,
        id: &'static str,
        action: SliderAction,
        x: f32,
        cx: &mut Context<Self>,
    ) {
        let bounds = self
            .ui
            .slider_bounds
            .lock()
            .ok()
            .and_then(|map| map.get(id).copied());
        let Some(bounds) = bounds else {
            return;
        };
        let ratio = slider_ratio_at(bounds, x);
        self.drag = DragState::Slider { id, action, bounds };
        self.ui.slider_draft = Some((id.to_string(), ratio));
        if let SliderAction::Caption(caption_action) = action {
            self.caption_slider_start_core(caption_action, ratio);
        }
        cx.notify();
    }

    pub(crate) fn inspector_wheel_down(
        &mut self,
        kind: WheelKind,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        let bounds = self
            .ui
            .wheel_bounds
            .lock()
            .ok()
            .and_then(|map| map.get(kind.key()).copied());
        let Some(bounds) = bounds else {
            return;
        };
        let (wx, wy) = wheel_point_at(bounds, x, y);
        self.drag = DragState::Wheel { kind, bounds };
        self.ui.wheel_draft = Some((kind.key().to_string(), wx, wy));
        cx.notify();
    }

    pub(crate) fn on_inspector_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        let delta = match event.delta {
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
            gpui::ScrollDelta::Lines(p) => p.y * 24.0,
        };
        self.ui.inspector_scroll = (self.ui.inspector_scroll - delta).clamp(0.0, 900.0);
        cx.notify();
    }

    /// Scrolls the open caption font picker's list, clamped to its filtered
    /// content height (the list is windowed like the original LazyVStack).
    pub(crate) fn on_caption_font_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        let delta = match event.delta {
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
            gpui::ScrollDelta::Lines(p) => p.y * 24.0,
        };
        let choices = inspector::caption_font_choices(
            &self.ui.caption_fonts,
            &self.ui.caption_font_query,
            i18n::t(Key::InspectorCaptionFontSystem),
        );
        let content = choices.len() as f32 * inspector::FONT_PICKER_ROW_HEIGHT;
        let max = (content - inspector::FONT_PICKER_LIST_HEIGHT).max(0.0);
        self.ui.caption_font_scroll = (self.ui.caption_font_scroll - delta).clamp(0.0, max);
        cx.notify();
    }

    pub(crate) fn on_settings_scroll(&mut self, event: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        let delta = match event.delta {
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
            gpui::ScrollDelta::Lines(p) => p.y * 24.0,
        };
        let (viewport, content) = self
            .ui
            .settings_metrics
            .lock()
            .map(|metrics| *metrics)
            .unwrap_or((0.0, 0.0));
        let max = (content - viewport).max(0.0);
        self.ui.settings_scroll = (self.ui.settings_scroll - delta).clamp(0.0, max);
        cx.notify();
    }

    // ---- track header keys, gain pill and splitters -----------------------

    /// Double-click on an audio clip's gain line: resets its gain to 0 dB
    /// (original `TimelineCanvas.swift:626-631`), one undo step. The
    /// selection is left alone and no drag starts.
    pub(crate) fn reset_clip_gain_core(&mut self, clip: editroom_editor::ClipId) {
        match self
            .backend
            .with(|backend| backend.set_clip_gain(clip, 0.0))
        {
            Ok(()) => self.clear_toast_after_edit(),
            Err(error) => {
                eprintln!("editroom-app: reset clip gain failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusGainFailed), error));
            }
        }
    }

    /// Runs one track switch from a track-header key (M / S / eye / lock) on
    /// the backend (`Editor::set_track_switch`, one undo step). A refusal is
    /// logged to stderr and shown as a toast.
    pub(crate) fn track_switch_core(
        &mut self,
        track: ViewTrackId,
        switch: editroom_editor::TrackSwitch,
        on: bool,
    ) {
        match self
            .backend
            .with(|backend| backend.set_track_switch(track, switch, on))
        {
            Ok(()) => self.clear_toast_after_edit(),
            Err(error) => {
                eprintln!("editroom-app: track switch failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusTrackFailed), error));
            }
        }
    }

    /// Commits an audio track's gain (`Editor::set_track_gain`, one undo
    /// step). Errors go to stderr and the status toast.
    pub(crate) fn track_gain_commit_core(&mut self, track: ViewTrackId, db: f64) {
        match self
            .backend
            .with(|backend| backend.set_track_gain(track, db))
        {
            Ok(()) => self.clear_toast_after_edit(),
            Err(error) => {
                eprintln!("editroom-app: track gain failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusTrackGainFailed), error));
            }
        }
    }

    /// Begins a gain-pill drag at pointer x: the pill's value at drag start
    /// is kept in the drag and previewed through `UiState::track_gain_preview`.
    pub(crate) fn track_gain_down(
        &mut self,
        track: ViewTrackId,
        current_db: f64,
        x: f32,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        // A click that dismisses an open menu / modal must not also start a
        // gain drag (or enter editing when the menu closes).
        if self.ui.context_menu.is_some() || self.popups_blocked_by_modal() {
            return;
        }
        // While this pill is being typed into, presses stay in the text
        // field (original `GainPill`: the drag gesture is ignored while
        // editing).
        if self
            .ui
            .track_gain_edit
            .as_ref()
            .is_some_and(|(editing, _)| *editing == track)
        {
            return;
        }
        self.drag = DragState::TrackGain {
            track,
            start_x: x,
            start_db: current_db,
        };
        self.ui.track_gain_preview = Some(state::TrackGainPreview {
            track,
            gain_db: current_db,
        });
        cx.notify();
    }

    /// Ends a gain-pill drag: clears the preview and commits once when the
    /// previewed level differs from the level at drag start (one undo step).
    pub(crate) fn finish_track_gain_drag(&mut self, track: ViewTrackId, start_db: f64, db: f64) {
        self.ui.track_gain_preview = None;
        if (db - start_db).abs() > 1e-9 {
            self.track_gain_commit_core(track, db);
        }
    }

    /// Opens the gain pill's in-place text edit (original `GainPill` tap:
    /// the pill becomes a centred text field seeded with the current level).
    pub(crate) fn begin_track_gain_edit_core(&mut self, track: ViewTrackId, db: f64) {
        if self
            .ui
            .track_gain_edit
            .as_ref()
            .is_some_and(|(editing, _)| *editing != track)
        {
            self.commit_track_gain_edit_core();
        }
        self.ui.track_gain_edit = Some((track, track_gain_edit_text(db)));
        self.ui.text_focus = TextFocus::TrackGain;
    }

    /// Cancels the gain pill's text edit (Esc): nothing is committed.
    pub(crate) fn cancel_track_gain_edit_core(&mut self) {
        self.ui.track_gain_edit = None;
        if self.ui.text_focus == TextFocus::TrackGain {
            self.ui.text_focus = TextFocus::None;
        }
    }

    /// Commits the gain pill's text edit (Enter or losing focus): the
    /// cleaned number, rounded to 0.1 dB and clamped to −60…+12 dB, goes to
    /// `Editor::set_track_gain` (one undo step); text that does not parse
    /// closes the edit with the level unchanged (original `GainPill.commit`).
    pub(crate) fn commit_track_gain_edit_core(&mut self) {
        let Some((track, text)) = self.ui.track_gain_edit.take() else {
            if self.ui.text_focus == TextFocus::TrackGain {
                self.ui.text_focus = TextFocus::None;
            }
            return;
        };
        if self.ui.text_focus == TextFocus::TrackGain {
            self.ui.text_focus = TextFocus::None;
        }
        if let Some(db) = parse_track_gain_text(&text) {
            self.track_gain_commit_core(track, db);
        }
    }

    /// Begins a splitter drag: `vertical` is the Media | viewer splitter (the
    /// library width), otherwise the upper row | timeline one (the timeline
    /// height).
    pub(crate) fn splitter_down_core(&mut self, vertical: bool, x: f32, y: f32) {
        if self.ui.script_mode {
            return;
        }
        // A splitter band occludes the root hitbox, so root's own mouse-down
        // does not fire here: treat the press as a click elsewhere and close
        // the marker panel the same way.
        self.root_mouse_down_core(px(x), px(y));
        self.drag = if vertical {
            DragState::VerticalSplit {
                start_x: x,
                start_width: self.ui.library_width,
            }
        } else {
            DragState::HorizontalSplit {
                start_y: y,
                start_height: self.ui.timeline_height,
            }
        };
    }

    /// Moves the dragged splitter to pointer `(x, y)` and updates the panel
    /// size (`set_library_width` / `set_timeline_height`, both clamped). The
    /// horizontal splitter sits above the timeline, so moving it down shrinks
    /// the timeline by the same amount. True when a splitter drag is active.
    pub(crate) fn splitter_move_core(&mut self, x: f32, y: f32, window_height: f32) -> bool {
        match &self.drag {
            DragState::VerticalSplit {
                start_x,
                start_width,
            } => {
                let width = *start_width + (x - *start_x);
                self.ui.set_library_width(width);
                true
            }
            DragState::HorizontalSplit {
                start_y,
                start_height,
            } => {
                let height = *start_height - (y - *start_y);
                self.ui.set_timeline_height(height, window_height);
                true
            }
            _ => false,
        }
    }

    /// Clears a stale error toast after a pure edit (the same rule the
    /// command path uses; a held confirmation survives).
    fn clear_toast_after_edit(&mut self) {
        if self.ui.status.is_some() && !self.ui.status_hold {
            self.clear_toast();
        }
    }

    pub(crate) fn on_root_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window_height: f32,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        let px_x = f32::from(event.position.x);
        let px_y = f32::from(event.position.y);
        // Leaving the lanes ends skimming (the original `mouseExited`) and
        // clears the gain line's hover highlight.
        if matches!(self.drag, DragState::None)
            && (self.ui.skim_time.is_some() || self.ui.hover_gain.is_some())
        {
            let inside = self
                .ui
                .lane_bounds
                .lock()
                .ok()
                .and_then(|bounds| *bounds)
                .is_some_and(|bounds| point_in(bounds, px(px_x), px(px_y)));
            if !inside {
                self.clear_skim();
                self.ui.hover_gain = None;
                cx.notify();
            }
        }
        let follow = self.follow_lanes_drag_outside(px_x, px_y, event.modifiers.platform);
        if self.root_mouse_move_core(px_x, px_y, window_height, event.modifiers.platform) || follow
        {
            cx.notify();
        }
    }

    /// While a fade or gain drag is active and the pointer has left the
    /// lanes, keep the drag (and its value bubble) following the pointer
    /// through the root move handler: the lanes area only sees moves over
    /// its own bounds. `lanes_move_core` maps any window point through the
    /// lane origin (clamping the dragged value) and `bubble_rect` clamps the
    /// drawn bubble inside the lanes canvas. Returns true when it moved the
    /// drag.
    pub(crate) fn follow_lanes_drag_outside(
        &mut self,
        px_x: f32,
        px_y: f32,
        platform: bool,
    ) -> bool {
        if !matches!(self.drag, DragState::Fade { .. } | DragState::Gain { .. }) {
            return false;
        }
        let Some(bounds) = self.ui.lane_bounds.lock().ok().and_then(|bounds| *bounds) else {
            return false;
        };
        if point_in(bounds, px(px_x), px(px_y)) {
            return false;
        }
        self.lanes_move_core(px(px_x), px(px_y), false, platform);
        true
    }

    /// Clears the idle gain-line hover after the timeline scrolled, zoomed
    /// or auto-scrolled: the stored pointer time no longer names what is
    /// under the real pointer (and the pointer may have left the lanes), so
    /// nothing stays highlighted until the next lanes pointer move
    /// re-establishes it from the actual pointer position (original
    /// `TimelineCanvas` highlights only the hovered zone).
    pub(crate) fn clear_hover_gain(&mut self) {
        self.ui.hover_gain = None;
    }

    /// The root mouse-move state machine without a GPUI context: moves the
    /// active root-level drag (splitter, inspector slider/wheel, export crop,
    /// track gain pill, marker drag crossing a splitter band). Also called
    /// from the splitter hit bands, which occlude the root hitbox (so root's
    /// own listeners do not see moves over them). Returns true when something
    /// changed.
    pub(crate) fn root_mouse_move_core(
        &mut self,
        px_x: f32,
        px_y: f32,
        window_height: f32,
        platform: bool,
    ) -> bool {
        if matches!(self.drag, DragState::Marker { .. }) {
            // ⌘ (platform) suppresses snapping for marker drags, including
            // when the pointer crosses a splitter band.
            let snapping = self.ui.snapping && !platform;
            return self.marker_drag_move_core(f64::from(px_x), snapping);
        }
        if matches!(
            &self.drag,
            DragState::VerticalSplit { .. } | DragState::HorizontalSplit { .. }
        ) {
            return self.splitter_move_core(px_x, px_y, window_height);
        }
        match &self.drag {
            DragState::CaptionText { .. } => self.caption_text_drag_core(px_x, px_y),
            DragState::Slider { id, action, bounds } => {
                let ratio = slider_ratio_at(*bounds, px_x);
                self.ui.slider_draft = Some((id.to_string(), ratio));
                if let SliderAction::Caption(caption_action) = action {
                    // The original inspector's caption sliders call
                    // `setCaptionStyle(live: true)` while dragging: the
                    // snapshot (and the preview) follow the draft, and the
                    // editor's live session keeps it one undo step when the
                    // drag releases.
                    self.caption_slider_move_core(*caption_action, ratio);
                }
                true
            }
            DragState::Wheel { kind, bounds } => {
                let (wx, wy) = wheel_point_at(*bounds, px_x, px_y);
                self.ui.wheel_draft = Some((kind.key().to_string(), wx, wy));
                true
            }
            DragState::Reframe { .. } => self.reframe_move_core(px_x, px_y),
            DragState::TrackGain {
                track,
                start_x,
                start_db,
            } => {
                let db = track_gain_drag_db(*start_db, px_x - *start_x);
                self.ui.track_gain_preview = Some(state::TrackGainPreview {
                    track: *track,
                    gain_db: db,
                });
                true
            }
            _ => false,
        }
    }

    pub(crate) fn on_root_mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.ui.script_mode {
            return;
        }
        self.root_mouse_up_core(event.position.x, event.position.y);
        cx.notify();
    }

    /// The root mouse-up state machine without a GPUI context (also drives
    /// the tests): commits whatever non-lanes drag is active and leaves
    /// lane-owned drags alone for `lanes_up_core`.
    pub(crate) fn root_mouse_up_core(&mut self, x: Pixels, y: Pixels) {
        let px_x = f32::from(x);
        let px_y = f32::from(y);
        match std::mem::replace(&mut self.drag, DragState::None) {
            DragState::Slider { id, action, bounds } => {
                let ratio = slider_ratio_at(bounds, px_x);
                self.ui.slider_draft = None;
                let _ = id;
                if let SliderAction::Caption(caption_action) = action {
                    // A caption slider previewed live during the drag: the
                    // release applies the final value and closes the live
                    // session, so the whole drag is one undo step.
                    self.caption_slider_release_core(caption_action, ratio);
                } else {
                    let action = inspector::slider_action_value(action, ratio);
                    self.apply_inspector_action(action);
                }
            }
            DragState::Wheel { kind, bounds } => {
                let (wx, wy) = wheel_point_at(bounds, px_x, px_y);
                self.ui.wheel_draft = None;
                self.apply_inspector_action(InspectorAction::Wheel {
                    wheel: kind,
                    x: wx,
                    y: wy,
                });
            }
            // A crop drag ends wherever the button is released; the centre is
            // already updated from the last move.
            DragState::Reframe { .. } => {}
            DragState::TrackGain {
                track, start_db, ..
            } => {
                let db = self
                    .ui
                    .track_gain_preview
                    .take()
                    .map(|preview| preview.gain_db)
                    .unwrap_or(start_db);
                if (db - start_db).abs() <= 1e-9 {
                    // A press released inside the gesture's 3 pt slop is a
                    // click: it opens the pill's text field instead of
                    // committing a no-op (original `GainPill` tap).
                    self.begin_track_gain_edit_core(track, start_db);
                } else {
                    self.finish_track_gain_drag(track, start_db, db);
                }
            }
            // A marker drag released outside the ruler/lanes still finishes
            // here (the lanes/ruler handlers only see their own bounds).
            DragState::Marker { id, moved, .. } => {
                self.finish_marker_drag_core(id, moved);
            }
            DragState::VerticalSplit { .. } | DragState::HorizontalSplit { .. } => {}
            // The caption text drag already applied every move; releasing
            // just ends it (the selection stays as the last move left it).
            DragState::CaptionText { .. } => {}
            other => {
                self.drag = other;
            }
        }
    }

    // ---- export sheet crop drag ------------------------------------------

    /// The export sheet's crop preview as laid out by the last paint: the
    /// box bounds, the crop geometry and the two aspects, or `None` when the
    /// preview is not laid out or the output does not crop.
    fn reframe_layout(&self) -> Option<(Bounds<Pixels>, state::ReframeGeometry, (f64, f64))> {
        let bounds = (*self.ui.reframe_bounds.lock().ok()?)?;
        let snapshot = self.backend.snapshot();
        let probe = self
            .ui
            .export_opts
            .to_request(PathBuf::new(), false, fcpxml_export_enabled());
        let (out_w, out_h) = probe.output_size(snapshot.project_width, snapshot.project_height);
        if !probe.crops(snapshot.project_width, snapshot.project_height) {
            return None;
        }
        let pa = snapshot.project_width as f64 / snapshot.project_height.max(1) as f64;
        let oa = out_w as f64 / out_h.max(1) as f64;
        let geometry = state::reframe_geometry(
            pa,
            oa,
            state::EXPORT_PREVIEW_W,
            state::EXPORT_PREVIEW_H,
            self.ui.export_opts.reframe,
        );
        Some((bounds, geometry, (pa, oa)))
    }

    /// Mouse-down on the export sheet's crop window (the bright frame): a
    /// drag starts only inside the window, as in the original (the drag
    /// gesture sits on the frame, not the whole preview).
    pub(crate) fn on_reframe_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || self.ui.script_mode {
            return;
        }
        if self.reframe_down_core(f32::from(event.position.x), f32::from(event.position.y)) {
            cx.notify();
        }
    }

    /// Begins a crop drag at window coordinates `(x, y)`; true when the
    /// pointer is inside the crop window.
    pub(crate) fn reframe_down_core(&mut self, x: f32, y: f32) -> bool {
        let Some((bounds, geometry, (pa, oa))) = self.reframe_layout() else {
            return false;
        };
        let bx = x - f32::from(bounds.origin.x);
        let by = y - f32::from(bounds.origin.y);
        let (wx, wy, ww, wh) = geometry.window;
        if bx < wx || by < wy || bx > wx + ww || by > wy + wh {
            return false;
        }
        self.drag = DragState::Reframe {
            start: self.ui.export_opts.reframe,
            origin: (bx, by),
            project_aspect: pa,
            crop_aspect: oa,
        };
        true
    }

    /// Updates the crop centre for a pointer at window coordinates `(x, y)`
    /// while a crop drag is active (the original's `DragGesture` handler).
    pub(crate) fn reframe_move_core(&mut self, x: f32, y: f32) -> bool {
        let (start, origin, project_aspect, crop_aspect) = match self.drag {
            DragState::Reframe {
                start,
                origin,
                project_aspect,
                crop_aspect,
            } => (start, origin, project_aspect, crop_aspect),
            _ => return false,
        };
        let bounds = {
            let guard = self
                .ui
                .reframe_bounds
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let Some(bounds) = *guard else {
                return false;
            };
            bounds
        };
        let dx = f64::from(x - f32::from(bounds.origin.x)) - f64::from(origin.0);
        let dy = f64::from(y - f32::from(bounds.origin.y)) - f64::from(origin.1);
        self.ui.export_opts.reframe = state::drag_reframe_center(
            project_aspect,
            crop_aspect,
            state::EXPORT_PREVIEW_W,
            state::EXPORT_PREVIEW_H,
            start,
            dx,
            dy,
        );
        true
    }

    // ---- timeline mouse --------------------------------------------------

    fn lanes_local(&self, x: Pixels, y: Pixels) -> Option<(f64, f64, f32)> {
        let bounds = (*self.ui.lane_bounds.lock().ok()?)?;
        let lx = f32::from(x - bounds.origin.x) as f64;
        let ly = f32::from(y - bounds.origin.y) as f64 + INTERACTION_RULER_HEIGHT;
        let width = f32::from(bounds.size.width);
        Some((lx, ly, width))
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

    /// Ends skimming: the viewer returns to the playhead's frame and a skim
    /// scrub snippet still sounding is silenced.
    pub(crate) fn clear_skim(&mut self) {
        if self.ui.skim_time.take().is_some() {
            self.backend.with(|backend| backend.set_skim(None));
            self.backend.with(|backend| backend.stop_scrub());
        }
    }

    // ---- context menu, media delete, layout, track rename (issue 36) ----

    /// Opens the shared context menu at a window position; a new menu
    /// replaces any open one.
    pub(crate) fn open_context_menu_core(
        &mut self,
        kind: &'static str,
        x: f32,
        y: f32,
        items: Vec<crate::context_menu::MenuItem>,
    ) {
        // Only one popup owns the foreground: opening a context menu closes
        // the marker panel and the viewer zoom / tab menus, and settles an
        // open gain-pill edit (the inline track rename keeps its draft and
        // focus until Esc or blur, as its own Esc handling expects).
        self.close_marker_panel_core();
        if self.ui.track_gain_edit.is_some() {
            self.commit_track_gain_edit_core();
        }
        self.close_popups_core();
        self.ui.context_menu = Some(OpenMenu::new(kind, (x, y), items));
    }

    /// The Media panel's own menu (Add Text / Add Solid / Import Media… /
    /// View as ▸), opened by a right-click on its header, search row or
    /// empty space.
    pub(crate) fn open_panel_menu_core(&mut self, x: f32, y: f32) {
        let items = library::panel_menu_items(self.ui.media_layout);
        self.open_context_menu_core("panel", x, y, items);
    }

    pub(crate) fn close_context_menu_core(&mut self) {
        self.ui.context_menu = None;
    }

    /// Expands or collapses the submenu of the entry at `index`.
    pub(crate) fn toggle_submenu_core(&mut self, index: usize) {
        let Some(menu) = self.ui.context_menu.as_mut() else {
            return;
        };
        let has_submenu = matches!(
            menu.items.get(index),
            Some(crate::context_menu::MenuItem::Entry(entry)) if !entry.submenu.is_empty()
        );
        if !has_submenu {
            return;
        }
        menu.open_submenu = if menu.open_submenu == Some(index) {
            None
        } else {
            Some(index)
        };
        if let Ok(mut bounds) = menu.bounds.lock() {
            bounds.clear();
        }
    }

    /// Opens the Locate Folder dialog for a missing linked folder: the old
    /// path is remembered for the backend call and the path field takes the
    /// keyboard.
    pub(crate) fn start_locate_folder_core(&mut self, path: &str) {
        self.close_popups_core();
        self.ui.locate_folder = Some(path.to_string());
        self.ui.dialog = Some(DialogState {
            kind: DialogKind::LocateFolder,
            text: String::new(),
        });
        self.set_text_focus_core(TextFocus::DialogPath);
    }

    /// A finished import can create folders the Media panel cached as
    /// missing: refresh both folder caches (the backend already invalidates
    /// its own on import completion; this drops the panel's cache too).
    pub(crate) fn handle_imported_event_core(&mut self) {
        self.refresh_folder_status_core();
    }

    /// A folder-state refresh point: drops the Media panel's cached folder
    /// probes and asks the backend to re-probe linked folders on its next
    /// snapshot (folder switches, reloads/syncs and the tests).
    pub(crate) fn refresh_folder_status_core(&mut self) {
        self.ui.dir_cache.invalidate();
        self.backend
            .with(|backend| backend.invalidate_folder_status());
    }

    /// Reload Folder from Disk: starts scanning the folder and probing its
    /// items in the background (`Backend::reload_folder`); the outcome
    /// arrives as a `BackendEvent::Folder` (`FolderEvent::Reloaded` /
    /// `Failed`) and is handled by [`Self::handle_folder_event_core`].
    pub(crate) fn reload_folder_core(&mut self, path: &str) {
        self.refresh_folder_status_core();
        match self.backend.with(|backend| backend.reload_folder(path)) {
            Ok(()) => self.set_toast(i18n::t(Key::StatusReloadingFolder)),
            Err(error) => {
                eprintln!("editroom-app: reload folder failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusReloadFolderFailed), error));
            }
        }
    }

    /// The window came to the foreground: ask the backend to bring linked
    /// folders and media up to date with the disk in the background
    /// (original `didBecomeActive` → `syncFolders`).
    pub(crate) fn on_window_activated_core(&mut self) {
        self.refresh_folder_status_core();
        self.backend.with(|backend| backend.sync_folders());
    }

    /// One finished background folder job: updates the Media panel and shows
    /// the localized toast (warnings are listed; the applied changes stand).
    pub(crate) fn handle_folder_event_core(&mut self, event: crate::backend::FolderEvent) {
        use crate::backend::FolderEvent;
        // Every folder job result is a refresh point for the folder rows.
        self.refresh_folder_status_core();
        match event {
            FolderEvent::Synced { warnings } => {
                if !warnings.is_empty() {
                    self.set_toast(crate::tf!(
                        i18n::t(Key::StatusFolderSyncedWarnings),
                        warnings.join("; ")
                    ));
                }
                self.normalize_media_folder_core();
                self.clear_gone_library_selection_core();
            }
            FolderEvent::Reloaded { warnings, .. } => {
                if warnings.is_empty() {
                    self.set_toast(i18n::t(Key::StatusFolderReloaded));
                } else {
                    self.set_toast(crate::tf!(
                        i18n::t(Key::StatusFolderReloadedWarnings),
                        warnings.join("; ")
                    ));
                }
                self.normalize_media_folder_core();
                self.clear_gone_library_selection_core();
            }
            FolderEvent::Located { old, new, warnings } => {
                let new_text = editroom_project::folders::standardized_path(&new.to_string_lossy());
                // The Media panel stays inside the folder at the same place
                // when it moved with it (original relinkFolder).
                if let Some(open) = self.ui.media_folder.clone()
                    && let Some(moved) = relocate_open_folder(&old, &new_text, &open)
                {
                    self.ui.media_folder = Some(moved);
                }
                self.normalize_media_folder_core();
                self.clear_gone_library_selection_core();
                if warnings.is_empty() {
                    self.set_toast(crate::tf!(i18n::t(Key::StatusFolderLocated), new_text));
                } else {
                    self.set_toast(crate::tf!(
                        i18n::t(Key::StatusFolderLocatedWarnings),
                        new_text,
                        warnings.join("; ")
                    ));
                }
            }
            FolderEvent::Failed { reload, error } => {
                if reload {
                    self.set_toast(crate::tf!(i18n::t(Key::StatusReloadFolderFailed), error));
                } else {
                    self.set_toast(crate::tf!(i18n::t(Key::StatusLocateFolderFailed), error));
                }
            }
        }
    }

    /// Drops the library selection when the selected item left the library
    /// (e.g. a sync removed a file deleted from a linked folder).
    fn clear_gone_library_selection_core(&mut self) {
        if let Some(selected) = self.ui.selected_library
            && !self
                .backend
                .snapshot()
                .library
                .iter()
                .any(|item| item.id == selected)
        {
            self.ui.selected_library = None;
        }
    }

    /// Reload from Disk for one library item: reloads its file metadata and
    /// reports the outcome. Nothing reloaded (e.g. the file is missing) is
    /// not reported as a success; failures show the error.
    pub(crate) fn reload_asset_core(&mut self, id: u64) {
        match self.backend.with(|backend| backend.reload_assets(&[id])) {
            Ok(0) => self.clear_toast(),
            Ok(_) => self.set_toast(i18n::t(Key::StatusReloaded)),
            Err(error) => {
                self.set_toast(crate::tf!(i18n::t(Key::StatusReloadFailed), error));
            }
        }
    }

    /// Delete on a library item: deletes at once when no timeline clip uses
    /// it, otherwise opens the confirmation panel (the original's alert).
    pub(crate) fn delete_asset_or_confirm_core(&mut self, id: u64) {
        let snapshot = self.backend.snapshot();
        let Some(item) = snapshot.library.iter().find(|item| item.id == id) else {
            return;
        };
        if item.used_clips == 0 {
            self.perform_delete_core(DeleteTarget::Asset(id));
        } else {
            self.ui.pending_delete = Some(DeleteConfirm {
                target: DeleteTarget::Asset(id),
                name: item.name.clone(),
                used_clips: item.used_clips,
            });
        }
    }

    /// Delete Folder: counts the timeline clips using the folder's items
    /// (linked pairs as one); asks first when there are any.
    pub(crate) fn delete_folder_or_confirm_core(&mut self, path: &str) {
        let snapshot = self.backend.snapshot();
        let tree = library::media_tree(&snapshot.folders, &snapshot.library);
        let used_clips: usize = snapshot
            .library
            .iter()
            .filter(|item| {
                tree.folder_of_path(&item.path)
                    .is_some_and(|at| editroom_project::Folder::contains(path, at))
            })
            .map(|item| item.used_clips)
            .sum();
        let name = editroom_project::Folder::new(path.to_string()).name();
        if used_clips == 0 {
            self.perform_delete_core(DeleteTarget::Folder(path.to_string()));
        } else {
            self.ui.pending_delete = Some(DeleteConfirm {
                target: DeleteTarget::Folder(path.to_string()),
                name,
                used_clips,
            });
        }
    }

    /// Runs the delete the confirmation panel (or a direct Delete) settled
    /// on; one backend call (one undo step).
    pub(crate) fn perform_delete_core(&mut self, target: DeleteTarget) {
        let result = match &target {
            DeleteTarget::Asset(id) => self
                .backend
                .with(|backend| backend.remove_assets(&[*id]))
                .map(|_| ()),
            DeleteTarget::Folder(path) => self
                .backend
                .with(|backend| backend.remove_folder(path))
                .map(|_| ()),
        };
        match result {
            Ok(()) => {
                if let DeleteTarget::Asset(id) = target
                    && self.ui.selected_library == Some(id)
                {
                    self.ui.selected_library = None;
                }
                self.normalize_media_folder_core();
                self.clear_toast();
            }
            Err(error) => {
                eprintln!("editroom-app: delete media failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusRemoveFailed), error));
            }
        }
    }

    /// The confirmation panel's Delete: deletes what it was asking about.
    pub(crate) fn confirm_delete_core(&mut self) {
        if let Some(pending) = self.ui.pending_delete.take() {
            self.perform_delete_core(pending.target);
        }
    }

    /// Backs the open Media folder up to the nearest ancestor that still
    /// exists (the original walks up when the open folder disappears).
    pub(crate) fn normalize_media_folder_core(&mut self) {
        self.refresh_folder_status_core();
        let Some(open) = self.ui.media_folder.clone() else {
            return;
        };
        let snapshot = self.backend.snapshot();
        let tree = library::media_tree(&snapshot.folders, &snapshot.library);
        if tree.exists(&open) {
            return;
        }
        let mut current = open;
        while let Some(parent) = Path::new(&current)
            .parent()
            .and_then(|parent| parent.to_str())
            .map(str::to_owned)
        {
            if parent.is_empty() {
                break;
            }
            if tree.exists(&parent) {
                self.ui.media_folder = Some(parent);
                return;
            }
            current = parent;
        }
        self.ui.media_folder = None;
    }

    /// The Media header's back button: up one folder (or to the top).
    pub(crate) fn library_folder_up_core(&mut self) {
        let Some(open) = self.ui.media_folder.clone() else {
            return;
        };
        self.refresh_folder_status_core();
        let snapshot = self.backend.snapshot();
        let tree = library::media_tree(&snapshot.folders, &snapshot.library);
        let trail = tree.trail(&open);
        self.ui.media_folder = trail
            .len()
            .checked_sub(2)
            .and_then(|index| trail.get(index).cloned());
        self.ui.selected_library = None;
    }

    /// Writes `app.mediaLayout` (the layout switch and panel menu) and syncs
    /// the UI; a failed write is shown, never swallowed.
    fn write_media_layout_core(&mut self, value: &str) {
        let key = editroom_settings::keys::app::MEDIA_LAYOUT;
        let result = editroom_settings::Settings::current()
            .set(key, editroom_settings::Value::String(value.to_string()));
        match result {
            Ok(()) => {
                self.sync_settings_from_file();
                self.set_toast(crate::tf!(i18n::t(Key::StatusSettingEqual), key, value));
            }
            Err(error) => {
                eprintln!("editroom-app: setting {key}: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusSettingError), key, error));
            }
        }
    }

    /// Starts editing a track's name in its header (double-click or the
    /// menu's Name / Rename Track…): seeds the draft and gives the keyboard.
    pub(crate) fn start_track_rename_core(&mut self, id: u64) {
        // Already editing this track: keep the draft (a second double-click
        // on the inline editor must not reset it to the saved name) and make
        // sure the editor still has the keyboard.
        if self.ui.renaming_track == Some(id) {
            self.set_text_focus_core(TextFocus::TrackName);
            return;
        }
        // Switching to another track keeps what was typed on the first one.
        if self.ui.renaming_track.is_some() {
            self.commit_track_rename_core();
        }
        let name = self
            .backend
            .snapshot()
            .timeline
            .tracks
            .iter()
            .find(|track| track.id == id)
            .and_then(|track| track.name.clone())
            .unwrap_or_default();
        self.ui.renaming_track = Some(id);
        self.ui.track_name = name;
        if let Ok(mut bounds) = self.ui.track_name_bounds.lock() {
            *bounds = None;
        }
        self.set_text_focus_core(TextFocus::TrackName);
    }

    /// Double-click on a track header's label: starts editing its name —
    /// unless that track is already being edited (double-clicking the inline
    /// editor itself keeps the draft).
    pub(crate) fn track_label_double_click_core(&mut self, id: u64) {
        if self.ui.renaming_track == Some(id) {
            return;
        }
        self.start_track_rename_core(id);
    }

    /// Keeps the typed track name (Enter or losing focus): trims it, an
    /// empty draft clears the name, and an unchanged name records no undo.
    pub(crate) fn commit_track_rename_core(&mut self) {
        if self.ui.text_focus == TextFocus::TrackName {
            self.ui.text_focus = TextFocus::None;
        }
        if let Ok(mut bounds) = self.ui.track_name_bounds.lock() {
            *bounds = None;
        }
        let Some(id) = self.ui.renaming_track.take() else {
            self.ui.track_name.clear();
            return;
        };
        let draft = std::mem::take(&mut self.ui.track_name);
        let current = self
            .backend
            .snapshot()
            .timeline
            .tracks
            .iter()
            .find(|track| track.id == id)
            .and_then(|track| track.name.clone());
        let trimmed = draft.trim();
        let next = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        if current != next {
            self.rename_track_core(id, trimmed);
        }
    }

    /// Esc cancels the inline track name edit, keeping the old name.
    pub(crate) fn cancel_track_rename_core(&mut self) {
        self.ui.renaming_track = None;
        self.ui.track_name.clear();
        if self.ui.text_focus == TextFocus::TrackName {
            self.ui.text_focus = TextFocus::None;
        }
        if let Ok(mut bounds) = self.ui.track_name_bounds.lock() {
            *bounds = None;
        }
    }

    /// Renames (or with an empty name clears) a track through the backend
    /// (one undo step).
    pub(crate) fn rename_track_core(&mut self, id: u64, name: &str) {
        match self.backend.with(|backend| backend.rename_track(id, name)) {
            Ok(()) => self.clear_toast(),
            Err(error) => {
                eprintln!("editroom-app: rename track failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusTrackRenameFailed), error));
            }
        }
    }

    /// Sets (or with `None` clears) an audio track's duck target and/or
    /// amount through the backend (one undo step).
    pub(crate) fn duck_track_core(&mut self, track: u64, under: Option<u64>, amount: Option<f64>) {
        match self
            .backend
            .with(|backend| backend.set_duck(track, under, amount))
        {
            Ok(()) => self.clear_toast(),
            Err(error) => {
                eprintln!("editroom-app: duck track failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusDuckFailed), error));
            }
        }
    }

    // ---- marker panel and drag -------------------------------------------

    /// Opens the marker panel for `id` (original `showMarkerPanel` /
    /// `MarkerPanel.onAppear`): selects it, seeds the name field from its
    /// current name and gives the field the keyboard. `false` when the
    /// marker is gone.
    pub(crate) fn open_marker_panel_core(&mut self, id: editroom_editor::MarkerId) -> bool {
        if self.popups_blocked_by_modal() {
            return false;
        }
        let Some(marker) = self
            .backend
            .with(|backend| backend.timeline())
            .and_then(|timeline| timeline.markers.into_iter().find(|m| m.id == id))
        else {
            return false;
        };
        // Opening the marker panel takes the foreground: popup menus close.
        self.close_popups_core();
        // Switching markers closes the previous marker's live name edit so
        // the two renames are separate undo steps.
        if self.ui.editing_marker.is_some_and(|current| current != id) {
            self.backend.with(|backend| backend.end_live_edit());
        }
        self.ui.selected_marker = Some(id);
        self.ui.editing_marker = Some(id);
        self.ui.marker_name = marker.name;
        self.ui.marker_live_edit_at = None;
        // Through the shared focus switch, so an open inline track rename
        // commits first instead of silently losing its draft.
        self.set_text_focus_core(TextFocus::MarkerName);
        true
    }

    /// Moves the keyboard to `focus`: leaving the marker name field (and
    /// opening a dialog, export sheet or side panel, which move focus too)
    /// closes the marker panel first so its live edit commits and no stale
    /// panel or bounds survive under the new focus. Leaving the gain pill's
    /// text field commits it (original `GainPill` blur commits).
    fn set_text_focus_core(&mut self, focus: TextFocus) {
        // Leaving the inline track name editor keeps what was typed.
        if focus != TextFocus::TrackName && self.ui.renaming_track.is_some() {
            self.commit_track_rename_core();
        }
        // Leaving the gain pill's text field commits it (original `GainPill`
        // blur commits).
        if focus != TextFocus::TrackGain && self.ui.track_gain_edit.is_some() {
            self.commit_track_gain_edit_core();
        }
        if focus != TextFocus::MarkerName && self.ui.editing_marker.is_some() {
            self.close_marker_panel_core();
        }
        // Leaving the caption text field commits what was typed (original
        // CaptionTextField blur → commit) and drops any caption selection
        // drag: if the release was lost (outside the window or over an
        // occluding band) the 33 ms auto-scroll tick must not keep moving
        // the caret without focus (review P2-1).
        if focus != TextFocus::CaptionText && self.ui.text_focus == TextFocus::CaptionText {
            self.commit_caption_text_edit_core();
            if matches!(self.drag, DragState::CaptionText { .. }) {
                self.drag = DragState::None;
            }
        }
        self.ui.text_focus = focus;
    }

    /// Closes the marker panel (Esc / Enter / a click elsewhere / deleting
    /// the marker): commits the open live name edit (original `commitLive`).
    pub(crate) fn close_marker_panel_core(&mut self) {
        if self.ui.editing_marker.take().is_some() {
            self.backend.with(|backend| backend.end_live_edit());
        }
        self.ui.marker_live_edit_at = None;
        if self.ui.text_focus == TextFocus::MarkerName {
            self.ui.text_focus = TextFocus::None;
        }
        self.ui.marker_name.clear();
        if let Ok(mut bounds) = self.ui.marker_panel_bounds.lock() {
            *bounds = None;
        }
    }

    /// Drops the panel's transient state without touching the backend (the
    /// marker or the whole document went away).
    fn clear_marker_panel_state(&mut self) {
        if let Some(id) = self.ui.editing_marker.take()
            && self.ui.selected_marker == Some(id)
        {
            self.ui.selected_marker = None;
        }
        self.ui.marker_live_edit_at = None;
        if self.ui.text_focus == TextFocus::MarkerName {
            self.ui.text_focus = TextFocus::None;
        }
        self.ui.marker_name.clear();
        if let Ok(mut bounds) = self.ui.marker_panel_bounds.lock() {
            *bounds = None;
        }
    }

    /// Keeps the panel in step with the document: a marker that disappeared
    /// (undo, delete, clear, another project) closes the panel; the name
    /// field follows the document (including undo/redo of a live rename).
    /// Returns the current marker's view id while the panel stays open.
    pub(crate) fn sync_marker_panel_from_snapshot(
        &mut self,
        snapshot: &WorkspaceView,
    ) -> Option<u64> {
        let id = self.ui.editing_marker?;
        let view = self.backend.with(|backend| backend.marker_view_id(id));
        let Some(marker) = view.and_then(|view| {
            snapshot
                .timeline
                .markers
                .iter()
                .find(|marker| marker.id == view)
        }) else {
            self.clear_marker_panel_state();
            return None;
        };
        // Live renames update the document on every keystroke, so the
        // document's name is also the fresh name after undo/redo.
        self.ui.marker_name = marker.name.clone();
        view
    }

    /// Typing in the marker name field renames the marker live (original
    /// `MarkerPanel.onChange` → `renameMarker`); the editor coalesces the
    /// consecutive renames into one undo step until the field closes or
    /// `tick_marker_idle_commit` sees 0.8 s of quiet.
    fn sync_marker_name_edit(&mut self) {
        let Some(id) = self.ui.editing_marker else {
            return;
        };
        let name = self.ui.marker_name.clone();
        match self
            .backend
            .with(|backend| backend.rename_marker(id, &name))
        {
            Ok(()) => self.ui.marker_live_edit_at = Some(std::time::Instant::now()),
            Err(error) => eprintln!("editroom-app: rename marker failed: {error}"),
        }
    }

    /// The live marker rename's idle auto-commit (`now` injected so the
    /// test does not sleep): once 0.8 s passed since the last keystroke in
    /// the marker name field, the open live edit is committed as one undo
    /// step (original `EditorModel.live(autoCommit: true)` →
    /// `commitLive()`), so the next keystroke opens a new step. Returns
    /// true when it committed.
    pub(crate) fn tick_marker_idle_commit(&mut self, now: std::time::Instant) -> bool {
        let Some(at) = self.ui.marker_live_edit_at else {
            return false;
        };
        if now.saturating_duration_since(at) < MARKER_LIVE_COMMIT_IDLE {
            return false;
        }
        self.ui.marker_live_edit_at = None;
        if self.ui.editing_marker.is_none() {
            return false;
        }
        self.backend.with(|backend| backend.end_live_edit());
        true
    }

    /// Picks one of the six marker tints for the panel's marker (one undo
    /// step, original `updateMarker`).
    pub(crate) fn set_marker_tint_core(&mut self, tint: u8) {
        let Some(id) = self.ui.editing_marker else {
            return;
        };
        if let Err(error) = self
            .backend
            .with(|backend| backend.set_marker_tint(id, tint))
        {
            eprintln!("editroom-app: set marker tint failed: {error}");
        }
    }

    /// A marker row clicked in the panel: seek to it and switch the panel to
    /// it (original `MarkerRow`'s action: `seek` + `editingMarker = m.id`).
    pub(crate) fn select_marker_row_core(&mut self, view: u64) -> bool {
        let Some(id) = self.backend.with(|backend| backend.marker_id(view)) else {
            return false;
        };
        let Some(marker) = self
            .backend
            .with(|backend| backend.timeline())
            .and_then(|timeline| timeline.markers.into_iter().find(|m| m.id == id))
        else {
            return false;
        };
        self.backend.with(|backend| backend.seek(marker.time));
        self.open_marker_panel_core(id)
    }

    /// Deletes a marker (⌫ on the selected marker or the panel's delete
    /// button) and closes the panel when it was the one being edited.
    pub(crate) fn delete_marker_core(&mut self, id: editroom_editor::MarkerId) {
        match self.backend.with(|backend| backend.delete_marker(id)) {
            Ok(()) => self.set_toast(i18n::t(Key::StatusMarkerDeleted)),
            Err(error) => {
                eprintln!("editroom-app: delete marker failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusDeleteMarkerFailed), error));
            }
        }
        if self.ui.editing_marker == Some(id) {
            self.close_marker_panel_core();
        }
        if self.ui.selected_marker == Some(id) {
            self.ui.selected_marker = None;
        }
    }

    /// A marker flag pressed on the ruler (original `Drag.marker`).
    fn begin_marker_drag_core(
        &mut self,
        id: editroom_editor::MarkerId,
        window_x: f64,
        view_x: f64,
        width: f32,
    ) {
        // A new press starts a new live session: commit any leftover live
        // edit (e.g. a mouse-up lost off-window) so the drag is its own step.
        self.ui.marker_live_edit_at = None;
        self.backend.with(|backend| backend.end_live_edit());
        self.drag = DragState::Marker {
            id,
            start_x: window_x,
            origin_x: (window_x - view_x) as f32,
            width,
            moved: false,
        };
    }

    /// Pointer move while a marker flag is held: past 3 px it is a drag —
    /// the marker follows the pointer on the frame grid, snapping within
    /// 6 px to the timeline's targets (its own time excluded) and the
    /// playhead (original `TimelineCanvas.handleDrag` `.marker`). Every move
    /// is one live edit; the release commits one undo step.
    fn marker_drag_move_core(&mut self, window_x: f64, snapping: bool) -> bool {
        let (id, origin_x, width) = match &mut self.drag {
            DragState::Marker {
                id,
                start_x,
                origin_x,
                width,
                moved,
            } => {
                if !*moved && (window_x - *start_x).abs() < MARKER_DRAG_THRESHOLD {
                    return false;
                }
                *moved = true;
                (*id, *origin_x, *width)
            }
            _ => return false,
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return false;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let mut t = geometry.time(window_x - f64::from(origin_x)).max(0.0);
        if snapping {
            let own = snapshot
                .markers
                .iter()
                .find(|marker| marker.id == id)
                .map(|marker| marker.time);
            let mut targets: Vec<f64> = snap_targets(&snapshot, &[])
                .into_iter()
                .filter(|target| own.is_none_or(|own| (target - own).abs() > 1e-9))
                .collect();
            targets.push(self.playhead_for());
            if let Some((snapped, _)) = geometry.snap_within(t, &targets, FINE_SNAP_PIXELS) {
                t = snapped;
            }
        }
        let snapped = snap_frame(snapshot.fps, t);
        if let Err(error) = self
            .backend
            .with(|backend| backend.move_marker(id, snapped))
        {
            eprintln!("editroom-app: move marker failed: {error}");
            return false;
        }
        true
    }

    /// A marker drag released: a drag commits its live edits (one undo
    /// step); a click (no drag) seeks to the marker and opens its panel
    /// (original `TimelineCanvas.mouseUp` `.marker`).
    fn finish_marker_drag_core(&mut self, id: editroom_editor::MarkerId, moved: bool) {
        if moved {
            self.backend.with(|backend| backend.end_live_edit());
            return;
        }
        let Some(marker) = self
            .backend
            .with(|backend| backend.timeline())
            .and_then(|timeline| timeline.markers.into_iter().find(|m| m.id == id))
        else {
            return;
        };
        self.backend.with(|backend| backend.seek(marker.time));
        self.set_toast(crate::tf!(i18n::t(Key::StatusMarkerSelected), marker.name));
        self.open_marker_panel_core(id);
    }

    /// Mouse-down anywhere in the window: a click outside the marker panel
    /// closes it (the original's transient popover); clicks inside keep it
    /// open for its own controls. Runs in the bubble phase, after the
    /// timeline handlers (which only set up a press or drag).
    pub(crate) fn on_root_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || self.ui.script_mode {
            return;
        }
        self.root_mouse_down_core(event.position.x, event.position.y);
        cx.notify();
    }

    /// [`Workspace::on_root_mouse_down`] without the GPUI types (tests).
    pub(crate) fn root_mouse_down_core(&mut self, x: Pixels, y: Pixels) {
        // A click anywhere outside the inline editor keeps the typed track
        // name (losing focus); a click inside it keeps editing.
        if self.ui.text_focus == TextFocus::TrackName {
            let inside_editor = self
                .ui
                .track_name_bounds
                .lock()
                .ok()
                .and_then(|bounds| *bounds)
                .is_some_and(|bounds| point_in(bounds, x, y));
            if !inside_editor {
                self.commit_track_rename_core();
            }
        }
        // Caption fields (issue 35): a click outside the focused caption
        // text / font / colour field blurs it — the text field commits what
        // was typed (its own press is inside its recorded bounds; an Apply
        // button stops propagation so its row's draft survives the click),
        // font and colour drop focus so a later Apply or style edit never
        // reads a stale buffer.
        //
        // A press in the timeline (lanes or ruler) is left to those handlers:
        // `lanes_down_clicks_core` / `ruler_down_core` commit and clear an
        // older field themselves, and a caption double-click focuses the text
        // field during that same mouse-down — blurring here, after the lanes
        // handler has run (bubble order), would immediately clear the focus
        // and draft it just set.
        let in_timeline = [&self.ui.lane_bounds, &self.ui.ruler_bounds]
            .into_iter()
            .any(|slot| {
                slot.lock()
                    .ok()
                    .and_then(|bounds| *bounds)
                    .is_some_and(|bounds| point_in(bounds, x, y))
            });
        if !in_timeline
            && matches!(
                self.ui.text_focus,
                TextFocus::CaptionText | TextFocus::CaptionColor
            )
        {
            let key = match self.ui.text_focus {
                TextFocus::CaptionText => "caption-text-field",
                TextFocus::CaptionColor => match self.ui.caption_color_target {
                    CaptionColorTarget::Text => "caption-text-color-field",
                    CaptionColorTarget::Highlight => "caption-highlight-color-field",
                    CaptionColorTarget::Outline => "caption-outline-color-field",
                    CaptionColorTarget::Shadow => "caption-shadow-color-field",
                },
                _ => "",
            };
            let inside = self
                .ui
                .caption_field_bounds
                .lock()
                .ok()
                .and_then(|bounds| bounds.get(key).copied())
                .is_some_and(|bounds| point_in(bounds, x, y));
            if !inside {
                // set_text_focus_core commits an open caption text edit
                // (blur commits) and clears the focus.
                self.set_text_focus_core(TextFocus::None);
            }
        }
        // The caption font / colour palettes close on a click outside their
        // card and their anchor button (inside stays open for the rows; the
        // font button's own click toggles it).
        if self.ui.caption_font_picker_open {
            let inside_card = self
                .ui
                .caption_font_picker_bounds
                .lock()
                .ok()
                .and_then(|bounds| *bounds)
                .is_some_and(|bounds| point_in(bounds, x, y));
            let inside_button = self
                .ui
                .caption_field_bounds
                .lock()
                .ok()
                .and_then(|bounds| bounds.get("caption-font-picker").copied())
                .is_some_and(|bounds| point_in(bounds, x, y));
            if !inside_card && !inside_button {
                self.close_caption_font_picker_core();
            }
        }
        if let Some(target) = self.ui.caption_color_picker {
            let inside_card = self
                .ui
                .caption_color_picker_bounds
                .lock()
                .ok()
                .and_then(|bounds| *bounds)
                .is_some_and(|bounds| point_in(bounds, x, y));
            let swatch_key = caption_swatch_key(target);
            let inside_swatch = self
                .ui
                .caption_field_bounds
                .lock()
                .ok()
                .and_then(|bounds| bounds.get(swatch_key).copied())
                .is_some_and(|bounds| point_in(bounds, x, y));
            if !inside_card && !inside_swatch {
                self.close_caption_color_picker_core();
            }
        }
        // A click anywhere else commits an open gain-pill text edit (the
        // pill's own press stops propagation, so it never reaches here).
        if self.ui.track_gain_edit.is_some() {
            self.commit_track_gain_edit_core();
        }
        // A click outside an open popup menu closes it.
        if self.ui.viewer_zoom_menu_open {
            let inside = self
                .ui
                .viewer_zoom_menu_bounds
                .lock()
                .ok()
                .and_then(|bounds| *bounds)
                .is_some_and(|bounds| point_in(bounds, x, y));
            if !inside {
                self.close_viewer_zoom_menu_core();
            }
        }
        if self.ui.tab_menu.is_some() {
            let inside = self
                .ui
                .tab_menu_bounds
                .lock()
                .ok()
                .and_then(|bounds| *bounds)
                .is_some_and(|bounds| point_in(bounds, x, y));
            if !inside {
                self.close_tab_menu_core();
            }
        }
        // A click outside the open context menu closes it (inside keeps it
        // open for its rows' own click handlers).
        let menu_inside = self
            .ui
            .context_menu
            .as_ref()
            .and_then(|menu| {
                menu.bounds
                    .lock()
                    .ok()
                    .map(|bounds| crate::context_menu::point_in_any(&bounds, x, y))
            })
            .unwrap_or(false);
        if !menu_inside {
            self.close_context_menu_core();
        }
        if self.ui.editing_marker.is_none() {
            return;
        }
        let inside = self
            .ui
            .marker_panel_bounds
            .lock()
            .ok()
            .and_then(|bounds| *bounds)
            .is_some_and(|bounds| point_in(bounds, x, y));
        if !inside {
            self.close_marker_panel_core();
        }
    }

    /// A right-click anywhere: closes an open context menu when the click is
    /// outside its painted bounds. A right-click that just opened a menu has
    /// recorded no bounds yet (empty), so its own handler's menu survives.
    pub(crate) fn on_root_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        self.root_right_mouse_down_core(event.position.x, event.position.y);
        cx.notify();
    }

    pub(crate) fn root_right_mouse_down_core(&mut self, x: Pixels, y: Pixels) {
        let Some(menu) = &self.ui.context_menu else {
            return;
        };
        let bounds = menu
            .bounds
            .lock()
            .ok()
            .map(|bounds| bounds.clone())
            .unwrap_or_default();
        if !bounds.is_empty() && !crate::context_menu::point_in_any(&bounds, x, y) {
            self.close_context_menu_core();
        }
    }

    pub(crate) fn on_lanes_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left || self.ui.script_mode {
            return;
        }
        self.lanes_down_clicks_core(
            event.position.x,
            event.position.y,
            event.modifiers.shift,
            event.modifiers.platform,
            event.click_count,
        );
        cx.notify();
    }

    /// A right-click on the lanes: on the caption track it opens the
    /// caption block / row menu (`TimelineCanvas.menu(for:)`,
    /// `TimelineCanvas.swift:1156–1170`); elsewhere the click bubbles to
    /// the root's menu-closing handler as before.
    pub(crate) fn on_lanes_right_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.button != MouseButton::Right || self.ui.script_mode {
            return;
        }
        if self.lanes_right_down_core(event.position.x, event.position.y) {
            cx.notify();
        }
    }

    /// The caption row's right-click state machine without a GPUI context
    /// (also drives the tests and the script driver). Returns true when a
    /// menu was opened.
    pub(crate) fn lanes_right_down_core(&mut self, x: Pixels, y: Pixels) -> bool {
        let Some((lx, ly, width)) = self.lanes_local(x, y) else {
            return false;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return false;
        };
        let geometry = self.geometry_for(&snapshot, width);
        if !geometry.in_caption_row(ly) {
            return false;
        }
        let view = self.backend.snapshot();
        let blocks = view.captions.blocks.clone();
        let hit = caption_hit(&geometry, &blocks, lx, ly).cloned();
        let items = if let Some(block) = hit {
            // Original: a right-click on a block that is not picked picks it
            // alone (`selectCaptions([b.id])`); an already picked block keeps
            // a multi-selection (the Delete label turns plural).
            if !self.ui.caption_selection.contains(&block.id) {
                self.select_captions_core(vec![block.id.clone()]);
            }
            let count = self.ui.caption_selection.len();
            crate::timeline::track_header::caption_block_menu_items(
                &block.id,
                block.clip_id,
                view.captions.hidden,
                count,
            )
        } else {
            crate::timeline::track_header::caption_menu_items(view.captions.hidden)
        };
        self.open_context_menu_core("caption", f32::from(x), f32::from(y), items);
        true
    }

    /// A press on the caption track (`TimelineCanvas.swift:561–585`): a
    /// caption hit picks it (⇧ toggles), a double-click picks it alone and
    /// requests the checker's text field, and a drag from a block or from
    /// empty track boxes in more captions (never moving them).
    fn caption_row_down_core(
        &mut self,
        geometry: &TimelineGeometry,
        lx: f64,
        ly: f64,
        shift: bool,
        click_count: usize,
    ) {
        let view = self.backend.snapshot();
        let blocks = view.captions.blocks;
        let hit = caption_hit(geometry, &blocks, lx, ly);
        let origin = (
            lx + geometry.scroll_x,
            ly - INTERACTION_RULER_HEIGHT + geometry.scroll_y,
        );
        if let Some(block) = hit {
            let id = block.id.clone();
            if shift {
                let mut picked = self.ui.caption_selection.clone();
                if let Some(i) = picked.iter().position(|picked| picked == &id) {
                    picked.remove(i);
                } else {
                    picked.push(id.clone());
                }
                self.select_captions_core(picked);
            } else {
                self.select_captions_core(vec![id.clone()]);
            }
            if click_count >= 2 {
                self.request_caption_edit_core(&id);
                self.take_caption_edit_request_core();
            } else {
                // Captions don't move, so a drag from one boxes in more
                // (⇧ keeps what was picked; otherwise the box starts over
                // from this one).
                let base = if shift {
                    self.ui.caption_selection.clone()
                } else {
                    Vec::new()
                };
                self.drag = DragState::CaptionMarquee { origin, base };
            }
        } else {
            if !shift {
                self.select_captions_core(Vec::new());
            }
            let base = self.ui.caption_selection.clone();
            self.drag = DragState::CaptionMarquee { origin, base };
        }
    }

    /// A pointer move in a caption marquee: every block the box (in content
    /// coordinates) touches joins the base selection
    /// (`TimelineCanvas.swift:735–748`).
    fn caption_marquee_move_core(
        &mut self,
        geometry: &TimelineGeometry,
        origin: (f64, f64),
        base: Vec<String>,
        lx: f64,
        ly: f64,
    ) {
        let current = (
            lx + geometry.scroll_x,
            ly - INTERACTION_RULER_HEIGHT + geometry.scroll_y,
        );
        let boxed = editroom_editor::interaction::Rect {
            x: origin.0.min(current.0),
            y: origin.1.min(current.1),
            width: (current.0 - origin.0).abs(),
            height: (current.1 - origin.1).abs(),
        };
        let view = self.backend.snapshot();
        let mut ids = base;
        for block in &view.captions.blocks {
            if let Some(rect) = geometry.caption_rect_content(block.start, block.end)
                && rect.intersects(&boxed)
                && !ids.contains(&block.id)
            {
                ids.push(block.id.clone());
            }
        }
        if ids != self.ui.caption_selection {
            self.select_captions_core(ids);
        }
    }

    pub(crate) fn lanes_down_core(&mut self, x: Pixels, y: Pixels, shift: bool, platform: bool) {
        self.lanes_down_clicks_core(x, y, shift, platform, 1);
    }

    /// [`Workspace::lanes_down_core`] plus the mouse-down's click count: a
    /// second click on an audio clip's gain line resets its gain to 0 dB
    /// instead of starting a drag (original `TimelineCanvas.swift:626-631`).
    pub(crate) fn lanes_down_clicks_core(
        &mut self,
        x: Pixels,
        y: Pixels,
        shift: bool,
        platform: bool,
        click_count: usize,
    ) {
        if self.ui.text_focus == TextFocus::TrackName {
            self.commit_track_rename_core();
        }
        self.close_marker_panel_core();
        self.set_text_focus_core(TextFocus::None);
        self.ui.selected_marker = None;
        self.ui.hover_gain = None;
        self.ui.ripple_preview = None;
        self.ui.fade_preview = None;
        self.ui.fade_drag_in = None;
        self.ui.drag_bubble_moved = false;
        self.ui.gain_preview = None;
        self.ui.track_gain_preview = None;
        self.clear_skim();
        let Some((lx, ly, width)) = self.lanes_local(x, y) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            self.set_toast(i18n::t(Key::StatusNoProjectTimeline));
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let playhead = self.playhead_for();
        let point = (lx, ly);
        let pointer_time = geometry.time(lx);

        // The caption track: pick captions (⇧ adds); a double-click goes to
        // one to retype it (TimelineCanvas.swift:561–585). Handled before
        // the cut tool, like the original.
        if geometry.in_caption_row(ly) {
            self.caption_row_down_core(&geometry, lx, ly, shift, click_count);
            return;
        }

        if self.ui.tool == Tool::Cut {
            let snapping = self.ui.snapping && !platform;
            if let Some((clip, at)) = cut_at_with(&snapshot, &geometry, point, playhead, snapping)
                && let Err(error) = self.backend.with(|backend| backend.split_clip(clip, at))
            {
                eprintln!("editroom-app: split failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusSplitFailed), error));
            }
            return;
        }

        let hit = hit_test(&geometry, &snapshot, point, playhead);
        match hit {
            HitTarget::Clip { clip } => {
                self.backend
                    .with(|backend| backend.apply_click(clip, shift));
                // Picking a clip releases any picked captions (the original
                // `selection` observer, EditorModel.swift:69).
                self.release_captions_core();
                let selection = self.backend.with(|backend| backend.selection());
                if !shift && selection.contains(&clip) {
                    let group = selectable_group(&snapshot, &selection);
                    self.drag = DragState::Move {
                        clips: group,
                        origin_time: pointer_time,
                        moved: false,
                    };
                }
            }
            HitTarget::FadeHandle { clip, edge } => {
                // Like the original (TimelineCanvas.swift:626-627), grabbing
                // a fade dot does not change the selection.
                if let Some(row) = snapshot.clips.iter().find(|row| row.id == clip) {
                    let view_id = self
                        .backend
                        .with(|backend| backend.clip_view_id(clip))
                        .unwrap_or(0);
                    self.drag = DragState::Fade {
                        clip,
                        view_id,
                        fade_in: edge == editroom_editor::Edge::Head,
                        start: row.start,
                        duration: row.duration,
                        original: (row.fade_in, row.fade_out),
                    };
                    self.ui.fade_preview = Some(FadePreview {
                        clip: view_id,
                        fade_in: row.fade_in,
                        fade_out: row.fade_out,
                    });
                    self.ui.fade_drag_in = Some(edge == editroom_editor::Edge::Head);
                }
            }
            HitTarget::GainLine { clip } => {
                // A double-click resets the clip's gain to 0 dB (original
                // `TimelineCanvas.swift:626-631`), one undo step, no drag
                // and no selection change.
                if click_count >= 2 {
                    self.reset_clip_gain_core(clip);
                    return;
                }
                // Like the original (TimelineCanvas.swift:628-635), grabbing
                // the gain line does not change the selection.
                if let Some(row) = snapshot.clips.iter().find(|row| row.id == clip)
                    && let Some(rect) = geometry.clip_rect(row)
                {
                    let view_id = self
                        .backend
                        .with(|backend| backend.clip_view_id(clip))
                        .unwrap_or(0);
                    self.drag = DragState::Gain {
                        clip,
                        view_id,
                        start_y: ly,
                        start_norm: gain_norm(row.gain_db),
                        height: rect.height,
                        original: row.gain_db,
                    };
                    self.ui.gain_preview = Some(GainPreview {
                        clip: view_id,
                        gain_db: row.gain_db,
                    });
                }
            }
            HitTarget::ClipLinkDot { clip } => {
                self.backend
                    .with(|backend| backend.apply_click(clip, shift));
                self.release_captions_core();
            }
            HitTarget::NewVideoTrack => {
                if !shift {
                    self.release_captions_core();
                }
                self.drag = DragState::NewTrackZone {
                    audio: false,
                    start: (lx, ly),
                };
            }
            HitTarget::NewAudioTrack => {
                if !shift {
                    self.release_captions_core();
                }
                self.drag = DragState::NewTrackZone {
                    audio: true,
                    start: (lx, ly),
                };
            }
            HitTarget::ClipEdge { clip, edge } => {
                let extend = shift;
                let selected = self.backend.with(|backend| backend.selection());
                if !selected.contains(&clip) {
                    self.backend
                        .with(|backend| backend.apply_click(clip, extend));
                }
                let selection = self.backend.with(|backend| backend.selection());
                self.release_captions_core();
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
                let base = if shift {
                    self.backend.with(|backend| backend.selection())
                } else {
                    self.backend.with(|backend| backend.clear_selection());
                    self.release_captions_core();
                    Vec::new()
                };
                self.drag = DragState::Marquee {
                    start: (lx, ly),
                    base,
                    extend: shift,
                };
            }
            // Markers are hit on the ruler only (`hit_test` returns Marker
            // for py < RULER_HEIGHT); the lanes have no Marker arm.
            _ => {}
        }
    }

    pub(crate) fn on_lanes_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        self.lanes_move_core(
            event.position.x,
            event.position.y,
            event.modifiers.shift,
            event.modifiers.platform,
        );
        cx.notify();
    }

    pub(crate) fn lanes_move_core(&mut self, x: Pixels, y: Pixels, _shift: bool, platform: bool) {
        // A marker drag starts on the ruler; while the pointer crosses the
        // lanes it keeps updating here as well as through the root handler.
        if matches!(self.drag, DragState::Marker { .. }) {
            let snapping = self.ui.snapping && !platform;
            self.marker_drag_move_core(f64::from(f32::from(x)), snapping);
            return;
        }
        // A caption text selection drag keeps extending while the pointer
        // crosses the lanes: the lanes area has its own move listener (it
        // runs ahead of the root's, which also delivers the same move), so
        // the drag is routed here too — idempotent with the root handler,
        // and the hit clamps to the last visible row / line end.
        if matches!(self.drag, DragState::CaptionText { .. }) {
            self.caption_text_drag_core(f32::from(x), f32::from(y));
            return;
        }
        let Some((lx, ly, width)) = self.lanes_local(x, y) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let pointer_time = geometry.time(lx);
        self.ui.pointer = Some((pointer_time, ly));
        let snapping = self.ui.snapping && !platform;
        if let DragState::CaptionMarquee { origin, base } = &self.drag {
            self.caption_marquee_move_core(&geometry, *origin, base.clone(), lx, ly);
            return;
        }
        // Hovering an audio clip's gain line brightens it (original
        // `TimelineCanvas.swift:2020-2024`); any drag ends the hover.
        self.ui.hover_gain = None;
        if matches!(self.drag, DragState::None) {
            let playhead = self.playhead_for();
            self.ui.hover_gain = match hit_test(&geometry, &snapshot, (lx, ly), playhead) {
                HitTarget::GainLine { clip } => {
                    self.backend.with(|backend| backend.clip_view_id(clip))
                }
                _ => None,
            };
        }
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
            DragState::Fade {
                view_id,
                fade_in,
                start,
                duration,
                original,
                ..
            } => {
                let (fin, fout) = fade_drag_values(
                    *fade_in,
                    snapshot.fps,
                    *start,
                    *duration,
                    original.0,
                    original.1,
                    pointer_time,
                );
                self.ui.fade_preview = Some(FadePreview {
                    clip: *view_id,
                    fade_in: fin,
                    fade_out: fout,
                });
                self.ui.drag_bubble_moved = true;
            }
            DragState::Gain {
                view_id,
                start_y,
                start_norm,
                height,
                ..
            } => {
                let db = clip_gain_drag_db(*start_norm, *start_y, ly, *height);
                self.ui.gain_preview = Some(GainPreview {
                    clip: *view_id,
                    gain_db: db,
                });
                self.ui.drag_bubble_moved = true;
            }
            // Marker drags returned above (they work outside the lanes).
            DragState::Marquee { .. }
            | DragState::Scrub
            | DragState::Reframe { .. }
            | DragState::Marker { .. } => {}
            DragState::Move {
                clips,
                origin_time,
                moved,
            } => {
                let raw = pointer_time - *origin_time;
                let pps = geometry.pixels_per_second;
                let (delta, snap_to, view_ids) = self
                    .backend
                    .with(|backend| backend.plan_move(clips, raw, pps, snapping));
                if (delta - raw).abs() > 1e-9 || raw.abs() > 0.001 {
                    *moved = true;
                }
                self.ui.move_preview = Some(MovePreview {
                    clips: view_ids,
                    delta,
                    snap_to,
                });
            }
            DragState::Slider { .. }
            | DragState::Wheel { .. }
            | DragState::TrackGain { .. }
            | DragState::VerticalSplit { .. }
            | DragState::HorizontalSplit { .. }
            | DragState::NewTrackZone { .. }
            | DragState::CaptionMarquee { .. }
            | DragState::CaptionText { .. } => {}
            DragState::None => {
                // Skimming previews the frame under the pointer on its own
                // skimmer line; the playhead stays put (the original
                // `EditorModel.skim`). Seeking the playhead here made a stray
                // hover move it (the `onscreen-capture.sh` issue-12 frames).
                hover_lanes_skim(
                    &mut self.ui,
                    &self.backend,
                    snapshot.duration,
                    snapshot.fps,
                    pointer_time,
                );
            }
        }
    }

    pub(crate) fn on_lanes_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        self.lanes_up_core(event.position.x, event.position.y);
        cx.notify();
    }

    pub(crate) fn on_lanes_up_out(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        self.lanes_up_core(event.position.x, event.position.y);
        cx.notify();
    }

    pub(crate) fn lanes_up_core(&mut self, x: Pixels, y: Pixels) {
        // A caption text selection drag released over (or outside) the
        // lanes ends here: the lanes area's own mouse-up / mouse-up-out
        // listeners run before the root's (which also ends it), so this is
        // idempotent with the root handler and the selection stays as the
        // last move left it.
        if matches!(self.drag, DragState::CaptionText { .. }) {
            self.drag = DragState::None;
            return;
        }
        // GPUI's mouse-up-out (capture) and mouse-up (bubble) on the lanes
        // fire for releases anywhere, including while a root-level drag
        // (inspector slider/wheel, crop window, track gain pill, splitters)
        // is active. Those drags belong to `on_root_mouse_up`; leave them
        // untouched (no replace, no preview clearing, no stop_scrub).
        if !is_lanes_drag(&self.drag) {
            return;
        }
        let drag = std::mem::replace(&mut self.drag, DragState::None);
        self.ui.trim_preview = None;
        let fade_preview = self.ui.fade_preview.take();
        self.ui.fade_drag_in = None;
        self.ui.drag_bubble_moved = false;
        let gain_preview = self.ui.gain_preview.take();
        self.backend.with(|backend| backend.stop_scrub());
        match drag {
            DragState::Trim { drag, preview } => self.finish_trim_core(drag, preview),
            // Releasing over the lanes finishes a ruler-started marker drag.
            DragState::Marker { id, moved, .. } => self.finish_marker_drag_core(id, moved),
            DragState::Scrub => {}
            DragState::NewTrackZone { audio, start } => {
                if let Some((lx, ly, _)) = self.lanes_local(x, y) {
                    let dx = lx - start.0;
                    let dy = ly - start.1;
                    if dx * dx + dy * dy <= NEW_TRACK_CLICK_SLOP * NEW_TRACK_CLICK_SLOP {
                        self.run_command_core(add_track_command(audio), None);
                    }
                }
            }
            DragState::Fade { clip, original, .. } => {
                if let Some(preview) = fade_preview
                    && ((preview.fade_in - original.0).abs() > 1e-9
                        || (preview.fade_out - original.1).abs() > 1e-9)
                {
                    match self
                        .backend
                        .with(|backend| backend.set_fade(clip, preview.fade_in, preview.fade_out))
                    {
                        Ok(()) => self.clear_toast_after_edit(),
                        Err(error) => {
                            eprintln!("editroom-app: fade failed: {error}");
                            self.set_toast(crate::tf!(i18n::t(Key::StatusFadeFailed), error));
                        }
                    }
                }
            }
            DragState::Gain { clip, original, .. } => {
                if let Some(preview) = gain_preview
                    && (preview.gain_db - original).abs() > 1e-9
                {
                    match self
                        .backend
                        .with(|backend| backend.set_clip_gain(clip, preview.gain_db))
                    {
                        Ok(()) => self.clear_toast_after_edit(),
                        Err(error) => {
                            eprintln!("editroom-app: clip gain failed: {error}");
                            self.set_toast(crate::tf!(i18n::t(Key::StatusGainFailed), error));
                        }
                    }
                }
            }
            DragState::Move { clips, moved, .. } => {
                let preview = self.ui.move_preview.take();
                if let Some(preview) = preview
                    && preview.delta.abs() > 1e-9
                {
                    match self
                        .backend
                        .with(|backend| backend.move_clips(&clips, preview.delta))
                    {
                        Ok(()) => {
                            self.set_toast(crate::tf!(i18n::t(Key::StatusMoved), preview.delta));
                        }
                        Err(error) => {
                            eprintln!("editroom-app: move failed: {error}");
                            self.set_toast(crate::tf!(i18n::t(Key::StatusMoveFailed), error));
                        }
                    }
                } else if moved {
                    self.set_toast(i18n::t(Key::StatusMoveCancelled));
                }
            }
            // A caption marquee already updated the selection on every move.
            DragState::CaptionMarquee { .. } => {}
            DragState::Marquee {
                start,
                base,
                extend,
            } => {
                let Some((lx, ly, width)) = self.lanes_local(x, y) else {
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
    }

    fn finish_trim_core(&mut self, drag: TrimDrag, preview: f64) {
        let grabbed = drag.clip();
        let edge = drag.edge();
        let group = drag.group().to_vec();
        let mut order = Vec::with_capacity(group.len().max(1));
        order.push(grabbed);
        for id in &group {
            if *id != grabbed {
                order.push(*id);
            }
        }
        if drag.kind() == TrimKind::Sticky {
            // Sticky trims are applied through `Editor::sticky_trim` with the
            // previewed edge's delta: `TrimDrag::finish` returns `None` for
            // non-normal kinds, so using it here was a silent dead path.
            let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
                return;
            };
            let Some(row) = snapshot.clips.iter().find(|r| r.id == grabbed) else {
                return;
            };
            let edge_time = match edge {
                editroom_editor::Edge::Head => row.start,
                editroom_editor::Edge::Tail => row.end(),
            };
            let delta = sticky_delta(preview, edge_time);
            if delta.abs() <= 1e-9 {
                return;
            }
            match self
                .backend
                .with(|backend| backend.sticky_trim(&order, edge, delta))
            {
                Ok(applied) => {
                    self.set_hold_toast(crate::tf!(i18n::t(Key::StatusStickyTrim), applied));
                }
                Err(error) => {
                    eprintln!("editroom-app: sticky trim failed: {error}");
                    self.set_toast(crate::tf!(i18n::t(Key::StatusStickyTrimFailed), error));
                }
            }
            return;
        }
        if let Some(edit) = drag.finish() {
            let mut trim_order = Vec::with_capacity(group.len().max(1));
            trim_order.push(edit.clip);
            for id in group {
                if id != grabbed && id != edit.clip {
                    trim_order.push(id);
                }
            }
            if let Err(error) = self
                .backend
                .with(|backend| backend.trim_group(&trim_order, edit.edge, edit.to))
            {
                eprintln!("editroom-app: trim failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusTrimFailed), error));
            } else {
                self.set_toast(crate::tf!(i18n::t(Key::StatusTrimmedTo), edit.to));
            }
        }
    }

    pub(crate) fn on_ruler_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left || self.ui.script_mode {
            return;
        }
        self.ruler_down_core(event.position.x, event.position.y, event.modifiers.platform);
        cx.notify();
    }

    pub(crate) fn ruler_down_core(&mut self, x: Pixels, y: Pixels, platform: bool) {
        // A press on the ruler keeps a typed track name (like the lanes).
        if self.ui.text_focus == TextFocus::TrackName {
            self.commit_track_rename_core();
        }
        self.close_marker_panel_core();
        self.set_text_focus_core(TextFocus::None);
        self.ui.selected_marker = None;
        self.clear_skim();
        let Some((lx, width)) = self.ruler_local(x) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let playhead = self.playhead_for();
        let _ = y;
        match hit_test(&geometry, &snapshot, (lx, 0.0), playhead) {
            HitTarget::Marker(id) if snapshot.markers.iter().any(|marker| marker.id == id) => {
                self.begin_marker_drag_core(id, f64::from(f32::from(x)), lx, width);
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
                let snapping = self.ui.snapping && !platform;
                let t = scrub_time(&snapshot, &geometry, lx, snapping);
                self.seek_with_scrub(t);
                self.drag = DragState::Scrub;
            }
            _ => {}
        }
    }

    /// Moves the playhead and, when `app.audioScrubbing` is on, plays the
    /// 80 ms scrub snippet at the new position (the original scrub sound).
    fn seek_with_scrub(&mut self, t: f64) {
        self.clear_skim();
        self.backend.with(|backend| backend.seek(t));
        if self.ui.audio_scrubbing {
            self.backend.with(|backend| backend.scrub_audio(t));
        }
    }

    pub(crate) fn on_ruler_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.drag, DragState::Scrub | DragState::Marker { .. }) || self.ui.script_mode
        {
            return;
        }
        self.ruler_move_core(event.position.x, event.modifiers.platform);
        cx.notify();
    }

    pub(crate) fn ruler_move_core(&mut self, x: Pixels, platform: bool) {
        if matches!(self.drag, DragState::Marker { .. }) {
            let snapping = self.ui.snapping && !platform;
            self.marker_drag_move_core(f64::from(f32::from(x)), snapping);
            return;
        }
        let Some((lx, width)) = self.ruler_local(x) else {
            return;
        };
        let Some(snapshot) = self.backend.with(|backend| backend.timeline()) else {
            return;
        };
        let geometry = self.geometry_for(&snapshot, width);
        let snapping = self.ui.snapping && !platform;
        let t = scrub_time(&snapshot, &geometry, lx, snapping);
        self.seek_with_scrub(t);
    }

    pub(crate) fn on_ruler_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.script_mode {
            return;
        }
        self.ruler_up_core();
        cx.notify();
    }

    /// Ends a ruler press/drag (scrub or marker): the shared path for the
    /// window's mouse-up handlers and the E2E script's ruler `click`.
    pub(crate) fn ruler_up_core(&mut self) {
        match std::mem::replace(&mut self.drag, DragState::None) {
            DragState::Scrub => self.backend.with(|backend| backend.stop_scrub()),
            DragState::Marker { id, moved, .. } => self.finish_marker_drag_core(id, moved),
            other => self.drag = other,
        }
    }

    /// Horizontal scroll from a wheel/trackpad gesture over the timeline:
    /// scrolls the visible time window; ⌘-scroll zooms around the playhead.
    pub(crate) fn on_timeline_scroll(&mut self, event: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        let (dx, dy) = match event.delta {
            gpui::ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            gpui::ScrollDelta::Lines(p) => (p.x * 12.0, p.y * 12.0),
        };
        let delta = if dx.abs() > dy.abs() { dx } else { dy };
        if delta == 0.0 {
            return;
        }
        let lane_width = self
            .ui
            .lane_bounds
            .lock()
            .ok()
            .and_then(|b| b.map(|b| f32::from(b.size.width)))
            .unwrap_or(960.0)
            .max(1.0);
        let duration = self
            .backend
            .with(|backend| backend.timeline())
            .map(|t| t.duration)
            .unwrap_or(1.0)
            .max(0.1);
        if event.modifiers.platform {
            let playhead = self.playhead_for();
            let request = if delta > 0.0 {
                ShellRequest::ZoomIn
            } else {
                ShellRequest::ZoomOut
            };
            // Reuse the anchored zoom, stepping once per burst.
            if delta.abs() > 2.0 {
                self.zoom_request(request, playhead);
            }
        } else {
            let visible = self.ui.zoom_seconds.unwrap_or(duration).max(0.1);
            let pps = self.ui.pps(lane_width, duration);
            let seconds = f64::from(delta) / pps;
            let max_scroll = (duration - visible).max(0.0);
            self.ui.scroll_x_seconds = (self.ui.scroll_x_seconds + seconds).clamp(0.0, max_scroll);
        }
        // Scrolling moves the clips under the pointer: clear the hover
        // until the next pointer move (no stale highlight).
        self.clear_hover_gain();
        cx.notify();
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
        match drop_target(dropped) {
            DropTarget::Project(project) => {
                self.request_action(PendingAction::OpenProject(project), cx);
            }
            DropTarget::Import(paths) => {
                match self.backend.with(|backend| backend.import(&paths)) {
                    Ok(()) => self.set_status(i18n::t(Key::StatusImporting), cx),
                    Err(error) => {
                        eprintln!("editroom-app: import failed: {error}");
                        self.set_status(crate::tf!(i18n::t(Key::StatusImportFailed), error), cx);
                    }
                }
            }
            DropTarget::Nothing => {
                self.set_status(i18n::t(Key::StatusNoMediaInDrop), cx);
            }
        }
    }
}

/// What dropped paths ask the shell to do: a project file opens; media files,
/// other files, and folders are imported (folders as linked folders, see
/// `Editor::import`); anything else reports that no media was dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DropTarget {
    Project(PathBuf),
    Import(Vec<PathBuf>),
    Nothing,
}

pub(crate) fn drop_target(dropped: &[PathBuf]) -> DropTarget {
    if let Some(project) = dropped
        .iter()
        .find(|path| editroom_editor::is_project_file(path))
    {
        return DropTarget::Project(project.clone());
    }
    let media: Vec<PathBuf> = dropped
        .iter()
        .filter(|path| {
            editroom_editor::import::is_media_path(path) || path.is_file() || path.is_dir()
        })
        .cloned()
        .collect();
    if media.is_empty() {
        DropTarget::Nothing
    } else {
        DropTarget::Import(media)
    }
}

/// Where an open Media folder sits after the linked folder holding it moved
/// from `old` to `new` (original `relinkFolder`: `new + open.dropFirst(old.count)`);
/// `None` when the open folder is elsewhere.
pub(crate) fn relocate_open_folder(old: &str, new: &str, open: &str) -> Option<String> {
    let old = old.trim_end_matches('/');
    let open_trimmed = open.trim_end_matches('/');
    if open_trimmed == old {
        return Some(new.to_string());
    }
    open.strip_prefix(old)
        .filter(|rest| rest.starts_with('/'))
        .map(|rest| format!("{new}{rest}"))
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

/// Whether a keystroke is the unsaved panel's Discard shortcut: ⌘D on
/// macOS, Ctrl+D on Linux/Windows (the original alert's "Don't Save" key
/// equivalent `d` + `.command`, `EditorModel.swift:3097-3099`).
fn confirm_discard_keystroke(keystroke: &gpui::Keystroke) -> bool {
    if !keystroke.key.eq_ignore_ascii_case("d") {
        return false;
    }
    let modifiers = keystroke.modifiers;
    if modifiers.alt || modifiers.shift {
        return false;
    }
    if cfg!(target_os = "macos") {
        modifiers.platform && !modifiers.control
    } else {
        modifiers.control && !modifiers.platform
    }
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
        let focus_handle = self
            .focus_handle
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if !focus_handle.is_focused(window) {
            window.focus(&focus_handle, cx);
        }
        // Remember the window so the async `Saved` continuation can execute
        // an approved exit without waiting for another frame.
        if self.window_handle.is_none() {
            self.window_handle = Some(window.window_handle());
        }
        // Fallback for an approved close-window / quit when no window handle
        // was known yet (every user-facing path performs the exit at once).
        if let Some(exit) = self.pending_exit.take() {
            self.perform_exit_now(exit, window, &mut *cx);
        }
        // Safety net for a deferred external termination (issue 26): every
        // `NSTerminateLater` is owed exactly one reply. Placed after the
        // pending exit so an exit about to run still consumes its flag.
        self.reconcile_external_termination();
        // The red button goes through `windowShouldClose:` → our unsaved
        // flow: dirty projects refuse the close and raise the panel; clean
        // ones close normally (and the last window closing quits the app).
        if !self.close_hook_installed {
            self.close_hook_installed = true;
            let entity = cx.entity().downgrade();
            window.on_window_should_close(&*cx, move |_window, cx| {
                entity
                    .update(cx, |this, cx| this.on_window_should_close(cx))
                    .unwrap_or(true)
            });
        }
        if self.activation_observer.is_none() {
            // Back from another app: catch up with the disk (original
            // NSApplication.didBecomeActiveNotification → syncFolders). The
            // observer fires on deactivation too, so check the window state.
            self.activation_observer =
                Some(cx.observe_window_activation(window, |this, window, cx| {
                    if window.is_window_active() {
                        this.on_window_activated_core();
                        cx.notify();
                    }
                }));
        }
        // app.theme: the resolved palette for this frame — `system` follows
        // the window's OS appearance (the original `AppTheme.resolved`).
        #[cfg(test)]
        let keep_globals = TEST_RENDER_KEEPS_GLOBALS.with(|flag| flag.get());
        #[cfg(not(test))]
        let keep_globals = false;
        if !keep_globals {
            theme::sync_from_settings(matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ));
        }
        self.sync_settings_from_file();
        // Keep the app-global backend handle (menus, quit shutdown, the E2E
        // driver's state/idle reads) pointing at the active tab.
        if cx.try_global::<ShellGlobal>().is_some() {
            let active = self.backend.clone();
            let mut all = vec![self.backend.clone()];
            all.extend(
                self.tabs
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| *index != self.active_tab)
                    .filter_map(|(_, slot)| slot.backend.clone()),
            );
            cx.update_global::<ShellGlobal, _>(|shell, _| {
                shell.backend = active;
                *shell.all_backends.borrow_mut() = all;
            });
        }
        let snapshot: WorkspaceView = self.backend.snapshot();
        // The caption view state follows the document: picked captions that
        // vanished are dropped, picking clips releases captions, and the
        // caption fields close when the track goes away.
        self.sync_caption_state_from_snapshot(&snapshot);
        // The marker panel follows the document (a marker removed by undo /
        // delete / a project switch closes it).
        let marker_panel_view = self.sync_marker_panel_from_snapshot(&snapshot);
        // Skimming only previews while paused with the Skim toggle on.
        if self.ui.skim_time.is_some() && (snapshot.transport.playing || !self.ui.skimming) {
            self.clear_skim();
        }
        let selected_clip = snapshot.inspector.detail.as_ref().map(|d| d.clip_id);
        if selected_clip != self.shown_lut_clip {
            self.shown_lut_clip = selected_clip;
            self.ui.lut_error = None;
        }
        if let Some(slot) = self.tabs.get_mut(self.active_tab) {
            slot.title = snapshot.project_name.clone();
            slot.dirty = !snapshot.saved;
        }
        let tab_chips: Vec<TabChip> = self
            .tabs
            .iter()
            .map(|slot| TabChip {
                id: slot.id,
                title: slot.title.clone(),
                dirty: slot.dirty,
            })
            .collect();
        if snapshot.search.query != self.ui.search {
            let query = self.ui.search.clone();
            self.backend.with(|backend| backend.set_search(&query));
        }
        self.ui.project_name = snapshot.project_name.clone();
        // A backend error must not be hidden behind an old UI toast ("Opened
        // …"): whenever the backend reports a new status, it wins.
        if snapshot.status != self.seen_backend_status {
            self.seen_backend_status = snapshot.status.clone();
            if let Some(error) = &snapshot.status {
                self.set_toast(error.clone());
            }
        }
        // Keep the playhead in view while playing (horizontal scroll).
        if snapshot.transport.playing {
            let duration = snapshot.timeline.duration;
            let visible = self.ui.zoom_seconds.unwrap_or(duration).max(0.1);
            let max_scroll = (duration - visible).max(0.0);
            let pos = snapshot.transport.position;
            let scroll_before = self.ui.scroll_x_seconds;
            if pos > self.ui.scroll_x_seconds + visible * 0.9 {
                self.ui.scroll_x_seconds = (pos - visible * 0.1).clamp(0.0, max_scroll);
            } else if pos < self.ui.scroll_x_seconds {
                self.ui.scroll_x_seconds = pos.clamp(0.0, max_scroll);
            }
            if (self.ui.scroll_x_seconds - scroll_before).abs() > 1e-9 {
                self.clear_hover_gain();
            }
        }
        let status = self.ui.status.clone().or_else(|| snapshot.status.clone());
        let search = self.ui.search.clone();
        let searching = self.ui.text_focus == TextFocus::Search;
        let items: Vec<_> = if search.trim().is_empty() {
            snapshot.library.clone()
        } else if snapshot.search.query == search {
            // The SearchIndex results (tags/name/metadata/cached transcripts)
            // drive the library grid while a query is typed.
            snapshot
                .search
                .hits
                .iter()
                .filter_map(|hit| {
                    hit.asset_id
                        .and_then(|id| snapshot.library.iter().find(|item| item.id == id).cloned())
                })
                .collect()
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
        // Delete is enabled while caption blocks are picked and no clip is
        // (the timeline toolbar button and its dimming use this map).
        let mut command_enabled_for_ui = snapshot.command_enabled.clone();
        if !self.ui.caption_selection.is_empty()
            && !snapshot.timeline.clips.iter().any(|clip| clip.selected)
            && let Some(entry) = command_enabled_for_ui
                .iter_mut()
                .find(|(id, _)| *id == "delete")
        {
            entry.1 = true;
        }

        let mut root = div()
            .id("workspace")
            .track_focus(&focus_handle)
            .on_action(
                cx.listener(|this: &mut Workspace, action: &CommandAction, window, cx| {
                    this.run_command(action.id, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this: &mut Workspace, _: &crate::Quit, window, cx| {
                    this.quit_from_menu(window, cx);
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                    this.on_root_mouse_down(event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                    this.on_root_right_mouse_down(event, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                let window_height = f32::from(window.viewport_size().height);
                this.on_root_mouse_move(event, window_height, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _window, cx| {
                    this.on_root_mouse_up(event, cx);
                }),
            )
            .size_full()
            .relative()
            .bg(rgb(theme::p().bg))
            .text_color(rgb(theme::p().text))
            .font(crate::widgets::ui_font())
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(title_bar(
                &snapshot,
                &tab_chips,
                self.active_tab,
                f32::from(window.viewport_size().width),
                &self.ui,
                window,
                cx,
            ))
            .child(upper_row(
                &snapshot,
                &items,
                searching,
                &self.ui,
                window.scale_factor(),
                cx,
            ))
            .child(horizontal_splitter(&mut self.ui, cx))
            .child(timeline::timeline_panel(
                &snapshot.timeline,
                &snapshot.captions,
                &self.ui,
                snapshot.transport.position,
                &command_enabled_for_ui,
                cx,
            ));
        if let Some(view) = marker_panel_view
            && let Some(marker) = snapshot
                .timeline
                .markers
                .iter()
                .find(|marker| marker.id == view)
                .cloned()
        {
            root = root.child(marker_panel_overlay(&snapshot, &self.ui, &marker, cx));
        }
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
                            .bg(rgb(theme::p().raised))
                            .border_1()
                            .border_color(theme::ink(theme::p().stroke_alpha))
                            .text_size(px(11.5))
                            .text_color(rgb(theme::p().text))
                            .child(text),
                    ),
            );
        }
        if export_open {
            root = root.child(export_overlay(&snapshot, &self.ui, cx));
        }
        if self.ui.panel != Panel::None {
            root = root.child(crate::panels::panel_overlay(&snapshot, &self.ui, cx));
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
        if let Some(menu) = self.ui.tab_menu {
            root = root.child(tab_menu_overlay(&self.ui, menu, &tab_chips, cx));
        }
        if let Some(confirm) = self.ui.pending_delete.clone() {
            root = root.child(delete_confirm_overlay(&confirm, cx));
        }
        let viewport = {
            let size = window.viewport_size();
            (f32::from(size.width), f32::from(size.height))
        };
        if self.ui.caption_font_picker_open {
            root = root.child(inspector::caption_font_overlay(
                &snapshot.captions.style,
                &self.ui,
                viewport,
                cx,
            ));
        }
        if self.ui.caption_color_picker.is_some() {
            root = root.child(inspector::caption_color_overlay(&self.ui, viewport, cx));
        }
        if let Some(menu) = self.ui.context_menu.clone() {
            root = root.child(crate::context_menu::overlay(&menu, viewport, cx));
        }
        root
    }
}

/// Title-bar layout: the left padding, the space reserved for the native
/// traffic lights, the right padding and the flex gap between the zones.
pub(crate) const TITLEBAR_PADDING_LEFT: f32 = 16.0;
pub(crate) const TITLEBAR_TRAFFIC_LIGHTS_INSET: f32 = 88.0;
pub(crate) const TITLEBAR_PADDING_RIGHT: f32 = 12.0;
pub(crate) const TITLEBAR_GAP: f32 = 14.0;
/// A tab's width bounds and the row's gap; the new-tab button is 24 pt.
pub(crate) const TAB_MIN_WIDTH: f32 = 84.0;
pub(crate) const TAB_MAX_WIDTH: f32 = 190.0;
pub(crate) const TAB_GAP: f32 = 4.0;
pub(crate) const TAB_NEW_WIDTH: f32 = 24.0;
/// Fallback width for the "N more tabs" button when its label cannot be
/// measured (no text system, or unit tests): the original
/// `TabStrip.moreWidth = 124`. The real strip measures the button from its
/// localized label (`tab_more_button_width`).
pub(crate) const TAB_MORE_WIDTH: f32 = 124.0;
/// The "N more tabs" button's fixed chrome around its label (see
/// `tab_more_button`): its 10 pt side padding, the 5 pt gap and the 7.5 pt
/// chevron. Only the label width is text.
pub(crate) const TAB_MORE_PAD_X: f32 = 10.0;
pub(crate) const TAB_MORE_GAP: f32 = 5.0;
pub(crate) const TAB_MORE_CHEVRON: f32 = 7.5;
/// Conservative allowance for the right-hand pill group (Search, MCP,
/// Settings, Magic, Export, their gaps and paddings): the group measures
/// ≈389 pt in English (Search starts ≈679 pt at the 1080 pt minimum width);
/// 400 leaves margin for the widest language. The flex layout itself bounds
/// the tab content box without relying on it: the real strip records its
/// measured box width (`UiState::tab_strip_width`, `tab_strip_window_range`)
/// and this number is the model used for the first frame before anything
/// has painted, plus the tab-strip layout test (which pins that the
/// single-tab cluster, ≤ 246 pt, clears the pills at the minimum width).
#[allow(dead_code)] // first-frame fallback of `tab_strip_window_range`; pinned by the layout test
pub(crate) const TITLEBAR_RIGHT_GROUP_ALLOWANCE: f32 = 400.0;

/// The horizontal extent of the title bar's tab-strip content box for a
/// window of `window_width`: its left edge and width after the traffic-light
/// reservation and the right-hand pill group. The flex layout enforces the
/// same bounds (a `flex_1 min_w_0 overflow_hidden` item between them), so
/// the tab row can never paint over or capture clicks from the right pills.
#[allow(dead_code)] // pure model of the flex bounds, pinned by the layout test
pub(crate) fn tab_strip_bounds(window_width: f32, right_group_width: f32) -> (f32, f32) {
    let left = TITLEBAR_PADDING_LEFT + TITLEBAR_TRAFFIC_LIGHTS_INSET + TITLEBAR_GAP;
    let right = TITLEBAR_PADDING_RIGHT + right_group_width + TITLEBAR_GAP;
    let width = (window_width - left - right).max(0.0);
    (left, width)
}

/// The widest the single-tab title cluster can be: a leading spacer that
/// balances the + button (so the title sits at the window centre), the chip
/// capped at `TAB_MAX_WIDTH` and the + button, with a gap on each side.
#[allow(dead_code)] // pinned by the tab-strip layout test
pub(crate) fn single_tab_cluster_width() -> f32 {
    TAB_NEW_WIDTH + TAB_GAP + TAB_MAX_WIDTH + TAB_GAP + TAB_NEW_WIDTH
}

/// The horizontal bounds `(left, right)` of that widest single-tab cluster
/// when it is centred on a window of `window_width` (the overlay is full
/// width, so the title stays centred on the window at x = W/2).
#[allow(dead_code)] // pinned by the tab-strip layout test
pub(crate) fn single_tab_cluster_bounds(window_width: f32) -> (f32, f32) {
    let half = single_tab_cluster_width() / 2.0;
    let center = window_width / 2.0;
    (center - half, center + half)
}

/// The ideal (unshrunk) width of a tab row: the tabs plus the new-tab button
/// and one gap after every tab.
#[allow(dead_code)] // pinned by the tab-strip layout test
pub(crate) fn tab_row_ideal_width(tab_widths: &[f32]) -> f32 {
    tab_widths.iter().sum::<f32>() + tab_widths.len() as f32 * TAB_GAP + TAB_NEW_WIDTH
}

/// The narrowest width a tab row can shrink to: every tab at `TAB_MIN_WIDTH`
/// plus the new-tab button and gaps.
#[allow(dead_code)] // pinned by the tab-strip layout test
pub(crate) fn tab_row_min_width(tab_count: usize) -> f32 {
    tab_count as f32 * TAB_MIN_WIDTH + tab_count as f32 * TAB_GAP + TAB_NEW_WIDTH
}

/// The tab indices a strip `available_width` wide shows, as a contiguous
/// range `(from, to)` of the tab list (original `TabStrip.split`): all tabs
/// when even their min-width forms fit with the + button; otherwise a run of
/// `fit` min-width tabs that always contains the active tab (the last ones,
/// or the run ending at the active tab when it is further left). The rest go
/// into the "N more tabs" menu, whose button counts toward the width:
/// `more_width` is that button's actual width for this overflow (the caller
/// measures it; see [`tab_strip_visible_range_measured`]).
#[allow(dead_code)] // pure model of the strip layout, pinned by tests
pub(crate) fn tab_strip_visible_range(
    available_width: f32,
    tab_count: usize,
    active: usize,
    more_width: f32,
) -> (usize, usize) {
    if tab_count == 0 {
        return (0, 0);
    }
    let per = TAB_MIN_WIDTH + TAB_GAP;
    if tab_row_min_width(tab_count) <= available_width {
        return (0, tab_count);
    }
    let room = available_width - TAB_NEW_WIDTH - more_width - TAB_GAP;
    let fit = (((room / per).floor() as isize).max(1) as usize).min(tab_count);
    let front = active.min(tab_count - 1);
    let mut from = tab_count.saturating_sub(fit);
    if front < from {
        from = front.saturating_sub(fit - 1);
    }
    let to = (from + fit).min(tab_count);
    (from, to)
}

/// [`tab_strip_visible_range`] with the "N more tabs" button's width
/// measured for the label it will show: `more_width_for(hidden)` is the
/// capsule width for that many hidden tabs (both its digits and, in
/// English, its plural change with the count). The hidden count and the
/// width are a small fixed point: the width only grows with more hidden
/// tabs, so starting from one hidden tab the count can only grow until it
/// agrees with itself — the run that shows the most tabs for the measured
/// button. Monotone in the width, so a narrower label (English) shows more
/// tabs than a wider one (CJK), never needing the old 124 pt guess.
///
/// Convergence needs `more_width_for` to be nondecreasing in the hidden
/// count (digits / plural only widen the label; debug builds assert it):
/// then `fit` is nonincreasing and `hidden_{k+1} = tab_count - fit(hidden_k)`
/// is nondecreasing and bounded by `tab_count - 1`, so the loop reaches a
/// fixed point in at most `tab_count` steps (in practice 1–3; the label
/// width only steps at digit / plural boundaries).
#[allow(dead_code)] // pure model of the strip layout, pinned by tests
pub(crate) fn tab_strip_visible_range_measured(
    available_width: f32,
    tab_count: usize,
    active: usize,
    mut more_width_for: impl FnMut(usize) -> f32,
) -> (usize, usize) {
    if tab_count == 0 || tab_row_min_width(tab_count) <= available_width {
        return (0, tab_count);
    }
    let mut hidden = 1usize;
    let mut range = (0, tab_count);
    let mut previous_width = f32::NEG_INFINITY;
    for _ in 0..=tab_count {
        let width = more_width_for(hidden);
        debug_assert!(
            width >= previous_width,
            "more_width_for must be nondecreasing in the hidden count for the fixed point to converge ({previous_width} -> {width} at {hidden})"
        );
        previous_width = width;
        range = tab_strip_visible_range(available_width, tab_count, active, width);
        let next = tab_count - (range.1 - range.0);
        if next == hidden {
            return range;
        }
        if next == 0 {
            // Defensive: a zero-width button let everything fit.
            return (0, tab_count);
        }
        hidden = next.clamp(1, tab_count - 1);
    }
    debug_assert!(false, "the measured-button split did not converge");
    range
}

/// The "N more tabs" button's width for its localized `label`: the fixed
/// chrome ([`TAB_MORE_PAD_X`], [`TAB_MORE_GAP`], [`TAB_MORE_CHEVRON`]) plus
/// the label shaped with the font the button paints with (11.5 pt, MEDIUM,
/// the UI family with the active language's CJK fallbacks). When shaping
/// fails the old fixed allowance ([`TAB_MORE_WIDTH`]) stands in, so the
/// split stays conservative.
#[allow(dead_code)] // uncached measurement, kept for the public API snapshot and tests; the strip uses `tab_more_button_width_cached`
pub(crate) fn tab_more_button_width(window: &mut Window, label: &str) -> f32 {
    tab_more_width_from_measurement(measure_tab_more_label(window, label))
}

#[cfg(test)]
thread_local! {
    /// Shaping calls made by `measure_tab_more_label` on this test thread:
    /// the width-cache test asserts a repaint does not re-shape the label.
    static TAB_MORE_SHAPES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Title-bar tab-strip paint callbacks on this test thread (frames).
    static TAB_STRIP_PAINTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Shapes the "N more tabs" label with the button's font (11.5 pt, MEDIUM,
/// the UI family with the active language's CJK fallbacks), returning its
/// width; `None` when shaping fails or yields no usable width.
fn measure_tab_more_label(window: &mut Window, label: &str) -> Option<f32> {
    #[cfg(test)]
    TAB_MORE_SHAPES.with(|count| count.set(count.get() + 1));
    let font = gpui::Font {
        family: SharedString::from(theme::SANS),
        fallbacks: crate::widgets::ui_fallbacks(),
        weight: gpui::FontWeight::MEDIUM,
        ..Default::default()
    };
    let run = gpui::TextRun {
        len: crate::widgets::text_run_len(label),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_text(
            SharedString::from(label.to_string()),
            px(11.5),
            &[run],
            None,
            None,
        )
        .ok()
        .and_then(|lines| lines.first().map(|line| f32::from(line.width())))
        .filter(|width| width.is_finite() && *width > 0.0)
}

/// The button's full width for a label measurement: the fixed chrome plus
/// the label, or the original `TabStrip.moreWidth` fallback (`TAB_MORE_WIDTH`)
/// when the label could not be measured.
fn tab_more_width_from_measurement(measured: Option<f32>) -> f32 {
    let chrome = TAB_MORE_PAD_X * 2.0 + TAB_MORE_GAP + TAB_MORE_CHEVRON;
    chrome + measured.unwrap_or(TAB_MORE_WIDTH - chrome)
}

/// [`tab_more_width_from_measurement`] with a per-(language, hidden count)
/// width cache: a hit skips measuring; a successful measurement is stored;
/// a failed measurement is not cached, so the next frame retries while the
/// fixed fallback stands in for this one.
fn tab_more_width_cached(
    cache: &Mutex<HashMap<(i18n::Lang, usize), f32>>,
    lang: i18n::Lang,
    hidden: usize,
    measure: impl FnOnce() -> Option<f32>,
) -> f32 {
    if let Ok(guard) = cache.lock()
        && let Some(&width) = guard.get(&(lang, hidden))
    {
        return width;
    }
    let measured = measure();
    let width = tab_more_width_from_measurement(measured);
    if measured.is_some()
        && let Ok(mut guard) = cache.lock()
    {
        guard.insert((lang, hidden), width);
    }
    width
}

/// [`tab_more_button_width`] for `hidden` hidden tabs in the active
/// language, from [`UiState::tab_more_widths`]: the split asks for the
/// button width on every frame, so the shaped label is cached instead of
/// re-shaping `"N more tabs"` each frame (issue 44).
fn tab_more_button_width_cached(ui: &UiState, window: &mut Window, hidden: usize) -> f32 {
    let lang = i18n::current();
    tab_more_width_cached(&ui.tab_more_widths, lang, hidden, || {
        let label = tab_more_label(hidden);
        measure_tab_more_label(window, &label)
    })
}

/// The "N more tabs" label for `hidden` hidden tabs (the same text the
/// button paints).
pub(crate) fn tab_more_label(hidden: usize) -> String {
    crate::tf!(
        i18n::t_plural(Key::TabMoreTabsOne, Key::TabMoreTabsOther, hidden),
        hidden
    )
}

/// The tab strip's visible range in the real window: the tab strip's
/// measured content box width from the last paint when there is one (the
/// flex item's box already excludes the traffic lights and the actual
/// right-hand pill group, whatever language they are in), falling back to
/// the modeled [`tab_strip_bounds`] allowance before the first frame; and
/// the "N more tabs" button measured from the label it will show.
pub(crate) fn tab_strip_window_range(
    ui: &UiState,
    window: &mut Window,
    window_width: f32,
    tab_count: usize,
    active: usize,
) -> (usize, usize) {
    let (_, fallback) = tab_strip_bounds(window_width, TITLEBAR_RIGHT_GROUP_ALLOWANCE);
    let available = ui
        .tab_strip_width
        .lock()
        .ok()
        .and_then(|width| *width)
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or(fallback);
    tab_strip_visible_range_measured(available, tab_count, active, |hidden| {
        tab_more_button_width_cached(ui, window, hidden)
    })
}

/// The tab indices the strip hides for a shown range `(from, to)` of
/// `tab_count` tabs: the prefix before `from` and the suffix from `to`.
#[allow(dead_code)] // paired with `tab_strip_visible_range`, pinned by tests
pub(crate) fn tab_strip_hidden_indices(from: usize, to: usize, tab_count: usize) -> Vec<usize> {
    (0..from.min(tab_count))
        .chain(to.min(tab_count)..tab_count)
        .collect()
}

/// Whether a left mouse-down on the title bar is the title bar's own
/// double-click: the second press of a plain double-click. Modifier-held
/// double-clicks (⌘/⌃/⌥/⇧) are not the title-bar gesture and are left alone.
/// GPUI performs the system action through `Window::titlebar_double_click`
/// (`AppleActionOnDoubleClick`: Zoom / Minimize / None) on macOS; on the
/// other platforms that call is a documented no-op.
fn titlebar_double_click_core(click_count: usize, modifiers: gpui::Modifiers) -> bool {
    click_count == 2 && !modifiers.modified()
}

#[cfg(test)]
thread_local! {
    /// Counts the title bar's double-click requests in GPUI's test window
    /// (its platform `titlebar_double_click` is a no-op, so the request is
    /// otherwise unobservable there).
    static TEST_TITLEBAR_ZOOMS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Performs the title-bar double-click: the system title-bar action via
/// GPUI (no-op on platforms without one).
fn request_titlebar_double_click(window: &mut Window) {
    #[cfg(test)]
    TEST_TITLEBAR_ZOOMS.with(|count| count.set(count.get() + 1));
    window.titlebar_double_click();
}

#[cfg(test)]
fn titlebar_zoom_requests() -> u32 {
    TEST_TITLEBAR_ZOOMS.with(|count| count.get())
}

#[cfg(test)]
fn reset_titlebar_zoom_requests() {
    TEST_TITLEBAR_ZOOMS.with(|count| count.set(0));
}

/// Stops a plain title-bar double-click's mouse-down from bubbling out of a
/// title-bar control (pill, tab chip, close ×, +) to the bar's own zoom
/// handler: the control keeps its click and the window does not zoom. Single
/// clicks are untouched (they still bubble to the window as before).
fn titlebar_control_guard(
    cx: &mut Context<Workspace>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(|_: &mut Workspace, event: &MouseDownEvent, _window, cx| {
        if titlebar_double_click_core(event.click_count, event.modifiers) {
            cx.stop_propagation();
        }
    })
}

/// The 52pt title bar: the window is opened with a transparent title bar so
/// the bar's background is ours, while the *native* traffic lights stay
/// visible and clickable on top of it (positioned by `TitlebarOptions`'s
/// `traffic_light_position` to sit centred in the 52pt bar, like the
/// reference's unified titlebar). We do not draw window dots of our own — the
/// native red/yellow/green buttons close, minimize and zoom the window.
/// The app name is centred on the *window* (the native unified toolbar
/// centres the window title there: the reference's "Editroom" centre sits at
/// x = W/2), so it is an overlay at the bar's centre rather than a flex item
/// between the side groups (which would put it off-centre by half the
/// difference of the two groups' widths).
///
/// An editor-backed project shows the project's title there (with a dot
/// while it has unsaved changes); the demo shell keeps the app name.
#[allow(clippy::too_many_arguments)]
fn title_bar(
    snapshot: &WorkspaceView,
    tabs: &[TabChip],
    active_tab: usize,
    window_width: f32,
    ui: &UiState,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let title = if snapshot.editable {
        let shown = i18n::project_title(&snapshot.project_name);
        if snapshot.saved {
            shown
        } else {
            format!("{shown} •")
        }
    } else {
        "Editroom".to_string()
    };
    div()
        .id("title-bar")
        .debug_selector(|| "title-bar".into())
        .h(px(theme::TITLEBAR_HEIGHT))
        .flex_none()
        .relative()
        .bg(rgb(theme::p().panel))
        .border_b_1()
        .border_color(rgb(theme::HAIRLINE_SOLID))
        .flex()
        .items_center()
        .pl(px(TITLEBAR_PADDING_LEFT))
        .pr(px(TITLEBAR_PADDING_RIGHT))
        .gap(px(TITLEBAR_GAP))
        // A plain double-click on the bar's own background asks for the
        // system title-bar action (the original's native titlebar gesture).
        // Pills, tabs and their buttons stop a double-click's press in
        // `titlebar_control_guard`; single clicks and drags are unchanged
        // (dragging stays AppKit's native titlebar drag).
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_: &mut Workspace, event: &MouseDownEvent, window, _cx| {
                if titlebar_double_click_core(event.click_count, event.modifiers) {
                    request_titlebar_double_click(window);
                }
            }),
        )
        // The native traffic lights sit over the bar's left edge; this fixed
        // spacer reserves their width so the tab strip never runs under them.
        .child(div().w(px(TITLEBAR_TRAFFIC_LIGHTS_INSET)).flex_none())
        .child(
            // The tab strip's real content box: a flex item that takes
            // exactly the space between the traffic lights and the right-hand
            // pill group and clips its own overflow, so a long tab row or the
            // + button can neither paint over the right pills nor steal their
            // clicks (the same bounds are pinned by `tab_strip_bounds`).
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child({
                    // Records the box's real laid-out width for the next
                    // frame's overflow split (`tab_strip_window_range`): the
                    // flex layout already excludes the traffic lights and
                    // the right-hand pill group, so this is the measured
                    // budget instead of the fixed model.
                    let width_slot = ui.tab_strip_width.clone();
                    let view = cx.weak_entity();
                    widgets::canvas_of(move |bounds, window, _cx| {
                        #[cfg(test)]
                        TAB_STRIP_PAINTS.with(|count| count.set(count.get() + 1));
                        let width = f32::from(bounds.size.width);
                        let changed = if let Ok(mut slot) = width_slot.lock() {
                            let changed = match *slot {
                                Some(previous) => (previous - width).abs() > 0.5,
                                None => true,
                            };
                            *slot = Some(width);
                            changed
                        } else {
                            false
                        };
                        if changed {
                            // The overflow split is computed during render,
                            // before layout measures this flex box: the frame
                            // just painted used the previous (or fallback)
                            // width. Schedule one follow-up frame right after
                            // this paint (instead of waiting for the 33 ms
                            // tick) so the strip corrects immediately. A
                            // one-frame lag remains — GPUI has no laid-out
                            // width during render.
                            window.on_next_frame(move |_window, cx| {
                                let _ = view.update(cx, |_, cx| cx.notify());
                            });
                        }
                    })
                    .size_full()
                    .absolute()
                    .top_0()
                    .left_0()
                })
                .when(tabs.len() > 1, |content| {
                    // The TabStrip (original `UI/TabStrip.swift`): the active
                    // tab is a pill, the others just their names; each has a
                    // close × and a right-click menu (Close Tab / Close Other
                    // Tabs); a + at the end opens a new tab. Tab names
                    // truncate between a minimum and maximum width. When the
                    // tabs cannot all fit even at their minimum width, the
                    // strip shows a contiguous run that keeps the active tab
                    // and puts the rest behind the "N more tabs" button and
                    // its switch menu (`tab_strip_visible_range`).
                    let (from, to) =
                        tab_strip_window_range(ui, window, window_width, tabs.len(), active_tab);
                    let hidden = tab_strip_hidden_indices(from, to, tabs.len());
                    let mut row = content.gap(px(TAB_GAP));
                    if !hidden.is_empty() {
                        let label = tab_more_label(hidden.len());
                        row = row.child(tab_more_button(label, hidden, cx));
                    }
                    for (index, chip) in tabs.iter().enumerate().skip(from).take(to - from) {
                        let active = index == active_tab;
                        let shown = i18n::project_title(&chip.title);
                        let label = if chip.dirty {
                            format!("{shown} •")
                        } else {
                            shown
                        };
                        let tab_id = chip.id;
                        row = row.child(
                            div()
                                .id(SharedString::from(format!("tab-chip-{index}")))
                                .debug_selector(move || format!("tab-chip-{index}"))
                                .h(px(24.0))
                                .min_w(px(TAB_MIN_WIDTH))
                                .max_w(px(TAB_MAX_WIDTH))
                                .pl(px(11.0))
                                .pr(px(2.0))
                                .rounded_full()
                                .bg(rgb(if active {
                                    theme::p().field
                                } else {
                                    theme::p().panel
                                }))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(11.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(if active {
                                    theme::p().text
                                } else {
                                    theme::p().text_dim
                                }))
                                .child(div().min_w_0().truncate().child(SharedString::from(label)))
                                .child(tab_close_button(index, tab_id, cx))
                                .on_click(action_listener(cx, UiAction::SwitchTab(index)))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    tab_context_menu_listener(tab_id, cx),
                                )
                                .on_mouse_down(MouseButton::Left, titlebar_control_guard(cx)),
                        );
                    }
                    row.child(tab_new_button(cx))
                }),
        )
        .when(snapshot.editable, |bar| {
            bar.child(
                pill_button(i18n::t(Key::TitleSearch), "title-panel-search", cx)
                    .on_click(action_listener(cx, UiAction::TogglePanel(Panel::Search))),
            )
            .child(
                pill_button(i18n::t(Key::TitleMcp), "title-panel-mcp", cx)
                    .on_click(action_listener(cx, UiAction::TogglePanel(Panel::Mcp))),
            )
            .child(
                pill_button(i18n::t(Key::TitleSettings), "title-panel-settings", cx)
                    .on_click(action_listener(cx, UiAction::TogglePanel(Panel::Settings))),
            )
        })
        .child(
            // The Magic pill: wand + label in a grey capsule.
            div()
                .id("title-magic")
                .debug_selector(|| "title-magic".into())
                .h(px(28.0))
                .px(px(12.0))
                .mr(px(8.0))
                .rounded_full()
                .bg(rgb(theme::p().button))
                .flex()
                .items_center()
                .gap(px(5.0))
                .when(snapshot.editable, |pill| {
                    pill.on_click(action_listener(cx, UiAction::TogglePanel(Panel::Magic)))
                })
                .on_mouse_down(MouseButton::Left, titlebar_control_guard(cx))
                .child(crate::icons::icon(
                    crate::icons::Icon::Wand,
                    12.0,
                    rgb(theme::p().text_dim),
                ))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::p().text))
                        .child(i18n::t(Key::TitleMagic)),
                ),
        )
        .child(
            widgets::pill_prominent(i18n::t(Key::TitleExport))
                .id("export-button")
                .debug_selector(|| "export-button".into())
                .on_click(action_listener(cx, UiAction::Command("export")))
                .on_mouse_down(MouseButton::Left, titlebar_control_guard(cx)),
        )
        .when(tabs.len() <= 1, |bar| {
            // One project: the title is centred on the window (x = W/2, as
            // the title bar doc promises): a full-width overlay centres the
            // cluster, the invisible leading spacer balances the + button so
            // the title itself sits exactly at the centre, and a long project
            // name truncates at TAB_MAX_WIDTH. With that cap the widest
            // cluster is 246 pt, so at the 1080 pt minimum width its right
            // edge (663) still clears the right-hand pills (≈679); the
            // layout test pins both the centring and the clearance.
            let chip_id = tabs.first().map(|chip| chip.id);
            bar.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(theme::TITLEBAR_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(TAB_GAP))
                    .child(div().w(px(TAB_NEW_WIDTH)).flex_none())
                    .child(
                        div()
                            .id("tab-chip-0")
                            .debug_selector(|| "tab-chip-0".into())
                            .h(px(24.0))
                            .min_w_0()
                            .max_w(px(TAB_MAX_WIDTH))
                            .px(px(8.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(12.5))
                            .text_color(rgb(theme::p().text_dim))
                            .child(div().min_w_0().truncate().child(SharedString::from(title)))
                            .when(snapshot.editable && !snapshot.empty, |tab| {
                                tab.child(tab_close_button(0, chip_id.unwrap_or(0), cx))
                            })
                            .when_some(chip_id, |tab, tab_id| {
                                tab.on_mouse_down(
                                    MouseButton::Right,
                                    tab_context_menu_listener(tab_id, cx),
                                )
                            }),
                    )
                    .child(tab_new_button(cx)),
            )
        })
}

/// The "N more tabs" button of the strip (original `MoreTabsButton`): a
/// dim capsule with a chevron; pressing it opens the hidden tabs' menu at
/// the pointer. Like the Fit pill it opens on mouse-down and stops the
/// root's click-elsewhere handler from closing the menu it just opened (in
/// GPUI the root's listeners run in the bubble phase after the child's).
fn tab_more_button(
    label: String,
    hidden: Vec<usize>,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id("tab-more")
        .debug_selector(|| "tab-more".into())
        .h(px(24.0))
        .flex_none()
        .px(px(10.0))
        .rounded_full()
        .bg(theme::ink(0.04))
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgb(theme::p().text_dim))
        .hover(|style| style.bg(theme::ink(0.08)).text_color(rgb(theme::p().text)))
        .child(div().min_w_0().truncate().child(SharedString::from(label)))
        .child(crate::icons::icon(
            crate::icons::Icon::ChevronDown,
            7.5,
            rgb(theme::p().text_dim),
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(
                move |this: &mut Workspace, event: &MouseDownEvent, _window, cx| {
                    // Keep the root's click-elsewhere handler from closing the
                    // menu this press just opened (same ordering as the Fit pill).
                    cx.stop_propagation();
                    this.open_tab_overflow_menu_core(
                        &hidden,
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                    );
                    cx.notify();
                },
            ),
        )
}

/// The close × of a tab: stops the click so it does not also select the
/// tab, then requests the tab's close (a dirty tab raises the unsaved
/// panel first).
fn tab_close_button(
    index: usize,
    tab_id: u64,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("tab-close-{index}")))
        .debug_selector(move || format!("tab-close-{index}"))
        .size(px(16.0))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(8.5))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(theme::p().text_dim))
        .child("✕")
        .on_click(cx.listener(
            move |this: &mut Workspace, _event: &ClickEvent, _window, cx| {
                // Do not also select the tab the × sits on (the click bubbles).
                cx.stop_propagation();
                this.close_tab_menu_core();
                this.request_close_tab_core(tab_id);
                cx.notify();
            },
        ))
        .on_mouse_down(MouseButton::Left, titlebar_control_guard(cx))
}

/// The `+` new-tab button of the tab strip (original `NewTabButton`): always
/// shown, single project included; it runs the New command so the unsaved
/// flow and tab creation are the existing ones.
fn tab_new_button(cx: &mut Context<Workspace>) -> gpui::Stateful<gpui::Div> {
    div()
        .id("tab-new")
        .debug_selector(|| "tab-new".into())
        .size(px(24.0))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.0))
        .text_color(rgb(theme::p().text_dim))
        .child("+")
        .on_click(action_listener(cx, UiAction::Command("new")))
        .on_mouse_down(MouseButton::Left, titlebar_control_guard(cx))
}

/// A tab's right-click: opens its Close Tab / Close Other Tabs menu at the
/// pointer, clamped to the window. `open_tab_menu_core` refuses while a
/// modal flow or the export sheet is open.
fn tab_context_menu_listener(
    tab_id: u64,
    cx: &mut Context<Workspace>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(
        move |this: &mut Workspace, event: &MouseDownEvent, window, cx| {
            let viewport = window.viewport_size();
            let w = f32::from(viewport.width);
            let h = f32::from(viewport.height);
            let x = f32::from(event.position.x).clamp(0.0, (w - 176.0).max(0.0));
            let y = f32::from(event.position.y).clamp(0.0, (h - 80.0).max(0.0));
            this.open_tab_menu_core(tab_id, x, y);
            cx.notify();
        },
    )
}

/// One open tab, as the title-bar tab strip draws it (original `TabStrip`).
struct TabChip {
    id: u64,
    title: String,
    dirty: bool,
}

/// The tab strip's right-click menu (original `TabItem.contextMenu`):
/// Close Tab, and Close Other Tabs when another tab exists.
fn tab_menu_overlay(
    ui: &UiState,
    menu: state::TabMenuState,
    tabs: &[TabChip],
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let mut card = div()
        .absolute()
        .left(px(menu.x))
        .top(px(menu.y))
        .w(px(168.0))
        .p(px(4.0))
        .rounded(px(8.0))
        .bg(rgb(theme::p().panel))
        .border_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(widgets::bounds_slot(ui.tab_menu_bounds.clone()))
        .child(tab_menu_item(
            i18n::t(Key::TabClose),
            "tab-menu-close",
            UiAction::CloseTab(menu.tab_id),
            cx,
        ));
    if tabs.len() > 1 {
        card = card.child(tab_menu_item(
            i18n::t(Key::TabCloseOthers),
            "tab-menu-close-others",
            UiAction::CloseOthers(menu.tab_id),
            cx,
        ));
    }
    card
}

fn tab_menu_item(
    label: &'static str,
    id: &'static str,
    action: UiAction,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .text_size(px(11.5))
        .text_color(rgb(theme::p().text))
        .child(label)
        .on_click(action_listener(cx, action))
}

/// A small title-bar text pill for the Search / MCP / Settings panels.
fn pill_button(
    label: &'static str,
    id: &'static str,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(px(28.0))
        .px(px(10.0))
        .mr(px(6.0))
        .rounded_full()
        .bg(rgb(theme::p().button))
        .flex()
        .items_center()
        .text_size(px(11.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::p().text_dim))
        .child(label)
        .on_mouse_down(MouseButton::Left, titlebar_control_guard(cx))
}

/// The upper row: media · splitter · viewer · hairline · inspector. Each
/// boundary is one 1pt line: the library and inspector panels carry no
/// border of their own (ContentView: Splitter after the library, Hairline
/// before the inspector) so a line is never drawn twice.
fn upper_row(
    snapshot: &WorkspaceView,
    items: &[crate::view_model::LibraryItemView],
    searching: bool,
    ui: &UiState,
    scale: f32,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .child(library::library_panel(
            items,
            &snapshot.folders,
            ui,
            searching,
            cx,
        ))
        .child(vertical_splitter(cx))
        .child(preview::preview_panel(
            &snapshot.transport,
            snapshot.empty,
            snapshot.player_stats.as_ref(),
            snapshot.project_width,
            snapshot.project_height,
            ui,
            scale,
            cx,
        ))
        .child(widgets::hairline_v())
        .child(inspector::inspector_panel(
            &snapshot.inspector,
            snapshot.empty,
            &snapshot.captions,
            (snapshot.project_width, snapshot.project_height),
            ui,
            cx,
        ))
}

/// The splitter line stays a 1pt layout element (no panel-width change);
/// its transparent hit area is 9pt, overhanging 4pt each side, as in the
/// original (`Theme.swift:460–493`: 1pt line + 9pt clear overlay).
const SPLITTER_LINE: f32 = 1.0;
const SPLITTER_HIT: f32 = 9.0;
const SPLITTER_OVERHANG: f32 = (SPLITTER_HIT - SPLITTER_LINE) / 2.0;

/// The vertical splitter between Media and the viewer: the original 1pt
/// line (`Theme.stroke`) plus an absolutely positioned 9pt transparent
/// grab area centred on it. Dragging changes the library width.
fn vertical_splitter(cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .relative()
        .w(px(SPLITTER_LINE))
        .h_full()
        .flex_none()
        .bg(theme::ink(theme::p().stroke_alpha))
        .child(
            div()
                .id("splitter-vertical-grab")
                .absolute()
                .top_0()
                .left(px(-SPLITTER_OVERHANG))
                .w(px(SPLITTER_HIT))
                .h_full()
                .cursor(gpui::CursorStyle::ResizeColumn)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                        this.splitter_down_core(
                            true,
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                        );
                        cx.notify();
                    }),
                )
                // The band occludes the root hitbox, so root's own move/up
                // listeners do not fire while the pointer is on the band;
                // route those events through the same root core here.
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    if this.ui.script_mode {
                        return;
                    }
                    let window_height = f32::from(window.viewport_size().height);
                    if this.root_mouse_move_core(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        window_height,
                        event.modifiers.platform,
                    ) {
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseUpEvent, _window, cx| {
                        if this.ui.script_mode {
                            return;
                        }
                        this.root_mouse_up_core(event.position.x, event.position.y);
                        cx.notify();
                    }),
                ),
        )
}

/// The horizontal splitter between the upper row and the timeline: the 1pt
/// solid hairline plus a 9pt transparent overlay centred on it. Dragging
/// moves the boundary, changing the timeline height.
fn horizontal_splitter(_ui: &mut UiState, cx: &mut Context<Workspace>) -> impl IntoElement {
    div()
        .relative()
        .h(px(SPLITTER_LINE))
        .w_full()
        .flex_none()
        .bg(rgb(theme::HAIRLINE_SOLID))
        .child(
            div()
                .id("splitter-horizontal-grab")
                .absolute()
                .left_0()
                .top(px(-SPLITTER_OVERHANG))
                .w_full()
                .h(px(SPLITTER_HIT))
                .cursor(gpui::CursorStyle::ResizeRow)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                        this.splitter_down_core(
                            false,
                            f32::from(event.position.x),
                            f32::from(event.position.y),
                        );
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    if this.ui.script_mode {
                        return;
                    }
                    let window_height = f32::from(window.viewport_size().height);
                    if this.root_mouse_move_core(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        window_height,
                        event.modifiers.platform,
                    ) {
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseUpEvent, _window, cx| {
                        if this.ui.script_mode {
                            return;
                        }
                        this.root_mouse_up_core(event.position.x, event.position.y);
                        cx.notify();
                    }),
                ),
        )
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
        .bg(rgb(theme::p().field))
        .border_1()
        .border_color(if focused {
            rgb(theme::p().accent)
        } else {
            theme::ink(theme::p().stroke_alpha)
        })
        .flex()
        .items_center()
        .text_size(px(12.0))
        .text_color(rgb(theme::p().text))
        .child(shown)
}

fn card_button(
    label: &str,
    id: &'static str,
    action: UiAction,
    prominent: bool,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let button = if prominent {
        widgets::pill_prominent(label.to_string())
    } else {
        div()
            .h(px(28.0))
            .px(px(14.0))
            .rounded_full()
            .bg(rgb(theme::p().button))
            .text_size(px(12.0))
            .text_color(rgb(theme::p().text))
            .flex()
            .items_center()
            .child(SharedString::from(label.to_string()))
    };
    button.id(id).on_click(action_listener(cx, action))
}

/// The marker panel (original `MarkerPanel`, `TimelineCanvas.swift:2360–2445`):
/// the marker's timecode, its editable name, the six tint swatches, delete,
/// and — with more than one marker — every marker to jump to. Anchored above
/// the timeline on the right, so it stays clear of the lanes and the viewer.
/// The marker list scrolls at 196 pt; the card itself does not scroll, so a
/// window shorter than the timeline plus the card clips its top edge.
fn marker_panel_overlay(
    snapshot: &WorkspaceView,
    ui: &UiState,
    marker: &MarkerView,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let fps = snapshot.transport.fps;
    let name_focused = ui.text_focus == TextFocus::MarkerName;
    let name_shown = if name_focused {
        format!("{}|", ui.marker_name)
    } else if ui.marker_name.is_empty() {
        i18n::t(Key::MarkerNamePlaceholder).to_string()
    } else {
        ui.marker_name.clone()
    };
    let name_color = if ui.marker_name.is_empty() && !name_focused {
        theme::p().text_faint
    } else {
        theme::p().text
    };
    let mut card = div()
        .absolute()
        .right(px(16.0))
        .bottom(px(ui.timeline_height + 10.0))
        .w(px(290.0))
        .p(px(14.0))
        .rounded(px(12.0))
        .bg(rgb(theme::p().panel))
        .border_1()
        .border_color(theme::ink(theme::p().stroke_alpha))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(widgets::bounds_slot(ui.marker_panel_bounds.clone()))
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::p().text_faint))
                        .child(i18n::t(Key::MarkerPanelTitle)),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme::p().text_faint))
                        .child(SharedString::from(timeline::geometry::timecode(
                            marker.time,
                            fps,
                        ))),
                ),
        )
        .child(
            div()
                .id("marker-name-field")
                .h(px(30.0))
                .w_full()
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(rgb(theme::p().field))
                .border_1()
                .border_color(if name_focused {
                    rgb(theme::p().accent)
                } else {
                    theme::ink(theme::p().stroke_alpha)
                })
                .flex()
                .items_center()
                .text_size(px(12.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(name_color))
                .truncate()
                .child(SharedString::from(name_shown))
                .on_click(action_listener(cx, UiAction::Focus(TextFocus::MarkerName))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .children(MARKER_TINTS.iter().enumerate().map(|(index, &(_, hex))| {
                    let on = usize::from(marker.tint) == index;
                    div()
                        .id(SharedString::from(format!("marker-tint-{index}")))
                        .w(px(21.0))
                        .h(px(21.0))
                        .rounded_full()
                        .border_1()
                        .border_color(if on {
                            rgb(theme::p().text).opacity(0.9)
                        } else {
                            gpui::transparent_black()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(action_listener(cx, UiAction::SetMarkerTint(index as u8)))
                        .child(div().w(px(15.0)).h(px(15.0)).rounded_full().bg(rgb(hex)))
                }))
                .child(div().flex_1())
                .child(
                    div()
                        .id("marker-delete")
                        .h(px(22.0))
                        .min_w_0()
                        .px(px(4.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .on_click(action_listener(cx, UiAction::DeleteMarker))
                        .child(div().flex_none().child(crate::icons::icon(
                            crate::icons::Icon::Trash,
                            12.0,
                            rgb(theme::p().text_dim),
                        )))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(rgb(theme::p().text_dim))
                                .child(i18n::t(Key::MarkerDelete)),
                        ),
                ),
        );
    if snapshot.timeline.markers.len() > 1 {
        let mut ordered: Vec<&MarkerView> = snapshot.timeline.markers.iter().collect();
        ordered.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut list = div().flex().flex_col().gap(px(2.0));
        for row in ordered {
            let current = row.id == marker.id;
            let color = MARKER_TINTS[usize::from(row.tint.min(5))].1;
            list = list.child(
                div()
                    .id(SharedString::from(format!("marker-row-{}", row.id)))
                    .h(px(26.0))
                    .px(px(6.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .when(current, |row| row.bg(theme::ink(theme::p().hover_alpha)))
                    .on_click(action_listener(cx, UiAction::OpenMarker(row.id)))
                    .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(rgb(if current {
                                theme::p().text
                            } else {
                                theme::p().text_dim
                            }))
                            .truncate()
                            .child(SharedString::from(row.name.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(theme::p().text_faint))
                            .child(SharedString::from(timeline::geometry::timecode(
                                row.time, fps,
                            ))),
                    ),
            );
        }
        card = card.child(widgets::hairline()).child(
            div()
                .id("marker-list")
                .max_h(px(196.0))
                .overflow_y_scroll()
                .child(list),
        );
    }
    card
}

/// The in-app path prompt (Open / Save As / Import): GPUI has no native file
/// dialog and the shell adds no dialog dependency, so paths come from the
/// CLI, drag-and-drop, or here.
fn dialog_overlay(dialog: &DialogState, ui: &UiState, cx: &mut Context<Workspace>) -> gpui::Div {
    let (title, hint) = match dialog.kind {
        DialogKind::Open => (i18n::t(Key::DialogOpenTitle), i18n::t(Key::DialogOpenHint)),
        DialogKind::SaveAs => (
            i18n::t(Key::DialogSaveAsTitle),
            i18n::t(Key::DialogSaveAsHint),
        ),
        DialogKind::Import => (
            i18n::t(Key::DialogImportTitle),
            i18n::t(Key::DialogImportHint),
        ),
        DialogKind::Relink => (
            i18n::t(Key::DialogRelinkTitle),
            i18n::t(Key::DialogRelinkHint),
        ),
        DialogKind::LocateFolder => (
            i18n::t(Key::DialogLocateFolderTitle),
            i18n::t(Key::DialogLocateFolderHint),
        ),
    };
    let focused = ui.text_focus == TextFocus::DialogPath;
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(520.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::p().panel))
                .border_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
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
                        .text_color(rgb(theme::p().text_faint))
                        .child(hint),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            i18n::t(Key::CommonCancel),
                            "dialog-cancel",
                            UiAction::DialogCancel,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            i18n::t(Key::CommonOk),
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
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(480.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::p().panel))
                .border_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(i18n::t(Key::DialogOverwriteTitle)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::p().text_dim))
                        .child(crate::tf!(
                            i18n::t(Key::DialogOverwriteBody),
                            path.display()
                        )),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            i18n::t(Key::CommonCancel),
                            "overwrite-cancel",
                            UiAction::ExportOverwriteCancel,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            i18n::t(Key::CommonReplace),
                            "overwrite-replace",
                            UiAction::ExportOverwriteReplace,
                            true,
                            cx,
                        )),
                ),
        )
}

/// The delete confirmation panel (original `EditorModel.removeAssets`): shown
/// when timeline clips use the item or folder being deleted. Title
/// `Delete “name”?` / `Delete the folder “name”?`, the clip count sentence
/// (singular/plural), Cancel and Delete.
fn delete_confirm_overlay(confirm: &DeleteConfirm, cx: &mut Context<Workspace>) -> gpui::Div {
    let title = match &confirm.target {
        DeleteTarget::Asset(_) => crate::tf!(i18n::t(Key::DialogDeleteAssetTitle), &confirm.name),
        DeleteTarget::Folder(_) => crate::tf!(i18n::t(Key::DialogDeleteFolderTitle), &confirm.name),
    };
    let body = crate::tf!(
        i18n::t_plural(
            Key::DialogDeleteBodyOne,
            Key::DialogDeleteBodyOther,
            confirm.used_clips
        ),
        confirm.used_clips
    );
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(480.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::p().panel))
                .border_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::p().text_dim))
                        .child(SharedString::from(body)),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            i18n::t(Key::CommonCancel),
                            "delete-cancel",
                            UiAction::CancelDelete,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            i18n::t(Key::MenuDelete),
                            "delete-confirm",
                            UiAction::ConfirmDelete,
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
        PendingAction::NewProject => i18n::t(Key::DialogUnsavedActionNew).to_string(),
        PendingAction::OpenProject(path) => {
            crate::tf!(i18n::t(Key::DialogUnsavedActionOpen), path.display())
        }
        PendingAction::CloseTab => i18n::t(Key::DialogUnsavedActionCloseTab).to_string(),
        PendingAction::CloseTabId(_) | PendingAction::CloseOthers(_) => {
            i18n::t(Key::DialogUnsavedActionCloseTab).to_string()
        }
        PendingAction::CloseWindow => i18n::t(Key::DialogUnsavedActionCloseWindow).to_string(),
        PendingAction::QuitApp => i18n::t(Key::DialogUnsavedActionQuit).to_string(),
    };
    let name = if ui.project_name.is_empty() {
        i18n::t(Key::DialogUnsavedThisProject).to_string()
    } else {
        i18n::project_title(&ui.project_name)
    };
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(480.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::p().panel))
                .border_1()
                .border_color(theme::ink(theme::p().stroke_alpha))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(i18n::t(Key::DialogUnsavedTitle)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::p().text_dim))
                        .child(crate::tf!(i18n::t(Key::DialogUnsavedBody), name, what)),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            i18n::t(Key::CommonCancel),
                            "confirm-cancel",
                            UiAction::ConfirmCancel,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            i18n::t(Key::CommonDiscard),
                            "confirm-discard",
                            UiAction::ConfirmDiscard,
                            false,
                            cx,
                        ))
                        .child(card_button(
                            i18n::t(Key::CommonSave),
                            "confirm-save",
                            UiAction::ConfirmSave,
                            true,
                            cx,
                        )),
                ),
        )
}

/// Whether the file-based `export.fcpxmlEnabled` switch currently offers
/// FCPXML Timeline (hot-reloaded on every read).
fn fcpxml_export_enabled() -> bool {
    editroom_settings::Settings::current().bool(editroom_settings::keys::export::FCPXML_ENABLED)
}

/// The export range in timeline seconds, mirroring the backend's
/// `export_range` (in/out points clamped to the timeline when range-only is
/// on; the whole timeline otherwise).
fn export_output_range(
    range_only: bool,
    duration: f64,
    in_point: Option<f64>,
    out_point: Option<f64>,
) -> (f64, f64) {
    let duration = if duration.is_finite() && duration > 0.0 {
        duration
    } else {
        0.0
    };
    if !range_only {
        return (0.0, duration);
    }
    let in_point = in_point.filter(|value| value.is_finite());
    let out_point = out_point.filter(|value| value.is_finite());
    let start = in_point.unwrap_or(0.0).clamp(0.0, duration);
    let end = out_point.unwrap_or(duration).clamp(start, duration);
    (start, end)
}

/// What the export sheet's summaries count for the *effective* export: the
/// whole timeline, or the project cropped to the in/out range (the original
/// `settings.output(project)`), so the FCPXML summary matches the XML and the
/// WAV size uses the same range.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ExportSummaryStats {
    duration: f64,
    video_clips: usize,
    audio_clips: usize,
    markers: usize,
}

impl ExportSummaryStats {
    fn clip_count(&self) -> usize {
        self.video_clips + self.audio_clips
    }
}

fn export_summary_stats(
    range_only: bool,
    timeline_duration: f64,
    range: (f64, f64),
    clips: impl Iterator<Item = (f64, f64, bool)>,
    markers: impl Iterator<Item = f64>,
) -> ExportSummaryStats {
    if !range_only {
        let mut stats = ExportSummaryStats {
            duration: if timeline_duration.is_finite() && timeline_duration > 0.0 {
                timeline_duration
            } else {
                0.0
            },
            video_clips: 0,
            audio_clips: 0,
            markers: 0,
        };
        for (_, _, is_audio) in clips {
            if is_audio {
                stats.audio_clips += 1;
            } else {
                stats.video_clips += 1;
            }
        }
        stats.markers = markers.count();
        return stats;
    }
    let (range_start, range_end) = range;
    if range_end.partial_cmp(&range_start) != Some(std::cmp::Ordering::Greater) {
        return ExportSummaryStats {
            duration: 0.0,
            video_clips: 0,
            audio_clips: 0,
            markers: 0,
        };
    }
    let mut stats = ExportSummaryStats {
        duration: 0.0,
        video_clips: 0,
        audio_clips: 0,
        markers: 0,
    };
    for (start, duration, is_audio) in clips {
        let end = start + duration;
        // `Project::cropped`'s retain rule for clips.
        if end <= range_start + 1e-6 || start >= range_end - 1e-6 {
            continue;
        }
        if is_audio {
            stats.audio_clips += 1;
        } else {
            stats.video_clips += 1;
        }
        let cropped_end = end.min(range_end).max(range_start) - range_start;
        if cropped_end > stats.duration {
            stats.duration = cropped_end;
        }
    }
    // `Project::cropped` keeps markers inside [range_start, range_end].
    stats.markers = markers
        .filter(|time| *time >= range_start && *time <= range_end)
        .count();
    stats
}

/// The original `RangeReadout.length(_:)`: `4.5s`, `12s`, then `m:ss`.
fn range_length_label(seconds: f64) -> String {
    let seconds = if seconds.is_finite() && seconds > 0.0 {
        seconds
    } else {
        0.0
    };
    if seconds < 60.0 {
        if seconds < 10.0 {
            format!("{seconds:.1}s")
        } else {
            format!("{}s", seconds.round() as i64)
        }
    } else {
        crate::timeline::geometry::short_time(seconds)
    }
}

/// The original `InspectorView.fpsLabel(_:)`: `30 fps`, `23.98 fps`.
fn fps_label(fps: f64) -> String {
    let number = if (fps - fps.round()).abs() < 0.001 {
        format!("{}", fps.round() as i64)
    } else {
        format!("{fps:.2}")
    };
    format!("{number} fps")
}

/// The original `ExportSheet.estimatedSize` for WAV: 48 kHz · 24-bit · 2ch
/// × the output duration, shown as `~N MB` / `~N.N GB` (at least `~1 MB`).
fn wav_estimated_size(duration: f64) -> String {
    let duration = if duration.is_finite() && duration > 0.0 {
        duration
    } else {
        0.0
    };
    let bits_per_second = 48_000.0 * 24.0 * 2.0;
    let megabytes = bits_per_second * duration / 8.0 / 1_000_000.0;
    if megabytes >= 1000.0 {
        format!("~{:.1} GB", megabytes / 1000.0)
    } else {
        format!("~{:.0} MB", megabytes.max(1.0))
    }
}

/// The black waveform placeholder the original shows for the audio-only WAV
/// preview (`PreviewPlayerBox(showsVideo: false)`): a black box with a
/// waveform glyph, no picture and no crop overlay.
fn export_wav_placeholder() -> gpui::Div {
    const BARS: [f32; 13] = [
        8.0, 14.0, 22.0, 12.0, 30.0, 18.0, 10.0, 26.0, 34.0, 16.0, 24.0, 12.0, 7.0,
    ];
    let mut box_div = div()
        .w(px(state::EXPORT_PREVIEW_W))
        .h(px(state::EXPORT_PREVIEW_H))
        .rounded(px(9.0))
        .bg(gpui::hsla(0.0, 0.0, 0.0, 1.0))
        .border_1()
        .border_color(rgb(theme::p().sheet_field_stroke))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0));
    for height in BARS {
        box_div = box_div.child(
            div()
                .w(px(3.0))
                .h(px(height))
                .rounded(px(2.0))
                .bg(rgb(theme::p().text_faint)),
        );
    }
    box_div
}

/// The export sheet: output path, the Wave-1 options (container, quality,
/// shape/size, loudness target, true peak, in/out range, audio), the crop
/// preview (the project frame with the crop window the export keeps, the
/// original ExportSheet's `reframeOverlay` — drag the bright window to
/// choose what to keep), Start / Cancel, progress bar, and the result of the
/// last export.
fn export_overlay(
    snapshot: &WorkspaceView,
    ui: &UiState,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let focused = ui.text_focus == TextFocus::ExportPath;
    let o = &ui.export_opts;
    // export.fcpxmlEnabled is a hot-reloaded settings switch: FCPXML only
    // appears in the Format menu while it is on (the original's
    // `fcpxmlExportEnabled`).
    let fcpxml_enabled = fcpxml_export_enabled();
    let format = o.effective_format(fcpxml_enabled);
    let is_video = format == 0;
    let is_xml = format == 2;
    let container_label = ["MP4", "MOV", "MKV", "WebM"][o.container.min(3)];
    let format_label = match format {
        1 => i18n::t(Key::ExportFormatWav).to_string(),
        2 => i18n::t(Key::ExportFormatFcpxml).to_string(),
        _ => container_label.to_string(),
    };
    let shape_label = match o.shape {
        1 => i18n::t(Key::ExportShapeVertical).to_string(),
        2 => i18n::t(Key::ExportShapeSquare).to_string(),
        3 => crate::tf!(
            i18n::t(Key::ExportShapeCustom),
            o.custom_width,
            o.custom_height
        ),
        _ => i18n::t(Key::ExportShapeOriginal).to_string(),
    };
    let height_label = match o.height {
        None => i18n::t(Key::ExportHeightSource).to_string(),
        Some(h) => format!("{h}p"),
    };
    let quality_label = if o.quality == 0 {
        i18n::t(Key::ExportQualityHigh)
    } else {
        i18n::t(Key::ExportQualityWeb)
    };
    let loudness_label = match o.loudness {
        1 => "−14 LUFS",
        2 => "−16 LUFS",
        3 => "−23 LUFS",
        _ => i18n::t(Key::ExportLoudnessAsMixed),
    };
    let peak_label = match o.true_peak {
        None => i18n::t(Key::ExportPeakDefault).to_string(),
        Some(v) => format!("{v:.1} dBTP"),
    };
    // The output shape the crop preview draws: the same math the export runs.
    // Only video formats crop: WAV is sound and FCPXML references the
    // sequence as it stands (the original shows no reframe overlay there).
    let probe = o.to_request(PathBuf::new(), false, fcpxml_enabled);
    let (out_w, out_h) = probe.output_size(snapshot.project_width, snapshot.project_height);
    let crops = is_video && probe.crops(snapshot.project_width, snapshot.project_height);
    let project_aspect = snapshot.project_width as f64 / snapshot.project_height.max(1) as f64;
    let crop_aspect = out_w as f64 / out_h.max(1) as f64;
    let geometry = state::reframe_geometry(
        project_aspect,
        crop_aspect,
        state::EXPORT_PREVIEW_W,
        state::EXPORT_PREVIEW_H,
        o.reframe,
    );
    let crop_x_label = format!("{:.2}", geometry.center.0);
    let crop_y_label = format!("{:.2}", geometry.center.1);
    let video_tracks = snapshot
        .timeline
        .tracks
        .iter()
        .filter(|track| track.kind == crate::view_model::TrackKind::Video)
        .count();
    let audio_tracks = snapshot
        .timeline
        .tracks
        .iter()
        .filter(|track| track.kind == crate::view_model::TrackKind::Audio)
        .count();
    // The summary counts follow the export's own range: with Range: In→Out
    // the project is cropped first, so the FCPXML box counts exactly what the
    // XML contains and the WAV size uses the clipped duration.
    let range = export_output_range(
        o.range_only,
        snapshot.timeline.duration,
        snapshot.in_point,
        snapshot.out_point,
    );
    let stats = export_summary_stats(
        o.range_only,
        snapshot.timeline.duration,
        range,
        snapshot
            .timeline
            .clips
            .iter()
            .map(|clip| (clip.start, clip.duration, clip.kind == ClipKind::Audio)),
        snapshot.timeline.markers.iter().map(|marker| marker.time),
    );
    // The FCPXML summary box (the original ExportSheet's xmlSummaryBox): what
    // the XML carries and what it cannot carry.
    let xml_summary = div()
        .w(px(state::EXPORT_PREVIEW_W))
        .h(px(state::EXPORT_PREVIEW_H))
        .p(px(12.0))
        .rounded(px(9.0))
        .bg(rgb(theme::p().sheet_field))
        .border_1()
        .border_color(rgb(theme::p().sheet_field_stroke))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::p().sheet_label))
                        .child(i18n::t(Key::ExportXmlSummaryTitle)),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::p().sheet_label))
                        .child(SharedString::from(range_length_label(stats.duration))),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
                .child(SharedString::from(crate::tf!(
                    i18n::t(Key::ExportXmlSummaryVideo),
                    video_tracks,
                    stats.video_clips
                ))),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
                .child(SharedString::from(crate::tf!(
                    i18n::t(Key::ExportXmlSummaryAudio),
                    audio_tracks,
                    stats.audio_clips
                ))),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
                .child(SharedString::from(if stats.markers > 0 {
                    crate::tf!(i18n::t(Key::ExportXmlSummaryEditsMarkers), stats.markers)
                } else {
                    i18n::t(Key::ExportXmlSummaryEdits).to_string()
                })),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::p().text_dim))
                .child(i18n::t(Key::ExportXmlSummaryNote)),
        );
    let preview_box: gpui::AnyElement = if is_xml {
        xml_summary.into_any_element()
    } else if !is_video {
        export_wav_placeholder().into_any_element()
    } else {
        export_crop_preview(snapshot, ui, geometry, crops, cx).into_any_element()
    };
    let summary = if is_xml {
        format!(
            "{} · {}×{} · {} · {}",
            i18n::t(Key::ExportXmlVersion),
            snapshot.project_width,
            snapshot.project_height,
            fps_label(snapshot.transport.fps),
            crate::tf!(i18n::t(Key::ExportXmlClips), stats.clip_count())
        )
    } else if !is_video {
        format!(
            "{} · {}",
            i18n::t(Key::ExportWavSummary),
            wav_estimated_size(stats.duration)
        )
    } else if crops {
        crate::tf!(
            i18n::t(Key::ExportOutputCrop),
            out_w,
            out_h,
            geometry.center.0,
            geometry.center.1
        )
    } else {
        crate::tf!(i18n::t(Key::ExportOutputNocrop), out_w, out_h)
    };
    let preview_column = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w(px(state::EXPORT_PREVIEW_W))
        .child(preview_box)
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::p().text_dim))
                .child(SharedString::from(summary)),
        );

    let toggles = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .when(!is_xml, |row| {
            row.child(
                div()
                    .w(px(i18n::export_label_width(86.0)))
                    .text_size(px(11.0))
                    .text_color(rgb(theme::p().text_dim))
                    .child(i18n::t(Key::ExportTruePeak)),
            )
            .child(card_button(
                &peak_label,
                "export-peak",
                UiAction::ExportToggle(2),
                false,
                cx,
            ))
        })
        .child(card_button(
            if o.range_only {
                i18n::t(Key::ExportRangeInOut)
            } else {
                i18n::t(Key::ExportRangeWhole)
            },
            "export-range",
            UiAction::ExportToggle(0),
            o.range_only,
            cx,
        ))
        .when(is_video, |row| {
            row.child(card_button(
                if o.include_audio {
                    i18n::t(Key::ExportAudioOn)
                } else {
                    i18n::t(Key::ExportAudioOff)
                },
                "export-audio",
                UiAction::ExportToggle(1),
                o.include_audio,
                cx,
            ))
        });

    let mut options = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .w(px(560.0))
        .child(
            field_box(&ui.export_path, focused)
                .id("export-field")
                .on_click(action_listener(cx, UiAction::Focus(TextFocus::ExportPath))),
        )
        .child(option_row(i18n::t(Key::ExportFormat), &format_label, 0, cx))
        .when(is_video, |card| {
            card.child(option_row(
                i18n::t(Key::ExportResolution),
                &shape_label,
                1,
                cx,
            ))
            // Custom shape sizes itself with the W/H steppers below, so the
            // Height option is only shown for the other shapes.
            .when(o.shape != 3, |card| {
                card.child(option_row(i18n::t(Key::ExportHeight), &height_label, 2, cx))
            })
            // The crop centre (the original export sheet's reframe): shown
            // only when the output crops the sequence's picture.
            .when(crops, |card| {
                card.child(option_row(
                    i18n::t(Key::ExportCropCentreX),
                    &crop_x_label,
                    5,
                    cx,
                ))
                .child(option_row(
                    i18n::t(Key::ExportCropCentreY),
                    &crop_y_label,
                    6,
                    cx,
                ))
            })
            .child(option_row(
                i18n::t(Key::ExportQuality),
                quality_label,
                3,
                cx,
            ))
        })
        .when(!is_xml, |card| {
            card.child(option_row(
                i18n::t(Key::ExportLoudness),
                loudness_label,
                4,
                cx,
            ))
        })
        .child(toggles)
        .when(is_xml, |card| {
            card.child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme::p().text_faint))
                    .child(i18n::t(Key::ExportXmlNote)),
            )
        })
        .when(is_video, |card| {
            card.child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme::p().text_faint))
                    .child(i18n::t(Key::ExportComposedNote)),
            )
        });
    if is_video && o.shape == 3 {
        options = options.child(
            div()
                .flex()
                .gap(px(6.0))
                .items_center()
                .child(card_button(
                    "W−",
                    "export-cw-",
                    UiAction::ExportCustom(0, -1),
                    false,
                    cx,
                ))
                .child(card_button(
                    "W+",
                    "export-cw+",
                    UiAction::ExportCustom(0, 1),
                    false,
                    cx,
                ))
                .child(card_button(
                    "H−",
                    "export-ch-",
                    UiAction::ExportCustom(1, -1),
                    false,
                    cx,
                ))
                .child(card_button(
                    "H+",
                    "export-ch+",
                    UiAction::ExportCustom(1, 1),
                    false,
                    cx,
                )),
        );
    }
    match &snapshot.export {
        Some(export) => {
            let progress = export.progress.clamp(0.0, 1.0) as f32;
            let (phase_text, running) = match &export.phase {
                ExportPhase::Running => (
                    crate::tf!(
                        i18n::t(Key::ExportExporting),
                        export.output,
                        progress * 100.0
                    ),
                    true,
                ),
                ExportPhase::Done(note) => (format!("{} — {note}", export.output), false),
                ExportPhase::Failed(error) => {
                    (crate::tf!(i18n::t(Key::ExportFailed), error), false)
                }
            };
            options = options
                .child(
                    div()
                        .w_full()
                        .h(px(8.0))
                        .rounded(px(4.0))
                        .bg(rgb(theme::p().field))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(progress))
                                .bg(rgb(theme::p().accent)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::p().text_dim))
                        .child(phase_text),
                );
            let mut buttons = div().flex().justify_end().gap(px(8.0));
            if running {
                buttons = buttons.child(card_button(
                    i18n::t(Key::CommonCancel),
                    "export-cancel",
                    UiAction::ExportCancel,
                    false,
                    cx,
                ));
            } else {
                buttons = buttons.child(card_button(
                    i18n::t(Key::CommonStart),
                    "export-start",
                    UiAction::ExportStart,
                    true,
                    cx,
                ));
            }
            buttons = buttons.child(card_button(
                i18n::t(Key::CommonClose),
                "export-close",
                UiAction::ExportClose,
                false,
                cx,
            ));
            options = options.child(buttons);
        }
        None => {
            options = options
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::p().text_faint))
                        .child(i18n::t(Key::ExportEnterPath)),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(card_button(
                            i18n::t(Key::CommonStart),
                            "export-start",
                            UiAction::ExportStart,
                            true,
                            cx,
                        ))
                        .child(card_button(
                            i18n::t(Key::CommonClose),
                            "export-close",
                            UiAction::ExportClose,
                            false,
                            cx,
                        )),
                );
        }
    }
    // Not `.occlude()`: the crop-frame drag relies on the root's own
    // mouse-move/mouse-up handlers, and GPUI hit-testing stops at a
    // BlockMouse hitbox (the root would never see the drag).
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(rgb(theme::p().sheet))
                .border_1()
                .border_color(rgb(theme::p().sheet_field_stroke))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(i18n::t(Key::TitleExport)),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(18.0))
                        .child(preview_column)
                        .child(options),
                ),
        )
}

/// The export preview with the crop window (the original ExportSheet's
/// `PreviewPlayerBox` + `reframeOverlay`): the project frame fitted into the
/// box, a dimmed surround and a bright frame around the window the export
/// keeps. Dragging the bright frame moves the crop centre; the canvas records
/// the box bounds so pointer positions map into the preview.
fn export_crop_preview(
    snapshot: &WorkspaceView,
    ui: &UiState,
    geometry: state::ReframeGeometry,
    crops: bool,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let (pic_x, pic_y, pic_w, pic_h) = geometry.picture;
    let (win_x, win_y, win_w, win_h) = geometry.window;
    let bounds_slot = ui.reframe_bounds.clone();
    let mut box_div = div()
        .id("export-crop-box")
        .relative()
        .w(px(state::EXPORT_PREVIEW_W))
        .h(px(state::EXPORT_PREVIEW_H))
        .rounded(px(9.0))
        .overflow_hidden()
        .bg(gpui::hsla(0.0, 0.0, 0.0, 1.0))
        .border_1()
        .border_color(rgb(theme::p().sheet_field_stroke))
        .child(
            widgets::canvas_of(move |bounds, _window, _cx| {
                if let Ok(mut slot) = bounds_slot.lock() {
                    *slot = Some(bounds);
                }
            })
            .absolute()
            .inset_0(),
        );
    match snapshot.transport.frame.clone() {
        Some(frame) => {
            box_div = box_div.child(
                gpui::img(frame)
                    .absolute()
                    .left(px(pic_x))
                    .top(px(pic_y))
                    .w(px(pic_w))
                    .h(px(pic_h)),
            );
        }
        None => {
            box_div = box_div.child(
                div()
                    .absolute()
                    .left(px(pic_x))
                    .top(px(pic_y))
                    .w(px(pic_w))
                    .h(px(pic_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .text_color(rgb(theme::p().text_faint))
                    .child(i18n::t(Key::ExportNoFrame)),
            );
        }
    }
    if crops {
        let dim = gpui::hsla(0.0, 0.0, 0.0, 0.6);
        let right = (state::EXPORT_PREVIEW_W - win_x - win_w).max(0.0);
        let bottom = (state::EXPORT_PREVIEW_H - win_y - win_h).max(0.0);
        box_div = box_div
            // Top / bottom / left / right of the bright window, dimmed.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h(px(win_y.max(0.0)))
                    .bg(dim),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px((win_y + win_h).max(0.0)))
                    .w_full()
                    .h(px(bottom))
                    .bg(dim),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(win_y.max(0.0)))
                    .w(px(win_x.max(0.0)))
                    .h(px(win_h.max(0.0)))
                    .bg(dim),
            )
            .child(
                div()
                    .absolute()
                    .left(px((win_x + win_w).max(0.0)))
                    .top(px(win_y.max(0.0)))
                    .w(px(right))
                    .h(px(win_h.max(0.0)))
                    .bg(dim),
            )
            // The bright window: the drag handle.
            .child(
                div()
                    .id("export-crop-window")
                    .absolute()
                    .left(px(win_x))
                    .top(px(win_y))
                    .w(px(win_w))
                    .h(px(win_h))
                    .border_1()
                    .border_color(gpui::hsla(0.0, 0.0, 1.0, 0.9))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                            this.on_reframe_down(event, cx);
                        }),
                    ),
            );
    }
    box_div
}

fn option_row(
    label: &'static str,
    value: &str,
    field: u8,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .w(px(i18n::export_label_width(86.0)))
                .text_size(px(11.0))
                .text_color(rgb(theme::p().sheet_label))
                .child(label),
        )
        .child(card_button(
            "‹",
            match field {
                0 => "export-f0-prev",
                1 => "export-f1-prev",
                2 => "export-f2-prev",
                3 => "export-f3-prev",
                4 => "export-f4-prev",
                5 => "export-f5-prev",
                _ => "export-f6-prev",
            },
            UiAction::ExportStep(field, -1),
            false,
            cx,
        ))
        .child(
            div()
                .flex_1()
                .h(px(26.0))
                .rounded(px(6.0))
                .bg(rgb(theme::p().sheet_field))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .text_color(rgb(theme::p().text))
                .child(SharedString::from(value.to_string())),
        )
        .child(card_button(
            "›",
            match field {
                0 => "export-f0-next",
                1 => "export-f1-next",
                2 => "export-f2-next",
                3 => "export-f3-next",
                4 => "export-f4-next",
                5 => "export-f5-next",
                _ => "export-f6-next",
            },
            UiAction::ExportStep(field, 1),
            false,
            cx,
        ))
}

/// The skimmer time for a hover over the lanes at `pointer_time`: the
/// original `EditorModel.skim` guards (`skimming`, paused, a non-empty
/// timeline) and its `snapFrame` (rounded to the frame grid), clamped to the
/// timeline. `None` means "no skimmer".
pub(crate) fn hover_skim_time(
    skimming: bool,
    playing: bool,
    duration: f64,
    fps: f64,
    pointer_time: f64,
) -> Option<f64> {
    if !(skimming && !playing && duration > 0.0) {
        return None;
    }
    let snapped = if fps.is_finite() && fps > 0.0 {
        (pointer_time * fps).round() / fps
    } else {
        pointer_time
    };
    Some(snapped.clamp(0.0, duration))
}

/// The hover arm of the lanes pointer move (no drag active): applies the
/// skimmer through `Backend::set_skim` only — it can never seek or move the
/// playhead. Returns true when the skimmer changed.
pub(crate) fn hover_lanes_skim(
    ui: &mut UiState,
    backend: &BackendHandle,
    duration: f64,
    fps: f64,
    pointer_time: f64,
) -> bool {
    let playing = backend.with(|backend| backend.is_playing());
    let next = hover_skim_time(ui.skimming, playing, duration, fps, pointer_time);
    if ui.skim_time == next {
        return false;
    }
    let previous = ui.skim_time;
    ui.skim_time = next;
    backend.with(|backend| backend.set_skim(next));
    // The original `EditorModel.skim(to:)` also plays the 80 ms scrub snippet
    // at each new skimmer position with audio scrubbing on
    // (`EditorModel.swift:1288-1303`, guarded by `audioScrub && !isPlaying`);
    // leaving skimming / turning Skim off silences it. The backend's
    // `scrub_audio` re-reads `app.audioScrubbing`, shares the one output
    // stream with playhead scrubbing and throttles to `MIN_SCRUB_INTERVAL`.
    // Scripted runs (`--script hover`) keep their documented semantics: only
    // the skimmer preview moves, no audio stream is opened or snippet played
    // (the script has its own `scrub` verb), so a user setting
    // `app.audioScrubbing = true` cannot change what `hover` does under test.
    if !ui.script_mode {
        match next {
            Some(time) if ui.audio_scrubbing => {
                backend.with(|backend| backend.scrub_audio(time));
            }
            Some(_) => {}
            None => {
                if previous.is_some() {
                    backend.with(|backend| backend.stop_scrub());
                }
            }
        }
    }
    true
}

/// Pointer movement (points) up to which pressing the lanes' +Video/+Audio
/// strip counts as a click that adds the track; a drag boxes/does nothing.
const NEW_TRACK_CLICK_SLOP: f64 = 4.0;

/// Whether a drag belongs to the lanes (started and finished there). Only
/// these are consumed by `lanes_up_core`; root-level drags (inspector
/// sliders/wheels, export crop, track gain pill, splitters) stay for
/// `on_root_mouse_up`.
fn is_lanes_drag(drag: &DragState) -> bool {
    matches!(
        drag,
        DragState::Trim { .. }
            | DragState::Move { .. }
            | DragState::Marquee { .. }
            | DragState::CaptionMarquee { .. }
            | DragState::Scrub
            | DragState::Fade { .. }
            | DragState::Gain { .. }
            | DragState::NewTrackZone { .. }
            // A marker drag starts on the ruler and may be released over
            // the lanes: finishing it here commits its live edit, or leaves
            // it to `root_mouse_up_core` when the release lands elsewhere.
            | DragState::Marker { .. }
    )
}

/// The command an Add Track zone (header + zone or lanes strip) runs.
pub(crate) fn add_track_command(audio: bool) -> &'static str {
    if audio {
        "addAudioTrack"
    } else {
        "addVideoTrack"
    }
}

/// The gain pill's initial edit text (original `GainPill` tap): "-60" at
/// the bottom of the range, otherwise `%.1f` with an ASCII minus.
pub(crate) fn track_gain_edit_text(db: f64) -> String {
    if db <= -59.5 {
        "-60".to_string()
    } else {
        format!("{db:.1}")
    }
}

/// Parses the gain pill's typed text (original `GainPill.commit`): commas
/// become dots, the real minus `−` becomes `-`, characters outside
/// `0123456789.-` are dropped, and a valid number is rounded to 0.1 dB and
/// clamped to −60…+12 dB. `None` when nothing parses (the edit closes with
/// the level unchanged).
pub(crate) fn parse_track_gain_text(text: &str) -> Option<f64> {
    let cleaned: String = text
        .replace(',', ".")
        .replace('−', "-")
        .chars()
        .filter(|ch| "0123456789.-".contains(*ch))
        .collect();
    let value: f64 = cleaned.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some(((value * 10.0).round() / 10.0).clamp(-60.0, 12.0))
}

/// The gain-pill drag's dB for a horizontal pointer move `dx` (points):
/// `GainPill` drags sideways at 0.15 dB/pt from the value at drag start,
/// rounds to 0.1 dB and clamps to −60…+12 dB; a move shorter than the
/// gesture's 3 pt minimum leaves the value unchanged (`TimelinePanel.swift`
/// `GainPill`).
pub(crate) fn track_gain_drag_db(start_db: f64, dx: f32) -> f64 {
    if f64::from(dx).abs() < 3.0 {
        return start_db;
    }
    let raw = start_db + f64::from(dx) * 0.15;
    let rounded = (raw * 10.0).round() / 10.0;
    rounded.clamp(-60.0, 12.0)
}

/// The fade lengths after dragging a fade dot to `pointer_time` (original
/// `TimelineCanvas.swift:667–681`): the snapped distance from the clip's
/// start (fade in) or end (fade out), clamped to 0 and to the clip's
/// duration minus the other fade; the other fade stays as it was.
fn fade_drag_values(
    fade_in: bool,
    fps: f64,
    start: f64,
    duration: f64,
    original_in: f64,
    original_out: f64,
    pointer_time: f64,
) -> (f64, f64) {
    let end = start + duration;
    if fade_in {
        let snapped = snap_frame(fps, pointer_time - start);
        let fin = snapped.clamp(0.0, (duration - original_out).max(0.0));
        (fin, original_out)
    } else {
        let snapped = snap_frame(fps, end - pointer_time);
        let fout = snapped.clamp(0.0, (duration - original_in).max(0.0));
        (original_in, fout)
    }
}

/// The clip gain-line drag's dB at pointer y (original
/// `TimelineCanvas.swift:683–690`): the fraction moves by `(y - start_y) /
/// height`, goes through `interaction::gain_db` (clamped 0.1…0.92, rounded
/// to 0.1 dB) and reads -60 dB below -59.5 dB.
fn clip_gain_drag_db(start_norm: f64, start_y: f64, y: f64, height: f64) -> f64 {
    let norm = start_norm + (y - start_y) / height.max(1.0);
    let db = gain_db(norm);
    if db <= -59.5 { -60.0 } else { db }
}

/// The distance a sticky trim applies: the previewed edge minus the edge's
/// position before the drag.
fn sticky_delta(preview: f64, edge_time: f64) -> f64 {
    preview - edge_time
}

/// The 0…1 ratio of a pointer x inside a slider's painted bounds.
fn slider_ratio_at(bounds: Bounds<Pixels>, x: f32) -> f64 {
    let left = f32::from(bounds.origin.x);
    let width = f32::from(bounds.size.width).max(1.0);
    (f64::from(x - left) / f64::from(width)).clamp(0.0, 1.0)
}

/// The unit-disc colour-wheel coordinates for a pointer over a wheel.
fn wheel_point_at(bounds: Bounds<Pixels>, x: f32, y: f32) -> (f64, f64) {
    let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0;
    let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0;
    let travel = (f32::from(bounds.size.width) / 2.0 - 8.0).max(4.0);
    let mut wx = f64::from((x - cx) / travel);
    let mut wy = f64::from((y - cy) / travel);
    let len = (wx * wx + wy * wy).sqrt();
    if len > 1.0 {
        wx /= len;
        wy /= len;
    }
    (wx, wy)
}

// ---- E2E script driver methods (no GPUI context; the script runner calls
// these through the window's entity update, so the same core logic as the
// window's handlers runs) ----------------------------------------------------

#[allow(dead_code)]
fn point_in(bounds: Bounds<Pixels>, x: Pixels, y: Pixels) -> bool {
    x >= bounds.origin.x
        && x < bounds.origin.x + bounds.size.width
        && y >= bounds.origin.y
        && y < bounds.origin.y + bounds.size.height
}

#[allow(dead_code)]
impl Workspace {
    /// Runs one keystroke through the real key handler.
    pub(crate) fn script_key(&mut self, keystroke: &gpui::Keystroke) {
        self.handle_key_core(keystroke, None, None);
    }

    /// Runs one command of the shared table by id.
    pub(crate) fn script_command(&mut self, id: &'static str) {
        self.run_command_core(id, None);
    }

    pub(crate) fn script_click(&mut self, x: f32, y: f32) -> Result<(), String> {
        let px_x = px(x);
        let px_y = px(y);
        let lane_bounds = *self
            .ui
            .lane_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let ruler_bounds = *self
            .ui
            .ruler_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if lane_bounds.is_some_and(|b| point_in(b, px_x, px_y)) {
            self.lanes_down_core(px_x, px_y, false, false);
            self.lanes_up_core(px_x, px_y);
            Ok(())
        } else if ruler_bounds.is_some_and(|b| point_in(b, px_x, px_y)) {
            self.ruler_down_core(px_x, px_y, false);
            self.ruler_up_core();
            Ok(())
        } else {
            Err(format!("click ({x:.0},{y:.0}) is outside the timeline"))
        }
    }

    pub(crate) fn script_drag(&mut self, x1: f32, y1: f32, x2: f32, y2: f32) -> Result<(), String> {
        let lane_bounds = *self
            .ui
            .lane_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !lane_bounds.is_some_and(|b| point_in(b, px(x1), px(y1))) {
            return Err(format!("drag start ({x1:.0},{y1:.0}) is outside the lanes"));
        }
        self.lanes_down_core(px(x1), px(y1), false, false);
        let steps = 8;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            self.lanes_move_core(px(x1 + (x2 - x1) * t), px(y1 + (y2 - y1) * t), false, false);
        }
        self.lanes_up_core(px(x2), px(y2));
        Ok(())
    }

    fn script_clip_center(&self, index: usize) -> Result<(f32, f32, f64), String> {
        let snapshot = self
            .backend
            .with(|backend| backend.timeline())
            .ok_or_else(|| "no open project".to_string())?;
        let row = snapshot
            .clips
            .get(index)
            .ok_or_else(|| format!("clip index {index} out of range ({})", snapshot.clips.len()))?;
        let lane_bounds = (*self
            .ui
            .lane_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .ok_or_else(|| "the timeline has not been laid out yet".to_string())?;
        let width = f32::from(lane_bounds.size.width);
        let geometry = self.geometry_for(&snapshot, width);
        let rect = geometry
            .clip_rect(row)
            .ok_or_else(|| format!("clip {index} is not on a visible track"))?;
        let cx = rect.x + rect.width / 2.0;
        let cy = rect.y + rect.height / 2.0 - INTERACTION_RULER_HEIGHT;
        Ok((
            f32::from(lane_bounds.origin.x) + cx as f32,
            f32::from(lane_bounds.origin.y) + cy as f32,
            geometry.pixels_per_second,
        ))
    }

    pub(crate) fn script_click_clip(&mut self, index: usize) -> Result<(), String> {
        let (x, y, _) = self.script_clip_center(index)?;
        self.lanes_down_core(px(x), px(y), false, false);
        self.lanes_up_core(px(x), px(y));
        Ok(())
    }

    /// Selects the clip at `index` (document order) without a click.
    pub(crate) fn script_select(&mut self, index: usize) -> Result<(), String> {
        let snapshot = self
            .backend
            .with(|backend| backend.timeline())
            .ok_or_else(|| "no open project".to_string())?;
        let row = snapshot
            .clips
            .get(index)
            .ok_or_else(|| format!("clip index {index} out of range ({})", snapshot.clips.len()))?;
        self.backend
            .with(|backend| backend.set_selection(vec![row.id]));
        Ok(())
    }

    /// Drags a clip's head/tail edge to timeline time `to` through the real
    /// hit-test and TrimDrag logic.
    pub(crate) fn script_drag_edge(
        &mut self,
        index: usize,
        head: bool,
        to: f64,
    ) -> Result<(), String> {
        let snapshot = self
            .backend
            .with(|backend| backend.timeline())
            .ok_or_else(|| "no open project".to_string())?;
        let row = snapshot
            .clips
            .get(index)
            .ok_or_else(|| format!("clip index {index} out of range"))?;
        let lane_bounds = (*self
            .ui
            .lane_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .ok_or_else(|| "the timeline has not been laid out yet".to_string())?;
        let width = f32::from(lane_bounds.size.width);
        let geometry = self.geometry_for(&snapshot, width);
        let rect = geometry
            .clip_rect(row)
            .ok_or_else(|| "clip is not on a visible track".to_string())?;
        let pps = geometry.pixels_per_second;
        let edge_t = if head { row.start } else { row.end() };
        let offset_px = 3.0_f32;
        let offset_t = f64::from(offset_px) / pps;
        // Grab just inside the clip at the edge.
        let start_t = if head {
            edge_t + offset_t
        } else {
            edge_t - offset_t
        };
        let end_t = if head { to + offset_t } else { to - offset_t };
        // Use the time→x map directly so the pointer time is exact.
        let time_x = |t: f64| -> f32 { f32::from(lane_bounds.origin.x) + g_x(&geometry, t) as f32 };
        let y = f32::from(lane_bounds.origin.y) + (rect.y + rect.height / 2.0) as f32
            - INTERACTION_RULER_HEIGHT as f32;
        let x1 = time_x(start_t);
        let x2 = time_x(end_t);
        self.lanes_down_core(px(x1), px(y), false, false);
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            self.lanes_move_core(px(x1 + (x2 - x1) * t), px(y), false, false);
        }
        self.lanes_up_core(px(x2), px(y));
        let _ = edge_t;
        Ok(())
    }

    /// Drags a clip body by `delta` seconds (the move drag + ghost commit).
    pub(crate) fn script_drag_clip(&mut self, index: usize, delta: f64) -> Result<(), String> {
        let (x, y, pps) = self.script_clip_center(index)?;
        let dx = (delta * pps) as f32;
        let lane_bounds = (*self
            .ui
            .lane_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .ok_or_else(|| "the timeline has not been laid out yet".to_string())?;
        let _ = lane_bounds;
        self.lanes_down_core(px(x), px(y), false, false);
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            self.lanes_move_core(px(x + dx * t), px(y), false, false);
        }
        self.lanes_up_core(px(x + dx), px(y));
        Ok(())
    }

    /// Drags the timeline marker at `index` (document order) from its flag
    /// on the ruler to timeline time `to` through the real ruler hit test,
    /// drag threshold, snapping and release (one undo step).
    pub(crate) fn script_drag_marker(&mut self, index: usize, to: f64) -> Result<(), String> {
        let snapshot = self
            .backend
            .with(|backend| backend.timeline())
            .ok_or_else(|| "no open project".to_string())?;
        let row = snapshot.markers.get(index).cloned().ok_or_else(|| {
            format!(
                "marker index {index} out of range ({})",
                snapshot.markers.len()
            )
        })?;
        let ruler_bounds = (*self
            .ui
            .ruler_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .ok_or_else(|| "the timeline has not been laid out yet".to_string())?;
        let width = f32::from(ruler_bounds.size.width);
        let geometry = self.geometry_for(&snapshot, width);
        let origin_x = f32::from(ruler_bounds.origin.x);
        let y = f32::from(ruler_bounds.origin.y) + 10.0;
        let marker_x = origin_x + g_x(&geometry, row.time) as f32;
        let playhead_x = origin_x + g_x(&geometry, self.playhead_for()) as f32;
        // The ruler hit box runs from 4 px left of the flag to 12 px + the
        // label; the playhead wins within 6 px, so pick the first offset
        // inside the box that is clear of it.
        let label = editroom_editor::interaction::marker_label_width(&row.name) as f32;
        let mut start_x = None;
        let mut offset = 7.0_f32;
        while offset <= 12.0 + label {
            let candidate = marker_x + offset;
            if (candidate - playhead_x).abs() > 6.0 {
                start_x = Some(candidate);
                break;
            }
            offset += 1.0;
        }
        let start_x = start_x.ok_or_else(|| {
            format!(
                "drag-marker {index}: the playhead covers the marker flag at {} s",
                row.time
            )
        })?;
        let end_x = origin_x + g_x(&geometry, to) as f32;
        // Moves under the drag threshold would behave like a click (opening
        // the panel instead of moving): refuse them explicitly, both for the
        // nominal marker shift and for the actual pointer travel from the
        // chosen press point.
        let marker_shift_px = ((to - row.time).abs() * geometry.pixels_per_second) as f32;
        if marker_shift_px < MARKER_DRAG_THRESHOLD as f32
            || (end_x - start_x).abs() < MARKER_DRAG_THRESHOLD as f32
        {
            return Err(format!(
                "drag-marker {index}: moving marker {index} from {} s to {to} s is under the {} px drag threshold",
                row.time, MARKER_DRAG_THRESHOLD
            ));
        }
        self.ruler_down_core(px(start_x), px(y), false);
        match &self.drag {
            DragState::Marker { id, .. } if *id == row.id => {}
            DragState::Marker { .. } => {
                self.drag = DragState::None;
                return Err(format!(
                    "drag-marker {index}: pressing the ruler at ({start_x:.1},{y:.1}) hit another marker's flag"
                ));
            }
            _ => {
                self.drag = DragState::None;
                return Err(format!(
                    "drag-marker {index}: pressing the ruler at ({start_x:.1},{y:.1}) did not hit marker {index}"
                ));
            }
        }
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            self.ruler_move_core(px(start_x + (end_x - start_x) * t), false);
        }
        self.ruler_up_core();
        Ok(())
    }

    pub(crate) fn script_grade(&mut self, field: &str, value: f64) -> Result<(), String> {
        let field = match field {
            "exposure" => GradeField::Exposure,
            "contrast" => GradeField::Contrast,
            "saturation" => GradeField::Saturation,
            "temperature" | "temp" => GradeField::Temperature,
            "tint" => GradeField::Tint,
            "shadows_level" | "shadows" => GradeField::ShadowsLevel,
            "midtones_level" | "midtones" => GradeField::MidtonesLevel,
            "highlights_level" | "highlights" => GradeField::HighlightsLevel,
            "look_intensity" => GradeField::LookIntensity,
            other => return Err(format!("unknown grade field {other:?}")),
        };
        if self.backend.with(|backend| backend.selection()).is_empty() {
            self.script_select(0)?;
        }
        self.apply_inspector_action(InspectorAction::Grade { field, value });
        Ok(())
    }

    pub(crate) fn script_inspector_scroll(&mut self, px: f64) {
        self.ui.inspector_scroll = (px as f32).clamp(0.0, 900.0);
    }

    /// Scrolls the Settings panel's key list (the wheel scroll's target), so
    /// the E2E can photograph the `app.*` rows near the end of the list.
    pub(crate) fn script_settings_scroll(&mut self, px: f32) {
        let (viewport, content) = self
            .ui
            .settings_metrics
            .lock()
            .map(|metrics| *metrics)
            .unwrap_or((0.0, 0.0));
        self.ui.settings_scroll = if content > viewport {
            px.clamp(0.0, content - viewport)
        } else {
            px.max(0.0)
        };
    }

    pub(crate) fn script_panel(&mut self, name: &str) -> Result<(), String> {
        self.ui.panel = match name {
            "none" => Panel::None,
            "search" => Panel::Search,
            "magic" => Panel::Magic,
            "settings" => Panel::Settings,
            "mcp" => Panel::Mcp,
            other => return Err(format!("unknown panel {other:?}")),
        };
        self.ui.settings_scroll = 0.0;
        if self.ui.panel != Panel::None {
            self.close_popups_core();
        }
        Ok(())
    }

    pub(crate) fn script_wheel(&mut self, kind: &str, x: f64, y: f64) -> Result<(), String> {
        if self.backend.with(|backend| backend.selection()).is_empty() {
            self.script_select(0)?;
        }
        let wheel = match kind {
            "shadows" => WheelKind::Shadows,
            "midtones" => WheelKind::Midtones,
            "highlights" => WheelKind::Highlights,
            other => return Err(format!("unknown wheel {other:?}")),
        };
        self.apply_inspector_action(InspectorAction::Wheel { wheel, x, y });
        Ok(())
    }

    pub(crate) fn script_lut(&mut self, path: Option<String>) -> Result<(), String> {
        if self.backend.with(|backend| backend.selection()).is_empty() {
            self.script_select(0)?;
        }
        self.apply_inspector_action(InspectorAction::SetLut { path });
        Ok(())
    }

    pub(crate) fn script_look(&mut self, name: Option<String>) -> Result<(), String> {
        if self.backend.with(|backend| backend.selection()).is_empty() {
            self.script_select(0)?;
        }
        self.apply_inspector_action(InspectorAction::Look(name));
        Ok(())
    }

    pub(crate) fn script_magic_apply(&mut self) -> Result<(), String> {
        self.backend.with(|backend| backend.magic_apply())
    }

    /// Runs one provider check; the outcome lives in `magic.provider_check`
    /// (and the status line), so the script continues even when the check
    /// reports a connectivity/configuration error.
    /// Applies one text-style field through the same `InspectorAction` the
    /// inspector controls send (`string`, `font`, `bold`, `size`, `color`,
    /// `x`, `y`, `tracking`, `outline`, `shadow`).
    pub(crate) fn script_text_set(&mut self, field: &str, value: &str) -> Result<(), String> {
        if self.backend.with(|backend| backend.selection()).is_empty() {
            self.script_select(0)?;
        }
        let action = match field {
            "string" => InspectorAction::SetTextString(value.to_string()),
            "font" => InspectorAction::SetTextFont(value.to_string()),
            "bold" => InspectorAction::SetTextBold(
                crate::settings_ui::parse_bool(value).map_err(|_| format!("bad bool {value:?}"))?,
            ),
            "size" => InspectorAction::SetTextSize(
                value
                    .parse::<f64>()
                    .map_err(|_| format!("bad size {value:?}"))?,
            ),
            "color" => InspectorAction::SetTextColorHex(value.to_string()),
            "x" => InspectorAction::SetTextPosition {
                x: Some(value.parse().map_err(|_| format!("bad x {value:?}"))?),
                y: None,
            },
            "y" => InspectorAction::SetTextPosition {
                x: None,
                y: Some(value.parse().map_err(|_| format!("bad y {value:?}"))?),
            },
            "tracking" => {
                let number: f64 = value
                    .parse()
                    .map_err(|_| format!("bad tracking {value:?}"))?;
                InspectorAction::SetTextTracking((number.abs() >= 1e-9).then_some(number))
            }
            "outline" => InspectorAction::SetTextOutline(
                crate::settings_ui::parse_bool(value).map_err(|_| format!("bad bool {value:?}"))?,
            ),
            "shadow" => InspectorAction::SetTextShadow(
                crate::settings_ui::parse_bool(value).map_err(|_| format!("bad bool {value:?}"))?,
            ),
            other => return Err(format!("unknown text field {other:?}")),
        };
        self.apply_inspector_action(action);
        Ok(())
    }

    /// Applies one caption style field (the inspector's caption panel /
    /// E2E script): reads the current style from the snapshot, changes the
    /// one field and sends the whole style through the backend (one undo
    /// step; the editor coalesces consecutive caption edits, so call
    /// `end_live_edit` when a drag/typing session ends).
    pub(crate) fn script_caption_style(&mut self, field: &str, value: &str) -> Result<(), String> {
        let view = self.backend.snapshot();
        if !view.captions.present {
            return Err("no caption track (add captions first)".to_string());
        }
        let mut style = view.captions.style.clone();
        let parse_f = |what: &str| -> Result<f64, String> {
            value
                .parse::<f64>()
                .map_err(|_| format!("bad {what} {value:?}"))
        };
        let parse_color = |text: &str| -> Result<editroom_project::Rgba, String> {
            let hex = text.trim().trim_start_matches('#');
            if !hex.is_ascii() {
                return Err(format!("bad colour {text:?} (use #RRGGBB or #RRGGBBAA)"));
            }
            let byte = |part: &str| -> Result<f64, String> {
                u8::from_str_radix(part, 16)
                    .map(|v| f64::from(v) / 255.0)
                    .map_err(|_| format!("bad colour {text:?}"))
            };
            match hex.len() {
                6 => Ok(editroom_project::Rgba {
                    r: byte(&hex[0..2])?,
                    g: byte(&hex[2..4])?,
                    b: byte(&hex[4..6])?,
                    a: 1.0,
                }),
                8 => Ok(editroom_project::Rgba {
                    r: byte(&hex[0..2])?,
                    g: byte(&hex[2..4])?,
                    b: byte(&hex[4..6])?,
                    a: byte(&hex[6..8])?,
                }),
                _ => Err(format!("bad colour {text:?} (use #RRGGBB or #RRGGBBAA)")),
            }
        };
        match field {
            "size" => style.size = parse_f("size")?,
            "y" | "position" => style.y = parse_f("y")?,
            "x" => {
                style.x =
                    if value.eq_ignore_ascii_case("none") || value.eq_ignore_ascii_case("auto") {
                        None
                    } else {
                        Some(parse_f("x")?)
                    };
            }
            "highlight" => {
                style.highlight = crate::settings_ui::parse_bool(value)?;
            }
            "color" | "text_color" => style.text_color = parse_color(value)?,
            "highlight_color" => style.highlight_color = parse_color(value)?,
            "outline" => style.outline = crate::settings_ui::parse_bool(value)?,
            "outline_color" => style.outline_color = parse_color(value)?,
            "font" => {
                let trimmed = value.trim();
                style.font_name = if trimmed.is_empty()
                    || trimmed.eq_ignore_ascii_case("none")
                    || trimmed.eq_ignore_ascii_case("system")
                {
                    None
                } else {
                    Some(trimmed.to_owned())
                };
            }
            "bold" => {
                style.bold = if crate::settings_ui::parse_bool(value)? {
                    None
                } else {
                    Some(false)
                };
            }
            "tracking" => {
                let tracking = parse_f("tracking")?;
                style.tracking = if tracking.abs() < 1e-9 {
                    None
                } else {
                    Some(tracking)
                };
            }
            "shadow" => {
                // `shadow true` enables a shadow (creating the default one
                // when there is none); `shadow false` removes it (None, the
                // same as the original Shadow › Reset).
                if crate::settings_ui::parse_bool(value)? {
                    style.shadow.get_or_insert_with(Default::default).on = true;
                } else {
                    style.shadow = None;
                }
            }
            "shadow_color" => {
                let shadow = style.shadow.get_or_insert_with(Default::default);
                shadow.on = true;
                shadow.color = parse_color(value)?;
            }
            "shadow_opacity" => {
                let shadow = style.shadow.get_or_insert_with(Default::default);
                shadow.on = true;
                shadow.opacity = parse_f("shadow opacity")?;
            }
            "shadow_blur" => {
                let shadow = style.shadow.get_or_insert_with(Default::default);
                shadow.on = true;
                shadow.blur = parse_f("shadow blur")?;
            }
            "shadow_distance" => {
                let shadow = style.shadow.get_or_insert_with(Default::default);
                shadow.on = true;
                shadow.distance = parse_f("shadow distance")?;
            }
            "shadow_angle" => {
                // `none` clears the angle only when a shadow exists; it must
                // not create (and enable) a default shadow as a side effect.
                if value.eq_ignore_ascii_case("none") || value.eq_ignore_ascii_case("auto") {
                    if let Some(shadow) = style.shadow.as_mut() {
                        shadow.angle = None;
                    }
                } else {
                    let shadow = style.shadow.get_or_insert_with(Default::default);
                    shadow.on = true;
                    shadow.angle = Some(parse_f("shadow angle")?);
                }
            }
            "align" => {
                style.align = match value.trim().to_ascii_lowercase().as_str() {
                    "left" => Some(editroom_project::captions::CaptionAlign::Left),
                    "center" => None,
                    "right" => Some(editroom_project::captions::CaptionAlign::Right),
                    other => return Err(format!("align must be left/center/right, got {other:?}")),
                };
            }
            "reveal" => {
                style.reveal = crate::settings_ui::parse_bool(value)?.then_some(true);
            }
            other => return Err(format!("unknown caption style field {other:?}")),
        }
        self.backend
            .with(|backend| backend.set_caption_style(style))
    }

    pub(crate) fn script_caption_reset_style(&mut self) -> Result<(), String> {
        self.backend.with(|backend| backend.reset_caption_style())
    }

    pub(crate) fn script_caption_hidden(&mut self, hidden: bool) -> Result<(), String> {
        self.backend
            .with(|backend| backend.set_captions_hidden(hidden))
    }

    /// Replaces one caption block's text; `block` is a snapshot block index
    /// or a block id (`CaptionBlockView::id`).
    pub(crate) fn script_caption_text(&mut self, block: &str, text: &str) -> Result<(), String> {
        let view = self.backend.snapshot();
        let id = match block.parse::<usize>() {
            Ok(index) => view
                .captions
                .blocks
                .get(index)
                .map(|found| found.id.clone())
                .ok_or_else(|| {
                    format!(
                        "caption block index {index} out of range ({})",
                        view.captions.blocks.len()
                    )
                })?,
            Err(_) => block.to_string(),
        };
        self.backend
            .with(|backend| backend.set_caption_text(&id, text))
    }

    pub(crate) fn script_caption_remove_track(&mut self) -> Result<(), String> {
        self.backend.with(|backend| backend.remove_caption_track())
    }

    /// Resolves a caption block argument: a snapshot `captions.blocks` index
    /// or a block id (`CaptionBlockView::id`).
    fn script_caption_block_id(&self, block: &str) -> Result<String, String> {
        let view = self.backend.snapshot();
        match block.parse::<usize>() {
            Ok(index) => view
                .captions
                .blocks
                .get(index)
                .map(|found| found.id.clone())
                .ok_or_else(|| {
                    format!(
                        "caption block index {index} out of range ({})",
                        view.captions.blocks.len()
                    )
                }),
            Err(_) => {
                if view.captions.blocks.iter().any(|b| b.id == block) {
                    Ok(block.to_string())
                } else {
                    Err(format!("no caption block {block:?}"))
                }
            }
        }
    }

    /// Picks one caption block (`caption-select`, or ⇧-click with
    /// `caption-toggle`), letting the picked clips go like a lanes click.
    pub(crate) fn script_caption_select(
        &mut self,
        block: &str,
        toggle: bool,
    ) -> Result<(), String> {
        let id = self.script_caption_block_id(block)?;
        if toggle {
            let mut picked = self.ui.caption_selection.clone();
            if let Some(i) = picked.iter().position(|picked| picked == &id) {
                picked.remove(i);
            } else {
                picked.push(id);
            }
            self.select_captions_core(picked);
        } else {
            self.select_captions_core(vec![id]);
        }
        Ok(())
    }

    /// The caption header's click (`focusCaptions`).
    pub(crate) fn script_caption_focus(&mut self) {
        self.focus_captions_core();
    }

    /// Double-clicks a caption block: pick it, seek to its middle and focus
    /// the inspector's text field (`captionEditRequest`).
    pub(crate) fn script_caption_edit(&mut self, block: &str) -> Result<(), String> {
        let id = self.script_caption_block_id(block)?;
        self.request_caption_edit_core(&id);
        self.take_caption_edit_request_core();
        Ok(())
    }

    /// Replaces the focused caption text field's buffer as if typed: drives
    /// the live `set_caption_text` (empty text waits for more typing, like
    /// the original `typeCaptionText`).
    pub(crate) fn script_caption_type(&mut self, text: &str) -> Result<(), String> {
        if self.ui.text_focus != TextFocus::CaptionText {
            return Err("no caption text field is focused (caption-edit first)".to_string());
        }
        self.ui.caption_text.set_text(text);
        self.caption_text_typed_core();
        Ok(())
    }

    /// Enter in the caption text field: commit the words (one undo step;
    /// emptied, the caption's words are left out).
    pub(crate) fn script_caption_commit(&mut self) -> Result<(), String> {
        if self.ui.text_focus != TextFocus::CaptionText {
            return Err("no caption text field is focused".to_string());
        }
        self.ui.text_focus = TextFocus::None;
        self.commit_caption_text_edit_core();
        Ok(())
    }

    /// Esc in the caption text field: roll the live typing back.
    pub(crate) fn script_caption_cancel(&mut self) -> Result<(), String> {
        if self.ui.text_focus != TextFocus::CaptionText {
            return Err("no caption text field is focused".to_string());
        }
        self.cancel_caption_text_edit_core();
        Ok(())
    }

    /// Folds or unfolds one caption inspector section (`style` / `shadow` /
    /// `transform`), the header's click.
    pub(crate) fn script_caption_section(&mut self, name: &str, open: bool) -> Result<(), String> {
        match name {
            "caption" => self.ui.caption_caption_open = open,
            "style" => self.ui.caption_style_open = open,
            "shadow" => self.ui.caption_shadow_open = open,
            "transform" => self.ui.caption_transform_open = open,
            other => {
                return Err(format!(
                    "unknown caption section {other:?} (caption, style, shadow or transform)"
                ));
            }
        }
        Ok(())
    }

    /// Opens the caption block / row context menu at a block (snapshot
    /// index or id) or `blank` for the empty caption track: the same core
    /// the lanes right-click runs.
    pub(crate) fn script_caption_menu(&mut self, block: &str) -> Result<(), String> {
        let bounds = self
            .ui
            .lane_bounds
            .lock()
            .ok()
            .and_then(|bounds| *bounds)
            .ok_or_else(|| "the lanes are not laid out yet".to_string())?;
        let snapshot = self
            .backend
            .with(|backend| backend.timeline())
            .ok_or_else(|| "no project timeline".to_string())?;
        let geometry = self.geometry_for(&snapshot, f32::from(bounds.size.width));
        let caption_top = geometry
            .caption_y
            .ok_or_else(|| "no caption track".to_string())?;
        let row_center = caption_top + editroom_editor::interaction::CAPTION_ROW_HEIGHT / 2.0
            - geometry.scroll_y;
        let (wx, wy) = if block == "blank" {
            let lx = geometry.x(snapshot.duration + 10.0);
            (
                bounds.origin.x + px(lx as f32),
                bounds.origin.y + px(row_center as f32),
            )
        } else {
            let id = self.script_caption_block_id(block)?;
            let view = self.backend.snapshot();
            let target = view
                .captions
                .blocks
                .iter()
                .find(|b| b.id == id)
                .ok_or_else(|| format!("no caption block {block:?}"))?;
            let rect = geometry
                .caption_rect(target.start, target.end)
                .ok_or_else(|| "no caption rect".to_string())?;
            (
                bounds.origin.x + px((rect.x + rect.width / 2.0) as f32),
                bounds.origin.y
                    + px(
                        (rect.y + rect.height / 2.0 - editroom_editor::interaction::RULER_HEIGHT)
                            as f32,
                    ),
            )
        };
        if self.lanes_right_down_core(wx, wy) {
            Ok(())
        } else {
            Err("the right-click point is not on the caption track".to_string())
        }
    }

    /// Runs one entry of the open caption context menu by its id (the row
    /// click's action), after closing the menu. Only caption entries are
    /// accepted so the script cannot accidentally run an unrelated menu.
    pub(crate) fn script_caption_menu_pick(&mut self, entry_id: &str) -> Result<(), String> {
        let menu = self
            .ui
            .context_menu
            .clone()
            .ok_or_else(|| "no context menu is open".to_string())?;
        let entry = menu
            .items
            .iter()
            .find_map(|item| match item {
                crate::context_menu::MenuItem::Entry(entry) if entry.id == entry_id => Some(entry),
                _ => None,
            })
            .ok_or_else(|| format!("no context menu entry {entry_id:?}"))?;
        if !entry.enabled {
            return Err(format!("the {entry_id:?} entry is disabled"));
        }
        let action = entry
            .action
            .clone()
            .ok_or_else(|| format!("the {entry_id:?} entry runs nothing"))?;
        self.close_context_menu_core();
        match action {
            UiAction::CaptionEditBlock(id) => self.caption_edit_block_core(&id),
            UiAction::CaptionDeleteSelected => self.delete_selected_captions_core(),
            UiAction::CaptionRemoveFromClip(clip) => self.remove_captions_from_clip_core(clip),
            UiAction::CaptionHidden(hidden) => self.caption_hidden_core(hidden),
            UiAction::CaptionRemoveTrack => self.remove_caption_track_core(),
            other => return Err(format!("not a caption menu action: {other:?}")),
        }
        Ok(())
    }

    /// Opens the caption font picker with the given families (the script
    /// runner passes the window's `all_font_names()`; tests pass a fixed
    /// list).
    pub(crate) fn script_caption_font_open(&mut self, fonts: Vec<String>) {
        self.open_caption_font_picker_core(fonts);
    }

    pub(crate) fn script_caption_font_close(&mut self) -> Result<(), String> {
        if !self.ui.caption_font_picker_open {
            return Err("the caption font picker is not open".to_string());
        }
        self.close_caption_font_picker_core();
        Ok(())
    }

    /// Types into the open font picker's search field (clears the scroll so
    /// the filtered list starts at the top).
    pub(crate) fn script_caption_font_search(&mut self, query: &str) -> Result<(), String> {
        if !self.ui.caption_font_picker_open {
            return Err(
                "the caption font picker is not open (caption-font-open first)".to_string(),
            );
        }
        self.ui.caption_font_query = query.to_string();
        self.ui.caption_font_scroll = 0.0;
        self.set_text_focus_core(TextFocus::CaptionFontSearch);
        Ok(())
    }

    /// Picks a font family from the open picker ("" or `system` = the
    /// system font), the same core as clicking a row.
    pub(crate) fn script_caption_font_pick(&mut self, family: &str) -> Result<(), String> {
        if !self.ui.caption_font_picker_open {
            return Err(
                "the caption font picker is not open (caption-font-open first)".to_string(),
            );
        }
        self.caption_pick_font_core(family);
        Ok(())
    }

    /// Opens a caption colour row's palette popover.
    pub(crate) fn script_caption_color_open(&mut self, target: &str) -> Result<(), String> {
        let target = caption_color_target_from_key(target)
            .ok_or_else(|| format!("unknown caption colour target {target:?}"))?;
        if self.caption_color_target_dim(target) {
            return Err(format!(
                "the {} colour swatch is dimmed while its part is off",
                target.key()
            ));
        }
        if self.ui.caption_color_picker != Some(target) {
            self.toggle_caption_color_picker_core(target);
        }
        if self.ui.caption_color_picker != Some(target) {
            return Err("the caption colour palette could not open".to_string());
        }
        Ok(())
    }

    pub(crate) fn script_caption_color_close(&mut self) -> Result<(), String> {
        if self.ui.caption_color_picker.is_none() {
            return Err("no caption colour palette is open".to_string());
        }
        self.close_caption_color_picker_core();
        Ok(())
    }

    /// Picks a palette swatch for the open colour popover (the same core as
    /// clicking a swatch).
    pub(crate) fn script_caption_color_pick(
        &mut self,
        target: &str,
        index: usize,
    ) -> Result<(), String> {
        let target = caption_color_target_from_key(target)
            .ok_or_else(|| format!("unknown caption colour target {target:?}"))?;
        if self.ui.caption_color_picker != Some(target) {
            return Err(format!(
                "the {target:?} colour palette is not open (caption-color-open first)"
            ));
        }
        if index >= crate::actions::CAPTION_PALETTE.len() {
            return Err(format!(
                "palette index {index} out of range ({})",
                crate::actions::CAPTION_PALETTE.len()
            ));
        }
        self.caption_pick_swatch_core(target, index);
        Ok(())
    }

    /// Drives one caption slider drag: `down` starts the live style
    /// preview, `move` updates it (live, no undo step), `up` commits the
    /// final value and closes the live session (one undo step).
    pub(crate) fn script_caption_slider(
        &mut self,
        phase: &str,
        field: &str,
        ratio: f64,
    ) -> Result<(), String> {
        let action = crate::actions::CaptionSlider::from_key(field)
            .ok_or_else(|| format!("unknown caption slider {field:?}"))?;
        if !ratio.is_finite() {
            return Err(format!("bad slider ratio {ratio}"));
        }
        let ratio = ratio.clamp(0.0, 1.0);
        let row_id = action.row_id();
        let active = self
            .ui
            .slider_draft
            .as_ref()
            .is_some_and(|(key, _)| key == row_id);
        match phase {
            "down" => {
                if active {
                    return Err(format!("a {row_id} drag is already active"));
                }
                self.caption_slider_start_core(action, ratio);
                self.ui.slider_draft = Some((row_id.to_string(), ratio));
            }
            "move" => {
                if !active {
                    return Err(format!(
                        "no {row_id} drag is active (caption-slider-down first)"
                    ));
                }
                self.caption_slider_move_core(action, ratio);
                self.ui.slider_draft = Some((row_id.to_string(), ratio));
            }
            "up" => {
                if !active {
                    return Err(format!(
                        "no {row_id} drag is active (caption-slider-down first)"
                    ));
                }
                self.caption_slider_release_core(action, ratio);
                self.ui.slider_draft = None;
            }
            other => return Err(format!("unknown caption slider phase {other:?}")),
        }
        Ok(())
    }

    /// Delete for the picked captions' words (one undo step).
    pub(crate) fn script_caption_delete(&mut self) -> Result<(), String> {
        if self.ui.caption_selection.is_empty() {
            return Err("no caption is selected".to_string());
        }
        self.delete_selected_captions_core();
        Ok(())
    }

    /// Applies one geometry/blend field (`scale`, `x`, `y`, `rotation`,
    /// `opacity`, `blend`, `reset`).
    pub(crate) fn script_transform_set(&mut self, field: &str, value: &str) -> Result<(), String> {
        if self.backend.with(|backend| backend.selection()).is_empty() {
            self.script_select(0)?;
        }
        let parse = |what: &str| -> Result<f64, String> {
            value
                .parse::<f64>()
                .map_err(|_| format!("bad {what} {value:?}"))
        };
        let action = match field {
            "scale" => InspectorAction::SetTransformScale(parse("scale")?),
            "x" => InspectorAction::SetTransformOffset {
                x: Some(parse("x")?),
                y: None,
            },
            "y" => InspectorAction::SetTransformOffset {
                x: None,
                y: Some(parse("y")?),
            },
            "rotation" => InspectorAction::SetTransformRotation(parse("rotation")?),
            "opacity" => InspectorAction::SetOpacity(parse("opacity")?),
            "blend" => InspectorAction::SetBlendMode(value.to_string()),
            "reset" => InspectorAction::SetTransformReset,
            other => return Err(format!("unknown transform field {other:?}")),
        };
        self.apply_inspector_action(action);
        Ok(())
    }

    pub(crate) fn script_transition_direction(&mut self, direction: &str) -> Result<(), String> {
        let clip = self.script_transition_clip()?;
        self.apply_inspector_action(InspectorAction::SetTransitionDirection {
            clip,
            direction: direction.to_string(),
        });
        Ok(())
    }

    pub(crate) fn script_transition_softness(&mut self, softness: f64) -> Result<(), String> {
        let clip = self.script_transition_clip()?;
        self.apply_inspector_action(InspectorAction::SetTransitionSoftness { clip, softness });
        Ok(())
    }

    /// Starts a composed export and cancels it at once (the real Export
    /// Cancel path); the step's idle wait then lets the job settle.
    pub(crate) fn script_export_cancel(&mut self, path: PathBuf) -> Result<(), String> {
        self.ui.export_path = path.display().to_string();
        self.begin_export_core(path, true)?;
        self.backend.with(|backend| backend.cancel_export());
        self.set_toast(i18n::t(Key::StatusExportCancelling));
        Ok(())
    }

    /// Relinks the library item at `index` (snapshot order) to `path`.
    pub(crate) fn script_relink(&mut self, index: usize, path: &Path) -> Result<(), String> {
        let snapshot = self.backend.snapshot();
        let item = snapshot.library.get(index).ok_or_else(|| {
            format!(
                "library index {index} out of range ({} item(s))",
                snapshot.library.len()
            )
        })?;
        let id = item.id;
        match self.backend.with(|backend| backend.relink(id, path)) {
            Ok(()) => {
                self.set_toast(crate::tf!(i18n::t(Key::StatusRelinked), path.display()));
                Ok(())
            }
            Err(error) => {
                eprintln!("editroom-app: relink failed: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusRelinkFailed), error));
                Err(error)
            }
        }
    }

    pub(crate) fn script_magic_check(&mut self, name: &str) -> Result<(), String> {
        match self
            .backend
            .with(|backend| backend.magic_check_provider(name))
        {
            Ok(message) => self.set_toast(message),
            Err(error) => {
                eprintln!("editroom-app: magic provider {name}: {error}");
                self.set_toast(crate::tf!(
                    i18n::t(Key::StatusMagicProviderError),
                    name,
                    error
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn script_seek(&mut self, t: f64) {
        self.clear_skim();
        self.backend.with(|backend| backend.seek(t));
    }

    /// Hovers the lanes at timeline time `t` (the real skimming path minus
    /// the mouse): previews `t` on the skimmer line without moving the
    /// playhead.
    pub(crate) fn script_hover(&mut self, t: f64) -> Result<(), String> {
        let snapshot = self
            .backend
            .with(|backend| backend.timeline())
            .ok_or_else(|| "no open project".to_string())?;
        let lane_bounds = (*self
            .ui
            .lane_bounds
            .lock()
            .unwrap_or_else(|p| p.into_inner()))
        .ok_or_else(|| "the timeline has not been laid out yet".to_string())?;
        let width = f32::from(lane_bounds.size.width);
        let geometry = self.geometry_for(&snapshot, width);
        let x = f32::from(lane_bounds.origin.x) + g_x(&geometry, t) as f32;
        let y = f32::from(lane_bounds.origin.y) + f32::from(lane_bounds.size.height) * 0.5;
        self.lanes_move_core(px(x), px(y), false, false);
        Ok(())
    }

    /// A playhead drag with audio scrubbing (the real path minus the mouse).
    pub(crate) fn script_scrub(&mut self, t: f64) {
        self.seek_with_scrub(t);
    }

    pub(crate) fn script_search(&mut self, query: &str) {
        self.ui.search = query.to_string();
        self.backend.with(|backend| backend.set_search(query));
    }

    pub(crate) fn script_export_set(&mut self, field: &str, value: &str) -> Result<(), String> {
        let fcpxml_enabled = fcpxml_export_enabled();
        let o = &mut self.ui.export_opts;
        o.clamp_to_available_formats(fcpxml_enabled);
        match field {
            "format" => {
                o.format = match value {
                    "video" => 0,
                    "wav" => 1,
                    "fcpxml" if fcpxml_enabled => 2,
                    "fcpxml" => {
                        return Err(
                            "fcpxml export is disabled: turn on export.fcpxmlEnabled first".into(),
                        );
                    }
                    other => return Err(format!("unknown format {other:?}")),
                };
            }
            "container" => {
                o.format = 0;
                o.container = match value {
                    "mp4" => 0,
                    "mov" => 1,
                    "mkv" => 2,
                    "webm" => 3,
                    other => return Err(format!("unknown container {other:?}")),
                }
            }
            "shape" => {
                let shape = match value {
                    "original" => 0,
                    "vertical" => 1,
                    "square" => 2,
                    "custom" => 3,
                    other => return Err(format!("unknown shape {other:?}")),
                };
                o.select_shape(shape);
            }
            "reframex" | "reframey" => {
                let number: f64 = value
                    .parse()
                    .map_err(|_| format!("bad crop centre {value:?}"))?;
                if !number.is_finite() || !(0.0..=1.0).contains(&number) {
                    return Err(format!("crop centre {value:?} is outside 0..=1"));
                }
                if field == "reframex" {
                    o.reframe.0 = number;
                } else {
                    o.reframe.1 = number;
                }
            }
            "reframe" => {
                let (x, y) = value
                    .split_once(',')
                    .ok_or_else(|| format!("reframe expects X,Y, got {value:?}"))?;
                let parse = |text: &str| -> Result<f64, String> {
                    let number: f64 = text
                        .trim()
                        .parse()
                        .map_err(|_| format!("bad crop centre {text:?}"))?;
                    if !number.is_finite() || !(0.0..=1.0).contains(&number) {
                        return Err(format!("crop centre {text:?} is outside 0..=1"));
                    }
                    Ok(number)
                };
                o.reframe = (parse(x)?, parse(y)?);
            }
            "height" => {
                o.height = if value == "auto" {
                    None
                } else {
                    Some(value.parse().map_err(|_| format!("bad height {value:?}"))?)
                };
            }
            "quality" => {
                o.quality = match value {
                    "high" => 0,
                    "web" => 1,
                    other => return Err(format!("unknown quality {other:?}")),
                }
            }
            "loudness" => {
                o.loudness = match value {
                    "asmixed" => 0,
                    "-14" => 1,
                    "-16" => 2,
                    "-23" => 3,
                    other => return Err(format!("unknown loudness {other:?}")),
                }
            }
            "range" => {
                o.range_only = match value {
                    "whole" => false,
                    "inout" => true,
                    other => return Err(format!("unknown range {other:?}")),
                }
            }
            "audio" => {
                o.include_audio = match value {
                    "on" => true,
                    "off" => false,
                    other => return Err(format!("unknown audio {other:?}")),
                }
            }
            other => return Err(format!("unknown export option {other:?}")),
        }
        if matches!(field, "container" | "format") {
            let extension = self.ui.export_opts.output_extension(fcpxml_enabled);
            self.ui.export_path = state::with_export_extension(&self.ui.export_path, extension);
        }
        Ok(())
    }

    pub(crate) fn script_magic_prompt(&mut self, prompt: &str, apply: bool) -> Result<(), String> {
        self.ui.magic_prompt = prompt.to_string();
        self.ui.panel = Panel::Magic;
        self.close_popups_core();
        self.backend.with(|backend| backend.magic_plan(prompt))?;
        if apply {
            self.backend.with(|backend| backend.magic_apply())?;
        }
        Ok(())
    }

    pub(crate) fn script_export(&mut self, path: PathBuf, overwrite: bool) -> Result<(), String> {
        self.ui.export_path = path.display().to_string();
        self.begin_export_core(path, overwrite)
    }

    /// Drags the export sheet's crop window by `(dx, dy)` box pixels through
    /// the same down/move path the mouse uses (the original drag gesture).
    pub(crate) fn script_reframe_drag(&mut self, dx: f32, dy: f32) -> Result<(), String> {
        let (bounds, geometry, _) = self.reframe_layout().ok_or_else(|| {
            "no crop frame: open the export sheet on a cropping shape first".to_string()
        })?;
        let x0 = f32::from(bounds.origin.x) + geometry.window.0 + geometry.window.2 / 2.0;
        let y0 = f32::from(bounds.origin.y) + geometry.window.1 + geometry.window.3 / 2.0;
        if !self.reframe_down_core(x0, y0) {
            return Err("the crop frame's centre does not start a drag".to_string());
        }
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            self.reframe_move_core(x0 + dx * t, y0 + dy * t);
        }
        self.drag = DragState::None;
        Ok(())
    }

    pub(crate) fn script_save(&mut self, path: &Path) -> Result<(), String> {
        // Script `save` keeps CLI cwd semantics (like `--save`/`open`):
        // resolve relative paths before `Editor::save`'s Save As rule.
        let resolved = crate::cli::resolve_from_cwd(path)?;
        self.backend
            .with(|backend| backend.save_to(Some(&resolved)))
            .map(|_| ())
    }

    pub(crate) fn script_open(&mut self, path: &Path) -> Result<(), String> {
        // Script `open` keeps CLI cwd semantics (like `--open`/`--save`):
        // resolve relative paths against the process cwd and say what the
        // relative path resolved to.
        let resolved = crate::cli::resolve_from_cwd(path)?;
        eprintln!("editroom-app: opening {}", resolved.display());
        self.open_path_core(&resolved);
        Ok(())
    }

    pub(crate) fn script_tab_new(&mut self) {
        self.open_new_tab();
    }

    pub(crate) fn script_tab_switch(&mut self, index: usize) -> Result<(), String> {
        if index >= self.tabs.len() {
            return Err(format!(
                "tab index {index} out of range ({} tab(s))",
                self.tabs.len()
            ));
        }
        self.switch_tab(index);
        Ok(())
    }

    /// Applies an inspector action directly (the script's transition verbs).
    pub(crate) fn script_inspector(&mut self, action: InspectorAction) {
        self.apply_inspector_action(action);
    }

    /// The transition clip the inspector currently targets (its detail's
    /// `TransitionDetail.clip_id`).
    fn script_transition_clip(&mut self) -> Result<u64, String> {
        self.backend
            .snapshot()
            .inspector
            .detail
            .and_then(|d| d.transition.map(|t| t.clip_id))
            .ok_or_else(|| "no transition target (select a clip at a cut first)".to_string())
    }

    pub(crate) fn script_transition_kind(&mut self, kind: &str) -> Result<(), String> {
        let clip = self.script_transition_clip()?;
        self.apply_inspector_action(InspectorAction::SetTransitionKind {
            clip,
            kind: kind.to_string(),
        });
        Ok(())
    }

    pub(crate) fn script_transition_duration(&mut self, duration: f64) -> Result<(), String> {
        let clip = self.script_transition_clip()?;
        self.apply_inspector_action(InspectorAction::SetTransitionDuration { clip, duration });
        Ok(())
    }

    // ---- settings (E2E) --------------------------------------------------

    /// Runs the settings write path the panel uses plus the status line.
    fn setting_result(&mut self, key: &str, result: Result<(), String>) -> Result<(), String> {
        // Sync first so a language change shows its confirmation toast in the
        // new language.
        self.sync_settings_from_file();
        match &result {
            Ok(()) => self.set_toast(crate::tf!(i18n::t(Key::StatusSettingSaved), key)),
            Err(error) => {
                eprintln!("editroom-app: setting {key}: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusSettingError), key, error));
            }
        }
        result
    }

    pub(crate) fn script_setting_toggle(&mut self, key: &str) -> Result<(), String> {
        let name = static_setting_key(key)?;
        let spec = editroom_settings::keys::lookup(name).expect("looked up");
        if spec.kind != editroom_settings::Kind::Bool {
            return Err(format!("{key} is not a switch"));
        }
        self.toggle_setting_bool_checked(name, name).map(|_| ())
    }

    pub(crate) fn script_setting_set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let name = static_setting_key(key)?;
        let result =
            crate::settings_ui::commit_text(editroom_settings::Settings::current(), name, value);
        self.setting_result(name, result)
    }

    pub(crate) fn script_setting_reset(&mut self, key: &str) -> Result<(), String> {
        let name = static_setting_key(key)?;
        let result = editroom_settings::Settings::current()
            .reset(name)
            .map_err(|error| error.to_string());
        self.sync_settings_from_file();
        match &result {
            Ok(()) => self.set_toast(crate::tf!(i18n::t(Key::StatusSettingReset), name)),
            Err(error) => {
                eprintln!("editroom-app: setting {name}: {error}");
                self.set_toast(crate::tf!(i18n::t(Key::StatusSettingError), name, error));
            }
        }
        result
    }

    /// Simulates an *external* edit of the settings file: writes the JSON
    /// directly (never through `Settings::set`), so the next read has to
    /// notice the file changed and hot-reload it.
    pub(crate) fn script_setting_external(&mut self, key: &str, value: &str) -> Result<(), String> {
        let name = static_setting_key(key)?;
        let parsed = crate::settings_ui::parse_value(name, value)?;
        let path = editroom_settings::Settings::current()
            .file_path()
            .to_path_buf();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut doc = match std::fs::read_to_string(&path) {
            Ok(text) if !text.trim().is_empty() => match serde_json::from_str(&text) {
                Ok(serde_json::Value::Object(map)) => map,
                _ => return Err(format!("{} is not a JSON object", path.display())),
            },
            _ => serde_json::Map::new(),
        };
        doc.insert(name.to_string(), parsed.to_json());
        let text = serde_json::to_string_pretty(&serde_json::Value::Object(doc))
            .map_err(|error| error.to_string())?;
        std::fs::write(&path, format!("{text}\n")).map_err(|error| error.to_string())?;
        Ok(())
    }

    /// The UI-side E2E snapshot (merged under `ui` by the script `assert`
    /// step): the toolbar switches, the open panel and the settings file as
    /// the panel shows it (values, origins, status, stamp, last error).
    pub(crate) fn script_ui_state(&self) -> serde_json::Value {
        use editroom_settings::{Settings, keys};
        let snapshot = Settings::current().snapshot();
        let mut values = serde_json::Map::new();
        let mut origin = serde_json::Map::new();
        fn put(
            map: &mut serde_json::Map<String, serde_json::Value>,
            area: &str,
            field: &str,
            value: serde_json::Value,
        ) {
            let object = map
                .entry(area.to_string())
                .or_insert_with(|| serde_json::Value::Object(Default::default()));
            if let Some(object) = object.as_object_mut() {
                object.insert(field.to_string(), value);
            }
        }
        for key in keys::all() {
            let (area, field) = key.name.split_once('.').unwrap_or(("other", key.name));
            put(&mut values, area, field, snapshot.get(key.name).to_json());
            put(
                &mut origin,
                area,
                field,
                serde_json::Value::String(
                    crate::settings_ui::origin_label(snapshot.origin(key.name)).to_string(),
                ),
            );
        }
        // The export sheet's options as the panel shows them (the crop
        // preview's output size and whether it crops come from the same math
        // the export runs).
        // Whether the inspector shows the caption panel (same rule as
        // `inspector_panel`).
        let caption_inspector = {
            let view = self.backend.snapshot();
            crate::inspector::caption_inspector_shown(
                &view.captions,
                view.timeline.clips.iter().all(|clip| !clip.selected),
                &self.ui,
            )
        };
        let export_state = {
            let view = self.backend.snapshot();
            let fcpxml_enabled = fcpxml_export_enabled();
            let probe =
                self.ui
                    .export_opts
                    .to_request(std::path::PathBuf::new(), false, fcpxml_enabled);
            let (out_w, out_h) = probe.output_size(view.project_width, view.project_height);
            let format_key = self.ui.export_opts.format_key(fcpxml_enabled);
            let extension = self.ui.export_opts.output_extension(fcpxml_enabled);
            serde_json::json!({
                "open": self.ui.export_open,
                "format": format_key,
                "extension": extension,
                "container": self.ui.export_opts.container_key(),
                "shape": self.ui.export_opts.shape_key(),
                "quality": self.ui.export_opts.quality_key(),
                "reframe": [self.ui.export_opts.reframe.0, self.ui.export_opts.reframe.1],
                "output": [out_w, out_h],
                "crops": probe.crops(view.project_width, view.project_height),
            })
        };
        let caption_text_selection = self
            .ui
            .caption_text
            .selection()
            .map(|(start, end)| serde_json::json!([start, end]))
            .unwrap_or(serde_json::Value::Null);
        let caption_text_lines = text_input::wrapped_lines(
            &self.ui.caption_text.text,
            inspector::CAPTION_TEXT_WRAP_WIDTH,
            inspector::caption_char_width,
        )
        .len();
        let caption_font_matches = inspector::caption_font_choices(
            &self.ui.caption_fonts,
            &self.ui.caption_font_query,
            i18n::t(Key::InspectorCaptionFontSystem),
        )
        .len();
        let caption_palette: Vec<String> = (0..crate::actions::CAPTION_PALETTE.len())
            .filter_map(|index| crate::actions::caption_palette_color(index).map(|(_, hex)| hex))
            .collect();
        let slider_draft = self.ui.slider_draft.as_ref().map(|(id, ratio)| {
            serde_json::json!({
                "id": id,
                "ratio": ratio,
            })
        });
        let context_menu = self.ui.context_menu.as_ref().map(|menu| {
            let items = menu
                .items
                .iter()
                .filter_map(|item| match item {
                    crate::context_menu::MenuItem::Entry(entry) => Some(serde_json::json!({
                        "id": entry.id,
                        "label": entry.label,
                        "enabled": entry.enabled,
                        "checked": entry.checked,
                    })),
                    crate::context_menu::MenuItem::Separator => None,
                })
                .collect::<Vec<_>>();
            serde_json::json!({
                "kind": menu.kind,
                "items": items,
            })
        });
        serde_json::json!({
            "snapping": self.ui.snapping,
            "skimming": self.ui.skimming,
            "filmstrips": self.ui.filmstrips,
            "audio_scrubbing": self.ui.audio_scrubbing,
            "sticky": self.ui.sticky,
            "panel": match self.ui.panel {
                Panel::None => "none",
                Panel::Search => "search",
                Panel::Magic => "magic",
                Panel::Settings => "settings",
                Panel::Mcp => "mcp",
            },
            "settings": {
                "path": snapshot.path.display().to_string(),
                "status": crate::settings_ui::status_label(snapshot.status),
                "status_raw": match snapshot.status {
                    editroom_settings::Status::Missing => "missing",
                    editroom_settings::Status::Loaded => "loaded",
                    editroom_settings::Status::Corrupt => "corrupt",
                    editroom_settings::Status::Unreadable => "unreadable",
                },
                "stamp": snapshot.stamp.value(),
                "error": snapshot.error.as_ref().map(|e| e.to_string()),
                "values": values,
                "origin": origin,
            },
            "settings_edit": self.ui.settings_edit.as_ref().map(|edit| serde_json::json!({
                "key": edit.key,
                "text": edit.text,
            })),
            "export": export_state,
            "i18n": {
                "language": i18n::current().as_str(),
                "title_settings": i18n::t(Key::TitleSettings),
                "title_export": i18n::t(Key::TitleExport),
                "menu_file": i18n::t(Key::MenuFile),
                "command_import_media": i18n::command_title(i18n::current(), "importMedia", false),
                "inspector_exposure": i18n::t(Key::InspectorExposure),
                "inspector_grade_section": i18n::t(Key::InspectorSectionGrade),
                "timeline_split": i18n::t(Key::TimelineSplit),
                "library_media": i18n::t(Key::LibraryMedia),
                "dialog_unsaved_title": i18n::t(Key::DialogUnsavedTitle),
                "search_title": i18n::t(Key::SearchTitle),
                "settings_file_label": i18n::t(Key::SettingsFileLabel),
                "settings_doc_language": i18n::t(Key::SettingsDocAppLanguage),
                "export_quality_high": i18n::t(Key::ExportQualityHigh),
                "magic_confirm_apply": i18n::t(Key::MagicConfirmApply),
                "mcp_start_label": i18n::t(Key::McpStartLabel),
                "md_status_saved": i18n::t(Key::StatusSettingSaved),
                "md_trimmed_to": i18n::t(Key::StatusTrimmedTo),
                "dialog_unsaved_body": i18n::t(Key::DialogUnsavedBody),
                "project_title": i18n::project_title("Untitled"),
                "search_bool_yes": i18n::t(Key::SearchBoolYes),
                "search_bool_no": i18n::t(Key::SearchBoolNo),
            },
            "theme": {
                "choice": crate::theme::choice().as_str(),
                "resolved": crate::theme::resolved().as_str(),
                "system": if crate::theme::system_is_dark() { "dark" } else { "light" },
                "background": format!("#{:06X}", crate::theme::p().bg),
                "panel": format!("#{:06X}", crate::theme::p().panel),
                "text": format!("#{:06X}", crate::theme::p().text),
            },
            "skim_time": self.ui.skim_time,
            "slider_draft": slider_draft,
            "context_menu": context_menu,
            "marker_panel": self.ui.editing_marker.is_some(),
            "marker_name": self.ui.marker_name,
            "status": self.ui.status,
            "text_focus": match self.ui.text_focus {
                TextFocus::None => "none",
                TextFocus::Search => "search",
                TextFocus::DialogPath => "dialog_path",
                TextFocus::ExportPath => "export_path",
                TextFocus::LutPath => "lut_path",
                TextFocus::MagicPrompt => "magic_prompt",
                TextFocus::SettingsEdit => "settings_edit",
                TextFocus::TextString => "text_string",
                TextFocus::TextFont => "text_font",
                TextFocus::TextColor => "text_color",
                TextFocus::MarkerName => "marker_name",
                TextFocus::TrackGain => "track_gain",
                TextFocus::TrackName => "track_name",
                TextFocus::CaptionText => "caption_text",
                TextFocus::CaptionFontSearch => "caption_font_search",
                TextFocus::CaptionColor => "caption_color",
            },
            "caption_selection": self.ui.caption_selection,
            "caption_selection_count": self.ui.caption_selection.len(),
            "captions_focused": self.ui.captions_focused,
            "caption_edit_request": self.ui.caption_edit_request,
            "caption_edit_block": self.ui.caption_edit_block,
            "caption_text": self.ui.caption_text.text,
            "caption_text_cursor": self.ui.caption_text.cursor,
            "caption_text_selection": caption_text_selection,
            "caption_text_lines": caption_text_lines,
            "caption_font_picker": {
                "open": self.ui.caption_font_picker_open,
                "query": self.ui.caption_font_query,
                "fonts": self.ui.caption_fonts.len(),
                "matches": caption_font_matches,
            },
            "caption_color_picker": self.ui.caption_color_picker.map(|t| t.key()),
            "caption_palette": caption_palette,
            "caption_color": self.ui.caption_color,
            "caption_color_target": match self.ui.caption_color_target {
                CaptionColorTarget::Text => "text",
                CaptionColorTarget::Highlight => "highlight",
                CaptionColorTarget::Outline => "outline",
                CaptionColorTarget::Shadow => "shadow",
            },
            "caption_sections": {
                "caption": self.ui.caption_caption_open,
                "style": self.ui.caption_style_open,
                "shadow": self.ui.caption_shadow_open,
                "transform": self.ui.caption_transform_open,
            },
            "caption_inspector": caption_inspector,
            "lut_path": self.ui.lut_path,
            "lut_error": self.ui.lut_error,
            "lut_error_present": self.ui.lut_error.is_some(),
            "tab_count": self.tabs.len(),
            "active_tab": self.active_tab,
            "tabs": self.tabs.iter().map(|slot| slot.title.clone()).collect::<Vec<_>>(),
        })
    }
}

/// Drops the transient interaction state a tab's `UiState` carries: drag
/// previews, hover/skim highlights, open prompts and in-progress edits.
/// Called when a tab is left and when another tab is restored, so a half
/// drag or a hover/skim preview can never be committed later or show up as
/// a ghost after switching back. Per-tab preferences (zoom, splitters,
/// search text, viewer zoom) stay.
pub(crate) fn clear_transient_ui(ui: &mut UiState) {
    ui.pointer = None;
    ui.hover_gain = None;
    ui.skim_time = None;
    ui.trim_preview = None;
    ui.move_preview = None;
    ui.fade_preview = None;
    ui.fade_drag_in = None;
    ui.drag_bubble_moved = false;
    ui.gain_preview = None;
    ui.track_gain_preview = None;
    ui.track_gain_edit = None;
    ui.ripple_preview = None;
    ui.slider_draft = None;
    ui.wheel_draft = None;
    ui.dialog = None;
    ui.export_open = false;
    ui.export_overwrite = None;
    ui.panel = Panel::None;
    ui.text_focus = TextFocus::None;
    ui.editing_marker = None;
    ui.marker_name.clear();
    ui.marker_live_edit_at = None;
    if let Ok(mut bounds) = ui.marker_panel_bounds.lock() {
        *bounds = None;
    }
    ui.settings_edit = None;
    // The Workspace callers (`switch_tab` / `remove_tab_at`) run
    // `reconcile_external_termination` right after this: a cancelled quit
    // prompt must answer a deferred external termination NO.
    ui.unsaved.cancel();
    // Library/track-header transient editors and menus (issue 36): the
    // per-tab `media_folder` view state is deliberately kept, like zoom.
    ui.renaming_track = None;
    ui.track_name.clear();
    if let Ok(mut bounds) = ui.track_name_bounds.lock() {
        *bounds = None;
    }
    ui.context_menu = None;
    ui.pending_delete = None;
    // The Media panel's folder rows re-probe the disk after a tab switch
    // (the folder may have changed while another tab was in front); the tab
    // switch itself (`switch_tab` / closing the active tab) also drops the
    // backend's linked-folder probes, since this free function has no backend.
    ui.dir_cache.invalidate();
    ui.viewer_zoom_menu_open = false;
    if let Ok(mut bounds) = ui.viewer_zoom_menu_bounds.lock() {
        *bounds = None;
    }
    ui.tab_menu = None;
    if let Ok(mut bounds) = ui.tab_menu_bounds.lock() {
        *bounds = None;
    }
    // Caption UI state (issue 35): the pick/focus/collapsed sections and an
    // in-progress caption text/font/colour edit never cross tabs.
    ui.caption_selection.clear();
    ui.captions_focused = false;
    ui.caption_edit_request = None;
    ui.caption_edit_block = None;
    ui.caption_text.set_text("");
    ui.caption_color.clear();
    ui.caption_color_target = CaptionColorTarget::Text;
    ui.caption_font_picker_open = false;
    ui.caption_fonts.clear();
    ui.caption_font_query.clear();
    ui.caption_font_scroll = 0.0;
    if let Ok(mut bounds) = ui.caption_font_picker_bounds.lock() {
        *bounds = None;
    }
    ui.caption_color_picker = None;
    if let Ok(mut bounds) = ui.caption_color_picker_bounds.lock() {
        *bounds = None;
    }
    ui.caption_caption_open = true;
    ui.caption_style_open = true;
    ui.caption_shadow_open = false;
    ui.caption_transform_open = false;
    if let Ok(mut bounds) = ui.caption_field_bounds.lock() {
        bounds.clear();
    }
}

/// Pauses a tab's backend and silences any scrub snippet: called when the
/// tab is left or restored so no background tab keeps playing audio or
/// holds a second playing transport.
fn suspend_backend(backend: &BackendHandle) {
    backend.with(|backend| backend.pause());
    backend.with(|backend| backend.stop_scrub());
}

/// Resolves a settings key name to the `&'static str` of the key table.
fn static_setting_key(name: &str) -> Result<&'static str, String> {
    editroom_settings::keys::all()
        .iter()
        .find(|key| key.name == name)
        .map(|key| key.name)
        .ok_or_else(|| format!("{name:?} is not a settings key"))
}

/// The text a caption paste inserts: with a GPUI app only the system
/// clipboard counts (a non-text clipboard pastes nothing); without one
/// (unit tests / the script driver) the shell's own clipboard is used.
fn caption_paste_text(
    has_app: bool,
    system: Option<String>,
    internal: Option<String>,
) -> Option<String> {
    if has_app { system } else { internal }
}

/// The style change that writes `color` into one caption colour field.
pub(crate) fn caption_color_change(
    target: CaptionColorTarget,
    color: editroom_project::Rgba,
) -> CaptionStyleChange {
    match target {
        CaptionColorTarget::Text => CaptionStyleChange::TextColor(color),
        CaptionColorTarget::Highlight => CaptionStyleChange::HighlightColor(color),
        CaptionColorTarget::Outline => CaptionStyleChange::OutlineColor(color),
        CaptionColorTarget::Shadow => CaptionStyleChange::ShadowColor(color),
    }
}

/// The element id / recorded bounds key of a caption colour row's swatch
/// button (the palette popover's anchor).
pub(crate) fn caption_swatch_key(target: CaptionColorTarget) -> &'static str {
    match target {
        CaptionColorTarget::Text => "caption-text-color-swatch",
        CaptionColorTarget::Highlight => "caption-highlight-color-swatch",
        CaptionColorTarget::Outline => "caption-outline-color-swatch",
        CaptionColorTarget::Shadow => "caption-shadow-color-swatch",
    }
}

/// Parses the script/UI key of a caption colour target.
pub(crate) fn caption_color_target_from_key(key: &str) -> Option<CaptionColorTarget> {
    Some(match key {
        "text" => CaptionColorTarget::Text,
        "highlight" => CaptionColorTarget::Highlight,
        "outline" => CaptionColorTarget::Outline,
        "shadow" => CaptionColorTarget::Shadow,
        _ => return None,
    })
}

/// The caption block under a lanes-local point (`TimelineCanvas.captionHit`,
/// `TimelineCanvas.swift:283–286`): the last block whose drawn rect (widened
/// 2 pt each side) holds the point; only on the caption row.
pub(crate) fn caption_hit<'a>(
    geometry: &TimelineGeometry,
    blocks: &'a [crate::view_model::CaptionBlockView],
    lx: f64,
    ly: f64,
) -> Option<&'a crate::view_model::CaptionBlockView> {
    if !geometry.in_caption_row(ly) {
        return None;
    }
    blocks.iter().rev().find(|block| {
        geometry
            .caption_rect(block.start, block.end)
            .is_some_and(|rect| {
                lx >= rect.x - 2.0
                    && lx < rect.x + rect.width + 2.0
                    && ly >= rect.y
                    && ly < rect.y + rect.height
            })
    })
}

/// The x coordinate of time `t` in geometry space (scroll included).
#[allow(dead_code)]
fn g_x(geometry: &TimelineGeometry, t: f64) -> f64 {
    geometry.x(t)
}

/// Unused import guards for the script-only helpers.
#[allow(dead_code)]
fn _script_uses(_: FadeTarget, _: WheelKind, _: SliderAction) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Backend as _, EditorBackend};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    fn editor_workspace(backend: impl crate::backend::Backend + 'static) -> Workspace {
        Workspace {
            backend: BackendHandle::new(Box::new(backend)),
            ui: UiState::new(),
            focus_handle: None,
            drag: DragState::None,
            seen_backend_status: None,
            save_as_after: SaveAsFlow::default(),
            settings_stamp: None,
            tabs: vec![TabSlot {
                id: 1,
                backend: None,
                ui: None,
                title: String::new(),
                dirty: false,
            }],
            active_tab: 0,
            next_tab_id: 2,
            tab_generation: 1,
            shown_lut_clip: None,
            close_hook_installed: false,
            window_handle: None,
            pending_exit: None,
            external_termination: false,
            activation_observer: None,
        }
    }

    /// A workspace on a scratch project with one video clip (0..4 s, 0.5 s
    /// fades, ease-in/smooth curves) on V1 and one audio clip (0..4 s, 0 dB)
    /// on A1, plus 800×800 lane bounds for pointer math.
    fn timeline_workspace(name: &str) -> Workspace {
        use editroom_project::{Clip, ClipKind as PC, FadeCurve, Project};
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = base.join(format!(
            "editroom-app-wire6-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let room = dir.join("fixture.room");
        let mut project = Project::new(1920, 1080, 30.0);
        let video_track = project.video_tracks[0].id;
        let audio_track = project.audio_tracks[0].id;
        let video_clip = editroom_project::Marker::new(0.0, "").id;
        let audio_clip = editroom_project::Marker::new(0.0, "").id;
        project.clips.push(Clip {
            id: video_clip,
            track_id: video_track,
            kind: PC::Video,
            start: 0.0,
            duration: 4.0,
            fade_in: 0.5,
            fade_out: 0.5,
            fade_in_curve: Some(FadeCurve::EaseIn),
            fade_out_curve: Some(FadeCurve::Smooth),
            ..Clip::default()
        });
        project.clips.push(Clip {
            id: audio_clip,
            track_id: audio_track,
            kind: PC::Audio,
            start: 0.0,
            duration: 4.0,
            gain_db: 0.0,
            ..Clip::default()
        });
        project.save(&room).expect("save fixture");
        let editor = editroom_editor::Editor::open(&room).expect("open fixture");
        // The project is in memory now; keep the shared test area clean.
        let _ = std::fs::remove_dir_all(&dir);
        let mut backend = EditorBackend::new(editor);
        let _ = backend.snapshot();
        let ws = editor_workspace(backend);
        *ws.ui.lane_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(800.0), px(800.0)),
        });
        ws
    }

    #[test]
    fn script_caption_verbs_edit_style_visibility_and_track_through_the_backend() {
        use editroom_project::Project;
        use editroom_project::captions::{CaptionAlign, CaptionTrack};
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = base.join(format!(
            "editroom-app-caption-script-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let room = dir.join("captions.room");
        let mut project = Project::new(1920, 1080, 30.0);
        project.captions = Some(CaptionTrack::default());
        project.save(&room).expect("save fixture");
        let editor = editroom_editor::Editor::open(&room).expect("open fixture");
        let mut backend = EditorBackend::new(editor);
        let _ = backend.snapshot();
        let mut ws = editor_workspace(backend);
        assert!(ws.backend.snapshot().captions.present);
        ws.script_caption_style("size", "80").expect("size");
        assert_eq!(ws.backend.snapshot().captions.style.size, 80.0);
        ws.script_caption_style("color", "#00FF00").expect("color");
        ws.script_caption_style("align", "left").expect("align");
        // `shadow_angle none` without a shadow must not create one.
        ws.script_caption_style("shadow_angle", "none")
            .expect("shadow angle none without shadow");
        assert!(
            ws.backend.snapshot().captions.style.shadow.is_none(),
            "shadow_angle none leaves no shadow behind"
        );
        ws.script_caption_style("shadow", "true").expect("shadow");
        ws.script_caption_style("shadow_distance", "8")
            .expect("shadow distance");
        ws.script_caption_style("shadow_angle", "30")
            .expect("shadow angle");
        assert_eq!(
            ws.backend
                .snapshot()
                .captions
                .style
                .shadow
                .as_ref()
                .and_then(|s| s.angle),
            Some(30.0)
        );
        ws.script_caption_style("shadow_angle", "none")
            .expect("shadow angle clear");
        let kept = ws
            .backend
            .snapshot()
            .captions
            .style
            .shadow
            .clone()
            .expect("shadow still present");
        assert!(kept.on && kept.angle.is_none());
        // `shadow false` removes the shadow entirely.
        ws.script_caption_style("shadow", "false")
            .expect("shadow off");
        assert!(ws.backend.snapshot().captions.style.shadow.is_none());
        ws.script_caption_style("shadow", "true")
            .expect("shadow again");
        ws.script_caption_style("shadow_distance", "8")
            .expect("shadow distance again");
        ws.script_caption_style("font", "Helvetica Neue")
            .expect("font");
        ws.script_caption_style("x", "none").expect("x none");
        ws.script_caption_style("reveal", "true").expect("reveal");
        let view = ws.backend.snapshot();
        assert_eq!(view.captions.style.size, 80.0);
        assert_eq!(view.captions.style.text_color.g, 1.0);
        assert_eq!(view.captions.style.text_color.r, 0.0);
        assert_eq!(view.captions.style.align, Some(CaptionAlign::Left));
        assert_eq!(
            view.captions
                .style
                .shadow
                .as_ref()
                .expect("shadow")
                .distance,
            8.0
        );
        assert_eq!(
            view.captions.style.font_name.as_deref(),
            Some("Helvetica Neue")
        );
        assert_eq!(view.captions.style.x, None);
        assert!(view.captions.style.reveals());
        // Out-of-range values are refused and leave the style unchanged.
        assert!(ws.script_caption_style("size", "9999").is_err());
        assert!(ws.script_caption_style("color", "not-a-colour").is_err());
        assert_eq!(ws.backend.snapshot().captions.style.size, 80.0);
        ws.script_caption_hidden(true).expect("hide");
        assert!(ws.backend.snapshot().captions.hidden);
        // Reset is the original Style › Reset: the plain look comes back
        // (one undo step) while shadow/x/y are kept; Undo brings the style
        // back.
        ws.script_caption_style("x", "0.3").expect("x 0.3");
        ws.script_caption_style("y", "0.6").expect("y 0.6");
        let before_reset = ws.backend.snapshot().captions.style.clone();
        assert_eq!(before_reset.x, Some(0.3));
        assert_eq!(before_reset.y, 0.6);
        ws.script_caption_reset_style().expect("reset");
        let reset = ws.backend.snapshot().captions.style;
        assert_eq!(reset.size, 64.0);
        assert!(!reset.reveals());
        assert_eq!(reset.shadow, before_reset.shadow, "shadow kept by reset");
        assert_eq!(reset.x, before_reset.x, "x kept by reset");
        assert_eq!(reset.y, before_reset.y, "y kept by reset");
        assert_eq!(reset.align, None);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.style.size, 80.0);
        // Removing the track turns captions off entirely.
        ws.script_caption_remove_track().expect("remove track");
        let gone = ws.backend.snapshot();
        assert!(!gone.captions.present);
        assert_eq!(
            gone.captions.status,
            crate::view_model::CaptionStatusView::Off
        );
        assert!(ws.script_caption_text("0", "hi").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn timeline_of(ws: &Workspace) -> editroom_editor::TimelineSnapshot {
        ws.backend
            .with(|backend| backend.timeline())
            .expect("editor timeline")
    }

    fn view_track_views(ws: &Workspace) -> WorkspaceView {
        ws.backend.snapshot()
    }

    #[test]
    fn sticky_trim_delta_follows_the_previewed_edge() {
        // Dragging a tail edge from 5.0 s left to 4.8 s: the sticky delta is
        // what `Editor::sticky_trim` receives (the neighbour is carried by
        // the same delta); a zero move applies nothing.
        assert!((sticky_delta(4.8, 5.0) - (-0.2)).abs() < 1e-9);
        assert!((sticky_delta(5.4, 5.0) - 0.4).abs() < 1e-9);
        assert_eq!(sticky_delta(5.0, 5.0), 0.0);
    }

    #[test]
    fn suspending_a_backend_pauses_playback_and_stops_scrubbing() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Probe {
            playing: bool,
            paused: Arc<AtomicUsize>,
            scrubs_stopped: Arc<AtomicUsize>,
        }
        impl crate::backend::Backend for Probe {
            fn snapshot(&mut self) -> WorkspaceView {
                unreachable!("the probe is never drawn")
            }
            fn is_playing(&self) -> bool {
                self.playing
            }
            fn toggle_play(&mut self) {
                if self.playing {
                    self.paused.fetch_add(1, Ordering::SeqCst);
                    self.playing = false;
                }
            }
            fn stop_scrub(&mut self) {
                self.scrubs_stopped.fetch_add(1, Ordering::SeqCst);
            }
        }
        let paused = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicUsize::new(0));
        let handle = BackendHandle::new(Box::new(Probe {
            playing: true,
            paused: Arc::clone(&paused),
            scrubs_stopped: Arc::clone(&stopped),
        }));
        suspend_backend(&handle);
        assert_eq!(paused.load(Ordering::SeqCst), 1, "playing tab is paused");
        assert_eq!(stopped.load(Ordering::SeqCst), 1, "scrub is stopped");
        // A paused tab stays paused (no toggle on), scrub still stops.
        suspend_backend(&handle);
        assert_eq!(paused.load(Ordering::SeqCst), 1);
        assert_eq!(stopped.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn hovering_the_lanes_sets_only_the_skimmer_and_never_seeks() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Probe {
            playing: bool,
            seeks: Arc<AtomicUsize>,
            skims: Arc<std::sync::Mutex<Vec<Option<f64>>>>,
        }
        impl crate::backend::Backend for Probe {
            fn snapshot(&mut self) -> WorkspaceView {
                unreachable!("the probe is never drawn")
            }
            fn is_playing(&self) -> bool {
                self.playing
            }
            fn seek(&mut self, _to: f64) {
                self.seeks.fetch_add(1, Ordering::SeqCst);
            }
            fn set_skim(&mut self, to: Option<f64>) {
                self.skims.lock().unwrap().push(to);
            }
        }
        let seeks = Arc::new(AtomicUsize::new(0));
        let skims = Arc::new(std::sync::Mutex::new(Vec::new()));
        let handle = BackendHandle::new(Box::new(Probe {
            playing: false,
            seeks: Arc::clone(&seeks),
            skims: Arc::clone(&skims),
        }));
        let mut ui = UiState::new();
        // Hovering at 3.01 s on a 30 fps, 10 s timeline: snapped to 3.0 s.
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 3.01));
        assert_eq!(ui.skim_time, Some(3.0));
        // Hovering again at the same frame is a no-op.
        assert!(!hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 3.0));
        // Leaving the valid range / skimming off / playing clears the skimmer.
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 99.0));
        assert_eq!(ui.skim_time, Some(10.0), "clamped to the timeline");
        ui.skimming = false;
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 4.0));
        assert_eq!(ui.skim_time, None, "skimming off clears the skimmer");
        ui.skimming = true;
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 4.0));
        ui.skim_time = None;
        assert!(!hover_lanes_skim(&mut ui, &handle, 0.0, 30.0, 4.0));
        assert_eq!(ui.skim_time, None, "an empty timeline has no skimmer");
        // The hover path only ever calls set_skim: the playhead never moves.
        assert_eq!(seeks.load(Ordering::SeqCst), 0, "hover must not seek");
        let calls = skims.lock().unwrap();
        assert_eq!(calls.as_slice(), &[Some(3.0), Some(10.0), None, Some(4.0)]);
    }

    #[test]
    fn hovering_the_lanes_scrubs_while_skimming_and_stops_when_it_ends() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        struct Probe {
            playing: Arc<AtomicBool>,
            scrubs: Arc<std::sync::Mutex<Vec<f64>>>,
            stops: Arc<AtomicUsize>,
        }
        impl crate::backend::Backend for Probe {
            fn snapshot(&mut self) -> WorkspaceView {
                unreachable!("the probe is never drawn")
            }
            fn is_playing(&self) -> bool {
                self.playing.load(Ordering::SeqCst)
            }
            fn set_skim(&mut self, _to: Option<f64>) {}
            fn scrub_audio(&mut self, at: f64) {
                self.scrubs.lock().unwrap().push(at);
            }
            fn stop_scrub(&mut self) {
                self.stops.fetch_add(1, Ordering::SeqCst);
            }
        }
        let playing = Arc::new(AtomicBool::new(false));
        let scrubs: Arc<std::sync::Mutex<Vec<f64>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let stops = Arc::new(AtomicUsize::new(0));
        let handle = BackendHandle::new(Box::new(Probe {
            playing: Arc::clone(&playing),
            scrubs: Arc::clone(&scrubs),
            stops: Arc::clone(&stops),
        }));
        let mut ui = UiState::new();
        ui.audio_scrubbing = true;
        // Each new skim frame asks for a scrub at that time; hovering the same
        // frame again is a no-op (no second request -> nothing piles up; the
        // backend also throttles to MIN_SCRUB_INTERVAL).
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 3.01));
        assert!(!hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 3.0));
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 4.0));
        assert_eq!(*scrubs.lock().unwrap(), vec![3.0, 4.0]);
        assert_eq!(stops.load(Ordering::SeqCst), 0);
        // Turning Skim off clears the skimmer and silences the snippet.
        ui.skimming = false;
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 5.0));
        assert_eq!(ui.skim_time, None);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        // With `app.audioScrubbing` off a new skim position stays silent.
        ui.skimming = true;
        ui.audio_scrubbing = false;
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 6.0));
        assert_eq!(*scrubs.lock().unwrap(), vec![3.0, 4.0]);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        // Starting playback clears the skimmer and stops the snippet.
        ui.audio_scrubbing = true;
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 7.0));
        assert_eq!(*scrubs.lock().unwrap(), vec![3.0, 4.0, 7.0]);
        playing.store(true, Ordering::SeqCst);
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 8.0));
        assert_eq!(ui.skim_time, None);
        assert_eq!(stops.load(Ordering::SeqCst), 2);
        // Scripted `hover` keeps its semantics: the skimmer preview moves
        // but no scrub is requested (nor stopped) even with scrubbing on.
        playing.store(false, Ordering::SeqCst);
        ui.script_mode = true;
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 8.5));
        assert_eq!(ui.skim_time, Some(8.5));
        assert_eq!(*scrubs.lock().unwrap(), vec![3.0, 4.0, 7.0]);
        ui.skimming = false;
        assert!(hover_lanes_skim(&mut ui, &handle, 10.0, 30.0, 9.0));
        assert_eq!(ui.skim_time, None);
        assert_eq!(stops.load(Ordering::SeqCst), 2);
    }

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

    // ---- close-window / quit flow (no GPUI app, no render frame) --------

    /// A backend with a fixed dirty flag whose snapshot is an empty editor
    /// view (`switch_tab` reads it for the stored title / dirty flag).
    struct ExitProbe {
        dirty: bool,
        snapshot: WorkspaceView,
    }

    impl crate::backend::Backend for ExitProbe {
        fn snapshot(&mut self) -> WorkspaceView {
            self.snapshot.clone()
        }
        fn is_dirty(&self) -> bool {
            self.dirty
        }
    }

    fn exit_probe(dirty: bool) -> BackendHandle {
        use crate::backend::Backend as _;
        let mut empty = crate::backend::EditorBackend::new(editroom_editor::Editor::empty());
        BackendHandle::new(Box::new(ExitProbe {
            dirty,
            snapshot: empty.snapshot(),
        }))
    }

    /// A Workspace with one tab per flag (`active` is the live tab). Its
    /// focus handle is `None`, so the exit state machine runs without a GPUI
    /// app or a render frame.
    fn exit_workspace(dirty_flags: &[bool], active: usize) -> Workspace {
        let tabs = dirty_flags
            .iter()
            .enumerate()
            .map(|(index, dirty)| TabSlot {
                id: index as u64 + 1,
                backend: (index != active).then(|| exit_probe(*dirty)),
                ui: (index != active).then(UiState::new),
                title: format!("Tab {index}"),
                dirty: *dirty,
            })
            .collect();
        Workspace {
            backend: exit_probe(dirty_flags[active]),
            ui: UiState::new(),
            focus_handle: None,
            drag: DragState::None,
            seen_backend_status: None,
            save_as_after: SaveAsFlow::default(),
            settings_stamp: None,
            tabs,
            active_tab: active,
            next_tab_id: dirty_flags.len() as u64 + 1,
            tab_generation: 1,
            shown_lut_clip: None,
            close_hook_installed: false,
            window_handle: None,
            pending_exit: None,
            external_termination: false,
            activation_observer: None,
        }
    }

    #[test]
    fn clean_exit_is_decided_immediately_without_a_render_frame() {
        let mut ws = exit_workspace(&[false], 0);
        // Clean tabs: the exit is handed back for immediate execution (the
        // Quit listener / global no-active-window fallback call quit_app now),
        // never parked in `pending_exit` for a later render.
        assert_eq!(
            ws.request_exit_core(PendingAction::QuitApp),
            Some(WindowExit::Quit)
        );
        assert_eq!(
            ws.request_exit_core(PendingAction::CloseWindow),
            Some(WindowExit::Close)
        );
        assert_eq!(ws.pending_exit, None);
        assert!(ws.on_window_should_close_core(), "clean red button closes");
        assert_eq!(ws.pending_exit, None);
    }

    #[test]
    fn dirty_exit_refuses_and_discard_runs_the_exit_now() {
        let mut ws = exit_workspace(&[true], 0);
        // Red button: refuses (window stays), raises the panel immediately.
        assert!(!ws.on_window_should_close_core());
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::CloseWindow));
        // Cancel: panel gone, window/edits kept.
        ws.ui.unsaved.cancel();
        assert!(!ws.ui.unsaved.is_open());
        assert!(!ws.on_window_should_close_core());
        // Discard runs the exit right away (the handler calls remove_window /
        // quit_app synchronously), not via the next render's pending_exit.
        assert_eq!(
            ws.discard_pending(),
            DiscardOutcome::Exit(WindowExit::Close)
        );
        assert!(!ws.ui.unsaved.is_open());
        assert_eq!(ws.pending_exit, None);

        let mut quit = exit_workspace(&[true], 0);
        assert_eq!(
            quit.request_exit_core(PendingAction::QuitApp),
            None,
            "dirty quit asks first"
        );
        assert_eq!(quit.ui.unsaved.pending(), Some(&PendingAction::QuitApp));
        assert_eq!(
            quit.discard_pending(),
            DiscardOutcome::Exit(WindowExit::Quit)
        );

        // A non-exit pending action still surfaces as a normal action.
        let mut tab = exit_workspace(&[true], 0);
        assert_eq!(
            tab.ui.unsaved.request(PendingAction::CloseTab, true),
            crate::confirm::FlowStep::Confirm
        );
        assert_eq!(
            tab.discard_pending(),
            DiscardOutcome::Action(PendingAction::CloseTab)
        );
        assert_eq!(
            exit_workspace(&[true], 0).discard_pending(),
            DiscardOutcome::Nothing
        );
    }

    /// The platform's Discard shortcut: ⌘D on macOS, Ctrl+D elsewhere.
    fn confirm_discard_key() -> gpui::Keystroke {
        let mut modifiers = gpui::Modifiers::default();
        if cfg!(target_os = "macos") {
            modifiers.platform = true;
        } else {
            modifiers.control = true;
        }
        gpui::Keystroke {
            modifiers,
            key: "d".to_string(),
            key_char: Some("d".to_string()),
        }
    }

    /// A backend that records `save_to` paths, for the script `save` rule.
    struct SaveProbe {
        snapshot: crate::view_model::WorkspaceView,
        saved: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>,
    }

    impl crate::backend::Backend for SaveProbe {
        fn snapshot(&mut self) -> crate::view_model::WorkspaceView {
            self.snapshot.clone()
        }
        fn save_to(&mut self, path: Option<&Path>) -> Result<PathBuf, String> {
            let path = path.ok_or_else(|| "no path".to_string())?.to_path_buf();
            self.saved.lock().expect("saved").push(path.clone());
            Ok(path)
        }
    }

    #[test]
    fn script_save_resolves_relative_paths_from_the_process_cwd() {
        let saved = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut base = crate::backend::EditorBackend::new(editroom_editor::Editor::empty());
        let snapshot = base.snapshot();
        let mut ws = editor_workspace(SaveProbe {
            snapshot,
            saved: saved.clone(),
        });
        ws.script_save(Path::new("rel-script.room"))
            .expect("script save");
        let cwd = std::env::current_dir().expect("cwd");
        assert_eq!(
            saved.lock().expect("saved").as_slice(),
            &[cwd.join("rel-script.room")],
            "script save resolves relative paths against the process cwd"
        );
        // An absolute path is passed through unchanged.
        #[cfg(not(windows))]
        let absolute = PathBuf::from("/abs/out.room");
        #[cfg(windows)]
        let absolute = PathBuf::from(r"C:\abs\out.room");
        ws.script_save(&absolute).expect("absolute save");
        assert_eq!(
            saved.lock().expect("saved").as_slice(),
            &[cwd.join("rel-script.room"), absolute]
        );
    }

    /// A backend that records `open` paths and reports a current project
    /// file, for the Open path rule tests.
    struct OpenProbe {
        snapshot: crate::view_model::WorkspaceView,
        project: Option<PathBuf>,
        opened: std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>,
    }

    impl crate::backend::Backend for OpenProbe {
        fn snapshot(&mut self) -> crate::view_model::WorkspaceView {
            self.snapshot.clone()
        }
        fn open(&mut self, path: &Path) -> Result<(), String> {
            self.opened.lock().expect("opened").push(path.to_path_buf());
            Ok(())
        }
        fn project_path(&self) -> Option<PathBuf> {
            self.project.clone()
        }
    }

    #[test]
    fn open_path_resolves_relative_paths_beside_the_project_or_cwd_for_scripts() {
        let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut base = crate::backend::EditorBackend::new(editroom_editor::Editor::empty());
        let snapshot = base.snapshot();
        #[cfg(not(windows))]
        let project = PathBuf::from("/work/films/film.room");
        #[cfg(windows)]
        let project = PathBuf::from(r"C:\work\films\film.room");
        let mut ws = editor_workspace(OpenProbe {
            snapshot,
            project: Some(project.clone()),
            opened: opened.clone(),
        });
        // App-internal opens: the Open dialog's pending action resolves a
        // relative path beside the current project's file (the Open rule),
        // never the process cwd.
        ws.perform_pending_core(PendingAction::OpenProject(PathBuf::from("next.room")));
        let project_dir = project.parent().expect("project folder");
        assert_eq!(
            opened.lock().expect("opened").as_slice(),
            &[project_dir.join("next.room")]
        );
        // An absolute path is passed through unchanged.
        #[cfg(not(windows))]
        let absolute = PathBuf::from("/elsewhere/out.room");
        #[cfg(windows)]
        let absolute = PathBuf::from(r"C:\elsewhere\out.room");
        ws.open_path_core(&absolute);
        assert_eq!(
            opened.lock().expect("opened").as_slice(),
            &[project_dir.join("next.room"), absolute]
        );
        // Script `open` keeps cwd semantics (like CLI `--open`) and resolves
        // relative paths before the app rule sees them.
        ws.script_open(Path::new("rel-script.room"))
            .expect("script open");
        let cwd = std::env::current_dir().expect("cwd");
        assert_eq!(
            opened.lock().expect("opened").last(),
            Some(&cwd.join("rel-script.room")),
            "script open resolves relative paths against the process cwd"
        );
    }

    #[test]
    fn unsaved_panel_discard_has_a_keyboard_path() {
        // A dirty tab with a pending close: ⌘D / Ctrl+D discards (same path
        // as the Discard button) and closes the tab.
        let mut ws = exit_workspace(&[true, false], 0);
        ws.request_close_tab_core(1);
        assert!(ws.ui.unsaved.is_open());
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::CloseTabId(1)));
        ws.handle_key_core(&confirm_discard_key(), None, None);
        assert!(!ws.ui.unsaved.is_open(), "the panel closed");
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![2]
        );

        // Pending exits without a window/app (the script driver): Discard
        // closes the panel and parks the exit in `pending_exit` for the
        // next render. With a real window the same branch calls
        // `perform_exit` synchronously, as UiAction::ConfirmDiscard does.
        let mut ws = exit_workspace(&[true], 0);
        assert_eq!(ws.request_exit_core(PendingAction::CloseWindow), None);
        assert!(ws.ui.unsaved.is_open());
        ws.handle_key_core(&confirm_discard_key(), None, None);
        assert!(!ws.ui.unsaved.is_open());
        assert_eq!(ws.pending_exit, Some(WindowExit::Close));

        let mut ws = exit_workspace(&[true], 0);
        assert_eq!(ws.request_exit_core(PendingAction::QuitApp), None);
        assert!(ws.ui.unsaved.is_open());
        ws.handle_key_core(&confirm_discard_key(), None, None);
        assert!(!ws.ui.unsaved.is_open());
        assert_eq!(ws.pending_exit, Some(WindowExit::Quit));

        // Escape still cancels and Enter is still Save (never Discard).
        let mut ws = exit_workspace(&[true, false], 0);
        ws.request_close_tab_core(1);
        ws.handle_key_core(
            &gpui::Keystroke {
                modifiers: gpui::Modifiers::default(),
                key: "escape".to_string(),
                key_char: None,
            },
            None,
            None,
        );
        assert!(!ws.ui.unsaved.is_open(), "Escape cancels");
        assert_eq!(ws.tabs.len(), 2, "nothing was discarded");
        let mut ws = exit_workspace(&[true, false], 0);
        ws.request_close_tab_core(1);
        ws.handle_key_core(
            &gpui::Keystroke {
                modifiers: gpui::Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            None,
            None,
        );
        // Enter = Save: a project without a file opens the Save As dialog.
        assert!(matches!(
            ws.ui.dialog,
            Some(DialogState {
                kind: DialogKind::SaveAs,
                ..
            })
        ));
        assert_eq!(ws.tabs.len(), 2, "Save does not discard");

        // A focused text field or an open dialog owns the keyboard: the
        // shortcut must not discard behind it.
        let mut ws = exit_workspace(&[true], 0);
        assert_eq!(ws.request_exit_core(PendingAction::CloseWindow), None);
        ws.ui.text_focus = TextFocus::Search;
        ws.handle_key_core(&confirm_discard_key(), None, None);
        assert!(ws.ui.unsaved.is_open(), "focused text keeps the panel");
        assert_eq!(ws.pending_exit, None);
        ws.ui.text_focus = TextFocus::None;
        ws.ui.dialog = Some(DialogState {
            kind: DialogKind::Open,
            text: String::new(),
        });
        ws.handle_key_core(&confirm_discard_key(), None, None);
        assert!(ws.ui.unsaved.is_open(), "an open dialog keeps the panel");
        assert_eq!(ws.pending_exit, None);

        // Without the panel open, the shortcut does nothing to a dirty tab
        // and a bare 'd' (or other modifiers) is not Discard either.
        let mut ws = exit_workspace(&[true, false], 0);
        ws.handle_key_core(&confirm_discard_key(), None, None);
        assert_eq!(ws.tabs.len(), 2, "no panel, no discard");
        ws.request_close_tab_core(1);
        let bare = gpui::Keystroke {
            modifiers: gpui::Modifiers::default(),
            key: "d".to_string(),
            key_char: Some("d".to_string()),
        };
        ws.handle_key_core(&bare, None, None);
        assert!(ws.ui.unsaved.is_open(), "plain d does nothing");
        let mut shift = confirm_discard_key();
        shift.modifiers.shift = true;
        ws.handle_key_core(&shift, None, None);
        assert!(ws.ui.unsaved.is_open(), "⇧ included is not the shortcut");
    }

    #[test]
    fn an_open_panel_is_not_replaced_by_a_window_close() {
        let mut ws = exit_workspace(&[true], 0);
        let opening = PendingAction::OpenProject("/tmp/a.room".into());
        assert_eq!(
            ws.ui.unsaved.request(opening.clone(), true),
            crate::confirm::FlowStep::Confirm
        );
        // The red button is refused while another prompt is up; its pending
        // action is kept instead of being overwritten with CloseWindow.
        assert!(!ws.on_window_should_close_core());
        assert_eq!(ws.ui.unsaved.pending(), Some(&opening));
    }

    #[test]
    fn exit_switches_to_dirty_tabs_and_save_asks_the_next_one() {
        // Tabs 0..3: tab 0 active and clean, tabs 1 and 2 dirty.
        let mut ws = exit_workspace(&[false, true, true], 0);
        assert_eq!(ws.dirty_tabs(), vec![1, 2]);
        // Close request: switches to tab 1 and raises the panel there.
        assert_eq!(ws.request_exit_core(PendingAction::CloseWindow), None);
        assert_eq!(ws.active_tab, 1);
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::CloseWindow));
        // Tab 1 was saved (its backend is clean now): re-planning after the
        // Saved event asks tab 2 instead of closing.
        ws.backend = exit_probe(false);
        assert_eq!(ws.request_exit_core(PendingAction::CloseWindow), None);
        assert_eq!(ws.active_tab, 2);
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::CloseWindow));
        // Tab 2 saved too: every tab is clean → the exit runs now.
        ws.backend = exit_probe(false);
        assert_eq!(ws.dirty_tabs(), Vec::<usize>::new());
        assert_eq!(
            ws.request_exit_core(PendingAction::CloseWindow),
            Some(WindowExit::Close)
        );
        assert_eq!(ws.pending_exit, None);
    }

    #[test]
    fn dirty_tabs_reads_inactive_backends_and_falls_back_to_slot_flags() {
        let mut ws = exit_workspace(&[false, true], 0);
        assert_eq!(ws.dirty_tabs(), vec![1]);
        // An inactive slot without a backend falls back to its recorded flag.
        ws.tabs[1].backend = None;
        ws.tabs[1].dirty = true;
        assert_eq!(ws.dirty_tabs(), vec![1]);
        ws.tabs[1].dirty = false;
        assert!(ws.dirty_tabs().is_empty());
        // The active tab is read from its live backend.
        ws.backend = exit_probe(true);
        assert_eq!(ws.dirty_tabs(), vec![0]);
    }

    #[test]
    fn viewer_zoom_menu_toggles_sets_closes_and_stays_per_tab() {
        let mut ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        assert_eq!(ws.ui.viewer_zoom, None, "Fit by default");
        assert!(!ws.ui.viewer_zoom_menu_open);
        ws.toggle_viewer_zoom_menu_core();
        assert!(ws.ui.viewer_zoom_menu_open);
        // A click inside the menu keeps it; outside closes it.
        *ws.ui.viewer_zoom_menu_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(10.0), px(20.0)),
            size: gpui::size(px(120.0), px(130.0)),
        });
        ws.root_mouse_down_core(px(50.0), px(60.0));
        assert!(ws.ui.viewer_zoom_menu_open, "inside keeps the menu");
        ws.root_mouse_down_core(px(500.0), px(500.0));
        assert!(!ws.ui.viewer_zoom_menu_open, "outside closes the menu");
        // Picking a zoom sets it and closes the menu.
        ws.toggle_viewer_zoom_menu_core();
        ws.set_viewer_zoom_core(Some(0.5));
        assert_eq!(ws.ui.viewer_zoom, Some(0.5));
        assert!(!ws.ui.viewer_zoom_menu_open);
        // Esc closes an open menu without changing the zoom.
        ws.toggle_viewer_zoom_menu_core();
        press_key(&mut ws, "escape");
        assert!(!ws.ui.viewer_zoom_menu_open);
        assert_eq!(ws.ui.viewer_zoom, Some(0.5));
        ws.set_viewer_zoom_core(None);
        assert_eq!(ws.ui.viewer_zoom, None, "back to Fit");

        // The zoom is per tab and survives tab switches; only the open menu
        // is transient.
        ws.set_viewer_zoom_core(Some(1.0));
        ws.open_new_tab();
        assert_eq!(ws.ui.viewer_zoom, None, "a new tab starts at Fit");
        ws.set_viewer_zoom_core(Some(0.25));
        ws.switch_tab(0);
        assert_eq!(ws.ui.viewer_zoom, Some(1.0), "the first tab kept its zoom");
        ws.switch_tab(1);
        assert_eq!(ws.ui.viewer_zoom, Some(0.25));
        ws.ui.viewer_zoom_menu_open = true;
        clear_transient_ui(&mut ws.ui);
        assert!(!ws.ui.viewer_zoom_menu_open);
        assert_eq!(ws.ui.viewer_zoom, Some(0.25), "zoom is not transient");
    }

    #[test]
    fn tab_close_closes_by_id_and_prompts_when_dirty() {
        // Three clean tabs (ids 1, 2, 3), active 0.
        let mut ws = exit_workspace(&[false, false, false], 0);
        // Closing an inactive clean tab removes it without switching.
        ws.request_close_tab_core(2);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(ws.active_tab, 0);
        assert!(!ws.ui.unsaved.is_open());
        assert!(ws.ui.status.is_some(), "the closed-tab toast is shown");
        // The close toast numbers tabs from 1 (closing the first of two tabs
        // says tab 1, not tab 0).
        let mut ws = exit_workspace(&[false, false], 1);
        ws.close_tab_by_id_core(1);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![2]
        );
        let status = ws.ui.status.clone().unwrap_or_default();
        assert!(status.contains('1'), "{status}");
        assert!(!status.contains('0'), "1-based tab number: {status}");

        // Closing an inactive dirty tab switches to it and asks.
        let mut ws = exit_workspace(&[false, true, false], 0);
        ws.request_close_tab_core(2);
        assert!(ws.ui.unsaved.is_open());
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::CloseTabId(2)));
        assert_eq!(ws.tabs[ws.active_tab].id, 2, "switched to the dirty tab");
        // Cancel keeps every tab.
        ws.ui.unsaved.cancel();
        assert_eq!(ws.tabs.len(), 3);

        // Discard closes that tab.
        let mut ws = exit_workspace(&[false, true, false], 0);
        ws.request_close_tab_core(2);
        let action = ws.ui.unsaved.discard().expect("discard chosen");
        ws.confirm_discard_core(action);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert!(!ws.ui.unsaved.is_open());

        // The active dirty tab asks on itself; Save followed by the Saved
        // continuation closes it (the backend is clean after the save).
        let mut ws = exit_workspace(&[true, false], 0);
        ws.request_close_tab_core(1);
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::CloseTabId(1)));
        // A project without a file asks for its path first: Save arms the
        // save_as_after continuation for the close action and opens Save As.
        ws.confirm_save_core();
        assert!(matches!(
            ws.ui.dialog,
            Some(DialogState {
                kind: DialogKind::SaveAs,
                ..
            })
        ));
        assert!(ws.save_as_after.is_armed_for(ws.current_binding()));
        assert_eq!(ws.ui.text_focus, TextFocus::DialogPath);
        // (Close the dialog for the next scenario.)
        ws.save_as_after.cancel();
        ws.ui.dialog = None;
        ws.ui.text_focus = TextFocus::None;
        let mut ws = exit_workspace(&[true, false], 0);
        ws.request_close_tab_core(1);
        let action = ws.ui.unsaved.save().expect("save chosen");
        ws.backend = exit_probe(false);
        ws.perform_pending_core(action);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![2]
        );
        assert_eq!(ws.active_tab, 0);

        // The last tab is never closed: the request only toasts.
        let mut ws = exit_workspace(&[false], 0);
        ws.request_close_tab_core(1);
        assert_eq!(ws.tabs.len(), 1);
        assert!(ws.ui.status.is_some());
    }

    #[test]
    fn close_others_closes_clean_tabs_and_prompts_each_dirty_other() {
        // All clean: Close Other Tabs from tab 3 (id 3) closes 1 and 2 and
        // leaves tab 3 active.
        let mut ws = exit_workspace(&[false, false, false], 1);
        ws.request_close_others_core(3);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(ws.tabs[0].title, "Tab 2");
        assert_eq!(ws.active_tab, 0);

        // One dirty other tab: switch to it and ask.
        let mut ws = exit_workspace(&[true, false, false], 2);
        ws.request_close_others_core(3);
        assert!(ws.ui.unsaved.is_open());
        assert_eq!(
            ws.ui.unsaved.pending(),
            Some(&PendingAction::CloseOthers(3))
        );
        assert_eq!(ws.tabs[ws.active_tab].id, 1, "switched to the dirty tab");
        // Discard: the active dirty tab closes without saving, and the
        // clean other tab closes with it; the kept tab stays active.
        let action = ws.ui.unsaved.discard().expect("discard chosen");
        ws.confirm_discard_core(action);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(ws.active_tab, 0);

        // Two dirty others: each is prompted in turn.
        let mut ws = exit_workspace(&[true, true, false], 2);
        ws.request_close_others_core(3);
        assert_eq!(ws.tabs[ws.active_tab].id, 1);
        let action = ws.ui.unsaved.discard().expect("first discard");
        ws.confirm_discard_core(action);
        assert!(ws.ui.unsaved.is_open(), "the second dirty tab is asked");
        assert_eq!(
            ws.ui.unsaved.pending(),
            Some(&PendingAction::CloseOthers(3))
        );
        assert_eq!(ws.tabs[ws.active_tab].id, 2);
        let action = ws.ui.unsaved.discard().expect("second discard");
        ws.confirm_discard_core(action);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![3]
        );

        // Save path: after the dirty tab saved clean, the continuation closes
        // the remaining tabs and activates the kept one.
        let mut ws = exit_workspace(&[false, true, false], 2);
        ws.request_close_others_core(1);
        assert_eq!(
            ws.ui.unsaved.pending(),
            Some(&PendingAction::CloseOthers(1))
        );
        assert_eq!(ws.tabs[ws.active_tab].id, 2);
        let action = ws.ui.unsaved.save().expect("save chosen");
        assert_eq!(action, PendingAction::CloseOthers(1));
        ws.backend = exit_probe(false);
        ws.perform_pending_core(action);
        assert_eq!(
            ws.tabs.iter().map(|slot| slot.id).collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(ws.active_tab, 0);
        assert_eq!(ws.tabs[0].title, "Tab 0");
    }

    #[test]
    fn tab_context_menu_opens_closes_and_closes_with_escape_and_tab_switches() {
        let mut ws = exit_workspace(&[false, false], 0);
        ws.open_tab_menu_core(2, 40.0, 20.0);
        let menu = ws.ui.tab_menu.expect("tab menu open");
        assert_eq!((menu.tab_id, menu.x, menu.y), (2, 40.0, 20.0));
        // Unknown tab ids do not open a menu.
        ws.close_tab_menu_core();
        ws.open_tab_menu_core(99, 0.0, 0.0);
        assert!(ws.ui.tab_menu.is_none());
        // A click inside the menu's bounds keeps it; outside closes it.
        ws.open_tab_menu_core(1, 40.0, 20.0);
        *ws.ui.tab_menu_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(40.0), px(20.0)),
            size: gpui::size(px(168.0), px(60.0)),
        });
        ws.root_mouse_down_core(px(60.0), px(40.0));
        assert!(ws.ui.tab_menu.is_some(), "inside keeps the menu open");
        ws.root_mouse_down_core(px(500.0), px(400.0));
        assert!(ws.ui.tab_menu.is_none(), "outside closes it");
        // Esc closes it.
        ws.open_tab_menu_core(1, 40.0, 20.0);
        press_key(&mut ws, "escape");
        assert!(ws.ui.tab_menu.is_none());
        // The two popup menus are mutually exclusive.
        ws.open_tab_menu_core(1, 10.0, 10.0);
        ws.toggle_viewer_zoom_menu_core();
        assert!(ws.ui.tab_menu.is_none());
        assert!(ws.ui.viewer_zoom_menu_open);
        ws.open_tab_menu_core(1, 10.0, 10.0);
        assert!(!ws.ui.viewer_zoom_menu_open);
        assert!(ws.ui.tab_menu.is_some());
        // Switching tabs drops the open menu.
        ws.switch_tab(1);
        assert!(ws.ui.tab_menu.is_none());
    }

    #[test]
    fn tab_strip_stays_between_traffic_lights_and_right_pills() {
        // The tab content box is bounded by the traffic-light reservation on
        // the left and the right-hand pill group on the right, at the minimum
        // window width and the default one.
        let (left, width) =
            tab_strip_bounds(theme::WINDOW_MIN_WIDTH, TITLEBAR_RIGHT_GROUP_ALLOWANCE);
        assert_eq!(
            left,
            TITLEBAR_PADDING_LEFT + TITLEBAR_TRAFFIC_LIGHTS_INSET + TITLEBAR_GAP
        );
        let right_edge = left + width;
        let pills_left = theme::WINDOW_MIN_WIDTH
            - TITLEBAR_PADDING_RIGHT
            - TITLEBAR_RIGHT_GROUP_ALLOWANCE
            - TITLEBAR_GAP;
        assert!(
            right_edge <= pills_left + 1e-3,
            "tab box {right_edge} must end before the right pills at {pills_left}"
        );
        assert!(left >= TITLEBAR_PADDING_LEFT + TITLEBAR_TRAFFIC_LIGHTS_INSET);
        // Five minimum-width tabs + the + button fit at the minimum window
        // width without shrinking.
        let five = tab_row_min_width(5);
        assert!(
            five <= width,
            "five min tabs + plus ({five}) must fit in {width}"
        );
        // The single-tab cluster is centred on the window (title at x = W/2,
        // not on the tab-strip band) and its widest form (balanced spacers,
        // a TAB_MAX_WIDTH chip, the + button) clears the right pills at both
        // the minimum and the default window widths.
        let cluster = single_tab_cluster_width();
        assert!(
            (cluster - (TAB_NEW_WIDTH + TAB_GAP + TAB_MAX_WIDTH + TAB_GAP + TAB_NEW_WIDTH)).abs()
                < 1e-3
        );
        for window in [theme::WINDOW_MIN_WIDTH, theme::WINDOW_WIDTH] {
            let (left_edge, right_edge) = single_tab_cluster_bounds(window);
            assert!(
                ((left_edge + right_edge) / 2.0 - window / 2.0).abs() < 1e-3,
                "the single-tab cluster is centred on the window"
            );
            assert!(left_edge >= TITLEBAR_PADDING_LEFT + TITLEBAR_TRAFFIC_LIGHTS_INSET);
            let pills_left = window - TITLEBAR_PADDING_RIGHT - TITLEBAR_RIGHT_GROUP_ALLOWANCE;
            assert!(
                right_edge <= pills_left + 1e-3,
                "cluster right edge {right_edge} clears the right pills at {pills_left} in {window}"
            );
        }
        // At the minimum width the worst-case cluster still has margin
        // against the 400 pt allowance (and ≈16 pt against the measured
        // ≈389 pt English pill group, whose Search pill starts ≈679).
        let (_, min_right) = single_tab_cluster_bounds(theme::WINDOW_MIN_WIDTH);
        assert!(min_right < theme::WINDOW_MIN_WIDTH - TITLEBAR_PADDING_RIGHT - 389.0);
        assert!(
            min_right
                < theme::WINDOW_MIN_WIDTH - TITLEBAR_PADDING_RIGHT - TITLEBAR_RIGHT_GROUP_ALLOWANCE
        );
        assert!((five - (5.0 * TAB_MIN_WIDTH + 5.0 * TAB_GAP + TAB_NEW_WIDTH)).abs() < 1e-3);
        // Four long-name tabs at their maximum width overflow the box; the
        // flex row shrinks/clips inside the content box, and its minimum
        // width still fits.
        let long = tab_row_ideal_width(&[TAB_MAX_WIDTH; 4]);
        assert!(long > width, "four long tabs ({long}) overflow {width}");
        assert!(tab_row_min_width(4) <= width);
        // At the default window width four long names fit without clipping.
        let (_, wide) = tab_strip_bounds(theme::WINDOW_WIDTH, TITLEBAR_RIGHT_GROUP_ALLOWANCE);
        assert!(long <= wide, "four long tabs ({long}) in {wide}");
    }

    #[test]
    fn tab_strip_splits_overflowing_tabs_and_always_keeps_the_active_one() {
        let (_, width) = tab_strip_bounds(theme::WINDOW_MIN_WIDTH, TITLEBAR_RIGHT_GROUP_ALLOWANCE);
        // With the 124 pt fallback button width: five min-width tabs + the +
        // button fit: everything is shown.
        assert_eq!(tab_strip_visible_range(width, 5, 2, TAB_MORE_WIDTH), (0, 5));
        assert!(tab_strip_hidden_indices(0, 5, 5).is_empty());
        // Six overflow: four min-width tabs, the more-tabs button and +.
        assert_eq!(tab_strip_visible_range(width, 6, 0, TAB_MORE_WIDTH), (0, 4));
        assert_eq!(tab_strip_hidden_indices(0, 4, 6), vec![4, 5]);
        // The active tab is kept: at the end, the run ending at it.
        assert_eq!(tab_strip_visible_range(width, 6, 5, TAB_MORE_WIDTH), (2, 6));
        assert_eq!(tab_strip_hidden_indices(2, 6, 6), vec![0, 1]);
        assert_eq!(tab_strip_visible_range(width, 6, 2, TAB_MORE_WIDTH), (2, 6));
        // Active further left than the last run: the run ends at it.
        assert_eq!(tab_strip_visible_range(width, 6, 1, TAB_MORE_WIDTH), (0, 4));
        assert_eq!(tab_strip_hidden_indices(0, 4, 6), vec![4, 5]);
        // Empty strip.
        assert_eq!(tab_strip_visible_range(width, 0, 0, TAB_MORE_WIDTH), (0, 0));
        // For any width, count, active index and measured more-button width
        // the shown range is a non-empty contiguous run containing the active
        // tab, and the hidden list is exactly the complement.
        for w in [0.0_f32, 60.0, 120.0, width, 2000.0] {
            for more in [TAB_MORE_WIDTH, 64.0_f32, 96.0] {
                for count in 1..=24usize {
                    for active in 0..count {
                        let (from, to) = tab_strip_visible_range(w, count, active, more);
                        assert!(
                            from <= active && active < to,
                            "w={w} more={more} n={count} a={active}"
                        );
                        assert!(to - from >= 1);
                        assert!(to <= count);
                        let hidden = tab_strip_hidden_indices(from, to, count);
                        assert_eq!(hidden.len(), count - (to - from));
                        assert!(hidden.iter().all(|&i| i < from || i >= to));
                    }
                }
            }
        }
        // Narrower than one min tab + more button: still shows the active one.
        assert_eq!(tab_strip_visible_range(100.0, 5, 3, TAB_MORE_WIDTH), (3, 4));
    }

    /// The real title bar records its flex box width on paint (so the split
    /// uses the measured content box instead of the fixed right-group
    /// allowance) and measures the "N more tabs" label with the window's
    /// text system.
    #[gpui::test]
    async fn tab_strip_records_its_measured_box_and_button_width(cx: &mut gpui::TestAppContext) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            for index in 1..6u64 {
                ws.tabs.push(TabSlot {
                    id: index + 1,
                    backend: Some(exit_probe(false)),
                    ui: Some(UiState::new()),
                    title: format!("Tab {index}"),
                    dirty: false,
                });
            }
        });
        cx.run_until_parked();
        let window_width = cx.update(|window, _| f32::from(window.viewport_size().width));
        let strip_width = view.read_with(cx, |ws, _| *ws.ui.tab_strip_width.lock().unwrap());
        let strip_width = strip_width.expect("the tab strip's box width is recorded by paint");
        assert!(strip_width > 0.0);
        assert!(
            strip_width
                < window_width
                    - TITLEBAR_PADDING_LEFT
                    - TITLEBAR_PADDING_RIGHT
                    - TITLEBAR_TRAFFIC_LIGHTS_INSET,
            "the recorded box excludes the side paddings, the traffic lights and the pills"
        );
        let chrome = TAB_MORE_PAD_X * 2.0 + TAB_MORE_GAP + TAB_MORE_CHEVRON;
        let (one, many, range, expected) = cx.update(|window, app| {
            let one = tab_more_button_width(window, &tab_more_label(1));
            let many = tab_more_button_width(window, &tab_more_label(23));
            let range = view.read_with(&*app, |ws, _| {
                tab_strip_window_range(&ws.ui, window, window_width, 6, 0)
            });
            let hidden = 6 - (range.1 - range.0);
            let expected = tab_strip_visible_range(
                strip_width,
                6,
                0,
                tab_more_button_width(window, &tab_more_label(hidden)),
            );
            (one, many, range, expected)
        });
        assert!(
            one > chrome,
            "the shaped label width is added to the fixed chrome: {one} > {chrome}"
        );
        assert!(
            one < TAB_MORE_WIDTH,
            "the measured English button ({one}) is narrower than the old 124 pt allowance"
        );
        assert!(many >= one, "more hidden tabs do not shrink the label");
        // The live range is the pure split on the measured box and measured
        // button: a contiguous run keeping the active tab.
        assert_eq!(range, expected);
        assert_eq!(range.0, 0);
        assert!(range.1 > 0 && range.1 <= 6);
    }

    /// A double-click at window point (x, y): a click (click_count 1)
    /// followed by a second press/release with click_count 2 — the event
    /// stream AppKit delivers for a real double-click.
    fn double_click_at(
        cx: &mut gpui::VisualTestContext,
        x: f32,
        y: f32,
        modifiers: gpui::Modifiers,
    ) {
        let position = gpui::point(px(x), px(y));
        cx.simulate_mouse_down(position, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(position, MouseButton::Left, modifiers);
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count: 2,
        });
    }

    #[test]
    fn titlebar_double_click_is_a_plain_second_click_only() {
        let plain = gpui::Modifiers::default();
        assert!(!titlebar_double_click_core(0, plain));
        assert!(!titlebar_double_click_core(1, plain));
        assert!(titlebar_double_click_core(2, plain));
        assert!(!titlebar_double_click_core(3, plain));
        for modifier in [
            gpui::Modifiers {
                shift: true,
                ..Default::default()
            },
            gpui::Modifiers {
                control: true,
                ..Default::default()
            },
            gpui::Modifiers {
                alt: true,
                ..Default::default()
            },
            gpui::Modifiers {
                platform: true,
                ..Default::default()
            },
            gpui::Modifiers {
                function: true,
                ..Default::default()
            },
        ] {
            assert!(
                !titlebar_double_click_core(2, modifier),
                "a modifier-held double-click is not the title-bar gesture: {modifier:?}"
            );
        }
    }

    /// The title bar's own double-click asks GPUI for the system title-bar
    /// action (Zoom / Minimize / None on macOS; a no-op elsewhere) on a plain
    /// double-click over the bar's background, and not when the press lands on
    /// a title-bar control (pill, tab chip) — those keep their own clicks.
    #[gpui::test]
    async fn titlebar_double_click_zooms_on_the_blank_bar_and_not_on_controls(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.tabs.push(TabSlot {
                id: 2,
                backend: Some(exit_probe(false)),
                ui: Some(UiState::new()),
                title: "Second".to_string(),
                dirty: false,
            });
        });
        cx.run_until_parked();
        let window_width = cx.update(|window, _| f32::from(window.viewport_size().width));
        // Blank bar background just inside the tab strip's left edge (right
        // of the traffic lights' inset and the 14 pt gap). The tab row is
        // centred in the strip, so this is background with two tabs as well.
        let blank_x = TITLEBAR_PADDING_LEFT + TITLEBAR_TRAFFIC_LIGHTS_INSET + TITLEBAR_GAP + 6.0;
        let blank_y = 20.0;
        assert!(
            blank_x < window_width / 2.0,
            "the blank point ({blank_x}) sits left of the centred tab row in a {window_width} pt window"
        );
        reset_titlebar_zoom_requests();
        let plain = gpui::Modifiers::default();
        cx.simulate_click(gpui::point(px(blank_x), px(blank_y)), plain);
        assert_eq!(
            titlebar_zoom_requests(),
            0,
            "a single click on the bar does not zoom"
        );
        double_click_at(cx, blank_x, blank_y, plain);
        assert_eq!(
            titlebar_zoom_requests(),
            1,
            "a plain double-click on the bar asks for the title-bar zoom"
        );
        double_click_at(
            cx,
            blank_x,
            blank_y,
            gpui::Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert_eq!(
            titlebar_zoom_requests(),
            1,
            "a ⇧-held double-click on the bar does not zoom"
        );

        // The Search pill keeps its clicks: a double-click there toggles the
        // panel twice and never reaches the bar's zoom handler.
        let pill = cx
            .debug_bounds("title-panel-search")
            .expect("the Search pill records its bounds");
        let pill_x = f32::from(pill.origin.x) + f32::from(pill.size.width) / 2.0;
        let pill_y = f32::from(pill.origin.y) + f32::from(pill.size.height) / 2.0;
        assert!(
            pill_y < theme::TITLEBAR_HEIGHT,
            "the pill sits in the title bar"
        );
        double_click_at(cx, pill_x, pill_y, plain);
        assert_eq!(
            titlebar_zoom_requests(),
            1,
            "double-clicking the Search pill must not zoom the window"
        );
        assert_eq!(
            view.read_with(cx, |ws, _| ws.ui.panel),
            Panel::None,
            "the pill's own two clicks toggled its panel on and off again"
        );
        cx.simulate_click(gpui::point(px(pill_x), px(pill_y)), plain);
        assert_eq!(
            view.read_with(cx, |ws, _| ws.ui.panel),
            Panel::Search,
            "a single click on the pill still opens its panel"
        );

        // A tab chip keeps its click too (SwitchTab), with no zoom.
        let chip = cx
            .debug_bounds("tab-chip-1")
            .expect("tab chip 1 records its bounds");
        let chip_x = f32::from(chip.origin.x) + f32::from(chip.size.width) / 2.0;
        let chip_y = f32::from(chip.origin.y) + f32::from(chip.size.height) / 2.0;
        double_click_at(cx, chip_x, chip_y, plain);
        assert_eq!(
            titlebar_zoom_requests(),
            1,
            "double-clicking a tab chip must not zoom the window"
        );
        assert_eq!(
            view.read_with(cx, |ws, _| ws.active_tab),
            1,
            "the tab chip's own click still switches tabs"
        );
    }

    #[test]
    fn tab_strip_splits_with_measured_more_button_widths() {
        let (_, width) = tab_strip_bounds(theme::WINDOW_MIN_WIDTH, TITLEBAR_RIGHT_GROUP_ALLOWANCE);
        // Label width measured from the real text: English "N more tabs" is
        // narrower than the old 124 pt guess (chrome 32.5 + ~31.5 pt label),
        // so a sixth tab fits; a wider CJK label ("还有 2 个标签页" /
        // "他に 2 個のタブ") does not.
        let english = 64.0_f32;
        let cjk = 96.0_f32;
        assert_eq!(
            tab_strip_visible_range(width, 6, 0, english),
            (0, 5),
            "the measured English button fits five tabs where 124 pt fit four"
        );
        assert_eq!(tab_strip_visible_range(width, 6, 0, TAB_MORE_WIDTH), (0, 4));
        assert_eq!(
            tab_strip_visible_range(width, 6, 0, cjk),
            (0, 4),
            "a wider CJK button keeps four"
        );
        // The active tab still anchors the run at the measured widths.
        assert_eq!(tab_strip_visible_range(width, 6, 5, english), (1, 6));
        assert_eq!(tab_strip_visible_range(width, 6, 2, english), (1, 6));
        assert_eq!(tab_strip_visible_range(width, 6, 0, cjk), (0, 4));
        // With a constant button the measured split is the single-pass split,
        // for every width, count and active tab (narrow and wide windows).
        for w in [0.0_f32, 60.0, 120.0, 200.0, 536.0, 900.0, 2000.0] {
            for count in 1..=24usize {
                for active in 0..count {
                    for more in [TAB_MORE_WIDTH, english, cjk] {
                        assert_eq!(
                            tab_strip_visible_range_measured(w, count, active, |_| more),
                            tab_strip_visible_range(w, count, active, more),
                            "w={w} n={count} a={active} more={more}"
                        );
                        let (from, to) =
                            tab_strip_visible_range_measured(w, count, active, |_| more);
                        assert!(from <= active && active < to);
                        assert!(to <= count && to > from);
                    }
                }
            }
        }
        // A count-dependent label (the digits widen it): 20 tabs in 932.5 pt
        // would show 9 with the narrow 72.5 pt button (11 hidden), but 11
        // hidden tabs measure 150 pt, which only fits 8 — the fixed point
        // settles on 8 shown rather than the optimistic one-shot 9.
        let digits = |hidden: usize| if hidden >= 10 { 150.0 } else { 72.5 };
        assert_eq!(tab_strip_visible_range(932.5, 20, 0, 72.5), (0, 9));
        assert_eq!(
            tab_strip_visible_range_measured(932.5, 20, 0, digits),
            (0, 8)
        );
        // Monotone in the button width: a wider label never shows more tabs.
        for w in [300.0_f32, 536.0, 800.0] {
            for count in [6usize, 12, 20] {
                let narrow = tab_strip_visible_range_measured(w, count, 0, |_| english);
                let wide = tab_strip_visible_range_measured(w, count, 0, |_| cjk);
                assert!(
                    wide.1 - wide.0 <= narrow.1 - narrow.0,
                    "w={w} n={count}: cjk {wide:?} vs en {narrow:?}"
                );
            }
        }
    }

    #[test]
    fn tab_overflow_menu_lists_hidden_tabs_and_switches_to_them() {
        let mut ws = exit_workspace(&[false, true, false, false, false, false], 0);
        assert_eq!(ws.tabs.len(), 6);
        let items = ws.tab_overflow_menu_items(&[1, 4, 5]);
        assert_eq!(items.len(), 3);
        let entries: Vec<_> = items
            .iter()
            .map(|item| match item {
                crate::context_menu::MenuItem::Entry(entry) => entry,
                other => panic!("unexpected menu row {other:?}"),
            })
            .collect();
        assert_eq!(entries[0].id, "tab-more-1");
        assert_eq!(
            entries[0].label, "Tab 1 •",
            "the unsaved dot follows the chip"
        );
        assert_eq!(entries[1].label, "Tab 4");
        assert_eq!(entries[0].action, Some(UiAction::SwitchTab(1)));
        assert_eq!(entries[2].action, Some(UiAction::SwitchTab(5)));
        // An out-of-range index is skipped rather than panicking.
        assert_eq!(ws.tab_overflow_menu_items(&[99]).len(), 0);

        // The button opens the shared context menu at the pointer, kind
        // "tab-more" (so two popups never collide); an empty list opens
        // nothing and a modal blocks it.
        ws.open_tab_overflow_menu_core(&[1, 4, 5], 30.0, 12.0);
        let menu = ws.ui.context_menu.clone().expect("overflow menu open");
        assert_eq!(menu.kind, "tab-more");
        assert_eq!(menu.anchor, (30.0, 12.0));
        ws.close_context_menu_core();
        ws.open_tab_overflow_menu_core(&[], 1.0, 1.0);
        assert!(ws.ui.context_menu.is_none());
        ws.ui.export_open = true;
        ws.open_tab_overflow_menu_core(&[1], 1.0, 1.0);
        assert!(ws.ui.context_menu.is_none(), "a modal blocks the popup");
        ws.ui.export_open = false;

        // A click inside the painted card keeps the menu; outside closes it
        // (the root's bubble-phase mouse-down); Esc closes it.
        ws.open_tab_overflow_menu_core(&[1, 4, 5], 30.0, 12.0);
        let menu = ws.ui.context_menu.clone().unwrap();
        *menu.bounds.lock().unwrap() = vec![Bounds {
            origin: gpui::point(px(30.0), px(12.0)),
            size: gpui::size(px(crate::context_menu::MENU_WIDTH), px(120.0)),
        }];
        ws.root_mouse_down_core(px(40.0), px(20.0));
        assert!(ws.ui.context_menu.is_some(), "inside keeps the menu");
        ws.root_mouse_down_core(px(500.0), px(400.0));
        assert!(ws.ui.context_menu.is_none(), "outside closes it");
        ws.open_tab_overflow_menu_core(&[5], 30.0, 12.0);
        press_key(&mut ws, "escape");
        assert!(ws.ui.context_menu.is_none(), "Esc closes it");

        // Its entry switches to the hidden tab and switching drops the menu
        // (handle_action closes the menu before running the action; the tab
        // switch also clears every transient UI state).
        ws.open_tab_overflow_menu_core(&[5], 30.0, 12.0);
        let action = match &ws.ui.context_menu.as_ref().unwrap().items[0] {
            crate::context_menu::MenuItem::Entry(entry) => entry.action.clone(),
            other => panic!("unexpected menu row {other:?}"),
        };
        assert_eq!(action, Some(UiAction::SwitchTab(5)));
        assert!(
            !menu_stays_open(action.as_ref().unwrap()),
            "a switch-tab entry closes the context menu before running"
        );
        ws.close_context_menu_core();
        ws.switch_tab(5);
        assert_eq!(ws.active_tab, 5);
        assert!(ws.ui.context_menu.is_none());

        // Dispatch order guard: the more button opens on mouse-down and
        // stops propagation so the root's click-elsewhere handler cannot
        // close the just-opened menu; it adds no occluder.
        let source = include_str!("content.rs");
        let start = source.find("fn tab_more_button(").expect("tab_more_button");
        let rest = &source[start..];
        let end = rest[1..].find("\nfn ").map(|i| i + 2).unwrap_or(rest.len());
        let body = &rest[..end.min(rest.len())];
        assert!(body.contains(".on_mouse_down("));
        assert!(body.contains("cx.stop_propagation();"));
        assert!(!body.contains(".occlude()"));
    }

    #[test]
    fn fit_pill_press_settles_transient_editors_and_esc_closes_popups_first() {
        // Marker panel open with a live rename: pressing Fit closes the
        // panel (committing the rename) before opening the zoom menu.
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        assert!(ws.open_marker_panel_core(ids[0]));
        press_key(&mut ws, "!");
        assert_eq!(marker_names(&mut ws)[0], "Cue!");
        ws.fit_pill_press_core();
        assert_eq!(ws.ui.editing_marker, None, "the marker panel is closed");
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert!(ws.ui.viewer_zoom_menu_open);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(marker_names(&mut ws)[0], "Cue");

        // An open gain-pill edit is committed by a Fit press.
        let mut ws = timeline_workspace("fit-pill-gain");
        let view = view_track_views(&ws);
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .expect("audio track")
            .id;
        ws.begin_track_gain_edit_core(audio_view, 0.0);
        ws.ui.track_gain_edit = Some((audio_view, "4.5".into()));
        ws.fit_pill_press_core();
        assert!(ws.ui.track_gain_edit.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert!(ws.ui.viewer_zoom_menu_open);
        assert!(
            timeline_of(&ws)
                .tracks
                .iter()
                .any(|track| track.kind == editroom_project::TrackKind::Audio
                    && (track.gain_db - 4.5).abs() < 1e-9),
            "the typed gain was committed"
        );
        ws.backend.with(|backend| backend.undo());

        // A Fit press closes the tab context menu before opening the zoom menu.
        let mut ws = exit_workspace(&[false, false], 0);
        ws.open_tab_menu_core(1, 10.0, 10.0);
        assert!(ws.ui.tab_menu.is_some());
        ws.fit_pill_press_core();
        assert!(ws.ui.tab_menu.is_none());
        assert!(ws.ui.viewer_zoom_menu_open);

        // Esc with a focused text field closes the popup first; the next
        // Esc clears the focus (text input no longer swallows it).
        let mut ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        ws.ui.text_focus = TextFocus::Search;
        ws.toggle_viewer_zoom_menu_core();
        assert!(ws.ui.viewer_zoom_menu_open);
        press_key(&mut ws, "escape");
        assert!(!ws.ui.viewer_zoom_menu_open, "Esc closes the popup first");
        assert_eq!(
            ws.ui.text_focus,
            TextFocus::Search,
            "the text focus survives the first Esc"
        );
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.text_focus, TextFocus::None);

        // Same with an editing gain pill: the menu closes, the edit stays
        // open until the next Esc cancels it.
        let mut ws = timeline_workspace("esc-order-gain");
        let view = view_track_views(&ws);
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .expect("audio track")
            .id;
        ws.begin_track_gain_edit_core(audio_view, 0.0);
        ws.ui.viewer_zoom_menu_open = true;
        press_key(&mut ws, "escape");
        assert!(!ws.ui.viewer_zoom_menu_open);
        assert_eq!(
            ws.ui.text_focus,
            TextFocus::TrackGain,
            "the gain edit stays open"
        );
        press_key(&mut ws, "escape");
        assert!(ws.ui.track_gain_edit.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::None);
    }

    #[test]
    fn hover_gain_clears_on_scroll_zoom_and_autoscroll_until_the_next_move() {
        let mut ws = timeline_workspace("hover-refresh");
        let audio = timeline_of(&ws)
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Audio)
            .expect("audio clip")
            .clone();
        let audio_view = ws
            .backend
            .with(|backend| backend.clip_view_id(audio.id))
            .expect("audio view id");
        let hover_on_line = |ws: &mut Workspace| {
            let snapshot = timeline_of(ws);
            let geometry = ws.geometry_for(&snapshot, 800.0);
            let audio = snapshot
                .clips
                .iter()
                .find(|clip| clip.kind == editroom_project::ClipKind::Audio)
                .expect("audio clip");
            let rect = geometry.clip_rect(audio).expect("audio rect");
            ws.lanes_move_core(
                px((rect.x + rect.width / 2.0) as f32),
                px(
                    (rect.y + gain_norm(audio.gain_db) * rect.height - INTERACTION_RULER_HEIGHT)
                        as f32,
                ),
                false,
                false,
            );
        };
        hover_on_line(&mut ws);
        assert_eq!(ws.ui.hover_gain, Some(audio_view));
        // A scroll (wheel scroll or playback auto-scroll) clears the stale
        // hover: the old pointer time no longer names what is under the
        // pointer, so nothing stays highlighted until the next move.
        ws.ui.scroll_x_seconds = 1.5;
        ws.clear_hover_gain();
        assert_eq!(ws.ui.hover_gain, None);
        // The next pointer move over the line re-establishes it.
        hover_on_line(&mut ws);
        assert_eq!(ws.ui.hover_gain, Some(audio_view));
        // Zooming (through the real zoom_request path) clears the hover too.
        let playhead = ws.playhead_for();
        ws.zoom_request(ShellRequest::ZoomIn, playhead);
        assert_eq!(ws.ui.hover_gain, None, "zooming clears the stale hover");
        ws.zoom_request(ShellRequest::ZoomToFit, playhead);
        assert_eq!(ws.ui.hover_gain, None);
        // Moving over the re-laid-out line after the zoom highlights again.
        hover_on_line(&mut ws);
        assert_eq!(ws.ui.hover_gain, Some(audio_view));
        // A further scroll clears it again (no stale highlight after leaving
        // the pointer behind).
        ws.ui.scroll_x_seconds = 0.5;
        ws.clear_hover_gain();
        assert_eq!(ws.ui.hover_gain, None);
    }

    #[test]
    fn switching_tabs_rolls_back_a_marker_drag_live_edit() {
        let (mut ws, ids) = marker_workspace(&[("A", 2.0)]);
        ws.open_new_tab();
        ws.switch_tab(0);
        // Drag the marker from 2.0 s to 3.0 s: the move is applied live.
        ws.ruler_down_core(px(202.0), px(10.0), false);
        ws.ruler_move_core(px(302.0), false);
        let moved = (3.02_f64 * 30.0).round() / 30.0;
        assert!(
            (marker_row(&mut ws, ids[0]).time - moved).abs() < 1e-9,
            "the live move landed on the frame grid"
        );
        // Switching away rolls the half drag back instead of committing it.
        ws.switch_tab(1);
        ws.switch_tab(0);
        assert_eq!(
            marker_row(&mut ws, ids[0]).time,
            2.0,
            "the half drag is rolled back"
        );
        // No undo step was recorded for the drag: the first undo removes the
        // add-marker step that came before it.
        ws.run_command_core("undo", None);
        assert!(
            timeline_of(&ws).markers.is_empty(),
            "no drag undo step sits above the add-marker step"
        );
    }

    #[test]
    fn tab_and_zoom_menus_and_marker_panel_refuse_to_open_over_modals() {
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        // The unsaved-changes panel owns the foreground.
        let _ = ws.ui.unsaved.request(PendingAction::CloseWindow, true);
        ws.open_tab_menu_core(1, 10.0, 10.0);
        assert!(ws.ui.tab_menu.is_none());
        ws.toggle_viewer_zoom_menu_core();
        assert!(!ws.ui.viewer_zoom_menu_open);
        assert!(!ws.open_marker_panel_core(ids[0]));
        ws.ui.unsaved.cancel();
        // A path dialog.
        ws.ui.dialog = Some(DialogState {
            kind: DialogKind::SaveAs,
            text: String::new(),
        });
        ws.open_tab_menu_core(1, 10.0, 10.0);
        assert!(ws.ui.tab_menu.is_none());
        ws.toggle_viewer_zoom_menu_core();
        assert!(!ws.ui.viewer_zoom_menu_open);
        ws.ui.dialog = None;
        // The export sheet.
        ws.open_export_panel();
        ws.open_tab_menu_core(1, 10.0, 10.0);
        assert!(ws.ui.tab_menu.is_none());
        ws.toggle_viewer_zoom_menu_core();
        assert!(!ws.ui.viewer_zoom_menu_open);
        // Closing an already open menu is always allowed.
        ws.ui.export_open = false;
        ws.toggle_viewer_zoom_menu_core();
        assert!(ws.ui.viewer_zoom_menu_open);
        ws.ui.export_open = true;
        ws.toggle_viewer_zoom_menu_core();
        assert!(!ws.ui.viewer_zoom_menu_open);
    }

    // ---- external termination (issue 26) --------------------------------

    #[test]
    fn clean_external_termination_lets_appkit_terminate_without_a_panel() {
        let mut ws = exit_workspace(&[false], 0);
        assert!(!ws.begin_external_termination_core());
        assert!(!ws.external_termination);
        assert!(!ws.ui.unsaved.is_open());

        // A stale prompt on a clean project is dropped and the quit proceeds.
        let mut ws = exit_workspace(&[false], 0);
        let _ = ws.ui.unsaved.request(PendingAction::NewProject, true);
        assert!(!ws.begin_external_termination_core());
        assert!(!ws.ui.unsaved.is_open());
        assert!(!ws.external_termination);
    }

    #[test]
    fn dirty_external_termination_defers_and_raises_the_quit_panel() {
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        assert!(ws.external_termination);
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::QuitApp));

        // The multi-tab rule matches ⌘Q: an inactive dirty tab is switched to
        // and asked first; nothing is lost or silently closed.
        let mut ws = exit_workspace(&[false, true], 0);
        assert!(ws.begin_external_termination_core());
        assert!(ws.external_termination);
        assert_eq!(ws.active_tab, 1, "switched to the dirty tab");
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::QuitApp));
    }

    #[test]
    fn external_termination_replaces_an_open_prompt_with_the_quit_question() {
        // The user had an "Open Project" prompt open when Dock Quit arrived:
        // the quit came last, so the same panel now asks about quitting.
        let mut ws = exit_workspace(&[true], 0);
        let _ = ws
            .ui
            .unsaved
            .request(PendingAction::OpenProject("/tmp/b.room".into()), true);
        assert!(ws.begin_external_termination_core());
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::QuitApp));
        assert!(ws.external_termination);
    }

    #[test]
    fn cancel_answers_a_deferred_external_termination_with_no() {
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        ws.cancel_unsaved_confirmation();
        assert!(!ws.ui.unsaved.is_open());
        assert!(!ws.external_termination, "the reply was sent once");
        assert!(!ws.save_as_after.is_armed());
    }

    #[test]
    fn discard_and_save_resolutions_consume_the_external_flag_on_quit() {
        // Discard: the exit is Quit and takes the external flag exactly once.
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        assert_eq!(ws.discard_pending(), DiscardOutcome::Exit(WindowExit::Quit));
        assert!(
            ws.take_external_termination(WindowExit::Quit),
            "the approved quit answers AppKit"
        );
        assert!(!ws.external_termination);
        assert!(!ws.take_external_termination(WindowExit::Quit));

        // A Close exit never consumes the external flag (it is not AppKit's
        // quit); only Quit does.
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        assert!(!ws.take_external_termination(WindowExit::Close));
        assert!(ws.external_termination);

        // Save: the pending action handed to Save is the quit; the flag
        // stays until the save continuation actually exits.
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        let action = ws.ui.unsaved.save().expect("pending action");
        assert_eq!(action, PendingAction::QuitApp);
        assert!(ws.external_termination);
        let binding = ws.current_binding();
        ws.save_as_after.arm(action, binding);
        // A save in flight / Save As dialog keeps the deferred request alive:
        // the safety net must not cancel it.
        ws.reconcile_external_termination();
        assert!(ws.external_termination);
        // Once the save is clean the exit would run through
        // `take_external_termination`; simulate that hand-off.
        let action = ws.save_as_after.take_after_save(binding).expect("armed");
        assert_eq!(action, PendingAction::QuitApp);
        assert!(ws.take_external_termination(WindowExit::Quit));
        ws.reconcile_external_termination();
        assert!(!ws.external_termination);
    }

    #[test]
    fn dropped_external_termination_flow_is_answered_no_by_the_safety_net() {
        // A tab switch / a replaced prompt / a cancelled Save As can cancel
        // the panel without an exit: the safety net answers AppKit NO so no
        // NSTerminateLater is left unanswered.
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        ws.ui.unsaved.cancel(); // e.g. clear_transient_ui on a tab switch
        assert!(ws.external_termination);
        ws.reconcile_external_termination();
        assert!(!ws.external_termination);
        assert!(!ws.ui.unsaved.is_open());

        // A prompt replaced by another request (Open/New/Close tab) cancels
        // the deferred quit right away, not left hanging.
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        ws.request_action_core(PendingAction::NewProject);
        assert!(!ws.external_termination);
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::NewProject));

        // An armed Save As continuation keeps the deferred quit alive even
        // with no panel open (the dialog is up or the save is in flight).
        let mut ws = exit_workspace(&[true], 0);
        assert!(ws.begin_external_termination_core());
        let action = ws.ui.unsaved.save().expect("pending action");
        let binding = ws.current_binding();
        ws.save_as_after.arm(action, binding);
        ws.reconcile_external_termination();
        assert!(ws.external_termination, "Save As still pending");
        ws.save_as_after.cancel();
        ws.reconcile_external_termination();
        assert!(!ws.external_termination, "aborted Save As cancels the quit");
    }

    #[test]
    fn external_termination_is_answered_no_when_a_tab_switch_drops_the_panel() {
        // The panel is open on the external quit (NSTerminateLater) and the
        // user switches tabs: the prompt is dropped by the switch, so the
        // reply NO must be sent right away (no render may run while the
        // window is minimized/occluded).
        let mut ws = exit_workspace(&[true, false], 0);
        assert!(ws.begin_external_termination_core());
        assert!(ws.external_termination);
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::QuitApp));
        ws.switch_tab(1);
        assert_eq!(ws.active_tab, 1);
        assert!(!ws.ui.unsaved.is_open());
        assert!(
            !ws.external_termination,
            "the deferred reply was answered NO by the switch"
        );
    }

    #[test]
    fn external_termination_is_answered_no_when_closing_the_active_tab_drops_the_panel() {
        let mut ws = exit_workspace(&[true, false], 0);
        assert!(ws.begin_external_termination_core());
        assert!(ws.external_termination);
        ws.close_active_tab();
        assert_eq!(ws.tabs.len(), 1);
        assert!(!ws.ui.unsaved.is_open());
        assert!(
            !ws.external_termination,
            "closing the tab answered the deferred reply NO"
        );
    }

    #[test]
    fn internal_exit_tab_switch_keeps_the_deferred_external_reply() {
        // Multi-tab external quit: Save on tab 0 completes, re-planning moves
        // to dirty tab 1 (`switch_tab_core`) and raises the quit prompt there.
        // That internal switch must not cancel the deferred AppKit reply.
        let mut ws = exit_workspace(&[true, true], 0);
        assert!(ws.begin_external_termination_core());
        assert!(ws.external_termination);
        let action = ws.ui.unsaved.save().expect("pending action");
        assert_eq!(action, PendingAction::QuitApp);
        // Tab 0 was saved (its backend is clean now): the Saved continuation
        // re-plans the quit across every tab.
        ws.backend = exit_probe(false);
        assert_eq!(ws.request_exit_core(PendingAction::QuitApp), None);
        assert_eq!(ws.active_tab, 1, "moved to the next dirty tab");
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::QuitApp));
        assert!(
            ws.external_termination,
            "the internal exit switch keeps the external reply pending"
        );
    }

    #[test]
    fn raising_the_exit_panel_cancels_an_armed_save_as_continuation() {
        let mut ws = exit_workspace(&[true], 0);
        let origin = ws.current_binding();
        ws.save_as_after.arm(PendingAction::NewProject, origin);
        ws.ui.dialog = Some(DialogState {
            kind: DialogKind::SaveAs,
            text: "/tmp/x.room".into(),
        });
        assert!(!ws.on_window_should_close_core());
        assert!(ws.ui.dialog.is_none());
        assert!(!ws.save_as_after.is_armed_for(origin));
        assert_eq!(ws.ui.unsaved.pending(), Some(&PendingAction::CloseWindow));

        // Replacing an open dialog with a New/Open/Close prompt does the same.
        let mut ws = exit_workspace(&[true], 0);
        let origin = ws.current_binding();
        ws.save_as_after.arm(PendingAction::NewProject, origin);
        ws.ui.dialog = Some(DialogState {
            kind: DialogKind::SaveAs,
            text: "/tmp/y.room".into(),
        });
        ws.request_action_core(PendingAction::OpenProject("/tmp/b.room".into()));
        assert!(ws.ui.dialog.is_none());
        assert!(!ws.save_as_after.is_armed_for(origin));
    }
    /// A workspace over a real editor session with the given markers
    /// (`(name, seconds)`), a 10-second visible timeline at 100 px/s on a
    /// 1000 px-wide ruler, and no clips.
    fn marker_workspace(markers: &[(&str, f64)]) -> (Workspace, Vec<editroom_editor::MarkerId>) {
        let mut editor = editroom_editor::Editor::empty();
        // A 5 s solid gives the project a duration wider than the markers,
        // so `seek` is not clamped to 0 when a marker is clicked.
        editor.add_solid(0.0).expect("solid");
        let ids: Vec<editroom_editor::MarkerId> = markers
            .iter()
            .map(|(name, t)| editor.add_marker(*t, *name).expect("marker").id)
            .collect();
        let backend = BackendHandle::new(Box::new(crate::backend::EditorBackend::new(editor)));
        let mut ui = UiState::new();
        ui.zoom_seconds = Some(10.0);
        *ui.ruler_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(1000.0), px(26.0)),
        });
        *ui.lane_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(0.0), px(26.0)),
            size: gpui::size(px(1000.0), px(300.0)),
        });
        let ws = Workspace {
            backend,
            ui,
            focus_handle: None,
            drag: DragState::None,
            seen_backend_status: None,
            save_as_after: SaveAsFlow::default(),
            settings_stamp: None,
            tabs: vec![TabSlot {
                id: 1,
                backend: None,
                ui: None,
                title: "Untitled".into(),
                dirty: false,
            }],
            active_tab: 0,
            next_tab_id: 2,
            tab_generation: 1,
            shown_lut_clip: None,
            close_hook_installed: false,
            window_handle: None,
            pending_exit: None,
            external_termination: false,
            activation_observer: None,
        };
        (ws, ids)
    }

    fn press_key(ws: &mut Workspace, key: &str) {
        let keystroke = gpui::Keystroke {
            modifiers: gpui::Modifiers::default(),
            key: key.to_string(),
            key_char: (key.chars().count() == 1).then(|| key.to_string()),
        };
        ws.handle_key_core(&keystroke, None, None);
    }

    fn marker_row(ws: &mut Workspace, id: editroom_editor::MarkerId) -> editroom_editor::MarkerRow {
        ws.backend
            .with(|backend| backend.timeline())
            .and_then(|timeline| timeline.markers.into_iter().find(|m| m.id == id))
            .expect("marker exists")
    }

    fn marker_names(ws: &mut Workspace) -> Vec<String> {
        ws.backend
            .with(|backend| backend.timeline())
            .map(|timeline| timeline.markers.into_iter().map(|m| m.name).collect())
            .unwrap_or_default()
    }

    #[test]
    fn clicking_a_marker_opens_the_marker_panel_and_seeks() {
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        // Ruler x = 2.0 s * 100 px/s = 200; hit box starts 4 px left.
        ws.ruler_down_core(px(202.0), px(10.0), false);
        assert!(matches!(
            ws.drag,
            DragState::Marker {
                id,
                moved: false,
                ..
            } if id == ids[0]
        ));
        ws.ruler_up_core();
        assert_eq!(ws.ui.editing_marker, Some(ids[0]));
        assert_eq!(ws.ui.selected_marker, Some(ids[0]));
        assert_eq!(ws.ui.marker_name, "Cue");
        assert_eq!(ws.ui.text_focus, TextFocus::MarkerName);
        let position = ws.backend.snapshot().transport.position;
        assert!((position - 2.0).abs() < 1e-9, "click seeks to the marker");
    }

    #[test]
    fn add_marker_shell_request_opens_the_existing_markers_panel() {
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        let snapshot = ws.backend.snapshot();
        ws.handle_shell_core(ShellRequest::EditMarker(ids[0]), &snapshot, None);
        assert_eq!(ws.ui.editing_marker, Some(ids[0]));
        assert_eq!(ws.ui.marker_name, "Cue");
        assert_eq!(ws.ui.text_focus, TextFocus::MarkerName);
        assert!(ws.ui.status.is_none(), "no unsupported-editing toast");
    }

    #[test]
    fn dragging_a_marker_snaps_and_is_one_undo_step() {
        let (mut ws, ids) = marker_workspace(&[("A", 2.0), ("B", 3.0)]);
        ws.backend.with(|backend| backend.seek(4.5));
        ws.ruler_down_core(px(202.0), px(10.0), false);
        // Under the 3 px threshold: not a drag yet.
        ws.ruler_move_core(px(204.0), false);
        assert!(matches!(ws.drag, DragState::Marker { moved: false, .. }));
        assert_eq!(marker_row(&mut ws, ids[0]).time, 2.0);
        // Past 3 px at 2.06 s: the marker's own time is not a snap target,
        // so it lands on the frame grid instead of sticking at 2.0 s.
        ws.ruler_move_core(px(206.0), false);
        assert!(matches!(ws.drag, DragState::Marker { moved: true, .. }));
        let frame = (2.06_f64 * 30.0).round() / 30.0;
        assert!((marker_row(&mut ws, ids[0]).time - frame).abs() < 1e-9);
        // Within 6 px of the other marker (3.0 s): snaps to it.
        ws.ruler_move_core(px(302.0), false);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 3.0);
        // Free move to 3.5 s (frame grid).
        ws.ruler_move_core(px(350.0), false);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 3.5);
        // Within 6 px of the playhead (4.5 s): snaps to the playhead.
        ws.ruler_move_core(px(449.0), false);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 4.5);
        ws.ruler_up_core();
        assert_eq!(marker_row(&mut ws, ids[0]).time, 4.5);
        assert_eq!(marker_row(&mut ws, ids[1]).time, 3.0, "B did not move");
        // One undo for the whole drag.
        ws.run_command_core("undo", None);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 2.0);
        ws.run_command_core("redo", None);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 4.5);
    }

    #[test]
    fn marker_drag_released_over_the_lanes_finishes_once_and_commits_live() {
        let (mut ws, ids) = marker_workspace(&[("A", 2.0), ("B", 4.0)]);
        // A ruler-started drag crossing into the lanes is released through
        // lanes_up_core (wire's up-out path); it must finish the marker
        // drag, commit the live edit, and leave the following root up a
        // no-op.
        ws.ruler_down_core(px(202.0), px(10.0), false);
        ws.ruler_move_core(px(350.0), false);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 3.5);
        ws.lanes_up_core(px(350.0), px(100.0));
        assert!(matches!(ws.drag, DragState::None));
        ws.root_mouse_up_core(px(350.0), px(100.0));
        assert_eq!(marker_row(&mut ws, ids[0]).time, 3.5);
        ws.run_command_core("undo", None);
        assert_eq!(
            marker_row(&mut ws, ids[0]).time,
            2.0,
            "one undo step for the whole drag"
        );
        // Released outside the ruler and lanes, the root up finishes it.
        ws.ruler_down_core(px(202.0), px(10.0), false);
        ws.ruler_move_core(px(350.0), false);
        ws.root_mouse_up_core(px(350.0), px(500.0));
        assert!(matches!(ws.drag, DragState::None));
        assert_eq!(marker_row(&mut ws, ids[0]).time, 3.5);
        ws.run_command_core("undo", None);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 2.0);
    }

    #[test]
    fn marker_drag_without_snapping_lands_on_the_frame_grid() {
        let (mut ws, ids) = marker_workspace(&[("A", 2.0)]);
        ws.ui.snapping = false;
        ws.ruler_down_core(px(202.0), px(10.0), false);
        ws.ruler_move_core(px(302.0), false);
        ws.ruler_up_core();
        let expected = (3.02_f64 * 30.0).round() / 30.0;
        assert!((marker_row(&mut ws, ids[0]).time - expected).abs() < 1e-9);
    }

    #[test]
    fn marker_panel_renames_tints_deletes_and_switches_rows() {
        let (mut ws, ids) = marker_workspace(&[("Marker 1", 2.0), ("Marker 2", 4.0)]);
        ws.ruler_down_core(px(202.0), px(10.0), false);
        ws.ruler_up_core();
        assert_eq!(ws.ui.editing_marker, Some(ids[0]));
        // Clear the seeded name and type a new one through the key handler.
        for _ in 0.."Marker 1".len() {
            press_key(&mut ws, "backspace");
        }
        for ch in "Intro".chars() {
            press_key(&mut ws, &ch.to_string());
        }
        assert_eq!(marker_names(&mut ws)[0], "Intro");
        // Live: the whole typing session is one undo step, and the field
        // follows the document when undo restores the old name.
        ws.run_command_core("undo", None);
        assert_eq!(marker_names(&mut ws)[0], "Marker 1");
        assert_eq!(ws.ui.marker_name, "Marker 1");
        ws.run_command_core("redo", None);
        assert_eq!(marker_names(&mut ws)[0], "Intro");
        assert_eq!(ws.ui.marker_name, "Intro");
        // Esc closes the panel; the marker stays selected for ⌫.
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.selected_marker, Some(ids[0]));
        // A closed rename starts a new live step.
        assert!(ws.open_marker_panel_core(ids[0]));
        assert_eq!(ws.ui.marker_name, "Intro");
        press_key(&mut ws, "!");
        assert_eq!(marker_names(&mut ws)[0], "Intro!");
        ws.run_command_core("undo", None);
        assert_eq!(marker_names(&mut ws)[0], "Intro");
        assert_eq!(ws.ui.marker_name, "Intro");
        // Tint: one undo step; the panel stays open on the marker.
        ws.set_marker_tint_core(5);
        assert_eq!(
            marker_row(&mut ws, ids[0]).tint,
            editroom_project::MarkerTint::Red
        );
        ws.run_command_core("undo", None);
        assert_eq!(
            marker_row(&mut ws, ids[0]).tint,
            editroom_project::MarkerTint::Yellow
        );
        // Clicking the second row seeks to it and switches the panel.
        let snapshot = ws.backend.snapshot();
        let second = snapshot
            .timeline
            .markers
            .iter()
            .find(|m| m.name == "Marker 2")
            .expect("row")
            .id;
        assert!(ws.select_marker_row_core(second));
        assert_eq!(ws.ui.editing_marker, Some(ids[1]));
        assert_eq!(ws.ui.marker_name, "Marker 2");
        assert!((ws.backend.snapshot().transport.position - 4.0).abs() < 1e-9);
        // Delete closes the panel and removes the marker; undo brings it back.
        ws.delete_marker_core(ids[1]);
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.selected_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(marker_names(&mut ws), vec!["Intro".to_string()]);
        ws.run_command_core("undo", None);
        assert_eq!(marker_names(&mut ws).len(), 2);
    }

    #[test]
    fn marker_rename_commits_itself_after_800ms_idle_and_next_typing_starts_a_new_step() {
        use std::time::Duration;
        let (mut ws, ids) = marker_workspace(&[("Marker 1", 2.0)]);
        assert!(ws.open_marker_panel_core(ids[0]));
        assert_eq!(ws.ui.marker_live_edit_at, None);
        // Typing renames live and arms the idle commit.
        press_key(&mut ws, "X");
        assert_eq!(marker_names(&mut ws)[0], "Marker 1X");
        let at = ws.ui.marker_live_edit_at.expect("rename timestamp");
        assert!(
            !ws.tick_marker_idle_commit(at + Duration::from_millis(799)),
            "not yet: 799 ms is under the 0.8 s idle"
        );
        assert_eq!(ws.ui.marker_live_edit_at, Some(at));
        // Another keystroke resets the timer and stays in the same live step.
        press_key(&mut ws, "Y");
        assert_eq!(marker_names(&mut ws)[0], "Marker 1XY");
        let at2 = ws.ui.marker_live_edit_at.expect("new rename timestamp");
        assert!(!ws.tick_marker_idle_commit(at2 + Duration::from_millis(799)));
        assert!(
            ws.tick_marker_idle_commit(at2 + Duration::from_millis(800)),
            "0.8 s of quiet commits the live step"
        );
        assert_eq!(ws.ui.marker_live_edit_at, None);
        assert_eq!(
            ws.ui.editing_marker,
            Some(ids[0]),
            "the panel stays open after the idle commit"
        );
        // Typing again opens a new undo step: undo removes only the last
        // session, a second undo removes the first.
        press_key(&mut ws, "Z");
        assert_eq!(marker_names(&mut ws)[0], "Marker 1XYZ");
        ws.run_command_core("undo", None);
        assert_eq!(marker_names(&mut ws)[0], "Marker 1XY");
        assert_eq!(ws.ui.marker_name, "Marker 1XY");
        ws.run_command_core("undo", None);
        assert_eq!(marker_names(&mut ws)[0], "Marker 1");
        assert_eq!(ws.ui.marker_name, "Marker 1");
        // A closed panel clears the timestamp, so the tick is a no-op.
        press_key(&mut ws, "Q");
        assert!(ws.ui.marker_live_edit_at.is_some());
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.marker_live_edit_at, None);
        let now = std::time::Instant::now() + Duration::from_secs(5);
        assert!(!ws.tick_marker_idle_commit(now));
    }

    #[test]
    fn escape_closes_the_marker_panel_first_and_clicking_elsewhere_closes_it() {
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        assert!(ws.open_marker_panel_core(ids[0]));
        // With the keyboard elsewhere, Esc still closes the panel and does
        // not run a command (the marker and its selection stay).
        ws.ui.text_focus = TextFocus::None;
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.selected_marker, Some(ids[0]));
        assert_eq!(marker_names(&mut ws), vec!["Cue".to_string()]);
        // A click inside the panel keeps it; one elsewhere closes it.
        assert!(ws.open_marker_panel_core(ids[0]));
        *ws.ui.marker_panel_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(500.0), px(300.0)),
            size: gpui::size(px(290.0), px(200.0)),
        });
        ws.root_mouse_down_core(px(520.0), px(320.0));
        assert_eq!(ws.ui.editing_marker, Some(ids[0]));
        ws.root_mouse_down_core(px(20.0), px(20.0));
        assert_eq!(ws.ui.editing_marker, None);
        // ⌫ on the still-selected marker deletes it and clears the selection.
        press_key(&mut ws, "backspace");
        assert!(marker_names(&mut ws).is_empty());
        assert_eq!(ws.ui.selected_marker, None);
    }

    #[test]
    fn undo_that_removes_the_edited_marker_closes_the_panel() {
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        assert!(ws.open_marker_panel_core(ids[0]));
        ws.run_command_core("undo", None);
        assert!(marker_names(&mut ws).is_empty());
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.selected_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
    }
    #[test]
    fn opening_a_dialog_export_or_panel_closes_the_marker_panel() {
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        let snapshot = ws.backend.snapshot();
        *ws.ui.marker_panel_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(10.0), px(10.0)),
            size: gpui::size(px(290.0), px(100.0)),
        });
        assert!(ws.open_marker_panel_core(ids[0]));
        ws.handle_shell_core(ShellRequest::OpenProject, &snapshot, None);
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::DialogPath);
        assert!(ws.ui.marker_name.is_empty());
        assert!(
            ws.ui.marker_panel_bounds.lock().unwrap().is_none(),
            "closing drops the stale panel bounds"
        );
        // The export sheet moves focus to its path field the same way.
        ws.ui.dialog = None;
        assert!(ws.open_marker_panel_core(ids[0]));
        ws.open_export_panel();
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::ExportPath);
        // Any other focus move closes the panel too.
        ws.ui.export_open = false;
        assert!(ws.open_marker_panel_core(ids[0]));
        ws.set_text_focus_core(TextFocus::Search);
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::Search);
        // A splitter band occludes the root hitbox: pressing it closes the
        // marker panel too.
        ws.drag = DragState::None;
        ws.ui.text_focus = TextFocus::None;
        assert!(ws.open_marker_panel_core(ids[0]));
        ws.splitter_down_core(true, 5.0, 5.0);
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
    }

    #[test]
    fn marker_drag_over_root_respects_the_platform_snap_modifier() {
        let (mut ws, ids) = marker_workspace(&[("A", 2.0), ("B", 3.0)]);
        ws.ruler_down_core(px(202.0), px(10.0), false);
        // ⌘ (platform) suppresses snapping: 3.02 s lands on the 30 fps grid,
        // not on B at 3.0 s.
        assert!(ws.root_mouse_move_core(302.0, 10.0, 700.0, true));
        let frame = (3.02_f64 * 30.0).round() / 30.0;
        assert!((marker_row(&mut ws, ids[0]).time - frame).abs() < 1e-9);
        // Without the modifier the same pointer position snaps to B.
        assert!(ws.root_mouse_move_core(302.0, 10.0, 700.0, false));
        assert_eq!(marker_row(&mut ws, ids[0]).time, 3.0);
        ws.root_mouse_up_core(px(302.0), px(10.0));
        assert!(matches!(ws.drag, DragState::None));
    }

    #[test]
    fn script_drag_marker_refuses_short_moves_and_wrong_hits() {
        let (mut ws, ids) = marker_workspace(&[("Marker 1", 2.0), ("B", 2.06)]);
        // Moving less than the 3 px drag threshold is refused (it would turn
        // into a click that opens the panel).
        let error = ws.script_drag_marker(0, 2.01).unwrap_err();
        assert!(error.contains("threshold"), "{error}");
        assert_eq!(marker_row(&mut ws, ids[0]).time, 2.0);
        assert!(matches!(ws.drag, DragState::None));
        assert_eq!(ws.ui.editing_marker, None);
        // Marker B's flag (2.0667 s) covers the press point for marker 0:
        // the script refuses instead of dragging the wrong marker.
        let error = ws.script_drag_marker(0, 3.0).unwrap_err();
        assert!(error.contains("another marker"), "{error}");
        assert_eq!(marker_row(&mut ws, ids[0]).time, 2.0);
        assert!((marker_row(&mut ws, ids[1]).time - 62.0 / 30.0).abs() < 1e-9);
        assert!(matches!(ws.drag, DragState::None));
        assert_eq!(ws.ui.editing_marker, None);
        // A clear drag still moves the marker and is one undo step.
        let (mut ws, ids) = marker_workspace(&[("A", 2.0)]);
        ws.script_drag_marker(0, 3.0).expect("drag");
        assert_eq!(marker_row(&mut ws, ids[0]).time, 3.0);
        assert_eq!(ws.ui.editing_marker, None);
        ws.run_command_core("undo", None);
        assert_eq!(marker_row(&mut ws, ids[0]).time, 2.0);
    }

    #[test]
    fn library_add_keys_and_lanes_zones_run_the_add_commands() {
        // The command ids the header Text/Solid and +Video/+Audio zones use.
        assert_eq!(crate::library::library_add_command(false), "addText");
        assert_eq!(crate::library::library_add_command(true), "addSolid");
        assert_eq!(add_track_command(false), "addVideoTrack");
        assert_eq!(add_track_command(true), "addAudioTrack");
        for id in [
            crate::library::library_add_command(false),
            crate::library::library_add_command(true),
            add_track_command(false),
            add_track_command(true),
        ] {
            assert!(
                editroom_editor::commands::find(editroom_editor::CommandId(id)).is_some(),
                "{id} is in the command table"
            );
        }

        // Running those commands through the same path the buttons use adds
        // a text clip, a solid clip, and a video/audio track.
        let mut ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        ws.run_command_core("addText", None);
        let timeline = timeline_of(&ws);
        assert_eq!(timeline.clips.len(), 1);
        assert_eq!(timeline.clips[0].kind, editroom_project::ClipKind::Text);
        ws.run_command_core("addSolid", None);
        let timeline = timeline_of(&ws);
        assert_eq!(timeline.clips.len(), 2);
        assert!(
            timeline
                .clips
                .iter()
                .any(|clip| clip.kind == editroom_project::ClipKind::Solid)
        );

        // Clicking the +Video and +Audio strips in the lanes (HitTarget::
        // NewVideoTrack / NewAudioTrack) runs the matching add-track command.
        let mut ws = timeline_workspace("new-track-zones");
        let before = timeline_of(&ws);
        let video_count = before
            .tracks
            .iter()
            .filter(|track| track.kind == editroom_project::TrackKind::Video)
            .count();
        let audio_count = before
            .tracks
            .iter()
            .filter(|track| track.kind == editroom_project::TrackKind::Audio)
            .count();
        let geometry = ws.geometry_for(&before, 800.0);
        let video_y = (geometry.new_video_zone_y + 13.0) as f32;
        // A press that moves away before release is not a click: no track.
        ws.lanes_down_core(px(100.0), px(video_y), false, false);
        ws.lanes_move_core(px(150.0), px(video_y), false, false);
        ws.lanes_up_core(px(150.0), px(video_y));
        assert_eq!(
            timeline_of(&ws),
            before,
            "dragging from the new-track strip does not add a track"
        );
        // A click (press and release without moving) adds the track.
        ws.lanes_down_core(px(100.0), px(video_y), false, false);
        ws.lanes_up_core(px(100.0), px(video_y));
        let added_video = timeline_of(&ws);
        assert_eq!(
            added_video
                .tracks
                .iter()
                .filter(|track| track.kind == editroom_project::TrackKind::Video)
                .count(),
            video_count + 1
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "one undo step for the new track");

        let geometry = ws.geometry_for(&before, 800.0);
        let audio_y = (geometry.new_audio_zone_y + 13.0) as f32;
        ws.lanes_down_core(px(100.0), px(audio_y), false, false);
        ws.lanes_up_core(px(100.0), px(audio_y));
        let added_audio = timeline_of(&ws);
        assert_eq!(
            added_audio
                .tracks
                .iter()
                .filter(|track| track.kind == editroom_project::TrackKind::Audio)
                .count(),
            audio_count + 1
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);
    }

    #[test]
    fn track_header_keys_toggle_their_switches_in_one_step() {
        let mut ws = timeline_workspace("track-switch");
        let view = view_track_views(&ws);
        let video_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Video)
            .expect("video track")
            .id;
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .expect("audio track")
            .id;
        let before = timeline_of(&ws);

        // M (audio): mute one audio track, one undo step.
        ws.track_switch_core(audio_view, editroom_editor::TrackSwitch::Muted, true);
        let muted = timeline_of(&ws);
        assert_eq!(
            muted
                .tracks
                .iter()
                .filter(|track| track.kind == editroom_project::TrackKind::Audio && track.muted)
                .count(),
            1
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "one undo step only");

        // S (audio): solo.
        ws.track_switch_core(audio_view, editroom_editor::TrackSwitch::Solo, true);
        assert!(
            timeline_of(&ws)
                .tracks
                .iter()
                .any(|track| track.kind == editroom_project::TrackKind::Audio && track.solo)
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        // Lock (both kinds): locks the track.
        ws.track_switch_core(video_view, editroom_editor::TrackSwitch::Locked, true);
        assert!(
            timeline_of(&ws)
                .tracks
                .iter()
                .any(|track| track.kind == editroom_project::TrackKind::Video && track.locked)
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        // Eye (video): hides the video track.
        ws.track_switch_core(video_view, editroom_editor::TrackSwitch::Hidden, true);
        assert!(
            timeline_of(&ws)
                .tracks
                .iter()
                .any(|track| track.kind == editroom_project::TrackKind::Video && track.hidden)
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        // A wrong-kind switch is refused by the editor: logged + toasted,
        // nothing changes, and the next successful edit clears the toast.
        ws.track_switch_core(audio_view, editroom_editor::TrackSwitch::Hidden, true);
        assert_eq!(timeline_of(&ws), before);
        assert!(ws.ui.status.is_some(), "the refusal is shown as a toast");
        ws.track_switch_core(audio_view, editroom_editor::TrackSwitch::Muted, true);
        assert!(ws.ui.status.is_none(), "a later pure edit clears the toast");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);
    }

    #[test]
    fn gain_pill_drag_math_clamps_rounds_and_ignores_a_click() {
        // Dragging sideways: 0.15 dB/pt from the start value; the gesture's
        // 3 pt minimum leaves a plain click unchanged.
        assert_eq!(track_gain_drag_db(0.0, 0.0), 0.0);
        assert_eq!(track_gain_drag_db(0.0, 2.0), 0.0);
        assert_eq!(track_gain_drag_db(0.0, -2.0), 0.0);
        // 5 pt × 0.15 = 0.75 dB → 0.8 dB (rounded to 0.1).
        assert_eq!(track_gain_drag_db(0.0, 5.0), 0.8);
        assert_eq!(track_gain_drag_db(0.0, 20.0), 3.0);
        assert_eq!(track_gain_drag_db(-6.0, -20.0), -9.0);
        // Clamped to the original's −60…+12 dB.
        assert_eq!(track_gain_drag_db(0.0, 10_000.0), 12.0);
        assert_eq!(track_gain_drag_db(0.0, -10_000.0), -60.0);
        assert_eq!(track_gain_drag_db(11.5, 100.0), 12.0);
        assert_eq!(track_gain_drag_db(-59.8, -100.0), -60.0);
    }

    #[test]
    fn gain_pill_commits_once_on_release_and_undoes_in_one_step() {
        let mut ws = timeline_workspace("track-gain");
        let view = view_track_views(&ws);
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .expect("audio track")
            .id;
        let before = timeline_of(&ws);

        // A click (no drag) commits nothing.
        ws.finish_track_gain_drag(audio_view, 0.0, 0.0);
        assert_eq!(timeline_of(&ws), before);
        assert!(ws.ui.track_gain_preview.is_none());

        // A drag previews the level in the header and commits it on release.
        ws.ui.track_gain_preview = Some(state::TrackGainPreview {
            track: audio_view,
            gain_db: -6.0,
        });
        ws.finish_track_gain_drag(audio_view, 0.0, -6.0);
        assert!(ws.ui.track_gain_preview.is_none());
        let after = timeline_of(&ws);
        assert!(
            after
                .tracks
                .iter()
                .any(|track| track.kind == editroom_project::TrackKind::Audio
                    && (track.gain_db + 6.0).abs() < 1e-9),
            "the dragged track holds -6 dB"
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "one undo step for the drag");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);
    }

    #[test]
    fn hovering_the_gain_line_highlights_it_and_double_click_resets_to_zero() {
        let mut ws = timeline_workspace("gain-hover");
        let before = timeline_of(&ws);
        let geometry = ws.geometry_for(&before, 800.0);
        let audio = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Audio)
            .expect("audio clip")
            .clone();
        let video = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Video)
            .expect("video clip")
            .clone();
        let rect = geometry.clip_rect(&audio).expect("audio rect");
        let x = (rect.x + rect.width / 2.0) as f32;
        let y_off =
            |norm: f64| -> f32 { (rect.y + norm * rect.height - INTERACTION_RULER_HEIGHT) as f32 };
        let audio_view = ws
            .backend
            .with(|backend| backend.clip_view_id(audio.id))
            .expect("audio view id");
        let line = editroom_editor::interaction::gain_norm(audio.gain_db);

        // Idle hover over the gain line highlights that clip; the clip body
        // elsewhere does not.
        ws.lanes_move_core(px(x), px(y_off(line)), false, false);
        assert_eq!(ws.ui.hover_gain, Some(audio_view));
        ws.lanes_move_core(px(x), px(y_off(0.8)), false, false);
        assert_eq!(ws.ui.hover_gain, None);
        // Moving off the line onto the video clip clears it as well.
        ws.lanes_move_core(px(x), px(y_off(line)), false, false);
        assert_eq!(ws.ui.hover_gain, Some(audio_view));
        let vrect = geometry.clip_rect(&video).expect("video rect");
        ws.lanes_move_core(
            px((vrect.x + vrect.width / 2.0) as f32),
            px((vrect.y + vrect.height / 2.0 - INTERACTION_RULER_HEIGHT) as f32),
            false,
            false,
        );
        assert_eq!(ws.ui.hover_gain, None);
        // While a drag is active there is no hover highlight.
        ws.drag = DragState::Marquee {
            start: (0.0, 0.0),
            base: Vec::new(),
            extend: false,
        };
        ws.lanes_move_core(px(x), px(y_off(line)), false, false);
        assert_eq!(ws.ui.hover_gain, None);
        ws.drag = DragState::None;

        // Set -6 dB, select the video clip, then double-click the gain line:
        // the gain resets to 0 dB in one undo step and the selection stays.
        ws.backend
            .with(|backend| backend.set_clip_gain(audio.id, -6.0))
            .expect("set gain");
        ws.backend
            .with(|backend| backend.set_selection(vec![video.id]));
        let y_neg = y_off(editroom_editor::interaction::gain_norm(-6.0));
        ws.lanes_down_clicks_core(px(x), px(y_neg), true, false, 2);
        assert!(
            matches!(ws.drag, DragState::None),
            "a double-click does not start a drag"
        );
        assert_eq!(
            ws.backend.with(|backend| backend.selection()),
            vec![video.id],
            "a double-click leaves the selection alone"
        );
        let after = timeline_of(&ws);
        assert_eq!(
            after
                .clips
                .iter()
                .find(|c| c.id == audio.id)
                .unwrap()
                .gain_db,
            0.0
        );
        ws.backend.with(|backend| backend.undo());
        assert!(
            (timeline_of(&ws)
                .clips
                .iter()
                .find(|c| c.id == audio.id)
                .unwrap()
                .gain_db
                + 6.0)
                .abs()
                < 1e-9,
            "one undo step restores -6 dB"
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "the reset is a single step");
        // A single click still starts a gain drag (no reset).
        ws.lanes_down_core(px(x), px(y_neg), false, false);
        assert!(matches!(ws.drag, DragState::Gain { .. }));
        ws.lanes_up_core(px(x), px(y_neg));
    }

    #[test]
    fn fade_and_gain_drags_create_value_bubbles_with_the_pointer_anchor() {
        let mut ws = timeline_workspace("drag-bubble");
        let before = timeline_of(&ws);
        let geometry = ws.geometry_for(&before, 800.0);
        let video = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Video)
            .expect("video clip")
            .clone();
        let audio = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Audio)
            .expect("audio clip")
            .clone();
        let vrect = geometry.clip_rect(&video).expect("video rect");
        let arect = geometry.clip_rect(&audio).expect("audio rect");
        let x_at = |t: f64| geometry.x(t) as f32;

        // Fade-in drag: the bubble shows the dragged fade's length in
        // seconds, anchored at the pointer.
        // The press alone shows no bubble (original sets `bubble` only in
        // `mouseDragged`); the first move produces it with the pointer
        // anchor.
        let hx = editroom_editor::interaction::fade_handle_x(&geometry, &video, vrect, true) as f32;
        let vy = (vrect.y + 6.0 - INTERACTION_RULER_HEIGHT) as f32;
        ws.lanes_down_core(px(hx), px(vy), false, false);
        assert!(!ws.ui.drag_bubble_moved);
        let view = ws.backend.snapshot();
        let content = crate::timeline::lanes::lanes_content(
            &view.timeline,
            &view.captions,
            &ws.ui,
            800.0,
            0.0,
        );
        assert!(content.bubble.is_none(), "no bubble on mouse-down");
        ws.lanes_move_core(px(x_at(1.2)), px(vy), false, false);
        assert_eq!(ws.ui.fade_drag_in, Some(true));
        assert!(ws.ui.drag_bubble_moved);
        let view = ws.backend.snapshot();
        let content = crate::timeline::lanes::lanes_content(
            &view.timeline,
            &view.captions,
            &ws.ui,
            800.0,
            0.0,
        );
        let bubble = content.bubble.clone().expect("fade bubble");
        assert_eq!(bubble.text, "1.20s");
        assert_eq!(bubble.offset_x, 0.0);
        assert_eq!(bubble.anchor, ws.ui.pointer.expect("pointer"));
        ws.lanes_up_core(px(x_at(1.2)), px(vy));
        assert!(ws.ui.fade_drag_in.is_none());
        assert!(!ws.ui.drag_bubble_moved);
        let view = ws.backend.snapshot();
        let content = crate::timeline::lanes::lanes_content(
            &view.timeline,
            &view.captions,
            &ws.ui,
            800.0,
            0.0,
        );
        assert!(content.bubble.is_none(), "the bubble disappears on release");

        // Gain drag: formatDB text anchored 12 pt right of the pointer; also
        // no bubble until the drag moves.
        let ax = (arect.x + arect.width / 2.0) as f32;
        let y0 = (arect.y + editroom_editor::interaction::gain_norm(audio.gain_db) * arect.height
            - INTERACTION_RULER_HEIGHT) as f32;
        let y1 = (arect.y + 0.61 * arect.height - INTERACTION_RULER_HEIGHT) as f32;
        ws.lanes_down_core(px(ax), px(y0), false, false);
        let view = ws.backend.snapshot();
        let content = crate::timeline::lanes::lanes_content(
            &view.timeline,
            &view.captions,
            &ws.ui,
            800.0,
            0.0,
        );
        assert!(content.bubble.is_none(), "no gain bubble on mouse-down");
        ws.lanes_move_core(px(ax), px(y1), false, false);
        let view = ws.backend.snapshot();
        let content = crate::timeline::lanes::lanes_content(
            &view.timeline,
            &view.captions,
            &ws.ui,
            800.0,
            0.0,
        );
        let bubble = content.bubble.clone().expect("gain bubble");
        assert_eq!(bubble.text, "−30.0 dB");
        assert_eq!(bubble.offset_x, 12.0);
        assert_eq!(bubble.anchor, ws.ui.pointer.expect("pointer"));
        // Dragging out of the lanes keeps the drag and bubble following the
        // pointer through the root handler (values clamp, the bubble's rect
        // is clamped to the canvas when drawn).
        let before_pointer = ws.ui.pointer;
        assert!(ws.follow_lanes_drag_outside(900.0, 900.0, false));
        assert_ne!(ws.ui.pointer, before_pointer, "the pointer follows outside");
        assert!(ws.ui.gain_preview.is_some());
        ws.lanes_up_core(px(ax), px(y1));
        assert!(ws.ui.gain_preview.is_none());
    }

    #[test]
    fn gain_pill_click_opens_a_text_edit_that_parses_clamps_commits_and_cancels() {
        // Text parsing (original GainPill.commit): commas become dots, the
        // real minus becomes '-', everything else is dropped, the result is
        // rounded to 0.1 dB and clamped to −60…+12.
        assert_eq!(parse_track_gain_text("-6"), Some(-6.0));
        assert_eq!(parse_track_gain_text("−3.5"), Some(-3.5));
        assert_eq!(parse_track_gain_text("1,25"), Some(1.3));
        assert_eq!(parse_track_gain_text(" +3.04 dB "), Some(3.0));
        assert_eq!(parse_track_gain_text("100"), Some(12.0));
        assert_eq!(parse_track_gain_text("-100"), Some(-60.0));
        assert_eq!(parse_track_gain_text(""), None);
        assert_eq!(parse_track_gain_text("abc"), None);
        assert_eq!(parse_track_gain_text("-"), None);
        // The prefill: "-60" at the floor, one decimal otherwise.
        assert_eq!(track_gain_edit_text(-60.0), "-60");
        assert_eq!(track_gain_edit_text(-59.5), "-60");
        assert_eq!(track_gain_edit_text(-3.5), "-3.5");
        assert_eq!(track_gain_edit_text(6.0), "6.0");

        let mut ws = timeline_workspace("gain-pill-edit");
        let view = view_track_views(&ws);
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .expect("audio track")
            .id;
        let before = timeline_of(&ws);
        let gain_of = |ws: &mut Workspace| {
            timeline_of(ws)
                .tracks
                .iter()
                .find(|track| track.kind == editroom_project::TrackKind::Audio)
                .map(|track| track.gain_db)
                .unwrap_or(f64::NAN)
        };
        let start_edit = |ws: &mut Workspace| {
            ws.drag = DragState::TrackGain {
                track: audio_view,
                start_x: 100.0,
                start_db: gain_of(ws),
            };
            ws.ui.track_gain_preview = Some(state::TrackGainPreview {
                track: audio_view,
                gain_db: gain_of(ws),
            });
            ws.root_mouse_up_core(px(100.0), px(0.0));
            assert!(matches!(ws.drag, DragState::None));
            assert_eq!(ws.ui.text_focus, TextFocus::TrackGain);
        };

        // A click (inside the 3 pt drag slop) opens the text field seeded
        // with the current value; typing a number and Enter commits it.
        start_edit(&mut ws);
        assert_eq!(ws.ui.track_gain_edit, Some((audio_view, "0.0".to_string())));
        for _ in 0..3 {
            press_key(&mut ws, "backspace");
        }
        for ch in "−3.5".chars() {
            press_key(&mut ws, &ch.to_string());
        }
        assert_eq!(
            ws.ui
                .track_gain_edit
                .as_ref()
                .map(|(_, text)| text.as_str()),
            Some("−3.5")
        );
        press_key(&mut ws, "enter");
        assert!(ws.ui.track_gain_edit.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert!((gain_of(&mut ws) + 3.5).abs() < 1e-9);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "one undo step");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        // Esc cancels: nothing changes.
        start_edit(&mut ws);
        for _ in 0..3 {
            press_key(&mut ws, "backspace");
        }
        press_key(&mut ws, "6");
        press_key(&mut ws, "escape");
        assert!(ws.ui.track_gain_edit.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(timeline_of(&ws), before);
        assert_eq!(gain_of(&mut ws), 0.0);

        // Losing focus commits (the original blur commits): moving the
        // keyboard to another field or a click elsewhere.
        start_edit(&mut ws);
        for _ in 0..3 {
            press_key(&mut ws, "backspace");
        }
        for ch in "2.5".chars() {
            press_key(&mut ws, &ch.to_string());
        }
        ws.set_text_focus_core(TextFocus::Search);
        assert!(ws.ui.track_gain_edit.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::Search);
        assert!((gain_of(&mut ws) - 2.5).abs() < 1e-9);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        start_edit(&mut ws);
        for _ in 0..3 {
            press_key(&mut ws, "backspace");
        }
        for ch in "-1".chars() {
            press_key(&mut ws, &ch.to_string());
        }
        ws.root_mouse_down_core(px(900.0), px(10.0));
        assert!(ws.ui.track_gain_edit.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert!((gain_of(&mut ws) + 1.0).abs() < 1e-9);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        // Text that does not parse closes the edit without changing anything.
        start_edit(&mut ws);
        for _ in 0..3 {
            press_key(&mut ws, "backspace");
        }
        for ch in "abc".chars() {
            press_key(&mut ws, &ch.to_string());
        }
        press_key(&mut ws, "enter");
        assert!(ws.ui.track_gain_edit.is_none());
        assert_eq!(timeline_of(&ws), before);

        // A real drag still commits on release instead of opening the edit.
        ws.drag = DragState::TrackGain {
            track: audio_view,
            start_x: 100.0,
            start_db: 0.0,
        };
        ws.ui.track_gain_preview = Some(state::TrackGainPreview {
            track: audio_view,
            gain_db: 3.0,
        });
        ws.root_mouse_up_core(px(120.0), px(0.0));
        assert!(ws.ui.track_gain_edit.is_none());
        assert!((gain_of(&mut ws) - 3.0).abs() < 1e-9);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);
    }

    #[test]
    fn switching_tabs_clears_left_and_entered_transient_state_and_abandons_a_drag() {
        // The pure helper drops every transient interaction field and keeps
        // per-tab preferences.
        let mut ui = UiState::new();
        ui.pointer = Some((1.0, 20.0));
        ui.hover_gain = Some(7);
        ui.skim_time = Some(1.0);
        ui.trim_preview = Some(2.0);
        ui.move_preview = Some(MovePreview {
            clips: vec![1],
            delta: 0.5,
            snap_to: None,
        });
        ui.fade_preview = Some(FadePreview {
            clip: 1,
            fade_in: 0.5,
            fade_out: 0.5,
        });
        ui.fade_drag_in = Some(true);
        ui.gain_preview = Some(GainPreview {
            clip: 1,
            gain_db: -3.0,
        });
        ui.track_gain_preview = Some(state::TrackGainPreview {
            track: 1,
            gain_db: -6.0,
        });
        ui.track_gain_edit = Some((1, "-6.0".into()));
        ui.ripple_preview = Some((1.0, 2.0));
        ui.slider_draft = Some(("x".into(), 0.5));
        ui.wheel_draft = Some(("y".into(), 0.1, 0.2));
        ui.export_open = true;
        ui.panel = Panel::Search;
        ui.text_focus = TextFocus::Search;
        ui.settings_edit = Some(SettingsEdit {
            key: editroom_settings::keys::app::THEME,
            text: "dark".into(),
        });
        ui.zoom_seconds = Some(5.0);
        clear_transient_ui(&mut ui);
        assert_eq!(ui.pointer, None);
        assert_eq!(ui.hover_gain, None);
        assert_eq!(ui.skim_time, None);
        assert_eq!(ui.trim_preview, None);
        assert!(ui.move_preview.is_none());
        assert!(ui.fade_preview.is_none());
        assert_eq!(ui.fade_drag_in, None);
        assert!(ui.gain_preview.is_none());
        assert!(ui.track_gain_preview.is_none());
        assert!(ui.track_gain_edit.is_none());
        assert_eq!(ui.ripple_preview, None);
        assert!(ui.slider_draft.is_none());
        assert!(ui.wheel_draft.is_none());
        assert!(!ui.export_open);
        assert_eq!(ui.panel, Panel::None);
        assert_eq!(ui.text_focus, TextFocus::None);
        assert!(ui.settings_edit.is_none());
        assert_eq!(ui.zoom_seconds, Some(5.0), "per-tab preferences stay");

        // Workspace: a drag in progress is abandoned (not committed) when
        // the tab is left; the archived and re-entered UiState carry no
        // previews, skimmer or hover.
        let mut ws = timeline_workspace("switch-clean");
        let before = timeline_of(&ws);
        let geometry = ws.geometry_for(&before, 800.0);
        let video = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Video)
            .expect("video clip")
            .clone();
        let rect = geometry.clip_rect(&video).expect("video rect");
        let x = (rect.x + rect.width / 2.0) as f32;
        let y = (rect.y + rect.height / 2.0 - INTERACTION_RULER_HEIGHT) as f32;
        ws.lanes_down_core(px(x), px(y), false, false);
        ws.lanes_move_core(px(x + 40.0), px(y), false, false);
        assert!(matches!(ws.drag, DragState::Move { .. }));
        assert!(ws.ui.move_preview.is_some());
        ws.ui.skim_time = Some(0.5);
        ws.ui.hover_gain = Some(99);
        ws.ui.fade_preview = Some(FadePreview {
            clip: 99,
            fade_in: 1.0,
            fade_out: 1.0,
        });
        ws.ui.gain_preview = Some(GainPreview {
            clip: 99,
            gain_db: -9.0,
        });
        ws.ui.track_gain_preview = Some(state::TrackGainPreview {
            track: 5,
            gain_db: 3.0,
        });
        ws.ui.slider_draft = Some(("s".into(), 0.3));
        ws.ui.wheel_draft = Some(("w".into(), 0.1, 0.2));
        ws.ui.ripple_preview = Some((0.0, 1.0));
        ws.open_new_tab();
        assert!(matches!(ws.drag, DragState::None));
        let left_ui = ws.tabs[0].ui.as_ref().expect("left tab ui archived");
        assert_eq!(left_ui.trim_preview, None);
        assert!(left_ui.move_preview.is_none());
        assert!(left_ui.fade_preview.is_none());
        assert!(left_ui.gain_preview.is_none());
        assert!(left_ui.track_gain_preview.is_none());
        assert!(left_ui.slider_draft.is_none());
        assert!(left_ui.wheel_draft.is_none());
        assert_eq!(left_ui.ripple_preview, None);
        assert_eq!(left_ui.skim_time, None);
        assert_eq!(left_ui.hover_gain, None);
        // Switching back: still clean and the half drag was never committed.
        ws.switch_tab(0);
        assert_eq!(timeline_of(&ws), before, "a half drag is not committed");
        assert!(ws.ui.move_preview.is_none());
        assert!(ws.ui.trim_preview.is_none());
        assert!(ws.ui.fade_preview.is_none());
        assert!(ws.ui.gain_preview.is_none());
        assert!(ws.ui.track_gain_preview.is_none());
        assert!(ws.ui.slider_draft.is_none());
        assert!(ws.ui.wheel_draft.is_none());
        assert_eq!(ws.ui.ripple_preview, None);
        assert_eq!(ws.ui.skim_time, None);
        assert_eq!(ws.ui.hover_gain, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert!(matches!(ws.drag, DragState::None));
    }

    #[test]
    fn splitter_drags_move_and_clamp_the_panels() {
        let mut ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        assert_eq!(ws.ui.library_width, theme::LIBRARY_WIDTH);
        assert_eq!(ws.ui.timeline_height, theme::TIMELINE_HEIGHT);
        // The layout stays a 1pt line; only the transparent hit band is 9pt.
        assert_eq!(SPLITTER_LINE, 1.0);
        assert_eq!(SPLITTER_HIT, 9.0);
        assert_eq!(SPLITTER_OVERHANG, 4.0);

        // Vertical splitter: dragging right widens the library.
        ws.splitter_down_core(true, 100.0, 0.0);
        assert!(ws.splitter_move_core(150.0, 0.0, 900.0));
        assert!((ws.ui.library_width - (theme::LIBRARY_WIDTH + 50.0)).abs() < 1e-3);
        assert!(ws.splitter_move_core(10_000.0, 0.0, 900.0));
        assert_eq!(ws.ui.library_width, theme::LIBRARY_MAX);
        assert!(ws.splitter_move_core(-10_000.0, 0.0, 900.0));
        assert_eq!(ws.ui.library_width, theme::LIBRARY_MIN);
        ws.drag = DragState::None;
        assert!(!ws.splitter_move_core(120.0, 0.0, 900.0), "drag ended");
        assert_eq!(ws.ui.library_width, theme::LIBRARY_MIN);

        // Horizontal splitter: dragging up grows the timeline (height is
        // measured down from the bottom of the window).
        ws.ui.timeline_height = theme::TIMELINE_HEIGHT;
        ws.splitter_down_core(false, 0.0, 500.0);
        assert!(ws.splitter_move_core(0.0, 450.0, 900.0));
        assert!((ws.ui.timeline_height - (theme::TIMELINE_HEIGHT + 50.0)).abs() < 1e-3);
        // Down past the minimum clamps to TIMELINE_MIN.
        assert!(ws.splitter_move_core(0.0, 10_000.0, 900.0));
        assert_eq!(ws.ui.timeline_height, theme::TIMELINE_MIN);
        // Up past the maximum clamps to window height − 240.
        ws.ui.timeline_height = 200.0;
        ws.drag = DragState::HorizontalSplit {
            start_y: 500.0,
            start_height: 200.0,
        };
        assert!(ws.splitter_move_core(0.0, 0.0, 500.0));
        assert!((ws.ui.timeline_height - 260.0).abs() < 1e-3);
        // Original upper bound max(200, H - 240) (ContentView.swift:44):
        // a 380pt window keeps a 200pt ceiling instead of locking at 170.
        ws.ui.timeline_height = 170.0;
        ws.drag = DragState::HorizontalSplit {
            start_y: 500.0,
            start_height: 170.0,
        };
        assert!(ws.splitter_move_core(0.0, 0.0, 380.0));
        assert!((ws.ui.timeline_height - 200.0).abs() < 1e-3);
        // Above 440pt the ceiling is H - 240 (450 - 240 = 210).
        ws.ui.timeline_height = 170.0;
        ws.drag = DragState::HorizontalSplit {
            start_y: 500.0,
            start_height: 170.0,
        };
        assert!(ws.splitter_move_core(0.0, 0.0, 450.0));
        assert!((ws.ui.timeline_height - 210.0).abs() < 1e-3);
    }

    #[test]
    fn fade_handle_drag_snaps_clamps_previews_and_undoes_in_one_step() {
        let mut ws = timeline_workspace("fade-drag");
        let before = timeline_of(&ws);
        let geometry = ws.geometry_for(&before, 800.0);
        let row = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Video)
            .expect("video clip")
            .clone();
        let rect = geometry.clip_rect(&row).expect("clip rect");
        let y = (rect.y + 6.0 - INTERACTION_RULER_HEIGHT) as f32;

        // Grab the fade-in dot (half a second from the clip's left edge).
        let hx = editroom_editor::interaction::fade_handle_x(&geometry, &row, rect, true) as f32;
        ws.lanes_down_core(px(hx), px(y), false, false);
        assert!(
            matches!(ws.drag, DragState::Fade { fade_in: true, .. }),
            "the fade-in dot starts a fade drag"
        );
        assert_eq!(
            ws.ui
                .fade_preview
                .as_ref()
                .map(|preview| (preview.fade_in, preview.fade_out)),
            Some((0.5, 0.5))
        );
        let x_at = |t: f64| geometry.x(t) as f32;
        ws.lanes_move_core(px(x_at(1.2)), px(y), false, false);
        let preview = ws.ui.fade_preview.clone().expect("fade preview");
        assert!((preview.fade_in - 1.2).abs() < 1e-9, "{preview:?}");
        assert!((preview.fade_out - 0.5).abs() < 1e-9);
        // Past the clip: clamped to duration − fadeOut = 3.5 s.
        ws.lanes_move_core(px(x_at(10.0)), px(y), false, false);
        let preview = ws.ui.fade_preview.clone().expect("fade preview");
        assert!((preview.fade_in - 3.5).abs() < 1e-9, "{preview:?}");
        // Past the start: clamped to 0.
        ws.lanes_move_core(px(x_at(-4.0)), px(y), false, false);
        assert_eq!(ws.ui.fade_preview.as_ref().map(|p| p.fade_in), Some(0.0));
        ws.lanes_move_core(px(x_at(1.0)), px(y), false, false);
        ws.lanes_up_core(px(x_at(1.0)), px(y));
        assert!(ws.ui.fade_preview.is_none());
        let after = timeline_of(&ws);
        let moved = after.clips.iter().find(|c| c.id == row.id).unwrap();
        assert!((moved.fade_in - 1.0).abs() < 1e-9, "{}", moved.fade_in);
        assert!((moved.fade_out - 0.5).abs() < 1e-9);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "one undo step for the drag");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        // Grab the fade-out dot (half a second from the right edge).
        let hx = editroom_editor::interaction::fade_handle_x(&geometry, &row, rect, false) as f32;
        ws.lanes_down_core(px(hx), px(y), false, false);
        assert!(
            matches!(ws.drag, DragState::Fade { fade_in: false, .. }),
            "the fade-out dot starts a fade drag"
        );
        ws.lanes_move_core(px(x_at(3.2)), px(y), false, false);
        let preview = ws.ui.fade_preview.clone().expect("fade preview");
        assert!((preview.fade_out - 0.8).abs() < 1e-9, "{preview:?}");
        assert!((preview.fade_in - 0.5).abs() < 1e-9);
        // Past the clip's start: clamped to duration − fadeIn = 3.5 s.
        ws.lanes_move_core(px(x_at(-1.0)), px(y), false, false);
        let preview = ws.ui.fade_preview.clone().expect("fade preview");
        assert!((preview.fade_out - 3.5).abs() < 1e-9, "{preview:?}");
        ws.lanes_move_core(px(x_at(3.2)), px(y), false, false);
        ws.lanes_up_core(px(x_at(3.2)), px(y));
        let after = timeline_of(&ws);
        let moved = after.clips.iter().find(|c| c.id == row.id).unwrap();
        assert!((moved.fade_out - 0.8).abs() < 1e-9, "{}", moved.fade_out);
        assert!((moved.fade_in - 0.5).abs() < 1e-9);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);
    }

    #[test]
    fn clip_gain_line_drag_clamps_previews_and_undoes_in_one_step() {
        let mut ws = timeline_workspace("clip-gain-drag");
        let before = timeline_of(&ws);
        let geometry = ws.geometry_for(&before, 800.0);
        let row = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Audio)
            .expect("audio clip")
            .clone();
        let rect = geometry.clip_rect(&row).expect("clip rect");
        let x = (rect.x + rect.width / 2.0) as f32;
        let y_for =
            |norm: f64| -> f32 { (rect.y + norm * rect.height - INTERACTION_RULER_HEIGHT) as f32 };
        let y0 = y_for(editroom_editor::interaction::gain_norm(row.gain_db));
        ws.lanes_down_core(px(x), px(y0), false, false);
        assert!(matches!(ws.drag, DragState::Gain { .. }), "gain line hit");
        assert_eq!(
            ws.ui.gain_preview.as_ref().map(|preview| preview.gain_db),
            Some(0.0)
        );
        // Down by 0.31 of the height: 0 dB line (0.3) → 0.61 → −30 dB.
        ws.lanes_move_core(px(x), px(y_for(0.61)), false, false);
        let preview = ws.ui.gain_preview.clone().expect("gain preview");
        assert!((preview.gain_db + 30.0).abs() < 1e-9, "{}", preview.gain_db);
        // Bottom of the range: 0.92 → −60 dB (the −59.5 floor reads −60).
        ws.lanes_move_core(px(x), px(y_for(0.92)), false, false);
        assert!((ws.ui.gain_preview.as_ref().unwrap().gain_db + 60.0).abs() < 1e-9);
        // Top of the range: clamped at 0.1 → +12 dB.
        ws.lanes_move_core(px(x), px(y_for(0.0)), false, false);
        assert!((ws.ui.gain_preview.as_ref().unwrap().gain_db - 12.0).abs() < 1e-9);
        ws.lanes_move_core(px(x), px(y_for(0.61)), false, false);
        ws.lanes_up_core(px(x), px(y_for(0.61)));
        assert!(ws.ui.gain_preview.is_none());
        let after = timeline_of(&ws);
        let moved = after.clips.iter().find(|c| c.id == row.id).unwrap();
        assert!((moved.gain_db + 30.0).abs() < 1e-9, "{}", moved.gain_db);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "one undo step for the drag");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);
    }

    #[test]
    fn lanes_up_core_leaves_root_drags_for_root_mouse_up() {
        let mut ws = timeline_workspace("dispatch-root");
        let view = view_track_views(&ws);
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .expect("audio track")
            .id;
        let before = timeline_of(&ws);

        // Track gain pill: GPUI delivers mouse-up to the lanes' up-out
        // listener first (capture, pointer outside the lanes). The lanes must
        // keep the drag and its preview; root's up then commits exactly once.
        ws.drag = DragState::TrackGain {
            track: audio_view,
            start_x: 0.0,
            start_db: 0.0,
        };
        ws.ui.track_gain_preview = Some(state::TrackGainPreview {
            track: audio_view,
            gain_db: 6.0,
        });
        ws.lanes_up_core(px(900.0), px(900.0));
        assert!(
            matches!(ws.drag, DragState::TrackGain { .. }),
            "lanes_up_core must not swallow a root-level TrackGain drag"
        );
        assert!(
            ws.ui.track_gain_preview.is_some(),
            "preview survives the lanes mouse-up-out"
        );
        ws.root_mouse_up_core(px(900.0), px(900.0));
        assert!(matches!(ws.drag, DragState::None));
        assert!(ws.ui.track_gain_preview.is_none());
        let after = timeline_of(&ws);
        assert!(
            after
                .tracks
                .iter()
                .any(|track| track.kind == editroom_project::TrackKind::Audio
                    && (track.gain_db - 6.0).abs() < 1e-9),
            "the release commits +6 dB"
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before, "one undo step for the commit");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(timeline_of(&ws), before);

        // Inspector slider drag: lanes' release must not swallow it either.
        let bounds = Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(100.0), px(10.0)),
        };
        ws.drag = DragState::Slider {
            id: "test-slider",
            action: crate::actions::SliderAction::FadeIn(crate::actions::FadeTarget::Video),
            bounds,
        };
        ws.lanes_up_core(px(900.0), px(900.0));
        assert!(matches!(ws.drag, DragState::Slider { .. }));
        ws.root_mouse_up_core(px(50.0), px(5.0));
        assert!(matches!(ws.drag, DragState::None));

        // Colour wheel drag.
        ws.drag = DragState::Wheel {
            kind: crate::actions::WheelKind::Shadows,
            bounds,
        };
        ws.lanes_up_core(px(900.0), px(900.0));
        assert!(matches!(ws.drag, DragState::Wheel { .. }));
        ws.root_mouse_up_core(px(50.0), px(5.0));
        assert!(matches!(ws.drag, DragState::None));

        // Export crop drag.
        ws.drag = DragState::Reframe {
            start: (0.5, 0.5),
            origin: (0.0, 0.0),
            project_aspect: 16.0 / 9.0,
            crop_aspect: 9.0 / 16.0,
        };
        ws.lanes_up_core(px(900.0), px(900.0));
        assert!(matches!(ws.drag, DragState::Reframe { .. }));
        ws.root_mouse_up_core(px(900.0), px(900.0));
        assert!(matches!(ws.drag, DragState::None));

        // Splitter drags end at root too.
        ws.drag = DragState::VerticalSplit {
            start_x: 0.0,
            start_width: 252.0,
        };
        ws.lanes_up_core(px(900.0), px(900.0));
        assert!(matches!(ws.drag, DragState::VerticalSplit { .. }));
        ws.root_mouse_up_core(px(900.0), px(900.0));
        assert!(matches!(ws.drag, DragState::None));
    }

    #[test]
    fn lanes_up_core_still_finishes_lane_drags() {
        let mut ws = timeline_workspace("dispatch-lanes");
        let before = timeline_of(&ws);
        let video = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Video)
            .expect("video clip")
            .clone();

        // Trim: a real TrimDrag ends on release (no move, no edit).
        let trim = TrimDrag::begin_group(
            &[video.id],
            video.id,
            editroom_editor::Edge::Head,
            video.start,
        );
        ws.drag = DragState::Trim {
            drag: trim,
            preview: video.start,
        };
        ws.lanes_up_core(px(50.0), px(100.0));
        assert!(matches!(ws.drag, DragState::None));

        // Move (no preview delta): finishes and clears the drag.
        ws.drag = DragState::Move {
            clips: vec![video.id],
            origin_time: 0.0,
            moved: false,
        };
        ws.lanes_up_core(px(300.0), px(100.0));
        assert!(matches!(ws.drag, DragState::None));

        // Marquee: release inside the lanes applies the marquee and ends it.
        ws.drag = DragState::Marquee {
            start: (0.0, 0.0),
            base: Vec::new(),
            extend: false,
        };
        ws.lanes_up_core(px(400.0), px(400.0));
        assert!(matches!(ws.drag, DragState::None));

        // Scrub (started in the ruler or lanes): release clears the drag.
        ws.drag = DragState::Scrub;
        ws.lanes_up_core(px(100.0), px(10.0));
        assert!(matches!(ws.drag, DragState::None));
    }

    #[test]
    fn fade_and_gain_drags_leave_selection_alone() {
        let mut ws = timeline_workspace("fade-gain-selection");
        let before = timeline_of(&ws);
        let geometry = ws.geometry_for(&before, 800.0);
        let video = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Video)
            .expect("video clip")
            .clone();
        let audio = before
            .clips
            .iter()
            .find(|clip| clip.kind == editroom_project::ClipKind::Audio)
            .expect("audio clip")
            .clone();
        let vrect = geometry.clip_rect(&video).expect("video rect");
        let arect = geometry.clip_rect(&audio).expect("audio rect");

        // Select A1's clip; shift-press the V1 fade-in dot.
        ws.backend
            .with(|backend| backend.set_selection(vec![audio.id]));
        let hx = editroom_editor::interaction::fade_handle_x(&geometry, &video, vrect, true) as f32;
        let vy = (vrect.y + 6.0 - INTERACTION_RULER_HEIGHT) as f32;
        ws.lanes_down_core(px(hx), px(vy), true, false);
        assert!(matches!(ws.drag, DragState::Fade { .. }));
        assert_eq!(
            ws.backend.with(|backend| backend.selection()),
            vec![audio.id],
            "a shift fade drag must not toggle the selection"
        );
        ws.lanes_up_core(px(hx), px(vy));
        assert_eq!(
            ws.backend.with(|backend| backend.selection()),
            vec![audio.id]
        );

        // Select the video clip; shift-press the audio clip's gain line.
        ws.backend
            .with(|backend| backend.set_selection(vec![video.id]));
        let ax = (arect.x + arect.width / 2.0) as f32;
        let ay = (arect.y + editroom_editor::interaction::gain_norm(audio.gain_db) * arect.height
            - INTERACTION_RULER_HEIGHT) as f32;
        ws.lanes_down_core(px(ax), px(ay), true, false);
        assert!(matches!(ws.drag, DragState::Gain { .. }));
        assert_eq!(
            ws.backend.with(|backend| backend.selection()),
            vec![video.id],
            "a shift gain drag must not toggle the selection"
        );
        ws.lanes_up_core(px(ax), px(ay));
        assert_eq!(
            ws.backend.with(|backend| backend.selection()),
            vec![video.id]
        );
    }

    #[test]
    fn root_mouse_cores_handle_band_events_and_clear_splitters() {
        let mut ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        assert_eq!(ws.ui.library_width, theme::LIBRARY_WIDTH);
        assert_eq!(ws.ui.timeline_height, theme::TIMELINE_HEIGHT);

        // Vertical splitter: press, move with the pointer still on the 9pt
        // band (band's on_mouse_move -> root_mouse_move_core), release on the
        // band (band's on_mouse_up -> root_mouse_up_core).
        ws.splitter_down_core(true, 100.0, 0.0);
        assert!(ws.root_mouse_move_core(150.0, 0.0, 900.0, false));
        assert!((ws.ui.library_width - (theme::LIBRARY_WIDTH + 50.0)).abs() < 1e-3);
        ws.root_mouse_up_core(px(150.0), px(0.0));
        assert!(
            matches!(ws.drag, DragState::None),
            "release clears VerticalSplit"
        );
        assert!(
            !ws.splitter_move_core(400.0, 0.0, 900.0),
            "no splitter drag after release"
        );
        assert!(
            (ws.ui.library_width - (theme::LIBRARY_WIDTH + 50.0)).abs() < 1e-3,
            "moving after release must not resize"
        );

        // Horizontal splitter: same sequence in the other direction.
        ws.splitter_down_core(false, 0.0, 500.0);
        assert!(ws.root_mouse_move_core(0.0, 450.0, 900.0, false));
        assert!((ws.ui.timeline_height - (theme::TIMELINE_HEIGHT + 50.0)).abs() < 1e-3);
        ws.root_mouse_up_core(px(0.0), px(450.0));
        assert!(
            matches!(ws.drag, DragState::None),
            "release clears HorizontalSplit"
        );
        assert!(!ws.splitter_move_core(0.0, 100.0, 900.0));
        assert!((ws.ui.timeline_height - (theme::TIMELINE_HEIGHT + 50.0)).abs() < 1e-3);

        // A root-owned drag (gain pill) released over a band commits through
        // the same band -> root_mouse_up_core path.
        let view = view_track_views(&ws);
        let audio_view = view
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .expect("audio track")
            .id;
        ws.drag = DragState::TrackGain {
            track: audio_view,
            start_x: 0.0,
            start_db: 0.0,
        };
        assert!(ws.root_mouse_move_core(20.0, 0.0, 900.0, false));
        assert_eq!(
            ws.ui.track_gain_preview.map(|preview| preview.gain_db),
            Some(3.0)
        );
        ws.root_mouse_up_core(px(20.0), px(0.0));
        assert!(matches!(ws.drag, DragState::None));
        assert!(ws.ui.track_gain_preview.is_none());
        assert!(
            timeline_of(&ws)
                .tracks
                .iter()
                .any(|track| track.kind == editroom_project::TrackKind::Audio
                    && (track.gain_db - 3.0).abs() < 1e-9)
        );
    }
    #[test]
    fn export_format_switches_the_path_extension_and_wav_needs_audio() {
        let mut ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        ws.ui.export_path = "/tmp/Cut.mp4".into();
        ws.script_export_set("format", "wav").expect("format wav");
        assert_eq!(ws.ui.export_opts.format_key(true), "wav");
        assert_eq!(ws.ui.export_opts.output_extension(true), "wav");
        assert_eq!(ws.ui.export_path, "/tmp/Cut.wav");
        ws.script_export_set("container", "webm")
            .expect("container webm");
        assert_eq!(ws.ui.export_opts.format_key(true), "video");
        assert_eq!(ws.ui.export_opts.container_key(), "webm");
        assert_eq!(ws.ui.export_path, "/tmp/Cut.webm");
        // Unknown options are refused by name.
        let error = ws.script_export_set("format", "bmp").unwrap_err();
        assert!(error.contains("unknown format"), "{error}");
        let error = ws.script_export_set("container", "avi").unwrap_err();
        assert!(error.contains("unknown container"), "{error}");
        // WAV on a timeline with no audio is refused before a job starts and
        // reported in the visible status line.
        ws.ui.export_path = "/tmp/Cut.wav".into();
        ws.script_export_set("format", "wav").expect("format wav");
        let error = ws
            .script_export("/tmp/Cut.wav".into(), true)
            .expect_err("WAV without audio must fail");
        assert!(!error.is_empty());
        assert!(ws.ui.status.is_some(), "the failure is shown in the toast");
        assert!(
            ws.backend.snapshot().export.is_none(),
            "no export job started"
        );
        // FCPXML of an empty timeline is refused the same way once the
        // switch is on; the format is gated by export.fcpxmlEnabled, which
        // the isolated E2E settings file turns on (`scripts/e2e-p2.sh`).
        if editroom_settings::Settings::current()
            .bool(editroom_settings::keys::export::FCPXML_ENABLED)
        {
            ws.script_export_set("format", "fcpxml")
                .expect("format fcpxml");
            assert_eq!(ws.ui.export_path, "/tmp/Cut.fcpxml");
            let error = ws
                .script_export("/tmp/Cut.fcpxml".into(), true)
                .expect_err("FCPXML of an empty timeline must fail");
            assert!(!error.is_empty());
            assert!(ws.backend.snapshot().export.is_none());
        }
    }
    #[test]
    fn export_summary_stats_follow_the_range_and_labels_match_the_original() {
        let clips = [
            (0.0, 2.5, false), // video clip 1
            (4.5, 2.0, false), // video clip 2
            (0.0, 3.0, true),  // audio clip
            (0.0, 7.5, false), // text clip
        ];
        let markers = [2.0, 6.0];
        // Whole timeline: everything is counted.
        let whole = export_summary_stats(
            false,
            7.5,
            (0.0, 7.5),
            clips.iter().copied(),
            markers.iter().copied(),
        );
        assert_eq!(
            whole,
            ExportSummaryStats {
                duration: 7.5,
                video_clips: 3,
                audio_clips: 1,
                markers: 2,
            }
        );
        // Range: In→Out (1..3 s) counts only what survives Project::cropped:
        // video clip 1 and the text clip, the audio clip, and the marker at
        // 2 s — exactly what the FCPXML contains. The duration is the range.
        let range = export_output_range(true, 7.5, Some(1.0), Some(3.0));
        assert_eq!(range, (1.0, 3.0));
        let clipped = export_summary_stats(
            true,
            7.5,
            range,
            clips.iter().copied(),
            markers.iter().copied(),
        );
        assert_eq!(
            clipped,
            ExportSummaryStats {
                duration: 2.0,
                video_clips: 2,
                audio_clips: 1,
                markers: 1,
            }
        );
        assert_eq!(clipped.clip_count(), 3);
        // Whole timeline ignores an in/out range; no in/out keeps the whole
        // timeline too.
        assert_eq!(
            export_output_range(false, 7.5, Some(1.0), Some(3.0)),
            (0.0, 7.5)
        );
        assert_eq!(export_output_range(true, 7.5, None, None), (0.0, 7.5));
        // Clipping rules of Project::cropped: a clip ending at the range
        // start and one starting at the range end are dropped; a clip that
        // spans past the range end is clipped to it; markers at both ends are
        // kept, one just outside is not.
        let edge = export_summary_stats(
            true,
            10.0,
            (4.0, 6.0),
            vec![(0.0, 4.0, false), (5.0, 1.0, true), (6.0, 1.0, false)].into_iter(),
            vec![4.0, 6.0, 6.01].into_iter(),
        );
        assert_eq!(
            edge,
            ExportSummaryStats {
                duration: 2.0,
                video_clips: 0,
                audio_clips: 1,
                markers: 2,
            }
        );
        // Labels match the original RangeReadout.length / fpsLabel /
        // estimatedSize.
        assert_eq!(range_length_label(2.0), "2.0s");
        assert_eq!(range_length_label(4.5), "4.5s");
        assert_eq!(range_length_label(12.4), "12s");
        assert_eq!(range_length_label(65.0), "1:05");
        assert_eq!(fps_label(30.0), "30 fps");
        assert_eq!(fps_label(23.976), "23.98 fps");
        assert_eq!(wav_estimated_size(2.0), "~1 MB");
        assert_eq!(wav_estimated_size(0.0), "~1 MB");
        assert_eq!(wav_estimated_size(360.0), "~104 MB");
        assert_eq!(wav_estimated_size(4000.0), "~1.2 GB");
    }

    #[test]
    fn hot_disabling_fcpxml_clamps_the_format_and_path_before_the_overwrite_check() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-app-tests"));
        let dir = base.join("editroom-app-tests").join(format!(
            "export-hot-disable-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let mp4 = dir.join("Cut.mp4");
        std::fs::write(&mp4, b"old").expect("seed mp4");
        let mut ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        // The sheet was left on FCPXML; the switch is now off (hot): the
        // Start path must fall back to video, rewrite the path to `.mp4`,
        // and ask about replacing the `.mp4` (not the `.fcpxml`).
        ws.ui.export_opts.container = 0;
        ws.ui.export_opts.format = 2;
        ws.ui.export_path = dir.join("Cut.fcpxml").display().to_string();
        ws.start_export_from_panel_core_with(false);
        assert_eq!(ws.ui.export_opts.format, 0);
        assert_eq!(ws.ui.export_opts.format_key(false), "video");
        assert_eq!(ws.ui.export_path, mp4.display().to_string());
        assert_eq!(ws.ui.export_overwrite.as_deref(), Some(mp4.as_path()));
        assert!(
            ws.backend.snapshot().export.is_none(),
            "the overwrite confirmation must come before any job"
        );
        // With the switch on the same selection stays FCPXML and its
        // extension is `.fcpxml` (no overwrite prompt for a missing file).
        ws.ui.export_overwrite = None;
        ws.ui.export_opts.format = 2;
        ws.ui.export_path = dir.join("Cut.fcpxml").display().to_string();
        ws.start_export_from_panel_core_with(true);
        assert_eq!(ws.ui.export_opts.format, 2);
        assert_eq!(
            ws.ui.export_path,
            dir.join("Cut.fcpxml").display().to_string()
        );
        assert!(ws.ui.export_overwrite.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scratch project for the library menu tests: a linked folder
    /// "B-roll" holding "a" and "Drone/b", a loose file "loose", and clips
    /// on A1 using "a" and "loose". Audio items (no poster jobs).
    fn library_workspace(name: &str) -> Workspace {
        use editroom_project::{Clip, ClipKind as PC, Folder, MediaAsset, MediaKind, Project};
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = base.join(format!(
            "editroom-app-library7-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let linked = dir.join("B-roll");
        let drone = linked.join("Drone");
        std::fs::create_dir_all(&drone).expect("scratch dirs");
        let a_path = linked.join("a.wav");
        let b_path = drone.join("b.wav");
        let loose_path = dir.join("loose.wav");
        for path in [&a_path, &b_path, &loose_path] {
            std::fs::write(path, b"media").expect("write media");
        }
        let mut project = Project::new(1920, 1080, 30.0);
        let asset = |path: &std::path::Path, name: &str| MediaAsset {
            id: editroom_project::Marker::new(0.0, "").id,
            path: path.to_string_lossy().into_owned(),
            relative_path: None,
            playable_path: None,
            name: name.to_string(),
            kind: MediaKind::Audio,
            duration: 4.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        };
        let a = asset(&a_path, "a");
        let b = asset(&b_path, "b");
        let loose = asset(&loose_path, "loose");
        let (a_id, loose_id) = (a.id, loose.id);
        project.assets = vec![a, b, loose];
        project.folders = Some(vec![Folder::new(linked.to_string_lossy())]);
        let a1 = project.audio_tracks[0].id;
        for (asset_id, start) in [(a_id, 0.0), (loose_id, 4.0)] {
            project.clips.push(Clip {
                id: editroom_project::Marker::new(0.0, "").id,
                track_id: a1,
                kind: PC::Audio,
                asset_id: Some(asset_id),
                start,
                duration: 4.0,
                ..Clip::default()
            });
        }
        let room = dir.join("library.room");
        project.save(&room).expect("save fixture");
        let editor = editroom_editor::Editor::open(&room).expect("open fixture");
        // The project is in memory now; keep the shared scratch area clean.
        let _ = std::fs::remove_dir_all(&dir);
        let mut backend = EditorBackend::new(editor);
        let _ = backend.snapshot();
        editor_workspace(backend)
    }

    #[test]
    fn library_asset_delete_asks_when_clips_use_it_and_undo_restores() {
        let mut ws = library_workspace("delete-asset");
        let snap = ws.backend.snapshot();
        let a = snap
            .library
            .iter()
            .find(|item| item.name == "a")
            .cloned()
            .expect("a");
        let b = snap
            .library
            .iter()
            .find(|item| item.name == "b")
            .cloned()
            .expect("b");
        assert_eq!(a.used_clips, 1, "one clip uses a");
        assert_eq!(b.used_clips, 0, "nothing uses b");
        assert_eq!(snap.timeline.clips.len(), 2);

        // Unused item: deleted at once, no confirmation panel.
        ws.delete_asset_or_confirm_core(b.id);
        assert!(ws.ui.pending_delete.is_none());
        let snap = ws.backend.snapshot();
        assert!(snap.library.iter().all(|item| item.name != "b"));
        assert_eq!(snap.folders.len(), 1, "the folder still holds a");

        // Used item: the panel asks first; nothing is gone yet.
        ws.delete_asset_or_confirm_core(a.id);
        let pending = ws.ui.pending_delete.clone().expect("confirmation");
        assert_eq!(pending.target, DeleteTarget::Asset(a.id));
        assert_eq!(pending.name, "a");
        assert_eq!(pending.used_clips, 1);
        assert!(
            ws.backend
                .snapshot()
                .library
                .iter()
                .any(|item| item.id == a.id)
        );

        // Esc cancels: the item and its clip stay.
        press_key(&mut ws, "escape");
        assert!(ws.ui.pending_delete.is_none());
        let snap = ws.backend.snapshot();
        assert!(snap.library.iter().any(|item| item.id == a.id));
        assert_eq!(snap.timeline.clips.len(), 2);

        // Delete on the panel's button: the item, its clip and the now empty
        // folder go (one undo step).
        ws.delete_asset_or_confirm_core(a.id);
        press_key(&mut ws, "enter");
        let snap = ws.backend.snapshot();
        assert!(ws.ui.pending_delete.is_none());
        assert!(snap.library.iter().all(|item| item.name != "a"));
        assert!(snap.folders.is_empty(), "the empty linked folder is let go");
        assert_eq!(snap.timeline.clips.len(), 1, "only the loose clip remains");

        // Undo brings the asset, its clip and the folder back.
        ws.backend.with(|backend| backend.undo());
        let snap = ws.backend.snapshot();
        assert!(snap.library.iter().any(|item| item.name == "a"));
        assert_eq!(snap.folders.len(), 1);
        assert_eq!(snap.timeline.clips.len(), 2);
    }

    #[test]
    fn library_folder_delete_confirms_for_used_items_and_backs_out() {
        let mut ws = library_workspace("delete-folder");
        let snap = ws.backend.snapshot();
        assert_eq!(snap.folders.len(), 1);
        assert_eq!(snap.folders[0].name, "B-roll");
        let folder_path = snap.folders[0].path.clone();
        ws.ui.media_folder = Some(folder_path.clone());

        ws.delete_folder_or_confirm_core(&folder_path);
        let pending = ws.ui.pending_delete.clone().expect("confirmation");
        assert_eq!(pending.target, DeleteTarget::Folder(folder_path.clone()));
        assert_eq!(pending.name, "B-roll");
        assert_eq!(pending.used_clips, 1, "a's clip uses the folder");
        ws.confirm_delete_core();
        let snap = ws.backend.snapshot();
        assert!(ws.ui.pending_delete.is_none());
        assert!(snap.folders.is_empty());
        assert!(
            snap.library.iter().all(|item| item.name == "loose"),
            "the folder's items are gone; the loose item stays"
        );
        assert_eq!(snap.timeline.clips.len(), 1);
        assert_eq!(
            ws.ui.media_folder, None,
            "the open folder backs out when it is gone"
        );
        // Undo restores the folder and its items (one step).
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().folders.len(), 1);
        assert_eq!(ws.backend.snapshot().library.len(), 3);
    }

    #[test]
    fn library_folder_navigation_walks_up_the_trail() {
        let mut ws = library_workspace("folder-nav");
        let snap = ws.backend.snapshot();
        let linked = snap.folders[0].path.clone();
        let drone = format!("{linked}/Drone");
        ws.ui.media_folder = Some(drone.clone());
        ws.library_folder_up_core();
        assert_eq!(ws.ui.media_folder, Some(linked.clone()));
        ws.library_folder_up_core();
        assert_eq!(ws.ui.media_folder, None);
        ws.library_folder_up_core();
        assert_eq!(ws.ui.media_folder, None, "already at the top");

        // A folder that disappeared backs up to the nearest existing one:
        // the missing Nope backs up to Drone (which holds b), then the
        // linked root.
        ws.ui.media_folder = Some(format!("{drone}/Nope"));
        ws.normalize_media_folder_core();
        assert_eq!(ws.ui.media_folder, Some(drone.clone()));
        // Deleting every item of the folder lets it go; the open folder
        // falls back to the top.
        let snap = ws.backend.snapshot();
        let a = snap
            .library
            .iter()
            .find(|item| item.name == "a")
            .unwrap()
            .id;
        let b = snap
            .library
            .iter()
            .find(|item| item.name == "b")
            .unwrap()
            .id;
        ws.backend
            .with(|backend| backend.remove_assets(&[a, b]))
            .expect("remove");
        ws.normalize_media_folder_core();
        assert_eq!(ws.ui.media_folder, None);
    }

    /// A minimal valid PCM WAV (0.1 s of silence at 8 kHz mono): enough for
    /// the editor's probe without an ffmpeg binary.
    fn tiny_wav() -> Vec<u8> {
        let samples = vec![0u8; 160];
        let data_len = samples.len() as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&8000u32.to_le_bytes());
        out.extend_from_slice(&16000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&samples);
        out
    }

    /// Drains backend events until a folder job finishes (bounded), feeds the
    /// folder event to the workspace and returns it.
    fn wait_for_folder_event(ws: &mut Workspace) -> crate::backend::FolderEvent {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let _ = ws.backend.snapshot();
            let events = ws.backend.with(|backend| backend.take_events());
            for event in events {
                if let crate::backend::BackendEvent::Folder(folder) = event {
                    ws.handle_folder_event_core(folder.clone());
                    return folder;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the folder job did not finish in time"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// A scratch project with a linked folder "Old" holding "a.wav" and
    /// "Sub/b.wav", saved as `cut.room`: returns the workspace, the scratch
    /// dir and "Old"'s path on disk.
    fn folder_workspace(name: &str) -> (Workspace, std::path::PathBuf, std::path::PathBuf) {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = base.join(format!(
            "editroom-app-folders8-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("Old");
        std::fs::create_dir_all(folder.join("Sub")).expect("scratch dirs");
        for path in [folder.join("a.wav"), folder.join("Sub/b.wav")] {
            std::fs::write(&path, tiny_wav()).expect("write wav");
        }
        let mut editor = editroom_editor::Editor::empty();
        let imported = editor.import_folder(&folder);
        assert!(imported.failed.is_empty(), "{:?}", imported.failed);
        assert_eq!(imported.added.len(), 2, "both wav files import");
        let room = dir.join("cut.room");
        editor.save(&room).expect("save fixture");
        let mut backend = EditorBackend::new(editor);
        let _ = backend.snapshot();
        (editor_workspace(backend), dir, folder)
    }

    #[test]
    fn folder_locate_dialog_relocates_the_folder_and_keeps_the_open_subfolder() {
        let (mut ws, dir, old) = folder_workspace("locate");
        let snap = ws.backend.snapshot();
        assert_eq!(snap.folders.len(), 1);
        assert!(!snap.folders[0].missing);
        let old_text = snap.folders[0].path.clone();
        ws.ui.media_folder = Some(format!("{old_text}/Sub"));

        // The folder moves on disk: the cached probe keeps the old answer
        // until a refresh point (folder switch / refresh / sync) invalidates
        // it, then the snapshot re-probes and shows the folder missing.
        let new = dir.join("New");
        std::fs::rename(&old, &new).expect("move folder");
        assert!(
            !ws.backend.snapshot().folders[0].missing,
            "steady-state snapshots read the cached folder probe"
        );
        ws.refresh_folder_status_core();
        assert!(ws.backend.snapshot().folders[0].missing);

        // Locate… opens the dialog; an empty path cancels without changing
        // anything.
        ws.start_locate_folder_core(&old_text);
        assert!(matches!(
            ws.ui.dialog.as_ref().map(|dialog| dialog.kind),
            Some(DialogKind::LocateFolder)
        ));
        assert_eq!(ws.ui.text_focus, TextFocus::DialogPath);
        ws.submit_dialog_core();
        assert!(ws.ui.dialog.is_none());
        assert_eq!(
            ws.ui.status.as_deref(),
            Some(i18n::t(Key::StatusLocateFolderCancelled))
        );
        assert_eq!(ws.backend.snapshot().folders[0].path, old_text);

        // A path that is not a folder is refused with an error toast (the
        // worker plans the relocation in the background).
        ws.start_locate_folder_core(&old_text);
        ws.ui.dialog.as_mut().expect("dialog").text = dir.join("Nope").display().to_string();
        ws.submit_dialog_core();
        assert_eq!(
            ws.ui.status.as_deref(),
            Some(i18n::t(Key::StatusRelocatingFolder)),
            "the waiting toast shows while the worker plans"
        );
        let failure = wait_for_folder_event(&mut ws);
        assert!(
            matches!(
                failure,
                crate::backend::FolderEvent::Failed { reload: false, .. }
            ),
            "{failure:?}"
        );
        let status = ws.ui.status.clone().expect("error toast");
        assert!(status.contains("not a folder"), "{status}");
        assert_eq!(ws.backend.snapshot().folders[0].path, old_text);

        // The folder's new path relocates it and everything in it; the
        // open Media subfolder follows.
        ws.start_locate_folder_core(&old_text);
        ws.ui.dialog.as_mut().expect("dialog").text = new.display().to_string();
        ws.submit_dialog_core();
        assert_eq!(
            ws.ui.status.as_deref(),
            Some(i18n::t(Key::StatusRelocatingFolder))
        );
        let event = wait_for_folder_event(&mut ws);
        assert!(
            matches!(event, crate::backend::FolderEvent::Located { .. }),
            "{event:?}"
        );
        let new_text = editroom_project::folders::standardized_path(&new.to_string_lossy());
        let expected = crate::tf!(i18n::t(Key::StatusFolderLocated), &new_text);
        assert_eq!(ws.ui.status.as_deref(), Some(expected.as_str()));
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        let snap = ws.backend.snapshot();
        assert_eq!(snap.folders[0].path, new_text);
        assert!(!snap.folders[0].missing);
        assert!(
            snap.library
                .iter()
                .any(|item| item.path == format!("{new_text}/a.wav"))
        );
        assert!(
            snap.library
                .iter()
                .any(|item| item.path == format!("{new_text}/Sub/b.wav"))
        );
        assert!(snap.library.iter().all(|item| !item.offline));
        assert_eq!(ws.ui.media_folder, Some(format!("{new_text}/Sub")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relocate_open_folder_maps_only_folders_inside_the_moved_one() {
        assert_eq!(
            relocate_open_folder("/m/Old", "/m/New", "/m/Old"),
            Some("/m/New".to_string())
        );
        assert_eq!(
            relocate_open_folder("/m/Old", "/m/New", "/m/Old/Sub"),
            Some("/m/New/Sub".to_string())
        );
        assert_eq!(
            relocate_open_folder("/m/Old/", "/m/New", "/m/Old/Sub"),
            Some("/m/New/Sub".to_string())
        );
        assert_eq!(relocate_open_folder("/m/Old", "/m/New", "/m/Oldish"), None);
        assert_eq!(relocate_open_folder("/m/Old", "/m/New", "/m/Other"), None);
    }

    #[test]
    fn reload_folder_action_brings_new_files_in_and_drops_deleted_ones() {
        let (mut ws, dir, folder) = folder_workspace("reload");
        let folder_text = ws.backend.snapshot().folders[0].path.clone();
        let before = ws.backend.snapshot().library.len();
        assert_eq!(before, 2);
        std::fs::write(folder.join("c.wav"), tiny_wav()).expect("write c");
        ws.reload_folder_core(&folder_text);
        assert_eq!(
            ws.ui.status.as_deref(),
            Some(i18n::t(Key::StatusReloadingFolder)),
            "the waiting toast shows while the worker scans"
        );
        let event = wait_for_folder_event(&mut ws);
        assert!(
            matches!(event, crate::backend::FolderEvent::Reloaded { reloaded: 3, ref warnings, .. } if warnings.is_empty()),
            "{event:?}"
        );
        assert_eq!(
            ws.ui.status.as_deref(),
            Some(i18n::t(Key::StatusFolderReloaded))
        );
        let snap = ws.backend.snapshot();
        assert_eq!(snap.library.len(), 3, "c came in");
        assert!(
            snap.library
                .iter()
                .any(|item| item.path == format!("{folder_text}/c.wav"))
        );

        std::fs::remove_file(folder.join("c.wav")).expect("delete c");
        ws.reload_folder_core(&folder_text);
        let event = wait_for_folder_event(&mut ws);
        assert!(
            matches!(event, crate::backend::FolderEvent::Reloaded { reloaded: 2, ref warnings, .. } if warnings.is_empty()),
            "{event:?}"
        );
        assert_eq!(ws.backend.snapshot().library.len(), 2, "c left again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_folder_failure_shows_an_error_toast() {
        struct Probe;
        impl crate::backend::Backend for Probe {
            fn snapshot(&mut self) -> WorkspaceView {
                unreachable!("the probe is never drawn")
            }
            fn reload_folder(&mut self, _folder: &str) -> Result<(), String> {
                Err("boom".into())
            }
        }
        let mut ws = editor_workspace(Probe);
        ws.reload_folder_core("/m/B-roll");
        let expected = crate::tf!(i18n::t(Key::StatusReloadFolderFailed), "boom");
        assert_eq!(ws.ui.status.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn folder_events_show_localized_toasts() {
        struct Probe;
        impl crate::backend::Backend for Probe {
            fn snapshot(&mut self) -> WorkspaceView {
                unreachable!("the probe is never drawn")
            }
        }
        use crate::backend::FolderEvent;

        // Reloaded with warnings: success plus the failed items listed.
        let mut ws = editor_workspace(Probe);
        ws.handle_folder_event_core(FolderEvent::Reloaded {
            folder: "/m/B".into(),
            reloaded: 2,
            warnings: vec!["a.mov: bad".into()],
        });
        let expected = crate::tf!(i18n::t(Key::StatusFolderReloadedWarnings), "a.mov: bad");
        assert_eq!(ws.ui.status.as_deref(), Some(expected.as_str()));

        // Located with warnings: new path and warnings.
        ws.handle_folder_event_core(FolderEvent::Located {
            old: "/m/Old".into(),
            new: "/m/New".into(),
            warnings: vec!["b.mov: bad".into()],
        });
        let expected = crate::tf!(
            i18n::t(Key::StatusFolderLocatedWarnings),
            "/m/New",
            "b.mov: bad"
        );
        assert_eq!(ws.ui.status.as_deref(), Some(expected.as_str()));

        // A background sync's warnings.
        ws.handle_folder_event_core(FolderEvent::Synced {
            warnings: vec!["c.mov: bad".into()],
        });
        let expected = crate::tf!(i18n::t(Key::StatusFolderSyncedWarnings), "c.mov: bad");
        assert_eq!(ws.ui.status.as_deref(), Some(expected.as_str()));

        // Failures name the operation.
        ws.handle_folder_event_core(FolderEvent::Failed {
            reload: true,
            error: "boom".into(),
        });
        let expected = crate::tf!(i18n::t(Key::StatusReloadFolderFailed), "boom");
        assert_eq!(ws.ui.status.as_deref(), Some(expected.as_str()));
        ws.handle_folder_event_core(FolderEvent::Failed {
            reload: false,
            error: "nope".into(),
        });
        let expected = crate::tf!(i18n::t(Key::StatusLocateFolderFailed), "nope");
        assert_eq!(ws.ui.status.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn window_activation_asks_the_backend_for_a_background_sync() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Probe {
            syncs: Arc<AtomicUsize>,
        }
        impl crate::backend::Backend for Probe {
            fn snapshot(&mut self) -> WorkspaceView {
                unreachable!("the probe is never drawn")
            }
            fn sync_folders(&mut self) {
                self.syncs.fetch_add(1, Ordering::SeqCst);
            }
        }
        let syncs = Arc::new(AtomicUsize::new(0));
        let mut ws = editor_workspace(Probe {
            syncs: Arc::clone(&syncs),
        });
        ws.on_window_activated_core();
        assert_eq!(syncs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dropped_folders_and_files_are_imported_and_projects_open() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = base.join(format!("editroom-app-drop8-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("B-roll");
        std::fs::create_dir_all(&folder).expect("folder");
        let file = dir.join("clip.wav");
        std::fs::write(&file, tiny_wav()).expect("file");
        let project = dir.join("cut.room");
        std::fs::write(&project, b"{}").expect("project");

        assert_eq!(
            drop_target(std::slice::from_ref(&folder)),
            DropTarget::Import(vec![folder.clone()]),
            "a dropped folder is imported as a linked folder"
        );
        assert_eq!(
            drop_target(&[file.clone(), folder.clone()]),
            DropTarget::Import(vec![file.clone(), folder.clone()])
        );
        assert_eq!(
            drop_target(std::slice::from_ref(&project)),
            DropTarget::Project(project.clone())
        );
        assert_eq!(
            drop_target(&[project.clone(), folder.clone()]),
            DropTarget::Project(project),
            "a project file opens instead of importing"
        );
        // A media path is handed to the importer even when it is gone (the
        // probe reports it); something neither media nor a file or folder is
        // not a drop of media.
        assert_eq!(
            drop_target(std::slice::from_ref(&dir.join("missing.mov"))),
            DropTarget::Import(vec![dir.join("missing.mov")])
        );
        assert_eq!(
            drop_target(std::slice::from_ref(&dir.join("missing.txt"))),
            DropTarget::Nothing
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn track_rename_commits_cancels_blurs_and_clears() {
        let mut ws = timeline_workspace("rename-track");
        let snap = ws.backend.snapshot();
        let a1 = snap
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .cloned()
            .expect("audio track");
        // The label stays "A1"; the name is its own field.
        assert_eq!(a1.label, "A1");
        assert_eq!(a1.name, None);

        // Start from the header's double-click/menu core, type, Enter.
        ws.start_track_rename_core(a1.id);
        assert_eq!(ws.ui.text_focus, TextFocus::TrackName);
        for ch in ["v", "o", "i", "c", "e"] {
            press_key(&mut ws, ch);
        }
        assert_eq!(ws.ui.track_name, "voice");
        press_key(&mut ws, "enter");
        assert_eq!(ws.ui.renaming_track, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        let row = ws
            .backend
            .snapshot()
            .timeline
            .tracks
            .into_iter()
            .find(|track| track.id == a1.id)
            .unwrap();
        assert_eq!(row.label, "A1");
        assert_eq!(row.name.as_deref(), Some("voice"));

        // Undo restores the unnamed track.
        ws.backend.with(|backend| backend.undo());
        assert_eq!(
            ws.backend
                .snapshot()
                .timeline
                .tracks
                .into_iter()
                .find(|track| track.id == a1.id)
                .unwrap()
                .name,
            None
        );

        // Esc cancels the draft.
        ws.start_track_rename_core(a1.id);
        for ch in ["X", "Y"] {
            press_key(&mut ws, ch);
        }
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.renaming_track, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(
            ws.backend
                .snapshot()
                .timeline
                .tracks
                .into_iter()
                .find(|track| track.id == a1.id)
                .unwrap()
                .name,
            None
        );

        // A click elsewhere (losing focus) keeps what was typed; a space is
        // typed into the name, not a shortcut. A click inside the painted
        // editor bounds keeps it open.
        ws.start_track_rename_core(a1.id);
        for ch in ["m", "space", "a"] {
            press_key(&mut ws, ch);
        }
        *ws.ui.track_name_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(0.0), px(100.0)),
            size: gpui::size(px(150.0), px(20.0)),
        });
        ws.root_mouse_down_core(px(50.0), px(110.0));
        assert_eq!(ws.ui.renaming_track, Some(a1.id), "inside keeps editing");
        assert_eq!(ws.ui.track_name, "m a");
        ws.root_mouse_down_core(px(600.0), px(600.0));
        assert_eq!(ws.ui.renaming_track, None);
        assert_eq!(ws.ui.track_name, "");
        assert_eq!(
            ws.backend
                .snapshot()
                .timeline
                .tracks
                .into_iter()
                .find(|track| track.id == a1.id)
                .unwrap()
                .name
                .as_deref(),
            Some("m a")
        );

        // An empty draft clears the name.
        ws.start_track_rename_core(a1.id);
        assert_eq!(ws.ui.track_name, "m a");
        for _ in 0..3 {
            press_key(&mut ws, "backspace");
        }
        assert_eq!(ws.ui.track_name, "");
        press_key(&mut ws, "enter");
        assert_eq!(
            ws.backend
                .snapshot()
                .timeline
                .tracks
                .into_iter()
                .find(|track| track.id == a1.id)
                .unwrap()
                .name,
            None
        );
        // An unchanged draft is no undo step (the document revision stays).
        let revision =
            ws.backend.with(|backend| backend.script_state())["model"]["revision"].as_u64();
        ws.start_track_rename_core(a1.id);
        ws.commit_track_rename_core();
        let after = ws.backend.with(|backend| backend.script_state())["model"]["revision"].as_u64();
        assert_eq!(revision, after, "an unchanged name records no undo step");
    }

    #[test]
    fn track_duck_and_menu_state_follow_the_document() {
        let mut ws = timeline_workspace("duck-track");
        let snap = ws.backend.snapshot();
        let audio: Vec<_> = snap
            .timeline
            .tracks
            .iter()
            .filter(|track| track.kind == crate::view_model::TrackKind::Audio)
            .cloned()
            .collect();
        assert!(audio.len() >= 2, "the fixture has two audio tracks");
        let (a1, a2) = (&audio[0], &audio[1]);

        ws.duck_track_core(a2.id, Some(a1.id), None);
        let row = ws
            .backend
            .snapshot()
            .timeline
            .tracks
            .into_iter()
            .find(|track| track.id == a2.id)
            .unwrap();
        assert_eq!(row.duck_under, Some(a1.id));
        assert!(row.ducks_under);
        assert_eq!(row.duck_db, -12.0, "the default duck amount");

        // Changing only the amount keeps the duck target.
        let current_under = row.duck_under;
        ws.duck_track_core(a2.id, current_under, Some(-18.0));
        let row = ws
            .backend
            .snapshot()
            .timeline
            .tracks
            .into_iter()
            .find(|track| track.id == a2.id)
            .unwrap();
        assert_eq!(row.duck_under, Some(a1.id));
        assert_eq!(row.duck_db, -18.0);

        // The menu checks the current choices.
        let snap = ws.backend.snapshot();
        let menu = crate::timeline::track_header::track_menu_items(&row, &snap.timeline.tracks);
        let duck = menu
            .iter()
            .find_map(|item| match item {
                crate::context_menu::MenuItem::Entry(entry) if entry.id == "duck" => Some(entry),
                _ => None,
            })
            .expect("duck submenu");
        let checked: Vec<&str> = duck
            .submenu
            .iter()
            .filter_map(|item| match item {
                crate::context_menu::MenuItem::Entry(entry) if entry.checked => {
                    Some(entry.id.as_str())
                }
                _ => None,
            })
            .collect();
        let under_id = format!("duck-under-{}", a1.id);
        assert_eq!(checked, [under_id.as_str(), "duck-db-18"]);
        // A video track has no Duck Under entry.
        let video = snap
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Video)
            .unwrap();
        let menu = crate::timeline::track_header::track_menu_items(video, &snap.timeline.tracks);
        assert!(menu.iter().all(|item| match item {
            crate::context_menu::MenuItem::Entry(entry) => entry.id != "duck",
            crate::context_menu::MenuItem::Separator => true,
        }));

        // Stopping ducking keeps the amount.
        ws.duck_track_core(a2.id, None, None);
        let row = ws
            .backend
            .snapshot()
            .timeline
            .tracks
            .into_iter()
            .find(|track| track.id == a2.id)
            .unwrap();
        assert_eq!(row.duck_under, None);
        assert!(!row.ducks_under);
        assert_eq!(row.duck_db, -18.0);
    }

    #[test]
    fn context_menu_opens_toggles_submenus_and_closes_outside_or_on_escape() {
        let mut ws = timeline_workspace("menus");
        assert!(ws.ui.context_menu.is_none());
        ws.open_panel_menu_core(40.0, 60.0);
        let menu = ws.ui.context_menu.clone().expect("panel menu");
        assert_eq!(menu.kind, "panel");
        assert_eq!(menu.anchor, (40.0, 60.0));
        // The "View as" entry is the last one and carries the submenu.
        let view_as = menu.items.len() - 1;
        ws.toggle_submenu_core(view_as);
        assert_eq!(
            ws.ui.context_menu.as_ref().unwrap().open_submenu,
            Some(view_as)
        );
        ws.toggle_submenu_core(view_as);
        assert_eq!(ws.ui.context_menu.as_ref().unwrap().open_submenu, None);
        // An entry without a submenu does not open one.
        ws.toggle_submenu_core(0);
        assert_eq!(ws.ui.context_menu.as_ref().unwrap().open_submenu, None);

        // Record the painted bounds: a click inside keeps it open, a click
        // outside closes it.
        let bounds = {
            let menu = ws.ui.context_menu.as_ref().unwrap();
            let mut guard = menu.bounds.lock().unwrap();
            guard.push(Bounds {
                origin: gpui::point(px(6.0), px(6.0)),
                size: gpui::size(px(220.0), px(150.0)),
            });
            guard.clone()
        };
        assert_eq!(bounds.len(), 1);
        ws.root_mouse_down_core(px(50.0), px(50.0));
        assert!(ws.ui.context_menu.is_some(), "inside keeps it open");
        ws.root_mouse_down_core(px(600.0), px(500.0));
        assert!(ws.ui.context_menu.is_none(), "outside closes it");

        // Escape closes an open menu.
        ws.open_panel_menu_core(10.0, 10.0);
        assert!(ws.ui.context_menu.is_some());
        press_key(&mut ws, "escape");
        assert!(ws.ui.context_menu.is_none());

        // A right-click outside the painted menu closes it too; a fresh
        // menu (no bounds painted yet) survives the root's right-click.
        ws.open_panel_menu_core(10.0, 10.0);
        ws.ui
            .context_menu
            .as_ref()
            .unwrap()
            .bounds
            .lock()
            .unwrap()
            .push(Bounds {
                origin: gpui::point(px(6.0), px(6.0)),
                size: gpui::size(px(220.0), px(150.0)),
            });
        ws.root_right_mouse_down_core(px(500.0), px(500.0));
        assert!(ws.ui.context_menu.is_none());
        ws.open_panel_menu_core(10.0, 10.0);
        ws.root_right_mouse_down_core(px(500.0), px(500.0));
        assert!(ws.ui.context_menu.is_some(), "unpainted menu survives");

        // Any menu entry but a submenu toggle closes the menu before it
        // runs (the rule `handle_action` applies); `handle_action` itself
        // needs a Window, so the rule is checked directly.
        assert!(menu_stays_open(&UiAction::ToggleSubmenu(0)));
        for action in [
            UiAction::CancelDelete,
            UiAction::AddAsset(1),
            UiAction::DeleteAsset(1),
            UiAction::MatchSequence(1),
            UiAction::OpenFolder("/m".into()),
            UiAction::SwitchTab(0),
            UiAction::StartRenameTrack(1),
            UiAction::DuckAmount { track: 1, db: -6.0 },
        ] {
            assert!(!menu_stays_open(&action), "{action:?}");
        }
    }

    #[test]
    fn library_menus_drive_delete_and_layout_settings_actions() {
        // The layout toggle's setting value round-trips through the same
        // parse/step helpers the header button and Settings stepper use.
        let dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let scratch = dir.join(format!("editroom-app-layout-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).expect("settings dir");
        let settings = editroom_settings::Settings::load_from(scratch.join("settings.json"));
        let key = editroom_settings::keys::app::MEDIA_LAYOUT;
        assert_eq!(settings.string(key), "thumbnails");
        let ws = editor_workspace(EditorBackend::new(editroom_editor::Editor::empty()));
        assert_eq!(ws.ui.media_layout, MediaLibraryLayout::Thumbnails);
        // The panel menu's View as entries name the two layouts and check
        // the current one.
        let menu = crate::library::panel_menu_items(ws.ui.media_layout);
        let view_as = menu.last().expect("view as");
        let crate::context_menu::MenuItem::Entry(view_as) = view_as else {
            panic!("view as is an entry");
        };
        assert_eq!(view_as.id, "view-as");
        assert_eq!(
            crate::settings_ui::cycle_media_layout(&settings, 1).unwrap(),
            "list"
        );
        assert_eq!(settings.string(key), "list");
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn context_menu_escape_wins_over_a_focused_field_and_keeps_its_focus() {
        let mut ws = timeline_workspace("esc-menu");
        let snap = ws.backend.snapshot();
        let a1 = snap
            .timeline
            .tracks
            .iter()
            .find(|track| track.kind == crate::view_model::TrackKind::Audio)
            .cloned()
            .expect("audio track");

        // A menu opened while the search box has the keyboard: Esc closes the
        // menu and leaves the field focused (it used to blur the field only).
        ws.set_text_focus_core(TextFocus::Search);
        ws.ui.search = "clip".into();
        ws.open_panel_menu_core(10.0, 10.0);
        assert!(ws.ui.context_menu.is_some());
        press_key(&mut ws, "escape");
        assert!(ws.ui.context_menu.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::Search);
        // With no menu open, Esc still leaves the field.
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.text_focus, TextFocus::None);

        // The same order with an inline track rename: the first Esc closes
        // the menu (draft kept), the second cancels the rename.
        ws.start_track_rename_core(a1.id);
        press_key(&mut ws, "a");
        assert_eq!(ws.ui.track_name, "a");
        assert_eq!(ws.ui.text_focus, TextFocus::TrackName);
        ws.open_panel_menu_core(10.0, 10.0);
        press_key(&mut ws, "escape");
        assert!(ws.ui.context_menu.is_none());
        assert_eq!(ws.ui.text_focus, TextFocus::TrackName);
        assert_eq!(ws.ui.renaming_track, Some(a1.id));
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.renaming_track, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        // The cancel kept the old (unnamed) track.
        assert_eq!(
            ws.backend
                .snapshot()
                .timeline
                .tracks
                .into_iter()
                .find(|track| track.id == a1.id)
                .unwrap()
                .name,
            None
        );
    }

    #[test]
    fn inline_track_rename_commits_on_ruler_splitter_marker_and_ignores_editor_double_click() {
        let (mut ws, marker_ids) = marker_workspace(&[("M", 1.0)]);
        let snap = ws.backend.snapshot();
        let audio_tracks: Vec<_> = snap
            .timeline
            .tracks
            .iter()
            .filter(|track| track.kind == crate::view_model::TrackKind::Audio)
            .cloned()
            .collect();
        let a1 = audio_tracks[0].clone();
        let a2 = audio_tracks[1].clone();
        let track_name = |ws: &mut Workspace, id: u64| -> Option<String> {
            ws.backend
                .snapshot()
                .timeline
                .tracks
                .into_iter()
                .find(|track| track.id == id)
                .and_then(|track| track.name)
        };

        // A press on the ruler commits the typed name and ends editing (the
        // editor no longer shows a stale `draft|` with no keyboard).
        ws.start_track_rename_core(a1.id);
        for ch in ["v", "o", "i", "c", "e"] {
            press_key(&mut ws, ch);
        }
        ws.ruler_down_core(px(150.0), px(10.0), false);
        assert_eq!(ws.ui.renaming_track, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(track_name(&mut ws, a1.id).as_deref(), Some("voice"));

        // A press on a splitter band commits too (the band occludes the root
        // hitbox, so it runs the same root mouse-down path).
        ws.start_track_rename_core(a1.id);
        press_key(&mut ws, "2");
        ws.splitter_down_core(true, 200.0, 100.0);
        assert_eq!(ws.ui.renaming_track, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(track_name(&mut ws, a1.id).as_deref(), Some("voice2"));
        ws.root_mouse_up_core(px(200.0), px(100.0));

        // Re-entering rename for the same track (a second double-click on the
        // inline editor) keeps the draft instead of reloading the old name.
        ws.start_track_rename_core(a1.id);
        press_key(&mut ws, "3");
        assert_eq!(ws.ui.track_name, "voice23");
        ws.track_label_double_click_core(a1.id);
        assert_eq!(ws.ui.track_name, "voice23", "draft kept");
        ws.start_track_rename_core(a1.id);
        assert_eq!(ws.ui.track_name, "voice23", "draft kept");
        assert_eq!(ws.ui.renaming_track, Some(a1.id));

        // Opening the marker panel commits the inline rename first.
        assert!(ws.open_marker_panel_core(marker_ids[0]));
        assert_eq!(ws.ui.renaming_track, None);
        assert_eq!(ws.ui.editing_marker, Some(marker_ids[0]));
        assert_eq!(ws.ui.text_focus, TextFocus::MarkerName);
        assert_eq!(track_name(&mut ws, a1.id).as_deref(), Some("voice23"));
        // The marker panel's own Esc still closes it.
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.editing_marker, None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);

        // Double-clicking another track's label commits the first draft and
        // starts the other track's editor.
        ws.start_track_rename_core(a1.id);
        press_key(&mut ws, "4");
        ws.track_label_double_click_core(a2.id);
        assert_eq!(ws.ui.renaming_track, Some(a2.id));
        assert_eq!(track_name(&mut ws, a1.id).as_deref(), Some("voice234"));
    }

    #[test]
    fn reload_asset_toast_only_reports_actual_reloads() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct ReloadProbe {
            result: Result<usize, String>,
            calls: std::sync::Arc<AtomicUsize>,
        }
        impl crate::backend::Backend for ReloadProbe {
            fn snapshot(&mut self) -> WorkspaceView {
                unreachable!("the reload probe is never drawn")
            }
            fn reload_assets(&mut self, _ids: &[u64]) -> Result<usize, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.result.clone()
            }
        }
        let run = |result: Result<usize, String>| -> (Workspace, std::sync::Arc<AtomicUsize>) {
            let calls = std::sync::Arc::new(AtomicUsize::new(0));
            let mut ws = editor_workspace(ReloadProbe {
                result,
                calls: std::sync::Arc::clone(&calls),
            });
            ws.reload_asset_core(1);
            (ws, calls)
        };
        // Nothing reloaded (e.g. the file is missing): no success toast.
        let (ws, calls) = run(Ok(0));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(ws.ui.status, None);
        // One or more reloaded: the success toast.
        let (ws, _) = run(Ok(2));
        assert_eq!(ws.ui.status.as_deref(), Some(i18n::t(Key::StatusReloaded)));
        // A failure shows the error.
        let (ws, _) = run(Err("bad file".into()));
        let status = ws.ui.status.expect("error toast");
        assert!(status.contains("bad file"), "{status}");
        assert_eq!(
            status,
            crate::tf!(i18n::t(Key::StatusReloadFailed), "bad file")
        );
    }

    #[test]
    fn export_overlay_keeps_root_mouse_events_for_the_crop_drag() {
        // Source guard for the GPUI hit-test trap: `.occlude()` on the export
        // overlay's root would stop the root's mouse-move/mouse-up handlers
        // (crop-frame dragging and release), which no in-process core test
        // can observe. The modal dialogs/confirms keep their occluder.
        let source = include_str!("content.rs");
        let start = source.find("fn export_overlay(").expect("export_overlay");
        let rest = &source[start..];
        let end = rest[1..]
            .find("\nfn ")
            .map(|i| i + 1 + 1)
            .unwrap_or(rest.len());
        let body = &rest[..end.min(rest.len())];
        assert!(
            !body.contains("\n        .occlude()"),
            "export_overlay must not occlude its root hitbox"
        );
        // The four modal overlays keep their occluders.
        for name in [
            "fn dialog_overlay(",
            "fn overwrite_overlay(",
            "fn delete_confirm_overlay(",
            "fn confirm_overlay(",
        ] {
            let start = source.find(name).unwrap_or_else(|| panic!("{name}"));
            let rest = &source[start..];
            let end = rest[1..].find("\nfn ").map(|i| i + 2).unwrap_or(rest.len());
            let body = &rest[..end.min(rest.len())];
            assert!(
                body.contains("\n        .occlude()"),
                "{name} must occlude the mouse"
            );
        }
    }

    #[test]
    fn export_crop_drag_moves_and_ends_on_root_mouse_up() {
        let mut ws = timeline_workspace("reframe-root");
        ws.ui.export_open = true;
        ws.ui.export_opts.select_shape(1);
        ws.ui.export_opts.reframe = (0.5, 0.5);
        let bounds = Bounds {
            origin: gpui::point(px(100.0), px(100.0)),
            size: gpui::size(px(state::EXPORT_PREVIEW_W), px(state::EXPORT_PREVIEW_H)),
        };
        *ws.ui.reframe_bounds.lock().unwrap() = Some(bounds);
        let geometry = state::reframe_geometry(
            16.0 / 9.0,
            9.0 / 16.0,
            state::EXPORT_PREVIEW_W,
            state::EXPORT_PREVIEW_H,
            (0.5, 0.5),
        );
        let x = 100.0 + geometry.window.0 + geometry.window.2 / 2.0;
        let y = 100.0 + geometry.window.1 + geometry.window.3 / 2.0;
        assert!(ws.reframe_down_core(x, y));
        assert!(matches!(ws.drag, DragState::Reframe { .. }));
        // A move reaches the root handler (the path `.occlude()` broke).
        assert!(ws.root_mouse_move_core(x + 6.0, y, 900.0, false));
        assert!(matches!(ws.drag, DragState::Reframe { .. }));
        assert!(
            ws.ui.export_opts.reframe.0 > 0.5,
            "{:?}",
            ws.ui.export_opts.reframe
        );
        // Releasing ends the drag instead of leaving it stuck.
        ws.root_mouse_up_core(px(x + 6.0), px(y));
        assert!(matches!(ws.drag, DragState::None));
    }

    #[test]
    fn switching_tabs_reprobes_linked_folders() {
        let (mut ws, dir, folder) = folder_workspace("tab-reprobe");
        assert_eq!(ws.tabs.len(), 1);
        assert!(!ws.backend.snapshot().folders[0].missing);
        ws.open_new_tab();
        assert_eq!(ws.tabs.len(), 2);
        ws.switch_tab(0);
        assert!(!ws.backend.snapshot().folders[0].missing);

        // The folder moves on disk: the cached answer stands until the tab
        // is entered again (a tab switch is a folder-state refresh point).
        std::fs::rename(&folder, dir.join("Moved")).expect("move folder");
        assert!(!ws.backend.snapshot().folders[0].missing);
        ws.switch_tab(1);
        ws.switch_tab(0);
        assert!(
            ws.backend.snapshot().folders[0].missing,
            "entering the tab re-probes its linked folders"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn imported_event_refreshes_the_panel_folder_cache() {
        let mut ws = timeline_workspace("imported-refresh");
        let exists = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let probes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let e = exists.clone();
        let p = probes.clone();
        ws.ui.dir_cache =
            std::sync::Arc::new(crate::folder_cache::DirCache::with_probe(move |path| {
                p.fetch_add(1, Ordering::SeqCst);
                e.load(Ordering::SeqCst) && path == "/media/Future/Sub"
            }));
        // A subfolder cached as missing...
        assert!(!ws.ui.dir_cache.is_dir("/media/Future/Sub"));
        assert_eq!(probes.load(Ordering::SeqCst), 1);
        // ...now exists (e.g. an import brought it in), but the cached
        // answer stands until a refresh point.
        exists.store(true, Ordering::SeqCst);
        assert!(!ws.ui.dir_cache.is_dir("/media/Future/Sub"));
        assert_eq!(probes.load(Ordering::SeqCst), 1);
        // The Imported backend event is a folder refresh point.
        ws.handle_imported_event_core();
        assert!(ws.ui.dir_cache.is_dir("/media/Future/Sub"));
        assert_eq!(probes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn switching_tabs_keeps_each_tabs_open_media_folder() {
        let mut ws = timeline_workspace("tabs-folder");
        ws.ui.media_folder = Some("/media/tab-zero".to_string());
        ws.open_new_tab();
        assert!(
            ws.ui.media_folder.is_none(),
            "the new tab starts at the top"
        );
        ws.ui.media_folder = Some("/media/tab-one".to_string());
        ws.switch_tab(0);
        assert_eq!(ws.ui.media_folder.as_deref(), Some("/media/tab-zero"));
        ws.switch_tab(1);
        assert_eq!(ws.ui.media_folder.as_deref(), Some("/media/tab-one"));
    }

    // ---- caption track (issue 35) -------------------------------------

    /// What a caption edit can change in the mock document (for undo).
    #[derive(Clone, PartialEq)]
    struct CapState {
        blocks: Vec<crate::view_model::CaptionBlockView>,
        style: editroom_project::CaptionStyle,
        hidden: bool,
        present: bool,
    }

    /// A small backend double for the caption UI core: holds the caption
    /// blocks/style/hidden flag by hand (no whisper worker), records every
    /// call, and coalesces consecutive caption edits into one undo step the
    /// way the editor's live session does (the same "caption" key for text
    /// and style).
    struct CaptionMock {
        project: editroom_project::Project,
        clips: Vec<(editroom_editor::ClipId, crate::view_model::ClipView)>,
        blocks: Vec<crate::view_model::CaptionBlockView>,
        style: editroom_project::CaptionStyle,
        hidden: bool,
        present: bool,
        status: crate::view_model::CaptionStatusView,
        notes: Vec<String>,
        selection: Vec<editroom_editor::ClipId>,
        playhead: f64,
        calls: Vec<String>,
        live: Option<CapState>,
        undo_stack: Vec<CapState>,
    }

    impl CaptionMock {
        fn new(blocks: Vec<crate::view_model::CaptionBlockView>) -> Self {
            use editroom_project::{Clip, ClipKind as ProjectClipKind, Project};
            let mut project = Project::new(1920, 1080, 30.0);
            let track = project.video_tracks[0].id;
            let clip_id = editroom_project::Marker::new(0.0, "").id;
            project.clips.push(Clip {
                id: clip_id,
                track_id: track,
                kind: ProjectClipKind::Video,
                start: 0.0,
                duration: 4.0,
                ..Clip::default()
            });
            let view_clip = crate::view_model::ClipView {
                id: 1,
                track: 0,
                kind: crate::view_model::ClipKind::Video,
                name: "clip".into(),
                note: None,
                start: 0.0,
                duration: 4.0,
                speed_percent: None,
                transition_in: None,
                gain_db: 0.0,
                fade_in: 0.0,
                fade_out: 0.0,
                offline: false,
                graded: false,
                tile_w: 48.0,
                selected: false,
                linked: None,
                source: None,
                film_tiles: None,
                waveform: None,
                title_text: None,
                transition_kind: None,
                freeze: false,
                reversed: false,
                text_string: None,
                fade_in_curve: "linear",
                fade_out_curve: "linear",
                linked_selected: false,
                ramp: false,
            };
            CaptionMock {
                project,
                clips: vec![(clip_id, view_clip)],
                blocks,
                style: editroom_project::CaptionStyle::default(),
                hidden: false,
                present: true,
                status: crate::view_model::CaptionStatusView::Ready,
                notes: Vec::new(),
                selection: Vec::new(),
                playhead: 0.0,
                calls: Vec::new(),
                live: None,
                undo_stack: Vec::new(),
            }
        }

        fn state(&self) -> CapState {
            CapState {
                blocks: self.blocks.clone(),
                style: self.style.clone(),
                hidden: self.hidden,
                present: self.present,
            }
        }

        fn restore(&mut self, state: CapState) {
            self.blocks = state.blocks;
            self.style = state.style;
            self.hidden = state.hidden;
            self.present = state.present;
        }

        fn begin_live(&mut self) {
            if self.live.is_none() {
                self.live = Some(self.state());
            }
        }

        fn end_live(&mut self) {
            if let Some(start) = self.live.take()
                && start != self.state()
            {
                self.undo_stack.push(start);
            }
            self.calls.push("end_live".into());
        }
    }

    impl crate::backend::Backend for CaptionMock {
        fn snapshot(&mut self) -> WorkspaceView {
            let captions = crate::view_model::CaptionsView {
                present: self.present,
                hidden: self.hidden,
                style: self.style.clone(),
                blocks: self.blocks.clone(),
                status: self.status.clone(),
                notes: self.notes.clone(),
            };
            let clips = self
                .clips
                .iter()
                .map(|(id, clip)| {
                    let mut clip = clip.clone();
                    clip.selected = self.selection.contains(id);
                    clip
                })
                .collect();
            WorkspaceView {
                project_name: "Captions".into(),
                saved: true,
                editable: true,
                empty: false,
                project_width: 1920,
                project_height: 1080,
                in_point: None,
                out_point: None,
                ready: true,
                decode_failures: 0,
                library: Vec::new(),
                folders: Vec::new(),
                timeline: crate::view_model::TimelineView {
                    tracks: vec![
                        crate::view_model::TrackView {
                            id: 1,
                            kind: crate::view_model::TrackKind::Video,
                            label: "V1".into(),
                            name: None,
                            hidden: false,
                            locked: false,
                            muted: false,
                            solo: false,
                            gain_db: 0.0,
                            duck_under: None,
                            duck_db: -12.0,
                            ducks_under: false,
                        },
                        crate::view_model::TrackView {
                            id: 2,
                            kind: crate::view_model::TrackKind::Audio,
                            label: "A1".into(),
                            name: None,
                            hidden: false,
                            locked: false,
                            muted: false,
                            solo: false,
                            gain_db: 0.0,
                            duck_under: None,
                            duck_db: -12.0,
                            ducks_under: false,
                        },
                    ],
                    clips,
                    markers: Vec::new(),
                    duration: 4.0,
                },
                transport: crate::view_model::TransportState {
                    position: self.playhead,
                    duration: 4.0,
                    fps: 30.0,
                    playing: false,
                    frame: None,
                    overlay_text: None,
                    loop_on: false,
                },
                inspector: crate::backend::inspector_state_for(None, &[], |_| String::new()),
                export: None,
                status: None,
                command_enabled: Vec::new(),
                player_stats: None,
                search: Default::default(),
                magic: Default::default(),
                captions,
            }
        }

        fn timeline(&self) -> Option<editroom_editor::TimelineSnapshot> {
            let mut snapshot = editroom_editor::timeline_map::snapshot(&self.project);
            snapshot.captions = self.present;
            Some(snapshot)
        }

        fn selection(&self) -> Vec<editroom_editor::ClipId> {
            self.selection.clone()
        }

        fn set_selection(&mut self, ids: Vec<editroom_editor::ClipId>) {
            self.selection = ids;
            self.calls.push("set_selection".into());
        }

        fn apply_click(&mut self, clip: editroom_editor::ClipId, extend: bool) {
            if extend {
                if let Some(i) = self.selection.iter().position(|id| *id == clip) {
                    self.selection.remove(i);
                } else {
                    self.selection.push(clip);
                }
            } else {
                self.selection = vec![clip];
            }
            self.calls.push("apply_click".into());
        }

        fn seek(&mut self, to: f64) {
            self.playhead = to;
            self.calls.push(format!("seek:{to:.3}"));
        }

        fn set_caption_text(&mut self, block_id: &str, text: &str) -> Result<(), String> {
            self.begin_live();
            self.calls.push(format!("text:{block_id}={text}"));
            // Like the project's caption fixer (`Project.set_caption_text`):
            // the words are split on whitespace and kept at the original
            // words' slots, so a newline becomes a word break.
            let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some(block) = self.blocks.iter_mut().find(|b| b.id == block_id) {
                if normalized.is_empty() {
                    self.blocks.retain(|b| b.id != block_id);
                } else {
                    block.text = normalized;
                }
                Ok(())
            } else {
                Err(format!("no caption block {block_id:?}"))
            }
        }

        fn caption_block(&self, block_id: &str) -> Option<crate::view_model::CaptionBlockView> {
            self.blocks.iter().find(|b| b.id == block_id).cloned()
        }

        fn set_caption_style(
            &mut self,
            style: editroom_project::CaptionStyle,
        ) -> Result<(), String> {
            if !self.present {
                return Err("no caption track".into());
            }
            self.begin_live();
            self.style = style;
            self.calls.push("style".into());
            Ok(())
        }

        fn reset_caption_style(&mut self) -> Result<(), String> {
            if !self.present {
                return Err("no caption track".into());
            }
            self.begin_live();
            self.style = crate::actions::plain_caption_style(&self.style);
            self.calls.push("reset_style".into());
            self.end_live();
            Ok(())
        }

        fn set_captions_hidden(&mut self, hidden: bool) -> Result<(), String> {
            if !self.present {
                return Err("no caption track".into());
            }
            self.begin_live();
            self.hidden = hidden;
            self.calls.push("hidden".into());
            self.end_live();
            Ok(())
        }

        fn remove_caption_track(&mut self) -> Result<(), String> {
            if !self.present {
                return Err("no caption track".into());
            }
            self.begin_live();
            self.present = false;
            self.blocks.clear();
            self.hidden = false;
            self.calls.push("remove_track".into());
            self.end_live();
            Ok(())
        }

        fn remove_captions_from_clip(&mut self, clip_view_id: u64) -> Result<usize, String> {
            if !self.present {
                return Err("no caption track".into());
            }
            self.begin_live();
            self.calls.push(format!("remove_clip:{clip_view_id}"));
            let before = self.blocks.len();
            self.blocks.retain(|b| b.clip_id != Some(clip_view_id));
            if self.blocks.is_empty() {
                self.present = false;
                self.hidden = false;
            }
            self.end_live();
            Ok(usize::from(before != self.blocks.len()))
        }

        fn end_live_edit(&mut self) {
            self.end_live();
        }

        fn discard_live_edit(&mut self) {
            if let Some(start) = self.live.take() {
                self.restore(start);
            }
            self.calls.push("discard_live".into());
        }

        fn undo(&mut self) {
            if self.live.is_some() {
                self.end_live();
            }
            if let Some(state) = self.undo_stack.pop() {
                self.restore(state);
            }
            self.calls.push("undo".into());
        }
    }

    fn caption_block(
        id: &str,
        start: f64,
        end: f64,
        text: &str,
    ) -> crate::view_model::CaptionBlockView {
        crate::view_model::CaptionBlockView {
            id: id.to_string(),
            clip_id: Some(1),
            start,
            end,
            text: text.to_string(),
            words: text
                .split_whitespace()
                .enumerate()
                .map(|(i, word)| crate::view_model::CaptionWordView {
                    start: start + i as f64 * 0.1,
                    end: start + i as f64 * 0.1 + 0.1,
                    text: word.to_string(),
                })
                .collect(),
        }
    }

    /// A workspace on a 4 s clip with caption blocks b1 (1..2 s "hello
    /// world") and b2 (2.5..3.5 s "again") and 800×800 lane bounds at the
    /// origin (window y = content y: caption row 0..30, V2 row 57..111,
    /// V1 row 120..174).
    fn caption_workspace(blocks: Vec<crate::view_model::CaptionBlockView>) -> Workspace {
        let mock = CaptionMock::new(blocks);
        let ws = editor_workspace(mock);
        *ws.ui.lane_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(800.0), px(800.0)),
        });
        ws
    }

    fn two_captions() -> Workspace {
        caption_workspace(vec![
            caption_block("b1", 1.0, 2.0, "hello world"),
            caption_block("b2", 2.5, 3.5, "again"),
        ])
    }

    fn click(ws: &mut Workspace, x: f32, y: f32, shift: bool) {
        ws.lanes_down_core(px(x), px(y), shift, false);
        ws.lanes_up_core(px(x), px(y));
    }

    #[test]
    fn caption_row_click_selects_toggles_and_blank_clears() {
        let mut ws = two_captions();
        // b1 spans x 200..400 at 200 px/s; the caption row is window y 0..30.
        click(&mut ws, 300.0, 15.0, false);
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        assert!(!ws.ui.captions_focused);
        // ⇧ adds the second, ⇧ again takes the first away.
        click(&mut ws, 600.0, 15.0, true);
        assert_eq!(
            ws.ui.caption_selection,
            vec!["b1".to_string(), "b2".to_string()]
        );
        click(&mut ws, 300.0, 15.0, true);
        assert_eq!(ws.ui.caption_selection, vec!["b2".to_string()]);
        // A plain click on empty caption track clears the pick.
        click(&mut ws, 10.0, 15.0, false);
        assert!(ws.ui.caption_selection.is_empty());
        // Picking a caption lets the clips go (selectCaptions).
        let clip = ws.backend.with(|backend| backend.timeline()).unwrap().clips[0].id;
        ws.backend.with(|backend| backend.apply_click(clip, false));
        assert_eq!(ws.backend.with(|backend| backend.selection()).len(), 1);
        click(&mut ws, 300.0, 15.0, false);
        assert!(ws.backend.with(|backend| backend.selection()).is_empty());
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        // A click just outside a block's rect (±2 pt) still picks it; the
        // block's left edge is 200.
        click(&mut ws, 198.5, 15.0, false);
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
    }

    #[test]
    fn caption_marquee_selects_intersecting_blocks() {
        let mut ws = two_captions();
        // Drag from empty caption track at x 150 (0.75 s) to x 710 (3.55 s):
        // both blocks intersect the box.
        ws.lanes_down_core(px(150.0), px(15.0), false, false);
        assert!(matches!(ws.drag, DragState::CaptionMarquee { .. }));
        ws.lanes_move_core(px(710.0), px(25.0), false, false);
        assert_eq!(
            ws.ui.caption_selection,
            vec!["b1".to_string(), "b2".to_string()]
        );
        // Narrowing the box drops the block it no longer touches.
        ws.lanes_move_core(px(450.0), px(25.0), false, false);
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        ws.lanes_up_core(px(450.0), px(25.0));
        assert!(matches!(ws.drag, DragState::None));
        // ⇧ starts from what is already picked: click b1, then shift-drag a
        // box over b2.
        click(&mut ws, 300.0, 15.0, false);
        ws.lanes_down_core(px(710.0), px(5.0), true, false);
        ws.lanes_move_core(px(450.0), px(25.0), false, false);
        assert_eq!(
            ws.ui.caption_selection,
            vec!["b1".to_string(), "b2".to_string()]
        );
        ws.lanes_up_core(px(450.0), px(25.0));
        // A drag from a block without ⇧ starts over from that block.
        ws.lanes_down_core(px(600.0), px(15.0), false, false);
        ws.lanes_move_core(px(610.0), px(20.0), false, false);
        assert_eq!(ws.ui.caption_selection, vec!["b2".to_string()]);
        ws.lanes_up_core(px(610.0), px(20.0));
    }

    #[test]
    fn caption_double_click_selects_seeks_to_the_middle_and_focuses_the_text_field() {
        let mut ws = two_captions();
        ws.ui.text_focus = TextFocus::None;
        // Double-click b1 at x 300, caption row y 15 (playhead at 0, outside).
        ws.lanes_down_clicks_core(px(300.0), px(15.0), false, false, 2);
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_edit_block.as_deref(), Some("b1"));
        assert_eq!(ws.ui.caption_text.text, "hello world");
        assert_eq!(ws.ui.caption_edit_request, None, "taken by the field");
        assert!((ws.backend.snapshot().transport.position - 1.5).abs() < 1e-9);
        // A request on its own is kept until the field shows that block,
        // then taken: the playhead moves onto it if it is elsewhere.
        let mut ws = two_captions();
        ws.request_caption_edit_core("b2");
        assert_eq!(ws.ui.caption_selection, vec!["b2".to_string()]);
        assert_eq!(ws.ui.caption_edit_request.as_deref(), Some("b2"));
        ws.take_caption_edit_request_core();
        assert_eq!(ws.ui.caption_edit_request, None);
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_edit_block.as_deref(), Some("b2"));
        assert_eq!(ws.ui.caption_text.text, "again");
        assert!((ws.backend.snapshot().transport.position - 3.0).abs() < 1e-9);
        // Clicking the text field (focus without a request) focuses and
        // seeds it too.
        ws.ui.text_focus = TextFocus::None;
        ws.ui.caption_edit_block = None;
        ws.ui.caption_text.set_text("");
        ws.focus_caption_text_core();
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_edit_block.as_deref(), Some("b2"));
        assert_eq!(ws.ui.caption_text.text, "again");
    }

    #[test]
    fn caption_clip_click_and_header_focus_release_captions() {
        let mut ws = two_captions();
        click(&mut ws, 300.0, 15.0, false);
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        // Click the V1 clip (the project's two video tracks draw V2 then
        // V1; with the caption row V1 is content y 120..174) at x 400: the
        // clip is picked and the captions are let go (selection observer).
        ws.lanes_down_clicks_core(px(400.0), px(140.0), false, false, 1);
        assert!(ws.ui.caption_selection.is_empty());
        assert!(!ws.ui.captions_focused);
        assert_eq!(ws.backend.with(|backend| backend.selection()).len(), 1);
        ws.lanes_up_core(px(400.0), px(140.0));
        // The caption header's click: clips and captions are let go, the
        // caption style shows (focusCaptions).
        ws.focus_captions_core();
        assert!(ws.ui.captions_focused);
        assert!(ws.ui.caption_selection.is_empty());
        assert!(ws.backend.with(|backend| backend.selection()).is_empty());
        // A click on the empty new-video strip also releases captions.
        ws.focus_captions_core();
        ws.lanes_down_clicks_core(px(10.0), px(40.0), false, false, 1);
        assert!(!ws.ui.captions_focused);
        ws.lanes_up_core(px(10.0), px(40.0));
    }

    #[test]
    fn caption_delete_hidden_remove_track_and_prune_are_one_step_each() {
        // Hidden toggle: one undo step.
        let mut ws = two_captions();
        ws.caption_hidden_core(true);
        assert!(ws.backend.snapshot().captions.hidden);
        ws.backend.with(|backend| backend.undo());
        assert!(!ws.backend.snapshot().captions.hidden);
        // Delete Selected Captions: both picked blocks' words go in one
        // undo step; Undo brings both back.
        ws.select_captions_core(vec!["b1".into(), "b2".into()]);
        ws.delete_selected_captions_core();
        assert!(ws.ui.caption_selection.is_empty());
        assert!(ws.backend.snapshot().captions.blocks.is_empty());
        ws.backend.with(|backend| backend.undo());
        let view = ws.backend.snapshot();
        let texts: Vec<&str> = view
            .captions
            .blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect();
        assert_eq!(texts, vec!["hello world", "again"]);
        // The Delete command (⌫ / toolbar) goes to the picked captions when
        // no clip is picked.
        ws.select_captions_core(vec!["b2".into()]);
        ws.run_command_core("delete", None);
        let view = ws.backend.snapshot();
        assert_eq!(view.captions.blocks.len(), 1);
        assert_eq!(view.captions.blocks[0].id, "b1");
        assert!(ws.ui.caption_selection.is_empty());
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks.len(), 2);
        // Remove Caption Track: the track and picks go; Undo restores them.
        ws.focus_captions_core();
        ws.remove_caption_track_core();
        let view = ws.backend.snapshot();
        assert!(!view.captions.present);
        assert!(!ws.ui.captions_focused);
        ws.backend.with(|backend| backend.undo());
        assert!(ws.backend.snapshot().captions.present);
        // A picked caption that disappears is pruned on the next sync; a
        // picked clip releases captions the way the original's selection
        // observer does.
        ws.select_captions_core(vec!["b1".into(), "b2".into()]);
        ws.backend.with(|backend| {
            backend.set_caption_text("b2", "").expect("empty b2");
            backend.end_live_edit();
        });
        let view = ws.backend.snapshot();
        ws.sync_caption_state_from_snapshot(&view);
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        let clip = ws.backend.with(|backend| backend.timeline()).unwrap().clips[0].id;
        ws.backend.with(|backend| backend.apply_click(clip, false));
        let view = ws.backend.snapshot();
        ws.sync_caption_state_from_snapshot(&view);
        assert!(ws.ui.caption_selection.is_empty());
        assert!(!ws.ui.captions_focused);
    }

    #[test]
    fn caption_text_typing_is_live_commits_on_enter_and_rolls_back_on_escape() {
        let mut ws = two_captions();
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_edit_block.as_deref(), Some("b1"));
        assert_eq!(ws.ui.caption_text.text, "hello world");
        assert!((ws.backend.snapshot().transport.position - 1.5).abs() < 1e-9);
        // Typing edits the block at once (live set_caption_text).
        ws.ui.caption_text.set_text("hi there");
        ws.caption_text_typed_core();
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hi there");
        // Keystrokes reach the buffer through the shared text-field path.
        let keystroke = gpui::Keystroke {
            modifiers: gpui::Modifiers::default(),
            key: "s".to_string(),
            key_char: Some("s".to_string()),
        };
        ws.handle_key_core(&keystroke, None, None);
        assert_eq!(ws.ui.caption_text.text, "hi theres");
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hi theres");
        // Enter commits one undo step and leaves the field.
        press_key(&mut ws, "enter");
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert_eq!(ws.ui.caption_text.text, "");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // Esc throws the live typing away and restores the block.
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("changed");
        ws.caption_text_typed_core();
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "changed");
        press_key(&mut ws, "escape");
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        assert_eq!(ws.ui.caption_text.text, "hello world");
        // Whitespace alone is not sent while typing; Enter on an empty
        // field discards the live text and leaves the words out.
        ws.focus_caption_text_core();
        let calls_before = {
            let view = ws.backend.snapshot();
            view.captions.blocks.len()
        };
        assert_eq!(calls_before, 2);
        ws.ui.caption_text.set_text("   ");
        ws.caption_text_typed_core();
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        press_key(&mut ws, "enter");
        let view = ws.backend.snapshot();
        assert_eq!(view.captions.blocks.len(), 1);
        assert_eq!(view.captions.blocks[0].id, "b2");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks.len(), 2);
        // Leaving the field by clicking elsewhere commits it (blur).
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("blurred");
        ws.caption_text_typed_core();
        ws.set_text_focus_core(TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "blurred");
        // Leaving the caption text edit on a tab switch commits as well.
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("switched");
        ws.caption_text_typed_core();
        ws.commit_caption_text_edit_core();
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "switched");
        ws.select_captions_core(vec!["b1".into()]);
        clear_transient_ui(&mut ws.ui);
        assert!(ws.ui.caption_text.text.is_empty());
        assert!(ws.ui.caption_selection.is_empty());
    }

    #[test]
    fn caption_transient_state_clears_and_style_changes_are_discrete_steps() {
        let mut ws = two_captions();
        ws.select_captions_core(vec!["b1".into()]);
        ws.ui.caption_shadow_open = true;
        ws.ui.caption_transform_open = true;
        clear_transient_ui(&mut ws.ui);
        assert!(ws.ui.caption_selection.is_empty());
        assert!(!ws.ui.captions_focused);
        assert_eq!(ws.ui.caption_edit_request, None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert!(ws.ui.caption_style_open);
        assert!(!ws.ui.caption_shadow_open);
        assert!(!ws.ui.caption_transform_open);
        // One style edit is its own undo step: set_caption_style + end.
        ws.apply_caption_style_change_core(CaptionStyleChange::Size(80.0));
        assert_eq!(ws.backend.snapshot().captions.style.size, 80.0);
        ws.apply_caption_style_change_core(CaptionStyleChange::Reveal(true));
        assert!(ws.backend.snapshot().captions.style.reveals());
        // Undo takes back only the last discrete change.
        ws.backend.with(|backend| backend.undo());
        let view = ws.backend.snapshot();
        assert_eq!(view.captions.style.size, 80.0);
        assert!(!view.captions.style.reveals());
        // Style Reset: the plain look returns, keeping shadow/x/y.
        ws.apply_caption_style_change_core(CaptionStyleChange::ShadowReset);
        ws.apply_caption_style_change_core(CaptionStyleChange::ShadowOpacity(0.4));
        ws.apply_caption_style_change_core(CaptionStyleChange::X(Some(0.3)));
        ws.caption_reset_style_core();
        let style = ws.backend.snapshot().captions.style;
        assert_eq!(style.size, 64.0);
        assert!(!style.reveals());
        assert_eq!(style.x, Some(0.3));
        assert_eq!(style.shadow.as_ref().map(|s| s.opacity), Some(0.4));
        // The font picker: opening loads the families and focuses the
        // search; the search filters case-insensitively (System first);
        // picking a family applies it as one undo step and closes; System
        // (or blank) goes back to the heavy system font; an unknown family
        // name is kept as given (the button still shows it).
        ws.script_caption_font_open(vec![
            "Arial".into(),
            "Helvetica".into(),
            "Helvetica Neue".into(),
        ]);
        assert!(ws.ui.caption_font_picker_open);
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionFontSearch);
        assert_eq!(
            inspector::caption_font_choices(&ws.ui.caption_fonts, "helv", "System"),
            vec!["Helvetica".to_string(), "Helvetica Neue".to_string()]
        );
        assert_eq!(
            inspector::caption_font_choices(&ws.ui.caption_fonts, "", "System"),
            vec![
                String::new(),
                "Arial".to_string(),
                "Helvetica".to_string(),
                "Helvetica Neue".to_string()
            ]
        );
        ws.caption_pick_font_core("Helvetica Neue");
        assert_eq!(
            ws.backend.snapshot().captions.style.font_name.as_deref(),
            Some("Helvetica Neue")
        );
        assert!(!ws.ui.caption_font_picker_open);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        ws.script_caption_font_open(vec!["Arial".into()]);
        ws.script_caption_font_pick("No Such Font")
            .expect("unknown family");
        assert_eq!(
            ws.backend.snapshot().captions.style.font_name.as_deref(),
            Some("No Such Font")
        );
        ws.script_caption_font_open(vec![]);
        ws.script_caption_font_pick("system").expect("system font");
        assert_eq!(ws.backend.snapshot().captions.style.font_name, None);
        // The open picker's Esc closes it without changing the font.
        ws.script_caption_font_open(vec!["Arial".into()]);
        assert!(ws.ui.caption_font_picker_open);
        press_key(&mut ws, "escape");
        assert!(!ws.ui.caption_font_picker_open);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        // The colour palette: a swatch applies its colour to the open
        // target and closes; the palette's own colour values are exposed.
        ws.script_caption_color_open("text").expect("open palette");
        assert_eq!(ws.ui.caption_color_picker, Some(CaptionColorTarget::Text));
        assert_eq!(
            crate::actions::caption_palette_color(2).map(|(_, hex)| hex),
            Some("#FFD640".to_string())
        );
        ws.script_caption_color_pick("text", 2)
            .expect("pick swatch");
        assert_eq!(ws.ui.caption_color_picker, None);
        let color = ws.backend.snapshot().captions.style.text_color;
        assert!((color.r - 1.0).abs() < 1e-9);
        assert!((color.g - 0.84).abs() < 0.01);
        assert!((color.b - 0.25).abs() < 0.01);
        // Picking without an open palette (a stale script step) is refused.
        assert!(ws.script_caption_color_pick("text", 0).is_err());
        ws.ui.text_focus = TextFocus::None;
        // A hex colour applies to the focused target only.
        ws.caption_focus_color_core(CaptionColorTarget::Text);
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionColor);
        assert_eq!(ws.ui.caption_color, "#FFD640");
        ws.ui.caption_color = "#00FF00".into();
        // Another row's Apply (and an Apply without that field focused) is
        // a no-op: neither the Text draft nor Outline is touched.
        ws.caption_color_apply_core(CaptionColorTarget::Outline);
        let style = ws.backend.snapshot().captions.style;
        assert_eq!(style.outline_color, editroom_project::Rgba::BLACK);
        assert_eq!(
            style.text_color,
            crate::actions::caption_palette_color(2).expect("swatch").0
        );
        ws.caption_color_apply_core(CaptionColorTarget::Text);
        let color = ws.backend.snapshot().captions.style.text_color;
        assert!((color.g - 1.0).abs() < 1e-9 && color.r == 0.0);
        ws.ui.caption_color = "not a colour".into();
        ws.caption_color_apply_core(CaptionColorTarget::Text);
        assert!(
            ws.ui
                .status
                .as_deref()
                .is_some_and(|status| status.contains("not a colour")),
            "invalid colour is reported: {:?}",
            ws.ui.status
        );
        // An unfocused empty colour field is not reported as invalid.
        ws.ui.text_focus = TextFocus::None;
        ws.ui.caption_color.clear();
        ws.ui.status = None;
        ws.caption_color_apply_core(CaptionColorTarget::Text);
        assert!(ws.ui.status.is_none());
    }

    #[test]
    fn caption_text_edit_and_style_edits_stay_separate_undo_steps() {
        let mut ws = two_captions();
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("hi there");
        ws.caption_text_typed_core();
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hi there");
        // A style control while the text field is still focused commits
        // the words first (blur-commit) and then the style: two undo steps.
        ws.apply_caption_style_change_core(CaptionStyleChange::Bold(false));
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert_eq!(ws.ui.caption_text.text, "");
        let view = ws.backend.snapshot();
        assert!(!view.captions.style.is_bold());
        assert_eq!(view.captions.blocks[0].text, "hi there");
        // Undo once takes back only the style...
        ws.backend.with(|backend| backend.undo());
        let view = ws.backend.snapshot();
        assert!(view.captions.style.is_bold());
        assert_eq!(view.captions.blocks[0].text, "hi there");
        // ...and once more the words.
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // Typing, then a style change, then Esc: the words were already
        // committed, so Esc has nothing to roll back (it is a plain key).
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("typed once");
        ws.caption_text_typed_core();
        ws.apply_caption_style_change_core(CaptionStyleChange::Reveal(true));
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        press_key(&mut ws, "escape");
        let view = ws.backend.snapshot();
        assert_eq!(view.captions.blocks[0].text, "typed once");
        assert!(view.captions.style.reveals());
        ws.backend.with(|backend| backend.undo());
        assert!(!ws.backend.snapshot().captions.style.reveals());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "typed once");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // The same through the Reset entry points: Style Reset and
        // Shadow/Transform Reset also commit the open text edit first.
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("reset words");
        ws.caption_text_typed_core();
        ws.caption_reset_style_core();
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "reset words");
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("moved words");
        ws.caption_text_typed_core();
        ws.apply_caption_style_change_core(CaptionStyleChange::TransformReset);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "moved words");
    }

    #[test]
    fn caption_field_click_outside_blurs_and_commits() {
        let mut ws = two_captions();
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("blur words");
        ws.caption_text_typed_core();
        // The inspector field's bounds sit to the right of the 800x800 lane
        // area (window coords), like the real panel.
        let text_box = Bounds {
            origin: gpui::point(px(1000.0), px(100.0)),
            size: gpui::size(px(200.0), px(22.0)),
        };
        ws.ui
            .caption_field_bounds
            .lock()
            .unwrap()
            .insert("caption-text-field", text_box);
        // A press inside the field keeps the cursor and the draft.
        ws.root_mouse_down_core(px(1050.0), px(110.0));
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_edit_block.as_deref(), Some("b1"));
        assert_eq!(ws.ui.caption_text.text, "blur words");
        // A press on another control outside the field and outside the
        // timeline (e.g. the Bold button) blurs and commits the typed words
        // as one undo step; a style edit after that is a second step.
        ws.root_mouse_down_core(px(900.0), px(300.0));
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert_eq!(ws.ui.caption_text.text, "");
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "blur words");
        ws.apply_caption_style_change_core(CaptionStyleChange::Bold(false));
        assert!(!ws.backend.snapshot().captions.style.is_bold());
        ws.backend.with(|backend| backend.undo());
        assert!(ws.backend.snapshot().captions.style.is_bold());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "blur words");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // The font picker popover closes on a press outside its card and
        // its button (inside keeps it open), without changing the style.
        ws.ui.text_focus = TextFocus::None;
        ws.ui.caption_field_bounds.lock().unwrap().insert(
            "caption-font-picker",
            Bounds {
                origin: gpui::point(px(1000.0), px(100.0)),
                size: gpui::size(px(150.0), px(28.0)),
            },
        );
        ws.script_caption_font_open(vec!["Helvetica".into()]);
        assert!(ws.ui.caption_font_picker_open);
        *ws.ui.caption_font_picker_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(1000.0), px(100.0)),
            size: gpui::size(px(260.0), px(360.0)),
        });
        ws.root_mouse_down_core(px(1050.0), px(150.0));
        assert!(
            ws.ui.caption_font_picker_open,
            "a press inside the card keeps it open"
        );
        ws.root_mouse_down_core(px(900.0), px(600.0));
        assert!(!ws.ui.caption_font_picker_open);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.backend.snapshot().captions.style.font_name, None);
        // The colour palette also closes on a press outside its card and
        // swatch, and keeps open inside.
        ws.ui.caption_field_bounds.lock().unwrap().insert(
            crate::content::caption_swatch_key(CaptionColorTarget::Text),
            Bounds {
                origin: gpui::point(px(1000.0), px(100.0)),
                size: gpui::size(px(18.0), px(18.0)),
            },
        );
        ws.script_caption_color_open("text").expect("open palette");
        *ws.ui.caption_color_picker_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(1000.0), px(124.0)),
            size: gpui::size(px(168.0), px(64.0)),
        });
        ws.root_mouse_down_core(px(1050.0), px(150.0));
        assert_eq!(ws.ui.caption_color_picker, Some(CaptionColorTarget::Text));
        ws.root_mouse_down_core(px(900.0), px(600.0));
        assert_eq!(ws.ui.caption_color_picker, None);
        ws.caption_focus_color_core(CaptionColorTarget::Highlight);
        ws.ui.caption_field_bounds.lock().unwrap().insert(
            "caption-highlight-color-field",
            Bounds {
                origin: gpui::point(px(1000.0), px(200.0)),
                size: gpui::size(px(100.0), px(22.0)),
            },
        );
        ws.root_mouse_down_core(px(1050.0), px(210.0));
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionColor);
        ws.root_mouse_down_core(px(900.0), px(10.0));
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert!(ws.backend.snapshot().captions.style.highlight);
    }

    #[test]
    fn caption_double_click_focus_survives_the_same_event_root_mouse_down() {
        let mut ws = two_captions();
        // The lanes handler runs first (bubble), then the root's handler
        // gets the same press: a double-click on the caption block focuses
        // the text field inside `lanes_down_clicks_core`, and the root's
        // click-elsewhere blur must not clear it because the press is in the
        // lanes area.
        ws.lanes_down_clicks_core(px(300.0), px(15.0), false, false, 2);
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        ws.root_mouse_down_core(px(300.0), px(15.0));
        assert_eq!(
            ws.ui.text_focus,
            TextFocus::CaptionText,
            "a caption double-click keeps the text field focused"
        );
        assert_eq!(ws.ui.caption_edit_block.as_deref(), Some("b1"));
        assert_eq!(ws.ui.caption_text.text, "hello world");
        assert_eq!(ws.ui.caption_edit_request, None);
        // Typing in the focused field edits the caption live.
        ws.ui.caption_text.insert(" now");
        ws.caption_text_typed_core();
        assert_eq!(
            ws.backend.snapshot().captions.blocks[0].text,
            "hello world now"
        );
        // The next press in the lanes is handled by the lanes handler (which
        // commits and clears the old focus itself); the root's blur also
        // stays out of the timeline.
        ws.lanes_down_clicks_core(px(600.0), px(15.0), false, false, 1);
        ws.root_mouse_down_core(px(600.0), px(15.0));
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert_eq!(ws.ui.caption_selection, vec!["b2".to_string()]);
        assert_eq!(
            ws.backend.snapshot().captions.blocks[0].text,
            "hello world now"
        );
        // A press on the ruler is also timeline (ruler_down_core owns the
        // blur); the root handler leaves a focused caption field alone.
        ws.focus_caption_text_core();
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        *ws.ui.ruler_bounds.lock().unwrap() = Some(Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(800.0), px(26.0)),
        });
        ws.root_mouse_down_core(px(300.0), px(10.0));
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        // ...while a click in the inspector (outside the timeline bounds)
        // still blurs and commits.
        ws.root_mouse_down_core(px(900.0), px(300.0));
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
    }

    #[test]
    fn caption_script_verbs_drive_selection_focus_edit_and_delete() {
        let mut ws = two_captions();
        ws.script_caption_select("0", false).expect("select");
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        ws.script_caption_select("b2", true).expect("toggle");
        assert_eq!(
            ws.ui.caption_selection,
            vec!["b1".to_string(), "b2".to_string()]
        );
        assert!(ws.script_caption_select("9", false).is_err());
        assert!(ws.script_caption_select("nope", false).is_err());
        ws.script_caption_focus();
        assert!(ws.ui.captions_focused);
        assert!(ws.ui.caption_selection.is_empty());
        let state = ws.script_ui_state();
        assert_eq!(state["caption_inspector"], true);
        assert_eq!(state["captions_focused"], true);
        assert_eq!(state["caption_sections"]["shadow"], false);
        assert_eq!(state["caption_sections"]["style"], true);
        ws.script_caption_edit("0").expect("edit");
        let state = ws.script_ui_state();
        assert_eq!(state["text_focus"], "caption_text");
        assert_eq!(state["caption_edit_request"], serde_json::Value::Null);
        assert_eq!(state["caption_edit_block"], "b1");
        assert!((ws.backend.snapshot().transport.position - 1.5).abs() < 1e-9);
        ws.script_caption_type("typed words").expect("type");
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "typed words");
        ws.script_caption_cancel().expect("cancel");
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        ws.script_caption_edit("0").expect("edit again");
        ws.script_caption_type("committed words").expect("type");
        ws.script_caption_commit().expect("commit");
        assert_eq!(
            ws.backend.snapshot().captions.blocks[0].text,
            "committed words"
        );
        ws.script_caption_select("0", false).expect("select");
        ws.script_caption_delete().expect("delete");
        let view = ws.backend.snapshot();
        assert_eq!(view.captions.blocks.len(), 1);
        assert_eq!(view.captions.blocks[0].id, "b2");
        assert!(ws.script_caption_cancel().is_err());
        // The other caption script verbs still go through the backend and
        // are reflected in the UI snapshot.
        ws.script_caption_style("size", "80").expect("size");
        assert_eq!(ws.backend.snapshot().captions.style.size, 80.0);
        ws.script_caption_hidden(true).expect("hidden");
        assert!(ws.backend.snapshot().captions.hidden);
        let state = ws.script_ui_state();
        assert_eq!(state["captions_focused"], false);
        assert_eq!(
            state["caption_selection"].as_array().map(|a| a.len()),
            Some(0)
        );
        ws.script_caption_remove_track().expect("remove track");
        assert!(!ws.backend.snapshot().captions.present);
    }
    #[test]
    fn caption_text_field_cursor_selection_clipboard_and_newlines() {
        let mut ws = two_captions();
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        assert_eq!(ws.ui.caption_text.text, "hello world");
        assert_eq!(ws.ui.caption_text.cursor, 11);
        assert_eq!(ws.ui.caption_text.selection(), None);
        let key = |ws: &mut Workspace, name: &str, shift: bool, platform: bool| {
            let modifiers = gpui::Modifiers {
                shift,
                platform,
                ..Default::default()
            };
            let keystroke = gpui::Keystroke {
                modifiers,
                key: name.to_string(),
                key_char: (name.chars().count() == 1 && !platform).then(|| name.to_string()),
            };
            ws.handle_key_core(&keystroke, None, None);
        };
        // ←/→ move the cursor without touching the caption; ⇧Home selects.
        key(&mut ws, "left", false, false);
        assert_eq!(ws.ui.caption_text.cursor, 10);
        key(&mut ws, "right", false, false);
        assert_eq!(ws.ui.caption_text.cursor, 11);
        key(&mut ws, "home", true, false);
        assert_eq!(ws.ui.caption_text.selection(), Some((0, 11)));
        assert_eq!(ws.ui.caption_text.selected_text(), Some("hello world"));
        // ⌘C copies the selection, ⌘V pastes it at the cursor, replacing a
        // selection; ⌘A selects everything; ⌫ removes the selection. The
        // script/test path has no App, so the shell's own clipboard holds it.
        key(&mut ws, "c", false, true);
        assert_eq!(ws.ui.text_clipboard.as_deref(), Some("hello world"));
        key(&mut ws, "a", false, true);
        assert_eq!(ws.ui.caption_text.selection(), Some((0, 11)));
        key(&mut ws, "v", false, true);
        assert_eq!(ws.ui.caption_text.text, "hello world");
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // Paste twice to prove it inserts at the cursor, then Esc rolls the
        // live typing back to the block's words.
        key(&mut ws, "v", false, true);
        assert_eq!(ws.ui.caption_text.text, "hello worldhello world");
        assert_eq!(
            ws.backend.snapshot().captions.blocks[0].text,
            "hello worldhello world"
        );
        key(&mut ws, "escape", false, false);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // ⇧↩ inserts a newline (plain ↩ commits, the original onSubmit):
        // the buffer is two lines, ↑/↓ move between them, and Enter commits
        // the words as one undo step.
        ws.focus_caption_text_core();
        key(&mut ws, "end", false, false);
        key(&mut ws, "enter", true, false);
        assert_eq!(ws.ui.caption_text.text, "hello world\n");
        assert_eq!(ws.caption_text_lines().len(), 2);
        assert_eq!(ws.ui.caption_text.cursor, 12);
        // The typed newline is live: whitespace is collapsed by the caption
        // fixer, so the block's words are unchanged.
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        key(&mut ws, "up", false, false);
        assert_eq!(
            ws.ui.caption_text.cursor, 0,
            "↑ to the first line's column 0"
        );
        key(&mut ws, "down", false, false);
        assert_eq!(ws.ui.caption_text.cursor, 12, "↓ back to the empty line");
        // Typing on the second line inserts there (the cursor is at 12).
        for ch in ["f", "o", "x"] {
            let keystroke = gpui::Keystroke {
                modifiers: gpui::Modifiers::default(),
                key: ch.to_string(),
                key_char: Some(ch.to_string()),
            };
            ws.handle_key_core(&keystroke, None, None);
        }
        assert_eq!(ws.ui.caption_text.text, "hello world\nfox");
        assert_eq!(
            ws.backend.snapshot().captions.blocks[0].text,
            "hello world fox"
        );
        key(&mut ws, "enter", false, false);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert_eq!(ws.ui.caption_edit_block, None);
        assert_eq!(
            ws.backend.snapshot().captions.blocks[0].text,
            "hello world fox"
        );
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // ⌘X cuts; Delete removes forward.
        ws.focus_caption_text_core();
        key(&mut ws, "home", true, false);
        key(&mut ws, "x", false, true);
        assert_eq!(ws.ui.caption_text.text, "");
        assert_eq!(ws.ui.caption_text.cursor, 0);
        assert_eq!(ws.ui.text_clipboard.as_deref(), Some("hello world"));
        key(&mut ws, "v", false, true);
        assert_eq!(ws.ui.caption_text.text, "hello world");
        key(&mut ws, "home", false, false);
        key(&mut ws, "delete", false, false);
        assert_eq!(ws.ui.caption_text.text, "ello world");
        key(&mut ws, "escape", false, false);
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // Long text wraps to at most four visible lines around the cursor.
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text(
            (0..8)
                .map(|i| format!("line{i}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        let lines = ws.caption_text_lines();
        assert_eq!(lines.len(), 8);
        let (first, last) =
            crate::text_input::visible_line_window(&lines, ws.ui.caption_text.cursor);
        assert_eq!((first, last), (4, 8), "the cursor sits on the last line");
        ws.ui.caption_text.set_cursor(0);
        let (first, last) =
            crate::text_input::visible_line_window(&lines, ws.ui.caption_text.cursor);
        assert_eq!((first, last), (0, 4));
        key(&mut ws, "escape", false, false);
    }

    #[test]
    fn caption_color_palette_refuses_dimmed_highlight_and_outline_targets() {
        let mut ws = two_captions();
        // Highlight and outline start on: the palette opens.
        ws.script_caption_color_open("highlight")
            .expect("highlight on opens");
        assert_eq!(
            ws.ui.caption_color_picker,
            Some(CaptionColorTarget::Highlight)
        );
        ws.close_caption_color_picker_core();
        // Turning a part off dims its swatch: the script call is refused
        // and the UI toggle is a no-op.
        ws.apply_caption_style_change_core(CaptionStyleChange::Highlight(false));
        assert!(ws.script_caption_color_open("highlight").is_err());
        assert_eq!(ws.ui.caption_color_picker, None);
        ws.toggle_caption_color_picker_core(CaptionColorTarget::Highlight);
        assert_eq!(ws.ui.caption_color_picker, None);
        // Outline the same; Text is always available.
        ws.apply_caption_style_change_core(CaptionStyleChange::Outline(false));
        assert!(ws.script_caption_color_open("outline").is_err());
        assert_eq!(ws.ui.caption_color_picker, None);
        ws.script_caption_color_open("text")
            .expect("text always opens");
        assert_eq!(ws.ui.caption_color_picker, Some(CaptionColorTarget::Text));
        // Turning highlight back on makes it pickable again.
        ws.close_caption_color_picker_core();
        ws.apply_caption_style_change_core(CaptionStyleChange::Highlight(true));
        ws.script_caption_color_open("highlight")
            .expect("highlight on opens again");
        assert_eq!(
            ws.ui.caption_color_picker,
            Some(CaptionColorTarget::Highlight)
        );
    }

    #[test]
    fn caption_popovers_and_other_overlays_are_mutually_exclusive() {
        let mut ws = two_captions();
        // A context menu gives way to the font picker and back.
        assert!(ws.lanes_right_down_core(px(300.0), px(15.0)));
        assert!(ws.ui.context_menu.is_some());
        ws.script_caption_font_open(vec!["Arial".into()]);
        assert!(ws.ui.caption_font_picker_open);
        assert!(ws.ui.context_menu.is_none());
        ws.script_caption_color_open("text").expect("open palette");
        assert_eq!(ws.ui.caption_color_picker, Some(CaptionColorTarget::Text));
        assert!(!ws.ui.caption_font_picker_open);
        assert!(ws.lanes_right_down_core(px(300.0), px(15.0)));
        assert!(ws.ui.context_menu.is_some());
        assert_eq!(ws.ui.caption_color_picker, None);
        ws.script_caption_color_open("text").expect("open palette");
        assert!(ws.ui.context_menu.is_none());
        ws.script_caption_font_open(vec!["Arial".into()]);
        assert!(ws.lanes_right_down_core(px(300.0), px(15.0)));
        assert!(ws.ui.context_menu.is_some());
        assert!(!ws.ui.caption_font_picker_open);
        // Opening a dialog or a side panel closes the popovers.
        ws.close_context_menu_core();
        ws.script_caption_font_open(vec!["Arial".into()]);
        ws.start_locate_folder_core("/tmp/missing");
        assert!(ws.ui.dialog.is_some());
        assert!(!ws.ui.caption_font_picker_open);
        ws.ui.dialog = None;
        ws.ui.text_focus = TextFocus::None;
        ws.script_caption_color_open("text").expect("open palette");
        ws.script_panel("search").expect("open search panel");
        assert_eq!(ws.ui.caption_color_picker, None);
        // The marker panel and the caption popovers exclude each other.
        let (mut ws, ids) = marker_workspace(&[("Cue", 2.0)]);
        assert!(ws.open_marker_panel_core(ids[0]));
        ws.script_caption_color_open("text").expect("open palette");
        assert_eq!(ws.ui.caption_color_picker, Some(CaptionColorTarget::Text));
        assert_eq!(ws.ui.editing_marker, None, "marker panel closed");
        ws.script_caption_font_open(vec!["Arial".into()]);
        assert!(ws.ui.caption_font_picker_open);
        assert_eq!(ws.ui.caption_color_picker, None);
        assert!(ws.open_marker_panel_core(ids[0]));
        assert!(!ws.ui.caption_font_picker_open);
        assert_eq!(ws.ui.caption_color_picker, None);
        assert!(ws.ui.editing_marker.is_some());
    }

    #[test]
    fn caption_paste_does_not_fall_back_to_stale_internal_text_with_an_app() {
        assert_eq!(
            caption_paste_text(true, None, Some("stale".into())),
            None,
            "a non-text system clipboard pastes nothing in the real app"
        );
        assert_eq!(
            caption_paste_text(true, Some("os".into()), Some("stale".into())),
            Some("os".into())
        );
        assert_eq!(
            caption_paste_text(false, None, Some("internal".into())),
            Some("internal".into()),
            "the script / unit-test path has no App and keeps its own clipboard"
        );
    }

    /// Keeps the process-wide language/theme globals untouched while a real
    /// `Workspace` render test runs in parallel with the other unit tests.
    struct KeepRenderGlobals(bool);

    impl KeepRenderGlobals {
        fn enter() -> Self {
            let previous = TEST_RENDER_KEEPS_GLOBALS.with(|flag| flag.replace(true));
            Self(previous)
        }
    }

    impl Drop for KeepRenderGlobals {
        fn drop(&mut self) {
            TEST_RENDER_KEEPS_GLOBALS.with(|flag| flag.set(self.0));
        }
    }

    /// A real GPUI test window holding a two-caption workspace (the headless
    /// TestWindow renders and dispatches mouse events like the app).
    fn caption_test_window(
        cx: &mut gpui::TestAppContext,
        setup: impl FnOnce(&mut Workspace),
    ) -> (gpui::Entity<Workspace>, &mut gpui::VisualTestContext) {
        cx.add_window_view(|_window, cx| {
            let mut ws = two_captions();
            setup(&mut ws);
            ws.focus_handle = Some(cx.focus_handle());
            ws
        })
    }

    fn bounds_contains(bounds: Bounds<Pixels>, x: f32, y: f32) -> bool {
        let lx = f32::from(bounds.origin.x);
        let ly = f32::from(bounds.origin.y);
        x >= lx
            && x < lx + f32::from(bounds.size.width)
            && y >= ly
            && y < ly + f32::from(bounds.size.height)
    }

    /// The overlap rectangle of two bounds as `(x0, y0, x1, y1)`, if any.
    fn intersect_bounds(a: Bounds<Pixels>, b: Bounds<Pixels>) -> Option<(f32, f32, f32, f32)> {
        let ax0 = f32::from(a.origin.x);
        let ay0 = f32::from(a.origin.y);
        let ax1 = ax0 + f32::from(a.size.width);
        let ay1 = ay0 + f32::from(a.size.height);
        let bx0 = f32::from(b.origin.x);
        let by0 = f32::from(b.origin.y);
        let bx1 = bx0 + f32::from(b.size.width);
        let by1 = by0 + f32::from(b.size.height);
        let x0 = ax0.max(bx0);
        let y0 = ay0.max(by0);
        let x1 = ax1.min(bx1);
        let y1 = ay1.min(by1);
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    #[gpui::test]
    async fn context_menu_row_click_does_not_reach_the_lanes_under_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |_| {});
        view.update(cx, |ws, cx| {
            ws.script_caption_menu("0")
                .expect("open caption block menu");
            cx.notify();
        });
        cx.run_until_parked();
        let (card, lane, selection, selected_clips) = view.read_with(cx, |ws, _| {
            let card = ws
                .ui
                .context_menu
                .as_ref()
                .and_then(|menu| menu.bounds.lock().ok().and_then(|b| b.first().copied()))
                .expect("menu card bounds recorded");
            let lane = ws.ui.lane_bounds.lock().unwrap().expect("lane bounds");
            let selected = ws.backend.with(|backend| backend.selection());
            (card, lane, ws.ui.caption_selection.clone(), selected)
        });
        assert_eq!(selection, vec!["b1".to_string()]);
        assert!(selected_clips.is_empty());
        assert!(view.read_with(cx, |ws, _| ws.ui.context_menu.is_some()));
        // The block menu: Edit, Delete, Remove, separator, Hide, Delete Track.
        // Row 1 (Delete Caption) sits 6 pt inside the card plus one 26 pt row,
        // at a point over the V1 clip row below the caption track.
        let click_x = f32::from(card.origin.x) + 100.0;
        let click_y = f32::from(card.origin.y) + 6.0 + 26.0 + 13.0;
        assert!(
            bounds_contains(lane, click_x, click_y),
            "menu row at ({click_x}, {click_y}) must overlap the lanes {lane:?}"
        );
        let over_caption_row = view.read_with(cx, |ws, _| {
            let Some((lx, ly, width)) = ws.lanes_local(px(click_x), px(click_y)) else {
                return true;
            };
            let Some(snapshot) = ws.backend.with(|backend| backend.timeline()) else {
                return true;
            };
            let geometry = ws.geometry_for(&snapshot, width);
            let _ = lx;
            geometry.in_caption_row(ly)
        });
        assert!(
            !over_caption_row,
            "the row must overlap a clip row, where an unstoppable mouse-down would change selection"
        );
        // Mouse-down on the row: the row's pending click is recorded, the
        // card root stops propagation, so the lanes never see the press and
        // the caption selection stays b1 (no clip selection, no drag).
        cx.simulate_mouse_down(
            gpui::point(px(click_x), px(click_y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let after_down = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_selection.clone(),
                ws.backend.with(|backend| backend.selection()),
                matches!(ws.drag, DragState::None),
                ws.ui.context_menu.is_some(),
            )
        });
        assert_eq!(
            after_down.0,
            vec!["b1".to_string()],
            "the lanes click-through must not clear the caption selection"
        );
        assert!(
            after_down.1.is_empty(),
            "the lanes click-through must not select a clip"
        );
        assert!(after_down.2, "no lane drag starts under the menu");
        assert!(
            after_down.3,
            "the menu stays open until the click completes"
        );
        // Mouse-up fires the row's on_click: Delete Caption removes b1 (one
        // block left, b2) and closes the menu.
        cx.simulate_mouse_up(
            gpui::point(px(click_x), px(click_y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let after_up = view.read_with(cx, |ws, _| {
            let blocks: Vec<String> = ws
                .backend
                .snapshot()
                .captions
                .blocks
                .into_iter()
                .map(|block| block.id)
                .collect();
            (
                blocks,
                ws.ui.context_menu.is_some(),
                ws.backend.with(|backend| backend.selection()),
            )
        });
        assert_eq!(
            after_up.0,
            vec!["b2".to_string()],
            "the Delete Caption row action fired and removed b1"
        );
        assert!(!after_up.1, "the action closes the menu");
        assert!(after_up.2.is_empty(), "no clip was selected");
    }

    #[gpui::test]
    async fn font_picker_row_click_does_not_press_the_size_slider_under_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.select_captions_core(vec!["b1".into()]);
            ws.apply_caption_style_change_core(CaptionStyleChange::Font(Some("Arial".to_string())));
        });
        cx.run_until_parked();
        view.update(cx, |ws, cx| {
            ws.script_caption_font_open(vec!["Arial".into(), "Helvetica".into()]);
            cx.notify();
        });
        cx.run_until_parked();
        let (card, slider) = view.read_with(cx, |ws, _| {
            let card = ws
                .ui
                .caption_font_picker_bounds
                .lock()
                .unwrap()
                .expect("font picker card bounds");
            let slider = ws
                .ui
                .slider_bounds
                .lock()
                .unwrap()
                .get("caption-size")
                .copied()
                .expect("size slider bounds");
            (card, slider)
        });
        // The popover's first row sits under the 34 pt search row and is 28 pt
        // tall; pick a point inside both that row and the Size slider beneath
        // the card (the row click must win, the slider must not start a drag).
        let row0 = Bounds {
            origin: gpui::point(card.origin.x, card.origin.y + px(34.0)),
            size: gpui::size(card.size.width, px(inspector::FONT_PICKER_ROW_HEIGHT)),
        };
        let (x0, y0, x1, y1) =
            intersect_bounds(row0, slider).expect("font row overlaps the size slider");
        let click_x = (x0 + x1) / 2.0;
        let click_y = (y0 + y1) / 2.0;
        let size_before = view.read_with(cx, |ws, _| ws.backend.snapshot().captions.style.size);
        cx.simulate_mouse_down(
            gpui::point(px(click_x), px(click_y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let after_down = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_font_picker_open,
                ws.ui.slider_draft.is_some(),
                matches!(ws.drag, DragState::None),
                ws.backend.snapshot().captions.style.font_name,
                ws.backend.snapshot().captions.style.size,
            )
        });
        assert!(
            after_down.0,
            "the press is a row click; the picker stays open until mouse-up"
        );
        assert!(!after_down.1, "the Size slider must not start a draft drag");
        assert!(after_down.2, "no slider drag starts under the popover");
        assert_eq!(after_down.3.as_deref(), Some("Arial"));
        assert_eq!(after_down.4, size_before);
        cx.simulate_mouse_up(
            gpui::point(px(click_x), px(click_y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let after_up = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_font_picker_open,
                ws.ui.slider_draft.is_some(),
                matches!(ws.drag, DragState::None),
                ws.backend.snapshot().captions.style.font_name,
                ws.backend.snapshot().captions.style.size,
            )
        });
        assert!(!after_up.0, "picking System closes the font picker");
        assert_eq!(
            after_up.3, None,
            "the first row picked the System font (None)"
        );
        assert!(!after_up.1, "no slider draft is left behind");
        assert!(after_up.2, "no slider drag is left behind");
        assert_eq!(
            after_up.4, size_before,
            "the Size slider was not pressed by the click"
        );
    }

    #[gpui::test]
    async fn palette_swatch_click_does_not_reach_the_colour_swatch_under_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.select_captions_core(vec!["b1".into()]);
            let (r, g, b, a) = inspector::parse_hex_color("#FFE066").expect("hex");
            ws.apply_caption_style_change_core(CaptionStyleChange::TextColor(
                editroom_project::Rgba { r, g, b, a },
            ));
        });
        cx.run_until_parked();
        view.update(cx, |ws, cx| {
            ws.script_caption_color_open("text").expect("open palette");
            cx.notify();
        });
        cx.run_until_parked();
        let (card, highlight_swatch) = view.read_with(cx, |ws, _| {
            let card = ws
                .ui
                .caption_color_picker_bounds
                .lock()
                .unwrap()
                .expect("palette card bounds");
            let swatch = *ws
                .ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-highlight-color-swatch")
                .expect("highlight swatch bounds");
            (card, swatch)
        });
        // The palette's 8 pt padding starts the 6x2 grid of 22 pt swatches;
        // pick a point inside both slot 0 (first row, first column) and the
        // Word highlight swatch painted underneath the popover (it opens its
        // own palette via on_click; it must not see the press).
        let slot0 = Bounds {
            origin: gpui::point(card.origin.x + px(8.0), card.origin.y + px(8.0)),
            size: gpui::size(px(22.0), px(22.0)),
        };
        let (x0, y0, x1, y1) =
            intersect_bounds(slot0, highlight_swatch).expect("slot 0 overlaps highlight swatch");
        let click_x = (x0 + x1) / 2.0;
        let click_y = (y0 + y1) / 2.0;
        cx.simulate_mouse_down(
            gpui::point(px(click_x), px(click_y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let still_open = view.read_with(cx, |ws, _| {
            ws.ui.caption_color_picker == Some(CaptionColorTarget::Text)
        });
        assert!(still_open, "the palette stays open until mouse-up");
        cx.simulate_mouse_up(
            gpui::point(px(click_x), px(click_y)),
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let after_up = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_color_picker,
                ws.backend.snapshot().captions.style.text_color,
            )
        });
        assert_eq!(
            after_up.0, None,
            "the text swatch pick closes the palette and must not open the highlight palette"
        );
        assert_eq!(
            after_up.1,
            editroom_project::Rgba::WHITE,
            "slot 0 (#FFFFFF) was applied to the text colour"
        );
    }

    #[test]
    fn popup_card_roots_stop_mouse_down_without_occlude() {
        fn function_source<'a>(src: &'a str, needle: &str) -> &'a str {
            let start = src
                .find(needle)
                .unwrap_or_else(|| panic!("missing {needle:?}"));
            let open = start
                + src[start..]
                    .find('{')
                    .unwrap_or_else(|| panic!("no body for {needle:?}"));
            let mut depth = 0usize;
            for (offset, byte) in src.as_bytes()[open..].iter().enumerate() {
                match byte {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            return &src[start..=open + offset];
                        }
                    }
                    _ => {}
                }
            }
            panic!("unclosed body for {needle:?}");
        }
        let menu_src = include_str!("context_menu.rs");
        let helper = function_source(menu_src, "pub(crate) fn block_popup_mouse_down");
        assert!(helper.contains("MouseButton::Left"));
        assert!(helper.contains("MouseButton::Right"));
        assert!(helper.contains("cx.stop_propagation()"));
        // Issue 44: hover under a popup is a geometric hit-test result in
        // GPUI (`Hitbox::is_hovered` reads `mouse_hit_test.ids` up to
        // `hover_hitbox_count`), not a move-listener effect, so an
        // `on_mouse_move` + stop_propagation guard cannot clear it. The only
        // hitbox behaviors that would are `.occlude()` /
        // `.block_mouse_except_scroll()` — both also deny the root's move/up
        // listeners when a drag crosses the card (the root drag trap,
        // Wave 6/7). Cards therefore stay non-occluding and stop only
        // mouse-downs.
        let overlay = function_source(menu_src, "pub fn overlay(");
        assert_eq!(
            overlay.matches("block_popup_mouse_down(").count(),
            2,
            "the main card and the submenu card both stop mouse-down"
        );
        let inspector_src = include_str!("inspector.rs");
        let font = function_source(inspector_src, "pub(crate) fn caption_font_overlay");
        assert!(font.contains("block_popup_mouse_down("));
        let palette = function_source(inspector_src, "pub(crate) fn caption_color_overlay");
        assert!(palette.contains("block_popup_mouse_down("));
        for body in [helper, overlay, font, palette] {
            assert!(!body.contains(".occlude()"), "popup cards must not occlude");
            assert!(!body.contains(".occlude_mouse("));
            assert!(
                !body.contains(".block_mouse_except_scroll("),
                "blocking hover via the hitbox also blocks the root move/up drag"
            );
        }
    }

    #[test]
    fn caption_block_context_menu_offers_edit_delete_remove_clip_and_track_items() {
        let mut ws = two_captions();
        // Right-click empty caption track: only the track items; no block
        // is selected by it.
        assert!(ws.lanes_right_down_core(px(10.0), px(15.0)));
        let menu = ws.ui.context_menu.clone().expect("row menu");
        assert_eq!(menu.kind, "caption");
        let ids: Vec<&str> = menu
            .items
            .iter()
            .filter_map(|item| match item {
                crate::context_menu::MenuItem::Entry(entry) => Some(entry.id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, ["caption-hidden", "caption-delete-track"]);
        assert!(ws.ui.caption_selection.is_empty());
        ws.close_context_menu_core();
        // Right-click b1 (x 200..400): picks b1 and offers Edit / Delete
        // Caption / Remove Captions from Clip, then the track items.
        assert!(ws.lanes_right_down_core(px(300.0), px(15.0)));
        assert_eq!(ws.ui.caption_selection, vec!["b1".to_string()]);
        let menu = ws.ui.context_menu.clone().expect("block menu");
        let entries: Vec<(String, Option<UiAction>)> = menu
            .items
            .iter()
            .filter_map(|item| match item {
                crate::context_menu::MenuItem::Entry(entry) => {
                    Some((entry.id.clone(), entry.action.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            entries
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "caption-edit",
                "caption-delete",
                "caption-remove-clip",
                "caption-hidden",
                "caption-delete-track"
            ]
        );
        assert_eq!(
            entries[0].1,
            Some(UiAction::CaptionEditBlock("b1".to_string()))
        );
        assert_eq!(entries[1].1, Some(UiAction::CaptionDeleteSelected));
        assert_eq!(entries[2].1, Some(UiAction::CaptionRemoveFromClip(1)));
        // The label turns plural while several blocks are picked.
        ws.select_captions_core(vec!["b1".into(), "b2".into()]);
        assert!(ws.lanes_right_down_core(px(300.0), px(15.0)));
        let label = ws
            .ui
            .context_menu
            .as_ref()
            .and_then(|menu| {
                menu.items.iter().find_map(|item| match item {
                    crate::context_menu::MenuItem::Entry(entry) if entry.id == "caption-delete" => {
                        Some(entry.label.clone())
                    }
                    _ => None,
                })
            })
            .unwrap();
        assert_eq!(label, i18n::t(Key::MenuDeleteCaptions));
        assert_eq!(
            ws.ui.caption_selection.len(),
            2,
            "keeps the multi-selection"
        );
        // Picking Edit Caption (via the script's entry runner) focuses the
        // text field on that block; Delete empties the picked words; Remove
        // Captions from Clip takes the block's clip's captions off (one
        // undo step each).
        ws.close_context_menu_core();
        ws.script_caption_menu("0").expect("open menu for block 0");
        ws.script_caption_menu_pick("caption-edit")
            .expect("edit entry");
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_edit_block.as_deref(), Some("b1"));
        assert!(ws.ui.context_menu.is_none());
        ws.set_text_focus_core(TextFocus::None);
        ws.script_caption_menu("0").expect("open menu again");
        ws.script_caption_menu_pick("caption-delete")
            .expect("delete entry");
        assert_eq!(ws.backend.snapshot().captions.blocks.len(), 1);
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks.len(), 2);
        ws.script_caption_menu("0")
            .expect("open menu for remove clip");
        ws.script_caption_menu_pick("caption-remove-clip")
            .expect("remove clip");
        let view = ws.backend.snapshot();
        assert!(!view.captions.present, "the only captioned clip went");
        assert!(view.captions.blocks.is_empty());
        ws.backend.with(|backend| backend.undo());
        assert!(ws.backend.snapshot().captions.present);
        // The menu is only opened on the caption track.
        assert!(!ws.lanes_right_down_core(px(300.0), px(140.0)));
    }

    #[test]
    fn caption_section_folds_and_clears_like_the_other_sections() {
        let mut ws = two_captions();
        assert!(ws.ui.caption_caption_open, "Caption starts open");
        ws.script_caption_section("caption", false).expect("fold");
        assert!(!ws.ui.caption_caption_open);
        assert_eq!(
            ws.script_ui_state()["caption_sections"]["caption"],
            serde_json::Value::Bool(false)
        );
        ws.script_caption_section("caption", true).expect("unfold");
        assert!(ws.ui.caption_caption_open);
        // A tab switch / transient clear returns it to the default.
        ws.script_caption_section("caption", false).expect("fold");
        clear_transient_ui(&mut ws.ui);
        assert!(ws.ui.caption_caption_open);
        // The toggle action is the same state (the section header's click).
        assert!(ws.script_caption_section("caption", false).is_ok());
        assert!(!ws.ui.caption_caption_open);
        assert!(ws.script_caption_section("nope", true).is_err());
    }

    #[test]
    fn caption_sliders_preview_live_during_a_drag_and_commit_one_undo_step() {
        let mut ws = two_captions();
        let original = ws.backend.snapshot().captions.style.size;
        // A press alone already previews the draft value; moves follow it
        // without recording undo steps.
        ws.script_caption_slider("down", "size", 0.25)
            .expect("down");
        let live = ws.backend.snapshot().captions.style.size;
        assert!(
            (live - original).abs() > 1.0,
            "the draft is applied live: {live} vs {original}"
        );
        assert_eq!(
            ws.ui.slider_draft.as_ref().map(|(id, _)| id.as_str()),
            Some("caption-size")
        );
        ws.script_caption_slider("move", "size", 0.5).expect("move");
        let mid = ws.backend.snapshot().captions.style.size;
        assert!(mid > live, "each move previews: {mid} > {live}");
        ws.script_caption_slider("move", "size", 0.75)
            .expect("move");
        let late = ws.backend.snapshot().captions.style.size;
        assert!(late > mid, "each move previews: {late} > {mid}");
        ws.script_caption_slider("up", "size", 0.75).expect("up");
        assert!(ws.ui.slider_draft.is_none());
        assert_eq!(ws.backend.snapshot().captions.style.size, late);
        // One undo reverts the whole drag to the size before it started
        // (per-frame undo steps would leave an intermediate size here).
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.style.size, original);
        // A style change while a caption text edit is open commits the text
        // first: the drag and the words stay two undo steps.
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text("typed words");
        ws.caption_text_typed_core();
        ws.script_caption_slider("down", "tracking", 0.6)
            .expect("down");
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        ws.script_caption_slider("up", "tracking", 0.6).expect("up");
        let view = ws.backend.snapshot();
        assert_eq!(view.captions.blocks[0].text, "typed words");
        assert!(view.captions.style.tracking.is_some());
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.style.tracking, None);
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "typed words");
        ws.backend.with(|backend| backend.undo());
        assert_eq!(ws.backend.snapshot().captions.blocks[0].text, "hello world");
        // Script mistakes: a move/up without a drag, a second down, unknown
        // fields.
        assert!(ws.script_caption_slider("move", "size", 0.5).is_err());
        assert!(ws.script_caption_slider("down", "nope", 0.5).is_err());
        ws.script_caption_slider("down", "x", 0.5).expect("down x");
        assert!(ws.script_caption_slider("down", "x", 0.4).is_err());
        ws.script_caption_slider("up", "x", 0.5).expect("up x");
    }

    /// Issue 43: the focused caption text field takes the mouse — a click
    /// places the cursor, a drag selects, ⇧-click extends, and a press
    /// outside still blurs and commits. Driven by real GPUI TestWindow
    /// events so the hit-testing, the root bubble order and the bounds from
    /// the last paint are all exercised.
    #[gpui::test]
    async fn caption_text_field_mouse_click_drag_and_shift_click_selects(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.select_captions_core(vec!["b1".into()]);
            ws.focus_caption_text_core();
        });
        cx.run_until_parked();
        let bounds = view.read_with(cx, |ws, _| {
            *ws.ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-text-field")
                .expect("the focused caption text field was painted")
        });
        let origin_x = f32::from(bounds.origin.x)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_X;
        let line_y = f32::from(bounds.origin.y)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_Y
            + inspector::CAPTION_TEXT_LINE_HEIGHT / 2.0;
        // One display line "hello world": the painter's wrap widths put the
        // boundaries at 22.2 ("hel"), 29.6 ("hell"), 37.0 ("hello"), 40.4
        // ("hello "), 47.8 ("hello w"), 55.2 ("hello wo"), 62.6 ("hello wor"),
        // 70.0 ("hello worl") pt inside the text area (ASCII 7.4, space 3.4).
        let at = |dx: f32| gpui::point(px(origin_x + dx), px(line_y));
        let left = gpui::MouseButton::Left;
        let plain = gpui::Modifiers::default();
        let shift = gpui::Modifiers {
            shift: true,
            ..Default::default()
        };

        // A plain press places the cursor between "hel" and "lo world".
        cx.simulate_mouse_down(at(22.9), left, plain);
        let down = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.selection(),
                matches!(ws.drag, DragState::CaptionText { .. }),
                ws.ui.text_focus,
                ws.ui.caption_selection.clone(),
                ws.backend.with(|backend| backend.selection()),
            )
        });
        assert_eq!(down.0, 3, "the press places the cursor at the hit offset");
        assert_eq!(down.1, None, "a press starts collapsed");
        assert!(down.2, "the press arms a selection drag");
        assert_eq!(down.3, TextFocus::CaptionText, "focus stays in the field");
        assert_eq!(down.4, vec!["b1".to_string()], "caption pick is untouched");
        assert!(down.5.is_empty(), "no clip is selected by the press");
        // Dragging to after "hello wo" selects the range between them.
        cx.simulate_mouse_move(at(53.2), Some(left), plain);
        let dragged = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.selection(),
                ws.ui.caption_text.selected_text().map(str::to_string),
            )
        });
        assert_eq!(dragged.0, 8);
        assert_eq!(dragged.1, Some((3, 8)));
        assert_eq!(dragged.2.as_deref(), Some("lo wo"));
        // Dragging back left keeps the press anchor at 3 (the cursor is the
        // moving end).
        cx.simulate_mouse_move(at(37.7), Some(left), plain);
        let back = view.read_with(cx, |ws, _| {
            (ws.ui.caption_text.cursor, ws.ui.caption_text.selection())
        });
        assert_eq!(back.0, 5);
        assert_eq!(back.1, Some((3, 5)));
        // Releasing ends the drag and leaves the selection in place.
        cx.simulate_mouse_up(at(37.7), left, plain);
        let up = view.read_with(cx, |ws, _| {
            (
                matches!(ws.drag, DragState::None),
                ws.ui.caption_text.selection(),
                ws.ui.text_focus,
            )
        });
        assert!(up.0, "mouse-up ends the drag");
        assert_eq!(up.1, Some((3, 5)));
        assert_eq!(up.2, TextFocus::CaptionText);
        // ⇧-click extends the existing selection from its anchor to 9.
        cx.simulate_mouse_down(at(63.6), left, shift);
        cx.simulate_mouse_up(at(63.6), left, shift);
        let extended = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.selection(),
                ws.ui.caption_text.selected_text().map(str::to_string),
            )
        });
        assert_eq!(extended.0, 9);
        assert_eq!(extended.1, Some((3, 9)));
        assert_eq!(extended.2.as_deref(), Some("lo wor"));
        // A plain click collapses the selection; ⇧-click after it selects
        // from the old cursor (no anchor yet).
        cx.simulate_mouse_down(at(15.5), left, plain);
        cx.simulate_mouse_up(at(15.5), left, plain);
        cx.simulate_mouse_down(at(40.9), left, shift);
        cx.simulate_mouse_up(at(40.9), left, shift);
        let shift_click = view.read_with(cx, |ws, _| {
            (ws.ui.caption_text.cursor, ws.ui.caption_text.selection())
        });
        assert_eq!(shift_click.0, 6);
        assert_eq!(
            shift_click.1,
            Some((2, 6)),
            "⇧-click extends from the cursor"
        );
        // Typing edits live as before (the selection (2, 6) "llo " is
        // replaced); a press outside the field blurs and commits what was
        // typed (one undo step) without selecting a clip.
        view.update(cx, |ws, cx| {
            ws.ui.caption_text.insert("!");
            ws.caption_text_typed_core();
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(
            view.read_with(cx, |ws, _| {
                ws.backend.snapshot().captions.blocks[0].text.clone()
            }),
            "he!world"
        );
        cx.simulate_mouse_down(gpui::point(px(20.0), px(10.0)), left, plain);
        cx.simulate_mouse_up(gpui::point(px(20.0), px(10.0)), left, plain);
        let blurred = view.read_with(cx, |ws, _| {
            (
                ws.ui.text_focus,
                ws.ui.caption_edit_block.clone(),
                ws.ui.caption_text.text.clone(),
                matches!(ws.drag, DragState::None),
                ws.ui.caption_selection.clone(),
            )
        });
        assert_eq!(blurred.0, TextFocus::None, "a press elsewhere blurs");
        assert_eq!(blurred.1, None, "blur commits the caption text edit");
        assert_eq!(blurred.2, "", "the buffer is cleared after the commit");
        assert!(blurred.3, "no drag is left behind");
        assert_eq!(blurred.4, vec!["b1".to_string()]);
        // The blur commit is one undo step: Undo puts the original words back.
        view.update(cx, |ws, _| {
            ws.backend.with(|backend| backend.undo());
        });
        assert_eq!(
            view.read_with(cx, |ws, _| {
                ws.backend.snapshot().captions.blocks[0].text.clone()
            }),
            "hello world",
            "the blur commit was one undo step"
        );
    }

    /// Issue 44: a focused caption text field selects the word under a
    /// double-click (Unicode word rules: latin/digits/underscore, contiguous
    /// CJK runs, punctuation and whitespace runs) and the logical line under
    /// a triple-click. Driven through real GPUI events so the click count,
    /// the hit geometry and the bounds from the last paint are exercised.
    #[gpui::test]
    async fn caption_text_double_click_selects_words_and_triple_click_selects_the_line(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.select_captions_core(vec!["b1".into()]);
            ws.focus_caption_text_core();
            ws.ui.caption_text.set_text("hello world 你好 世界");
        });
        cx.run_until_parked();
        let bounds = view.read_with(cx, |ws, _| {
            *ws.ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-text-field")
                .expect("the focused caption text field was painted")
        });
        let origin_x = f32::from(bounds.origin.x)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_X;
        let line_y = f32::from(bounds.origin.y)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_Y
            + inspector::CAPTION_TEXT_LINE_HEIGHT / 2.0;
        let plain = gpui::Modifiers::default();
        let left = gpui::MouseButton::Left;
        // "hello world 你好 世界": hello 0..37, space 37..40.4, world
        // 40.4..77.4, space 77.4..80.8, 你 80.8..92.8, 好 92.8..104.8.
        let double = |cx: &mut gpui::VisualTestContext, dx: f32| {
            let x = origin_x + dx;
            double_click_at(cx, x, line_y, plain);
        };
        double(cx, 44.0);
        let word = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.selection(),
                ws.ui.caption_text.selected_text().map(str::to_string),
                matches!(ws.drag, DragState::None),
            )
        });
        assert_eq!(word.0, 11);
        assert_eq!(word.1, Some((6, 11)));
        assert_eq!(word.2.as_deref(), Some("world"));
        assert!(word.3, "the release ended the drag");
        // A CJK double-click selects the contiguous CJK run.
        double(cx, 96.0);
        let cjk = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_text.selection(),
                ws.ui.caption_text.selected_text().map(str::to_string),
            )
        });
        assert_eq!(cjk.0, Some((12, 18)));
        assert_eq!(cjk.1.as_deref(), Some("你好"));
        // A triple-click selects the whole logical line.
        let pos = gpui::point(px(origin_x + 10.0), px(line_y));
        cx.simulate_event(gpui::MouseDownEvent {
            position: pos,
            modifiers: plain,
            button: left,
            click_count: 3,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: pos,
            modifiers: plain,
            button: left,
            click_count: 3,
        });
        let line = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.selection(),
                ws.ui.caption_text.selected_text().map(str::to_string),
            )
        });
        assert_eq!(line.0, 25);
        assert_eq!(line.1, Some((0, 25)));
        assert_eq!(line.2.as_deref(), Some("hello world 你好 世界"));
    }

    /// Issue 44: clicking the unfocused caption text field focuses it and
    /// puts the cursor at the clicked character boundary (not at the end as
    /// the old focus action did), keeping the one-step blur commit; the
    /// `--script` path keeps the focus-at-the-end behavior.
    #[gpui::test]
    async fn caption_text_unfocused_click_focuses_and_places_the_cursor_at_the_click(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.select_captions_core(vec!["b1".into()]);
            assert_eq!(ws.ui.text_focus, TextFocus::None);
        });
        cx.run_until_parked();
        let bounds = view.read_with(cx, |ws, _| {
            *ws.ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-text-field")
                .expect("the unfocused caption text field was painted")
        });
        let text_x = f32::from(bounds.origin.x)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_X;
        let y = f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0;
        let plain = gpui::Modifiers::default();
        let left = gpui::MouseButton::Left;
        // 36 pt into "hello world" is nearest to the boundary after "hello".
        let pos = gpui::point(px(text_x + 36.0), px(y));
        cx.simulate_mouse_down(pos, left, plain);
        cx.simulate_mouse_up(pos, left, plain);
        let after = view.read_with(cx, |ws, _| {
            (
                ws.ui.text_focus,
                ws.ui.caption_edit_block.clone(),
                ws.ui.caption_text.text.clone(),
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.selection(),
            )
        });
        assert_eq!(after.0, TextFocus::CaptionText);
        assert_eq!(after.1.as_deref(), Some("b1"));
        assert_eq!(after.2, "hello world");
        assert_eq!(
            after.3, 5,
            "the click places the cursor after hello, not at the end"
        );
        assert_eq!(after.4, None);
        // Typing inserts at the clicked position; blurring commits it as one
        // undo step.
        view.update(cx, |ws, _| {
            ws.ui.caption_text.insert("!");
            ws.caption_text_typed_core();
        });
        assert_eq!(
            view.read_with(cx, |ws, _| {
                ws.backend.snapshot().captions.blocks[0].text.clone()
            }),
            "hello! world"
        );
        cx.simulate_mouse_down(gpui::point(px(20.0), px(10.0)), left, plain);
        cx.simulate_mouse_up(gpui::point(px(20.0), px(10.0)), left, plain);
        let blurred = view.read_with(cx, |ws, _| {
            (
                ws.ui.text_focus,
                ws.ui.caption_edit_block.clone(),
                ws.backend.snapshot().captions.blocks[0].text.clone(),
            )
        });
        assert_eq!(blurred.0, TextFocus::None, "a press elsewhere blurs");
        assert_eq!(blurred.1, None, "blur commits the caption text edit");
        assert_eq!(blurred.2, "hello! world");
        view.update(cx, |ws, _| {
            ws.backend.with(|backend| backend.undo());
        });
        assert_eq!(
            view.read_with(cx, |ws, _| {
                ws.backend.snapshot().captions.blocks[0].text.clone()
            }),
            "hello world",
            "the blur commit was one undo step"
        );
    }

    /// The second click of a quick double-click can still land on the
    /// unfocused field painted before the first click's focus frame: the
    /// click core selects the word / line there too. Script mode keeps the
    /// old focus-only behavior (cursor at the end).
    #[test]
    fn caption_text_focus_click_core_handles_stale_frames_and_script_mode() {
        let mut ws = two_captions();
        ws.ui.caption_field_bounds.lock().unwrap().insert(
            "caption-text-field",
            Bounds {
                origin: gpui::point(px(1000.0), px(100.0)),
                size: gpui::size(px(286.0), px(28.0)),
            },
        );
        // Already focused (the buffer was seeded by the first click): a
        // second click with click_count 2 selects the word under the pointer.
        ws.ui.text_focus = TextFocus::CaptionText;
        ws.ui.caption_edit_block = Some("b1".to_string());
        ws.ui.caption_text.set_text("hello world");
        assert!(ws.caption_text_focus_click_core(Some((1000.0 + 1.0 + 8.0 + 44.0, 114.0)), 2));
        assert_eq!(ws.ui.caption_text.selected_text(), Some("world"));
        assert!(ws.caption_text_focus_click_core(Some((1000.0 + 1.0 + 8.0 + 10.0, 114.0)), 3));
        assert_eq!(ws.ui.caption_text.selected_text(), Some("hello world"));
        // A single click on an already-focused field is the focused field's
        // own mouse-down handler; the click core leaves it alone.
        assert!(!ws.caption_text_focus_click_core(Some((1010.0, 114.0)), 1));

        // The focus core still seeds a fresh buffer at the end (the
        // keyboard / script path).
        let mut ws = two_captions();
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_text.cursor, ws.ui.caption_text.text.len());
        assert_eq!(ws.ui.caption_text.selection(), None);
    }

    /// Issue 44: a click in `--script` mode (there is no real mouse; this
    /// guards a synthesized one) keeps the old behavior: focus only, cursor
    /// at the end, no click-position placement.
    #[gpui::test]
    async fn caption_text_script_mode_click_only_focuses_at_the_end(cx: &mut gpui::TestAppContext) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.ui.script_mode = true;
            ws.select_captions_core(vec!["b1".into()]);
        });
        cx.run_until_parked();
        let bounds = view.read_with(cx, |ws, _| {
            *ws.ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-text-field")
                .expect("the unfocused caption text field was painted")
        });
        let x = f32::from(bounds.origin.x)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_X
            + 36.0;
        let y = f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0;
        let plain = gpui::Modifiers::default();
        cx.simulate_mouse_down(gpui::point(px(x), px(y)), gpui::MouseButton::Left, plain);
        cx.simulate_mouse_up(gpui::point(px(x), px(y)), gpui::MouseButton::Left, plain);
        let state = view.read_with(cx, |ws, _| {
            (
                ws.ui.text_focus,
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.text.len(),
            )
        });
        assert_eq!(state.0, TextFocus::CaptionText);
        assert_eq!(state.1, state.2, "script mode keeps the cursor at the end");
    }

    /// Review P2 regression: GPUI still fires the focused field's click
    /// listener after a drag (the element has no `on_drag` listener to take
    /// the pending press), so a double/triple-click that turns into a drag
    /// must keep the dragged selection instead of re-selecting one
    /// word/line at the release point. Stationary multi-clicks still select
    /// the word/line, and a single-click drag is unchanged.
    #[gpui::test]
    async fn caption_text_focused_click_fallback_ignores_drags_and_keeps_multiclicks(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.select_captions_core(vec!["b1".into()]);
            ws.focus_caption_text_core();
        });
        cx.run_until_parked();
        let bounds = view.read_with(cx, |ws, _| {
            *ws.ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-text-field")
                .expect("the focused caption text field was painted")
        });
        let origin_x = f32::from(bounds.origin.x)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_X;
        let line_y = f32::from(bounds.origin.y)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_Y
            + inspector::CAPTION_TEXT_LINE_HEIGHT / 2.0;
        let plain = gpui::Modifiers::default();
        let left = gpui::MouseButton::Left;
        let at = |dx: f32| gpui::point(px(origin_x + dx), px(line_y));
        let state = |ws: &Workspace| {
            (
                ws.ui.caption_text.selection(),
                ws.ui.caption_text.selected_text().map(str::to_string),
            )
        };
        // Focused double-click on "hello" (x 10) then drag to x 55 (inside
        // "world"): the down selects "hello" and the move extends to
        // "hello wo"; the release click must not collapse it to "world".
        cx.simulate_mouse_down(at(10.0), left, plain);
        cx.simulate_mouse_up(at(10.0), left, plain);
        cx.simulate_event(gpui::MouseDownEvent {
            position: at(10.0),
            modifiers: plain,
            button: left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_mouse_move(at(55.0), Some(left), plain);
        let dragged = view.read_with(cx, |ws, _| state(ws));
        assert_eq!(
            dragged.0,
            Some((0, 8)),
            "the move extended the double-click word"
        );
        assert_eq!(dragged.1.as_deref(), Some("hello wo"));
        cx.simulate_mouse_up(at(55.0), left, plain);
        let released = view.read_with(cx, |ws, _| state(ws));
        assert_eq!(
            released, dragged,
            "releasing a double-click drag keeps the extended selection"
        );
        // Triple-click the line then drag to x 55: the selection becomes
        // anchor 0..8 and the release must keep it (not re-select the line
        // or another word at the release point).
        cx.simulate_event(gpui::MouseDownEvent {
            position: at(10.0),
            modifiers: plain,
            button: left,
            click_count: 3,
            first_mouse: false,
        });
        cx.simulate_mouse_move(at(55.0), Some(left), plain);
        let triple_dragged = view.read_with(cx, |ws, _| state(ws));
        assert_eq!(triple_dragged.0, Some((0, 8)));
        cx.simulate_mouse_up(at(55.0), left, plain);
        let triple_released = view.read_with(cx, |ws, _| state(ws));
        assert_eq!(
            triple_released, triple_dragged,
            "releasing a triple-click drag keeps the dragged selection"
        );
        // Stationary double/triple-clicks still select the word / line.
        let pos = at(10.0);
        cx.simulate_event(gpui::MouseDownEvent {
            position: pos,
            modifiers: plain,
            button: left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: pos,
            modifiers: plain,
            button: left,
            click_count: 2,
        });
        let dbl = view.read_with(cx, |ws, _| state(ws));
        assert_eq!(dbl.0, Some((0, 5)));
        assert_eq!(dbl.1.as_deref(), Some("hello"));
        cx.simulate_event(gpui::MouseDownEvent {
            position: pos,
            modifiers: plain,
            button: left,
            click_count: 3,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: pos,
            modifiers: plain,
            button: left,
            click_count: 3,
        });
        let trp = view.read_with(cx, |ws, _| state(ws));
        assert_eq!(trp.0, Some((0, 11)));
        assert_eq!(trp.1.as_deref(), Some("hello world"));
        // Single-click drag is unchanged: press at x 10 (offset 1), drag to
        // 55 (offset 8), release -> selection (1, 8).
        cx.simulate_mouse_down(at(10.0), left, plain);
        cx.simulate_mouse_move(at(55.0), Some(left), plain);
        cx.simulate_mouse_up(at(55.0), left, plain);
        let single_drag = view.read_with(cx, |ws, _| state(ws));
        assert_eq!(single_drag.0, Some((1, 8)));
        assert_eq!(single_drag.1.as_deref(), Some("ello wo"));
    }

    /// Review P1: the unfocused caption field is drawn with `.line_clamp(4)`
    /// starting at display line 0. With more than four wrapped lines the
    /// focus seed puts the cursor at the end (the focused window is the last
    /// four lines), so the unfocused click must map row 0 through the
    /// top-anchored window — not to line `total - 4` — for both the caret
    /// placement and double-click word selection.
    #[gpui::test]
    async fn caption_text_unfocused_click_uses_the_top_of_the_clamped_multiline_field(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let text = "alpha beta\ngamma\ndelta\nepsilon\nzeta\neta\ntheta";
        let (view, cx) = cx.add_window_view(|_window, cx| {
            let mut ws = caption_workspace(vec![caption_block("b1", 1.0, 2.0, text)]);
            ws.select_captions_core(vec!["b1".into()]);
            ws.focus_handle = Some(cx.focus_handle());
            ws
        });
        cx.run_until_parked();
        let bounds = view.read_with(cx, |ws, _| {
            *ws.ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-text-field")
                .expect("the unfocused caption text field was painted")
        });
        let lines = text_input::wrapped_lines(
            text,
            inspector::CAPTION_TEXT_WRAP_WIDTH,
            inspector::caption_char_width,
        );
        assert_eq!(lines.len(), 7, ">= 6 explicit newlines");
        let origin_x = f32::from(bounds.origin.x)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_X;
        let row0_y = f32::from(bounds.origin.y)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_Y
            + inspector::CAPTION_TEXT_LINE_HEIGHT / 2.0;
        let plain = gpui::Modifiers::default();
        let left = gpui::MouseButton::Left;
        cx.simulate_mouse_down(gpui::point(px(origin_x + 1.0), px(row0_y)), left, plain);
        cx.simulate_mouse_up(gpui::point(px(origin_x + 1.0), px(row0_y)), left, plain);
        let after = view.read_with(cx, |ws, _| {
            (
                ws.ui.text_focus,
                ws.ui.caption_text.text.clone(),
                ws.ui.caption_text.cursor,
            )
        });
        assert_eq!(after.0, TextFocus::CaptionText);
        assert_eq!(after.1, text);
        assert_eq!(
            text_input::line_index_at(&lines, after.2),
            Some(0),
            "row 0 maps to display line 0, not line total - 4"
        );
        assert_eq!(
            after.2, 0,
            "the click near the start of row 0 is line 0's start"
        );
        // Double-click on row 0 in "beta" (stale unfocused frame: no redraw
        // between the clicks) selects the word on line 0.
        double_click_at(cx, origin_x + 43.0, row0_y, plain);
        let word = view.read_with(cx, |ws, _| {
            (
                ws.ui.caption_text.selection(),
                ws.ui.caption_text.selected_text().map(str::to_string),
            )
        });
        assert_eq!(word.0, Some((6, 10)));
        assert_eq!(word.1.as_deref(), Some("beta"));
    }

    /// Review P1 (pure core) + P2-2/P2-3: a fresh unfocused double-click
    /// seeds the buffer at the end but still selects the word on row 0 of
    /// the clamped box; stale-frame clicks outside the recorded bounds are
    /// ignored; the focused click path selects words on its own window and
    /// leaves single clicks alone.
    #[test]
    fn caption_text_focus_and_focused_click_cores_guard_bounds_and_geometry() {
        let text = "alpha beta\ngamma\ndelta\nepsilon\nzeta\neta\ntheta";
        let bounds = Bounds {
            origin: gpui::point(px(1000.0), px(100.0)),
            size: gpui::size(px(286.0), px(100.0)),
        };
        let click_y = 100.0
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_Y
            + inspector::CAPTION_TEXT_LINE_HEIGHT / 2.0;
        let click_x =
            1000.0 + inspector::CAPTION_TEXT_BORDER + inspector::CAPTION_TEXT_PAD_X + 43.0;
        // Fresh unfocused double-click on row 0: focus seeds the cursor at
        // the end (7 lines), yet the word comes from the top window.
        let mut ws = caption_workspace(vec![caption_block("b1", 1.0, 2.0, text)]);
        ws.select_captions_core(vec!["b1".into()]);
        ws.ui
            .caption_field_bounds
            .lock()
            .unwrap()
            .insert("caption-text-field", bounds);
        assert!(ws.caption_text_focus_click_core(Some((click_x, click_y)), 2));
        assert_eq!(ws.ui.text_focus, TextFocus::CaptionText);
        assert_eq!(ws.ui.caption_text.selection(), Some((6, 10)));
        assert_eq!(ws.ui.caption_text.selected_text(), Some("beta"));

        // Review P2-2: a stale-frame click outside the recorded bounds is
        // ignored and leaves the selection alone.
        assert!(!ws.caption_text_focus_click_core(Some((10.0, 10.0)), 2));
        assert_eq!(ws.ui.caption_text.selection(), Some((6, 10)));
        assert!(!ws.caption_text_focus_click_core(Some((10.0, 10.0)), 3));
        assert_eq!(ws.ui.caption_text.selection(), Some((6, 10)));

        // Review P2-3: the focused click path selects the word under the
        // pointer's cell (here "world" in "hello world") and ignores a
        // single click (that is the mouse-down handler's job).
        ws.ui.caption_text.set_text("hello world");
        ws.ui.caption_text.set_cursor(0);
        let world_x =
            1000.0 + inspector::CAPTION_TEXT_BORDER + inspector::CAPTION_TEXT_PAD_X + 44.0;
        assert!(!ws.caption_text_focused_click_core(Some((world_x, click_y)), 1));
        assert_eq!(ws.ui.caption_text.selection(), None);
        assert!(ws.caption_text_focused_click_core(Some((world_x, click_y)), 2));
        assert_eq!(ws.ui.caption_text.selected_text(), Some("world"));
        // Out-of-bounds focused clicks are ignored too.
        assert!(!ws.caption_text_focused_click_core(Some((10.0, 10.0)), 2));
        assert_eq!(ws.ui.caption_text.selected_text(), Some("world"));
    }

    /// Review P2-1: leaving the caption text field commits and clears a
    /// selection drag, and the auto-scroll tick refuses to move the caret
    /// when the field is not focused (even if a drag state outlived focus).
    #[test]
    fn caption_text_autoscroll_stops_when_focus_leaves_and_clears_the_drag() {
        let text = "l0\nl1\nl2\nl3\nl4\nl5\nl6";
        let bounds = Bounds {
            origin: gpui::point(px(1000.0), px(100.0)),
            size: gpui::size(px(286.0), px(70.0)),
        };
        let x = 1000.0 + inspector::CAPTION_TEXT_BORDER + inspector::CAPTION_TEXT_PAD_X + 5.0;
        let y = 100.0
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_Y
            + inspector::CAPTION_TEXT_LINE_HEIGHT / 2.0;
        let mut ws = two_captions();
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        ws.ui
            .caption_field_bounds
            .lock()
            .unwrap()
            .insert("caption-text-field", bounds);
        ws.ui.caption_text.set_text(text);
        ws.ui.caption_text.set_cursor(0);
        assert!(ws.caption_text_down_core(x, y, false));
        assert!(matches!(ws.drag, DragState::CaptionText { .. }));
        assert!(ws.caption_text_drag_core(x, 100.0 + 80.0));
        // Blurring (set_text_focus_core leaves CaptionText) clears the drag
        // and the tick does nothing afterwards.
        ws.set_text_focus_core(TextFocus::None);
        assert_eq!(ws.ui.text_focus, TextFocus::None);
        assert!(!matches!(ws.drag, DragState::CaptionText { .. }));
        let after_blur = (ws.ui.caption_text.cursor, ws.ui.caption_text.anchor);
        assert!(!ws.tick_caption_text_autoscroll());
        assert_eq!(
            (ws.ui.caption_text.cursor, ws.ui.caption_text.anchor),
            after_blur
        );
        // Even if a drag state somehow outlived focus, the tick guard
        // refuses to move the caret without the caption field focused.
        ws.select_captions_core(vec!["b1".into()]);
        ws.focus_caption_text_core();
        ws.ui.caption_text.set_text(text);
        ws.ui.caption_text.set_cursor(0);
        assert!(ws.caption_text_down_core(x, y, false));
        assert!(ws.caption_text_drag_core(x, 100.0 + 80.0));
        ws.ui.text_focus = TextFocus::None;
        let before = (ws.ui.caption_text.cursor, ws.ui.caption_text.anchor);
        assert!(!ws.tick_caption_text_autoscroll());
        assert_eq!(
            (ws.ui.caption_text.cursor, ws.ui.caption_text.anchor),
            before
        );
    }

    /// Issue 44: dragging a caption text selection past the field's top or
    /// bottom edge scrolls the 1–4 line visible window one display line per
    /// 33 ms tick step while extending the selection; it stops at the first
    /// and last lines and never leaves the text. Script mode is unaffected.
    #[gpui::test]
    async fn caption_text_drag_past_the_field_autoscrolls_the_visible_lines(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let long = (0..10)
            .map(|index| format!("line{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (view, cx) = caption_test_window(cx, |ws| {
            ws.select_captions_core(vec!["b1".into()]);
            ws.focus_caption_text_core();
            ws.ui.caption_text.set_text(long.clone());
            ws.ui.caption_text.set_cursor(0);
        });
        let text_len = long.len();
        cx.run_until_parked();
        let bounds = view.read_with(cx, |ws, _| {
            *ws.ui
                .caption_field_bounds
                .lock()
                .unwrap()
                .get("caption-text-field")
                .expect("the focused caption text field was painted")
        });
        let top = f32::from(bounds.origin.y);
        let bottom = top + f32::from(bounds.size.height);
        // Four visible lines: the field paints as a short 4-row box
        // (72 pt model minus the 1 pt borders GPUI reports).
        let height = f32::from(bounds.size.height);
        assert!(
            (60.0..80.0).contains(&height),
            "the focused field shows four 15 pt lines: {height}"
        );
        let x = f32::from(bounds.origin.x)
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_X
            + 3.0 * 7.4;
        let first_y = top
            + inspector::CAPTION_TEXT_BORDER
            + inspector::CAPTION_TEXT_PAD_Y
            + inspector::CAPTION_TEXT_LINE_HEIGHT / 2.0;
        let plain = gpui::Modifiers::default();
        let left = gpui::MouseButton::Left;
        let line_state = |ws: &Workspace| {
            let lines = text_input::wrapped_lines(
                &ws.ui.caption_text.text,
                inspector::CAPTION_TEXT_WRAP_WIDTH,
                inspector::caption_char_width,
            );
            let lane = text_input::line_index_at(&lines, ws.ui.caption_text.cursor);
            let window = text_input::visible_line_window(&lines, ws.ui.caption_text.cursor);
            (
                lane,
                window,
                ws.ui.caption_text.cursor,
                ws.ui.caption_text.anchor,
                lines.len(),
            )
        };
        // Press on line 0 (offset 3, column 3), then drag below the field:
        // the move clamps to the last visible line (line 3).
        cx.simulate_mouse_down(gpui::point(px(x), px(first_y)), left, plain);
        cx.simulate_mouse_move(gpui::point(px(x), px(bottom + 12.0)), Some(left), plain);
        let moved = view.read_with(cx, |ws, _| line_state(ws));
        assert_eq!(
            moved.0,
            Some(3),
            "the drag hit clamps to the last visible line"
        );
        assert_eq!(
            moved.1,
            (1, 5),
            "the cursor's line is inside the visible window"
        );
        assert_eq!(moved.3, Some(3), "the selection is anchored at the press");
        // One tick step scrolls down a line: the cursor moves to line 4 and
        // the visible window follows it (2..6).
        let stepped = view.update(cx, |ws, _| ws.tick_caption_text_autoscroll());
        assert!(stepped);
        let after_step = view.read_with(cx, |ws, _| line_state(ws));
        assert_eq!(after_step.0, Some(4));
        assert_eq!(after_step.1, (2, 6), "the window scrolled down one line");
        assert_eq!(after_step.3, Some(3), "the anchor stays at the press");
        assert!(after_step.2 > moved.2);
        // Keep ticking until the last line: the cursor stops on line 9 and
        // the window rests at 6..10; further ticks do nothing.
        for _ in 0..20 {
            view.update(cx, |ws, _| {
                let _ = ws.tick_caption_text_autoscroll();
            });
        }
        let end = view.read_with(cx, |ws, _| line_state(ws));
        assert_eq!(end.0, Some(9));
        assert_eq!(end.1, (6, 10));
        assert!(end.2 <= text_len, "the cursor never leaves the text");
        assert!(!view.update(cx, |ws, _| ws.tick_caption_text_autoscroll()));
        assert_eq!(view.read_with(cx, |ws, _| line_state(ws)), end);
        // Dragging above the field clamps to the first visible line, then
        // ticks scroll back up one line each.
        cx.simulate_mouse_move(gpui::point(px(x), px(top - 12.0)), Some(left), plain);
        let above = view.read_with(cx, |ws, _| line_state(ws));
        assert_eq!(above.0, Some(6), "the hit clamps to the first visible line");
        assert!(view.update(cx, |ws, _| ws.tick_caption_text_autoscroll()));
        let scrolled_up = view.read_with(cx, |ws, _| line_state(ws));
        assert_eq!(scrolled_up.0, Some(5));
        assert_eq!(scrolled_up.1, (3, 7));
        assert_eq!(scrolled_up.3, Some(3), "the anchor stays at the press");
        // Releasing ends the drag; the selection stays.
        cx.simulate_mouse_up(gpui::point(px(x), px(top - 12.0)), left, plain);
        assert!(view.read_with(cx, |ws, _| matches!(ws.drag, DragState::None)));
        assert!(
            !view.update(cx, |ws, _| ws.tick_caption_text_autoscroll()),
            "no auto-scroll after the drag ended"
        );
        // Script mode never auto-scrolls even with a drag-like state.
        view.update(cx, |ws, _| {
            ws.ui.script_mode = true;
            ws.drag = DragState::CaptionText {
                pointer: (x, bottom + 12.0),
            };
        });
        assert!(!view.update(cx, |ws, _| ws.tick_caption_text_autoscroll()));
    }

    /// The 33 ms tick loop calls the caption text auto-scroll step.
    #[test]
    fn caption_text_autoscroll_is_wired_into_the_tick_loop() {
        let source = include_str!("content.rs");
        let start = source
            .find("cx.background_executor()\n                    .timer(Duration::from_millis(33))")
            .or_else(|| source.find(".timer(Duration::from_millis(33))"))
            .expect("the 33 ms tick loop");
        let tail = &source[start..];
        let body = &tail[..tail.find(".detach()").expect("the tick loop's detach")];
        assert!(body.contains("this.tick_caption_text_autoscroll();"));
    }

    /// Issue 44: the "N more tabs" width cache is keyed by (language, hidden
    /// count): repeated lookups reuse the measured width, another count or
    /// language measures again, and a failed measurement is not cached.
    #[test]
    fn tab_more_width_cache_keys_by_language_and_hidden_count() {
        let cache: Mutex<HashMap<(i18n::Lang, usize), f32>> = Mutex::new(HashMap::new());
        let chrome = TAB_MORE_PAD_X * 2.0 + TAB_MORE_GAP + TAB_MORE_CHEVRON;
        let calls = std::cell::Cell::new(0u32);
        let measure = |width: Option<f32>| {
            calls.set(calls.get() + 1);
            width
        };
        let en = i18n::Lang::En;
        let first = tab_more_width_cached(&cache, en, 2, || measure(Some(30.0)));
        assert_eq!(first, chrome + 30.0);
        assert_eq!(calls.get(), 1);
        let second = tab_more_width_cached(&cache, en, 2, || measure(Some(99.0)));
        assert_eq!(second, first, "the cached width is reused");
        assert_eq!(calls.get(), 1);
        let other_count = tab_more_width_cached(&cache, en, 3, || measure(Some(36.0)));
        assert_eq!(other_count, chrome + 36.0);
        assert_eq!(calls.get(), 2);
        let other_lang =
            tab_more_width_cached(&cache, i18n::Lang::ZhHans, 2, || measure(Some(48.0)));
        assert_eq!(other_lang, chrome + 48.0);
        assert_eq!(calls.get(), 3);
        // A failed measurement returns the fixed fallback and is retried.
        let failed = tab_more_width_cached(&cache, en, 4, || measure(None));
        assert_eq!(failed, TAB_MORE_WIDTH);
        assert_eq!(calls.get(), 4);
        let retried = tab_more_width_cached(&cache, en, 4, || measure(Some(40.0)));
        assert_eq!(retried, chrome + 40.0);
        assert_eq!(calls.get(), 5);
    }

    /// Issue 44: a repaint with the same tab count and language does not
    /// re-shape the "N more tabs" label: the width comes from the cache.
    #[gpui::test]
    async fn tab_more_button_width_is_shaped_once_per_key_across_frames(
        cx: &mut gpui::TestAppContext,
    ) {
        let _globals = KeepRenderGlobals::enter();
        let (view, cx) = caption_test_window(cx, |ws| {
            for index in 1..20u64 {
                ws.tabs.push(TabSlot {
                    id: index + 1,
                    backend: Some(exit_probe(false)),
                    ui: Some(UiState::new()),
                    title: format!("Tab {index}"),
                    dirty: false,
                });
            }
        });
        cx.run_until_parked();
        let (first_paints, first_shapes, cache_len) = view.read_with(cx, |ws, _| {
            (
                TAB_STRIP_PAINTS.with(|count| count.get()),
                TAB_MORE_SHAPES.with(|count| count.get()),
                ws.ui.tab_more_widths.lock().unwrap().len(),
            )
        });
        assert!(first_paints >= 1, "the first frame painted the tab strip");
        assert!(
            first_shapes >= 1,
            "the first frame shaped the overflow label"
        );
        assert!(
            cache_len >= 1,
            "the shaped widths were stored per (language, hidden count)"
        );
        let cache: Vec<((i18n::Lang, usize), f32)> = view.read_with(cx, |ws, _| {
            ws.ui
                .tab_more_widths
                .lock()
                .unwrap()
                .iter()
                .map(|(key, width)| (*key, *width))
                .collect()
        });
        let chrome = TAB_MORE_PAD_X * 2.0 + TAB_MORE_GAP + TAB_MORE_CHEVRON;
        for ((lang, hidden), width) in cache {
            assert_eq!(lang, i18n::current());
            assert!(
                hidden >= 1,
                "only overflow counts with hidden tabs are asked for"
            );
            assert!(
                width.is_finite() && width > chrome && width < TAB_MORE_WIDTH + 120.0,
                "a shaped label plus chrome: {width} (hidden {hidden})"
            );
        }
        // Force one more frame: the strip repaints, but no label is shaped.
        view.update(cx, |_, cx| cx.notify());
        cx.update(|window, cx| {
            let clear = window.draw(cx);
            clear.clear(cx);
        });
        let (second_paints, second_shapes) = view.read_with(cx, |_, _| {
            (
                TAB_STRIP_PAINTS.with(|count| count.get()),
                TAB_MORE_SHAPES.with(|count| count.get()),
            )
        });
        assert!(
            second_paints > first_paints,
            "the second frame repainted the tab strip"
        );
        assert_eq!(
            second_shapes, first_shapes,
            "the cached widths skip shape_text on the next frame"
        );
    }
}
