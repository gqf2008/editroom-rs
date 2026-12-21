//! The UI's only data source: the `Backend` trait, with two implementations:
//!
//! - `backend::real` — the demo cut (`backend::demo`) decoded through
//!   `editroom-media`; it keeps the aligned look of the reference app and
//!   backs the default / `--demo` run (and `scripts/smoke.sh` /
//!   `scripts/ui-align.sh`);
//! - `backend::editor` — a real project session: [`editroom_editor::Editor`]
//!   (document, undo stack, import, background caches, export) plus
//!   [`editroom_editor::Playback`]; used for `--open` / `--new` / `--import`
//!   and every project opened or created in the window.
//!
//! Reads are cheap and pull-based: the root view calls `snapshot()` once per
//! render and draws what comes back. Edits go through the mutators below,
//! which the editor backend turns into `Editor` calls (each one undo step).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use editroom_editor::commands::CommandOutcome;
use editroom_editor::{AssetId, BgraFrame, ClipId, CommandContext, Edge, TimelineSnapshot};
use gpui::RenderImage;

use crate::actions::{ExportRequest, InspectorAction};
use crate::view_model::{
    ClipKind, ClipView, InspectorState, LibraryItemId, Seconds, TrackId as ViewTrackId,
    WorkspaceView,
};

pub mod demo;
pub mod editor;
pub mod export_composed;
pub mod handle;
pub mod preview_worker;
pub mod real;
pub mod reveal;

pub use editor::EditorBackend;
pub use handle::BackendHandle;
pub use real::RealBackend;

/// Something the backend finished on a background thread that the shell
/// wants to react to (refresh the selection after an open, run the action
/// that waited for a save, …). The backend also puts the human-readable
/// outcome into `WorkspaceView::status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendEvent {
    Opened(PathBuf),
    OpenFailed(String),
    Saved(PathBuf),
    SaveFailed(String),
    Imported {
        count: usize,
        failed: usize,
    },
    /// A background folder job (sync, Reload Folder from Disk, Locate
    /// Folder) finished or failed; the shell turns it into its localized
    /// toast and keeps the Media panel in step.
    Folder(FolderEvent),
}

/// The outcome of one background folder operation, as the shell sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderEvent {
    /// A background `syncFolders` finished (no toast unless it has
    /// warnings).
    Synced { warnings: Vec<String> },
    /// Reload Folder from Disk applied its changes; `warnings` lists files
    /// that could not be scanned/probed (the operation still succeeded).
    Reloaded {
        folder: String,
        reloaded: usize,
        warnings: Vec<String>,
    },
    /// Locate Folder applied its changes; `warnings` lists files that could
    /// not be scanned/probed.
    Located {
        old: String,
        new: PathBuf,
        warnings: Vec<String>,
    },
    /// The job could not be started/applied (nothing changed).
    Failed { reload: bool, error: String },
}

/// The interface between the editor's data and the visible shell. Mutators
/// the current backend does not support keep the default no-op (the demo
/// backend); the editor backend implements all of them.
#[allow(dead_code)]
pub trait Backend: Send {
    /// Everything the window draws this frame. Called once per render; the
    /// editor backend polls its background jobs and issues the requests for
    /// what is visible but not cached yet.
    fn snapshot(&mut self) -> WorkspaceView;

    // -- transport -----------------------------------------------------------
    fn seek(&mut self, _to: Seconds) {}
    fn set_playhead(&mut self, to: Seconds) {
        self.seek(to);
    }
    fn toggle_play(&mut self) {}
    /// Pauses playback when the transport is playing (used when a tab is
    /// left/restored so no background tab keeps playing audio).
    fn pause(&mut self) {
        if self.is_playing() {
            self.toggle_play();
        }
    }
    /// Starts playback (the `--play` capture flag).
    fn start_playback(&mut self) {
        self.toggle_play();
    }
    /// Whether the transport is currently playing (skimming pauses while
    /// playing, like the original).
    fn is_playing(&self) -> bool {
        false
    }
    fn toggle_loop(&mut self) {}
    /// Skimming: the frame to preview under the pointer (`None` = back to the
    /// playhead's frame). Never moves the playhead.
    fn set_skim(&mut self, _to: Option<f64>) {}
    /// Plays a short scrub snippet at `at` (audio scrubbing while the
    /// playhead is dragged; the switch is read from the settings file).
    fn scrub_audio(&mut self, _at: Seconds) {}
    /// Silences a scrub snippet in flight (playhead released, skim ended, playback started).
    fn stop_scrub(&mut self) {}

    // -- media ---------------------------------------------------------------
    /// Imports files into the media library; failures are logged to stderr
    /// and surfaced in `WorkspaceView::status` / `decode_failures`.
    fn import(&mut self, _paths: &[PathBuf]) -> Result<(), String> {
        Err("the demo shell cannot import media; run without --demo to use the editor".into())
    }
    /// Appends one library item to the timeline (video → V1, audio → A1).
    fn append_asset(&mut self, _library_id: LibraryItemId) -> Result<(), String> {
        Err("The demo shell has no project to append to; create a new project (⌘N)".into())
    }

    /// Whether the open project has unsaved changes (the demo shell never
    /// does: it has no editable document).
    fn is_dirty(&self) -> bool {
        false
    }

    /// Takes the events of background file operations completed since the
    /// last call (a cheap drain; normally empty).
    fn take_events(&mut self) -> Vec<BackendEvent> {
        Vec::new()
    }

    /// Releases background workers before the process exits.
    fn shutdown(&mut self) {}

    // -- editing -------------------------------------------------------------
    /// Splits at `t` (all clips under it, or the selection when non-empty).
    fn split_at(&mut self, _at: Seconds) {}
    /// Splits one clip at `at` (the cut tool's click).
    fn split_clip(&mut self, _clip: ClipId, _at: Seconds) -> Result<(), String> {
        Ok(())
    }
    fn trim(&mut self, _id: ClipId, _edge: Edge, _to: Seconds) {}
    fn trim_group(&mut self, _clips: &[ClipId], _edge: Edge, _to: Seconds) -> Result<(), String> {
        Ok(())
    }
    fn delete(&mut self, _ids: &[ClipId], _ripple: bool) {}
    fn undo(&mut self) {}
    fn redo(&mut self) {}
    fn add_marker(&mut self, _at: Seconds) {}
    /// Toggles one track's Hidden / Muted / Solo / Locked switch
    /// (`Editor::set_track_switch`, one undo step). `track` is the view id
    /// from `TrackView::id`.
    fn set_track_switch(
        &mut self,
        _track: ViewTrackId,
        _switch: editroom_editor::TrackSwitch,
        _on: bool,
    ) -> Result<(), String> {
        Err("track switches need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Sets an audio track's gain in dB (`Editor::set_track_gain`, one undo
    /// step).
    fn set_track_gain(&mut self, _track: ViewTrackId, _db: f64) -> Result<(), String> {
        Err("track gain needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Sets a clip's fade lengths while keeping its curves
    /// (`Editor::set_fade` with `None` curves, one undo step).
    fn set_fade(&mut self, _clip: ClipId, _fade_in: f64, _fade_out: f64) -> Result<(), String> {
        Err("fade edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Sets an audio clip's gain in dB (`Editor::set_clip_gain`, one undo
    /// step).
    fn set_clip_gain(&mut self, _clip: ClipId, _db: f64) -> Result<(), String> {
        Err("gain edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// The view id (`ClipView::id`) of an editor clip, for drag previews
    /// (`None` when this backend has no editor document).
    fn clip_view_id(&self, _clip: ClipId) -> Option<u64> {
        None
    }

    // -- editor-backed operations (the demo defaults are unsupported) -------
    /// Whether this backend is an `Editor` session (project title/dirty in
    /// the title bar, timeline interaction, commands and file dialogs).
    fn is_editable(&self) -> bool {
        false
    }
    /// The document's timeline snapshot, for hit testing and trim drags.
    fn timeline(&self) -> Option<TimelineSnapshot> {
        None
    }
    /// The selected timeline clips (editor ids).
    fn selection(&self) -> Vec<ClipId> {
        Vec::new()
    }
    fn set_selection(&mut self, _ids: Vec<ClipId>) {}
    fn clear_selection(&mut self) {
        self.set_selection(Vec::new());
    }
    fn apply_click(&mut self, _clip: ClipId, _extend: bool) {}
    /// Deletes a marker (a click-selected marker + ⌫, or the panel's delete).
    fn delete_marker(&mut self, _marker: editroom_editor::MarkerId) -> Result<(), String> {
        Ok(())
    }
    /// Renames a marker (the panel's name field; live — consecutive calls
    /// share one undo step until `end_live_edit`).
    fn rename_marker(
        &mut self,
        _marker: editroom_editor::MarkerId,
        _name: &str,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Sets a marker's tint from its index in `MARKER_TINTS`.
    fn set_marker_tint(
        &mut self,
        _marker: editroom_editor::MarkerId,
        _tint: u8,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Moves a marker to `time` (the drag; live, one undo step per drag).
    fn move_marker(
        &mut self,
        _marker: editroom_editor::MarkerId,
        _time: Seconds,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Closes the open live edit (marker drag release / name field close)
    /// so the next edit is a new undo step.
    fn end_live_edit(&mut self) {}
    /// Throws away the open live edit without recording an undo step
    /// (original `discardLive`): leaving a tab mid-drag rolls the drag back
    /// instead of committing half of it.
    fn discard_live_edit(&mut self) {}
    /// The editor id behind a marker's view id (the marker panel's rows).
    fn marker_id(&self, _view: u64) -> Option<editroom_editor::MarkerId> {
        None
    }
    /// The view id of a marker in the editor's timeline (for the panel's
    /// current-row highlight and the stale-marker check).
    fn marker_view_id(&self, _id: editroom_editor::MarkerId) -> Option<u64> {
        None
    }
    /// Runs one command of `editroom_editor::commands` by its id.
    fn run_command(
        &mut self,
        _id: &'static str,
        _context: &CommandContext,
    ) -> Result<CommandOutcome, String> {
        Err("commands need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Opens a `.room` / `.cutplay` project.
    fn open(&mut self, _path: &Path) -> Result<(), String> {
        Err("the demo shell cannot open projects; pass --demo only for the demo".into())
    }
    /// Starts a new empty project.
    fn new_project(&mut self) -> Result<(), String> {
        Err("the demo shell cannot create projects; run without --demo to use the editor".into())
    }
    /// Saves the project: to `path` when given, else to the file it came from.
    fn save_to(&mut self, _path: Option<&Path>) -> Result<PathBuf, String> {
        Err("the demo shell cannot save projects".into())
    }
    /// The path the project was opened from / last saved to.
    fn project_path(&self) -> Option<PathBuf> {
        None
    }
    /// The default export path: beside the project file (or `~/Movies`),
    /// named after the project title.
    fn default_export_path(&self) -> Option<PathBuf> {
        None
    }
    /// Selects a library item by its editor asset id (Reveal in Media).
    fn reveal_asset(&mut self, _asset: AssetId) -> bool {
        false
    }
    /// Starts exporting to `output` in the background. An existing target
    /// must be confirmed by the caller (`overwrite`).
    fn start_export(&mut self, output: PathBuf) -> Result<(), String> {
        self.start_export_with(output, false)
    }
    fn start_export_with(&mut self, _output: PathBuf, _overwrite: bool) -> Result<(), String> {
        Err("export needs an open project".into())
    }
    fn cancel_export(&mut self) {}
    /// Slides clips and their linked partners in time (one undo step; snaps
    /// to the frame grid and clamps at zero inside the editor).
    fn move_clips(&mut self, _clips: &[ClipId], _delta: f64) -> Result<(), String> {
        Err("the demo shell cannot move clips; run without --demo to use the editor".into())
    }
    /// Plans a move drag for the timeline ghost: returns the snapped delta,
    /// the snap guide time (if any) and the moved clips' view ids.
    fn plan_move(
        &self,
        _clips: &[ClipId],
        raw_delta: f64,
        _pps: f64,
        _snapping: bool,
    ) -> (f64, Option<f64>, Vec<u64>) {
        (raw_delta, None, Vec::new())
    }
    /// The stretch a ripple trim (Q/W) would remove at the playhead.
    fn ripple_range(&self, _playhead: f64, _head: bool) -> Option<(f64, f64)> {
        None
    }
    /// Sticky trim: moves the edge by `delta` while neighbours ride along.
    fn sticky_trim(&mut self, _clips: &[ClipId], _edge: Edge, _delta: f64) -> Result<f64, String> {
        Err("the demo shell cannot trim clips; run without --demo to use the editor".into())
    }

    // -- Wave-1 capability wiring -------------------------------------------
    /// The context menu/keyboard commands are evaluated with (the backend's
    /// current playhead and selection).
    fn command_context(&self) -> CommandContext {
        CommandContext::default()
    }
    /// Whether a command of the shared table is enabled right now
    /// (`CommandSpec::enabled`). The demo backend has no document: every
    /// command is reported enabled and run_command rejects them.
    fn command_enabled(&self, _id: &'static str, _context: &CommandContext) -> bool {
        true
    }
    /// The command's English title from the shared table (the demo backend
    /// never toggles captions). The menu and status text are localized by the
    /// app through `i18n::command_title`; this stays as the GUI-free
    /// fallback.
    fn command_title(&self, id: &'static str, _context: &CommandContext) -> String {
        editroom_editor::commands::find(editroom_editor::CommandId(id))
            .map(|spec| spec.title.to_string())
            .unwrap_or_else(|| id.to_string())
    }
    /// Whether the `captions` command is currently in its "Remove Captions"
    /// state for this selection. Structured state (not the English title
    /// string) so the menu can localize Add/Remove Captions.
    fn captions_removing(&self, _context: &CommandContext) -> bool {
        false
    }
    /// Applies one inspector edit (one Editor undo step where the editor has
    /// an API). Returns a short status message, or why it was refused.
    fn inspector_apply(&mut self, _action: &InspectorAction) -> Result<String, String> {
        Err("inspector edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    // -- captions ------------------------------------------------------------
    /// Replaces the caption track's whole style (the editor refuses
    /// non-finite/out-of-range values with a message). Consecutive caption
    /// style/text changes share one live undo step until [`Backend::end_live_edit`]
    /// or another edit (slider drag / text field session).
    fn set_caption_style(&mut self, _style: editroom_project::CaptionStyle) -> Result<(), String> {
        Err("caption edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Puts the caption look back as captions first had it (the original
    /// Style › Reset: defaults keeping the track's shadow, x and y). One
    /// Editor undo step; for a full reset pass `CaptionStyle::default()` to
    /// [`Backend::set_caption_style`]. The default (demo) implementation has
    /// no caption track and reports the usual unsupported error.
    fn reset_caption_style(&mut self) -> Result<(), String> {
        let view = self.snapshot();
        if !view.captions.present {
            return Err("caption edits need an open project (New ⌘N or Open ⌘O)".into());
        }
        let current = view.captions.style;
        let plain = editroom_project::CaptionStyle {
            shadow: current.shadow,
            x: current.x,
            y: current.y,
            ..editroom_project::CaptionStyle::default()
        };
        self.set_caption_style(plain)
    }
    /// Shows or hides the caption track (one Editor undo step).
    fn set_captions_hidden(&mut self, _hidden: bool) -> Result<(), String> {
        Err("caption edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Removes the caption track, every clip's captions and every word fix
    /// (one Editor undo step).
    fn remove_caption_track(&mut self) -> Result<(), String> {
        Err("caption edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Removes captions from one clip (view id) and what is linked to it
    /// (`Editor::remove_captions_from_clip`, one undo step). Returns how
    /// many clips lost captions.
    fn remove_captions_from_clip(&mut self, _clip_view_id: u64) -> Result<usize, String> {
        Err("caption edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Replaces one caption block's text, found by its view id
    /// (`CaptionBlockView::id`). Shares the live caption undo session with
    /// [`Backend::set_caption_style`] until [`Backend::end_live_edit`] or
    /// another edit.
    fn set_caption_text(&mut self, _block_id: &str, _text: &str) -> Result<(), String> {
        Err("caption edits need an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Looks up one caption block by its view id.
    fn caption_block(&self, _block_id: &str) -> Option<crate::view_model::CaptionBlockView> {
        None
    }
    /// Filters the media library through `editroom_analysis::SearchIndex`.
    fn set_search(&mut self, _query: &str) {}
    /// Plans a Magic prompt locally and stores the plan for preview/apply.
    fn magic_plan(&mut self, _prompt: &str) -> Result<(), String> {
        Err("Magic needs an open project".into())
    }
    /// Applies the stored Magic plan through the open Editor.
    fn magic_apply(&mut self) -> Result<(), String> {
        Err("Magic needs an open project".into())
    }
    /// Drops the stored Magic plan (Cancel).
    fn magic_cancel(&mut self) {}
    /// Checks one provider's configuration (and a local endpoint's TCP
    /// reachability): returns the status line or the error, and records it
    /// in the Magic view. Never contacts a remote endpoint automatically.
    fn magic_check_provider(&mut self, _name: &str) -> Result<String, String> {
        Err("Magic needs an open project".into())
    }
    /// Takes library items out of the project (the files stay on disk),
    /// with the clips that use them (`Editor::remove_assets`, one undo
    /// step). Returns how many items were removed. The demo shell has no
    /// project to remove from.
    fn remove_assets(&mut self, _library_ids: &[LibraryItemId]) -> Result<usize, String> {
        Err("removing media needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Probes library items' files again and refreshes their metadata
    /// (`Editor::reload_assets`). Returns how many were reloaded.
    fn reload_assets(&mut self, _library_ids: &[LibraryItemId]) -> Result<usize, String> {
        Err("reloading media needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Removes a folder in the Media panel from the project with everything
    /// in it (`Editor::remove_folder`, one undo step).
    fn remove_folder(&mut self, _folder: &str) -> Result<usize, String> {
        Err("removing a folder needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Reload Folder from Disk: starts scanning the folder and probing its
    /// items in the background; the outcome arrives as
    /// [`BackendEvent::Folder`] (`FolderEvent::Reloaded` / `Failed`), one
    /// undo step when applied.
    fn reload_folder(&mut self, _folder: &str) -> Result<(), String> {
        Err("reloading a folder needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Locate Folder: starts the relocation in the background; the outcome
    /// arrives as [`BackendEvent::Folder`] (`FolderEvent::Located` /
    /// `Failed`), one undo step when applied.
    fn locate_folder(&mut self, _old: &str, _new: &Path) -> Result<(), String> {
        Err("locating a folder needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Brings linked folders and media up to date with the disk in the
    /// background (original `didBecomeActive` / `resume` `syncFolders`); a
    /// silent no-op when nothing is open or another media job is running.
    fn sync_folders(&mut self) {}
    /// Drops the cached "is this linked folder a directory?" answers so the
    /// next snapshot re-probes the disk (folder switches and refresh points;
    /// the per-frame snapshot itself is cached).
    fn invalidate_folder_status(&mut self) {}
    /// Match Sequence to Clip: sets the sequence's frame size and rate to a
    /// video's (`Editor::match_sequence`, one undo step).
    fn match_sequence(&mut self, _library_id: LibraryItemId) -> Result<(), String> {
        Err("matching the sequence needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Reveals a library item's file in the platform file manager.
    fn show_in_finder(&mut self, _library_id: LibraryItemId) -> Result<(), String> {
        Err("showing a file needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Reveals a linked media folder in the platform file manager.
    fn reveal_folder(&mut self, _folder: &str) -> Result<(), String> {
        Err("showing a folder needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Renames a track (`Editor::rename_track`, one undo step; an empty
    /// name clears it).
    fn rename_track(&mut self, _track: ViewTrackId, _name: &str) -> Result<(), String> {
        Err("renaming a track needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Removes a track and its clips (`Editor::remove_track`, one undo
    /// step; the last track of a kind stays).
    fn remove_track(&mut self, _track: ViewTrackId) -> Result<(), String> {
        Err("deleting a track needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Turns an audio track down while another has sound, or stops it
    /// (`Editor::set_duck`, one undo step).
    fn set_duck(
        &mut self,
        _track: ViewTrackId,
        _under: Option<ViewTrackId>,
        _amount: Option<f64>,
    ) -> Result<(), String> {
        Err("track ducking needs an open project (New ⌘N or Open ⌘O)".into())
    }
    /// Relinks a missing library item to a new file path (`Editor::relink`).
    /// Cut to Beat: detects the beats of the selected audio clip and cuts
    /// the selection at them (one undo step). Returns a status line.
    fn cut_to_beats(&mut self) -> Result<String, String> {
        Err("Cut to Beat needs an open project".into())
    }

    fn relink(&mut self, _library_id: LibraryItemId, _path: &Path) -> Result<(), String> {
        Err("relink needs an open project".into())
    }
    /// Marks a library item as the selected one (view id).
    fn select_library(&mut self, _library_id: LibraryItemId) {}
    /// Starts a composed export with the sheet's options.
    fn start_export_request(&mut self, request: ExportRequest) -> Result<(), String> {
        self.start_export_with(request.output, request.overwrite)
    }
    /// Whether an export is still running.
    fn export_running(&self) -> bool {
        false
    }
    /// A JSON snapshot of the session for the E2E script's `assert` lines.
    fn script_state(&mut self) -> serde_json::Value {
        serde_json::Value::Null
    }
    /// Whether background work (file IO, export, decodes) has settled, for
    /// the E2E script's implicit waits.
    fn script_is_idle(&self) -> bool {
        true
    }
}

/// One frame of BGRA pixels into a GPUI `RenderImage`: the buffer is handed
/// over untouched (GPUI's texture bytes are in that order), and a buffer that
/// does not match its dimensions is refused instead of showing garbage.
/// Shared by the editor and demo backends (one conversion, not two copies).
pub(crate) fn bgra_to_render(frame: &BgraFrame) -> Option<Arc<RenderImage>> {
    let data = frame.data.clone();
    image::RgbaImage::from_raw(frame.width, frame.height, data)
        .map(|image| Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

/// The inspector's numbers for the selected clip(s): the selected clip's own
/// fades, its linked partner's for the AUDIO FADE rows, and the track label
/// from the caller's track list. Shared by both backends.
pub(crate) fn inspector_state_for(
    selected: Option<&ClipView>,
    clips: &[ClipView],
    track_label: impl FnOnce(&ClipView) -> String,
) -> InspectorState {
    let (video_clip, audio_clip) = match selected {
        None => (None, None),
        Some(clip) if clip.kind == ClipKind::Audio => {
            let video = clip.linked.and_then(|id| clips.iter().find(|o| o.id == id));
            (video, Some(clip))
        }
        Some(clip) => {
            let audio = clips.iter().find(|o| o.linked == Some(clip.id));
            (Some(clip), audio)
        }
    };
    InspectorState {
        clip_name: selected
            .map(|clip| clip.name.clone())
            .unwrap_or_else(|| "Sequence".into()),
        header_kind: selected.map(|clip| clip.kind).unwrap_or(ClipKind::Video),
        track_label: selected.map(track_label).unwrap_or_default(),
        range_start: selected.map(|clip| clip.start).unwrap_or(0.0),
        range_end: selected
            .map(|clip| clip.start + clip.duration)
            .unwrap_or(0.0),
        speed_percent: selected.and_then(|clip| clip.speed_percent).unwrap_or(100),
        gain_db: selected.map(|clip| clip.gain_db).unwrap_or(0.0),
        speed_needle: 0.5,
        gain_needle: 0.5,
        scale: 100,
        x: 0,
        y: 0,
        wheel_shadows: (0.5, 0.5),
        wheel_mid: (0.5, 0.5),
        wheel_highlights: (0.5, 0.5),
        has_transition_dot: false,
        selection_empty: selected.is_none(),
        fade_in: video_clip.map(|clip| clip.fade_in).unwrap_or(0.0),
        fade_out: video_clip.map(|clip| clip.fade_out).unwrap_or(0.0),
        audio_fade_in: audio_clip.map(|clip| clip.fade_in).unwrap_or(0.0),
        audio_fade_out: audio_clip.map(|clip| clip.fade_out).unwrap_or(0.0),
        grade_exposure: 0.0,
        detail: None,
    }
}
