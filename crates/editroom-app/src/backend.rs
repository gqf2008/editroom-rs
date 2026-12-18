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

use crate::view_model::{
    ClipKind, ClipView, InspectorState, LibraryItemId, Seconds, WorkspaceView,
};

pub mod demo;
pub mod editor;
pub mod handle;
pub mod real;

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
    Imported { count: usize, failed: usize },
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
    /// Deletes a marker (a click-selected marker + ⌫).
    fn delete_marker(&mut self, _marker: editroom_editor::MarkerId) -> Result<(), String> {
        Ok(())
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
    }
}
