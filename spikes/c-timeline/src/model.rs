//! The synthetic project the canvas draws: 3 video tracks + 3 audio tracks,
//! `clips` clips distributed round-robin (sequential per track, small gaps),
//! a handful of markers and caption blocks. Deterministic: the same
//! `--clips` always produces the same timeline, so runs are comparable.

/// One clip on a track. `track` 0..=2 are video, 3..=5 audio.
#[derive(Clone, Debug)]
pub struct Clip {
    pub id: usize,
    pub track: usize,
    pub start: f64,
    pub duration: f64,
}

impl Clip {
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    pub fn is_audio(&self) -> bool {
        self.track >= VIDEO_TRACKS
    }
}

/// A timeline marker with a short label.
#[derive(Clone, Debug)]
pub struct Marker {
    pub time: f64,
    pub label: String,
}

/// A caption/subtitle block (the caption lane is drawn under the tracks).
#[derive(Clone, Debug)]
pub struct Caption {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

pub const VIDEO_TRACKS: usize = 3;
pub const AUDIO_TRACKS: usize = 3;
pub const TRACKS: usize = VIDEO_TRACKS + AUDIO_TRACKS;

/// The drawn project.
pub struct Timeline {
    pub clips: Vec<Clip>,
    pub markers: Vec<Marker>,
    pub captions: Vec<Caption>,
    /// End of the last clip in seconds.
    pub duration: f64,
}

/// Line of a tiny deterministic generator; explicit so the model does not
/// depend on a random-number crate.
fn next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 16
}

impl Timeline {
    /// Builds the synthetic project with `clip_count` clips.
    pub fn build(clip_count: usize) -> Self {
        let mut state: u64 = 0x51A7_E123_9B4D_70F1;
        let mut cursors = [0.0f64; TRACKS];
        let mut clips = Vec::with_capacity(clip_count);
        for id in 0..clip_count {
            let track = id % TRACKS;
            let duration = 1.5 + (next(&mut state) % 451) as f64 / 100.0; // 1.5..6.0 s
            let gap = (next(&mut state) % 41) as f64 / 100.0; // 0..0.4 s
            let start = cursors[track] + gap;
            clips.push(Clip {
                id,
                track,
                start,
                duration,
            });
            cursors[track] = start + duration;
        }
        let duration = cursors.iter().copied().fold(0.0f64, f64::max).max(1.0);

        let mut markers = Vec::new();
        for index in 0..8 {
            let time = duration * (index as f64 + 0.5) / 8.0;
            markers.push(Marker {
                time,
                label: format!("M{}", index + 1),
            });
        }
        let mut captions = Vec::new();
        for index in 0..16 {
            let start = duration * (index as f64 + 0.15) / 16.0;
            let end = (start + duration / 16.0 * 0.7).min(duration);
            captions.push(Caption {
                start,
                end,
                text: format!("Caption {}", index + 1),
            });
        }

        Self {
            clips,
            markers,
            captions,
            duration,
        }
    }

    /// Clips that intersect `[from, to]` (simple scan; the canvas does the
    /// same and the scan is part of the per-frame cost with 500 clips).
    pub fn visible_clips(&self, from: f64, to: f64) -> impl Iterator<Item = &Clip> {
        self.clips
            .iter()
            .filter(move |clip| clip.end() >= from && clip.start <= to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_hundred_clips_on_six_tracks_are_sequential() {
        let timeline = Timeline::build(500);
        assert_eq!(timeline.clips.len(), 500);
        let mut counts = [0usize; TRACKS];
        let mut last_end = [0.0f64; TRACKS];
        for clip in &timeline.clips {
            assert!(clip.track < TRACKS);
            counts[clip.track] += 1;
            assert!(
                clip.start >= last_end[clip.track],
                "track {} clips overlap",
                clip.track
            );
            last_end[clip.track] = clip.end();
        }
        for count in counts {
            assert!((83..=84).contains(&count), "balanced tracks: {counts:?}");
        }
        assert_eq!(timeline.markers.len(), 8);
        assert_eq!(timeline.captions.len(), 16);
        assert!(timeline.duration > 200.0);
    }

    #[test]
    fn the_model_is_deterministic() {
        let a = Timeline::build(500);
        let b = Timeline::build(500);
        for (left, right) in a.clips.iter().zip(&b.clips) {
            assert_eq!(left.track, right.track);
            assert_eq!(left.start, right.start);
            assert_eq!(left.duration, right.duration);
        }
        assert_eq!(a.duration, b.duration);
    }

    #[test]
    fn visible_clips_skip_the_far_end() {
        let timeline = Timeline::build(500);
        let start_of_timeline = timeline.visible_clips(0.0, 5.0).count();
        let end_of_timeline = timeline
            .visible_clips(timeline.duration - 5.0, timeline.duration)
            .count();
        assert!(start_of_timeline > 0);
        assert!(end_of_timeline > 0);
        assert!(start_of_timeline < timeline.clips.len());
    }
}
