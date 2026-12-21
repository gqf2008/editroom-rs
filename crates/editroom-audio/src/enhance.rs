//! Cross-platform Voice Isolation **replacement** — a denoising and
//! voice-enhancement substitute, **not** Apple's `AVAudioUnit`
//! `AUSoundIsolation` model (`AudioEnhancer.swift` uses that).
//!
//! The interface is shaped like `AudioEnhancer`: instead of the original's
//! file stems it returns in-memory stems at 48 kHz stereo:
//!
//! - [`EnhanceStems::voice`]: the centre-band voice after spectral-
//!   subtraction denoise (stationary-noise profile from the quietest frames)
//!   and a 100 Hz–9 kHz voice band-pass;
//! - [`EnhanceStems::polished`]: the voice put through an approximate fixed
//!   5-section EQ chain shaped after the original's
//!   `AudioEnhancer.equalizer` (500 Hz / 1.4 kHz / 3.2 kHz peaks and a 7 kHz
//!   high shelf; no adaptive brightness taming), a light compressor /
//!   downward expander for evened words and eased room tails, and a −1 dBTP
//!   limiter;
//! - [`EnhanceStems::rest`] (`background`): the original minus the isolated
//!   voice, i.e. everything else.
//!
//! [`EnhanceStems::voice_isolation_mix`] mirrors `VoiceIsolation.mix`: the
//! polished voice at full level plus the rest at `1 − amount/100`.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::eq::Biquad;
use crate::fade::db_to_linear;
use crate::limiter::{AlignedLimiter, limit_aligned};

/// Analysis frame size and hop for the STFT (75 % overlap, Hann window).
const N: usize = 1024;
const HOP: usize = 256;
/// How many of the quietest frames form the stationary noise profile.
const RESERVOIR: usize = 32;
/// Spectral-subtraction oversubtraction and gain floor.
const OVER_SUBTRACT: f32 = 1.6;
const GAIN_FLOOR: f32 = 0.08;

/// The three outputs of the enhancer for one clip (all 48 kHz interleaved
/// stereo, the same length as the input).
#[derive(Clone, Debug, PartialEq)]
pub struct EnhanceStems {
    /// The denoised voice on its own (100 Hz–9 kHz band).
    pub voice: Vec<f32>,
    /// The voice polished: approximate fixed 5-section EQ chain, light
    /// dynamics, −1 dBTP limiter.
    pub polished: Vec<f32>,
    /// Everything else: the original minus the isolated voice.
    pub rest: Vec<f32>,
}

impl EnhanceStems {
    /// Length in frames (the input's length).
    pub fn frames(&self) -> usize {
        self.voice.len() / 2
    }

    /// A linear mix of the three outputs: `voice`, `polish` and `background`
    /// are gains (1.0 = full).
    pub fn mix(&self, voice: f64, polish: f64, background: f64) -> Vec<f32> {
        let n = self.voice.len();
        let mut out = vec![0.0_f32; n];
        for i in 0..n {
            out[i] = (f64::from(self.voice[i]) * voice
                + f64::from(self.polished[i]) * polish
                + f64::from(self.rest[i]) * background) as f32;
        }
        out
    }

    /// The original `VoiceIsolation.mix`: the polished voice at 1, the rest
    /// at `1 − clamp(amount, 0, 100)/100`.
    pub fn voice_isolation_mix(&self, amount: f64) -> Vec<f32> {
        let amount = amount.clamp(0.0, 100.0) / 100.0;
        self.mix(0.0, 1.0, 1.0 - amount)
    }
}

/// A short-time Fourier transform helper over padded interleaved stereo.
struct Stft {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    frames: usize,
}

impl Stft {
    fn new(len: usize) -> Stft {
        let mut planner = FftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(N);
        let inverse = planner.plan_fft_inverse(N);
        let window: Vec<f32> = (0..N)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N as f64).cos() as f32)
            .collect();
        // Pad one full window each side so every original sample is covered
        // by a full overlap of Hann windows.
        let padded_len = len + 2 * N;
        let frames = if padded_len >= N {
            (padded_len - N) / HOP + 1
        } else {
            0
        };
        Stft {
            forward,
            inverse,
            window,
            frames,
        }
    }

    fn reconstruct_len(&self) -> usize {
        if self.frames == 0 {
            0
        } else {
            (self.frames - 1) * HOP + N
        }
    }
}

fn windowed_mono(input: &[f32], stft: &Stft, frame: usize, buffer: &mut [Complex32]) {
    let start = frame * HOP;
    for i in 0..N {
        let index = start + i;
        let sample = if index < input.len() {
            input[index]
        } else {
            0.0
        };
        buffer[i] = Complex32::new(sample * stft.window[i], 0.0);
    }
}

fn pad_interleaved(samples: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let frames = samples.len() / 2;
    let mut left = vec![0.0_f32; frames + 2 * N];
    let mut right = vec![0.0_f32; frames + 2 * N];
    for i in 0..frames {
        left[N + i] = samples[i * 2];
        right[N + i] = samples[i * 2 + 1];
    }
    (left, right)
}

/// The stationary noise profile: average power per bin over the quietest
/// frames (by mid-channel frame energy), like the original's hiss estimate
/// from the quietest 15 % of stretches.
fn noise_profile(left: &[f32], right: &[f32], stft: &Stft) -> Vec<f32> {
    let bins = N / 2 + 1;
    let mut reservoir: Vec<(f32, Vec<f32>)> = Vec::with_capacity(RESERVOIR);
    let mut mid = vec![Complex32::new(0.0, 0.0); N];
    for frame in 0..stft.frames {
        let start = frame * HOP;
        for i in 0..N {
            let index = start + i;
            let m = if index < left.len() && index < right.len() {
                (left[index] + right[index]) * 0.5
            } else {
                0.0
            };
            mid[i] = Complex32::new(m * stft.window[i], 0.0);
        }
        stft.forward.process(&mut mid);
        let mut power = vec![0.0_f32; bins];
        let mut energy = 0.0_f32;
        for k in 0..bins {
            power[k] = mid[k].norm_sqr();
            energy += power[k];
        }
        if reservoir.len() < RESERVOIR {
            reservoir.push((energy, power));
        } else {
            let (worst_index, worst_energy) = reservoir.iter().enumerate().fold(
                (0usize, f32::NEG_INFINITY),
                |best, (i, (e, _))| {
                    if *e > best.1 { (i, *e) } else { best }
                },
            );
            if energy < worst_energy {
                reservoir[worst_index] = (energy, power);
            }
        }
    }
    let mut noise = vec![0.0_f32; bins];
    if !reservoir.is_empty() {
        for (_, power) in &reservoir {
            for (dst, p) in noise.iter_mut().zip(power) {
                *dst += *p;
            }
        }
        let count = reservoir.len() as f32;
        for value in &mut noise {
            *value /= count;
        }
    }
    noise
}

/// The isolated, denoised voice: shared spectral mask from the mid channel
/// applied to both channels (so stereo placement of the voice is kept),
/// then the 100 Hz–9 kHz voice band.
fn isolate_voice(samples: &[f32]) -> Vec<f32> {
    let frames = samples.len() / 2;
    if frames == 0 {
        return Vec::new();
    }
    let (left, right) = pad_interleaved(samples);
    let stft = Stft::new(frames);
    let out_len = stft.reconstruct_len();
    let noise = noise_profile(&left, &right, &stft);
    let bins = N / 2 + 1;

    let mut acc_l = vec![0.0_f32; out_len];
    let mut acc_r = vec![0.0_f32; out_len];
    let mut weight = vec![0.0_f32; out_len];
    let mut prev_gain = vec![1.0_f32; bins];
    let mut spec_l = vec![Complex32::new(0.0, 0.0); N];
    let mut spec_r = vec![Complex32::new(0.0, 0.0); N];
    let mut gain = vec![1.0_f32; bins];

    for frame in 0..stft.frames {
        windowed_mono(&left, &stft, frame, &mut spec_l);
        windowed_mono(&right, &stft, frame, &mut spec_r);
        stft.forward.process(&mut spec_l);
        stft.forward.process(&mut spec_r);
        // Raw mask from the mid power against the noise profile.
        let mut raw = vec![0.0_f32; bins];
        for k in 0..bins {
            let mid = (spec_l[k] + spec_r[k]) * 0.5;
            let power = mid.norm_sqr();
            let n = noise[k] * OVER_SUBTRACT;
            raw[k] = if power > 0.0 {
                ((power - n) / power).clamp(GAIN_FLOOR, 1.0)
            } else {
                GAIN_FLOOR
            };
        }
        // Smooth over neighbouring bins and over time.
        for k in 0..bins {
            let lo = k.saturating_sub(1);
            let hi = (k + 1).min(bins - 1);
            let smooth = (raw[lo] + raw[k] + raw[hi]) / 3.0;
            let g = 0.5 * prev_gain[k] + 0.5 * smooth;
            gain[k] = g;
            prev_gain[k] = g;
        }
        // Apply the mask symmetrically over the full spectrum.
        for k in 0..bins {
            spec_l[k] *= gain[k];
            spec_r[k] *= gain[k];
            if k > 0 && k < N / 2 {
                spec_l[N - k] *= gain[k];
                spec_r[N - k] *= gain[k];
            }
        }
        stft.inverse.process(&mut spec_l);
        stft.inverse.process(&mut spec_r);
        let scale = 1.0 / N as f32;
        let start = frame * HOP;
        for i in 0..N {
            let w = stft.window[i];
            let index = start + i;
            if index < out_len {
                acc_l[index] += spec_l[i].re * scale * w;
                acc_r[index] += spec_r[i].re * scale * w;
                weight[index] += w * w;
            }
        }
    }

    let mut voice = vec![0.0_f32; frames * 2];
    for i in 0..frames {
        let index = N + i;
        let w = weight[index];
        if w > 1e-4 {
            voice[i * 2] = acc_l[index] / w;
            voice[i * 2 + 1] = acc_r[index] / w;
        }
    }
    // Voice band: cut rumble below 100 Hz and hiss above 9 kHz.
    let high_pass = Biquad::high_pass(100.0, 0.7, 48_000.0);
    let low_pass = Biquad::low_pass(9000.0, 0.7, 48_000.0);
    let mut state = [(0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64); 2];
    for frame in 0..frames {
        for ch in 0..2 {
            let x = f64::from(voice[frame * 2 + ch]);
            let (z1, z2, z3, z4) = &mut state[ch];
            let y = low_pass.step(high_pass.step(x, z1, z2), z3, z4);
            voice[frame * 2 + ch] = y as f32;
        }
    }
    voice
}

/// The polish: an approximate fixed 5-section EQ chain after the original's
/// `AudioEnhancer.equalizer` shape, a light compressor
/// with a downward expander for room tails, and a −1 dBTP limiter.
fn polish(voice: &[f32]) -> Vec<f32> {
    let frames = voice.len() / 2;
    if frames == 0 {
        return Vec::new();
    }
    // Tone: an approximate fixed 5-section chain after the original's
    // AudioEnhancer.equalizer shape (100 Hz high-pass, lifts at 500 / 1.4k /
    // 3.2k, high shelf at 7k); the original's adaptive brightness taming is
    // not modelled.
    let chain = [
        Biquad::high_pass(100.0, 0.7, 48_000.0),
        Biquad::bell(500.0, 2.5, 1.0, 48_000.0),
        Biquad::bell(1400.0, 5.5, 1.2, 48_000.0),
        Biquad::bell(3200.0, 4.0, 1.0, 48_000.0),
        Biquad::shelf(true, 7000.0, 4.0, 1.0, 48_000.0),
    ];
    let mut eq_state = [[(0.0_f64, 0.0_f64); 5]; 2];
    let mut toned = vec![0.0_f32; voice.len()];
    let mut sum_sq = 0.0_f64;
    for frame in 0..frames {
        for ch in 0..2 {
            let mut x = f64::from(voice[frame * 2 + ch]);
            for (s, biquad) in chain.iter().enumerate() {
                let (z1, z2) = &mut eq_state[ch][s];
                x = biquad.step(x, z1, z2);
            }
            if !x.is_finite() {
                x = 0.0;
            }
            toned[frame * 2 + ch] = x as f32;
            sum_sq += x * x;
        }
    }
    let rms_db = if sum_sq > 0.0 {
        (10.0 * (sum_sq / (frames * 2) as f64).log10()).max(-120.0)
    } else {
        return toned; // silence in, silence out
    };

    // Light dynamics: compress above the voice's usual level + 6 dB at 3:1,
    // ease quiet room tails down below level − 24 dB (expansion ratio 2),
    // with 4 ms attack / 120 ms release smoothing on the gain.
    let threshold_db = (rms_db + 6.0).min(0.0);
    let expand_db = rms_db - 24.0;
    let ratio = 3.0_f64;
    let attack = (-1.0_f64 / (0.004 * 48_000.0)).exp();
    let release = (-1.0_f64 / (0.12 * 48_000.0)).exp();
    let mut follow_power = 0.0_f64;
    let mut gain_db = 0.0_f64;
    let mut out = vec![0.0_f32; toned.len()];
    for frame in 0..frames {
        let mut level_power = 0.0_f64;
        for ch in 0..2 {
            let x = f64::from(toned[frame * 2 + ch]);
            level_power += x * x;
        }
        level_power *= 0.5;
        follow_power = if level_power > follow_power {
            level_power + (follow_power - level_power) * attack
        } else {
            level_power + (follow_power - level_power) * release
        };
        let level_db = if follow_power > 0.0 {
            (10.0 * follow_power.log10()).max(-120.0)
        } else {
            -120.0
        };
        let target_db = if level_db > threshold_db {
            (threshold_db - level_db) * (1.0 - 1.0 / ratio)
        } else if level_db < expand_db {
            // Downward expansion (ratio 2): dB below the expansion
            // threshold are reduced by half — quiet room tails ease down.
            (level_db - expand_db) * 0.5
        } else {
            0.0
        };
        gain_db = if target_db < gain_db {
            target_db + (gain_db - target_db) * attack
        } else {
            target_db + (gain_db - target_db) * release
        };
        let g = db_to_linear(gain_db) as f32;
        out[frame * 2] = toned[frame * 2] * g;
        out[frame * 2 + 1] = toned[frame * 2 + 1] * g;
    }
    limit_aligned(-1.0, &out)
}

/// Splits 48 kHz interleaved stereo `samples` into the enhanced stems.
/// Silent or empty input yields zero stems.
pub fn enhance_stems(samples: &[f32]) -> EnhanceStems {
    let frames = samples.len() / 2;
    if frames == 0 {
        return EnhanceStems {
            voice: Vec::new(),
            polished: Vec::new(),
            rest: Vec::new(),
        };
    }
    let voice = isolate_voice(samples);
    if voice.iter().all(|v| *v == 0.0) || voice.iter().any(|v| !v.is_finite()) {
        let zeros = vec![0.0_f32; frames * 2];
        return EnhanceStems {
            voice: zeros.clone(),
            polished: zeros.clone(),
            rest: zeros,
        };
    }
    let polished = polish(&voice);
    let mut rest = vec![0.0_f32; frames * 2];
    for i in 0..frames * 2 {
        rest[i] = samples[i] - voice[i];
    }
    EnhanceStems {
        voice,
        polished,
        rest,
    }
}

/// The one-call substitute for an enhanced clip: voice isolation at
/// `amount` (0…100), matching `VoiceIsolation.mix`.
pub fn mix_voice_isolation(samples: &[f32], amount: f64) -> Vec<f32> {
    enhance_stems(samples).voice_isolation_mix(amount)
}

/// The level of each of the analyser's seven octave bands, in dB against
/// 1 kHz, measured over frames where the voice is speaking
/// (`AudioEnhancer.bandCentres` / `subtract`'s spectrum probe).
pub fn band_profile(voice: &[f32]) -> [f64; 7] {
    const CENTRES: [f64; 7] = [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];
    let frames = voice.len() / 2;
    let mut energy = [0.0_f64; 7];
    if frames == 0 {
        return energy;
    }
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(4096);
    let window: Vec<f32> = (0..4096)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / 4096.0).cos() as f32)
        .collect();
    let mut buffer = vec![Complex32::new(0.0, 0.0); 4096];
    let hz = 48_000.0 / 4096.0;
    let mut start = 0usize;
    while start + 4096 <= frames {
        let mut power = 0.0_f64;
        for i in 0..4096 {
            let m = (voice[(start + i) * 2] + voice[(start + i) * 2 + 1]) * 0.5;
            buffer[i] = Complex32::new(m * window[i], 0.0);
            power += f64::from(m) * f64::from(m);
        }
        if power / 4096.0 > 1e-5 {
            fft.process(&mut buffer);
            for (k, centre) in CENTRES.iter().enumerate() {
                let lo = ((centre / std::f64::consts::SQRT_2 / hz) as usize).max(1);
                let hi = ((centre * std::f64::consts::SQRT_2 / hz) as usize).min(2047);
                if hi >= lo {
                    for value in &buffer[lo..=hi] {
                        energy[k] += f64::from(value.norm_sqr());
                    }
                }
            }
        }
        start += 2048;
    }
    let reference = if energy[3] > 0.0 { energy[3] } else { 1.0 };
    let mut out = [0.0_f64; 7];
    for (i, e) in energy.iter().enumerate() {
        out[i] = if *e > 0.0 {
            10.0 * (e / reference).log10()
        } else {
            0.0
        };
    }
    out
}

// ---------------------------------------------------------------------------
// Streaming voice isolation (issue 21).
//
// `mix_voice_isolation` works on one whole clip buffer: the noise profile
// is the average of the quietest frames anywhere in the clip, and the
// polish dynamics use the clip's overall level. A long or compressed export
// clip must not be decoded whole into memory, so the same arithmetic is
// split into three passes over a re-readable source (each pass feeds any
// chunking of the clip's stereo 48 kHz samples, in order):
//
// 1. [`NoiseProfiler`] -> [`NoiseProfile`]: the STFT frames' mid-channel
//    power, keeping only the quietest [`RESERVOIR`] frames.
// 2. [`VoiceLevelAnalyzer`] -> [`VoiceLevel`]: the noise-masked STFT voice
//    through the polish EQ chain, accumulating the level (and whether the
//    clip is silent, which makes the whole output silence).
// 3. [`VoiceIsolationMixer`]: the same voice, then the polish dynamics and
//    limiter, mixed with `original - voice` at the requested amount.
//
// The passes run the same operations in the same order on the same values
// as the whole-clip functions, so the streamed output is bit-identical to
// `mix_voice_isolation` (checked by the `streaming_*` tests below).
// ---------------------------------------------------------------------------

/// A clip's stationary noise profile (see [`NoiseProfiler`]).
#[derive(Clone, Debug)]
pub struct NoiseProfile {
    noise: Vec<f32>,
    total_frames: usize,
}

impl NoiseProfile {
    /// The clip length in frames the profile was computed for.
    pub fn frames(&self) -> usize {
        self.total_frames
    }
}

/// A rolling stereo input window for the STFT frames, one frame at a time.
/// STFT frame `f` reads original samples `[f*HOP - N, f*HOP)`; samples
/// outside `[0, total)` are zero (the whole-clip functions' padding).
struct StreamStft {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    total_frames: usize,
    stft_frames: usize,
    next_frame: usize,
    input_base: usize,
    /// Read cursor into `input` (samples): frames are dropped by moving the
    /// cursor and compacting occasionally instead of draining the whole
    /// buffer on every STFT frame.
    input_head: usize,
    input: Vec<f32>,
}

impl StreamStft {
    fn new(total_frames: usize) -> StreamStft {
        let stft = Stft::new(total_frames);
        StreamStft {
            forward: stft.forward,
            inverse: stft.inverse,
            window: stft.window,
            total_frames,
            stft_frames: stft.frames,
            next_frame: 0,
            input_base: 0,
            input_head: 0,
            input: Vec::new(),
        }
    }

    fn pushed_end(&self) -> usize {
        self.input_base + (self.input.len() - self.input_head) / 2
    }

    fn push(&mut self, samples: &[f32]) {
        self.input.extend_from_slice(samples);
    }

    /// Original sample `orig` (frame index relative to the clip start) of
    /// channel `ch`; zero outside the clip or beyond what was pushed yet.
    fn sample(&self, orig: isize, ch: usize) -> f32 {
        if orig < 0 {
            return 0.0;
        }
        let frame = orig as usize;
        if frame >= self.total_frames || frame < self.input_base {
            return 0.0;
        }
        self.input
            .get(self.input_head + (frame - self.input_base) * 2 + ch)
            .copied()
            .unwrap_or(0.0)
    }

    /// Drops the input samples no later frame can read.
    fn drop_consumed(&mut self) {
        let next_start = (self.next_frame * HOP).saturating_sub(N);
        let keep_from = next_start.min(self.pushed_end()).max(self.input_base);
        if keep_from > self.input_base {
            let advance = (keep_from - self.input_base) * 2;
            self.input_head += advance;
            self.input_base = keep_from;
            if self.input_head >= self.input.len() {
                self.input.clear();
                self.input_head = 0;
            } else if self.input_head >= 8192 && self.input_head * 2 >= self.input.len() {
                self.input.drain(..self.input_head);
                self.input_head = 0;
            }
        }
    }
}

/// Pass 1: builds the stationary noise profile of a clip streamed in
/// chunks — the same reservoir of the quietest STFT frames as
/// `noise_profile`.
pub struct NoiseProfiler {
    stft: StreamStft,
    reservoir: Vec<(f32, Vec<f32>)>,
    mid: Vec<Complex32>,
}

impl NoiseProfiler {
    /// Starts a profile for a clip of `frames` frames (48 kHz stereo).
    pub fn new(frames: usize) -> NoiseProfiler {
        NoiseProfiler {
            stft: StreamStft::new(frames),
            reservoir: Vec::with_capacity(RESERVOIR),
            mid: vec![Complex32::new(0.0, 0.0); N],
        }
    }

    /// Feeds the next original clip samples (interleaved stereo, any chunk
    /// size that is a whole number of frames).
    pub fn push(&mut self, samples: &[f32]) {
        self.stft.push(samples);
        self.advance(false);
    }

    /// Ends the clip and returns the profile.
    pub fn finish(mut self) -> NoiseProfile {
        self.advance(true);
        let bins = N / 2 + 1;
        let mut noise = vec![0.0_f32; bins];
        if !self.reservoir.is_empty() {
            for (_, power) in &self.reservoir {
                for (dst, p) in noise.iter_mut().zip(power) {
                    *dst += *p;
                }
            }
            let count = self.reservoir.len() as f32;
            for value in &mut noise {
                *value /= count;
            }
        }
        NoiseProfile {
            noise,
            total_frames: self.stft.total_frames,
        }
    }

    fn advance(&mut self, flush: bool) {
        let bins = N / 2 + 1;
        while self.stft.next_frame < self.stft.stft_frames {
            let frame = self.stft.next_frame;
            if !flush && frame * HOP > self.stft.pushed_end() {
                break;
            }
            for i in 0..N {
                let orig = (frame * HOP) as isize - N as isize + i as isize;
                let mid = (self.stft.sample(orig, 0) + self.stft.sample(orig, 1)) * 0.5;
                self.mid[i] = Complex32::new(mid * self.stft.window[i], 0.0);
            }
            self.stft.forward.process(&mut self.mid);
            let mut power = vec![0.0_f32; bins];
            let mut energy = 0.0_f32;
            for k in 0..bins {
                power[k] = self.mid[k].norm_sqr();
                energy += power[k];
            }
            if self.reservoir.len() < RESERVOIR {
                self.reservoir.push((energy, power));
            } else {
                let (worst_index, worst_energy) = self.reservoir.iter().enumerate().fold(
                    (0usize, f32::NEG_INFINITY),
                    |best, (i, (e, _))| {
                        if *e > best.1 { (i, *e) } else { best }
                    },
                );
                if energy < worst_energy {
                    self.reservoir[worst_index] = (energy, power);
                }
            }
            self.stft.next_frame += 1;
            self.stft.drop_consumed();
        }
    }
}

/// The polish EQ chain applied per channel, streaming: exactly the tone
/// stage of `polish` (5 biquads, non-finite values zeroed).
struct PolishChain {
    chain: [Biquad; 5],
    state: [[(f64, f64); 5]; 2],
}

impl PolishChain {
    fn new() -> PolishChain {
        PolishChain {
            chain: [
                Biquad::high_pass(100.0, 0.7, 48_000.0),
                Biquad::bell(500.0, 2.5, 1.0, 48_000.0),
                Biquad::bell(1400.0, 5.5, 1.2, 48_000.0),
                Biquad::bell(3200.0, 4.0, 1.0, 48_000.0),
                Biquad::shelf(true, 7000.0, 4.0, 1.0, 48_000.0),
            ],
            state: [[(0.0, 0.0); 5]; 2],
        }
    }

    /// One voice sample of channel `ch`: returns the `toned` f32 written to
    /// the whole-buffer `toned` array and the f64 value `polish` sums into
    /// `sum_sq` (before the f32 cast).
    fn step(&mut self, ch: usize, sample: f32) -> (f32, f64) {
        let mut x = f64::from(sample);
        for (s, biquad) in self.chain.iter().enumerate() {
            let (z1, z2) = &mut self.state[ch][s];
            x = biquad.step(x, z1, z2);
        }
        if !x.is_finite() {
            x = 0.0;
        }
        (x as f32, x)
    }
}

/// Streams the noise-masked voice (`isolate_voice`) a chunk at a time and
/// hands out `(original_l, original_r, voice_l, voice_r)` frames in order.
struct VoicePipeline {
    stft: StreamStft,
    noise: Vec<f32>,
    prev_gain: Vec<f32>,
    gain: Vec<f32>,
    spec_l: Vec<Complex32>,
    spec_r: Vec<Complex32>,
    raw: Vec<f32>,
    acc_l: Vec<f32>,
    acc_r: Vec<f32>,
    weight: Vec<f32>,
    acc_base: usize,
    high_pass: Biquad,
    low_pass: Biquad,
    band_state: [(f64, f64, f64, f64); 2],
    /// Pushed original samples not yet paired with their voice output.
    orig: Vec<f32>,
    orig_head: usize,
    orig_base: usize,
    emitted: usize,
}

impl VoicePipeline {
    fn new(profile: &NoiseProfile) -> VoicePipeline {
        let bins = N / 2 + 1;
        VoicePipeline {
            stft: StreamStft::new(profile.total_frames),
            noise: profile.noise.clone(),
            prev_gain: vec![1.0_f32; bins],
            gain: vec![1.0_f32; bins],
            spec_l: vec![Complex32::new(0.0, 0.0); N],
            spec_r: vec![Complex32::new(0.0, 0.0); N],
            raw: vec![0.0_f32; bins],
            acc_l: Vec::new(),
            acc_r: Vec::new(),
            weight: Vec::new(),
            acc_base: 0,
            high_pass: Biquad::high_pass(100.0, 0.7, 48_000.0),
            low_pass: Biquad::low_pass(9000.0, 0.7, 48_000.0),
            band_state: [(0.0, 0.0, 0.0, 0.0); 2],
            orig: Vec::new(),
            orig_head: 0,
            orig_base: 0,
            emitted: 0,
        }
    }

    fn push(&mut self, samples: &[f32], on_frame: &mut dyn FnMut(f32, f32, f32, f32)) {
        self.orig.extend_from_slice(samples);
        self.stft.push(samples);
        self.advance(false, on_frame);
    }

    fn finish(mut self, on_frame: &mut dyn FnMut(f32, f32, f32, f32)) {
        self.advance(true, on_frame);
        debug_assert_eq!(self.emitted, self.stft.total_frames);
    }

    fn advance(&mut self, flush: bool, on_frame: &mut dyn FnMut(f32, f32, f32, f32)) {
        let bins = N / 2 + 1;
        while self.stft.next_frame < self.stft.stft_frames {
            let frame = self.stft.next_frame;
            if !flush && frame * HOP > self.stft.pushed_end() {
                break;
            }
            for i in 0..N {
                let orig = (frame * HOP) as isize - N as isize + i as isize;
                let window = self.stft.window[i];
                self.spec_l[i] = Complex32::new(self.stft.sample(orig, 0) * window, 0.0);
                self.spec_r[i] = Complex32::new(self.stft.sample(orig, 1) * window, 0.0);
            }
            self.stft.forward.process(&mut self.spec_l);
            self.stft.forward.process(&mut self.spec_r);
            // Raw mask from the mid power against the noise profile.
            for k in 0..bins {
                let mid = (self.spec_l[k] + self.spec_r[k]) * 0.5;
                let power = mid.norm_sqr();
                let n = self.noise[k] * OVER_SUBTRACT;
                self.raw[k] = if power > 0.0 {
                    ((power - n) / power).clamp(GAIN_FLOOR, 1.0)
                } else {
                    GAIN_FLOOR
                };
            }
            // Smooth over neighbouring bins and over time.
            for k in 0..bins {
                let lo = k.saturating_sub(1);
                let hi = (k + 1).min(bins - 1);
                let smooth = (self.raw[lo] + self.raw[k] + self.raw[hi]) / 3.0;
                let g = 0.5 * self.prev_gain[k] + 0.5 * smooth;
                self.gain[k] = g;
                self.prev_gain[k] = g;
            }
            // Apply the mask symmetrically over the full spectrum.
            for k in 0..bins {
                self.spec_l[k] *= self.gain[k];
                self.spec_r[k] *= self.gain[k];
                if k > 0 && k < N / 2 {
                    self.spec_l[N - k] *= self.gain[k];
                    self.spec_r[N - k] *= self.gain[k];
                }
            }
            self.stft.inverse.process(&mut self.spec_l);
            self.stft.inverse.process(&mut self.spec_r);
            debug_assert_eq!(self.acc_base, frame * HOP);
            if self.acc_l.len() < N {
                self.acc_l.resize(N, 0.0);
                self.acc_r.resize(N, 0.0);
                self.weight.resize(N, 0.0);
            }
            let scale = 1.0 / N as f32;
            for i in 0..N {
                let w = self.stft.window[i];
                self.acc_l[i] += self.spec_l[i].re * scale * w;
                self.acc_r[i] += self.spec_r[i].re * scale * w;
                self.weight[i] += w * w;
            }
            // Padded indices below (frame + 1) * HOP can no longer receive
            // contributions: emit the original samples they cover.
            for j in 0..HOP {
                let padded = self.acc_base + j;
                let orig = padded as isize - N as isize;
                if orig >= 0 && (orig as usize) < self.stft.total_frames {
                    let w = self.weight[j];
                    let (vl, vr) = if w > 1e-4 {
                        (self.acc_l[j] / w, self.acc_r[j] / w)
                    } else {
                        (0.0, 0.0)
                    };
                    let xl = f64::from(vl);
                    let (zl1, zl2, zl3, zl4) = &mut self.band_state[0];
                    let vl = self
                        .low_pass
                        .step(self.high_pass.step(xl, zl1, zl2), zl3, zl4)
                        as f32;
                    let xr = f64::from(vr);
                    let (zr1, zr2, zr3, zr4) = &mut self.band_state[1];
                    let vr = self
                        .low_pass
                        .step(self.high_pass.step(xr, zr1, zr2), zr3, zr4)
                        as f32;
                    let frame_index = orig as usize;
                    debug_assert_eq!(frame_index, self.orig_base);
                    let head = self.orig_head;
                    let ol = self.orig.get(head).copied().unwrap_or(0.0);
                    let or = self.orig.get(head + 1).copied().unwrap_or(0.0);
                    self.orig_head += 2;
                    self.orig_base += 1;
                    if self.orig_head >= 8192 {
                        self.orig.drain(..self.orig_head);
                        self.orig_head = 0;
                    }
                    self.emitted += 1;
                    on_frame(ol, or, vl, vr);
                }
            }
            self.acc_l.drain(..HOP);
            self.acc_r.drain(..HOP);
            self.weight.drain(..HOP);
            self.acc_base += HOP;
            self.stft.next_frame += 1;
            self.stft.drop_consumed();
        }
    }
}

/// The level measurement pass 3 needs (see [`VoiceLevelAnalyzer`]).
#[derive(Clone, Debug)]
pub struct VoiceLevel {
    rms_db: Option<f64>,
    degenerate: bool,
    total_frames: usize,
}

impl VoiceLevel {
    /// The clip length in frames.
    pub fn frames(&self) -> usize {
        self.total_frames
    }

    /// Whether the voice stem is silent or non-finite: the whole output is
    /// silence (as in `enhance_stems`).
    pub fn is_degenerate(&self) -> bool {
        self.degenerate
    }
}

/// Pass 2: streams the clip and measures what `polish` needs from the
/// whole voice stem — its EQ'd level and whether the stem is degenerate.
pub struct VoiceLevelAnalyzer {
    pipeline: VoicePipeline,
    eq: PolishChain,
    sum_sq: f64,
    any_nonzero: bool,
    all_finite: bool,
    total_frames: usize,
}

impl VoiceLevelAnalyzer {
    /// Starts pass 2 for the clip `profile` describes.
    pub fn new(profile: &NoiseProfile) -> VoiceLevelAnalyzer {
        VoiceLevelAnalyzer {
            pipeline: VoicePipeline::new(profile),
            eq: PolishChain::new(),
            sum_sq: 0.0,
            any_nonzero: false,
            all_finite: true,
            total_frames: profile.total_frames,
        }
    }

    /// Feeds the next original clip samples (the same clip, in order).
    pub fn push(&mut self, samples: &[f32]) {
        let eq = &mut self.eq;
        let sum_sq = &mut self.sum_sq;
        let any_nonzero = &mut self.any_nonzero;
        let all_finite = &mut self.all_finite;
        self.pipeline.push(samples, &mut |_ol, _or, vl, vr| {
            for (ch, voice) in [vl, vr].into_iter().enumerate() {
                *any_nonzero |= voice != 0.0;
                *all_finite &= voice.is_finite();
                let (_, x) = eq.step(ch, voice);
                *sum_sq += x * x;
            }
        });
    }

    /// Ends the clip and returns the measured level.
    pub fn finish(mut self) -> VoiceLevel {
        let eq = &mut self.eq;
        let sum_sq = &mut self.sum_sq;
        let any_nonzero = &mut self.any_nonzero;
        let all_finite = &mut self.all_finite;
        self.pipeline.finish(&mut |_ol, _or, vl, vr| {
            for (ch, voice) in [vl, vr].into_iter().enumerate() {
                *any_nonzero |= voice != 0.0;
                *all_finite &= voice.is_finite();
                let (_, x) = eq.step(ch, voice);
                *sum_sq += x * x;
            }
        });
        let rms_db = if self.sum_sq > 0.0 {
            Some((10.0 * (self.sum_sq / (self.total_frames * 2) as f64).log10()).max(-120.0))
        } else {
            None
        };
        VoiceLevel {
            rms_db,
            degenerate: !self.any_nonzero || !self.all_finite,
            total_frames: self.total_frames,
        }
    }
}

/// The polish dynamics state (thresholds from the clip's level).
struct Dynamics {
    threshold_db: f64,
    expand_db: f64,
    ratio: f64,
    attack: f64,
    release: f64,
    follow_power: f64,
    gain_db: f64,
}

impl Dynamics {
    fn new(rms_db: f64) -> Dynamics {
        Dynamics {
            threshold_db: (rms_db + 6.0).min(0.0),
            expand_db: rms_db - 24.0,
            ratio: 3.0,
            attack: (-1.0_f64 / (0.004 * 48_000.0)).exp(),
            release: (-1.0_f64 / (0.12 * 48_000.0)).exp(),
            follow_power: 0.0,
            gain_db: 0.0,
        }
    }

    /// One stereo frame of `toned` -> the polished frame (before limiting).
    fn process(&mut self, left: f32, right: f32) -> (f32, f32) {
        let mut level_power = 0.0_f64;
        for x in [left, right] {
            let x = f64::from(x);
            level_power += x * x;
        }
        level_power *= 0.5;
        self.follow_power = if level_power > self.follow_power {
            level_power + (self.follow_power - level_power) * self.attack
        } else {
            level_power + (self.follow_power - level_power) * self.release
        };
        let level_db = if self.follow_power > 0.0 {
            (10.0 * self.follow_power.log10()).max(-120.0)
        } else {
            -120.0
        };
        let target_db = if level_db > self.threshold_db {
            (self.threshold_db - level_db) * (1.0 - 1.0 / self.ratio)
        } else if level_db < self.expand_db {
            (level_db - self.expand_db) * 0.5
        } else {
            0.0
        };
        self.gain_db = if target_db < self.gain_db {
            target_db + (self.gain_db - target_db) * self.attack
        } else {
            target_db + (self.gain_db - target_db) * self.release
        };
        let g = db_to_linear(self.gain_db) as f32;
        (left * g, right * g)
    }
}

/// The polish/limit/mix stage of pass 3.
struct MixStage {
    eq: PolishChain,
    dynamics: Option<Dynamics>,
    limiter: Option<AlignedLimiter>,
    lim_in: Vec<f32>,
    pending: Vec<(f32, f32, f32, f32)>,
    pending_head: usize,
    bg: f64,
}

impl MixStage {
    fn mix_frame(
        &self,
        original: (f32, f32),
        voice: (f32, f32),
        polished: (f32, f32),
        out: &mut Vec<f32>,
    ) {
        // `EnhanceStems::voice_isolation_mix` = mix(0.0, 1.0, bg):
        // voice*0.0 + polished*1.0 + (original - voice)*bg, in f64.
        let rest_l = original.0 - voice.0;
        let rest_r = original.1 - voice.1;
        let l = (f64::from(voice.0) * 0.0
            + f64::from(polished.0) * 1.0
            + f64::from(rest_l) * self.bg) as f32;
        let r = (f64::from(voice.1) * 0.0
            + f64::from(polished.1) * 1.0
            + f64::from(rest_r) * self.bg) as f32;
        out.push(l);
        out.push(r);
    }

    fn flush_limiter(&mut self, out: &mut Vec<f32>) {
        if self.lim_in.is_empty() {
            return;
        }
        let chunk = std::mem::take(&mut self.lim_in);
        let limited = self
            .limiter
            .as_mut()
            .expect("limiter exists with dynamics")
            .push(&chunk);
        self.lim_in = Vec::with_capacity(chunk.capacity().max(8192));
        self.mix_limited(&limited, out);
    }

    fn mix_limited(&mut self, limited: &[f32], out: &mut Vec<f32>) {
        for frame in limited.as_chunks::<2>().0 {
            let (ol, or, vl, vr) = self.pending[self.pending_head];
            self.pending_head += 1;
            self.mix_frame((ol, or), (vl, vr), (frame[0], frame[1]), out);
        }
        if self.pending_head >= 8192 {
            self.pending.drain(..self.pending_head);
            self.pending_head = 0;
        }
    }

    fn frame(&mut self, ol: f32, or: f32, vl: f32, vr: f32, out: &mut Vec<f32>) {
        let (tl, _) = self.eq.step(0, vl);
        let (tr, _) = self.eq.step(1, vr);
        match self.dynamics.as_mut() {
            Some(dynamics) => {
                let (pl, pr) = dynamics.process(tl, tr);
                self.pending.push((ol, or, vl, vr));
                self.lim_in.push(pl);
                self.lim_in.push(pr);
                if self.lim_in.len() / 2 >= 4096 {
                    self.flush_limiter(out);
                }
            }
            None => {
                // `polish` with no measurable level returns the EQ'd `toned`
                // (no dynamics, no limiter).
                self.mix_frame((ol, or), (vl, vr), (tl, tr), out);
            }
        }
    }
}

/// Pass 3: streams the original clip and returns the voice-isolation mix
/// (`mix_voice_isolation(original, amount)`) in order, a chunk at a time.
/// Output can lag the input by the limiter's look-ahead; `finish` returns
/// the rest, so the total is exactly the clip length.
pub struct VoiceIsolationMixer {
    pipeline: Option<VoicePipeline>,
    stage: MixStage,
    total_frames: usize,
    emitted_frames: usize,
}

impl VoiceIsolationMixer {
    /// Starts pass 3 with the profile and level from passes 1 and 2 and the
    /// isolation `amount` (0…100, as [`mix_voice_isolation`]).
    pub fn new(profile: &NoiseProfile, level: &VoiceLevel, amount: f64) -> VoiceIsolationMixer {
        let bg = 1.0 - amount.clamp(0.0, 100.0) / 100.0;
        let degenerate = level.degenerate;
        let dynamics = level.rms_db.map(Dynamics::new);
        VoiceIsolationMixer {
            pipeline: if degenerate {
                None
            } else {
                Some(VoicePipeline::new(profile))
            },
            stage: MixStage {
                eq: PolishChain::new(),
                limiter: dynamics.as_ref().map(|_| AlignedLimiter::new(-1.0)),
                dynamics,
                lim_in: Vec::new(),
                pending: Vec::new(),
                pending_head: 0,
                bg,
            },
            total_frames: profile.total_frames,
            emitted_frames: 0,
        }
    }

    /// Feeds the next original clip samples; returns the mixed frames that
    /// are complete now (interleaved stereo).
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        if self.pipeline.is_none() {
            self.emitted_frames += samples.len() / 2;
            return vec![0.0_f32; samples.len()];
        }
        let mut out = Vec::with_capacity(samples.len());
        {
            let stage = &mut self.stage;
            let out_ref = &mut out;
            self.pipeline
                .as_mut()
                .expect("checked above")
                .push(samples, &mut |ol, or, vl, vr| {
                    stage.frame(ol, or, vl, vr, out_ref);
                });
        }
        self.emitted_frames += out.len() / 2;
        out
    }

    /// Ends the clip and returns the remaining mixed frames.
    pub fn finish(mut self) -> Vec<f32> {
        let mut out = Vec::new();
        if self.pipeline.is_some() {
            {
                let stage = &mut self.stage;
                let out_ref = &mut out;
                let pipeline = self.pipeline.take().expect("checked above");
                pipeline.finish(&mut |ol, or, vl, vr| {
                    stage.frame(ol, or, vl, vr, out_ref);
                });
            }
            if self.stage.limiter.is_some() {
                self.stage.flush_limiter(&mut out);
                let tail = self
                    .stage
                    .limiter
                    .as_mut()
                    .expect("limiter exists")
                    .finish();
                self.stage.mix_limited(&tail, &mut out);
            }
        }
        self.emitted_frames += out.len() / 2;
        debug_assert_eq!(self.emitted_frames, self.total_frames);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const RATE: f64 = 48_000.0;

    /// Deterministic white-ish noise from a simple LCG (no rand dependency).
    fn noise(frames: usize, amplitude: f64, seed: u64) -> Vec<f32> {
        let mut state = seed;
        (0..frames * 2)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let unit = ((state >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0;
                (unit * amplitude) as f32
            })
            .collect()
    }

    /// Two seconds of "speech": 1 kHz + 2 kHz voiced bursts (0.4–0.9 s and
    /// 1.3–1.8 s) over continuous noise.
    fn voice_over_noise(noise_amp: f64) -> Vec<f32> {
        let frames = 2 * RATE as usize;
        let mut samples = noise(frames, noise_amp, 0x1234_5678);
        for (i, sample) in samples.iter_mut().enumerate() {
            let frame = i / 2;
            let t = frame as f64 / RATE;
            let speaking = (0.4..0.9).contains(&t) || (1.3..1.8).contains(&t);
            if speaking {
                let v = (2.0 * PI * 440.0 * t).sin() * 0.35
                    + (2.0 * PI * 880.0 * t).sin() * 0.2
                    + (2.0 * PI * 1760.0 * t).sin() * 0.1;
                *sample += v as f32;
            }
        }
        samples
    }

    fn rms_of(samples: &[f32], from_frame: usize, to_frame: usize) -> f64 {
        let slice = &samples[from_frame * 2..to_frame * 2];
        let sum: f64 = slice.iter().map(|v| f64::from(*v) * f64::from(*v)).sum();
        (sum / slice.len() as f64).sqrt()
    }

    #[test]
    fn denoise_cuts_steady_noise_in_pauses_and_keeps_the_voice() {
        let noisy = voice_over_noise(0.05);
        let stems = enhance_stems(&noisy);
        assert_eq!(stems.voice.len(), noisy.len());
        assert_eq!(stems.polished.len(), noisy.len());
        assert_eq!(stems.rest.len(), noisy.len());
        assert!(stems.voice.iter().all(|v| v.is_finite()));
        assert!(stems.polished.iter().all(|v| v.is_finite()));
        // Pause 0.0–0.3 s: the voice stem's noise is well below the input's.
        let pause_in = rms_of(&noisy, 0, (0.3 * RATE) as usize);
        let pause_out = rms_of(&stems.voice, 0, (0.3 * RATE) as usize);
        let cut_db = 20.0 * (pause_out / pause_in.max(1e-12)).log10();
        assert!(
            cut_db < -10.0,
            "pause noise only reduced {cut_db:.1} dB (in {pause_in:.4}, out {pause_out:.4})"
        );
        // Speaking stretch 0.5–0.8 s: most of the voice's energy survives.
        let voice_in = rms_of(&noisy, (0.5 * RATE) as usize, (0.8 * RATE) as usize);
        let voice_out = rms_of(&stems.voice, (0.5 * RATE) as usize, (0.8 * RATE) as usize);
        let keep_db = 20.0 * (voice_out / voice_in).log10();
        assert!(
            keep_db > -4.0,
            "voice kept only {keep_db:.1} dB (in {voice_in:.4}, out {voice_out:.4})"
        );
        assert!(keep_db < 6.0, "voice not blown up: {keep_db:.1} dB");
    }

    #[test]
    fn rest_is_original_minus_voice_and_mixes_linearly() {
        let noisy = voice_over_noise(0.03);
        let stems = enhance_stems(&noisy);
        let mut worst = 0.0_f32;
        for i in 0..noisy.len() {
            worst = worst.max((stems.rest[i] - (noisy[i] - stems.voice[i])).abs());
        }
        assert!(worst < 1e-5, "rest = original − voice (diff {worst})");
        // voice + rest reconstructs the original exactly.
        let rebuilt = stems.mix(1.0, 0.0, 1.0);
        let diff = rebuilt
            .iter()
            .zip(&noisy)
            .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(diff < 2e-5, "voice + rest = original (diff {diff})");
        // 100 % isolation plays the polished voice alone.
        let full = stems.voice_isolation_mix(100.0);
        let diff = full
            .iter()
            .zip(&stems.polished)
            .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(diff < 1e-6);
        // 0 % isolation is polished + rest.
        let none = stems.voice_isolation_mix(0.0);
        for i in 0..noisy.len() {
            let expected = stems.polished[i] + stems.rest[i];
            assert!((none[i] - expected).abs() < 1e-5);
        }
        // The polished stem stays within the −1 dBTP ceiling.
        let tp = crate::limiter::true_peak_db(&stems.polished, 2);
        assert!(tp <= -1.0 + 0.15, "polished true peak {tp} dBTP");
    }

    #[test]
    fn bandpass_cuts_low_rumble_from_the_voice_stem() {
        // 50 Hz hum plus the same noise bed.
        let frames = 2 * RATE as usize;
        let mut hum = noise(frames, 0.02, 42);
        for (i, sample) in hum.iter_mut().enumerate() {
            let t = (i / 2) as f64 / RATE;
            *sample += ((2.0 * PI * 50.0 * t).sin() * 0.4) as f32;
        }
        let stems = enhance_stems(&hum);
        // Correlation with a 50 Hz reference in the first 0.3 s: the voice
        // stem should hold far less of the hum than the input.
        let hum_power = |samples: &[f32], from: usize, to: usize| -> f64 {
            let mut sum = 0.0;
            let mut ref_power = 0.0;
            for frame in from..to {
                let t = frame as f64 / RATE;
                let reference = (2.0 * PI * 50.0 * t).sin();
                let mid = (f64::from(samples[frame * 2]) + f64::from(samples[frame * 2 + 1])) * 0.5;
                sum += mid * reference;
                ref_power += reference * reference;
            }
            sum / ref_power
        };
        let before = hum_power(&hum, 0, (0.3 * RATE) as usize).abs();
        let after = hum_power(&stems.voice, 0, (0.3 * RATE) as usize).abs();
        let cut_db = 20.0 * (after / before.max(1e-12)).log10();
        assert!(cut_db < -12.0, "50 Hz hum only cut {cut_db:.1} dB");
    }

    #[test]
    fn silence_and_empty_input_stay_silent() {
        assert!(enhance_stems(&[]).voice.is_empty());
        let silence = vec![0.0_f32; 2 * 48_000];
        let stems = enhance_stems(&silence);
        assert_eq!(stems.voice.len(), silence.len());
        assert!(stems.voice.iter().all(|v| *v == 0.0));
        assert!(stems.polished.iter().all(|v| *v == 0.0));
        assert!(stems.rest.iter().all(|v| *v == 0.0));
        let mixed = mix_voice_isolation(&silence, 100.0);
        assert!(mixed.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn quiet_passages_are_attenuated_by_the_expander() {
        // 5 s: 1.5 s of loud voice (1 kHz at 0.4), then 3.5 s of quiet room
        // tail 40 dB lower. The expander threshold is the overall RMS −24 dB;
        // the settled tail sits below it and must come out quieter relative
        // to the loud part than it went in (the downward-expansion gain is
        // real, not a no-op). The tail is measured in the last second so the
        // 120 ms release has fully settled after the loud stretch.
        let seconds = 5.0;
        let frames = (seconds * RATE) as usize;
        let loud_until = (1.5 * RATE) as usize;
        let mut voice = vec![0.0_f32; frames * 2];
        let quiet_amp = 0.4 * 10.0_f64.powf(-40.0 / 20.0);
        for frame in 0..frames {
            let t = frame as f64 / RATE;
            let amp = if frame < loud_until { 0.4 } else { quiet_amp };
            let v = ((2.0 * PI * 1000.0 * t).sin() * amp) as f32;
            voice[frame * 2] = v;
            voice[frame * 2 + 1] = v;
        }
        let polished = polish(&voice);
        let rms = |data: &[f32], from: usize, to: usize| -> f64 {
            let slice = &data[from * 2..to * 2];
            let sum: f64 = slice.iter().map(|v| f64::from(*v) * f64::from(*v)).sum();
            (sum / slice.len() as f64).sqrt()
        };
        // Loud stretch 1.0–1.5 s; settled quiet tail 4.0–5.0 s.
        let loud_in = rms(&voice, (1.0 * RATE) as usize, loud_until);
        let loud_out = rms(&polished, (1.0 * RATE) as usize, loud_until);
        let quiet_in = rms(&voice, (4.0 * RATE) as usize, frames);
        let quiet_out = rms(&polished, (4.0 * RATE) as usize, frames);
        let loud_gain = 20.0 * (loud_out / loud_in).log10();
        let quiet_gain = 20.0 * (quiet_out / quiet_in).log10();
        assert!(
            loud_gain - quiet_gain > 2.5,
            "quiet tail should be attenuated relative to the loud stretch: \
             loud {loud_gain:.2} dB, quiet {quiet_gain:.2} dB"
        );
        assert!(
            quiet_gain < loud_gain - 2.0,
            "quiet tail gain {quiet_gain:.2} dB vs loud {loud_gain:.2} dB"
        );
    }

    #[test]
    fn band_profile_measures_a_1khz_tone_near_zero_db() {
        let frames = RATE as usize;
        let mut tone = vec![0.0_f32; frames * 2];
        for frame in 0..frames {
            let v = (2.0 * PI * 1000.0 * frame as f64 / RATE).sin() as f32 * 0.5;
            tone[frame * 2] = v;
            tone[frame * 2 + 1] = v;
        }
        let profile = band_profile(&tone);
        assert!(profile[3].abs() < 0.5, "1 kHz band {}", profile[3]);
        assert!(profile[0] < profile[3] - 10.0, "125 Hz band {}", profile[0]);
        assert!(profile[6] < profile[3] - 10.0, "8 kHz band {}", profile[6]);
    }

    /// Feeds `samples` through the three streaming passes in `chunk_frames`
    /// chunks and returns the mix.
    fn stream_voice_isolation(samples: &[f32], amount: f64, chunk_frames: usize) -> Vec<f32> {
        let frames = samples.len() / 2;
        let mut profiler = NoiseProfiler::new(frames);
        for chunk in samples.chunks(chunk_frames * 2) {
            profiler.push(chunk);
        }
        let profile = profiler.finish();
        let mut analyzer = VoiceLevelAnalyzer::new(&profile);
        for chunk in samples.chunks(chunk_frames * 2) {
            analyzer.push(chunk);
        }
        let level = analyzer.finish();
        let mut mixer = VoiceIsolationMixer::new(&profile, &level, amount);
        let mut out = Vec::new();
        for chunk in samples.chunks(chunk_frames * 2) {
            out.extend(mixer.push(chunk));
        }
        out.extend(mixer.finish());
        assert_eq!(out.len(), samples.len(), "streamed output length");
        out
    }

    fn assert_stream_matches_whole(label: &str, samples: &[f32], amount: f64) {
        let whole = mix_voice_isolation(samples, amount);
        for chunk_frames in [1usize, 4_096, 65_536, samples.len().max(2)] {
            let streamed = stream_voice_isolation(samples, amount, chunk_frames);
            let first = streamed
                .iter()
                .zip(&whole)
                .position(|(a, b)| a.to_bits() != b.to_bits());
            assert!(
                first.is_none(),
                "{label} amount {amount} chunk {chunk_frames}: sample {first:?} differs ({:?} vs {:?})",
                first.map(|i| streamed[i]),
                first.map(|i| whole[i])
            );
        }
    }

    /// The three-pass streaming voice isolation (issues 21) is bit-identical
    /// to the whole-clip `mix_voice_isolation`, at any chunking, including
    /// clips longer than a few seconds (rolling STFT/overlap-add buffers),
    /// both the dynamics/limiter path and the silent path.
    #[test]
    fn streaming_voice_isolation_matches_the_whole_clip_mix() {
        let short = voice_over_noise(0.05);
        for amount in [0.0, 60.0, 100.0] {
            assert_stream_matches_whole("voice-over-noise", &short, amount);
        }

        // 12.5 s: speech bursts over noise, crossing many STFT frames and
        // the limiter's look-ahead.
        let frames = (12.5 * RATE) as usize;
        let mut long_signal = noise(frames, 0.04, 0xabcd_ef01);
        for (i, sample) in long_signal.iter_mut().enumerate() {
            let t = (i / 2) as f64 / RATE;
            let speaking = (t % 3.0) < 1.2;
            if speaking {
                let v = (2.0 * PI * 440.0 * t).sin() * 0.3 + (2.0 * PI * 1320.0 * t).sin() * 0.15;
                *sample += v as f32;
            }
        }
        assert_stream_matches_whole("long", &long_signal, 80.0);

        // Loud passage then a quiet tail: exercises the expander branch.
        let loud_until = (1.5 * RATE) as usize;
        let mut dynamic = vec![0.0_f32; 5 * RATE as usize * 2];
        let quiet_amp = 0.4 * 10.0_f64.powf(-40.0 / 20.0);
        for (i, sample) in dynamic.iter_mut().enumerate() {
            let frame = i / 2;
            let t = frame as f64 / RATE;
            let amp = if frame < loud_until { 0.4 } else { quiet_amp };
            *sample = ((2.0 * PI * 1000.0 * t).sin() * amp) as f32;
        }
        assert_stream_matches_whole("dynamics", &dynamic, 70.0);

        // Silence stays silent through all three passes.
        let silence = vec![0.0_f32; 4_800 * 2];
        let streamed = stream_voice_isolation(&silence, 100.0, 1_000);
        assert!(streamed.iter().all(|v| *v == 0.0));
        assert_eq!(streamed, mix_voice_isolation(&silence, 100.0));
    }
}
