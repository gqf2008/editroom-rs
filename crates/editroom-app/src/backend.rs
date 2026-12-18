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

use editroom_editor::commands::CommandOutcome;
use editroom_editor::{AssetId, ClipId, CommandContext, Edge, TimelineSnapshot};

use crate::view_model::{LibraryItemId, Seconds, WorkspaceView};

pub mod demo;
pub mod editor;
pub mod handle;
pub mod real;

pub use editor::EditorBackend;
pub use handle::BackendHandle;
pub use real::RealBackend;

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
    fn import(&mut self, _paths: &[PathBuf]) {}
    /// Appends one library item to the timeline (video → V1, audio → A1).
    fn append_asset(&mut self, _library_id: LibraryItemId) -> Result<(), String> {
        Err("The demo shell has no project to append to; create a new project (⌘N)".into())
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
    fn new_project(&mut self) {}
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
    /// Starts exporting to `output` in the background.
    fn start_export(&mut self, _output: PathBuf) -> Result<(), String> {
        Err("export needs an open project".into())
    }
    fn cancel_export(&mut self) {}
}
