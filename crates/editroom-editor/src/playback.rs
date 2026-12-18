//! Playing the timeline: the editor-side wrapper around the media engine's
//! `Player`.
//!
//! A `Playback` belongs to the editor's thread like the [`Editor`](crate::Editor)
//! does; the player inside is `Send + Sync` and does its work on its own
//! threads. The shell owns the transport state the document doesn't (the
//! playhead, loop) and calls [`Playback::sync_timeline`] after every change
//! to the project ([`crate::Editor::revision`] moved) so the player plays the cut
//! as it is now.
//!
//! Opening and updating the player report the media engine's own error:
//! nothing is swallowed behind an `Unimplemented` placeholder, so the shell
//! can show why playback failed (and retry when the engine or a device is
//! available again).

use std::sync::Arc;
use std::time::Duration;

use editroom_media::{BgraFrame, Player, PlayerOptions, PlayerStats, VideoBackend};
use editroom_project::Project;

use crate::error::EditorError;

/// The player for the open project.
#[derive(Clone)]
pub struct Playback {
    player: Player,
    options: PlayerOptions,
}

impl Playback {
    /// A playback for `project` (its visible video and audible audio, see
    /// [`crate::timeline_map::media_timeline`]), or the media engine's error
    /// when it cannot open one.
    pub fn open(project: &Project, options: PlayerOptions) -> Result<Playback, EditorError> {
        let timeline = crate::timeline_map::media_timeline(project);
        let player = Player::open(&timeline, options).map_err(EditorError::from)?;
        Ok(Playback { player, options })
    }

    /// Replaces what plays after the project changed, keeping the position
    /// when it is still inside the new timeline. An error from the player is
    /// reported as it is.
    pub fn sync_timeline(&mut self, project: &Project) -> Result<(), EditorError> {
        let timeline = crate::timeline_map::media_timeline(project);
        self.player
            .set_timeline(&timeline)
            .map_err(EditorError::from)
    }

    /// Starts, or goes on, from the current position.
    pub fn play(&self) -> Result<(), EditorError> {
        self.player.play().map_err(EditorError::from)
    }

    /// Stops, keeping the position.
    pub fn pause(&self) {
        self.player.pause();
    }

    /// Stops and rewinds to the start.
    pub fn stop(&self) {
        self.player.stop();
    }

    /// Moves the playhead.
    pub fn seek(&self, to: Duration) {
        self.player.seek(to);
    }

    /// Where the playhead is.
    pub fn position(&self) -> Duration {
        self.player.position()
    }

    /// Whether it is playing.
    pub fn is_playing(&self) -> bool {
        self.player.is_playing()
    }

    /// The frame for the current position, in display orientation.
    pub fn frame(&self) -> Option<Arc<BgraFrame>> {
        self.player.frame()
    }

    /// Increments every time [`Playback::frame`] changes: redraw when it moves.
    pub fn revision(&self) -> u64 {
        self.player.frame_revision()
    }

    /// Playback quality counters, monotonic since the player opened.
    pub fn stats(&self) -> PlayerStats {
        self.player.stats()
    }

    /// The backend decoding video.
    pub fn backend(&self) -> Option<VideoBackend> {
        Some(self.player.backend())
    }

    /// The options the player was opened with.
    pub fn options(&self) -> PlayerOptions {
        self.options
    }
}
