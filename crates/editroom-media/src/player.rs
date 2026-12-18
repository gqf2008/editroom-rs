//! The playback engine's public shell. The API is final; the engine itself
//! (audio master clock, decode/schedule threads, the VideoToolbox backend)
//! lands in the next step. Until then `open` reports `Unimplemented` and the
//! accessors answer with idle defaults, so the UI can bind to the interface
//! today and get real behavior without changes when the engine arrives.

use std::sync::Arc;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::frame::BgraFrame;
use crate::timeline::Timeline;
use crate::video::VideoBackend;

/// Counters for playback quality. All monotonic since `open`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerStats {
    /// Video frames decoded (any backend).
    pub frames_decoded: u64,
    /// Frames actually shown at their scheduled slot.
    pub frames_shown: u64,
    /// Frames decoded too late for their slot (skipped or shown late).
    pub frames_late: u64,
    /// Times the audio output had nothing to play (mix underran).
    pub audio_underruns: u64,
}

/// Player configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerOptions {
    pub backend: VideoBackend,
    /// Mute the audio output entirely (audible clips are still decoded for
    /// the clock, but nothing reaches the device).
    pub silent: bool,
    /// How far ahead of the audio clock video decoding runs. The default is
    /// provisional until the engine's scheduling is measured.
    pub lead: Duration,
}

impl Default for PlayerOptions {
    fn default() -> Self {
        PlayerOptions {
            backend: VideoBackend::Software,
            silent: false,
            lead: Duration::from_millis(250),
        }
    }
}

/// The playback engine handle: `Send + Sync`, cheap to clone, all methods
/// non-blocking.
#[derive(Clone, Debug)]
pub struct Player {
    inner: Arc<PlayerInner>,
}

/// What the player carries between construction and the step-2 engine.
/// The step-2 threads, clocks and frame slot hang off this same `Arc`.
// `allow(dead_code)`: the engine stub never constructs a player (`open`
// reports `Unimplemented`), yet the field is the anchor the step-2 engine
// attaches to; it is read by `backend()` once a player exists.
#[allow(dead_code)]
#[derive(Debug)]
struct PlayerInner {
    backend: VideoBackend,
}

impl Player {
    /// Builds a player for `timeline`. Reports `Error::Unimplemented` until
    /// the engine lands (step 2).
    pub fn open(_timeline: &Timeline, _options: PlayerOptions) -> Result<Player> {
        Err(Error::Unimplemented(
            "playback engine (audio clock, scheduling, VideoToolbox) lands in step 2",
        ))
    }

    /// Hot-swaps the timeline under a running player. Unimplemented in step 1.
    pub fn set_timeline(&self, _timeline: &Timeline) -> Result<()> {
        Err(Error::Unimplemented("Player::set_timeline lands in step 2"))
    }

    /// Starts playback from the current position. Unimplemented in step 1.
    pub fn play(&self) -> Result<()> {
        Err(Error::Unimplemented("Player::play lands in step 2"))
    }

    /// Halts playback, keeping the position. Idle until step 2.
    pub fn pause(&self) {}

    /// Stops playback and rewinds to the start. Idle until step 2.
    pub fn stop(&self) {}

    /// Moves the playhead. Idle until step 2.
    pub fn seek(&self, _to: Duration) {}

    /// Current playhead position on the timeline. Idle until step 2.
    pub fn position(&self) -> Duration {
        Duration::ZERO
    }

    /// Whether the player is actively playing. Idle until step 2.
    pub fn is_playing(&self) -> bool {
        false
    }

    /// The frame scheduled for the current playhead, in display orientation.
    /// Idle until step 2.
    pub fn frame(&self) -> Option<Arc<BgraFrame>> {
        None
    }

    /// Increments every time `frame` changes; UIs redraw when it moves.
    /// Idle until step 2.
    pub fn frame_revision(&self) -> u64 {
        0
    }

    /// Playback quality counters. Idle until step 2.
    pub fn stats(&self) -> PlayerStats {
        PlayerStats::default()
    }

    /// The backend actually decoding video.
    pub fn backend(&self) -> VideoBackend {
        self.inner.backend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stub reports a precise error and the accessors stay idle, so the
    /// UI can wire up before the engine exists.
    #[test]
    fn open_is_unimplemented_and_accessors_are_idle() {
        let timeline = Timeline::default();
        let error = Player::open(&timeline, PlayerOptions::default()).unwrap_err();
        assert!(matches!(error, Error::Unimplemented(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            "not implemented yet: playback engine (audio clock, scheduling, VideoToolbox) lands in step 2"
        );
    }

    /// `PlayerOptions::default` is software, audible, with a provisional lead.
    #[test]
    fn player_options_defaults() {
        let options = PlayerOptions::default();
        assert_eq!(options.backend, VideoBackend::Software);
        assert!(!options.silent);
        assert_eq!(options.lead, Duration::from_millis(250));
    }
}
