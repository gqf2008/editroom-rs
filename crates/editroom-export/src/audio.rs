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
//! Speed: a clip at `speed != 1` is resampled by linear interpolation, so
//! its pitch follows its speed ("tape" mode); the original preserves pitch
//! for retimed clips. This is noted in the export plan's `notes`.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use editroom_audio::fade::FadeCurve;
use editroom_audio::loudness::CEILING_LOSSY_DBTP;
use editroom_audio::{
    Equalizer, LoudnessResult, MixClip, MixTimeline, MixTrack, apply_normalization, limit_aligned,
    measure, mix, normalize_plan,
};
use serde_json::Value;

use crate::error::{ExportError, Result};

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

/// Decodes every clip of the plan (48 kHz stereo via `editroom-media`),
/// mixes the tracks, applies the loudness target and/or limiter, and returns
/// the final interleaved samples with a report of what was measured.
pub fn render_audio(
    plan: &AudioRenderPlan,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, AudioRenderReport)> {
    if plan.sample_rate != 48_000 || plan.channels != 2 {
        return Err(ExportError::Unsupported(format!(
            "the DSP audio mix renders only 48 kHz stereo; the plan asked for {} Hz / {} channel(s)",
            plan.sample_rate, plan.channels
        )));
    }
    let rate = plan.sample_rate;
    let mut mix_tracks: Vec<MixTrack> = Vec::with_capacity(plan.tracks.len());
    for track in &plan.tracks {
        let mut mix_track = MixTrack {
            gain_db: track.gain_db,
            muted: track.muted,
            solo: track.solo,
            duck_under: track.duck_under,
            duck_db: track.duck_db,
            clips: Vec::with_capacity(track.clips.len()),
        };
        for clip in &track.clips {
            if cancel.load(Ordering::SeqCst) {
                return Err(ExportError::Cancelled);
            }
            let speed = if clip.speed.is_finite() && clip.speed > 0.0 {
                clip.speed
            } else {
                1.0
            };
            let source_span = (clip.duration * speed).max(0.0);
            let from = Duration::from_secs_f64(clip.source_start.max(0.0));
            let to = Duration::from_secs_f64((clip.source_start.max(0.0) + source_span).max(0.0));
            let pcm = editroom_media::decode_audio_stereo(Path::new(&clip.path), from, to, rate)
                .map_err(|error| ExportError::Audio(format!("decoding {}: {error}", clip.path)))?;
            let mut samples = pcm.samples;
            let want_frames = (source_span * f64::from(rate)).round() as usize;
            // Line up a decode that starts later than requested with silence,
            // and one that starts early by dropping its lead.
            let delta = pcm.start.as_secs_f64() - from.as_secs_f64();
            let shift = (delta * f64::from(rate)).round() as i64;
            if shift > 0 {
                let mut padded = vec![0.0_f32; shift as usize * 2];
                padded.extend_from_slice(&samples);
                samples = padded;
            } else if shift < 0 {
                let skip = (-shift) as usize * 2;
                samples = samples.into_iter().skip(skip).collect();
            }
            samples.resize(want_frames * 2, 0.0);
            if let Some(amount) = clip.voice_isolation {
                samples = editroom_audio::enhance::mix_voice_isolation(&samples, amount);
            }
            mix_track.clips.push(MixClip {
                start: clip.timeline_start,
                duration: clip.duration,
                clip_start: clip.clip_start,
                clip_duration: clip.clip_duration,
                pcm: samples,
                gain_db: clip.gain_db,
                fade_in: clip.fade_in,
                fade_out: clip.fade_out,
                fade_in_curve: clip.fade_in_curve,
                fade_out_curve: clip.fade_out_curve,
                speed,
                eq: clip.eq,
            });
        }
        mix_tracks.push(mix_track);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(ExportError::Cancelled);
    }
    let timeline = MixTimeline {
        tracks: mix_tracks,
        master_gain_db: 0.0,
        limiter_ceiling_db: None,
    };
    let mixed = mix(&timeline, plan.total);
    let frames = mixed.len() / 2;
    if mixed.is_empty() {
        return Ok((
            mixed,
            AudioRenderReport {
                frames,
                before: None,
                after: None,
                gain_db: 0.0,
                limit_db: None,
                normalized: false,
            },
        ));
    }
    let ceiling = plan.true_peak_db;
    let (processed, report) = match plan.target_lufs {
        Some(target) => match normalize_plan(&mixed, 2, target, ceiling, plan.force_limit) {
            Some(norm) => {
                let processed = apply_normalization(&mixed, 2, &norm);
                let after = measure(&processed, 2, rate);
                (
                    processed,
                    AudioRenderReport {
                        frames,
                        before: Some(norm.before),
                        after,
                        gain_db: norm.gain_db,
                        limit_db: norm.limit_db,
                        normalized: true,
                    },
                )
            }
            None => {
                // Too short or too quiet to measure (e.g. near-silence):
                // like the original Exporter, leave the gain at 0 and still
                // export; an equalizer in the chain keeps the limiter on.
                let (processed, limit_db) = if plan.force_limit {
                    (limit_aligned(ceiling, &mixed), Some(ceiling))
                } else {
                    (mixed, None)
                };
                let before = measure(&processed, 2, rate);
                (
                    processed,
                    AudioRenderReport {
                        frames,
                        before,
                        after: None,
                        gain_db: 0.0,
                        limit_db,
                        normalized: false,
                    },
                )
            }
        },
        None => {
            let (processed, limit_db) = if plan.force_limit {
                (limit_aligned(ceiling, &mixed), Some(ceiling))
            } else {
                (mixed, None)
            };
            let before = measure(&processed, 2, rate);
            (
                processed,
                AudioRenderReport {
                    frames,
                    before,
                    after: None,
                    gain_db: 0.0,
                    limit_db,
                    normalized: false,
                },
            )
        }
    };
    let mut processed = processed;
    processed.resize(frames * 2, 0.0);
    Ok((processed, report))
}

/// The default true-peak ceiling for lossy containers (dBTP).
pub const DEFAULT_TRUE_PEAK_DBTP: f64 = CEILING_LOSSY_DBTP;

/// The stand-in argument in an `ExportPlan::command` for the rendered audio
/// WAV; `export` writes the file next to the output and substitutes its path.
pub const AUDIO_INPUT_PLACEHOLDER: &str = "@@EDITROOM_AUDIO_WAV@@";

/// Writes interleaved f32 samples as a 32-bit float WAV (format tag 3) with
/// a `fact` chunk — the interim mix handed to ffmpeg for AAC/Opus encoding.
pub fn write_wav_f32(
    path: &Path,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
) -> std::io::Result<()> {
    let channels = channels.max(1);
    // RIFF/data sizes are 32-bit: refuse mixes that would overflow the
    // 4 GiB WAV limit instead of silently truncating the header.
    let data_bytes_u64 = (samples.len() as u64).checked_mul(4).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "WAV size overflow")
    })?;
    if data_bytes_u64 > u64::from(u32::MAX) - 48 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "rendered audio exceeds the 4 GiB WAV size limit",
        ));
    }
    let data_bytes = data_bytes_u64 as u32;
    let block_align = channels * 4;
    let byte_rate = sample_rate * u32::from(block_align);
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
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
    file.write_all(&((samples.len() / usize::from(channels)) as u32).to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_bytes.to_le_bytes())?;
    for sample in samples {
        file.write_all(&sample.to_le_bytes())?;
    }
    file.flush()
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
}
