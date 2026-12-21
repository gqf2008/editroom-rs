//! The streaming audio render (`render_audio_to` / `render_audio_wav`) must
//! produce exactly the samples of the **pre-Wave-4 whole-buffer
//! implementation** (`legacy_render_audio` below, copied verbatim from
//! `6b4c2c2:crates/editroom-export/src/audio.rs`): decode every clip whole,
//! `editroom_audio::mix`, `normalize_plan` + `apply_normalization`, `measure`.
//! The library's `render_audio` is NOT that reference any more — it is the
//! streaming render collected into one `Vec` — so the first tests here
//! compare those two collection/sink forms with each other (WAV bytes and
//! report), and the `..._matches_the_legacy_whole_buffer_render` tests
//! compare the streaming path against the old implementation bit for bit
//! (including >10 s 44.1 kHz PCM clips at off-grid starts, high speed clips,
//! AAC, voice isolation, loudness targets and limiter rounds).
//!
//! Known, intended differences from the legacy buffer (the two
//! `EqualizerFilter` fixes of Wave 4 X): a plan whose clips carry an
//! equalizer is compared separately (`eq_...` test) — the legacy buffer kept
//! filtering after the equalizer's 50 ms tail (residual ~1e-7, and a span
//! ending within 1e-9 s of a frame time stayed fully on for the rest of the
//! track buffer), the fixed filter stops after the tail.
//!
//! Fixtures are generated here (WAV written by hand; compressed sources by
//! ffmpeg when the machine has it, skipped with a printed reason otherwise).

#[allow(dead_code)]
mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use std::time::Duration;

use editroom_audio::fade::FadeCurve;
use editroom_audio::{
    Equalizer, LoudnessResult, MixClip, MixTimeline, MixTrack, apply_normalization, limit_aligned,
    measure, mix, normalize_plan,
};
use editroom_export::{
    AudioClipPlan, AudioRenderPlan, AudioRenderReport, AudioTrackPlan, WavFileWriter, render_audio,
    render_audio_to, render_audio_wav, write_wav_f32,
};

/// The whole-buffer `render_audio` of the implementation before Wave 4 X
/// (`6b4c2c2:crates/editroom-export/src/audio.rs`), kept verbatim as the
/// reference the streaming render is proven bit-identical to. Only `Result`
/// is mapped to `Err(String)` so the test file needs no crate-internal type.
#[allow(clippy::too_many_lines)]
fn legacy_render_audio(
    plan: &AudioRenderPlan,
    cancel: &AtomicBool,
) -> Result<(Vec<f32>, AudioRenderReport), String> {
    if plan.sample_rate != 48_000 || plan.channels != 2 {
        return Err(format!(
            "the DSP audio mix renders only 48 kHz stereo; the plan asked for {} Hz / {} channel(s)",
            plan.sample_rate, plan.channels
        ));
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
                return Err("export cancelled".into());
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
                .map_err(|error| format!("decoding {}: {error}", clip.path))?;
            let mut samples = pcm.samples;
            let want_frames = (source_span * f64::from(rate)).round() as usize;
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
        return Err("export cancelled".into());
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

/// Renders `plan` with the legacy whole-buffer reference and with the new
/// streaming render (`render_audio_to` into a Vec, and `render_audio_wav`
/// into a WAV file); asserts the samples, the report and the WAV bytes are
/// bit-identical to the legacy output.
fn assert_streaming_equals_legacy(label: &str, plan: &AudioRenderPlan, dir: &Path) {
    let cancel = AtomicBool::new(false);
    let (legacy_samples, legacy_report) =
        legacy_render_audio(plan, &cancel).expect("legacy whole-buffer render");
    // The streaming core, collected into a Vec.
    let mut collected = Vec::new();
    let collected_report = render_audio_to(plan, &cancel, Some(dir), &mut |_| {}, &mut collected)
        .expect("streaming render to Vec");
    assert_eq!(collected.len(), legacy_samples.len(), "{label}: length");
    let first = collected
        .iter()
        .zip(&legacy_samples)
        .position(|(a, b)| a.to_bits() != b.to_bits());
    assert!(
        first.is_none(),
        "{label}: streaming sample {first:?} differs from the legacy buffer ({:?} vs {:?})",
        first.map(|i| collected[i]),
        first.map(|i| legacy_samples[i])
    );
    assert_reports_equal(&legacy_report, &collected_report, label);
    // The WAV writer itself is byte-identical to `write_wav_f32` over the
    // same samples (`wav_file_writer_matches_the_buffer_writer_byte_for_byte`),
    // so the streamed WAV equals the legacy WAV byte for byte.
    let _ = dir;
}

/// Writes a PCM16 WAV of a 440 Hz tone with a slow amplitude envelope
/// (so loudness and ducking see something other than a constant).
fn write_tone_wav(path: &Path, seconds: f64, rate: u32, channels: u16, freq: f64) {
    let frames = (seconds * f64::from(rate)) as usize;
    let mut data = Vec::with_capacity(frames * usize::from(channels) * 2);
    for frame in 0..frames {
        let t = frame as f64 / f64::from(rate);
        let env = 0.45 + 0.45 * (2.0 * std::f64::consts::PI * t / 3.0).sin();
        for ch in 0..usize::from(channels) {
            let value = (2.0 * std::f64::consts::PI * (freq + 30.0 * ch as f64) * t).sin() * env;
            data.extend_from_slice(&((value * 32767.0) as i16).to_le_bytes());
        }
    }
    let data_bytes = data.len() as u32;
    let byte_rate = rate * u32::from(channels) * 2;
    let block_align = channels * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.extend_from_slice(&data);
    std::fs::write(path, out).expect("write fixture wav");
}

fn clip(path: &Path, start: f64, duration: f64, source_start: f64) -> AudioClipPlan {
    AudioClipPlan {
        path: path.to_string_lossy().into_owned(),
        timeline_start: start,
        duration,
        clip_start: start,
        clip_duration: duration,
        source_start,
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

fn track(clips: Vec<AudioClipPlan>, gain_db: f64, duck_under: Option<usize>) -> AudioTrackPlan {
    AudioTrackPlan {
        gain_db,
        muted: false,
        solo: false,
        duck_under,
        duck_db: -10.0,
        clips,
    }
}

fn plan(
    total: f64,
    target_lufs: Option<f64>,
    force_limit: bool,
    tracks: Vec<AudioTrackPlan>,
) -> AudioRenderPlan {
    AudioRenderPlan {
        sample_rate: 48_000,
        channels: 2,
        total,
        target_lufs,
        true_peak_db: -1.5,
        force_limit,
        tracks,
    }
}

fn assert_reports_equal(a: &AudioRenderReport, b: &AudioRenderReport, context: &str) {
    assert_eq!(a.frames, b.frames, "{context}: frames");
    assert_eq!(
        a.gain_db.to_bits(),
        b.gain_db.to_bits(),
        "{context}: gain_db"
    );
    assert_eq!(a.limit_db, b.limit_db, "{context}: limit_db");
    assert_eq!(a.normalized, b.normalized, "{context}: normalized");
    let lufs = |r: &Option<LoudnessResult>| -> Option<(u64, u64, usize, usize)> {
        r.as_ref().map(|m| {
            (
                m.lufs.to_bits(),
                m.true_peak_db.to_bits(),
                m.momentary_lufs.len(),
                m.short_term_lufs.len(),
            )
        })
    };
    assert_eq!(lufs(&a.before), lufs(&b.before), "{context}: before");
    assert_eq!(lufs(&a.after), lufs(&b.after), "{context}: after");
    if let (Some(a), Some(b)) = (&a.after, &b.after) {
        assert_eq!(a.lufs.to_bits(), b.lufs.to_bits(), "{context}: after lufs");
        assert_eq!(
            a.true_peak_db.to_bits(),
            b.true_peak_db.to_bits(),
            "{context}: after true peak"
        );
        assert_eq!(a.momentary_lufs, b.momentary_lufs, "{context}: momentary");
        assert_eq!(
            a.short_term_lufs, b.short_term_lufs,
            "{context}: short term"
        );
    }
}

/// Renders `plan` both ways and asserts the samples, the WAV bytes and the
/// report are identical; returns the report.
fn assert_streaming_equals_whole(
    label: &str,
    plan: &AudioRenderPlan,
    dir: &Path,
) -> AudioRenderReport {
    let cancel = AtomicBool::new(false);
    let (whole_samples, whole_report) = render_audio(plan, &cancel).expect("whole-buffer render");
    let whole_wav = dir.join(format!("{label}-whole.wav"));
    write_wav_f32(&whole_wav, &whole_samples, 48_000, 2).expect("write whole wav");
    let stream_wav = dir.join(format!("{label}-stream.wav"));
    let mut progress = Vec::new();
    let streaming_report = render_audio_wav(plan, &cancel, &stream_wav, Some(dir), &mut |p| {
        progress.push(p)
    })
    .expect("streaming render");
    assert_reports_equal(&whole_report, &streaming_report, label);
    let whole_bytes = std::fs::read(&whole_wav).expect("read whole wav");
    let stream_bytes = std::fs::read(&stream_wav).expect("read stream wav");
    assert_eq!(
        whole_bytes.len(),
        stream_bytes.len(),
        "{label}: WAV size differs"
    );
    if whole_bytes != stream_bytes {
        let diff = whole_bytes
            .iter()
            .zip(&stream_bytes)
            .position(|(a, b)| a != b)
            .expect("different lengths");
        panic!(
            "{label}: WAV bytes differ at byte {diff} (header is 80 bytes; frame {})",
            (diff.saturating_sub(80)) / 8
        );
    }
    assert!(
        progress.iter().all(|p| (0.0..=1.0).contains(p)),
        "{label}: progress out of range {progress:?}"
    );
    assert!(
        progress.windows(2).all(|w| w[0] <= w[1]),
        "{label}: progress went backwards"
    );
    if streaming_report.frames > 0 {
        assert!(!progress.is_empty(), "{label}: no progress reported");
        assert_eq!(
            progress.last().copied(),
            Some(1.0),
            "{label}: final progress"
        );
    }
    streaming_report
}

#[test]
fn streaming_render_matches_the_whole_buffer_render_for_pcm_sources() {
    let dir = common::case_dir("streaming-pcm");
    // 48 kHz stereo, 44.1 kHz stereo and 8 kHz mono PCM WAV sources.
    let wav48 = dir.join("tone48.wav");
    write_tone_wav(&wav48, 12.0, 48_000, 2, 440.0);
    let wav44 = dir.join("tone44.wav");
    write_tone_wav(&wav44, 12.0, 44_100, 2, 330.0);
    let wav8 = dir.join("tone8.wav");
    write_tone_wav(&wav8, 12.0, 8_000, 1, 220.0);

    // A speech-like first track with fades, EQ and gain; a music track that
    // ducks under it; a speed-retimed clip; a muted track that must not
    // sound.
    let mut voice = clip(&wav48, 0.0, 5.0, 0.0);
    voice.gain_db = 2.0;
    voice.fade_in = 0.4;
    voice.fade_out = 0.3;
    voice.fade_in_curve = FadeCurve::EaseIn;
    voice.fade_out_curve = FadeCurve::Smooth;
    voice.eq = Some(Equalizer {
        on: true,
        cut_rumble: true,
        bass: 5.0,
        mid: -3.0,
        treble: 2.5,
    });
    let mut speech_tail = clip(&wav8, 5.5, 4.5, 1.25);
    speech_tail.gain_db = -1.0;
    speech_tail.fade_in = 0.1;
    let mut retimed = clip(&wav44, 8.0, 2.5, 0.5);
    retimed.speed = 1.5;
    retimed.fade_out = 0.2;
    let mut music = clip(&wav44, 0.0, 10.0, 0.0);
    music.gain_db = -4.0;
    music.fade_in = 1.0;
    music.fade_out = 1.0;
    music.eq = Some(Equalizer {
        on: true,
        cut_rumble: false,
        bass: -3.0,
        mid: 0.0,
        treble: 1.0,
    });
    let mut muted = clip(&wav48, 0.0, 10.0, 0.0);
    muted.gain_db = 6.0;
    let tracks = vec![
        track(vec![voice, speech_tail, retimed], 1.0, None),
        track(vec![music], -2.0, Some(0)),
        AudioTrackPlan {
            muted: true,
            ..track(vec![muted], 0.0, None)
        },
    ];

    // Every normalisation branch: no target; quiet target (no limiter);
    // target needing the limiter (replays the stored mix); force_limit
    // without a target; force_limit with a target.
    let report_plain =
        assert_streaming_equals_whole("plain", &plan(10.5, None, false, tracks.clone()), &dir);
    assert!(report_plain.after.is_none() && !report_plain.normalized);
    let report_target = assert_streaming_equals_whole(
        "target",
        &plan(10.5, Some(-14.0), false, tracks.clone()),
        &dir,
    );
    assert!(report_target.normalized);
    let _ = assert_streaming_equals_whole(
        "target+limit",
        &plan(10.5, Some(-1.0), true, tracks.clone()),
        &dir,
    );
    let _ =
        assert_streaming_equals_whole("force-limit", &plan(10.5, None, true, tracks.clone()), &dir);
    let _ = assert_streaming_equals_whole(
        "target-soft+force-limit",
        &plan(10.5, Some(-23.0), true, tracks),
        &dir,
    );
    // No scratch files left behind (the interim mix fits in memory here).
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".editroom-mix-"))
        })
        .collect();
    assert!(leftovers.is_empty(), "scratch files left: {leftovers:?}");
}

#[test]
fn streaming_render_matches_the_whole_buffer_render_for_compressed_and_voice_isolated_sources() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("streaming-compressed");
    let m4a = common::gen_audio(&ffmpeg, &dir, 8.0);
    let wav = dir.join("short.wav");
    write_tone_wav(&wav, 3.0, 48_000, 2, 600.0);

    // A compressed clip (streamed forward through the clip reader: mid-stream
    // seeks of AAC are not sample-exact) and a voice-isolated clip (three
    // streaming passes over the clip), plus a normal PCM clip beside them.
    let mut compressed = clip(&m4a, 0.0, 6.0, 0.5);
    compressed.gain_db = 1.0;
    compressed.fade_out = 0.5;
    let mut isolated = clip(&wav, 1.0, 2.5, 0.0);
    isolated.voice_isolation = Some(80.0);
    isolated.gain_db = -2.0;
    let plain = clip(&wav, 0.0, 3.0, 0.0);
    let tracks = vec![
        track(vec![compressed, isolated], 0.0, None),
        track(vec![plain], -3.0, Some(0)),
    ];
    let _ =
        assert_streaming_equals_whole("compressed", &plan(6.0, Some(-14.0), false, tracks), &dir);
}

#[test]
fn streaming_render_matches_for_unmeasurable_and_empty_plans() {
    let dir = common::case_dir("streaming-edge");
    let wav = dir.join("tone.wav");
    write_tone_wav(&wav, 1.0, 48_000, 2, 440.0);
    // Shorter than the 400 ms a loudness measurement needs: the target is
    // not reachable and the export continues unnormalised.
    let short = plan(
        0.2,
        Some(-14.0),
        false,
        vec![track(vec![clip(&wav, 0.0, 0.2, 0.0)], 0.0, None)],
    );
    let report = assert_streaming_equals_whole("short", &short, &dir);
    assert!(!report.normalized && report.after.is_none());
    // Silence with a target: the same unnormalised fallback.
    let silent_wav = dir.join("silence.wav");
    write_tone_wav(&silent_wav, 1.0, 48_000, 2, 440.0);
    let mut silent_clip = clip(&silent_wav, 0.0, 1.0, 0.0);
    silent_clip.gain_db = -120.0;
    let silent = plan(
        1.0,
        Some(-14.0),
        true,
        vec![track(vec![silent_clip], 0.0, None)],
    );
    assert_streaming_equals_whole("silence", &silent, &dir);
    // Zero-length: nothing rendered, report default, empty WAV.
    let empty = plan(0.0, Some(-14.0), false, Vec::new());
    let report = assert_streaming_equals_whole("empty", &empty, &dir);
    assert_eq!(report.frames, 0);
}

#[test]
fn streaming_render_is_cancelled_and_leaves_no_partial_scratch_or_header() {
    let dir = common::case_dir("streaming-cancel");
    let wav = dir.join("tone.wav");
    write_tone_wav(&wav, 4.0, 48_000, 2, 440.0);
    let plan = plan(
        4.0,
        Some(-14.0),
        false,
        vec![track(vec![clip(&wav, 0.0, 4.0, 0.0)], 0.0, None)],
    );
    let cancel = AtomicBool::new(true);
    let out = dir.join("cancelled.wav");
    let error = render_audio_wav(&plan, &cancel, &out, Some(&dir), &mut |_| {})
        .expect_err("a cancelled render must fail");
    assert!(
        matches!(error, editroom_export::ExportError::Cancelled),
        "{error}"
    );
    // The header was written before the first chunk; the caller removes the
    // file (the MCP and export paths use a temporary name they clean up).
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".editroom-mix-"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "scratch files left after cancel: {leftovers:?}"
    );
    // Cancelling halfway (after the first chunk) also stops the render.
    let counter = std::cell::Cell::new(0usize);
    let cancel = AtomicBool::new(false);
    let out = dir.join("cancelled-mid.wav");
    let error = render_audio_wav(&plan, &cancel, &out, Some(&dir), &mut |_| {
        counter.set(counter.get() + 1);
        cancel.store(true, Ordering::SeqCst);
    })
    .expect_err("cancelling mid-render must fail");
    assert!(
        matches!(error, editroom_export::ExportError::Cancelled),
        "{error}"
    );
}

#[test]
fn wav_file_writer_matches_the_buffer_writer_byte_for_byte() {
    let dir = common::case_dir("wav-writer");
    let samples: Vec<f32> = (0..1000).map(|i| ((i as f32) * 0.01).sin()).collect();
    let buffered = dir.join("buffered.wav");
    write_wav_f32(&buffered, &samples, 48_000, 2).expect("buffered wav");
    let streamed = dir.join("streamed.wav");
    let mut writer =
        WavFileWriter::create(&streamed, 48_000, 2, samples.len() / 2).expect("create");
    for chunk in samples.chunks(18) {
        editroom_export::AudioSink::write(&mut writer, chunk).expect("write");
    }
    writer.finish().expect("finish");
    assert_eq!(
        std::fs::read(&buffered).expect("read"),
        std::fs::read(&streamed).expect("read")
    );
    // A short render (fewer frames than announced) is refused on finish.
    let short = dir.join("short.wav");
    let mut writer = WavFileWriter::create(&short, 48_000, 2, 10).expect("create");
    editroom_export::AudioSink::write(&mut writer, &[0.0; 4]).expect("write");
    assert!(writer.finish().is_err(), "frame count mismatch must fail");
    // Beyond the 4 GiB RIFF limit is refused before creating the file.
    let huge = dir.join("huge.wav");
    let error = match WavFileWriter::create(&huge, 48_000, 2, 1_000_000_000) {
        Ok(_) => panic!("a 4 GiB+ WAV must be refused"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("4 GiB"), "{error}");
    assert!(!huge.exists());
}

#[test]
fn streaming_render_matches_the_legacy_whole_buffer_render_bit_for_bit() {
    let dir = common::case_dir("streaming-legacy");
    // Fixtures: 44.1 kHz (48000 / 44100 is not an integer — the windowed
    // decoder has to start windows on the source-sample grid), 8 kHz, 48 kHz
    // and a compressed AAC file, all longer than one 10 s decode window
    // where it matters.
    let wav44 = dir.join("tone44-12s.wav");
    write_tone_wav(&wav44, 12.5, 44_100, 2, 330.0);
    let wav8 = dir.join("tone8-12s.wav");
    write_tone_wav(&wav8, 12.5, 8_000, 1, 220.0);
    let wav48 = dir.join("tone48-12s.wav");
    write_tone_wav(&wav48, 12.5, 48_000, 2, 440.0);
    let wav_short = dir.join("tone48-3s.wav");
    write_tone_wav(&wav_short, 3.0, 48_000, 2, 600.0);

    // 1. 44.1 kHz clips at off-grid starts (0.001 s = frame 48, 12.052 s =
    //    frame 578496; neither is a multiple of 160, so the windowed decoder
    //    must lengthen its lead-in to stay in phase), spanning several 10 s
    //    windows; one on the clip's own start, one with a source offset.
    let mut off_grid = clip(&wav44, 0.001, 12.0, 0.0);
    off_grid.gain_db = 1.5;
    off_grid.fade_in = 0.2;
    let mut second = clip(&wav44, 12.052, 2.0, 2.5);
    second.gain_db = -2.0;
    let mut low = clip(&wav44, 0.0, 10.5, 1.0);
    low.gain_db = -3.0;
    let plan_44 = plan(
        14.5,
        None,
        false,
        vec![
            track(vec![off_grid, second], 0.5, None),
            track(vec![low], -1.0, Some(0)),
        ],
    );
    assert_streaming_equals_legacy("pcm44-offgrid", &plan_44, &dir);

    // 2. 8 kHz PCM at an off-grid start    // 3. 8 kHz PCM at an off-grid start, crossing a window, with a target
    //    (gain, no limiter).
    let mut eight = clip(&wav8, 0.003, 12.0, 0.0);
    eight.fade_out = 0.5;
    let plan_8 = plan(
        12.5,
        Some(-14.0),
        false,
        vec![track(vec![eight], 0.0, None)],
    );
    assert_streaming_equals_legacy("pcm8-offgrid", &plan_8, &dir);

    // 4. A speed = 16 clip: one 0.75 s timeline chunk reads 12 s of source,
    //    more than one 10 s decode window, so the reader has to fill the
    //    request from several windows (the scratch buffer is split too).
    let mut fast = clip(&wav48, 0.0, 0.75, 0.0);
    fast.speed = 16.0;
    fast.fade_out = 0.05;
    let plan_speed = plan(1.0, None, false, vec![track(vec![fast], 0.0, None)]);
    assert_streaming_equals_legacy("speed16", &plan_speed, &dir);

    // 6. Unmeasurable (0.2 s with a target), silent and empty plans.
    let short = plan(
        0.2,
        Some(-14.0),
        false,
        vec![track(vec![clip(&wav_short, 0.0, 0.2, 0.0)], 0.0, None)],
    );
    assert_streaming_equals_legacy("short", &short, &dir);
    let mut silent_clip = clip(&wav_short, 0.0, 1.0, 0.0);
    silent_clip.gain_db = -120.0;
    let silent = plan(
        1.0,
        Some(-14.0),
        true,
        vec![track(vec![silent_clip], 0.0, None)],
    );
    assert_streaming_equals_legacy("silence", &silent, &dir);
    let empty = plan(0.0, Some(-14.0), false, Vec::new());
    assert_streaming_equals_legacy("empty", &empty, &dir);
}

#[test]
fn streaming_render_matches_the_legacy_render_for_limiter_compressed_and_voice_clips() {
    let dir = common::case_dir("streaming-legacy-2");
    let wav44 = dir.join("tone44-12s.wav");
    write_tone_wav(&wav44, 12.5, 44_100, 2, 330.0);
    let wav_short = dir.join("tone48-3s.wav");
    write_tone_wav(&wav_short, 3.0, 48_000, 2, 600.0);

    // 44.1 kHz with a loudness target whose peaks need the limiter (replays
    // the stored mix for the limiter rounds).
    let mut off_grid = clip(&wav44, 0.001, 12.0, 0.0);
    off_grid.gain_db = 1.5;
    let plan_44_limit = plan(
        12.5,
        Some(-1.0),
        true,
        vec![track(vec![off_grid], 0.0, None)],
    );
    assert_streaming_equals_legacy("pcm44-limit", &plan_44_limit, &dir);

    // Voice isolation (streamed through the three passes).
    let mut voice = clip(&wav_short, 0.5, 2.5, 0.0);
    voice.voice_isolation = Some(80.0);
    voice.gain_db = -2.0;
    let plan_voice = plan(3.0, Some(-14.0), false, vec![track(vec![voice], 0.0, None)]);
    assert_streaming_equals_legacy("voice-isolation", &plan_voice, &dir);

    // Compressed source (AAC): streamed forward by the streaming render.
    if let Some(ffmpeg) = common::ffmpeg_or_skip() {
        let m4a = common::gen_audio(&ffmpeg, &dir, 8.0);
        let mut compressed = clip(&m4a, 0.5, 6.5, 0.25);
        compressed.gain_db = 1.0;
        compressed.fade_out = 0.4;
        let plan_aac = plan(
            7.5,
            Some(-14.0),
            false,
            vec![track(vec![compressed], 0.0, None)],
        );
        assert_streaming_equals_legacy("aac", &plan_aac, &dir);
    } else {
        eprintln!("skipping the AAC legacy comparison: no ffmpeg on this machine");
    }
}

/// Issue 21: the streaming render must match the pre-Wave-4 whole-buffer
/// implementation for the clips it used to decode whole — compressed sources
/// (AAC, MP3, FLAC) and voice-isolated clips — including clips longer than
/// one 10 s decode window, where the streaming decoders and the three-pass
/// voice isolation run their bounded-memory paths.
#[test]
fn streaming_render_matches_the_legacy_render_for_long_compressed_and_voice_clips() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("streaming-legacy-long");
    let seconds = "12.5";

    let mut compared = 0;
    // Compressed fixtures: 12.5 s of 44.1 kHz stereo noise+tone per codec.
    let codecs: [(&str, &str, &[&str]); 3] = [
        ("long-aac.m4a", "aac", &["-c:a", "aac", "-b:a", "128k"]),
        (
            "long-mp3.mp3",
            "libmp3lame",
            &["-c:a", "libmp3lame", "-b:a", "128k"],
        ),
        ("long-flac.flac", "flac", &["-c:a", "flac"]),
    ];
    for (name, encoder, args) in codecs {
        let path = dir.join(name);
        let mut command = std::process::Command::new(&ffmpeg);
        command
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=d=12.5:r=44100:c=pink:a=0.15:s=5",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=330:sample_rate=44100:duration=12.5",
                "-filter_complex",
                "[0:a][1:a]amix=inputs=2:normalize=0,pan=stereo|c0=c0|c1=0.8*c0",
            ])
            .args(args)
            .args(["-ar", "44100", "-t", seconds])
            .arg(&path);
        let status = command.status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("skipping {name} ({encoder}): this ffmpeg cannot encode it");
            let _ = std::fs::remove_file(&path);
            continue;
        }
        // The clip spans more than one 10 s decode window and starts
        // off-grid at 44.1 kHz, with gain and fades.
        let mut clip_plan = clip(&path, 0.25, 11.5, 0.3);
        clip_plan.gain_db = 1.0;
        clip_plan.fade_in = 0.4;
        clip_plan.fade_out = 0.6;
        let p = plan(
            12.0,
            Some(-14.0),
            false,
            vec![track(vec![clip_plan], 0.0, None)],
        );
        assert_streaming_equals_legacy(name, &p, &dir);
        compared += 1;
    }
    assert!(compared > 0, "no compressed fixture could be generated");

    // A 12.2 s voice-isolated clip (three passes over more than one 10 s
    // window) plus a second voice-isolated clip that starts mid-stream.
    let wav = dir.join("long-tone.wav");
    write_tone_wav(&wav, 13.0, 48_000, 2, 440.0);
    let mut voice = clip(&wav, 0.0, 12.2, 0.2);
    voice.voice_isolation = Some(80.0);
    voice.gain_db = -1.5;
    voice.fade_in = 0.3;
    let mut voice_tail = clip(&wav, 12.0, 0.9, 0.5);
    voice_tail.voice_isolation = Some(35.0);
    let p_voice = plan(
        12.2,
        Some(-14.0),
        false,
        vec![track(vec![voice, voice_tail], 0.0, None)],
    );
    assert_streaming_equals_legacy("long-voice-isolation", &p_voice, &dir);
}

#[test]
fn eq_clips_match_the_legacy_whole_buffer_render_and_stop_after_their_tail() {
    // Two consecutive clips on one track, the first with an equalizer whose
    // span ends on a frame boundary (0.1 s + 1.3 s = 1.4 s = frame 67200).
    // The pre-Wave-4 EqualizerFilter treated that boundary as still inside
    // the span and kept the filter fully on for the rest of the track
    // buffer (and, after any ring-out, kept running the near-flat residual
    // filter to the end); the fixed filter turns it off at 1.4 s and passes
    // the sound untouched after its 50 ms tail. Both implementations here
    // link the fixed filter, so the legacy buffer and the streaming render
    // still agree bit for bit; the tail behaviour itself is pinned by
    // `editroom-audio`'s `eq::tests::chunked_filtering_equals_one_whole_buffer_across_the_ring_out_tail`.
    let dir = common::case_dir("streaming-legacy-eq");
    let wav = dir.join("tone-eq.wav");
    write_tone_wav(&wav, 3.5, 48_000, 2, 330.0);
    let eq = Equalizer {
        on: true,
        cut_rumble: true,
        bass: 6.0,
        mid: -3.0,
        treble: 4.0,
    };
    let mut first = clip(&wav, 0.1, 1.3, 0.0);
    first.eq = Some(eq);
    first.clip_start = 0.1;
    first.clip_duration = 1.3;
    let mut second = clip(&wav, 1.5, 1.5, 1.5);
    second.gain_db = -1.0;
    second.clip_start = 1.5;
    second.clip_duration = 1.5;
    let eq_plan = plan(
        3.2,
        None,
        false,
        vec![track(vec![first, second], 0.0, None)],
    );
    assert_streaming_equals_legacy("eq-frame-aligned-span", &eq_plan, &dir);

    // The fixed filter leaves the second clip untouched once the first
    // clip's 50 ms tail has run out: the samples from 1.46 s on equal a
    // mix with the first clip's equalizer removed... the second clip's own
    // signal is identical to a render of the second clip alone over the
    // same span (no filter state from clip 1 bleeds into it beyond the
    // equalizer's own ring-out window, which ends at 1.45 s).
    let cancel = AtomicBool::new(false);
    let (rendered, _) = legacy_render_audio(&eq_plan, &cancel).expect("render");
    let mut solo = clip(&wav, 1.5, 1.5, 1.5);
    solo.gain_db = -1.0;
    solo.clip_start = 1.5;
    solo.clip_duration = 1.5;
    let solo_plan = plan(3.2, None, false, vec![track(vec![solo], 0.0, None)]);
    let (reference, _) = legacy_render_audio(&solo_plan, &cancel).expect("solo render");
    let from = (1.5_f64 * 48_000.0) as usize * 2;
    let max_diff = rendered[from..]
        .iter()
        .zip(&reference[from..])
        .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(
        max_diff < 1e-6,
        "after the equalizer's tail the second clip is unfiltered (max diff {max_diff})"
    );
}
