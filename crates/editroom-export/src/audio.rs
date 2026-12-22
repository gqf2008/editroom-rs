//! Audio render plan and execution for `plan_with`:
//!
//! the timeline's audible audio tracks are decoded through `editroom-media`
//! (`decode_audio_stereo`: the same FFmpeg decoder and resampler playback
//! uses, 48 kHz stereo f32), mixed by `editroom-audio`'s multi-track mixer
//! (track/clip gain, fades with curves, per-clip EQ, mute/solo, duck-under,
//! speed resampling, voice-isolation substitute), measured with EBU R128,
//! normalised to the requested LUFS target through a two-pass gain + true-
//! peak limiter, and written as a 32-bit float WAV for ffmpeg to encode
//! alongside the video.
//!
//! The render is a stream ([`render_audio_to`] / [`render_audio_wav`]):
//! clips are decoded a window at a time (uncompressed PCM sources by
//! seeking window by window, compressed sources and voice-isolated clips
//! by streaming forward through `editroom_media::ClipAudioReader` and the
//! streaming voice isolation of `editroom_audio::enhance`), mixed chunk by
//! chunk, and the interim mix between the measurement and the gain/limiter
//! pass lives in memory only up to [`MIX_MEMORY_CAP_BYTES`] and then in a
//! scratch file — so the peak memory of an export does not grow with the
//! timeline's length (issue 9: 1 h x 2 tracks used to take ~7.8 GiB).
//! [`render_audio`] is the same streaming render collected into one buffer;
//! the bit-identical reference for the pre-Wave-4 whole-buffer
//! implementation lives in the crate's tests (`legacy_render_audio` in
//! `tests/streaming_audio.rs`).
//!
//! Speed: a clip at `speed != 1` is resampled by linear interpolation, so
//! its pitch follows its speed ("tape" mode); the original preserves pitch
//! for retimed clips. This is noted in the export plan's `notes`.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use editroom_audio::fade::FadeCurve;
use editroom_audio::loudness::CEILING_LOSSY_DBTP;
use editroom_audio::{Equalizer, LoudnessResult};
use serde_json::Value;

use crate::error::{ExportError, Result};

/// The default true-peak ceiling for lossy containers (dBTP).
pub const DEFAULT_TRUE_PEAK_DBTP: f64 = CEILING_LOSSY_DBTP;

/// The stand-in argument in an `ExportPlan::command` for the rendered audio
/// WAV; `export` writes the file next to the output and substitutes its path.
pub const AUDIO_INPUT_PLACEHOLDER: &str = "@@EDITROOM_AUDIO_WAV@@";

/// The encoder label an audio-only (WAV) export reports in
/// `ExportReport::strategy` (`Strategy::Reencode { video_encoder }`): there
/// are no video frames; the file is the DSP audio mix.
pub const AUDIO_MIX_ENCODER: &str = "audio_mix";

/// One audio clip's contribution to the export mix.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioClipPlan {
    /// Source media file path.
    pub path: String,
    /// Timeline seconds where the clip's PCM starts, relative to the export range start.
    pub timeline_start: f64,
    /// Timeline seconds the PCM spans.
    pub duration: f64,
    /// The clip's own start on the output timeline (for fade evaluation;
    /// differs from `timeline_start` when the range trims the clip's head).
    pub clip_start: f64,
    /// The clip's full timeline duration (for fade evaluation).
    pub clip_duration: f64,
    /// Source seconds the clip's PCM starts at.
    pub source_start: f64,
    /// Playback speed (`1.0` normal; resampled by linear interpolation).
    pub speed: f64,
    pub gain_db: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub fade_in_curve: FadeCurve,
    pub fade_out_curve: FadeCurve,
    pub eq: Option<Equalizer>,
    /// Voice-isolation substitute amount (0…100) when enabled on the clip.
    pub voice_isolation: Option<f64>,
}

/// One audio track's plan: track gain, mute/solo, ducking and clips.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioTrackPlan {
    pub gain_db: f64,
    pub muted: bool,
    pub solo: bool,
    /// Index into [`AudioRenderPlan::tracks`] this track ducks under.
    pub duck_under: Option<usize>,
    pub duck_db: f64,
    pub clips: Vec<AudioClipPlan>,
}

/// Everything needed to render the export's audio mix before ffmpeg runs.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioRenderPlan {
    pub sample_rate: u32,
    pub channels: u16,
    /// Output length in seconds (`range.1 - range.0`).
    pub total: f64,
    /// Target integrated loudness in LUFS, if normalising.
    pub target_lufs: Option<f64>,
    /// True-peak ceiling in dBTP.
    pub true_peak_db: f64,
    /// Always engage the limiter (an active equalizer can lift peaks).
    pub force_limit: bool,
    pub tracks: Vec<AudioTrackPlan>,
}

/// What rendering the audio achieved: measurements to verify the result.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioRenderReport {
    /// Frames rendered at 48 kHz (stereo).
    pub frames: usize,
    /// Loudness of the mix before gain/limiting (when measurable).
    pub before: Option<LoudnessResult>,
    /// Loudness of the rendered, normalised mix (when measurable).
    pub after: Option<LoudnessResult>,
    /// Gain applied before the limiter, in dB.
    pub gain_db: f64,
    /// Limiter ceiling when the limiter engaged, in dBTP.
    pub limit_db: Option<f64>,
    /// Whether the loudness target was applied. `false` when no target was
    /// requested, or when the mix was too short/quiet to measure and the
    /// export continued unnormalised (matching the original Exporter).
    pub normalized: bool,
}

/// Parses a clip's `eq` JSON object (the original `Equalizer` Codable keys:
/// `on`, `cutRumble`, `bass`, `mid`, `treble`). Returns `None` for missing,
/// malformed or inactive settings.
pub(crate) fn parse_equalizer(value: &Value) -> Option<Equalizer> {
    let object = value.as_object()?;
    let number = |key: &str| -> f64 {
        object
            .get(key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    let eq = Equalizer {
        on: object.get("on").and_then(Value::as_bool).unwrap_or(true),
        cut_rumble: object
            .get("cutRumble")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        bass: number("bass"),
        mid: number("mid"),
        treble: number("treble"),
    }
    .clamped();
    eq.active().then_some(eq)
}

/// Parses a fade curve key (`fadeInCurve` / `fadeOutCurve`); missing or
/// unknown keys fall back to linear, the original's default.
pub(crate) fn parse_fade_curve(value: Option<&Value>) -> FadeCurve {
    value
        .and_then(Value::as_str)
        .and_then(FadeCurve::from_key)
        .unwrap_or(FadeCurve::Linear)
}

/// Parses a clip's `voiceIsolation` object (`on`, `amount` 0…100); returns
/// the amount when it is switched on.
pub(crate) fn parse_voice_isolation(value: &Value) -> Option<f64> {
    let object = value.as_object()?;
    let on = object.get("on").and_then(Value::as_bool).unwrap_or(true);
    if !on {
        return None;
    }
    let amount = object
        .get("amount")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .unwrap_or(100.0);
    Some(amount.clamp(0.0, 100.0))
}

/// Decoded frames a windowed clip decoder keeps from one decode (10 s at
/// 48 kHz): the memory a long PCM clip costs is one window, whatever the
/// clip's length. 10 s also keeps the decoder's transient buffers (each
/// window decode allocates and frees 10-20 MiB) small enough that macOS
/// malloc recycles them instead of letting freed large blocks sit in the
/// process footprint: a 1 h x 2 track export measures a 62.5 MiB RSS delta
/// at this size (docs/evidence/p2/wave4-export/REPORT.md §3); larger
/// windows measured several times the live bytes in RSS.
const DECODE_WINDOW_FRAMES: usize = 10 * 48_000;
/// Lead-in / lead-out decoded around a window so the decoder, resampler and
/// sample trimming settle before the window proper: with them a windowed
/// decode of an uncompressed PCM source is bit-identical to decoding the
/// whole span in one call (50 ms). (Lossy codecs also want a frame of
/// history, but their mid-stream seeks are not sample-exact; they are
/// decoded whole — see [`ClipDecoders::new`].)
const WINDOW_ROLL_FRAMES: usize = 2_400;

/// The decoding window is 10 s; the lead-in/out is 50 ms on either side.
/// Windowed decoders keep their current window cached; the least recently
/// used windows are dropped once the cache holds more than this.
const MAX_CACHED_PCM_BYTES: usize = 48 * 1024 * 1024;
/// The most frames a forward mixer read can overlap what a sequential
/// stream has already produced ([`editroom_audio::MAX_CLIP_READ_OVERLAP_FRAMES`]):
/// `StreamMixer::ensure_raw` reads one source frame past a piece (the
/// interpolation lookahead) and a piece boundary between source samples
/// needs one more. Evicting a sequential window keeps this many tail frames
/// so the next forward read is a cache hit instead of a restart from the
/// clip's first frame. The bound is owned by the mixer, not derived here:
/// see the constant's docs for the `lo`/`hi` formula it comes from.
const SEQUENTIAL_OVERLAP_FRAMES: usize = editroom_audio::MAX_CLIP_READ_OVERLAP_FRAMES;
/// The interim mix is kept in memory up to this size while it is normalised;
/// a longer mix spills to a scratch file and is replayed from there, so an
/// export of any length has the same peak memory.
const MIX_MEMORY_CAP_BYTES: usize = 32 * 1024 * 1024;
/// The in-memory part of the interim mix grows in steps of this many
/// samples (8 MiB): a doubling `Vec` would briefly hold its next size on
/// top of its current one.
const MIX_MEMORY_STEP_SAMPLES: usize = 2 * 1024 * 1024;
/// Timeline frames mixed per step.
const MIX_CHUNK_FRAMES: usize = 48_000;

/// The length in stereo frames [`render_audio`] / [`render_audio_to`]
/// produce for a plan: its length rounded to the nearest frame at 48 kHz.
pub fn render_frames(plan: &AudioRenderPlan) -> usize {
    if plan.total.is_finite() && plan.total > 0.0 {
        (plan.total * f64::from(plan.sample_rate)).round() as usize
    } else {
        0
    }
}

/// Where a streaming render puts its samples: interleaved f32 chunks in
/// timeline order, `plan.channels` samples per frame.
pub trait AudioSink {
    fn write(&mut self, samples: &[f32]) -> std::io::Result<()>;
}

impl AudioSink for Vec<f32> {
    fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        self.extend_from_slice(samples);
        Ok(())
    }
}

/// A 32-bit float WAV written chunk by chunk: the header (with the final
/// lengths) is written up front, then each [`AudioSink::write`] appends its
/// samples. The bytes are identical to [`write_wav_f32`] over the same
/// samples.
pub struct WavFileWriter {
    file: std::io::BufWriter<std::fs::File>,
    channels: u16,
    frames_written: usize,
    total_frames: usize,
}

impl WavFileWriter {
    /// Creates `path` and writes the WAV header for `total_frames` frames
    /// (refusing mixes over the 4 GiB RIFF limit before writing anything).
    pub fn create(
        path: &Path,
        sample_rate: u32,
        channels: u16,
        total_frames: usize,
    ) -> std::io::Result<WavFileWriter> {
        let channels = channels.max(1);
        let bytes = wav_data_bytes(total_frames, channels, 4, 48)?;
        let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
        write_wav_header(&mut file, bytes, sample_rate, channels, total_frames)?;
        Ok(WavFileWriter {
            file,
            channels,
            frames_written: 0,
            total_frames,
        })
    }

    /// Flushes the file; refuses a render that wrote a different number of
    /// frames than the header announced.
    pub fn finish(self) -> std::io::Result<()> {
        let mut file = self.file;
        file.flush()?;
        if self.frames_written != self.total_frames {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "rendered {} audio frames but the WAV header announced {}",
                    self.frames_written, self.total_frames
                ),
            ));
        }
        Ok(())
    }
}

impl AudioSink for WavFileWriter {
    fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        for sample in samples {
            self.file.write_all(&sample.to_le_bytes())?;
        }
        self.frames_written += samples.len() / usize::from(self.channels);
        Ok(())
    }
}

fn wav_data_bytes(
    frames: usize,
    channels: u16,
    bytes_per_sample: u16,
    prefix_bytes: u32,
) -> std::io::Result<u32> {
    let bytes = (frames as u64)
        .checked_mul(u64::from(channels.max(1)))
        .and_then(|n| n.checked_mul(u64::from(bytes_per_sample)))
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "WAV size overflow")
        })?;
    if bytes > u64::from(u32::MAX - prefix_bytes) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "rendered audio exceeds the 4 GiB WAV size limit",
        ));
    }
    Ok(bytes as u32)
}

fn write_wav_header(
    file: &mut impl Write,
    data_bytes: u32,
    sample_rate: u32,
    channels: u16,
    frames: usize,
) -> std::io::Result<()> {
    let block_align = channels * 4;
    let byte_rate = sample_rate * u32::from(block_align);
    file.write_all(b"RIFF")?;
    file.write_all(&(48u32 + data_bytes).to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&3u16.to_le_bytes())?; // IEEE float
    file.write_all(&channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&32u16.to_le_bytes())?;
    file.write_all(b"fact")?;
    file.write_all(&4u32.to_le_bytes())?;
    file.write_all(&(frames as u32).to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_bytes.to_le_bytes())
}

/// Writes interleaved f32 samples as a 32-bit float WAV (format tag 3) with
/// a `fact` chunk — the interim mix handed to ffmpeg for AAC/Opus encoding.
pub fn write_wav_f32(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> std::io::Result<()> {
    let channels = channels.max(1);
    let frames = samples.len() / usize::from(channels);
    let mut writer = WavFileWriter::create(path, sample_rate, channels, frames)?;
    writer.write(samples)?;
    writer.finish()
}

/// A 24-bit PCM WAV written chunk by chunk: the header (with the final
/// lengths) is written up front, then each [`AudioSink::write`] appends its
/// samples. This is the original WAV export format (48 kHz, 24-bit, stereo
/// PCM, format tag 1); the streaming render (`render_audio_to`) keeps the
/// peak memory independent of the timeline length.
///
/// Chunk boundaries need not fall on frame boundaries: samples that do not
/// yet complete a frame are held until the next write. Writing more samples
/// than the header announced is refused, and [`WavPcm24Writer::finish`]
/// refuses a file whose sample count (or trailing partial frame) does not
/// match the header.
pub struct WavPcm24Writer {
    file: std::io::BufWriter<std::fs::File>,
    channels: u16,
    samples_written: usize,
    total_samples: usize,
    pending: Vec<f32>,
}

impl WavPcm24Writer {
    /// Creates `path` and writes the 44-byte PCM WAV header for
    /// `total_frames` frames (refusing mixes over the 4 GiB RIFF limit before
    /// writing anything).
    pub fn create(
        path: &Path,
        sample_rate: u32,
        channels: u16,
        total_frames: usize,
    ) -> std::io::Result<WavPcm24Writer> {
        let channels = channels.max(1);
        let total_samples = total_frames
            .checked_mul(usize::from(channels))
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "WAV size overflow")
            })?;
        let bytes = wav_data_bytes(total_frames, channels, 3, 36)?;
        let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
        write_wav_pcm24_header(&mut file, bytes, sample_rate, channels)?;
        Ok(WavPcm24Writer {
            file,
            channels,
            samples_written: 0,
            total_samples,
            pending: Vec::with_capacity(usize::from(channels)),
        })
    }

    /// Flushes the file; refuses a render whose sample count (or a trailing
    /// partial frame) does not match the header.
    pub fn finish(self) -> std::io::Result<()> {
        let mut file = self.file;
        file.flush()?;
        let channels = usize::from(self.channels);
        if !self.pending.is_empty() || self.samples_written != self.total_samples {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "rendered {} audio samples ({} whole frames, {} pending) but the WAV header announced {} samples ({} frames)",
                    self.samples_written,
                    self.samples_written / channels,
                    self.pending.len(),
                    self.total_samples,
                    self.total_samples / channels
                ),
            ));
        }
        Ok(())
    }
}

/// Clamps a float sample to [-1, 1] and converts it to a signed 24-bit
/// integer (`[i8; 3]` little-endian, as bytes). The negative half-scale maps
/// onto -8388608 (-2^23) and the positive onto 8388607 (2^23 - 1) — the
/// standard 24-bit PCM range; NaN is written as silence.
///
/// (`AVAssetWriter`'s sample converter was not byte-compared here; a symmetric
/// `x * 8388607` conversion would differ by 1 LSB at negative full scale.)
fn pcm24_bytes(sample: f32) -> [u8; 3] {
    let value = if sample.is_nan() {
        0
    } else {
        let clamped = sample.clamp(-1.0, 1.0);
        let scaled = if clamped < 0.0 {
            (clamped * 8_388_608.0).round()
        } else {
            (clamped * 8_388_607.0).round()
        };
        scaled as i32
    }
    .clamp(-8_388_608, 8_388_607);
    let bytes = value.to_le_bytes();
    [bytes[0], bytes[1], bytes[2]]
}

impl AudioSink for WavPcm24Writer {
    fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        let channels = usize::from(self.channels);
        let remaining = self.total_samples - self.samples_written;
        if samples.len() > remaining {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "writing {} audio samples would exceed the {} samples the WAV header announced ({} already written)",
                    samples.len(),
                    self.total_samples,
                    self.samples_written
                ),
            ));
        }
        let mut combined = std::mem::take(&mut self.pending);
        combined.extend_from_slice(samples);
        let full_samples = combined.len() - combined.len() % channels;
        if full_samples > 0 {
            let mut bytes = Vec::with_capacity(full_samples * 3);
            for &sample in &combined[..full_samples] {
                bytes.extend_from_slice(&pcm24_bytes(sample));
            }
            self.file.write_all(&bytes)?;
        }
        self.pending = combined.split_off(full_samples);
        self.samples_written += samples.len();
        Ok(())
    }
}

fn write_wav_pcm24_header(
    file: &mut impl Write,
    data_bytes: u32,
    sample_rate: u32,
    channels: u16,
) -> std::io::Result<()> {
    let block_align = channels * 3;
    let byte_rate = sample_rate * u32::from(block_align);
    file.write_all(b"RIFF")?;
    file.write_all(&(36u32 + data_bytes).to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?; // PCM
    file.write_all(&channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&24u16.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_bytes.to_le_bytes())
}

/// Writes interleaved f32 samples as a 24-bit PCM WAV (format tag 1, 44-byte
/// header, no `fact` chunk) — the original WAV export format. Refuses a slice
/// that is not a whole number of frames.
pub fn write_wav_pcm24(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> std::io::Result<()> {
    let channels = channels.max(1);
    let channel_count = usize::from(channels);
    if !samples.len().is_multiple_of(channel_count) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "write_wav_pcm24 needs whole frames: {} samples is not a multiple of {channel_count} channel(s)",
                samples.len()
            ),
        ));
    }
    let frames = samples.len() / channel_count;
    let mut writer = WavPcm24Writer::create(path, sample_rate, channels, frames)?;
    writer.write(samples)?;
    writer.finish()
}

/// One clip's PCM source as the streaming mixer reads it: where its audio is
/// and how it is aligned, without the decoded samples.
#[derive(Clone)]
struct ClipSource {
    path: String,
    /// `source_start.max(0.0)`, the source second clip-local frame 0 is at.
    start: f64,
    /// Source seconds the clip's PCM spans (`duration x speed`).
    span: f64,
    /// The clip's PCM length in frames.
    want_frames: usize,
    /// Voice-isolation substitute amount, when the clip has one.
    voice_isolation: Option<f64>,
}

impl ClipSource {
    fn new(clip: &AudioClipPlan) -> ClipSource {
        let speed = if clip.speed.is_finite() && clip.speed > 0.0 {
            clip.speed
        } else {
            1.0
        };
        let span = (clip.duration * speed).max(0.0);
        ClipSource {
            path: clip.path.clone(),
            start: clip.source_start.max(0.0),
            span,
            want_frames: (span * 48_000.0).round() as usize,
            voice_isolation: clip.voice_isolation,
        }
    }

    /// Source time of clip-local frame `frame`.
    fn time_of(&self, frame: usize) -> f64 {
        self.start + frame as f64 / 48_000.0
    }

    /// The whole clip decoded in one call — the pre-streaming `render_audio`
    /// path, kept as the unit tests' reference: decode `[source_start,
    /// source_start + span)`, align to the requested start, trim/pad to the
    /// clip's frame count, then voice isolation if the clip has it.
    #[cfg(test)]
    fn decode_whole(&self) -> Result<Vec<f32>> {
        let from = Duration::from_secs_f64(self.start);
        let to = Duration::from_secs_f64((self.start + self.span).max(0.0));
        let pcm = editroom_media::decode_audio_stereo(Path::new(&self.path), from, to, 48_000)
            .map_err(|error| ExportError::Audio(format!("decoding {}: {error}", self.path)))?;
        let mut samples = align_and_trim(pcm.samples, pcm.start, from, self.want_frames);
        if let Some(amount) = self.voice_isolation {
            samples = editroom_audio::enhance::mix_voice_isolation(&samples, amount);
        }
        Ok(samples)
    }

    /// Opens the streaming reader for this clip: the same source span,
    /// start alignment and frame count as [`ClipSource::decode_whole`], in
    /// playback order and a bounded chunk at a time (used for compressed
    /// sources and voice-isolated clips).
    fn reader(&self) -> Result<editroom_media::ClipAudioReader> {
        editroom_media::ClipAudioReader::open(Path::new(&self.path), self.start, self.span, 48_000)
            .map_err(|error| ExportError::Audio(format!("decoding {}: {error}", self.path)))
    }

    /// Decodes clip-local frames `[w_from, w_from + w_frames)` with a
    /// lead-in (unless the window starts the clip) and a lead-out (unless
    /// it ends it), aligned and trimmed to exactly `w_frames` frames.
    ///
    /// Bit-identical to [`ClipSource::decode_whole`] on PCM sources. For a
    /// source rate `R` whose `48000 / R` is not an integer (44.1 kHz,
    /// 32 kHz, 22.05 kHz, 88.2 kHz, …) the resampler's output grid only
    /// lines up with the whole-clip decode when the window's first input
    /// sample is at a multiple of `R / gcd(48000, R)` input samples from
    /// the clip's start: `step` is that multiple expressed in output frames
    /// (`48000 / gcd(48000, R)`: 160 for 44.1 kHz, 1 for 48/96 kHz), and
    /// the lead-in is lengthened by at most `step - 1` frames so that
    /// `w_from - pre` is a multiple of `step`. Without it a window opened
    /// at an arbitrary clip-local frame starts at a sub-sample phase
    /// offset (up to 0.5 input sample) and every window boundary clicks.
    fn decode_window(&self, w_from: usize, w_frames: usize, step: usize) -> Result<Vec<f32>> {
        let step = step.max(1);
        // A window that starts inside the lead-in itself has no room for a
        // full roll-in: decode from the clip's start (frame 0, itself on
        // the source grid) and drop the `w_from` frames before the window
        // instead. `w_from - WINDOW_ROLL_FRAMES` would underflow there.
        let pre = if w_from > WINDOW_ROLL_FRAMES {
            WINDOW_ROLL_FRAMES + (w_from - WINDOW_ROLL_FRAMES).rem_euclid(step)
        } else {
            w_from
        };
        debug_assert_eq!((w_from - pre) % step, 0, "window start off the source grid");
        let decode_from = w_from - pre;
        let from = Duration::from_secs_f64(self.time_of(decode_from));
        // The last window decodes to the same end the whole-clip decode
        // uses, so its tail frames are the same too.
        let to_secs = if w_from + w_frames >= self.want_frames {
            (self.start + self.span).max(0.0)
        } else {
            self.time_of(w_from + w_frames + WINDOW_ROLL_FRAMES)
        };
        let to = Duration::from_secs_f64(to_secs);
        let pcm = editroom_media::decode_audio_stereo(Path::new(&self.path), from, to, 48_000)
            .map_err(|error| ExportError::Audio(format!("decoding {}: {error}", self.path)))?;
        let mut aligned = align_and_trim(pcm.samples, pcm.start, from, pre + w_frames);
        // Drop the lead-in in place (no second copy of the window).
        aligned.drain(..pre * 2);
        Ok(aligned)
    }
}

/// Aligns a decode that started at `from` to clip-local frame 0 (reporting
/// where its first sample really sits) and trims or pads it to `frames`.
fn align_and_trim(
    mut samples: Vec<f32>,
    started: Duration,
    from: Duration,
    frames: usize,
) -> Vec<f32> {
    let delta = started.as_secs_f64() - from.as_secs_f64();
    let shift = (delta * 48_000.0).round() as i64;
    if shift > 0 {
        let mut padded = vec![0.0_f32; shift as usize * 2];
        padded.extend_from_slice(&samples);
        samples = padded;
    } else if shift < 0 {
        let skip = ((-shift) as usize * 2).min(samples.len());
        samples.drain(..skip);
    }
    samples.resize(frames * 2, 0.0);
    samples
}

/// One clip's PCM as the streaming mixer reads it.
enum DecodeKind {
    /// An uncompressed PCM source without voice isolation, decoded a
    /// window at a time by seeking to each window, the window cached until
    /// the mixer moves past it. `step` is the source-grid alignment in
    /// output frames (see [`ClipSource::decode_window`]).
    Windowed {
        step: usize,
        cache: Vec<f32>,
        cache_start: usize,
        cache_frames: usize,
        touch: u64,
    },
    /// A compressed source (AAC, MP3, FLAC, …) or a voice-isolated clip:
    /// decoded forward in playback order through
    /// `editroom_media::ClipAudioReader`, a bounded window at a time, so
    /// the clip never has to be in memory at once.
    Sequential { stream: SequentialStream },
}

/// What produces a [`SequentialStream`]'s clip frames in order.
enum Producer {
    /// A compressed source streamed forward by the clip reader / resampler.
    Compressed {
        reader: Option<Box<editroom_media::ClipAudioReader>>,
    },
    /// A voice-isolated clip: three streaming passes over the clip (noise
    /// profile, level, isolated mix) so the spectral enhancement never
    /// holds the whole clip.
    Isolated(Box<IsolatedState>),
}

/// The streaming voice-isolation passes of one clip (issue 21).
struct IsolatedState {
    mixer: Option<editroom_audio::enhance::VoiceIsolationMixer>,
    reader: Option<editroom_media::ClipAudioReader>,
    input_done: bool,
    pending: Vec<f32>,
    pending_head: usize,
}

impl IsolatedState {
    /// Runs pass 1 (noise profile) and pass 2 (level) over the clip, then
    /// opens the pass-3 input and the mixer. Bounded memory throughout.
    fn start(source: &ClipSource, amount: f64, cancel: &AtomicBool) -> Result<IsolatedState> {
        use editroom_audio::enhance::{
            NoiseProfiler, VoiceIsolationMixer, VoiceLevel, VoiceLevelAnalyzer,
        };
        fn decode_pass(
            source: &ClipSource,
            cancel: &AtomicBool,
            mut on_chunk: impl FnMut(&[f32]),
        ) -> Result<()> {
            let mut reader = source.reader()?;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return Err(ExportError::Cancelled);
                }
                match reader.next_chunk(48_000) {
                    Ok(Some(chunk)) => on_chunk(&chunk),
                    Ok(None) => return Ok(()),
                    Err(error) => {
                        return Err(ExportError::Audio(format!(
                            "decoding {}: {error}",
                            source.path
                        )));
                    }
                }
            }
        }
        let mut profiler = NoiseProfiler::new(source.want_frames);
        decode_pass(source, cancel, |chunk| profiler.push(chunk))?;
        let profile = profiler.finish();
        let mut analyzer = VoiceLevelAnalyzer::new(&profile);
        decode_pass(source, cancel, |chunk| analyzer.push(chunk))?;
        let level: VoiceLevel = analyzer.finish();
        let mixer = VoiceIsolationMixer::new(&profile, &level, amount);
        Ok(IsolatedState {
            mixer: Some(mixer),
            reader: Some(source.reader()?),
            input_done: false,
            pending: Vec::new(),
            pending_head: 0,
        })
    }

    /// Up to `max_frames` mixed clip frames in order (empty at the end).
    fn next(&mut self, max_frames: usize, cancel: &AtomicBool) -> Result<Vec<f32>> {
        loop {
            let available = (self.pending.len() - self.pending_head) / 2;
            if available >= max_frames || self.input_done {
                break;
            }
            if cancel.load(Ordering::SeqCst) {
                return Err(ExportError::Cancelled);
            }
            let chunk = match self.reader.as_mut() {
                Some(reader) => reader.next_chunk(48_000).map_err(|error| {
                    ExportError::Audio(format!("decoding voice isolation clip: {error}"))
                })?,
                None => None,
            };
            match chunk {
                Some(samples) => {
                    let out = self
                        .mixer
                        .as_mut()
                        .expect("mixer is open while the input is")
                        .push(&samples);
                    self.pending.extend_from_slice(&out);
                }
                None => {
                    self.input_done = true;
                    self.reader = None;
                    if let Some(mixer) = self.mixer.take() {
                        let tail = mixer.finish();
                        self.pending.extend_from_slice(&tail);
                    }
                }
            }
        }
        let available = (self.pending.len() - self.pending_head) / 2;
        let take = available.min(max_frames);
        let start = self.pending_head;
        let out = self.pending[start..start + take * 2].to_vec();
        self.pending_head += take * 2;
        if self.pending_head >= self.pending.len() {
            self.pending.clear();
            self.pending_head = 0;
        } else if self.pending_head >= 65_536 {
            self.pending.drain(..self.pending_head);
            self.pending_head = 0;
        }
        Ok(out)
    }
}

impl Producer {
    fn new(source: &ClipSource, cancel: &AtomicBool) -> Result<Producer> {
        if let Some(amount) = source.voice_isolation {
            Ok(Producer::Isolated(Box::new(IsolatedState::start(
                source, amount, cancel,
            )?)))
        } else {
            Ok(Producer::Compressed {
                reader: Some(Box::new(source.reader()?)),
            })
        }
    }

    fn next(&mut self, max_frames: usize, cancel: &AtomicBool) -> Result<Vec<f32>> {
        if cancel.load(Ordering::SeqCst) {
            return Err(ExportError::Cancelled);
        }
        match self {
            Producer::Compressed { reader } => {
                let Some(open) = reader.as_mut() else {
                    return Ok(Vec::new());
                };
                match open.next_chunk(max_frames) {
                    Ok(Some(chunk)) => Ok(chunk),
                    Ok(None) => {
                        *reader = None;
                        Ok(Vec::new())
                    }
                    Err(error) => {
                        *reader = None;
                        Err(ExportError::Audio(format!(
                            "decoding compressed clip: {error}"
                        )))
                    }
                }
            }
            Producer::Isolated(state) => state.next(max_frames, cancel),
        }
    }
}

/// A clip's PCM produced forward in order (compressed sources and
/// voice-isolated clips), with a bounded window on hand so the mixer's
/// reads — which move forward with at most a small overlap — never decode
/// more than one [`DECODE_WINDOW_FRAMES`] window ahead of where they are.
/// A read that jumps backwards past the window restarts from the clip's
/// first frame (the mixer does not do that in normal operation).
///
/// The producer (the reader's file handles, and for a voice-isolated clip
/// the two analysis passes) is built lazily on the first read, and dropped
/// once the clip's frames have all been produced: a project with hundreds
/// of compressed or isolated clips never holds more open readers than the
/// tracks the mix is actually reading, and never opens one for a muted or
/// unsoloed track (the mixer does not read those).
struct SequentialStream {
    source: ClipSource,
    producer: Option<Producer>,
    /// Frames `[cache_start, produced)` (interleaved stereo): everything
    /// produced since the last read, at most one decode window plus the
    /// current request.
    cache: Vec<f32>,
    cache_start: usize,
    /// Next absolute clip frame the producer will hand out.
    produced: usize,
    /// Mixer tick of the last read (LRU order for `ClipDecoders::evict`).
    touch: u64,
    /// Test-only: restarts from the clip's first frame (a backwards read).
    #[cfg(test)]
    restarts: usize,
    /// Test-only: evictions of the cached window under budget pressure.
    #[cfg(test)]
    evictions: usize,
    /// Test-only: the largest overlap (frames already produced that a read
    /// started at again) seen, to check the mixer actually asked for the
    /// 2-frame overlap the retained tail exists for.
    #[cfg(test)]
    max_overlap: usize,
}

impl SequentialStream {
    fn new(source: ClipSource) -> SequentialStream {
        SequentialStream {
            source,
            producer: None,
            cache: Vec::new(),
            cache_start: 0,
            produced: 0,
            touch: 0,
            #[cfg(test)]
            restarts: 0,
            #[cfg(test)]
            evictions: 0,
            #[cfg(test)]
            max_overlap: 0,
        }
    }

    fn cache_bytes(&self) -> usize {
        self.cache.capacity() * 4
    }

    /// Restarts from the clip's first frame; the producer is rebuilt on the
    /// next read that needs it.
    fn restart(&mut self) {
        self.producer = None;
        self.cache = Vec::new();
        self.cache_start = 0;
        self.produced = 0;
        #[cfg(test)]
        {
            self.restarts += 1;
        }
    }

    /// Drops the cached window under budget pressure, keeping only the tail
    /// frames a forward mixer read can still overlap
    /// ([`SEQUENTIAL_OVERLAP_FRAMES`]): the next forward read stays a cache
    /// hit and the producer keeps its decoder state. Dropping the whole
    /// window would make the mixer's 1–2 frame overlap look like a backwards
    /// read and restart the stream from the clip's first frame on every
    /// chunk while the budget is under pressure (an O(duration²) re-decode
    /// per stream, see issue 41). A read before the retained tail still
    /// restarts — exact, just slower.
    fn evict_cache(&mut self) {
        let frames = self.cache.len() / 2;
        let keep = frames.min(SEQUENTIAL_OVERLAP_FRAMES);
        let tail = (frames - keep) * 2;
        self.cache = self.cache[tail..].to_vec();
        self.cache_start = self.produced - keep;
        #[cfg(test)]
        {
            self.evictions += 1;
        }
    }

    /// Hands out the next up to `step` frames from the (lazily built)
    /// producer.
    fn next_chunk(&mut self, step: usize, cancel: &AtomicBool) -> Result<Vec<f32>> {
        if self.producer.is_none() {
            self.producer = Some(Producer::new(&self.source, cancel)?);
        }
        self.producer
            .as_mut()
            .expect("just built above")
            .next(step, cancel)
    }

    /// Advances the producer to `target`, discarding the frames before it.
    fn discard_until(&mut self, target: usize, cancel: &AtomicBool) -> Result<()> {
        let drop_frames = target
            .saturating_sub(self.cache_start)
            .min(self.cache.len() / 2);
        if drop_frames > 0 {
            self.cache.drain(..drop_frames * 2);
            self.cache_start += drop_frames;
        }
        while self.produced < target {
            let step = (target - self.produced).min(DECODE_WINDOW_FRAMES);
            let chunk = self.next_chunk(step, cancel)?;
            if chunk.is_empty() {
                break;
            }
            self.produced += chunk.len() / 2;
            self.cache = Vec::new();
            self.cache_start = self.produced;
        }
        Ok(())
    }

    /// Reads clip-local frames `[from, from + want)` into `out` (zeros past
    /// the clip's end), producing them in order as needed.
    fn read(&mut self, from: usize, out: &mut [f32], cancel: &AtomicBool) -> Result<()> {
        out.fill(0.0);
        let want = out.len() / 2;
        let frames = self.source.want_frames;
        if from >= frames || want == 0 {
            return Ok(());
        }
        let need_end = from.saturating_add(want).min(frames);
        if from < self.cache_start {
            self.restart();
        }
        #[cfg(test)]
        if from < self.produced {
            self.max_overlap = self.max_overlap.max(self.produced - from);
        }
        if from > self.produced {
            self.discard_until(from, cancel)?;
            if from > self.produced {
                return Ok(());
            }
        }
        let have_end = self.produced.min(need_end);
        if have_end > from {
            let src = (from - self.cache_start) * 2;
            let len = (have_end - from) * 2;
            out[..len].copy_from_slice(&self.cache[src..src + len]);
        }
        while self.produced < need_end {
            let step = (need_end - self.produced).min(DECODE_WINDOW_FRAMES);
            let chunk = self.next_chunk(step, cancel)?;
            if chunk.is_empty() {
                break;
            }
            let chunk_frames = chunk.len() / 2;
            let chunk_start = self.produced;
            self.produced += chunk_frames;
            if chunk_start >= from {
                let dst = (chunk_start - from) * 2;
                if dst < out.len() {
                    let take = chunk.len().min(out.len() - dst);
                    out[dst..dst + take].copy_from_slice(&chunk[..take]);
                }
            } else {
                let skip = (from - chunk_start) * 2;
                if skip < chunk.len() {
                    let take = (chunk.len() - skip).min(out.len());
                    out[..take].copy_from_slice(&chunk[skip..skip + take]);
                }
            }
            self.cache.extend_from_slice(&chunk);
        }
        // Drop what no later (forward) read can need: keep from `from` on.
        if from > self.cache_start {
            let drop_frames = (from - self.cache_start).min(self.cache.len() / 2);
            self.cache.drain(..drop_frames * 2);
            self.cache_start += drop_frames;
        }
        if self.produced >= frames {
            // The clip is fully produced: release its decoder/file handles
            // and its window cache (the last pieces cannot be read again by
            // the forward-only mixer; a later backward read would restart).
            self.cache = Vec::new();
            self.cache_start = self.produced;
            self.producer = None;
        }
        Ok(())
    }
}

/// The [`editroom_audio::ClipPcmSource`] over the plan's clips: windowed
/// decoders for uncompressed PCM clips, sequential streaming decoders for
/// compressed sources and voice-isolated clips, with the cached windows
/// bounded by [`MAX_CACHED_PCM_BYTES`]. A decode error is stored in
/// `error` (the trait's read cannot fail) and checked by the render loop
/// right after the chunk that hit it.
struct ClipDecoders<'a> {
    sources: Vec<Vec<ClipSource>>,
    clips: Vec<Vec<ClipDecoder>>,
    tick: u64,
    cache_bytes: usize,
    /// Cache budget in bytes: normally [`MAX_CACHED_PCM_BYTES`]; tests may
    /// raise it to render a no-eviction reference through the same mixer.
    cache_budget: usize,
    error: Option<ExportError>,
    cancel: &'a AtomicBool,
}

struct ClipDecoder {
    frames: usize,
    kind: DecodeKind,
}

/// The source sample rate when a source's audio decoder is uncompressed
/// PCM: windowed decodes of PCM are bit-identical to one whole decode
/// (`tests/streaming_audio.rs` checks 48 kHz, 44.1 kHz, 8 kHz and
/// longer-than-a-window clips at non-grid starts). Anything else — AAC,
/// MP3, FLAC, a probe failure — is `None` and streams forward through a
/// [`SequentialStream`] instead.
fn pcm_source_rate(path: &str) -> Option<u32> {
    editroom_media::probe(Path::new(path))
        .ok()
        .and_then(|info| info.audio)
        .filter(|audio| audio.codec.starts_with("pcm_"))
        .map(|audio| audio.sample_rate)
}

/// The source-sample grid step, in 48 kHz output frames, at which a
/// windowed decode starts in phase with a continuous decode of a source at
/// `rate`: `48000 / gcd(48000, rate)` (160 for 44.1 kHz, 3 for 32 kHz, 1
/// for 48 kHz and 96 kHz).
fn source_grid_step(rate: u32) -> usize {
    fn gcd(mut a: u32, mut b: u32) -> u32 {
        while b != 0 {
            let t = a % b;
            a = b;
            b = t;
        }
        a
    }
    let g = if rate == 0 {
        1
    } else {
        gcd(48_000, rate).max(1)
    };
    (48_000 / g) as usize
}

impl<'a> ClipDecoders<'a> {
    fn new(plan: &AudioRenderPlan, cancel: &'a AtomicBool) -> Result<ClipDecoders<'a>> {
        let mut sources = Vec::with_capacity(plan.tracks.len());
        let mut clips = Vec::with_capacity(plan.tracks.len());
        for track in &plan.tracks {
            let mut track_sources = Vec::with_capacity(track.clips.len());
            let mut track_clips = Vec::with_capacity(track.clips.len());
            for clip in &track.clips {
                if cancel.load(Ordering::SeqCst) {
                    return Err(ExportError::Cancelled);
                }
                let source = ClipSource::new(clip);
                let pcm_rate = if source.voice_isolation.is_none() {
                    pcm_source_rate(&source.path)
                } else {
                    None
                };
                let kind = if let Some(rate) = pcm_rate {
                    DecodeKind::Windowed {
                        step: source_grid_step(rate),
                        cache: Vec::new(),
                        cache_start: 0,
                        cache_frames: 0,
                        touch: 0,
                    }
                } else {
                    // Compressed sources (mid-stream seeks are not
                    // sample-exact) and voice-isolated clips (the spectral
                    // enhancement is a whole-clip process) stream forward
                    // through `editroom_media::ClipAudioReader` instead of
                    // being decoded whole into memory (issue 21).
                    DecodeKind::Sequential {
                        stream: SequentialStream::new(source.clone()),
                    }
                };
                track_clips.push(ClipDecoder {
                    frames: source.want_frames,
                    kind,
                });
                track_sources.push(source);
            }
            sources.push(track_sources);
            clips.push(track_clips);
        }
        Ok(ClipDecoders {
            sources,
            clips,
            tick: 0,
            cache_bytes: 0,
            cache_budget: MAX_CACHED_PCM_BYTES,
            error: None,
            cancel,
        })
    }

    /// Reads clip-local frames `[from, from + frames)` into `out`: a whole
    /// clip copies, while a windowed clip serves from its cached window and
    /// decodes as many further windows as the request spans (a speed > 10
    /// clip asks for more than one window's worth of source per chunk).
    /// Frames past the clip's end stay silence.
    fn read(&mut self, track: usize, clip: usize, from: usize, out: &mut [f32]) -> Result<()> {
        let want = out.len() / 2;
        out.fill(0.0);
        let frames = self.clips[track][clip].frames;
        if from >= frames || want == 0 {
            return Ok(());
        }
        if let DecodeKind::Sequential { stream } = &mut self.clips[track][clip].kind {
            let cancel = self.cancel;
            self.tick += 1;
            let tick = self.tick;
            stream.touch = tick;
            let before = stream.cache_bytes();
            let result = stream.read(from, out, cancel);
            let after = stream.cache_bytes();
            self.cache_bytes = self.cache_bytes.saturating_sub(before) + after;
            self.evict(track, clip);
            return result;
        }
        let need_end = from.saturating_add(want).min(frames);
        let mut pos = from;
        while pos < need_end {
            let (step, cache_start, cache_frames) = match &self.clips[track][clip].kind {
                DecodeKind::Windowed {
                    step,
                    cache_start,
                    cache_frames,
                    ..
                } => (*step, *cache_start, *cache_frames),
                DecodeKind::Sequential { .. } => unreachable!("handled above"),
            };
            if cache_frames > 0 && pos >= cache_start && pos < cache_start + cache_frames {
                // A cache hit: copy the covered part of the request.
                let copy_to = need_end.min(cache_start + cache_frames);
                self.tick += 1;
                let tick = self.tick;
                if let DecodeKind::Windowed { touch, cache, .. } = &mut self.clips[track][clip].kind
                {
                    *touch = tick;
                    let src = (pos - cache_start) * 2;
                    let len = (copy_to - pos) * 2;
                    let dst = (pos - from) * 2;
                    out[dst..dst + len].copy_from_slice(&cache[src..src + len]);
                }
                pos = copy_to;
                continue;
            }
            // A miss: decode the window that starts at `pos` and loop back
            // to copy from it.
            let w_from = pos;
            let w_frames = DECODE_WINDOW_FRAMES.min(frames - w_from);
            let decoded = self.sources[track][clip].decode_window(w_from, w_frames, step)?;
            self.tick += 1;
            let tick = self.tick;
            if let DecodeKind::Windowed {
                cache,
                cache_start,
                cache_frames,
                touch,
                ..
            } = &mut self.clips[track][clip].kind
            {
                self.cache_bytes = self.cache_bytes + decoded.capacity() * 4 - cache.capacity() * 4;
                *cache = decoded;
                *cache_start = w_from;
                *cache_frames = w_frames;
                *touch = tick;
            }
            self.evict(track, clip);
        }
        Ok(())
    }

    /// Drops the least recently used window caches — PCM seek windows and
    /// the sequential (compressed / voice-isolated) streams' produced
    /// windows alike — while they hold more than the cache budget
    /// (`cache_budget`, [`MAX_CACHED_PCM_BYTES`] unless a test raises it).
    /// A sequential stream whose window is dropped forgets its cached
    /// frames: a later read that needs them restarts from the clip's first
    /// frame (exact, just slower; the forward-only mixer rarely needs it).
    fn evict(&mut self, keep_track: usize, keep_clip: usize) {
        while self.cache_bytes > self.cache_budget {
            let mut oldest: Option<(u64, usize, usize)> = None;
            for (t, track) in self.clips.iter().enumerate() {
                for (c, clip) in track.iter().enumerate() {
                    if t == keep_track && c == keep_clip {
                        continue;
                    }
                    let (touch, has_cache) = match &clip.kind {
                        DecodeKind::Windowed {
                            touch,
                            cache_frames,
                            ..
                        } => (*touch, *cache_frames > 0),
                        DecodeKind::Sequential { stream } => {
                            // Eviction keeps the overlap tail; a stream
                            // holding only that tail has nothing left to
                            // give back and must not be picked again (the
                            // loop would never reach the budget).
                            (
                                stream.touch,
                                stream.cache.len() / 2 > SEQUENTIAL_OVERLAP_FRAMES,
                            )
                        }
                    };
                    if has_cache && oldest.is_none_or(|(t0, _, _)| touch < t0) {
                        oldest = Some((touch, t, c));
                    }
                }
            }
            let Some((_, t, c)) = oldest else {
                break;
            };
            match &mut self.clips[t][c].kind {
                DecodeKind::Windowed {
                    cache,
                    cache_frames,
                    ..
                } => {
                    self.cache_bytes -= cache.capacity() * 4;
                    *cache = Vec::new();
                    *cache_frames = 0;
                }
                DecodeKind::Sequential { stream } => {
                    self.cache_bytes -= stream.cache.capacity() * 4;
                    stream.evict_cache();
                    self.cache_bytes += stream.cache.capacity() * 4;
                }
            }
        }
    }
}

impl editroom_audio::ClipPcmSource for ClipDecoders<'_> {
    fn clip_frames(&mut self, track: usize, clip: usize) -> usize {
        self.clips[track][clip].frames
    }

    fn read_clip(&mut self, track: usize, clip: usize, from: usize, out: &mut [f32]) {
        if self.error.is_some() {
            out.fill(0.0);
            return;
        }
        if let Err(error) = self.read(track, clip, from, out) {
            out.fill(0.0);
            self.error = Some(error);
        }
    }
}

/// The interim mix while it is normalised: an in-memory buffer up to
/// [`MIX_MEMORY_CAP_BYTES`], a scratch file beyond that. Replaying it is how
/// the two-pass loudness normalisation (measure, plan the gain, apply it,
/// re-measure the limiter's effect) works without holding the mix in memory.
struct MixStore {
    memory: Vec<f32>,
    spill: Option<SpillFile>,
    frames: usize,
}

struct SpillFile {
    /// `None` once dropped: the file handle is closed before the path is
    /// removed, because Windows refuses to unlink an open file.
    file: Option<std::fs::File>,
    path: std::path::PathBuf,
}

impl Drop for SpillFile {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.path);
    }
}

static SPILL_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl MixStore {
    fn frames(&self) -> usize {
        self.frames
    }

    fn new() -> MixStore {
        MixStore {
            memory: Vec::new(),
            spill: None,
            frames: 0,
        }
    }

    /// Appends samples; spills to a scratch file in `scratch_dir` (or the
    /// system temp dir) once the in-memory part is full.
    fn push(&mut self, samples: &[f32], scratch_dir: Option<&Path>) -> std::io::Result<()> {
        self.frames += samples.len() / 2;
        if let Some(spill) = self.spill.as_mut()
            && let Some(file) = spill.file.as_mut()
        {
            return write_f32_le(file, samples);
        }
        let new_bytes = (self.memory.len() + samples.len()) * 4;
        if new_bytes <= MIX_MEMORY_CAP_BYTES {
            let needed = self.memory.len() + samples.len();
            if needed > self.memory.capacity() {
                let cap = MIX_MEMORY_CAP_BYTES / 4;
                let step = MIX_MEMORY_STEP_SAMPLES;
                let target = needed.div_ceil(step) * step;
                self.memory
                    .reserve_exact(target.min(cap) - self.memory.len());
            }
            self.memory.extend_from_slice(samples);
            return Ok(());
        }
        let dir = scratch_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        let n = SPILL_COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = dir.join(format!(".editroom-mix-{}-{n}.f32", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&path)?;
        write_f32_le(&mut file, &self.memory)?;
        write_f32_le(&mut file, samples)?;
        self.memory = Vec::new();
        self.memory.shrink_to_fit();
        self.spill = Some(SpillFile {
            file: Some(file),
            path,
        });
        Ok(())
    }

    /// Replays the whole mix in chunks of at most `chunk_frames` frames.
    fn replay(
        &mut self,
        chunk_frames: usize,
        mut on_chunk: impl FnMut(&[f32]) -> Result<()>,
    ) -> Result<()> {
        if let Some(spill) = self.spill.as_mut() {
            use std::io::{Read, Seek, SeekFrom};
            let file = spill.file.as_mut().ok_or_else(|| {
                ExportError::Io(std::io::Error::other("spill file already closed"))
            })?;
            file.seek(SeekFrom::Start(0)).map_err(ExportError::Io)?;
            let mut bytes = vec![0u8; chunk_frames * 2 * 4];
            let mut samples: Vec<f32> = Vec::with_capacity(chunk_frames * 2);
            loop {
                let mut filled = 0usize;
                while filled < bytes.len() {
                    let n = file.read(&mut bytes[filled..]).map_err(ExportError::Io)?;
                    if n == 0 {
                        break;
                    }
                    filled += n;
                }
                if filled == 0 {
                    break;
                }
                samples.clear();
                samples.extend(
                    bytes[..filled]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b)),
                );
                on_chunk(&samples)?;
                if filled < bytes.len() {
                    break;
                }
            }
            return Ok(());
        }
        let chunk = chunk_frames * 2;
        let mut offset = 0usize;
        while offset < self.memory.len() {
            let end = (offset + chunk).min(self.memory.len());
            on_chunk(&self.memory[offset..end])?;
            offset = end;
        }
        Ok(())
    }
}

/// Writes samples as little-endian f32 through a fixed-size buffer (a whole
/// spill of the in-memory mix must not need a second copy of itself).
fn write_f32_le(file: &mut std::fs::File, samples: &[f32]) -> std::io::Result<()> {
    const BLOCK: usize = 8192;
    let mut bytes = Vec::with_capacity(BLOCK * 4);
    for block in samples.chunks(BLOCK) {
        bytes.clear();
        for sample in block {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        file.write_all(&bytes)?;
    }
    Ok(())
}

/// Gain and optional true-peak limiter over a stream: the streaming form of
/// `editroom_audio`'s `process_with`, bit-identical to it.
struct ProcessStream {
    gain: f32,
    limiter: Option<editroom_audio::AlignedLimiter>,
}

impl ProcessStream {
    fn new(gain_db: f64, limit_db: Option<f64>) -> ProcessStream {
        ProcessStream {
            gain: 10.0_f64.powf(gain_db / 20.0) as f32,
            limiter: limit_db.map(editroom_audio::AlignedLimiter::new),
        }
    }

    /// Feeds a chunk; returns the processed samples available now.
    fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        match self.limiter.as_mut() {
            Some(limiter) => {
                let scaled: Vec<f32> = samples.iter().map(|v| *v * self.gain).collect();
                limiter.push(&scaled)
            }
            None => samples.iter().map(|v| *v * self.gain).collect(),
        }
    }

    fn finish(&mut self) -> Vec<f32> {
        match self.limiter.as_mut() {
            Some(limiter) => limiter.finish(),
            None => Vec::new(),
        }
    }
}

/// Replays the stored mix through `gain_db` and an optional limiter ceiling.
/// With `measure`, the replayed output is measured (the planner's rounds);
/// the caller's sink measures the final pass itself.
fn replay_through(
    store: &mut MixStore,
    gain_db: f64,
    limit_db: Option<f64>,
    cancel: &AtomicBool,
    measure_output: bool,
    mut on_output: impl FnMut(&[f32]) -> Result<()>,
) -> Result<Option<LoudnessResult>> {
    let mut meter = if measure_output {
        editroom_audio::LoudnessMeter::new(2, 48_000)
    } else {
        None
    };
    let mut process = ProcessStream::new(gain_db, limit_db);
    store.replay(MIX_CHUNK_FRAMES, |chunk| {
        if cancel.load(Ordering::SeqCst) {
            return Err(ExportError::Cancelled);
        }
        let out = process.push(chunk);
        if !out.is_empty() {
            if let Some(meter) = meter.as_mut() {
                meter.push(&out);
            }
            on_output(&out)?;
        }
        Ok(())
    })?;
    let tail = process.finish();
    if !tail.is_empty() {
        if let Some(meter) = meter.as_mut() {
            meter.push(&tail);
        }
        on_output(&tail)?;
    }
    Ok(meter.and_then(|m| m.finish()))
}

/// The final-pass sink: measures every emitted chunk and writes it on.
struct OutputSink<'a> {
    sink: &'a mut dyn AudioSink,
    meter: Option<editroom_audio::LoudnessMeter>,
}

impl OutputSink<'_> {
    fn write(&mut self, samples: &[f32]) -> Result<()> {
        if let Some(meter) = self.meter.as_mut() {
            meter.push(samples);
        }
        self.sink.write(samples).map_err(ExportError::Io)
    }

    fn finish(mut self) -> Option<LoudnessResult> {
        self.meter.take().and_then(|meter| meter.finish())
    }
}

/// Renders the plan as a stream: decodes and mixes chunk by chunk (bounded
/// memory, see [`editroom_audio::StreamMixer`]), normalises to the loudness
/// target through the same two-pass gain + true-peak limiter as
/// [`render_audio`], and hands the final samples to `sink` chunk by chunk.
///
/// The output is bit-identical to [`render_audio`] on the same plan: the
/// mix, the loudness measurement, the gain/limiter choices and the limiter
/// output run the same arithmetic. Nothing is held in memory except one
/// window of each active clip's PCM, the chunk buffers and the interim mix
/// up to [`MIX_MEMORY_CAP_BYTES`] (a longer mix spills to a scratch file in
/// `scratch_dir`, or the system temp dir, removed on drop).
///
/// `on_progress` receives a fraction 0.0..=1.0 as the render advances.
pub fn render_audio_to(
    plan: &AudioRenderPlan,
    cancel: &AtomicBool,
    scratch_dir: Option<&Path>,
    on_progress: &mut dyn FnMut(f64),
    sink: &mut dyn AudioSink,
) -> Result<AudioRenderReport> {
    if plan.sample_rate != 48_000 || plan.channels != 2 {
        return Err(ExportError::Unsupported(format!(
            "the DSP audio mix renders only 48 kHz stereo; the plan asked for {} Hz / {} channel(s)",
            plan.sample_rate, plan.channels
        )));
    }
    let rate = plan.sample_rate;
    let frames = render_frames(plan);
    if frames == 0 {
        return Ok(AudioRenderReport {
            frames: 0,
            before: None,
            after: None,
            gain_db: 0.0,
            limit_db: None,
            normalized: false,
        });
    }
    let mut source = ClipDecoders::new(plan, cancel)?;
    let mut timeline_tracks = Vec::with_capacity(plan.tracks.len());
    for track in &plan.tracks {
        let clips = track
            .clips
            .iter()
            .map(|clip| {
                let speed = if clip.speed.is_finite() && clip.speed > 0.0 {
                    clip.speed
                } else {
                    1.0
                };
                editroom_audio::StreamClip {
                    start: clip.timeline_start,
                    duration: clip.duration,
                    clip_start: clip.clip_start,
                    clip_duration: clip.clip_duration,
                    gain_db: clip.gain_db,
                    fade_in: clip.fade_in,
                    fade_out: clip.fade_out,
                    fade_in_curve: clip.fade_in_curve,
                    fade_out_curve: clip.fade_out_curve,
                    speed,
                    eq: clip.eq.filter(|eq| eq.active()),
                }
            })
            .collect();
        timeline_tracks.push(editroom_audio::StreamTrack {
            gain_db: track.gain_db,
            muted: track.muted,
            solo: track.solo,
            duck_under: track.duck_under,
            duck_db: track.duck_db,
            clips,
        });
    }
    // Pass 1: mix into the interim store and measure the mix. The master
    // limiter stays off here: the normalisation stage applies gain and
    // limiter over the stored mix.
    let mut meter = editroom_audio::LoudnessMeter::new(2, rate)
        .ok_or_else(|| ExportError::Unsupported("loudness meter needs 48 kHz stereo".into()))?;
    let mut store = MixStore::new();
    {
        let mut mixer =
            editroom_audio::StreamMixer::new(timeline_tracks, 0.0, None, frames, &mut source);
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(ExportError::Cancelled);
            }
            let chunk = mixer.next_chunk(MIX_CHUNK_FRAMES);
            if let Some(error) = mixer.source_mut().error.take() {
                return Err(error);
            }
            if chunk.is_empty() {
                break;
            }
            store.push(&chunk, scratch_dir).map_err(ExportError::Io)?;
            meter.push(&chunk);
            on_progress((mixer.produced() as f64 / frames as f64 * 0.5).min(0.5));
        }
        mixer.finish();
    }
    let first = meter.finish();
    let ceiling = plan.true_peak_db;

    // Plan the gain (replaying the stored mix for each limiter round), then
    // do the final pass straight into the sink, measuring the output.
    let mut output = OutputSink {
        sink,
        meter: editroom_audio::LoudnessMeter::new(2, rate),
    };
    let (gain_db, limit_db, normalized, before, after) = match plan.target_lufs {
        Some(target) if first.is_some() => {
            let first = first.expect("checked above");
            let mut replay_error: Option<ExportError> = None;
            let norm = editroom_audio::normalize_plan_with(
                |gain_db, limit_db| {
                    if replay_error.is_some() || cancel.load(Ordering::SeqCst) {
                        return None;
                    }
                    match replay_through(&mut store, gain_db, limit_db, cancel, true, |_| Ok(())) {
                        Ok(result) => result,
                        Err(error) => {
                            replay_error = Some(error);
                            None
                        }
                    }
                },
                first.clone(),
                target,
                ceiling,
                plan.force_limit,
            );
            if let Some(error) = replay_error {
                return Err(error);
            }
            match norm {
                Some(norm) => {
                    replay_through(
                        &mut store,
                        norm.gain_db,
                        norm.limit_db,
                        cancel,
                        false,
                        |chunk| output.write(chunk),
                    )?;
                    on_progress(1.0);
                    let after = output.finish();
                    (norm.gain_db, norm.limit_db, true, Some(norm.before), after)
                }
                None => {
                    // Too short or too quiet to measure (e.g. near-silence):
                    // like the original Exporter, leave the gain at 0 and
                    // still export; an equalizer in the chain keeps the
                    // limiter on.
                    let limit_db = if plan.force_limit {
                        Some(ceiling)
                    } else {
                        None
                    };
                    replay_through(&mut store, 0.0, limit_db, cancel, false, |chunk| {
                        output.write(chunk)
                    })?;
                    on_progress(1.0);
                    let processed = output.finish();
                    (0.0, limit_db, false, processed, None)
                }
            }
        }
        _ => {
            let limit_db = if plan.force_limit {
                Some(ceiling)
            } else {
                None
            };
            replay_through(&mut store, 0.0, limit_db, cancel, false, |chunk| {
                output.write(chunk)
            })?;
            on_progress(1.0);
            let processed = output.finish();
            (0.0, limit_db, false, processed, None)
        }
    };
    Ok(AudioRenderReport {
        frames: store.frames(),
        before,
        after,
        gain_db,
        limit_db,
        normalized,
    })
}

/// Renders the plan straight into a 32-bit float WAV at `path` (see
/// [`render_audio_to`]): the file is created with its final header and the
/// samples stream into it, so a long export never holds the mix in memory.
///
/// Contract: `path` is created (overwritten) directly — the header is
/// written before the first sample, so a failed or cancelled render leaves
/// a partial file behind. Callers that need atomic replacement (the
/// editor's export job, the MCP tool, `run::export`) write to a temporary
/// name and rename it into place (or remove it on failure) themselves.
pub fn render_audio_wav(
    plan: &AudioRenderPlan,
    cancel: &AtomicBool,
    path: &Path,
    scratch_dir: Option<&Path>,
    on_progress: &mut dyn FnMut(f64),
) -> Result<AudioRenderReport> {
    let frames = render_frames(plan);
    let mut writer = WavFileWriter::create(path, plan.sample_rate, plan.channels, frames)
        .map_err(ExportError::Io)?;
    let report = render_audio_to(plan, cancel, scratch_dir, on_progress, &mut writer)?;
    writer.finish().map_err(ExportError::Io)?;
    Ok(report)
}

/// Renders the plan straight into a 24-bit PCM WAV at `path` (the original
/// WAV export format: 48 kHz, 24-bit, stereo). The header is written up front
/// with the final lengths and the samples stream into the file through
/// [`render_audio_to`], so peak memory does not grow with the timeline's
/// length.
///
/// Contract: `path` is created (overwritten) directly — a failed or cancelled
/// render leaves a partial file behind. Callers that need atomic replacement
/// write to a temporary name and rename it into place (or remove it on
/// failure) themselves.
pub fn render_audio_wav_pcm24(
    plan: &AudioRenderPlan,
    cancel: &AtomicBool,
    path: &Path,
    scratch_dir: Option<&Path>,
    on_progress: &mut dyn FnMut(f64),
) -> Result<AudioRenderReport> {
    let frames = render_frames(plan);
    let mut writer = WavPcm24Writer::create(path, plan.sample_rate, plan.channels, frames)
        .map_err(ExportError::Io)?;
    let report = render_audio_to(plan, cancel, scratch_dir, on_progress, &mut writer)?;
    writer.finish().map_err(ExportError::Io)?;
    Ok(report)
}

/// Decodes every clip of the plan (48 kHz stereo via `editroom-media`),
/// mixes the tracks, applies the loudness target and/or limiter, and returns
/// the final interleaved samples with a report of what was measured.
///
/// This is [`render_audio_to`] **collected into one `Vec`**: it runs the
/// same streaming pipeline (windowed decoding, `StreamMixer`, loudness
/// replay) and then holds the whole finished mix in memory — a 1 h stereo
/// mix is 1.29 GiB, and the interim store spills to the **system temp
/// directory** (`std::env::temp_dir()`) when the mix outgrows
/// [`MIX_MEMORY_CAP_BYTES`]. It is kept for callers that want the samples
/// (tests, tools); everything that writes a file uses [`render_audio_wav`]
/// / [`render_audio_to`] with the output folder as `scratch_dir` (the
/// desktop shell's composed export included, issue 21).
///
/// The reference for "the streaming export equals the pre-Wave-4
/// whole-buffer implementation" lives in `tests/streaming_audio.rs`
/// (`legacy_render_audio`, copied from the implementation before this
/// change), which compares it bit for bit against [`render_audio_to`].
pub fn render_audio(
    plan: &AudioRenderPlan,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, AudioRenderReport)> {
    let mut samples = Vec::new();
    let report = render_audio_to(plan, cancel, None, &mut |_| {}, &mut samples)?;
    Ok((samples, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_the_original_eq_json_and_clamps() {
        let eq = parse_equalizer(&json!({
            "on": true, "cutRumble": true, "bass": 30.0, "mid": -3.5, "treble": 2.0
        }))
        .expect("active eq");
        assert_eq!(eq.bass, 12.0, "clamped to the ±12 dB range");
        assert_eq!(eq.mid, -3.5);
        assert!(eq.cut_rumble);
        // Off or flat settings are no filter at all.
        assert!(parse_equalizer(&json!({"on": false, "bass": 6.0})).is_none());
        assert!(parse_equalizer(&json!({"on": true, "bass": 0, "mid": 0, "treble": 0})).is_none());
        assert!(parse_equalizer(&json!("garbage")).is_none());
        // Missing keys take the original's defaults.
        let partial = parse_equalizer(&json!({"bass": 3.0})).expect("bass alone");
        assert!(partial.on);
        assert!(!partial.cut_rumble);
        assert_eq!(partial.mid, 0.0);
    }

    #[test]
    fn parses_fade_curves_and_voice_isolation() {
        assert_eq!(parse_fade_curve(Some(&json!("easeIn"))), FadeCurve::EaseIn);
        assert_eq!(parse_fade_curve(Some(&json!("smooth"))), FadeCurve::Smooth);
        assert_eq!(parse_fade_curve(Some(&json!("nope"))), FadeCurve::Linear);
        assert_eq!(parse_fade_curve(None), FadeCurve::Linear);
        assert_eq!(
            parse_voice_isolation(&json!({"on": true, "amount": 150.0})),
            Some(100.0)
        );
        assert_eq!(parse_voice_isolation(&json!({})), Some(100.0));
        assert_eq!(parse_voice_isolation(&json!({"on": false})), None);
        assert_eq!(parse_voice_isolation(&json!(null)), None);
    }

    #[test]
    fn render_audio_rejects_non_48k_stereo_plans() {
        let plan = AudioRenderPlan {
            sample_rate: 44_100,
            channels: 2,
            total: 1.0,
            target_lufs: None,
            true_peak_db: -1.5,
            force_limit: false,
            tracks: Vec::new(),
        };
        let cancel = AtomicBool::new(false);
        match render_audio(&plan, &cancel) {
            Err(ExportError::Unsupported(message)) => {
                assert!(message.contains("48 kHz stereo"), "{message}")
            }
            other => panic!("expected Unsupported, got {other:?}"),
        }
        let plan = AudioRenderPlan {
            channels: 1,
            ..plan
        };
        assert!(render_audio(&plan, &cancel).is_err());
    }

    /// A `seconds`-long 48 kHz mono PCM16 tone WAV.
    fn write_mono_wav(path: &Path, seconds: f64) {
        let rate = 48_000u32;
        let frames = (seconds * f64::from(rate)) as usize;
        let mut data = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f64 / f64::from(rate);
            let v = (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.5;
            data.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
        }
        let data_bytes = data.len() as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.extend_from_slice(&data);
        std::fs::write(path, out).expect("write wav");
    }

    fn plan_clip(path: &Path, seconds: f64) -> AudioClipPlan {
        AudioClipPlan {
            path: path.to_string_lossy().into_owned(),
            timeline_start: 0.0,
            duration: seconds,
            clip_start: 0.0,
            clip_duration: seconds,
            source_start: 0.0,
            speed: 1.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            eq: None,
            voice_isolation: None,
        }
    }

    #[test]
    fn decode_window_handles_a_start_inside_the_lead_in_and_off_phase_starts() {
        // Regression: a window starting at `0 < w_from < WINDOW_ROLL_FRAMES`
        // used to underflow `w_from - WINDOW_ROLL_FRAMES` (panic in debug).
        // With `pre = w_from` it decodes from the clip's start (frame 0) and
        // drops the lead — still on the source grid, still identical to the
        // whole-clip decode. Off-phase starts (step 160 = 44.1 kHz) and a
        // window starting a little past the roll-in are checked too.
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base).join("editroom-export-tests");
        std::fs::create_dir_all(&dir).expect("scratch");
        let wav = dir.join(format!("decode-window-{}.wav", std::process::id()));
        write_mono_wav(&wav, 1.0);
        let plan = plan_clip(&wav, 1.0);
        let source = ClipSource::new(&plan);
        let whole = source.decode_whole().expect("whole decode");
        assert_eq!(whole.len(), 48_000 * 2);
        let cases: [(usize, usize, usize); 8] = [
            (100, 800, 1),   // inside the lead-in (the underflow case)
            (100, 800, 160), // ... with a 44.1 kHz grid step
            (1, 10, 1),      // one frame in
            (WINDOW_ROLL_FRAMES, 1200, 160),
            (WINDOW_ROLL_FRAMES + 1, 1200, 160),
            (30_000, 1000, 160), // off-grid mid-clip start, 44.1 kHz step
            (30_001, 1000, 1),
            (47_000, 1000, 1), // runs to the clip's end
        ];
        for (w_from, w_frames, step) in cases {
            let window = source
                .decode_window(w_from, w_frames, step)
                .unwrap_or_else(|e| panic!("window {w_from}/{w_frames}/{step}: {e}"));
            assert_eq!(window.len(), w_frames * 2, "window {w_from}/{step} length");
            assert_eq!(
                window.as_slice(),
                &whole[w_from * 2..(w_from + w_frames) * 2],
                "window {w_from}/{w_frames} step {step} differs from the whole decode"
            );
        }
        let _ = std::fs::remove_file(&wav);
    }

    #[test]
    fn mix_store_spills_to_the_given_scratch_dir_and_removes_the_file() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::path::PathBuf::from(base)
            .join("editroom-export-tests")
            .join(format!("mix-store-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        let mut store = MixStore::new();
        // 5 x 8 MiB = 40 MiB: past the 32 MiB in-memory cap, so the mix
        // spills into the caller's scratch directory (never the system temp).
        let chunk = vec![0.25_f32; 1_048_576 * 2];
        for _ in 0..5 {
            store.push(&chunk, Some(&dir)).expect("push");
        }
        let spill = store.spill.as_ref().expect("spilled past the cap");
        assert_eq!(
            spill.path.parent(),
            Some(dir.as_path()),
            "the scratch file lives in the given directory"
        );
        assert!(spill.path.is_file());
        let size = std::fs::metadata(&spill.path).expect("stat").len();
        assert_eq!(size, 40 * 1024 * 1024);
        let spill_path = spill.path.clone();
        drop(store);
        assert!(
            !spill_path.exists(),
            "dropping the store removes its scratch file"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_writer_makes_a_well_formed_float_wav() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base).join("editroom-export-tests");
        std::fs::create_dir_all(&dir).expect("scratch");
        let path = dir.join(format!("wav-check-{}.wav", std::process::id()));
        let samples = vec![0.25_f32, -0.5, 0.0, 0.125];
        write_wav_f32(&path, &samples, 48_000, 2).expect("write wav");
        let bytes = std::fs::read(&path).expect("read wav");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 3, "IEEE float");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2, "stereo");
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            48_000
        );
        let data_at = bytes
            .windows(4)
            .position(|w| w == b"data")
            .expect("data chunk");
        let len = u32::from_le_bytes([
            bytes[data_at + 4],
            bytes[data_at + 5],
            bytes[data_at + 6],
            bytes[data_at + 7],
        ]) as usize;
        assert_eq!(len, samples.len() * 4);
        let first = f32::from_le_bytes([
            bytes[data_at + 8],
            bytes[data_at + 9],
            bytes[data_at + 10],
            bytes[data_at + 11],
        ]);
        assert_eq!(first, 0.25);
        let _ = std::fs::remove_file(&path);
    }
    #[test]
    fn pcm24_wav_writer_makes_a_well_formed_24bit_wav() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base).join("editroom-export-tests");
        std::fs::create_dir_all(&dir).expect("scratch");
        let path = dir.join(format!("wav-pcm24-check-{}.wav", std::process::id()));
        let samples = vec![1.0_f32, -1.0, 0.5, 0.0, f32::NAN, 2.0, -0.5, -2.0];
        write_wav_pcm24(&path, &samples, 48_000, 2).expect("write wav");
        let bytes = std::fs::read(&path).expect("read wav");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize,
            bytes.len() - 8
        );
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(
            u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            16
        );
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1, "PCM");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2, "stereo");
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            48_000
        );
        assert_eq!(
            u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]),
            48_000 * 6,
            "byte rate for 24-bit stereo"
        );
        assert_eq!(u16::from_le_bytes([bytes[32], bytes[33]]), 6, "block align");
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 24, "bits");
        assert_eq!(&bytes[36..40], b"data");
        let data_len = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]) as usize;
        assert_eq!(data_len, samples.len() * 3);
        assert_eq!(bytes.len(), 44 + data_len);
        let (chunks, remainder) = bytes[44..].as_chunks::<3>();
        assert!(remainder.is_empty());
        let triples = chunks;
        // Positive half: +1.0 -> 8388607 (2^23 - 1); negative half:
        // -1.0 -> -8388608 (-2^23); 0.5 -> 4194304 (0x400000).
        assert_eq!(triples[0], [0xFF, 0xFF, 0x7F]);
        assert_eq!(triples[1], [0x00, 0x00, 0x80]);
        assert_eq!(triples[2], [0x00, 0x00, 0x40]);
        assert_eq!(triples[3], [0x00, 0x00, 0x00]);
        assert_eq!(triples[4], [0x00, 0x00, 0x00], "NaN is silence");
        assert_eq!(triples[5], [0xFF, 0xFF, 0x7F], "clamped to +full scale");
        assert_eq!(triples[6], [0x00, 0x00, 0xC0], "-0.5");
        assert_eq!(triples[7], [0x00, 0x00, 0x80], "clamped to -full scale");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn pcm24_writer_streams_identically_and_checks_sizes() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base).join("editroom-export-tests");
        std::fs::create_dir_all(&dir).expect("scratch");
        let samples: Vec<f32> = (0..2000).map(|i| (i as f32 / 1000.0).sin() * 0.8).collect();
        let buffered_path = dir.join(format!("pcm24-buffered-{}.wav", std::process::id()));
        let streamed_path = dir.join(format!("pcm24-streamed-{}.wav", std::process::id()));
        write_wav_pcm24(&buffered_path, &samples, 48_000, 2).expect("buffered");
        let mut writer =
            WavPcm24Writer::create(&streamed_path, 48_000, 2, samples.len() / 2).expect("create");
        for chunk in samples.chunks(300) {
            writer.write(chunk).expect("write chunk");
        }
        writer.finish().expect("finish");
        assert_eq!(
            std::fs::read(&buffered_path).expect("read buffered"),
            std::fs::read(&streamed_path).expect("read streamed")
        );
        // A writer that wrote fewer frames than announced fails on finish.
        let short_path = dir.join(format!("pcm24-short-{}.wav", std::process::id()));
        let mut short = WavPcm24Writer::create(&short_path, 48_000, 2, 10).expect("create");
        short.write(&[0.0; 4]).expect("write");
        assert!(short.finish().is_err());
        // More than 4 GiB of 24-bit data is refused before writing anything.
        let huge_path = dir.join(format!("pcm24-huge-{}.wav", std::process::id()));
        let error = match WavPcm24Writer::create(&huge_path, 48_000, 2, 1_000_000_000) {
            Err(error) => error,
            Ok(_) => panic!("must refuse an over-4 GiB WAV"),
        };
        assert!(error.to_string().contains("4 GiB"), "{error}");
        assert!(!huge_path.exists());
        for path in [&buffered_path, &streamed_path, &short_path] {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn render_audio_wav_pcm24_streams_the_mix_and_is_cancellable() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base).join("editroom-export-tests");
        std::fs::create_dir_all(&dir).expect("scratch");
        let wav = dir.join(format!("pcm24-source-{}.wav", std::process::id()));
        let out = dir.join(format!("pcm24-render-{}.wav", std::process::id()));
        write_mono_wav(&wav, 0.25);
        let plan = AudioRenderPlan {
            sample_rate: 48_000,
            channels: 2,
            total: 0.25,
            target_lufs: None,
            true_peak_db: -1.1,
            force_limit: false,
            tracks: vec![AudioTrackPlan {
                gain_db: 0.0,
                muted: false,
                solo: false,
                duck_under: None,
                duck_db: -12.0,
                clips: vec![plan_clip(&wav, 0.25)],
            }],
        };
        let cancel = AtomicBool::new(false);
        let report = render_audio_wav_pcm24(&plan, &cancel, &out, Some(&dir), &mut |_| {})
            .expect("render pcm24 wav");
        assert_eq!(report.frames, 12_000);
        let bytes = std::fs::read(&out).expect("read rendered");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1, "PCM");
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 24, "24-bit");
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]) as usize,
            12_000 * 6
        );
        assert_eq!(bytes.len(), 44 + 12_000 * 6);
        // Cancellation stops the render and reports Cancelled.
        let cancelled = AtomicBool::new(true);
        let out_cancel = dir.join(format!("pcm24-cancel-{}.wav", std::process::id()));
        let error = render_audio_wav_pcm24(&plan, &cancelled, &out_cancel, Some(&dir), &mut |_| {})
            .expect_err("cancelled render must fail");
        assert!(matches!(error, ExportError::Cancelled), "{error:?}");
        for path in [&wav, &out, &out_cancel] {
            let _ = std::fs::remove_file(path);
        }
    }
    #[test]
    fn pcm24_writer_handles_partial_frames_and_rejects_overflow() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base).join("editroom-export-tests");
        std::fs::create_dir_all(&dir).expect("scratch");
        let tag = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let a = dir.join(format!("pcm24-frame-a-{tag}.wav"));
        let b = dir.join(format!("pcm24-frame-b-{tag}.wav"));
        write_wav_pcm24(&a, &[0.25, -0.25], 48_000, 2).expect("one frame");
        let mut writer = WavPcm24Writer::create(&b, 48_000, 2, 1).expect("create");
        // A frame split across two writes is buffered and written whole.
        writer.write(&[0.25]).expect("left half");
        writer.write(&[-0.25]).expect("right half");
        writer.finish().expect("finish");
        assert_eq!(
            std::fs::read(&a).expect("read a"),
            std::fs::read(&b).expect("read b")
        );

        // An odd sample count is refused outright, with no file created.
        let odd = dir.join(format!("pcm24-odd-{tag}.wav"));
        let error = write_wav_pcm24(&odd, &[0.1, 0.2, 0.3], 48_000, 2)
            .expect_err("odd samples must be refused");
        assert!(error.to_string().contains("whole frames"), "{error}");
        assert!(!odd.exists());

        // A writer left holding half a frame fails on finish.
        let half_path = dir.join(format!("pcm24-half-{tag}.wav"));
        let mut half = WavPcm24Writer::create(&half_path, 48_000, 2, 1).expect("create");
        half.write(&[0.0]).expect("buffer half a frame");
        let error = half.finish().expect_err("half a frame must fail");
        assert!(error.to_string().contains("pending"), "{error}");

        // Writing past the announced frame count is refused; finish still
        // succeeds with exactly the announced frames.
        let over_path = dir.join(format!("pcm24-over-{tag}.wav"));
        let mut over = WavPcm24Writer::create(&over_path, 48_000, 2, 1).expect("create");
        over.write(&[0.0, 0.0]).expect("one frame");
        let error = over.write(&[0.0]).expect_err("over-write must fail");
        assert!(error.to_string().contains("exceed"), "{error}");
        over.finish().expect("announced frames are present");
        assert_eq!(std::fs::read(&over_path).expect("read over").len(), 44 + 6);

        // An oversized single write is refused without touching the file.
        let bulk_path = dir.join(format!("pcm24-bulk-{tag}.wav"));
        let mut bulk = WavPcm24Writer::create(&bulk_path, 48_000, 2, 1).expect("create");
        assert!(bulk.write(&[0.0, 0.0, 0.0]).is_err());
        bulk.write(&[0.0, 0.0]).expect("write after refused bulk");
        bulk.finish().expect("finish");
        assert_eq!(std::fs::read(&bulk_path).expect("read bulk").len(), 44 + 6);

        for path in [&a, &b, &half_path, &over_path, &bulk_path] {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Issue 41: a sequential (compressed / voice-isolated) stream whose
    /// cached window the 48 MiB LRU budget evicts must keep the 1–2 frame
    /// tail the mixer's next forward read overlaps. Dropping the whole
    /// window made that overlap look like a backwards read and restarted
    /// the stream from the clip's first frame on every chunk (for a
    /// voice-isolated clip: re-running the two analysis passes), an
    /// O(duration²) re-decode per stream once ~128 streams are active.
    #[test]
    fn evicting_a_sequential_window_keeps_the_forward_overlap_without_a_restart() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base)
            .join("editroom-export-tests")
            .join(format!("evict-overlap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        let wav = dir.join("evict-tone.wav");
        write_mono_wav(&wav, 3.0);
        let plan = plan_clip(&wav, 3.0);
        let source = ClipSource::new(&plan);
        let cancel = AtomicBool::new(false);

        // The same reads without eviction are the reference.
        let mut reference = SequentialStream::new(source.clone());
        let mut reference_first = vec![0.0_f32; 48_001 * 2];
        reference
            .read(0, &mut reference_first, &cancel)
            .expect("reference first chunk");
        let mut reference_second = vec![0.0_f32; 48_001 * 2];
        reference
            .read(48_000, &mut reference_second, &cancel)
            .expect("reference second chunk");
        let mut reference_two_frame = vec![0.0_f32; 24_002 * 2];
        reference
            .read(95_999, &mut reference_two_frame, &cancel)
            .expect("reference two-frame overlap");

        let mut stream = SequentialStream::new(source);
        let mut first = vec![0.0_f32; 48_001 * 2];
        stream.read(0, &mut first, &cancel).expect("first chunk");
        assert_eq!(first, reference_first);
        assert_eq!(stream.restarts, 0);
        assert_eq!(stream.cache.len() / 2, 48_001, "the first chunk is cached");

        // Evicted under budget pressure: only the overlap tail remains.
        stream.evict_cache();
        assert_eq!(
            stream.cache.len() / 2,
            SEQUENTIAL_OVERLAP_FRAMES,
            "eviction keeps the overlap tail"
        );
        // The mixer's next chunk reads 1 timeline frame back from what the
        // stream produced (the interpolation lookahead).
        let mut second = vec![0.0_f32; 48_001 * 2];
        stream
            .read(48_000, &mut second, &cancel)
            .expect("second chunk");
        assert_eq!(second, reference_second);
        assert_eq!(
            stream.restarts, 0,
            "the 1-frame overlap after eviction must not restart the stream"
        );

        // A fractional-speed piece boundary can overlap by two frames; the
        // retained tail covers that too.
        stream.evict_cache();
        assert_eq!(stream.cache.len() / 2, SEQUENTIAL_OVERLAP_FRAMES);
        let mut two_frame = vec![0.0_f32; 24_002 * 2];
        stream
            .read(95_999, &mut two_frame, &cancel)
            .expect("two-frame overlap");
        assert_eq!(two_frame, reference_two_frame);
        assert_eq!(stream.restarts, 0, "a 2-frame overlap must not restart");

        // A read before the retained tail is the documented defensive path:
        // it restarts from the clip's first frame and stays exact.
        let mut again = vec![0.0_f32; 100 * 2];
        stream.read(0, &mut again, &cancel).expect("backward read");
        assert_eq!(stream.restarts, 1);
        assert_eq!(&again[..], &reference_first[..200]);

        let _ = std::fs::remove_file(&wav);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue 41: through the real `ClipDecoders` cache budget — 140
    /// overlapping 3 s compressed clips hold 140 x 48001-frame windows
    /// (~51 MiB) over the 48 MiB cap, so the LRU evicts, and the mixer's
    /// next 1-frame-overlap read of every clip must be served without a
    /// restart (and the eviction loop must make progress, not spin).
    #[test]
    fn clip_decoders_evict_sequential_windows_without_restarting_forward_reads() {
        let Some(ffmpeg) = crate::locate_ffmpeg() else {
            eprintln!("skipping: no ffmpeg to generate the compressed fixture");
            return;
        };
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base)
            .join("editroom-export-tests")
            .join(format!("evict-budget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        let aac = dir.join("evict-tone.m4a");
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=330:sample_rate=44100:duration=3",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-ar",
                "44100",
            ])
            .arg(&aac)
            .status();
        if !status.is_ok_and(|status| status.success()) || !aac.is_file() {
            eprintln!("skipping: ffmpeg could not encode the AAC fixture");
            let _ = std::fs::remove_file(&aac);
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        const CLIPS: usize = 140;
        let clips: Vec<AudioClipPlan> = (0..CLIPS)
            .map(|_| {
                let mut clip = plan_clip(&aac, 3.0);
                clip.path = aac.to_string_lossy().into_owned();
                clip
            })
            .collect();
        let plan = AudioRenderPlan {
            sample_rate: 48_000,
            channels: 2,
            total: 3.0,
            target_lufs: None,
            true_peak_db: -1.5,
            force_limit: false,
            tracks: vec![AudioTrackPlan {
                gain_db: 0.0,
                muted: false,
                solo: false,
                duck_under: None,
                duck_db: -12.0,
                clips,
            }],
        };
        let cancel = AtomicBool::new(false);
        let mut decoders = ClipDecoders::new(&plan, &cancel).expect("decoders");
        let mut out = vec![0.0_f32; 48_001 * 2];
        for clip in 0..CLIPS {
            decoders
                .read(0, clip, 0, &mut out)
                .unwrap_or_else(|e| panic!("clip {clip} first chunk: {e}"));
        }
        let evicted = (0..CLIPS)
            .filter(|&clip| match &decoders.clips[0][clip].kind {
                DecodeKind::Sequential { stream } => {
                    stream.cache.len() / 2 <= SEQUENTIAL_OVERLAP_FRAMES
                }
                DecodeKind::Windowed { .. } => false,
            })
            .count();
        assert!(
            evicted > 0,
            "the 140 windows (~51 MiB) must exceed the 48 MiB budget and evict"
        );
        assert!(
            decoders.cache_bytes <= MAX_CACHED_PCM_BYTES + CLIPS * SEQUENTIAL_OVERLAP_FRAMES * 16,
            "cache_bytes {} not bounded after eviction",
            decoders.cache_bytes
        );
        // The mixer's next chunk starts 1 frame before the previous end.
        for clip in 0..CLIPS {
            decoders
                .read(0, clip, 48_000, &mut out)
                .unwrap_or_else(|e| panic!("clip {clip} second chunk: {e}"));
        }
        for (clip, decoder) in decoders.clips[0].iter().enumerate() {
            if let DecodeKind::Sequential { stream } = &decoder.kind {
                assert_eq!(
                    stream.restarts, 0,
                    "clip {clip} restarted from its first frame on the forward overlap"
                );
            }
        }
        let _ = std::fs::remove_file(&aac);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// Issue 44: the mixer's forward overlap is not only the 1-frame
    /// interpolation lookahead — at a fractional-speed piece boundary
    /// (`48_000 x 1.0001 = 48_004.8` source frames) a read starts 2 frames
    /// back (`MAX_CLIP_READ_OVERLAP_FRAMES`). Drive the real `StreamMixer`
    /// through `ClipDecoders` over a plan whose 140 sequential clip windows
    /// exceed the 48 MiB budget: the 2-frame overlap after an eviction must
    /// stay a cache hit (no stream restarts) and the mix must be
    /// bit-identical to the same plan rendered with no eviction at all.
    #[test]
    fn the_mixer_two_frame_overlap_survives_eviction_bit_exactly() {
        let Some(ffmpeg) = crate::locate_ffmpeg() else {
            eprintln!("skipping: no ffmpeg to generate the compressed fixture");
            return;
        };
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base)
            .join("editroom-export-tests")
            .join(format!("evict-speed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        let aac = dir.join("evict-speed.m4a");
        const SECONDS: f64 = 1.1;
        const SPEED: f64 = 1.0001;
        // 140 first-chunk windows (~384 KB each, ~52.5 MiB) exceed the 48 MiB
        // budget, so the LRU evicts before the second chunk reads the tails.
        const CLIPS: usize = 140;
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=330:sample_rate=44100:duration=1.1",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-ar",
                "44100",
            ])
            .arg(&aac)
            .status();
        if !status.is_ok_and(|status| status.success()) || !aac.is_file() {
            eprintln!("skipping: ffmpeg could not encode the AAC fixture");
            let _ = std::fs::remove_file(&aac);
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let mut clip = plan_clip(&aac, SECONDS);
        clip.path = aac.to_string_lossy().into_owned();
        clip.speed = SPEED;
        let plan = AudioRenderPlan {
            sample_rate: 48_000,
            channels: 2,
            total: SECONDS,
            target_lufs: None,
            true_peak_db: -1.5,
            force_limit: false,
            tracks: vec![AudioTrackPlan {
                gain_db: 0.0,
                muted: false,
                solo: false,
                duck_under: None,
                duck_db: -12.0,
                clips: vec![clip; CLIPS],
            }],
        };
        let cancel = AtomicBool::new(false);
        // The two-frame overlap needs a chunk boundary that falls between
        // source frames; the shared bound is what the retained tail keeps.
        let boundary = MIX_CHUNK_FRAMES as f64 * SPEED;
        assert!(
            boundary.fract() != 0.0,
            "the test needs a fractional source-frame chunk boundary (got {boundary})"
        );
        assert_eq!(editroom_audio::MAX_CLIP_READ_OVERLAP_FRAMES, 2);

        fn run(
            plan: &AudioRenderPlan,
            cancel: &AtomicBool,
            cache_budget: usize,
        ) -> (Vec<f32>, usize, usize, usize) {
            let mut source = ClipDecoders::new(plan, cancel).expect("decoders");
            source.cache_budget = cache_budget;
            let tracks: Vec<editroom_audio::StreamTrack> = plan
                .tracks
                .iter()
                .map(|track| editroom_audio::StreamTrack {
                    gain_db: track.gain_db,
                    muted: track.muted,
                    solo: track.solo,
                    duck_under: track.duck_under,
                    duck_db: track.duck_db,
                    clips: track
                        .clips
                        .iter()
                        .map(|clip| editroom_audio::StreamClip {
                            start: clip.timeline_start,
                            duration: clip.duration,
                            clip_start: clip.clip_start,
                            clip_duration: clip.clip_duration,
                            gain_db: clip.gain_db,
                            fade_in: clip.fade_in,
                            fade_out: clip.fade_out,
                            fade_in_curve: clip.fade_in_curve,
                            fade_out_curve: clip.fade_out_curve,
                            speed: clip.speed,
                            eq: clip.eq.filter(|eq| eq.active()),
                        })
                        .collect(),
                })
                .collect();
            let frames = render_frames(plan);
            let mut mixer =
                editroom_audio::StreamMixer::new(tracks, 0.0, None, frames, &mut source);
            let mut output = Vec::with_capacity(frames * 2);
            loop {
                let chunk = mixer.next_chunk(MIX_CHUNK_FRAMES);
                if let Some(error) = mixer.source_mut().error.take() {
                    panic!("mix failed: {error}");
                }
                if chunk.is_empty() {
                    break;
                }
                output.extend_from_slice(&chunk);
            }
            let _ = mixer.finish();
            let source = mixer.source_mut();
            let (mut evicted, mut restarts, mut max_overlap) = (0, 0, 0);
            for clip in &source.clips[0] {
                if let DecodeKind::Sequential { stream } = &clip.kind {
                    if stream.evictions > 0 {
                        evicted += 1;
                    }
                    restarts += stream.restarts;
                    max_overlap = max_overlap.max(stream.max_overlap);
                }
            }
            (output, evicted, restarts, max_overlap)
        }

        let (evicting, evicted_clips, evicting_restarts, evicting_overlap) =
            run(&plan, &cancel, MAX_CACHED_PCM_BYTES);
        let (reference, reference_evictions, reference_restarts, reference_overlap) =
            run(&plan, &cancel, usize::MAX);
        assert!(
            evicted_clips > 0,
            "the {CLIPS} clip windows must exceed the 48 MiB budget and evict"
        );
        assert_eq!(
            reference_evictions, 0,
            "the reference runs without eviction"
        );
        assert_eq!(
            evicting_restarts, 0,
            "an evicted stream restarted instead of serving the forward overlap"
        );
        assert_eq!(reference_restarts, 0);
        assert_eq!(
            evicting_overlap,
            editroom_audio::MAX_CLIP_READ_OVERLAP_FRAMES,
            "the real mixer must ask for the 2-frame overlap the tail exists for"
        );
        assert_eq!(
            reference_overlap,
            editroom_audio::MAX_CLIP_READ_OVERLAP_FRAMES
        );
        assert_eq!(evicting.len(), render_frames(&plan) * 2);
        assert_eq!(evicting.len(), reference.len());
        assert!(
            evicting.iter().zip(&reference).any(|(a, _)| *a != 0.0),
            "the mix is silent"
        );
        assert!(
            evicting
                .iter()
                .zip(&reference)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "the evicting mix must be bit-identical to the no-eviction reference"
        );
        let _ = std::fs::remove_file(&aac);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
