//! The audio mixer: a pure function from the timeline plus a per-clip
//! sample source to interleaved f32. The render thread feeds it decoded
//! clip audio; the tests feed synthetic signals, so both share one code
//! path.

use std::time::Duration;

use crate::timeline::{Timeline, TimelineClip};

/// Mixes the output window `[start, start + frames / rate)` of the
/// timeline's audible audio clips (linear `gain`, sample-exact entry and
/// exit) into interleaved f32 with `channels` channels.
///
/// `read_clip` supplies one clip's decoded source audio for the source
/// window `(source_from, source_to)` as interleaved f32 at exactly
/// `rate`/`channels` — missing audio is silence. Clips with
/// `speed != 1` are not played in this step: their ids are collected in
/// the returned list and they contribute silence.
///
/// Output length is exactly `frames * channels`; overlapping clips sum.
pub(crate) fn mix_segment(
    timeline: &Timeline,
    start: Duration,
    frames: usize,
    rate: u32,
    channels: usize,
    mut read_clip: impl FnMut(&TimelineClip, Duration, Duration) -> Vec<f32>,
) -> (Vec<f32>, Vec<String>) {
    let mut out = vec![0.0_f32; frames * channels];
    let mut unsupported = Vec::new();

    for clip in &timeline.audio {
        if clip.speed != 1.0 {
            unsupported.push(clip.id.clone());
            continue;
        }
        if !clip.audible || clip.duration.is_zero() {
            continue;
        }
        let clip_end = clip.start.saturating_add(clip.duration);
        // Overlap of the clip with the output window, in absolute time
        // first (integer microseconds: sample-exact entry and exit
        // without float drift), then mapped into window frames and
        // source time relative to the clip's own start.
        let window_end = start.saturating_add(frames_duration(frames, rate));
        let overlap_start_abs = clip.start.max(start);
        let overlap_end_abs = clip_end.min(window_end);
        if overlap_start_abs >= overlap_end_abs {
            continue;
        }
        let overlap_start_frame = frames_between(start, overlap_start_abs, rate).max(0) as usize;
        let source_from = clip
            .source_start
            .saturating_add(overlap_start_abs.saturating_sub(clip.start));
        let source_to = clip
            .source_start
            .saturating_add(overlap_end_abs.saturating_sub(clip.start));
        let samples = read_clip(clip, source_from, source_to);
        let overlap_end_frame = frames_between(start, overlap_end_abs, rate).max(0) as usize;
        let mut offset = overlap_start_frame * channels;
        let mut read = 0usize;
        while offset < overlap_end_frame * channels {
            let take = (samples.len() - read).min(overlap_end_frame * channels - offset);
            if take == 0 {
                break; // reader came up short; the rest stays silence
            }
            for i in 0..take {
                out[offset + i] += samples[read + i] * clip.gain;
            }
            offset += take;
            read += take;
        }
    }
    (out, unsupported)
}

/// Signed whole frames from `from` to `to` at `rate` (rounded to nearest).
pub(crate) fn frames_between(from: Duration, to: Duration, rate: u32) -> i128 {
    let from_us = i128::from(u64::try_from(from.as_micros()).unwrap_or(u64::MAX));
    let to_us = i128::from(u64::try_from(to.as_micros()).unwrap_or(u64::MAX));
    let diff_us = to_us - from_us;
    let rate = i128::from(rate);
    (diff_us * rate + 500_000 * diff_us.signum()) / 1_000_000
}

fn frames_duration(frames: usize, rate: u32) -> Duration {
    let micros = frames as u64 * 1_000_000 / u64::from(rate.max(1));
    Duration::from_micros(micros)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::ClipMedia;
    use std::path::PathBuf;

    fn audio_clip(id: &str, start: f64, duration: f64, gain: f32, audible: bool) -> TimelineClip {
        TimelineClip {
            id: id.to_owned(),
            kind: ClipMedia::Audio,
            path: PathBuf::from(id),
            start: Duration::from_secs_f64(start),
            duration: Duration::from_secs_f64(duration),
            source_start: Duration::ZERO,
            speed: 1.0,
            gain,
            audible,
        }
    }

    /// Reads a synthesized clip: a single impulse at source time
    /// `pulse_at` (one frame of amplitude `level` on both channels).
    fn impulse_reader(
        pulse_at: f64,
        rate: u32,
        channels: usize,
        level: f32,
    ) -> impl FnMut(&TimelineClip, Duration, Duration) -> Vec<f32> {
        move |_clip, from, to| {
            let frames = frames_between(from, to, rate) as usize;
            let mut out = vec![0.0_f32; frames * channels];
            let pulse_frame = frames_between(from, Duration::from_secs_f64(pulse_at), rate);
            if pulse_frame >= 0 {
                let index = pulse_frame as usize;
                if index < frames {
                    for ch in 0..channels {
                        out[index * channels + ch] = level;
                    }
                }
            }
            out
        }
    }

    /// A clip's entry into the window is sample-exact: one impulse inside
    /// the window lands at precisely the mapped output frame, scaled by
    /// the clip's gain.
    #[test]
    fn impulse_lands_at_the_sample_exact_position() {
        let rate = 48_000_u32;
        let channels = 2;
        let mut timeline = Timeline {
            fps: 30.0,
            ..Default::default()
        };
        // Clip starts at 10 ms (480 frames) and carries an impulse at its
        // own 5 ms (another 240 frames): output position 720.
        timeline.audio.push(audio_clip("a", 0.010, 1.0, 0.5, true));
        let (mixed, unsupported) = mix_segment(
            &timeline,
            Duration::ZERO,
            rate as usize,
            rate,
            channels,
            impulse_reader(0.005, rate, channels, 0.8),
        );
        assert!(unsupported.is_empty());
        assert_eq!(mixed.len(), rate as usize * channels);
        let expect = (0.010 + 0.005) * rate as f64; // frame 720
        for frame in 0..rate as usize {
            let level = mixed[frame * channels];
            let right = mixed[frame * channels + 1];
            if (frame as f64 - expect).abs() < 0.5 {
                assert_eq!(level, 0.8 * 0.5, "impulse frame {frame}");
                assert_eq!(right, 0.8 * 0.5);
            } else {
                assert_eq!(level, 0.0, "frame {frame} should be silent");
            }
        }
    }

    /// Two overlapping clips with different gains sum; a muted clip
    /// (audible == false) contributes nothing.
    #[test]
    fn overlapping_clips_sum_with_gains_and_mute() {
        let rate = 44_100_u32;
        let channels = 2;
        let mut timeline = Timeline {
            fps: 30.0,
            ..Default::default()
        };
        timeline.audio.push(audio_clip("loud", 0.0, 1.0, 0.6, true));
        timeline.audio.push(audio_clip("soft", 0.0, 1.0, 0.3, true));
        timeline
            .audio
            .push(audio_clip("muted", 0.0, 1.0, 0.9, false));

        let read = |clip: &TimelineClip, from: Duration, to: Duration| {
            let frames = frames_between(from, to, rate) as usize;
            let level = match clip.id.as_str() {
                "loud" => 1.0,
                "soft" => 1.0,
                "muted" => 1.0,
                _ => 0.0,
            };
            vec![level; frames * channels]
        };
        let (mixed, unsupported) = mix_segment(
            &timeline,
            Duration::ZERO,
            rate as usize,
            rate,
            channels,
            read,
        );
        assert!(unsupported.is_empty());
        // 0.6 * 1 + 0.3 * 1 = 0.9; the muted clip would have added 0.9.
        assert!((mixed[0] - 0.9).abs() < 1e-6, "{}", mixed[0]);
        assert!((mixed[mixed.len() - 1] - 0.9).abs() < 1e-6);
    }

    /// Two overlapping clips summing at their overlap is the crossfade the
    /// timeline model can express; entry and exit of each clip is exact.
    #[test]
    fn overlap_sums_like_a_crossfade_with_exact_edges() {
        let rate = 48_000_u32;
        let channels = 1;
        let mut timeline = Timeline {
            fps: 30.0,
            ..Default::default()
        };
        timeline
            .audio
            .push(audio_clip("first", 0.0, 0.5, 1.0, true));
        timeline
            .audio
            .push(audio_clip("second", 0.25, 0.5, 1.0, true));

        let read = |_clip: &TimelineClip, from: Duration, to: Duration| {
            let frames = frames_between(from, to, rate) as usize;
            vec![1.0_f32; frames * channels]
        };
        let (mixed, _) = mix_segment(
            &timeline,
            Duration::ZERO,
            rate as usize,
            rate,
            channels,
            read,
        );
        let before = (0.25 * rate as f64) as usize;
        assert_eq!(mixed[before - 10], 1.0, "only the first clip plays");
        let in_overlap = (0.30 * rate as f64) as usize;
        assert_eq!(mixed[in_overlap], 2.0, "overlap sums both clips");
        let after = (0.60 * rate as f64) as usize;
        assert_eq!(mixed[after], 1.0, "only the second clip plays");
        // Sample-exact edges: the frame just before the second clip's
        // start is untouched by it.
        let edge = (0.25 * rate as f64) as usize;
        assert_eq!(mixed[edge - 1], 1.0);
        assert_eq!(mixed[edge], 2.0);
    }

    /// `speed != 1` clips do not play and are reported as unsupported.
    #[test]
    fn off_speed_clips_are_silent_and_reported() {
        let rate = 48_000_u32;
        let mut timeline = Timeline {
            fps: 30.0,
            ..Default::default()
        };
        let mut clip = audio_clip("fast", 0.0, 1.0, 1.0, true);
        clip.speed = 2.0;
        timeline.audio.push(clip);
        timeline
            .audio
            .push(audio_clip("normal", 0.0, 1.0, 0.25, true));

        let read = |_clip: &TimelineClip, from: Duration, to: Duration| {
            let frames = frames_between(from, to, rate) as usize;
            vec![0.5_f32; frames]
        };
        let (mixed, unsupported) = mix_segment(&timeline, Duration::ZERO, 1000, rate, 1, read);
        assert_eq!(unsupported, vec!["fast".to_owned()]);
        // Only the normal clip's 0.25 gain is audible.
        assert_eq!(mixed[0], 0.25 * 0.5);
    }

    /// A window that starts before the clip or reaches past its end
    /// contributes exactly the overlapping frames.
    #[test]
    fn windows_clamp_to_the_clip_span() {
        let rate = 48_000_u32;
        let channels = 2;
        let mut timeline = Timeline {
            fps: 30.0,
            ..Default::default()
        };
        // Clip spans [0.10, 0.20] of the source, placed at 0.05.
        timeline.audio.push(audio_clip("a", 0.05, 0.10, 1.0, true));
        let read = |_clip: &TimelineClip, from: Duration, to: Duration| {
            let frames = frames_between(from, to, rate) as usize;
            assert_eq!(
                frames,
                ((to - from).as_secs_f64() * f64::from(rate)) as usize
            );
            vec![1.0_f32; frames * channels]
        };
        let (mixed, _) = mix_segment(
            &timeline,
            Duration::ZERO,
            rate as usize,
            rate,
            channels,
            read,
        );
        let start_frame = (0.05 * rate as f64) as usize;
        let end_frame = (0.15 * rate as f64) as usize;
        assert_eq!(mixed[(start_frame - 1) * channels], 0.0);
        assert_eq!(mixed[start_frame * channels], 1.0);
        assert_eq!(mixed[(end_frame - 1) * channels], 1.0);
        assert_eq!(mixed[end_frame * channels], 0.0);
    }
}
