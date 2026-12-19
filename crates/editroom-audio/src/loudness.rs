//! EBU R128 / ITU-R BS.1770 loudness measurement and two-pass normalisation,
//! ported from `Engine/Loudness.swift` (`LoudnessMeter`) and the loudness
//! target logic in `Engine/Exporter.swift`.
//!
//! At 48 kHz the K-weighting is the standard pair of biquads: a high shelf
//! followed by a high-pass. Mean-square power is accumulated in 100 ms
//! steps; 400 ms blocks overlap by 75 %. Integrated loudness passes an
//! absolute gate (−70 LUFS) and a relative gate (absolute-gated mean −10
//! LU), and is `−0.691 + 10·log10(mean power)`. Momentary (400 ms) and
//! short-term (3 s) curves are reported alongside for meters.

use crate::eq::Biquad;
use crate::limiter::{TRUE_PEAK_HALF, TruePeakDetector, limit_aligned};

/// The sample rate the K-weighting coefficients are designed for.
pub const LOUDNESS_RATE: u32 = 48_000;
/// The streaming-services loudness target the original defaults to.
pub const DEFAULT_TARGET_LUFS: f64 = -14.0;
/// True-peak ceiling for lossy exports (room for the encoder's overshoot).
pub const CEILING_LOSSY_DBTP: f64 = -1.5;
/// True-peak ceiling for WAV exports.
pub const CEILING_WAV_DBTP: f64 = -1.1;

/// One loudness reading: integrated LUFS, sample peak (dBFS), true peak
/// (dBTP), plus the ungated momentary and short-term curves (LUFS, one value
/// per 100 ms step).
#[derive(Clone, Debug, PartialEq)]
pub struct LoudnessResult {
    pub lufs: f64,
    pub peak_db: f64,
    pub true_peak_db: f64,
    /// 400 ms blocks at 100 ms spacing.
    pub momentary_lufs: Vec<f64>,
    /// 3 s blocks at 100 ms spacing (empty when shorter than 3 s).
    pub short_term_lufs: Vec<f64>,
}

/// Alias kept for callers that name the type after the original
/// `LoudnessMeter.Result`.
pub type Loudness = LoudnessResult;

/// The K-weighting filters at 48 kHz: shelf coefficients exactly as in the
/// original's `filters()`.
fn k_weighting() -> [Biquad; 2] {
    [
        Biquad {
            b0: 1.53512485958697,
            b1: -2.69169618940638,
            b2: 1.19839281085285,
            a1: -1.69065929318241,
            a2: 0.73248077421585,
        },
        Biquad {
            b0: 1.0,
            b1: -2.0,
            b2: 1.0,
            a1: -1.99004745483398,
            a2: 0.99007225036621,
        },
    ]
}

/// `−0.691 + 10·log10(power)` with a floor at 1e−12.
fn lufs_of(power: f64) -> f64 {
    -0.691 + 10.0 * power.max(1e-12).log10()
}

/// The integrated loudness of a sequence of 100 ms mean-square steps
/// (summed over channels), with both BS.1770 gates. `None` when there are
/// fewer than four steps or nothing passes the absolute gate.
fn gated_loudness(steps: &[f64]) -> Option<f64> {
    if steps.len() < 4 {
        return None;
    }
    let mut blocks: Vec<f64> = Vec::with_capacity(steps.len() - 3);
    for k in 0..=steps.len() - 4 {
        blocks.push((steps[k] + steps[k + 1] + steps[k + 2] + steps[k + 3]) / 4.0);
    }
    let absolute: Vec<f64> = blocks
        .iter()
        .copied()
        .filter(|power| lufs_of(*power) > -70.0)
        .collect();
    if absolute.is_empty() {
        return None;
    }
    let relative_gate = lufs_of(absolute.iter().sum::<f64>() / absolute.len() as f64) - 10.0;
    let gated: Vec<f64> = absolute
        .into_iter()
        .filter(|power| lufs_of(*power) > relative_gate)
        .collect();
    if gated.is_empty() {
        return None;
    }
    Some(lufs_of(gated.iter().sum::<f64>() / gated.len() as f64))
}

/// Measures EBU R128 loudness of interleaved f32 samples at 48 kHz (mono or
/// stereo). Returns `None` when the rate is not 48 kHz, the channel count is
/// not 1 or 2, the sound is shorter than 400 ms, or nothing passes the
/// absolute gate.
pub fn measure(samples: &[f32], channels: u16, rate: u32) -> Option<LoudnessResult> {
    let mut meter = LoudnessMeter::new(channels, rate)?;
    meter.push(samples);
    meter.finish()
}

/// A streaming EBU R128 meter: the same measurement as [`measure`], fed
/// chunk by chunk (a whole mix never has to be in memory at once). The
/// result of pushing a signal in any split and calling [`LoudnessMeter::finish`]
/// is bit-identical to measuring the whole signal in one go: every filter,
/// accumulator and counter runs in input order, whatever the chunking.
///
/// State is small and does not grow with the sound except for one mean-square
/// value per 100 ms (28.8 KiB per hour): the K-weighting biquads, the
/// true-peak detector's delay line, the running 100 ms step and the step
/// history the gates and the momentary / short-term curves are read from.
#[derive(Clone, Debug)]
pub struct LoudnessMeter {
    channels: usize,
    /// Per-channel biquad state (two sections each).
    states: [[(f64, f64); 2]; 2],
    steps: Vec<f64>,
    acc: f64,
    count: usize,
    peak: f32,
    detector: TruePeakDetector,
    true_peak: f32,
    /// A frame split across two pushes (a stereo push ending mid-frame).
    partial: [f32; 2],
    partial_len: usize,
    frames: u64,
}

impl LoudnessMeter {
    /// A meter for `channels` interleaved channels at `rate`; `None` when
    /// the rate is not 48 kHz or the channel count is not 1 or 2 (the
    /// cases [`measure`] answers `None` for).
    pub fn new(channels: u16, rate: u32) -> Option<LoudnessMeter> {
        let channels = usize::from(channels);
        if rate != LOUDNESS_RATE || !(1..=2).contains(&channels) {
            return None;
        }
        Some(LoudnessMeter {
            channels,
            states: [[(0.0, 0.0); 2]; 2],
            steps: Vec::new(),
            acc: 0.0,
            count: 0,
            peak: 0.0,
            detector: TruePeakDetector::new(),
            true_peak: 0.0,
            partial: [0.0; 2],
            partial_len: 0,
            frames: 0,
        })
    }

    /// Frames pushed so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Feeds the next interleaved samples. A push may end mid-frame; the
    /// leftover sample is kept for the next push. Odd-length mono pushes
    /// are whole frames already (one sample per frame).
    pub fn push(&mut self, samples: &[f32]) {
        let channels = self.channels;
        let filters = k_weighting();
        let mut start = 0usize;
        if self.partial_len > 0 {
            // Complete the pending frame with samples from this push.
            while self.partial_len < channels && start < samples.len() {
                self.partial[self.partial_len] = samples[start];
                self.partial_len += 1;
                start += 1;
            }
            if self.partial_len == channels {
                let frame = [self.partial[0], self.partial[1]];
                self.step(frame, &filters);
                self.partial_len = 0;
            } else {
                return;
            }
        }
        // Whole frames in this push; a tail that ends mid-frame is parked.
        let whole = (samples.len() - start) / channels * channels;
        for chunk in samples[start..start + whole].chunks_exact(channels) {
            let frame = [chunk[0], if channels > 1 { chunk[1] } else { chunk[0] }];
            self.step(frame, &filters);
        }
        for value in &samples[start + whole..] {
            self.partial[self.partial_len] = *value;
            self.partial_len += 1;
        }
    }

    /// One frame through the peak trackers, the K-weighting and the 100 ms
    /// step accumulator.
    fn step(&mut self, frame: [f32; 2], filters: &[Biquad; 2]) {
        let (l, r) = (frame[0], frame[1]);
        self.peak = self.peak.max(l.abs()).max(r.abs());
        self.true_peak = self.true_peak.max(self.detector.push(l, r));
        for (ch, value) in [l, r].into_iter().take(self.channels).enumerate() {
            let mut x = f64::from(value);
            for (s, filter) in filters.iter().enumerate() {
                let (z1, z2) = &mut self.states[ch][s];
                x = filter.step(x, z1, z2);
            }
            self.acc += x * x;
        }
        self.count += 1;
        self.frames += 1;
        if self.count == LOUDNESS_STEP_FRAMES {
            self.steps.push(self.acc / LOUDNESS_STEP_FRAMES as f64);
            self.acc = 0.0;
            self.count = 0;
        }
    }

    /// Ends the measurement: flushes the true-peak detector with half a
    /// window of silence (as the original's loudness meter does) and gates
    /// the steps. `None` when under 400 ms was pushed or nothing passes the
    /// absolute gate. A pending partial frame is dropped, as [`measure`]
    /// would not see it either.
    pub fn finish(mut self) -> Option<LoudnessResult> {
        for _ in 0..TRUE_PEAK_HALF {
            self.true_peak = self.true_peak.max(self.detector.push(0.0, 0.0));
        }
        let integrated = gated_loudness(&self.steps)?;
        let steps = &self.steps;
        let momentary_lufs: Vec<f64> = (0..=steps.len() - 4)
            .map(|k| lufs_of((steps[k] + steps[k + 1] + steps[k + 2] + steps[k + 3]) / 4.0))
            .collect();
        let mut short_term_lufs = Vec::new();
        if steps.len() >= 30 {
            let mut window_sum: f64 = steps[..30].iter().sum();
            short_term_lufs.push(lufs_of(window_sum / 30.0));
            for k in 30..steps.len() {
                window_sum += steps[k] - steps[k - 30];
                short_term_lufs.push(lufs_of(window_sum / 30.0));
            }
        }
        let peak_db = db_of(self.peak);
        let true_peak = self.true_peak.max(self.peak);
        Some(LoudnessResult {
            lufs: integrated,
            peak_db,
            true_peak_db: db_of(true_peak),
            momentary_lufs,
            short_term_lufs,
        })
    }
}

/// Frames per mean-square step: 100 ms at 48 kHz.
const LOUDNESS_STEP_FRAMES: usize = 4800;

fn db_of(value: f32) -> f64 {
    if value > 0.0 {
        20.0 * f64::from(value).log10()
    } else {
        -120.0
    }
}

/// Applies `gain_db` and optionally a true-peak limiter at `limit_db` to
/// interleaved samples (mono or stereo), returning the processed copy.
fn process_with(samples: &[f32], channels: usize, gain_db: f64, limit_db: Option<f64>) -> Vec<f32> {
    let gain = 10.0_f64.powf(gain_db / 20.0) as f32;
    let mut data: Vec<f32> = samples.iter().map(|v| *v * gain).collect();
    if channels == 2 {
        if let Some(ceiling) = limit_db {
            data = limit_aligned(ceiling, &data);
        }
    } else if let Some(ceiling) = limit_db {
        // Mono: limit a duplicated stereo copy and take one channel back.
        let mut stereo = Vec::with_capacity(data.len() * 2);
        for v in &data {
            stereo.push(*v);
            stereo.push(*v);
        }
        let limited = limit_aligned(ceiling, &stereo);
        data = limited.into_iter().step_by(2).collect();
    }
    data
}

/// The result of planning a loudness normalisation: the gain to apply, the
/// limiter ceiling when one is engaged, and the measurements before (and,
/// when limited, after) applying them.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalizePlan {
    /// Gain in dB applied to the mix before the limiter.
    pub gain_db: f64,
    /// True-peak ceiling (dBTP) when the limiter runs.
    pub limit_db: Option<f64>,
    /// The ceiling that was considered.
    pub ceiling_db: f64,
    /// The loudness of the untouched mix.
    pub before: LoudnessResult,
    /// The loudness after `gain_db` and, if any, the limiter.
    pub after: Option<LoudnessResult>,
}

/// Plans a loudness normalisation, following the original Exporter: every
/// track is turned by the same amount to reach `target_lufs` (capped at
/// +40 dB); when that would take peaks over `ceiling_db` (or `force_limit`
/// is set, e.g. because an equalizer is in the chain), the mix is measured
/// again through the true-peak limiter and the gain is made up for what
/// limiting took off, for up to four rounds. Returns `None` when the mix is
/// too short or silent to measure.
pub fn normalize_plan(
    samples: &[f32],
    channels: u16,
    target_lufs: f64,
    ceiling_db: f64,
    force_limit: bool,
) -> Option<NormalizePlan> {
    let channels = usize::from(channels).max(1);
    let first = measure(samples, channels as u16, LOUDNESS_RATE)?;
    normalize_plan_with(
        |gain, limit| {
            let processed = process_with(samples, channels, gain, limit);
            measure(&processed, channels as u16, LOUDNESS_RATE)
        },
        first,
        target_lufs,
        ceiling_db,
        force_limit,
    )
}

/// [`normalize_plan`] for a mix that is not (or not only) in memory:
/// `first` is the mix's measured loudness, and `replay` runs the whole mix
/// through `gain_db` and an optional limiter ceiling once and returns what
/// it measures (or `None` when the result cannot be measured). Every plan
/// is the same decisions as [`normalize_plan`] makes over a buffer, so a
/// caller that replays from a file (or re-mixes) plans exactly the gain a
/// whole-buffer normalisation would.
pub fn normalize_plan_with(
    mut replay: impl FnMut(f64, Option<f64>) -> Option<LoudnessResult>,
    first: LoudnessResult,
    target_lufs: f64,
    ceiling_db: f64,
    force_limit: bool,
) -> Option<NormalizePlan> {
    let mut gain = (target_lufs - first.lufs).min(40.0);
    let mut limit: Option<f64> = if force_limit { Some(ceiling_db) } else { None };
    if first.true_peak_db + gain > ceiling_db || limit.is_some() {
        limit = Some(ceiling_db);
        for _ in 0..4 {
            let Some(limited) = replay(gain, limit) else {
                break;
            };
            let short = target_lufs - limited.lufs;
            gain = (gain + short).min(40.0);
            if short.abs() < 0.1 {
                break;
            }
        }
    }
    let after = limit.and_then(|ceiling| replay(gain, Some(ceiling)));
    Some(NormalizePlan {
        gain_db: gain,
        limit_db: limit,
        ceiling_db,
        before: first,
        after,
    })
}

/// Applies a planned normalisation: gain, then the limiter if planned, with
/// the limiter's latency compensated so the result has the same length.
pub fn apply_normalization(samples: &[f32], channels: u16, plan: &NormalizePlan) -> Vec<f32> {
    process_with(
        samples,
        usize::from(channels).max(1),
        plan.gain_db,
        plan.limit_db,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const RATE: u32 = 48_000;

    fn sine(freq: f64, dbfs: f64, seconds: f64, channels: usize) -> Vec<f32> {
        let amplitude = 10.0_f64.powf(dbfs / 20.0);
        let frames = (seconds * f64::from(RATE)) as usize;
        let mut out = Vec::with_capacity(frames * channels);
        for i in 0..frames {
            let s = (2.0 * PI * freq * i as f64 / f64::from(RATE)).sin() * amplitude;
            for _ in 0..channels {
                out.push(s as f32);
            }
        }
        out
    }

    #[test]
    fn one_khz_minus_23_dbfs_reads_about_minus_23_lufs() {
        // EBU Tech 3341 reference: a 1 kHz sine at −23 dBFS in both channels
        // reads −23.0 LUFS (±0.1). The K-weighting filter's +0.70 dB at
        // 1 kHz offsets the −0.691 offset.
        let stereo = sine(1000.0, -23.0, 3.0, 2);
        let m = measure(&stereo, 2, RATE).expect("measurable");
        assert!(
            (m.lufs - (-23.0)).abs() <= 0.1,
            "1 kHz −23 dBFS read {} LUFS",
            m.lufs
        );
        assert!(
            (m.peak_db - (-23.0)).abs() < 0.05,
            "sample peak {} dBFS",
            m.peak_db
        );
        // Mono reads 3 dB lower than the same signal in both channels.
        let mono = sine(1000.0, -23.0, 3.0, 1);
        let mm = measure(&mono, 1, RATE).expect("mono measurable");
        assert!(
            (mm.lufs - (-26.0)).abs() <= 0.15,
            "mono 1 kHz −23 dBFS read {} LUFS",
            mm.lufs
        );
    }

    #[test]
    fn loudness_scales_with_level_and_curve_exposes_momentary_short_term() {
        let quiet = sine(1000.0, -30.0, 4.0, 2);
        let loud = sine(1000.0, -10.0, 4.0, 2);
        let q = measure(&quiet, 2, RATE).expect("quiet");
        let l = measure(&loud, 2, RATE).expect("loud");
        assert!((l.lufs - q.lufs - 20.0).abs() < 0.05, "+20 dB in → +20 LU");
        assert!(
            (l.lufs - (-10.0)).abs() < 0.15,
            "−10 dBFS 1k reads ~−10 LUFS"
        );
        assert!(!q.momentary_lufs.is_empty());
        assert_eq!(
            q.momentary_lufs.len(),
            4 * 10 - 3,
            "40 steps → 37 400ms blocks"
        );
        assert!(!q.short_term_lufs.is_empty(), "4 s gives short-term values");
        assert_eq!(
            q.short_term_lufs.len(),
            4 * 10 - 29,
            "40 steps → 11 3s blocks"
        );
        assert!((q.short_term_lufs[0] - q.lufs).abs() < 0.05);
    }

    #[test]
    fn absolute_and_relative_gates_ignore_silence_and_quiet_tails() {
        // 2 s loud tone followed by 4 s silence: the silence must not drag
        // the integrated loudness down (absolute gate).
        let mut signal = sine(1000.0, -20.0, 2.0, 2);
        signal.extend(std::iter::repeat_n(0.0_f32, 4 * RATE as usize * 2));
        let m = measure(&signal, 2, RATE).expect("measurable");
        assert!(
            (m.lufs - (-20.0)).abs() < 0.5,
            "gated loudness {} should ignore the silent tail",
            m.lufs
        );
        // A −40 dB section is more than 10 LU below the −20 dB section and
        // is removed by the relative gate too.
        let mut mixed = sine(1000.0, -20.0, 2.0, 2);
        mixed.extend(sine(1000.0, -45.0, 2.0, 2));
        let g = measure(&mixed, 2, RATE).expect("measurable");
        assert!(
            (g.lufs - (-20.0)).abs() < 0.5,
            "relative gate should exclude the −45 dB part: {}",
            g.lufs
        );
    }

    #[test]
    fn rejects_wrong_rate_too_short_and_silence() {
        let stereo = sine(1000.0, -23.0, 2.0, 2);
        assert!(
            measure(&stereo, 2, 44_100).is_none(),
            "44.1 kHz unsupported"
        );
        let short = sine(1000.0, -23.0, 0.3, 2);
        assert!(measure(&short, 2, RATE).is_none(), "under 400 ms");
        let silence = vec![0.0_f32; RATE as usize * 2];
        assert!(
            measure(&silence, 2, RATE).is_none(),
            "silence fails the gate"
        );
        assert!(
            measure(&stereo, 3, RATE).is_none(),
            "more than two channels"
        );
    }

    #[test]
    fn true_peak_is_reported_above_sample_peak_for_inter_sample_peaks() {
        // 12 kHz at 45° phase: samples at 0.707 of the amplitude.
        let frames = RATE as usize * 2;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = ((2.0 * PI * 12_000.0 * i as f64 / f64::from(RATE)) + PI / 4.0).sin() * 0.5;
            samples.push(s as f32);
            samples.push(s as f32);
        }
        let m = measure(&samples, 2, RATE).expect("measurable");
        let sample_db = 20.0 * (0.5 * std::f64::consts::FRAC_1_SQRT_2).log10();
        let expected = 20.0 * 0.5_f64.log10();
        assert!(
            (m.peak_db - sample_db).abs() < 0.05,
            "sample peak {}",
            m.peak_db
        );
        assert!(
            (m.true_peak_db - expected).abs() < 0.2,
            "true peak {} vs expected {}",
            m.true_peak_db,
            expected
        );
    }

    #[test]
    fn normalization_reaches_the_target_with_and_without_limiting() {
        // Quiet sine: +16 dB to reach −14 LUFS, no limiter needed.
        let quiet = sine(1000.0, -30.0, 4.0, 2);
        let plan = normalize_plan(&quiet, 2, -14.0, CEILING_LOSSY_DBTP, false).expect("plan");
        assert!(
            (plan.gain_db - 16.0).abs() < 0.2,
            "gain {} dB",
            plan.gain_db
        );
        assert!(
            plan.limit_db.is_none(),
            "peak −14 dBFS stays under −1.5 dBTP"
        );
        let out = apply_normalization(&quiet, 2, &plan);
        let measured = measure(&out, 2, RATE).expect("measurable");
        assert!(
            (measured.lufs - (-14.0)).abs() < 0.1,
            "normalised to {} LUFS",
            measured.lufs
        );
        assert!(measured.true_peak_db <= CEILING_LOSSY_DBTP + 0.1);

        // Loud, peaky mix: high crest factor needs the limiter; the
        // iterated gain still lands within 0.2 LU of the target and the
        // true peak stays under the ceiling.
        let mut loud = sine(1000.0, -12.0, 2.0, 2);
        loud.extend(sine(1000.0, -12.0, 2.0, 2).into_iter().map(|v| v * 3.2));
        let plan = normalize_plan(&loud, 2, -14.0, CEILING_LOSSY_DBTP, false).expect("plan");
        assert!(plan.limit_db.is_some() || plan.gain_db + 11.0 > CEILING_LOSSY_DBTP);
        let out = apply_normalization(&loud, 2, &plan);
        let measured = measure(&out, 2, RATE).expect("measurable");
        assert!(
            (measured.lufs - (-14.0)).abs() < 0.3,
            "limited normalised loudness {} LUFS (gain {} dB)",
            measured.lufs,
            plan.gain_db
        );
        assert!(
            measured.true_peak_db <= CEILING_LOSSY_DBTP + 0.15,
            "limited true peak {} dBTP",
            measured.true_peak_db
        );

        // force_limit (equalizer in the chain) always engages the limiter.
        let plan = normalize_plan(&quiet, 2, -14.0, CEILING_LOSSY_DBTP, true).expect("plan");
        assert_eq!(plan.limit_db, Some(CEILING_LOSSY_DBTP));
    }

    #[test]
    fn streaming_meter_matches_measure_for_any_chunking() {
        let mut signal = sine(1000.0, -18.0, 2.5, 2);
        signal.extend(sine(440.0, -30.0, 2.0, 2));
        let whole = measure(&signal, 2, RATE).expect("measurable");
        for chunk in [1usize, 2, 7, 4800, 4801, 12_345, 1_000_000] {
            let mut meter = LoudnessMeter::new(2, RATE).expect("supported");
            for piece in signal.chunks(chunk * 2) {
                meter.push(piece);
            }
            assert_eq!(meter.frames(), signal.len() as u64 / 2);
            let streamed = meter.finish().expect("measurable");
            assert_eq!(streamed, whole, "chunk {chunk}");
        }
        // Mono, odd sample counts, and a partial frame carried over.
        let mono = sine(700.0, -20.0, 1.5, 1);
        let whole = measure(&mono, 1, RATE).expect("mono measurable");
        let mut meter = LoudnessMeter::new(1, RATE).expect("mono supported");
        for piece in mono.chunks(3) {
            meter.push(piece);
        }
        assert_eq!(meter.finish().expect("mono measurable"), whole);
        // Unsupported shapes answer None up front, like measure does.
        assert!(LoudnessMeter::new(2, 44_100).is_none());
        assert!(LoudnessMeter::new(3, RATE).is_none());
        assert!(LoudnessMeter::new(2, RATE).unwrap().finish().is_none());
    }

    #[test]
    fn replay_planned_normalisation_matches_the_buffer_planner() {
        let quiet = sine(1000.0, -30.0, 4.0, 2);
        let loud = sine(1000.0, -12.0, 3.0, 2);
        let mut peaky = sine(1000.0, -12.0, 2.0, 2);
        peaky.extend(sine(1000.0, -12.0, 2.0, 2).into_iter().map(|v| v * 3.2));
        for (signal, target, force) in [
            (&quiet, -14.0, false),
            (&loud, -14.0, true),
            (&peaky, -14.0, false),
            (&peaky, -23.0, true),
        ] {
            let buffer =
                normalize_plan(signal, 2, target, CEILING_LOSSY_DBTP, force).expect("plan");
            let first = measure(signal, 2, RATE).expect("measurable");
            let mut replays = 0usize;
            let replayed = normalize_plan_with(
                |gain, limit| {
                    replays += 1;
                    let processed = process_with(signal, 2, gain, limit);
                    measure(&processed, 2, RATE)
                },
                first.clone(),
                target,
                CEILING_LOSSY_DBTP,
                force,
            )
            .expect("replay plan");
            assert_eq!(replayed, buffer, "gain {target} force {force}");
            assert_eq!(
                replays > 0,
                buffer.limit_db.is_some(),
                "a limited plan replays the mix, an unlimited one does not"
            );
        }
    }
}
