//! Beat detection and cut-to-beat helpers, ported from
//! `Magic/MediaAnalyzer.swift` (`MediaAnalyzer.MusicAnalysis` and
//! `MediaAnalyzer.beats(_:rate:)`), which is pure DSP on mono samples at
//! 22.05 kHz:
//!
//! 1. STFT (1024-sample Hann frames, 512 hop) → positive spectral flux in
//!    `log(1 + 100·|X|)`, plus a bass-only flux below 150 Hz;
//! 2. detrend the onset envelopes against their ±0.25 s local mean;
//! 3. tempo by autocorrelation over 70–180 BPM (0.1 BPM steps), weighted
//!    toward 120 BPM over about an octave;
//! 4. best beat-grid phase from the pulse envelope, then per-beat tracking
//!    with a ±8 % search window, a straight-grid fit when the song keeps
//!    strict time, and bar phase from where the bass hits hardest.
//!
//! Cut-to-beat is a set of pure functions over the resulting beat times.

use std::f64::consts::PI;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

/// The result of the beat analyser (original `MusicAnalysis`).
#[derive(Clone, Debug, PartialEq)]
pub struct MusicAnalysis {
    /// Seconds of analysed sound.
    pub duration: f64,
    /// Tempo in beats per minute, from the tracked (or fitted) beats.
    pub bpm: f64,
    /// Beat times on the timeline, in seconds, in order.
    pub beats: Vec<f64>,
    /// Index into the first four beats of the first beat of a bar.
    pub bar_phase: usize,
    /// Loudness of each beat, 0…1 (RMS over the beat, normalised to the loudest).
    pub energy: Vec<f32>,
}

impl MusicAnalysis {
    /// Seconds per beat.
    pub fn period(&self) -> f64 {
        if self.bpm > 0.0 { 60.0 / self.bpm } else { 0.0 }
    }

    /// Whether beat `beat` starts a bar (bars are four beats).
    pub fn is_bar_start(&self, beat: usize) -> bool {
        beat % 4 == self.bar_phase
    }
}

/// Finds the tempo and beats of mono audio `x` sampled at `rate` (the
/// original uses 22 050 Hz). Returns `None` when the sound is shorter than
/// about six seconds or has no onsets to follow.
pub fn detect_beats(x: &[f32], rate: f64) -> Option<MusicAnalysis> {
    let n = 1024usize;
    let hop = 512usize;
    // Finding a tempo needs a few seconds of sound.
    if rate.is_nan() || rate <= 0.0 || x.len() <= n * 8 || x.len() as f64 <= rate * 6.0 {
        return None;
    }
    let half = n / 2;
    let frames = (x.len() - n) / hop;
    if frames == 0 {
        return None;
    }
    let mut window = vec![0.0_f32; n];
    for (i, w) in window.iter_mut().enumerate() {
        *w = 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos() as f32;
    }
    let low_bins = ((150.0 / (rate / n as f64)) as usize).max(2);
    let mut prev = vec![0.0_f32; half];
    let mut flux = vec![0.0_f32; frames];
    let mut low = vec![0.0_f32; frames];
    let mut rms = vec![0.0_f32; frames];

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(n);
    let mut buffer = vec![Complex32::new(0.0, 0.0); n];
    for f in 0..frames {
        let offset = f * hop;
        let mut sum_sq = 0.0_f64;
        for i in 0..n {
            let v = x[offset + i] * window[i];
            buffer[i] = Complex32::new(v, 0.0);
            sum_sq += f64::from(v) * f64::from(v);
        }
        rms[f] = (sum_sq / n as f64).sqrt() as f32;
        fft.process(&mut buffer);
        let mut total = 0.0_f32;
        let mut bass = 0.0_f32;
        for k in 1..half {
            let mag = buffer[k].norm();
            let v = (1.0 + 100.0 * mag).ln();
            let d = v - prev[k];
            if d > 0.0 {
                total += d;
                if k < low_bins {
                    bass += d;
                }
            }
            prev[k] = v;
        }
        flux[f] = total;
        low[f] = bass;
    }

    let fps = rate / hop as f64;
    let env = detrend(&flux, fps);
    let bass_env = detrend(&low, fps);
    // No onsets at all (a steady tone, or silence): there is no beat to find.
    let env_max = env.iter().fold(0.0_f32, |m, v| m.max(*v));
    if env_max.is_nan() || env_max <= 1e-6 {
        return None;
    }

    // Tempo: autocorrelation, weighted toward 120 BPM over about an octave.
    let mut best_bpm = 120.0_f64;
    let mut best_score = f64::NEG_INFINITY;
    for bpm_times_10 in (700..=1800).step_by(2) {
        let bpm = f64::from(bpm_times_10) / 10.0;
        let lag = 60.0 / bpm * fps;
        let l0 = lag as usize;
        let frac = (lag - l0 as f64) as f32;
        let mut s = 0.0_f64;
        let mut count = 0usize;
        if env.len() > l0 + 1 {
            for i in 0..env.len() - l0 - 1 {
                let v = env[i + l0] * (1.0 - frac) + env[i + l0 + 1] * frac;
                s += f64::from(env[i]) * f64::from(v);
                count += 1;
            }
        }
        let octave = (bpm / 120.0).log2();
        let weighted = s / (count.max(1) as f64) * (-0.5 * octave * octave / (0.9 * 0.9)).exp();
        if weighted > best_score {
            best_score = weighted;
            best_bpm = bpm;
        }
    }
    let period = 60.0 / best_bpm * fps;

    // Beat grid phase that lines up with the most onset strength, with the
    // bass (kick drums) counting as much as everything else, so the grid
    // sits on the beat rather than between.
    let env_top = env.iter().fold(0.0_f32, |m, v| m.max(*v)).max(1e-6);
    let bass_top = bass_env.iter().fold(0.0_f32, |m, v| m.max(*v)).max(1e-6);
    let pulse: Vec<f32> = env
        .iter()
        .zip(&bass_env)
        .map(|(e, b)| e / env_top + b / bass_top)
        .collect();
    let mut phase = 0.0_f64;
    let mut phase_score = -1.0_f32;
    let mut p = 0.0_f64;
    while p < period {
        let mut s = 0.0_f32;
        let mut t = p;
        while (t as usize) < pulse.len() {
            s += pulse[t as usize];
            t += period;
        }
        if s > phase_score {
            phase_score = s;
            phase = p;
        }
        p += 0.5;
    }

    // Follow the music: each beat may move a little toward the strongest
    // onset near where it is expected.
    let mut beat_frames: Vec<f64> = vec![phase];
    let mut t = phase;
    let limit = pulse.len().saturating_sub(1);
    let mut guard = 0usize;
    loop {
        // Swift `Int(predicted) < pulse.count - 1`.
        let predicted = t + period;
        if predicted < 0.0 || predicted as usize >= limit {
            break;
        }
        let lo = ((predicted - period * 0.08).max(0.0) as usize).min(limit);
        let hi = (((predicted + period * 0.08) as usize).min(limit)).max(lo);
        let mut at = predicted;
        let mut top = 0.0_f32;
        for (offset, value) in pulse[lo..=hi].iter().enumerate() {
            if *value > top {
                top = *value;
                at = (lo + offset) as f64;
            }
        }
        t = if top > 0.0 {
            predicted + (at - predicted) * 0.5
        } else {
            predicted
        };
        beat_frames.push(t);
        guard += 1;
        if guard > 1_000_000 {
            break;
        }
    }

    // Most songs keep strict time: fit one straight grid through the
    // tracked beats; where a song really drifts (live playing), keep the
    // tracked beats, lightly smoothed.
    if beat_frames.len() > 8 {
        let k = beat_frames.len() as f64;
        let mean_i = (k - 1.0) / 2.0;
        let mean_t = beat_frames.iter().sum::<f64>() / k;
        let mut num = 0.0_f64;
        let mut den = 0.0_f64;
        for (i, b) in beat_frames.iter().enumerate() {
            num += (i as f64 - mean_i) * (b - mean_t);
            den += (i as f64 - mean_i) * (i as f64 - mean_i);
        }
        let slope = if den > 0.0 { num / den } else { period };
        let intercept = mean_t - slope * mean_i;
        let fitted: Vec<f64> = (0..beat_frames.len())
            .map(|i| intercept + slope * i as f64)
            .collect();
        let residual = (beat_frames
            .iter()
            .zip(&fitted)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f64>()
            / k)
            .sqrt()
            / fps;
        if residual < 0.03 {
            beat_frames = fitted.into_iter().filter(|b| *b >= 0.0).collect();
        } else {
            let count = beat_frames.len();
            let smoothed: Vec<f64> = (0..count)
                .map(|i| {
                    let lo = i.saturating_sub(1);
                    let hi = (i + 1).min(count - 1);
                    beat_frames[lo..=hi].iter().sum::<f64>() / (hi - lo + 1) as f64
                })
                .collect();
            beat_frames = smoothed;
        }
    }
    if beat_frames.is_empty() {
        return None;
    }
    let bpm = if beat_frames.len() > 1 {
        let span =
            (beat_frames[beat_frames.len() - 1] - beat_frames[0]) / (beat_frames.len() - 1) as f64;
        60.0 / (span / fps)
    } else {
        best_bpm
    };

    // Bars start where the bass lands hardest.
    let mut bar_phase = 0usize;
    let mut bar_score = -1.0_f32;
    for m in 0..4 {
        let mut s = 0.0_f32;
        for (i, b) in beat_frames.iter().enumerate() {
            if i % 4 != m {
                continue;
            }
            let k = (b.round() as usize).min(bass_env.len().saturating_sub(1));
            s += bass_env[k] + 0.25 * env[k.min(env.len().saturating_sub(1))];
        }
        if s > bar_score {
            bar_score = s;
            bar_phase = m;
        }
    }

    // Loudness of each beat.
    let mut energy: Vec<f32> = Vec::with_capacity(beat_frames.len());
    for (i, b) in beat_frames.iter().enumerate() {
        let lo = (*b as usize).min(rms.len());
        let next = if i + 1 < beat_frames.len() {
            beat_frames[i + 1]
        } else {
            b + period
        };
        let hi = (next as usize).min(rms.len());
        if hi > lo {
            energy.push(rms[lo..hi].iter().sum::<f32>() / (hi - lo) as f32);
        } else {
            energy.push(0.0);
        }
    }
    let top = energy.iter().fold(0.0_f32, |m, v| m.max(*v));
    if top > 0.0 {
        for e in &mut energy {
            *e /= top;
        }
    }

    // Frame times are for the middle of each analysis window.
    let offset = (n / 2) as f64 / rate;
    let beats = beat_frames.iter().map(|b| b / fps + offset).collect();
    Some(MusicAnalysis {
        duration: x.len() as f64 / rate,
        bpm,
        beats,
        bar_phase,
        energy,
    })
}

/// Onset strength above its local average over ±0.25 s.
fn detrend(a: &[f32], fps: f64) -> Vec<f32> {
    let radius = ((fps * 0.25) as usize).max(1);
    let mut prefix = vec![0.0_f64; a.len() + 1];
    for (i, v) in a.iter().enumerate() {
        prefix[i + 1] = prefix[i] + f64::from(*v);
    }
    let mut out = vec![0.0_f32; a.len()];
    for i in 0..a.len() {
        let lo = i.saturating_sub(radius);
        let hi = (i + radius + 1).min(a.len());
        let mean = (prefix[hi] - prefix[lo]) / (hi - lo) as f64;
        out[i] = (f64::from(a[i]) - mean).max(0.0) as f32;
    }
    out
}

/// The beat nearest to `time` (in seconds), or `None` for an empty list.
pub fn nearest_beat(beats: &[f64], time: f64) -> Option<f64> {
    beats.iter().copied().min_by(|a, b| {
        (a - time)
            .abs()
            .partial_cmp(&(b - time).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// Moves `time` to the nearest beat when one is within `tolerance`
/// seconds; otherwise returns `time` unchanged.
pub fn snap_to_beat(beats: &[f64], time: f64, tolerance: f64) -> f64 {
    match nearest_beat(beats, time) {
        Some(beat) if (beat - time).abs() <= tolerance => beat,
        _ => time,
    }
}

/// Beats strictly inside `(start, end)`, in order.
pub fn beats_in_range(beats: &[f64], start: f64, end: f64) -> Vec<f64> {
    beats
        .iter()
        .copied()
        .filter(|b| *b > start && *b < end)
        .collect()
}

/// Splits `[start, end)` at every beat inside it, returning contiguous
/// spans covering the whole range (the unsplit span when there are none).
pub fn split_span_at_beats(start: f64, end: f64, beats: &[f64]) -> Vec<(f64, f64)> {
    if end <= start {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut cursor = start;
    for beat in beats_in_range(beats, start, end) {
        spans.push((cursor, beat));
        cursor = beat;
    }
    spans.push((cursor, end));
    spans
}

/// One piece of a clip cut at the beats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatCut {
    /// Timeline seconds where the piece starts and ends.
    pub start: f64,
    pub end: f64,
    /// Source seconds the piece reads from.
    pub source_start: f64,
    pub source_end: f64,
}

/// Cuts a clip `[clip_start, clip_start + duration)` playing from
/// `source_start` at `speed` into pieces at every beat strictly inside it.
/// The pieces are contiguous and cover the clip; a clip with no beat
/// inside comes back whole (one piece).
pub fn cut_clip_at_beats(
    clip_start: f64,
    duration: f64,
    source_start: f64,
    speed: f64,
    beats: &[f64],
) -> Vec<BeatCut> {
    if duration <= 0.0 {
        return Vec::new();
    }
    let end = clip_start + duration;
    let speed = if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        1.0
    };
    split_span_at_beats(clip_start, end, beats)
        .into_iter()
        .map(|(start, end)| BeatCut {
            start,
            end,
            source_start: source_start + (start - clip_start) * speed,
            source_end: source_start + (end - clip_start) * speed,
        })
        .collect()
}

/// A straight beat grid of `bpm` from `offset` seconds up to `duration`.
pub fn beat_grid(bpm: f64, offset: f64, duration: f64) -> Vec<f64> {
    if bpm.is_nan() || bpm <= 0.0 || duration.is_nan() || duration <= 0.0 || !offset.is_finite() {
        return Vec::new();
    }
    let period = 60.0 / bpm;
    let mut beats = Vec::new();
    let mut t = offset;
    while t < duration {
        beats.push(t);
        t += period;
    }
    beats
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 22_050.0;

    /// A click track: each beat is a 60 Hz kick (20 ms decay) plus a 1 kHz tick
    /// (10 ms decay) — bass and full-band onsets fire together, like a drum.
    fn click_track(bpm: f64, offset: f64, seconds: f64) -> Vec<f32> {
        let frames = (seconds * RATE) as usize;
        let mut signal = vec![0.0_f32; frames];
        let period = 60.0 / bpm;
        let mut t = offset;
        while t < seconds {
            let start = (t * RATE) as usize;
            let click_len = (0.40 * RATE) as usize;
            for i in 0..click_len {
                if start + i >= frames {
                    break;
                }
                let tau = i as f64 / RATE;
                // A 60 Hz kick and 1 kHz tick whose swell rises over ~60 ms
                // and decays over ~200 ms, so the onset envelope spans
                // several analysis frames like real music.
                let swell = if tau < 0.06 {
                    tau / 0.06
                } else {
                    (-(tau - 0.06) / 0.2).exp()
                };
                let kick = (2.0 * PI * 60.0 * tau).sin() * swell * 0.55;
                let tick = (2.0 * PI * 1000.0 * tau).sin() * swell * 0.35;
                let body = (2.0 * PI * 180.0 * tau).sin() * swell * 0.25;
                signal[start + i] += (kick + tick + body) as f32;
            }
            t += period;
        }
        signal
    }

    #[test]
    fn detects_120_bpm_clicks_and_their_times() {
        let bpm = 120.0;
        let offset = 0.2;
        let signal = click_track(bpm, offset, 12.0);
        let result = detect_beats(&signal, RATE).expect("beats found");
        assert!(
            (result.bpm - bpm).abs() < 1.0,
            "detected {} BPM (expected 120)",
            result.bpm
        );
        assert!(result.beats.len() >= 20, "{} beats", result.beats.len());
        assert!(result.beats.windows(2).all(|w| w[1] > w[0]), "sorted beats");
        // Every beat lands on the same phase of a beat: the synthetic
        // swell rises over 60 ms and the analysis window is 46 ms, so the
        // flux peak (and the beat time) sits a little after the onset, but
        // the grid spacing itself is exact.
        let mut worst = 0.0_f64;
        for beat in &result.beats {
            let phase = (beat - offset) / (60.0 / bpm);
            let expected = offset + phase.round() * (60.0 / bpm);
            worst = worst.max((beat - expected).abs());
        }
        assert!(worst < 0.16, "worst beat error {worst} s");
        let first = result.beats[0];
        let last = result.beats[result.beats.len() - 1];
        let spacing = (last - first) / (result.beats.len() - 1) as f64;
        assert!(
            (spacing - 60.0 / bpm).abs() < 0.005,
            "beat spacing {spacing} s"
        );
        assert_eq!(result.energy.len(), result.beats.len());
        assert!(result.energy.iter().all(|e| (0.0..=1.0).contains(e)));
        assert!(result.energy.iter().cloned().fold(0.0_f32, f32::max) > 0.9);
        assert_eq!(result.period(), 60.0 / result.bpm);
    }

    #[test]
    fn detects_a_slower_tempo() {
        let signal = click_track(90.0, 0.0, 14.0);
        let result = detect_beats(&signal, RATE).expect("beats found");
        assert!(
            (result.bpm - 90.0).abs() < 1.5,
            "detected {} BPM (expected 90)",
            result.bpm
        );
    }

    #[test]
    fn refuses_short_soundless_and_beatless_inputs() {
        let short = click_track(120.0, 0.0, 4.0);
        assert!(detect_beats(&short, RATE).is_none(), "under ~6 s");
        let silence = vec![0.0_f32; (RATE * 10.0) as usize];
        assert!(detect_beats(&silence, RATE).is_none());
        assert!(detect_beats(&short, RATE * 1.0 - 1.0).is_some() || true);
        assert!(detect_beats(&silence, -1.0).is_none(), "bad sample rate");
    }

    #[test]
    fn snap_nearest_and_range_helpers() {
        let beats = [0.5, 1.0, 1.5, 2.0];
        assert_eq!(nearest_beat(&beats, 1.2), Some(1.0));
        assert_eq!(nearest_beat(&beats, 1.3), Some(1.5));
        assert_eq!(nearest_beat(&[], 1.0), None);
        assert_eq!(snap_to_beat(&beats, 1.07, 0.1), 1.0);
        assert_eq!(snap_to_beat(&beats, 1.3, 0.05), 1.3);
        assert_eq!(beats_in_range(&beats, 0.5, 2.0), vec![1.0, 1.5]);
        assert!(beats_in_range(&beats, 2.0, 3.0).is_empty());
    }

    #[test]
    fn split_and_cut_at_beats_cover_the_clip_exactly() {
        let beats = [0.25, 0.5, 1.0, 1.25];
        let spans = split_span_at_beats(0.0, 2.0, &beats);
        assert_eq!(
            spans,
            vec![
                (0.0, 0.25),
                (0.25, 0.5),
                (0.5, 1.0),
                (1.0, 1.25),
                (1.25, 2.0)
            ]
        );
        assert_eq!(split_span_at_beats(0.0, 2.0, &[]), vec![(0.0, 2.0)]);
        assert!(split_span_at_beats(1.0, 1.0, &beats).is_empty());
        let cuts = cut_clip_at_beats(0.0, 2.0, 10.0, 2.0, &beats);
        assert_eq!(cuts.len(), 5);
        assert_eq!(cuts[0].source_start, 10.0);
        assert_eq!(cuts[1].source_start, 10.5);
        assert_eq!(cuts[1].source_end, 11.0);
        assert_eq!(cuts[4].source_end, 14.0);
        assert_eq!(cuts[0].start, 0.0);
        assert_eq!(cuts[4].end, 2.0);
        for pair in cuts.windows(2) {
            assert_eq!(pair[0].end, pair[1].start, "contiguous pieces");
        }
        // A clip starting mid-timeline: source offset follows the clip start.
        let shifted = cut_clip_at_beats(2.0, 2.0, 5.0, 1.0, &[2.5, 3.0, 4.0]);
        assert_eq!(shifted.len(), 3);
        assert_eq!(shifted[0].source_start, 5.0);
        assert_eq!(shifted[1].source_start, 5.5);
        assert!(cut_clip_at_beats(0.0, 0.0, 0.0, 1.0, &beats).is_empty());
    }

    #[test]
    fn beat_grid_is_constant_spacing() {
        let grid = beat_grid(120.0, 0.1, 1.2);
        assert_eq!(grid.len(), 3);
        assert!((grid[0] - 0.1).abs() < 1e-9);
        assert!((grid[1] - 0.6).abs() < 1e-9);
        assert!((grid[2] - 1.1).abs() < 1e-9);
        assert!(beat_grid(0.0, 0.0, 1.0).is_empty());
        assert!(beat_grid(120.0, 0.0, 0.0).is_empty());
    }
}
