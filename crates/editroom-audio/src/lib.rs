//! Pure-Rust audio DSP for editroom-rs: the cross-platform port of the
//! original's audio engine (`EqualizerFilter.swift`, `Equalizer.swift`,
//! `Loudness.swift`, `Limiter.swift`, `Meters.swift`, `AudioEnhancer.swift`,
//! `AudioScrubber.swift` and the beat finder in `MediaAnalyzer.swift`).
//!
//! Everything here is safe Rust (no `unsafe`), works on interleaved f32
//! samples at 48 kHz stereo unless a module says otherwise, and needs no
//! FFmpeg: decoding resampling lives in `editroom-media`, process encoding in
//! `editroom-export`.
//!
//! Module map:
//! - [`eq`]: 3-band EQ plus low cut (RBJ biquads, per-sample parameter glide),
//!   with the original's presets and parameter ranges.
//! - [`fade`]: fade curves (linear, ease-in, ease-out, S-curve, equal-power)
//!   and clip fade gain, matching `Clip.fadeGain(at:)`.
//! - [`meter`]: RMS/peak measurement, falling release, peak hold and clip
//!   light, matching `Meters.swift`.
//! - [`limiter`]: true-peak detector (4x Hann-windowed sinc interpolation)
//!   and the look-ahead look-back limiter from `Limiter.swift`.
//! - [`loudness`]: ITU-R BS.1770 / EBU R128 integrated loudness with gates,
//!   momentary/short-term curves, true peak and two-pass normalisation.
//! - [`beat`]: onset envelope (spectral flux) → autocorrelation → beat grid
//!   and per-beat tracking, plus cut-to-beat helpers.
//! - [`enhance`]: cross-platform voice isolation *replacement* (centre-band
//!   mask + spectral-subtraction denoise + polish), shaped like
//!   `AudioEnhancer` (`voice` / `rest` stems, voice/background mix). This is
//!   a denoising substitute, **not** Apple's Voice Isolation model.
//! - [`scrub`]: the pure response of the audio scrubber: 80 ms snippets
//!   eased in over 96 frames and out over 160.
//! - [`mixer`]: multi-track 48 kHz stereo mixer (track/clip gain, fades with
//!   curves, EQ spans, mute/solo, duck-under, speed resampling, master
//!   limiter) fed by PCM decoded elsewhere — as one buffer ([`mix`]) or as
//!   a bounded-memory stream ([`StreamMixer`], PCM pulled a window at a
//!   time from a [`ClipPcmSource`]).

#![forbid(unsafe_code)]

pub mod beat;
pub mod enhance;
pub mod eq;
pub mod fade;
pub mod limiter;
pub mod loudness;
pub mod meter;
pub mod mixer;
pub mod scrub;

pub use beat::{MusicAnalysis, detect_beats};
pub use eq::{EqBand, EqPreset, Equalizer, EqualizerFilter};
pub use fade::FadeCurve;
pub use limiter::{AlignedLimiter, PeakLimiter, TruePeakDetector, limit_aligned, true_peak_db};
pub use loudness::{
    Loudness, LoudnessMeter, LoudnessResult, NormalizePlan, apply_normalization, measure,
    normalize_plan, normalize_plan_with,
};
pub use meter::{MeterReading, MeterState, measure_levels};
pub use mixer::{
    ClipPcmSource, DUCK_LOOKAHEAD_FRAMES, MAX_CLIP_READ_OVERLAP_FRAMES, MAX_PCM_READ_FRAMES,
    MixClip, MixTimeline, MixTrack, StreamClip, StreamMixer, StreamTrack, mix,
};

/// The sample rate the DSP assumes (the original mixes and measures at 48 kHz).
pub const SAMPLE_RATE: u32 = 48_000;
/// The channel count the DSP assumes (interleaved stereo).
pub const CHANNELS: u16 = 2;
