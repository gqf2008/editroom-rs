//! The streaming audio render (`render_audio_to` / `render_audio_wav`) must
//! produce exactly the samples the whole-buffer render (`render_audio`) does:
//! windowed PCM decoding, chunked mixing, the streaming meter, the replay
//! based loudness planning and the streaming limiter are the same arithmetic
//! as the whole-buffer path, just without holding the mix in memory.
//!
//! Fixtures are generated here (WAV written by hand; compressed sources by
//! ffmpeg when the machine has it, skipped with a printed reason otherwise).

#[allow(dead_code)]
mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use editroom_audio::fade::FadeCurve;
use editroom_audio::{Equalizer, LoudnessResult};
use editroom_export::{
    AudioClipPlan, AudioRenderPlan, AudioRenderReport, AudioTrackPlan, WavFileWriter, render_audio,
    render_audio_wav, write_wav_f32,
};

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

    // A compressed clip (decoded whole: mid-stream seeks of AAC are not
    // sample-exact) and a voice-isolated clip (the spectral enhancement runs
    // over the whole clip), plus a normal PCM clip beside them.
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
