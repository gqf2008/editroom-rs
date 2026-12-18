//! Playing the timeline: the editor-side wrapper around the media engine's
//! `Player`.
//!
//! **Contract (skeleton — implemented once `editroom_media::Player` lands,
//! by the next team member).**
//!
//! A `Playback` belongs to the editor's thread like the [`Editor`](crate::Editor)
//! does; the player inside is `Send + Sync` and does its work on its own
//! threads. The shell owns the transport state the document doesn't (the
//! playhead, loop) and calls [`Playback::sync_timeline`] after every change
//! to the project ([`crate::Editor::revision`] moved) so the player plays the cut
//! as it is now.
//!
//! Until the engine exists, opening a timeline yields a `Playback` without a
//! player: it reports idle values and `Err(Unimplemented)` from the calls
//! that would start it, so the shell can be written against the final API.

use std::sync::Arc;
use std::time::Duration;

use editroom_media::{BgraFrame, Player, PlayerOptions, PlayerStats, VideoBackend};
use editroom_project::Project;

use crate::error::EditorError;

/// The player for the open project.
#[derive(Clone, Debug)]
pub struct Playback {
    player: Option<Player>,
    options: PlayerOptions,
    position: Duration,
    playing: bool,
}

impl Playback {
    /// A playback for `project` (its visible video and audible audio, see
    /// [`crate::timeline_map::media_timeline`]), or none when the engine is
    /// not there yet — in which case the calls below answer with idle
    /// values rather than failing.
    pub fn open(project: &Project, options: PlayerOptions) -> Playback {
        let timeline = crate::timeline_map::media_timeline(project);
        let player = Player::open(&timeline, options).ok();
        Playback {
            player,
            options,
            position: Duration::ZERO,
            playing: false,
        }
    }

    /// Replaces what plays after the project changed, keeping the position
    /// when it is still inside the new timeline.
    pub fn sync_timeline(&mut self, project: &Project) -> Result<(), EditorError> {
        let timeline = crate::timeline_map::media_timeline(project);
        match &self.player {
            Some(player) => player.set_timeline(&timeline).map_err(EditorError::from),
            None => {
                self.player = Player::open(&timeline, self.options).ok();
                Ok(())
            }
        }
    }

    /// Starts, or goes on, from the current position.
    pub fn play(&self) -> Result<(), EditorError> {
        match &self.player {
            Some(player) => player.play().map_err(EditorError::from),
            None => Err(EditorError::Unimplemented(
                "Playback::play: the media engine's player",
            )),
        }
    }

    /// Stops, keeping the position.
    pub fn pause(&self) {
        if let Some(player) = &self.player {
            player.pause();
        }
    }

    /// Stops and rewinds to the start.
    pub fn stop(&self) {
        if let Some(player) = &self.player {
            player.stop();
        }
    }

    /// Moves the playhead.
    pub fn seek(&self, to: Duration) {
        if let Some(player) = &self.player {
            player.seek(to);
        }
    }

    /// Where the playhead is.
    pub fn position(&self) -> Duration {
        match &self.player {
            Some(player) => player.position(),
            None => self.position,
        }
    }

    /// Whether it is playing.
    pub fn is_playing(&self) -> bool {
        match &self.player {
            Some(player) => player.is_playing(),
            None => self.playing,
        }
    }

    /// The frame for the current position, in display orientation.
    pub fn frame(&self) -> Option<Arc<BgraFrame>> {
        self.player.as_ref().and_then(Player::frame)
    }

    /// Increments every time [`Playback::frame`] changes: redraw when it moves.
    pub fn revision(&self) -> u64 {
        self.player.as_ref().map_or(0, Player::frame_revision)
    }

    /// Playback quality counters, monotonic since the player opened.
    pub fn stats(&self) -> PlayerStats {
        self.player
            .as_ref()
            .map_or_else(PlayerStats::default, Player::stats)
    }

    /// The backend decoding video, once there is a player.
    pub fn backend(&self) -> Option<VideoBackend> {
        self.player.as_ref().map(Player::backend)
    }

    /// The options the player was opened with.
    pub fn options(&self) -> PlayerOptions {
        self.options
    }
}
