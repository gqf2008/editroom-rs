//! True-peak detection and the look-ahead limiter, ported from
//! `Engine/Limiter.swift`.
//!
//! `TruePeakDetector` looks at each gap between two samples at a quarter,
//! a half and three quarters of the way using a Hann-windowed sinc
//! (`2 × 8` taps), as BS.1770 measures inter-sample peaks. `PeakLimiter` is
//! the original's stereo 48 kHz look-ahead limiter: a 240-frame (5 ms)
//! look-ahead, a moving minimum over that window, a moving average to ease
//! the gain, a 80 ms exponential release, and a hard guard at the ceiling.

use std::sync::OnceLock;

/// Taps either side of the gap (`TruePeakDetector.half`).
pub const TRUE_PEAK_HALF: usize = 8;
/// Look-ahead frames of the limiter: 5 ms at 48 kHz (`PeakLimiter.ahead`).
pub const LIMITER_AHEAD: usize = 240;
/// The limiter's release time constant: 80 ms at 48 kHz.
const LIMITER_RELEASE: f64 = 0.08 * 48_000.0;

fn phases() -> &'static [[f32; 2 * TRUE_PEAK_HALF]; 3] {
    static PHASES: OnceLock<[[f32; 2 * TRUE_PEAK_HALF]; 3]> = OnceLock::new();
    PHASES.get_or_init(|| {
        const HALF: usize = TRUE_PEAK_HALF;
        let mut out = [[0.0_f32; 2 * HALF]; 3];
        for (phase_index, p) in [0.25_f64, 0.5, 0.75].into_iter().enumerate() {
            let mut coeffs = [0.0_f64; 2 * HALF];
            let mut sum = 0.0_f64;
            for (index, j) in (-(HALF as i64 - 1)..=HALF as i64).enumerate() {
                let x = p - j as f64;
                let sinc = if x.abs() < 1e-12 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let w = 0.5 + 0.5 * (std::f64::consts::PI * x / (HALF as f64 + 0.5)).cos();
                coeffs[index] = sinc * w;
                sum += coeffs[index];
            }
            for (dst, c) in out[phase_index].iter_mut().zip(coeffs) {
                *dst = (c / sum) as f32;
            }
        }
        out
    })
}

/// Finds the true peak of stereo audio at 48 kHz: the loudest point of the
/// waveform, including between samples, as BS.1770 measures it.
#[derive(Clone, Debug)]
pub struct TruePeakDetector {
    left: [f32; 2 * TRUE_PEAK_HALF],
    right: [f32; 2 * TRUE_PEAK_HALF],
    head: usize,
}

impl Default for TruePeakDetector {
    fn default() -> Self {
        TruePeakDetector::new()
    }
}

impl TruePeakDetector {
    pub fn new() -> TruePeakDetector {
        TruePeakDetector {
            left: [0.0; 2 * TRUE_PEAK_HALF],
            right: [0.0; 2 * TRUE_PEAK_HALF],
            head: 0,
        }
    }

    /// Takes the next frame; returns the peak for the frame `half` frames
    /// back (the gap after it included).
    pub fn push(&mut self, l: f32, r: f32) -> f32 {
        let n = 2 * TRUE_PEAK_HALF;
        self.left[self.head] = l;
        self.right[self.head] = r;
        self.head = (self.head + 1) % n;
        // Oldest is at `head`: the frame `half` back sits at index
        // `half - 1` from the oldest.
        let at = (self.head + TRUE_PEAK_HALF - 1) % n;
        let mut peak = self.left[at].abs().max(self.right[at].abs());
        for c in phases() {
            let mut a = 0.0_f32;
            let mut b = 0.0_f32;
            for (j, tap) in c.iter().enumerate() {
                let k = (self.head + j) % n;
                a += tap * self.left[k];
                b += tap * self.right[k];
            }
            peak = peak.max(a.abs()).max(b.abs());
        }
        peak
    }
}

/// The true peak of an interleaved buffer in dBTP that ends with `half`
/// frames of silence to flush the detector (as the original's loudness
/// meter does), floored at −120 dB.
pub fn true_peak_db_interleaved(samples: &[f32], channels: usize) -> f64 {
    let channels = channels.max(1);
    let mut detector = TruePeakDetector::new();
    let mut peak = 0.0_f32;
    let frames = samples.len() / channels;
    for frame in 0..frames {
        let l = samples[frame * channels];
        let r = if channels > 1 {
            samples[frame * channels + 1]
        } else {
            l
        };
        peak = peak.max(detector.push(l, r));
    }
    for _ in 0..TRUE_PEAK_HALF {
        peak = peak.max(detector.push(0.0, 0.0));
    }
    let sample_peak = samples.iter().fold(0.0_f32, |acc, v| acc.max(v.abs()));
    let peak = peak.max(sample_peak);
    if peak > 0.0 {
        (20.0 * f64::from(peak).log10()).max(-120.0)
    } else {
        -120.0
    }
}

/// The true peak (dBTP) of an interleaved 48 kHz buffer (mono or stereo).
pub fn true_peak_db(samples: &[f32], channels: usize) -> f64 {
    true_peak_db_interleaved(samples, channels.max(1))
}

/// A look-ahead true-peak limiter for stereo audio at 48 kHz, ported from
/// `PeakLimiter`: it turns the sound down just enough, just before each
/// peak that would go over `ceiling`, and back up smoothly after, so a
/// loudness target can be met without anything going over.
///
/// The sound comes out `latency` frames late; `flush()` gives the rest.
#[derive(Clone, Debug)]
pub struct PeakLimiter {
    ceiling: f32,
    release: f64,
    detector: TruePeakDetector,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    delay_head: usize,
    /// Each frame's allowed gain (ceiling over its peak), kept as a running
    /// minimum over the last `ahead + 1` frames: (frame, gain) with rising
    /// gains, oldest first.
    window: Vec<(i64, f32)>,
    window_start: usize,
    frame: i64,
    /// The smallest of those, `ahead` of them back (summed for a moving
    /// average).
    held: Vec<f64>,
    held_head: usize,
    held_sum: f64,
    gain: f64,
}

impl PeakLimiter {
    /// `ceiling_db` is the true-peak ceiling in dBTP (e.g. −1.5).
    pub fn new(ceiling_db: f64) -> PeakLimiter {
        let ceiling = 10.0_f64.powf(ceiling_db / 20.0) as f32;
        let total = TRUE_PEAK_HALF + LIMITER_AHEAD;
        PeakLimiter {
            ceiling,
            release: (-1.0 / LIMITER_RELEASE).exp(),
            detector: TruePeakDetector::new(),
            delay_l: vec![0.0; total],
            delay_r: vec![0.0; total],
            delay_head: 0,
            window: Vec::with_capacity(LIMITER_AHEAD + 2),
            window_start: 0,
            frame: 0,
            held: vec![1.0; LIMITER_AHEAD],
            held_head: 0,
            held_sum: LIMITER_AHEAD as f64,
            gain: 1.0,
        }
    }

    /// Frames the sound comes out late: `half + ahead` (248 at 48 kHz).
    pub fn latency(&self) -> usize {
        TRUE_PEAK_HALF + LIMITER_AHEAD
    }

    /// The ceiling in linear amplitude.
    pub fn ceiling_linear(&self) -> f32 {
        self.ceiling
    }

    /// Limits interleaved stereo in place (each frame coming out
    /// `latency` frames later).
    pub fn process(&mut self, samples: &mut [f32]) {
        let mut i = 0;
        while i + 1 < samples.len() {
            let (l, r) = self.step(samples[i], samples[i + 1]);
            samples[i] = l;
            samples[i + 1] = r;
            i += 2;
        }
    }

    /// What is still inside: `latency` frames, interleaved.
    pub fn flush(&mut self) -> Vec<f32> {
        let mut out = vec![0.0_f32; self.latency() * 2];
        self.process(&mut out);
        out
    }

    fn step(&mut self, l: f32, r: f32) -> (f32, f32) {
        // The gain allowed for the frame `half` back.
        let peak = self.detector.push(l, r);
        let allowed: f32 = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };
        while self.window.len() > self.window_start
            && self.window[self.window.len() - 1].1 >= allowed
        {
            self.window.pop();
        }
        self.window.push((self.frame, allowed));
        while self.window[self.window_start].0 <= self.frame - (LIMITER_AHEAD as i64 + 1) {
            self.window_start += 1;
        }
        if self.window_start > 512 {
            self.window.drain(..self.window_start);
            self.window_start = 0;
        }
        self.frame += 1;
        // Holding the lowest gain over the look-ahead, then averaging it
        // over the same length, means the gain has come all the way down by
        // the time each peak comes out, having got there smoothly.
        let low = f64::from(self.window[self.window_start].1);
        self.held_sum += low - self.held[self.held_head];
        self.held[self.held_head] = low;
        self.held_head = (self.held_head + 1) % self.held.len();
        let target = (self.held_sum / self.held.len() as f64).min(1.0);
        // Down at once (the average already eased it); back up gently.
        self.gain = if target < self.gain {
            target
        } else {
            target - (target - self.gain) * self.release
        };

        let out_l = self.delay_l[self.delay_head];
        let out_r = self.delay_r[self.delay_head];
        self.delay_l[self.delay_head] = l;
        self.delay_r[self.delay_head] = r;
        self.delay_head = (self.delay_head + 1) % self.delay_l.len();
        // A last guard against rounding: never past the ceiling on a sample.
        let g = self.gain as f32;
        (
            (out_l * g).clamp(-self.ceiling, self.ceiling),
            (out_r * g).clamp(-self.ceiling, self.ceiling),
        )
    }
}

/// Runs interleaved stereo samples through a limiter at `ceiling_db`,
/// returning a buffer of exactly the same length (the limiter's latency is
/// compensated: `latency` frames are dropped from the front and its flush
/// appended).
pub fn limit_aligned(ceiling_db: f64, samples: &[f32]) -> Vec<f32> {
    let mut aligned = AlignedLimiter::new(ceiling_db);
    let mut out = aligned.push(samples);
    out.extend(aligned.finish());
    out
}

/// [`PeakLimiter`] applied to a stream with its latency taken back out, so
/// the whole output lines up sample for sample with the input — the
/// streaming form of [`limit_aligned`]. Pushing a signal in any chunking
/// and finishing gives bit-identical samples to limiting the whole buffer
/// at once: the limiter is per-frame stateful, and this wrapper only holds
/// the last `latency` frames back until the next push (or the flush) has
/// decided them.
#[derive(Clone, Debug)]
pub struct AlignedLimiter {
    limiter: PeakLimiter,
    /// Limited output not yet handed out: aligned output frames
    /// `drained - latency .. pushed` (one frame per pushed input frame).
    pending: Vec<f32>,
    pushed: usize,
    emitted: usize,
    drained: usize,
}

impl AlignedLimiter {
    pub fn new(ceiling_db: f64) -> AlignedLimiter {
        AlignedLimiter {
            limiter: PeakLimiter::new(ceiling_db),
            pending: Vec::new(),
            pushed: 0,
            emitted: 0,
            drained: 0,
        }
    }

    /// Frames the sound comes out late (`half + ahead`).
    pub fn latency(&self) -> usize {
        self.limiter.latency()
    }

    /// Feeds the next interleaved stereo frames; returns the aligned output
    /// that is complete now. **Callers must push whole frames** (an even
    /// number of samples): an odd tail sample is not a frame and is dropped,
    /// as `PeakLimiter::process` does. (Unlike [`crate::LoudnessMeter`],
    /// which carries a half frame across pushes, this limiter does not.)
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        let whole = samples.len() / 2 * 2;
        let mut chunk = samples[..whole].to_vec();
        self.limiter.process(&mut chunk);
        self.pending.extend_from_slice(&chunk);
        self.pushed += whole / 2;
        self.release(self.pushed.saturating_sub(self.limiter.latency()))
    }

    /// Ends the stream: flushes the limiter and returns the rest, so that
    /// exactly as many frames come out as went in.
    pub fn finish(&mut self) -> Vec<f32> {
        self.pending.extend_from_slice(&self.limiter.flush());
        self.release(self.pushed)
    }

    /// Hands out aligned output frames up to `until`.
    fn release(&mut self, until: usize) -> Vec<f32> {
        if until <= self.emitted {
            return Vec::new();
        }
        let latency = self.limiter.latency();
        let from = self.emitted + latency - self.drained;
        let to = until + latency - self.drained;
        let out = self.pending[from * 2..to * 2].to_vec();
        self.pending.drain(..to * 2);
        self.drained += to;
        self.emitted = until;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const RATE: f64 = 48_000.0;

    fn sine(freq: f64, amplitude: f64, frames: usize, phase: f64) -> Vec<f32> {
        (0..frames)
            .map(|i| (2.0 * PI * freq * i as f64 / RATE + phase).sin() as f32 * amplitude as f32)
            .collect()
    }

    #[test]
    fn interpolation_phases_are_normalised_and_symmetric() {
        for phase in phases() {
            let sum: f32 = phase.iter().sum();
            assert!((sum - 1.0).abs() < 1e-6, "sum {sum}");
            assert!(phase.iter().all(|c| c.is_finite()));
        }
        // A constant signal interpolates to itself (DC gain 1).
        let mut detector = TruePeakDetector::new();
        let mut peak = 0.0_f32;
        for _ in 0..64 {
            peak = detector.push(0.5, -0.5);
        }
        assert!((peak - 0.5).abs() < 1e-3, "DC peak {peak}");
    }

    #[test]
    fn true_peak_finds_inter_sample_peaks() {
        // A 12 kHz sine (a quarter of the sample rate) sampled at 45°
        // phase has samples at ±0.7071 of its amplitude, while its true
        // peak is the full amplitude: +3.01 dB above the sample peak.
        let amplitude = 0.8_f64;
        let frames = 4800;
        let samples = sine(12_000.0, amplitude, frames, PI / 4.0);
        let sample_peak = samples.iter().fold(0.0_f32, |a, v| a.max(v.abs()));
        let sample_db = 20.0 * f64::from(sample_peak).log10();
        let tp_db = true_peak_db(&samples, 1);
        let expected = 20.0 * amplitude.log10();
        assert!(
            (tp_db - expected).abs() < 0.15,
            "true peak {tp_db} dBTP, expected {expected}"
        );
        assert!(
            tp_db - sample_db > 2.5,
            "true peak {tp_db} should beat sample peak {sample_db} by ~3 dB"
        );
    }

    #[test]
    fn limiter_never_exceeds_the_ceiling() {
        let ceiling_db = -1.0;
        let ceiling = 10.0_f64.powf(ceiling_db / 20.0);
        // A loud 997 Hz sine at 0 dBFS (sample peak 1.0), plus an inter-sample
        // peak case, both well over the ceiling.
        let mut buffer = sine(997.0, 0.5, 48_000, 0.0);
        let second = sine(12_000.0, 1.0, 48_000, PI / 4.0);
        for (dst, src) in buffer.iter_mut().zip(second) {
            *dst += src;
        }
        let limited = limit_aligned(ceiling_db, &buffer);
        assert_eq!(
            limited.len(),
            buffer.len(),
            "same length after latency compensation"
        );
        let sample_peak = limited.iter().fold(0.0_f32, |a, v| a.max(v.abs()));
        assert!(
            f64::from(sample_peak) <= ceiling + 1e-4,
            "sample peak {sample_peak} exceeds ceiling {ceiling}"
        );
        let tp = true_peak_db(&limited, 2);
        assert!(
            tp <= ceiling_db + 0.15,
            "limited true peak {tp} dBTP exceeds ceiling {ceiling_db}"
        );
        // The limiter actually worked: the input was over the ceiling.
        let before = true_peak_db(&buffer, 2);
        assert!(before > ceiling_db + 1.0, "input true peak {before}");
    }

    #[test]
    fn quiet_sound_passes_through_unchanged() {
        let ceiling_db = -1.0;
        let input = sine(440.0, 0.25, 9600, 0.0); // −12 dBFS, well under −1
        let limited = limit_aligned(ceiling_db, &input);
        let mut worst = 0.0_f32;
        for (a, b) in input.iter().zip(&limited) {
            worst = worst.max((a - b).abs());
        }
        assert!(worst < 2e-4, "quiet signal altered by {worst}");
    }

    #[test]
    fn short_buffers_below_the_latency_keep_their_samples_and_length() {
        // N = 1, 100, 247, 248 frames: below the 248-frame latency the
        // aligned output must come from the end of the flush, with the
        // impulse at its original frame and exactly N frames out.
        let latency = PeakLimiter::new(-1.0).latency();
        assert_eq!(latency, 248);
        for frames in [1usize, 100, 247, 248] {
            let impulse_at = (frames / 3).min(frames - 1);
            let mut stream = vec![0.0_f32; frames * 2];
            stream[impulse_at * 2] = 0.5;
            stream[impulse_at * 2 + 1] = 0.5;
            let aligned = limit_aligned(-1.0, &stream);
            assert_eq!(
                aligned.len(),
                frames * 2,
                "{frames}-frame buffer: aligned length"
            );
            // The impulse stays at its own frame (small tolerance for the
            // interpolator's neighbouring taps), and nothing is added.
            let peak_frame = aligned
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
                .max_by(|a, b| {
                    a.1[0]
                        .abs()
                        .partial_cmp(&b.1[0].abs())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i)
                .expect("frames");
            assert!(
                peak_frame.abs_diff(impulse_at) <= 2,
                "{frames}-frame buffer: impulse moved from {impulse_at} to {peak_frame}"
            );
            let peak = aligned.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
            assert!(
                (peak - 0.5).abs() < 0.05,
                "{frames}-frame buffer peak {peak}"
            );
        }
        // Zero-length stays empty.
        assert!(limit_aligned(-1.0, &[]).is_empty());
    }

    #[test]
    fn latency_is_half_plus_look_ahead_and_impulse_arrives_on_time() {
        let limiter = PeakLimiter::new(-1.0);
        assert_eq!(limiter.latency(), TRUE_PEAK_HALF + LIMITER_AHEAD);
        assert_eq!(limiter.latency(), 248);
        // An impulse at frame 100 with amplitude 0.5 (under the ceiling)
        // comes out at frame 100 + latency from process() and the stream
        // aligned by limit_aligned sits back at frame 100.
        let mut stream = vec![0.0_f32; 2000 * 2];
        stream[100 * 2] = 0.5;
        stream[100 * 2 + 1] = 0.5;
        let aligned = limit_aligned(-1.0, &stream);
        let peak_frame = aligned
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .max_by(|a, b| {
                a.1[0]
                    .abs()
                    .partial_cmp(&b.1[0].abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .expect("frames");
        assert_eq!(peak_frame, 100, "impulse stays at its own frame");
    }

    #[test]
    fn aligned_limiter_streams_bit_identically_to_limit_aligned() {
        let frames = 48_000usize;
        let mut signal = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let t = frame as f64 / 48_000.0;
            let l = 0.9 * (2.0 * PI * 220.0 * t).sin() + 0.5 * (2.0 * PI * 3300.0 * t).sin();
            let r = 0.8 * (2.0 * PI * 180.0 * t + 0.4).sin();
            let burst = if (0.5..0.6).contains(&t) || (1.0..1.02).contains(&t) {
                2.5
            } else {
                1.0
            };
            signal.push((l * burst) as f32);
            signal.push((r * burst) as f32);
        }
        for ceiling in [-1.0_f64, -6.0] {
            let whole = limit_aligned(ceiling, &signal);
            for chunk in [1usize, 7, 512, 2400, 2401, 48_000, 100_000] {
                let mut limiter = AlignedLimiter::new(ceiling);
                let mut out = Vec::new();
                for piece in signal.chunks(chunk * 2) {
                    out.extend_from_slice(&limiter.push(piece));
                }
                out.extend_from_slice(&limiter.finish());
                assert_eq!(out.len(), whole.len(), "ceiling {ceiling} chunk {chunk}");
                assert_eq!(out, whole, "ceiling {ceiling} chunk {chunk}");
            }
        }
        // Shorter than the limiter's latency: all output comes from the flush.
        for frames in [1usize, 50, 247, 248] {
            let short: Vec<f32> = signal[..frames * 2].to_vec();
            let whole = limit_aligned(-1.0, &short);
            let mut limiter = AlignedLimiter::new(-1.0);
            let mut out = limiter.push(&short);
            out.extend_from_slice(&limiter.finish());
            assert_eq!(out, whole, "short {frames} frames");
        }
    }
}
