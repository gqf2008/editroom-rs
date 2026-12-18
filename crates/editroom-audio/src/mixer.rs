//! Multi-track 48 kHz stereo f32 mixer.
//!
//! Inputs are PCM already decoded and resampled elsewhere (`editroom-media`
//! for playback; the media engine's decoder for exports) placed on a
//! timeline as [`MixClip`]s on [`MixTrack`]s. The mixer mirrors the
//! original's `CompositionBuilder` audio mix and `EqualizedMix`:
//!
//! - per-track gain, mute and solo (soloing any track silences the rest);
//! - per-clip gain and fade-in / fade-out with curves (`Clip.fadeGain`);
//! - per-clip EQ over the clip's stretch, gliding between settings
//!   (`EqualizedMix`'s `EqualizerFilter` spans);
//! - ducking under another track (`AudioLevels.activity` → 0.05 s steps,
//!   threshold 0.03, gaps under 0.35 s merged; `duckGain` with a 0.15 s
//!   attack and 0.5 s release down to `duck_db`);
//! - speed: `speed != 1` is resampled by linear interpolation, which
//!   changes pitch with speed ("tape" mode). The original preserves pitch
//!   for retimed clips (`.spectral` / `.timeDomain`); exports using this
//!   mixer are tape-style too (no pitch-preserving retime is applied), and
//!   `editroom-export` states that in its plan notes;
//! - an optional master gain and true-peak limiter (latency compensated).

use crate::eq::{Equalizer, EqualizerFilter};
use crate::fade::{FadeCurve, db_to_linear, fade_gain};
use crate::limiter::limit_aligned;

pub use crate::CHANNELS as MIX_CHANNELS;
pub use crate::SAMPLE_RATE as MIX_RATE;
const RATE: f64 = 48_000.0;
const CHANNELS: usize = 2;
/// Ducking activity step (0.05 s) and clip threshold (0.03) from
/// `AudioLevels.activity`, the merge gap (0.35 s), and attack/release.
pub const DUCK_ACTIVITY_STEP_SECS: f64 = 0.05;
pub const DUCK_ACTIVITY_THRESHOLD: f32 = 0.03;
pub const DUCK_MERGE_GAP_SECS: f64 = 0.35;
pub const DUCK_ATTACK_SECS: f64 = 0.15;
pub const DUCK_RELEASE_SECS: f64 = 0.5;

/// One clip on a mix track: decoded source PCM placed on the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct MixClip {
    /// Timeline seconds where the clip's PCM starts.
    pub start: f64,
    /// Timeline seconds the PCM spans.
    pub duration: f64,
    /// The clip's own timeline start and duration, used to evaluate fades
    /// (equal to `start` / `duration` unless the export range trimmed the
    /// head of the clip).
    pub clip_start: f64,
    pub clip_duration: f64,
    /// Interleaved stereo f32 at 48 kHz, covering the source span
    /// `duration × speed` seconds.
    pub pcm: Vec<f32>,
    pub gain_db: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: FadeCurve,
    pub fade_out_curve: FadeCurve,
    /// Playback speed: 1.0 normal; other values resample by linear
    /// interpolation (pitch shifts with speed).
    pub speed: f64,
    /// The clip's equalizer; off or flat filters are skipped.
    pub eq: Option<Equalizer>,
}

impl MixClip {
    /// A plain clip at `start` for `duration` timeline seconds playing
    /// `pcm` (stereo 48 kHz) at speed 1, unity gain, no fades or EQ.
    pub fn new(start: f64, duration: f64, pcm: Vec<f32>) -> MixClip {
        MixClip {
            start,
            duration,
            clip_start: start,
            clip_duration: duration,
            pcm,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            speed: 1.0,
            eq: None,
        }
    }
}

/// One track in the mix: track-level controls around its clips.
#[derive(Clone, Debug, PartialEq)]
pub struct MixTrack {
    pub gain_db: f64,
    pub muted: bool,
    pub solo: bool,
    /// Index into [`MixTimeline::tracks`] this track ducks under (e.g. 0
    /// for A1), if any.
    pub duck_under: Option<usize>,
    /// How far it ducks under the other track, in dB (original default −12).
    pub duck_db: f64,
    pub clips: Vec<MixClip>,
}

impl Default for MixTrack {
    fn default() -> Self {
        MixTrack {
            gain_db: 0.0,
            muted: false,
            solo: false,
            duck_under: None,
            duck_db: -12.0,
            clips: Vec::new(),
        }
    }
}

/// A whole mix: tracks, master gain and an optional master true-peak
/// limiter ceiling (dBTP).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixTimeline {
    pub tracks: Vec<MixTrack>,
    pub master_gain_db: f64,
    pub limiter_ceiling_db: Option<f64>,
}

/// Mixes the timeline to interleaved stereo f32 at 48 kHz, `total_seconds`
/// long (rounded to the nearest frame).
pub fn mix(timeline: &MixTimeline, total_seconds: f64) -> Vec<f32> {
    let frames = if total_seconds.is_finite() && total_seconds > 0.0 {
        (total_seconds * RATE).round() as usize
    } else {
        0
    };
    mix_frames(timeline, frames)
}

/// Mixes the timeline to exactly `frames` stereo frames.
pub fn mix_frames(timeline: &MixTimeline, frames: usize) -> Vec<f32> {
    let mut master = vec![0.0_f32; frames * CHANNELS];
    if frames == 0 || timeline.tracks.is_empty() {
        return master;
    }
    let any_solo = timeline.tracks.iter().any(|track| track.solo);
    let audible: Vec<bool> = timeline
        .tracks
        .iter()
        .map(|track| !track.muted && (!any_solo || track.solo))
        .collect();
    // Only tracks that contribute sound — audible tracks, and audible
    // tracks another audible track ducks under (their activity must be
    // measured) — get a track buffer allocated.
    let mut needed: Vec<bool> = audible.clone();
    for (index, track) in timeline.tracks.iter().enumerate() {
        if !audible[index] {
            continue;
        }
        if let Some(target) = track.duck_under
            && target < timeline.tracks.len()
            && target != index
            && audible[target]
        {
            needed[target] = true;
        }
    }
    let mut base: Vec<Vec<f32>> = timeline
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            if needed[index] {
                render_clips(&track.clips, frames)
            } else {
                Vec::new()
            }
        })
        .collect();
    // Ducking activity comes from the duck target's own buffer, and only
    // when that target is itself audible (original
    // `CompositionBuilder.swift:276-279`: a muted or unsoloed reference
    // track lets the music back up to full level).
    let mut activity: Vec<Option<Vec<(f64, f64)>>> = vec![None; timeline.tracks.len()];
    for (index, track) in timeline.tracks.iter().enumerate() {
        if !audible[index] {
            continue;
        }
        if let Some(target) = track.duck_under
            && target < timeline.tracks.len()
            && target != index
            && audible[target]
            && activity[target].is_none()
        {
            activity[target] = Some(activity_spans(&base[target]));
        }
    }

    for (index, track) in timeline.tracks.iter().enumerate() {
        if !audible[index] {
            continue;
        }
        // Take the track buffer instead of cloning it: after this track is
        // summed into the master it is dropped, so peak memory is the
        // master plus the needed track buffers (one per audible track or
        // duck target), not twice that.
        let mut buffer = std::mem::take(&mut base[index]);
        if let Some(target) = track.duck_under
            && target < timeline.tracks.len()
            && target != index
            && audible[target]
            && let Some(spans) = activity[target].as_ref()
            && !spans.is_empty()
        {
            let low = db_to_linear(track.duck_db);
            for frame in 0..frames {
                let t = frame as f64 / RATE;
                let g = duck_gain(t, spans, low) as f32;
                if g != 1.0 {
                    buffer[frame * CHANNELS] *= g;
                    buffer[frame * CHANNELS + 1] *= g;
                }
            }
        }
        if track.gain_db != 0.0 {
            let g = db_to_linear(track.gain_db) as f32;
            for v in &mut buffer {
                *v *= g;
            }
        }
        let mut spans: Vec<(f64, f64, Equalizer)> = track
            .clips
            .iter()
            .filter_map(|clip| {
                clip.eq
                    .filter(|eq| eq.active())
                    .map(|eq| (clip.clip_start, clip.clip_start + clip.clip_duration, eq))
            })
            .collect();
        if !spans.is_empty() {
            spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut filter = EqualizerFilter::new(CHANNELS, RATE);
            filter.process_spans(&mut buffer, frames, 0.0, &spans);
        }
        for (dst, src) in master.iter_mut().zip(&buffer) {
            *dst += src;
        }
    }

    if timeline.master_gain_db != 0.0 {
        let g = db_to_linear(timeline.master_gain_db) as f32;
        for v in &mut master {
            *v *= g;
        }
    }
    if let Some(ceiling) = timeline.limiter_ceiling_db {
        master = limit_aligned(ceiling, &master);
    }
    master
}

/// Places every clip on a track into a zeroed buffer (clip gain and fades
/// applied; speed resampled by linear interpolation).
fn render_clips(clips: &[MixClip], frames: usize) -> Vec<f32> {
    let mut buffer = vec![0.0_f32; frames * CHANNELS];
    for clip in clips {
        if clip.duration.is_nan() || clip.duration <= 0.0 || clip.pcm.len() < CHANNELS {
            continue;
        }
        let speed = if clip.speed.is_finite() && clip.speed > 0.0 {
            clip.speed
        } else {
            1.0
        };
        let start_frame = (clip.start * RATE).round() as i64;
        let duration_frames = (clip.duration * RATE).round() as i64;
        if duration_frames <= 0 {
            continue;
        }
        let end_frame = start_frame + duration_frames;
        let first = start_frame.max(0);
        let last = end_frame.min(frames as i64);
        if last <= first {
            continue;
        }
        let source_frames = clip.pcm.len() / CHANNELS;
        let gain = db_to_linear(clip.gain_db);
        for frame in first..last {
            let offset = (frame - start_frame) as f64;
            let source_pos = offset * speed;
            let base = source_pos.floor();
            let frac = source_pos - base;
            let i0 = base as i64;
            let i1 = i0 + 1;
            let sample = |ch: usize| -> f64 {
                let a = if i0 >= 0 && (i0 as usize) < source_frames {
                    f64::from(clip.pcm[i0 as usize * CHANNELS + ch])
                } else {
                    0.0
                };
                let b = if i1 >= 0 && (i1 as usize) < source_frames {
                    f64::from(clip.pcm[i1 as usize * CHANNELS + ch])
                } else {
                    0.0
                };
                a + (b - a) * frac
            };
            let t = clip.start + offset / RATE;
            let fade = fade_gain(
                t,
                clip.clip_start,
                clip.clip_duration,
                clip.fade_in,
                clip.fade_out,
                clip.fade_in_curve,
                clip.fade_out_curve,
            );
            let g = (gain * fade) as f32;
            if g == 0.0 {
                continue;
            }
            let index = frame as usize * CHANNELS;
            buffer[index] += sample(0) as f32 * g;
            buffer[index + 1] += sample(1) as f32 * g;
        }
    }
    buffer
}

/// Stretches where a track has sound, for ducking another track under it:
/// 0.05 s steps over the track's buffer, a step active when its peak
/// exceeds 0.03; gaps shorter than 0.35 s between active stretches are
/// merged (so short pauses between words do not let the music back up).
pub fn activity_spans(buffer: &[f32]) -> Vec<(f64, f64)> {
    let frames = buffer.len() / CHANNELS;
    if frames == 0 {
        return Vec::new();
    }
    let step = (DUCK_ACTIVITY_STEP_SECS * RATE).round() as usize;
    let step = step.max(1);
    let mut spans: Vec<(f64, f64)> = Vec::new();
    let mut open: Option<f64> = None;
    let mut start = 0usize;
    while start < frames {
        let end = (start + step).min(frames);
        let mut peak = 0.0_f32;
        for frame in start..end {
            peak = peak
                .max(buffer[frame * CHANNELS].abs())
                .max(buffer[frame * CHANNELS + 1].abs());
        }
        let active = peak > DUCK_ACTIVITY_THRESHOLD;
        let t0 = start as f64 / RATE;
        if active {
            if open.is_none() {
                open = Some(t0);
            }
        } else if let Some(begin) = open.take() {
            spans.push((begin, t0));
        }
        start = end;
    }
    if let Some(begin) = open {
        spans.push((begin, frames as f64 / RATE));
    }
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in spans {
        if let Some(last) = merged.last_mut()
            && start - last.1 < DUCK_MERGE_GAP_SECS
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged
}

/// The ducking gain at time `t`: down to `low` while there is activity,
/// easing down over 0.15 s before it starts and back up over 0.5 s after it
/// stops (`AudioLevels.duckGain`).
pub fn duck_gain(t: f64, spans: &[(f64, f64)], low: f64) -> f64 {
    let mut g = 1.0_f64;
    for (start, end) in spans {
        if t < start - DUCK_ATTACK_SECS || t > end + DUCK_RELEASE_SECS {
            continue;
        }
        let f = if t < *start {
            (start - t) / DUCK_ATTACK_SECS
        } else if t > *end {
            (t - end) / DUCK_RELEASE_SECS
        } else {
            0.0
        };
        g = g.min(low + (1.0 - low) * f);
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn close(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    /// Stereo constant buffer (DC) of `seconds` at 48 kHz.
    fn constant(seconds: f64, value: f32) -> Vec<f32> {
        let frames = (seconds * RATE) as usize;
        vec![value; frames * 2]
    }

    fn sine_pcm(freq: f64, amplitude: f64, seconds: f64) -> Vec<f32> {
        let frames = (seconds * RATE) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (2.0 * PI * freq * i as f64 / RATE).sin() * amplitude;
            out.push(v as f32);
            out.push(v as f32);
        }
        out
    }

    #[test]
    fn track_and_clip_gain_multiply_and_sum() {
        let mut timeline = MixTimeline::default();
        let mut first = MixTrack::default();
        let mut clip = MixClip::new(0.0, 0.5, constant(0.5, 0.25));
        clip.gain_db = -6.0206; // × 0.5
        first.clips.push(clip);
        timeline.tracks.push(first);
        let mut second = MixTrack {
            gain_db: -6.0206, // × 0.5
            ..MixTrack::default()
        };
        second
            .clips
            .push(MixClip::new(0.0, 1.0, constant(1.0, 0.25)));
        timeline.tracks.push(second);

        let mixed = mix(&timeline, 1.0);
        assert_eq!(mixed.len(), (RATE as usize) * 2);
        // 0.25 × clip 0.5 × track 1 (first) + 0.25 × clip 1 × track 0.5
        // (second) = 0.125 + 0.125 = 0.25. After the first clip ends:
        // only the second remains.
        assert!(close(mixed[1000 * 2], 0.25, 1e-3), "{}", mixed[1000 * 2]);
        let late = (0.75 * RATE) as usize * 2;
        assert!(close(mixed[late], 0.125, 1e-3), "{}", mixed[late]);
        // Mono result of a stereo sum: channels equal here.
        assert_eq!(mixed[1000 * 2], mixed[1000 * 2 + 1]);
        // After the timeline ends all is exact.
        let _ = mixed[RATE as usize * 2 - 1];
    }

    #[test]
    fn mute_and_solo_follow_the_original_rules() {
        let track = |value: f32, muted: bool, solo: bool| MixTrack {
            muted,
            solo,
            clips: vec![MixClip::new(0.0, 1.0, constant(1.0, value))],
            ..MixTrack::default()
        };
        // One muted track contributes nothing.
        let timeline = MixTimeline {
            tracks: vec![track(0.4, true, false), track(0.2, false, false)],
            ..MixTimeline::default()
        };
        assert!(close(mix(&timeline, 1.0)[0], 0.2, 1e-6));
        // With any track soloed, only soloed tracks are heard.
        let timeline = MixTimeline {
            tracks: vec![track(0.4, false, false), track(0.2, false, true)],
            ..MixTimeline::default()
        };
        assert!(close(mix(&timeline, 1.0)[0], 0.2, 1e-6));
        // A soloed track that is also muted stays silent.
        let timeline = MixTimeline {
            tracks: vec![
                track(0.4, false, false),
                track(0.2, true, true),
                track(0.1, false, true),
            ],
            ..MixTimeline::default()
        };
        assert!(close(mix(&timeline, 1.0)[0], 0.1, 1e-6));
    }

    #[test]
    fn fade_curves_shape_the_clip_edges() {
        let curve_at = |curve: FadeCurve, t: f64| -> f32 {
            let mut clip = MixClip::new(0.0, 1.0, constant(1.0, 1.0));
            clip.fade_in = 1.0;
            clip.fade_in_curve = curve;
            let mut timeline = MixTimeline::default();
            let mut track = MixTrack::default();
            track.clips.push(clip);
            timeline.tracks.push(track);
            let mixed = mix(&timeline, 1.0);
            mixed[(t * RATE) as usize * 2]
        };
        assert!(close(curve_at(FadeCurve::Linear, 0.25), 0.25, 1e-3));
        assert!(close(curve_at(FadeCurve::EaseIn, 0.5), 0.125, 2e-3));
        assert!(close(curve_at(FadeCurve::EaseOut, 0.5), 0.875, 2e-3));
        assert!(close(curve_at(FadeCurve::Smooth, 0.5), 0.5, 2e-3));
        assert!(close(
            curve_at(FadeCurve::EqualPower, 0.5),
            std::f32::consts::FRAC_1_SQRT_2,
            2e-3
        ));
        // Fade out on a clip: the end goes to zero.
        let mut clip = MixClip::new(0.0, 1.0, constant(1.0, 1.0));
        clip.fade_out = 0.5;
        clip.fade_out_curve = FadeCurve::Linear;
        let mut timeline = MixTimeline::default();
        let mut track = MixTrack::default();
        track.clips.push(clip);
        timeline.tracks.push(track);
        let mixed = mix(&timeline, 1.0);
        assert!(close(mixed[0], 1.0, 1e-6));
        let at = |t: f64| mixed[(t * RATE) as usize * 2 - 2];
        assert!(
            close(at(0.75), 0.5, 2e-3),
            "halfway through fade-out: {}",
            at(0.75)
        );
        assert!(mixed[RATE as usize * 2 - 1].abs() < 1e-3, "ends silent");
    }

    #[test]
    fn ducking_lowers_the_music_while_a1_speaks() {
        // Track 0 (A1): a 0.5 burst for 0.4 s then silence.
        let mut voice_clip = MixClip::new(0.0, 1.0, constant(1.0, 0.0));
        for frame in 0..(0.4 * RATE) as usize {
            voice_clip.pcm[frame * 2] = 0.5;
            voice_clip.pcm[frame * 2 + 1] = 0.5;
        }
        let mut a1 = MixTrack::default();
        a1.clips.push(voice_clip);
        // Track 1 (A2): constant music, ducked under A1 by −12 dB.
        let mut music = MixTrack {
            duck_under: Some(0),
            duck_db: -12.0,
            ..MixTrack::default()
        };
        music.clips.push(MixClip::new(0.0, 1.5, constant(1.5, 0.5)));
        let timeline = MixTimeline {
            tracks: vec![a1, music],
            ..MixTimeline::default()
        };
        let mixed = mix(&timeline, 1.5);
        // Mid-burst (0.2 s): A1's 0.5 + music at 0.5 × 10^(−12/20) ≈ 0.1256.
        let during = mixed[(0.2 * RATE) as usize * 2];
        let expected = 0.5 + 0.5 * 10.0_f32.powf(-12.0 / 20.0);
        assert!(
            close(during, expected, 2e-3),
            "during {during} vs {expected}"
        );
        // After A1 stops (0.4 s) the music releases over 0.5 s: at 0.65 s
        // (halfway) its gain is low + (1 − low)·0.5 ≈ 0.626.
        let low = 10.0_f64.powf(-12.0 / 20.0);
        let at_release = mixed[(0.65 * RATE) as usize * 2];
        let expected_release = (0.5 * (low + (1.0 - low) * 0.5)) as f32;
        assert!(
            close(at_release, expected_release, 0.02),
            "release {at_release} vs {expected_release}"
        );
        // Well after the release (1.2 s): full level again.
        let after = mixed[(1.2 * RATE) as usize * 2];
        assert!(close(after, 0.5, 1e-3), "after release {after}");
        // Activity spans: one merged span around the burst.
        let spans = activity_spans(&{
            let mut b = vec![0.0_f32; (RATE as usize) * 2];
            for frame in 0..(0.4 * RATE) as usize {
                b[frame * 2] = 0.5;
                b[frame * 2 + 1] = 0.5;
            }
            b
        });
        assert_eq!(spans.len(), 1);
        assert!(spans[0].0.abs() < 1e-6);
        assert!((spans[0].1 - 0.4).abs() < 0.06);
        assert_eq!(duck_gain(10.0, &spans, low), 1.0);
    }

    #[test]
    fn a_muted_or_unsoloed_duck_target_lets_the_music_back_up() {
        // A1 carries the 0.4 s burst, A2 the constant music ducked −12 dB.
        let music = |a1_muted: bool, a1_solo: bool, a2_solo: bool| -> MixTimeline {
            let mut voice = MixClip::new(0.0, 1.0, vec![0.0; 2 * RATE as usize]);
            for frame in 0..(0.4 * RATE) as usize {
                voice.pcm[frame * 2] = 0.5;
                voice.pcm[frame * 2 + 1] = 0.5;
            }
            let a1 = MixTrack {
                muted: a1_muted,
                solo: a1_solo,
                clips: vec![voice],
                ..MixTrack::default()
            };
            let a2 = MixTrack {
                solo: a2_solo,
                duck_under: Some(0),
                duck_db: -12.0,
                clips: vec![MixClip::new(0.0, 1.5, vec![0.5; 3 * RATE as usize])],
                ..MixTrack::default()
            };
            MixTimeline {
                tracks: vec![a1, a2],
                ..MixTimeline::default()
            }
        };
        // A1 muted: the reference track is not audible, so no ducking —
        // the music plays at full level throughout.
        let mixed = mix(&music(true, false, false), 1.5);
        let during = mixed[(0.2 * RATE) as usize * 2];
        assert!(
            close(during, 0.5, 1e-4),
            "muted reference still ducked: {during}"
        );
        // A2 soloed silences A1 (unsoloed = not audible): again no ducking.
        let mixed = mix(&music(false, false, true), 1.5);
        let during = mixed[(0.2 * RATE) as usize * 2];
        assert!(
            close(during, 0.5, 1e-4),
            "unsoloed reference still ducked: {during}"
        );
        // Sanity: with A1 audible the music is ducked as before.
        let mixed = mix(&music(false, false, false), 1.5);
        let during = mixed[(0.2 * RATE) as usize * 2];
        let expected = 0.5 + 0.5 * 10.0_f32.powf(-12.0 / 20.0);
        assert!(close(during, expected, 2e-3), "audible reference: {during}");
    }

    #[test]
    fn clip_eq_runs_over_the_clip_stretch() {
        // 2 s of 1 kHz at −14 dBFS, with a +6 dB bell at 1 kHz: the second
        // second should sit about 6 dB louder than the input.
        let clip = {
            let mut c = MixClip::new(0.0, 2.0, sine_pcm(1000.0, 0.2, 2.0));
            c.eq = Some(Equalizer::new(0.0, 6.0, 0.0, false));
            c
        };
        let mut track = MixTrack::default();
        track.clips.push(clip);
        let timeline = MixTimeline {
            tracks: vec![track],
            ..MixTimeline::default()
        };
        let mixed = mix(&timeline, 2.0);
        let rms = |data: &[f32], from: usize, to: usize| -> f64 {
            let slice = &data[from * 2..to * 2];
            let sum: f64 = slice.iter().map(|v| f64::from(*v) * f64::from(*v)).sum();
            (sum / slice.len() as f64).sqrt()
        };
        let input = sine_pcm(1000.0, 0.2, 2.0);
        let before = rms(&input, RATE as usize, 2 * RATE as usize);
        let after = rms(&mixed, RATE as usize, 2 * RATE as usize);
        let gained_db = 20.0 * (after / before).log10();
        assert!(
            (gained_db - 6.0).abs() < 0.6,
            "EQ in mixer measured {gained_db} dB"
        );
    }

    #[test]
    fn speed_resamples_by_linear_interpolation() {
        // A 440 Hz source clip played at 2×: half as long and 880 Hz.
        let clip = {
            let mut c = MixClip::new(0.0, 0.5, sine_pcm(440.0, 0.5, 1.0));
            c.speed = 2.0;
            c
        };
        let mut track = MixTrack::default();
        track.clips.push(clip);
        let timeline = MixTimeline {
            tracks: vec![track],
            ..MixTimeline::default()
        };
        let mixed = mix(&timeline, 1.0);
        // Count positive-going zero crossings over the first 0.4 s: 880 Hz → 0.4·880 = 352.
        let frames = (0.4 * RATE) as usize;
        let crossings = (1..frames)
            .filter(|f| mixed[(f - 1) * 2] <= 0.0 && mixed[f * 2] > 0.0)
            .count();
        assert!(
            (crossings as i64 - 352).abs() <= 6,
            "crossings {crossings} (expected ~352 for 880 Hz)"
        );
        // After 0.5 s (the clip's timeline duration) it is silent.
        let after = (0.6 * RATE) as usize * 2;
        assert!(mixed[after..].iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn master_limiter_holds_the_ceiling_and_master_gain_scales() {
        let make = |master_gain_db: f64, limiter: Option<f64>| {
            let mut track = MixTrack::default();
            track.clips.push(MixClip::new(0.0, 1.0, constant(1.0, 0.5)));
            let mut second = MixTrack::default();
            second
                .clips
                .push(MixClip::new(0.0, 1.0, constant(1.0, 0.5)));
            MixTimeline {
                tracks: vec![track, second],
                master_gain_db,
                limiter_ceiling_db: limiter,
            }
        };
        // Two 0.5 clips sum to 1.0; −6 dB master gain → 0.5.
        let gained = mix(&make(-6.0206, None), 1.0);
        assert!(close(gained[1000 * 2], 0.5, 1e-3));
        // With a −1 dBTP ceiling the steady output is at the ceiling.
        let ceiling_db = -1.0;
        let ceiling = 10.0_f64.powf(ceiling_db / 20.0) as f32;
        let limited = mix(&make(0.0, Some(ceiling_db)), 1.0);
        let peak = limited.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(
            peak <= ceiling + 1e-4,
            "limited peak {peak} exceeds ceiling {ceiling}"
        );
        assert!(
            (f64::from(peak) - f64::from(ceiling)).abs() < 1e-3,
            "steady limiter output {peak} should sit at the ceiling {ceiling}"
        );
    }

    #[test]
    fn empty_timeline_is_silence_of_the_right_length() {
        let mixed = mix(&MixTimeline::default(), 0.5);
        assert_eq!(mixed.len(), (0.5 * RATE) as usize * 2);
        assert!(mixed.iter().all(|v| *v == 0.0));
        assert!(mix(&MixTimeline::default(), -1.0).is_empty());
        assert!(mix_frames(&MixTimeline::default(), 0).is_empty());
    }
}
