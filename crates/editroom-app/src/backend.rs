//! The UI's only data source: the `Backend` trait, with `backend::real` as
//! its implementation over `editroom-media` and the demo project. Views draw
//! only these view models; a later `editroom-project`-backed implementation
//! slots in behind the same trait.
//!
//! Reads are cheap and pull-based: the root view calls `snapshot()` once per
//! render and draws what comes back. Edits go through the small mutators,
//! which implementations turn into project commands (with undo).

use std::path::PathBuf;

use crate::view_model::{ClipId, Seconds, WorkspaceView};

pub mod demo;
pub mod handle;
pub mod real;

pub use handle::BackendHandle;
pub use real::RealBackend;

/// Which edge of a clip a trim touches. Stage B's trim gesture reads it.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrimEdge {
    Start,
    End,
}

/// The interface between the editor's data and the visible shell. The edit
/// mutators land with the interactions (Stage B); the stub keeps them as
/// deliberate no-ops so the trait is the whole contract.
#[allow(dead_code)]
pub trait Backend: Send {
    /// Everything the window draws this frame.
    fn snapshot(&mut self) -> WorkspaceView;

    // -- transport -----------------------------------------------------------
    fn seek(&mut self, _to: Seconds) {}
    fn set_playhead(&mut self, to: Seconds) {
        self.seek(to);
    }
    fn toggle_play(&mut self) {}
    fn toggle_loop(&mut self) {}

    // -- media ---------------------------------------------------------------
    fn import(&mut self, _paths: &[PathBuf]) {}

    /// Releases background workers before the process exits (the capture
    /// path calls this; backends without workers keep the no-op).
    fn shutdown(&mut self) {}

    // -- editing (Stage B wires these to keys and gestures) -------------------
    fn split_at(&mut self, _at: Seconds) {}
    fn trim(&mut self, _id: ClipId, _edge: TrimEdge, _to: Seconds) {}
    fn delete(&mut self, _ids: &[ClipId]) {}
    fn ripple_delete(&mut self, _ids: &[ClipId]) {}
    fn undo(&mut self) {}
    fn redo(&mut self) {}
    fn add_marker(&mut self, _at: Seconds) {}
}
