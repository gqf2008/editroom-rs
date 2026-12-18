//! The timeline model the playback engine (step 2) will render from.
//!
//! Declared now so the UI can already build against it; the model itself is
//! plain data. Time is `Duration` on the timeline's own clock; mapping to
//! source time is `source_start + (timeline_time − start) * speed`, which is
//! the player's job.

use std::path::PathBuf;
use std::time::Duration;

/// Which stream kind a clip plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipMedia {
    Video,
    Audio,
}

/// One clip on one track: a slice of a source file placed at `start`.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineClip {
    /// Stable identity for UI selection and player routing.
    pub id: String,
    pub kind: ClipMedia,
    pub path: PathBuf,
    /// Where the clip begins on the timeline.
    pub start: Duration,
    /// How long it plays on the timeline (already includes `speed`).
    pub duration: Duration,
    /// Source time the clip's first frame/sample comes from.
    pub source_start: Duration,
    /// Playback rate: 1.0 normal, 2.0 double, 0.5 half.
    pub speed: f64,
    /// Linear gain applied to the clip's audio (1.0 = unity).
    pub gain: f32,
    /// Whether the clip's audio participates in the mix.
    pub audible: bool,
}

impl Default for TimelineClip {
    fn default() -> Self {
        TimelineClip {
            id: String::new(),
            kind: ClipMedia::Video,
            path: PathBuf::new(),
            start: Duration::ZERO,
            duration: Duration::ZERO,
            source_start: Duration::ZERO,
            speed: 1.0,
            gain: 1.0,
            audible: true,
        }
    }
}

/// A playable project: video clips and audio clips with a common clock.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    /// Frame cadence the player schedules video against.
    pub fps: f64,
    /// Video clips, one track per Vec order for now (step 2 renders them
    /// bottom-up; compositing arrives with the compositor).
    pub video: Vec<TimelineClip>,
    /// Audio clips; the player mixes them additively with `gain`.
    pub audio: Vec<TimelineClip>,
}

impl Timeline {
    /// End of the last clip on any track (`ZERO` for an empty timeline).
    pub fn duration(&self) -> Duration {
        self.video
            .iter()
            .chain(self.audio.iter())
            .map(|clip| clip.start.saturating_add(clip.duration))
            .max()
            .unwrap_or(Duration::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(start: f64, duration: f64) -> TimelineClip {
        TimelineClip {
            start: Duration::from_secs_f64(start),
            duration: Duration::from_secs_f64(duration),
            ..Default::default()
        }
    }

    /// `duration` is the maximum clip end across both tracks.
    #[test]
    fn timeline_duration_is_the_last_clip_end() {
        let mut timeline = Timeline {
            fps: 30.0,
            ..Default::default()
        };
        assert_eq!(timeline.duration(), Duration::ZERO);
        timeline.video.push(clip(0.0, 5.0));
        assert_eq!(timeline.duration(), Duration::from_secs_f64(5.0));
        timeline.audio.push(clip(2.0, 4.0));
        assert_eq!(timeline.duration(), Duration::from_secs_f64(6.0));
        timeline.audio.push(clip(6.0, 1.0));
        assert_eq!(timeline.duration(), Duration::from_secs_f64(7.0));
    }
}
