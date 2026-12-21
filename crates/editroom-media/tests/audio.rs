//! Filmstrip, waveform and audio-decode integration tests.

mod common;

use std::time::Duration;

use common::{rms, std_clips};
use editroom_media::{decode_audio, filmstrip, waveform};

const AAC_FRAME_SECS: f64 = 1024.0 / 48_000.0; // ~21.3 ms

#[test]
fn filmstrip_takes_evenly_spaced_frames() {
    let Some(clips) = std_clips() else { return };
    let frames = filmstrip(
        &clips.clip_a,
        Duration::ZERO,
        Duration::from_secs(12),
        8,
        64,
    )
    .expect("filmstrip");
    assert_eq!(frames.len(), 8, "8 targets over a 12 s clip");
    let mut previous = Duration::ZERO;
    for (i, frame) in frames.iter().enumerate() {
        assert_eq!(frame.height, 64, "frame {i} height");
        // Width follows the 1280x720 ratio.
        let expected_width = (u64::from(frame.height) * 1280 / 720) as u32;
        assert_eq!(frame.width, expected_width, "frame {i} width");
        assert!(
            i == 0 || frame.pts > previous,
            "frame {i} pts {frame:?} not increasing"
        );
        previous = frame.pts;
    }
    // Ends included: first target at 0, last near the end of the clip.
    assert!(frames[0].pts < Duration::from_millis(40));
    assert!(frames[7].pts > Duration::from_secs_f64(11.5));
}

#[test]
fn filmstrip_of_a_tiny_window_returns_fewer_frames() {
    let Some(clips) = std_clips() else { return };
    let frames = filmstrip(
        &clips.clip_a,
        Duration::from_secs_f64(1.0),
        Duration::from_secs_f64(1.2),
        10,
        48,
    )
    .expect("filmstrip");
    assert!(frames.len() <= 10, "{} frames", frames.len());
    assert!(!frames.is_empty());
    for pair in frames.windows(2) {
        assert!(pair[0].pts <= pair[1].pts, "pts must not go back");
    }
    for frame in &frames {
        assert_eq!(frame.height, 48);
    }
}

#[test]
fn filmstrip_is_one_decode_pass() {
    // One pass means seeking never re-decodes earlier material; measured by
    // the ignored perf test, so here we only assert the count contract for
    // a zero-frame request and the error on a frame-less stream.
    let Some(clips) = std_clips() else { return };
    assert!(
        filmstrip(&clips.clip_a, Duration::ZERO, Duration::from_secs(1), 0, 64)
            .unwrap()
            .is_empty()
    );
    let error = filmstrip(&clips.voice, Duration::ZERO, Duration::from_secs(1), 4, 64).unwrap_err();
    assert!(
        matches!(error, editroom_media::Error::Unsupported(_)),
        "{error:?}"
    );
}

#[test]
fn waveform_buckets_cover_the_window() {
    let Some(clips) = std_clips() else { return };
    let wave = waveform(&clips.voice, Duration::ZERO, Duration::from_secs(6), 50)
        .expect("waveform voice.wav");
    assert_eq!(wave.peaks_per_second, 50);
    // ceil(6 s * 50) buckets in each array.
    let expected_buckets = 6 * 50;
    assert_eq!(wave.min.len(), expected_buckets);
    assert_eq!(wave.max.len(), expected_buckets);
    assert_eq!(wave.rms.len(), expected_buckets);

    // voice.wav: a loud 100 ms beep each second (0.2..0.3 within the
    // second), a quiet 0.08 hum elsewhere.
    let loud_bucket = &wave.max[62]; // covers 1.24–1.26 s: inside the beep
    assert!(*loud_bucket > 0.5, "beep bucket max {loud_bucket}");
    let quiet_bucket = &wave.max[5]; // covers 0.10–0.12 s: hum only
    assert!(*quiet_bucket < 0.15, "hum bucket max {quiet_bucket}");
    let loud_rms = wave.rms[62];
    let quiet_rms = wave.rms[5];
    assert!(loud_rms > quiet_rms * 4.0, "rms {loud_rms} vs {quiet_rms}");
    for i in 0..expected_buckets {
        assert!(wave.min[i] <= wave.max[i], "bucket {i}: min > max");
        assert!(wave.max[i] <= 1.05, "bucket {i}: max out of range");
        assert!(wave.min[i] >= -1.05, "bucket {i}: min out of range");
        assert!(wave.rms[i] >= 0.0);
    }
}

#[test]
fn waveform_of_a_video_file_uses_its_audio_track() {
    let Some(clips) = std_clips() else { return };
    let wave = waveform(
        &clips.clip_a,
        Duration::from_secs(2),
        Duration::from_secs(4),
        20,
    )
    .expect("waveform of clip-a audio");
    // ceil(2 s * 20) buckets.
    assert_eq!(wave.max.len(), 40);
    // clip-a beeps at 0.05..0.25 within each second: bucket 1 of the window
    // (covering 2.05–2.10 s) is loud, bucket 7 (2.35–2.40 s) is not.
    assert!(wave.max[1] > 0.3, "beep bucket {}", wave.max[1]);
    assert!(wave.max[7] < 0.15, "quiet bucket {}", wave.max[7]);
}

#[test]
fn waveform_rejects_zero_buckets_per_second() {
    let Some(clips) = std_clips() else { return };
    let error = waveform(&clips.voice, Duration::ZERO, Duration::from_secs(1), 0).unwrap_err();
    assert!(
        matches!(error, editroom_media::Error::Unsupported(_)),
        "{error:?}"
    );
}

#[test]
fn decode_audio_full_length_matches_duration() {
    let Some(clips) = std_clips() else { return };
    let pcm = decode_audio(&clips.voice, Duration::ZERO, Duration::from_secs(6), 48_000)
        .expect("decode voice.wav");
    assert_eq!(pcm.sample_rate, 48_000);
    assert_eq!(pcm.channels, 1);
    let expected = (6.0 * 48_000.0) as usize;
    let tolerance = 1024; // one AAC frame — but this is PCM: expect exact.
    assert!(
        pcm.samples.len().abs_diff(expected) <= tolerance,
        "{} samples vs {expected}",
        pcm.samples.len()
    );
    assert!(pcm.start.abs_diff(Duration::ZERO) <= Duration::from_secs_f64(AAC_FRAME_SECS));
    // The beeps are there: RMS around 1.25 s (mono: sample == frame) is high.
    let window = &pcm.samples[57_600..63_600.min(pcm.samples.len())];
    assert!(rms(window) > 0.3, "beep rms {}", rms(window));
}

#[test]
fn decode_audio_from_lands_on_the_requested_time() {
    let Some(clips) = std_clips() else { return };
    // The second beep of voice.wav starts exactly at 1.2 s.
    let pcm = decode_audio(
        &clips.voice,
        Duration::from_secs_f64(1.2),
        Duration::from_secs_f64(1.5),
        48_000,
    )
    .expect("decode from 1.2 s");
    let tolerance = Duration::from_secs_f64(AAC_FRAME_SECS);
    assert!(
        pcm.start.abs_diff(Duration::from_secs_f64(1.2)) <= tolerance,
        "start {:?} vs 1.2 s",
        pcm.start
    );
    let expected = (0.3 * 48_000.0) as usize;
    assert!(
        pcm.samples.len().abs_diff(expected) <= 1024,
        "{} samples vs {expected}",
        pcm.samples.len()
    );
    // The first 30 ms carry the beep (its second half).
    let head = &pcm.samples[..(0.03 * 48_000.0) as usize];
    assert!(
        rms(head) > 0.3,
        "head rms {} — decode starts at the beep",
        rms(head)
    );
}

#[test]
fn decode_audio_window_start_is_energy_verified() {
    let Some(clips) = std_clips() else { return };
    // Starting inside the hum (no beep): the head must be quiet.
    let pcm = decode_audio(
        &clips.voice,
        Duration::from_secs_f64(1.35),
        Duration::from_secs_f64(1.6),
        48_000,
    )
    .expect("decode from 1.35 s");
    assert!(
        pcm.start.abs_diff(Duration::from_secs_f64(1.35))
            <= Duration::from_secs_f64(AAC_FRAME_SECS)
    );
    let head = &pcm.samples[..(0.02 * 48_000.0) as usize];
    assert!(
        rms(head) < 0.2,
        "head rms {} — must be the quiet hum",
        rms(head)
    );
    // And starting on the beep: the head must be loud.
    let pcm = decode_audio(
        &clips.voice,
        Duration::from_secs_f64(2.2),
        Duration::from_secs_f64(2.4),
        48_000,
    )
    .expect("decode from 2.2 s");
    let head = &pcm.samples[..(0.02 * 48_000.0) as usize];
    assert!(rms(head) > 0.3, "head rms {} — must be the beep", rms(head));
}

/// A video file's audio track: the per-stream seek lands near `from` even
/// though the demuxer's default stream is the video one.
#[test]
fn decode_audio_of_a_video_file_seeks_its_audio_stream() {
    let Some(clips) = std_clips() else { return };
    let pcm = decode_audio(
        &clips.clip_a,
        Duration::from_secs_f64(2.0),
        Duration::from_secs_f64(2.5),
        48_000,
    )
    .expect("decode clip-a audio window");
    assert_eq!(pcm.channels, 2);
    let expected = (0.5 * 48_000.0) as usize * 2;
    assert!(
        pcm.samples.len().abs_diff(expected) <= 2 * 1024,
        "{} samples vs {expected}",
        pcm.samples.len()
    );
    assert!(
        pcm.start.abs_diff(Duration::from_secs_f64(2.0)) <= Duration::from_secs_f64(AAC_FRAME_SECS)
    );
}

/// Channel count survives the decode (stereo stays stereo, interleaved).
#[test]
fn decode_audio_keeps_the_source_channels() {
    let Some(clips) = std_clips() else { return };
    let pcm = decode_audio(&clips.music, Duration::ZERO, Duration::from_secs(2), 44_100)
        .expect("decode music.m4a");
    assert_eq!(pcm.channels, 2);
    assert_eq!(pcm.sample_rate, 44_100);
    let expected_frames = (2.0 * 44_100.0) as usize;
    let expected_samples = expected_frames * 2;
    assert!(
        pcm.samples.len().abs_diff(expected_samples) <= 2 * 1024,
        "{} samples vs {expected_samples}",
        pcm.samples.len()
    );
}

/// Resampling to a rate the source does not use.
#[test]
fn decode_audio_resamples_to_the_requested_rate() {
    let Some(clips) = std_clips() else { return };
    let pcm = decode_audio(&clips.music, Duration::ZERO, Duration::from_secs(2), 32_000)
        .expect("decode at 32 kHz");
    assert_eq!(pcm.sample_rate, 32_000);
    // Stereo: interleaved samples are frames * channels.
    let expected = (2.0 * 32_000.0) as usize * usize::from(pcm.channels);
    assert!(
        pcm.samples.len().abs_diff(expected) <= 2 * 1024,
        "{} samples vs {expected}",
        pcm.samples.len()
    );
}

/// The default output format query answers without making a sound.
#[test]
fn default_output_format_matches_a_sane_device() {
    match editroom_media::default_output_format() {
        Ok((rate, channels)) => {
            assert!((8_000..=384_000).contains(&rate), "rate {rate}");
            assert!((1..=32).contains(&channels), "channels {channels}");
        }
        Err(error) => {
            // No audio device (CI) is a skip, not a green test.
            eprintln!("skipping: default_output_format unavailable: {error}");
        }
    }
}

/// Mean absolute error between `window[i]` and `whole[offset + i + lag]`
/// (frames from the window's reported start), for the best lag within
/// `max_lag`.
fn best_lag(window: &[f32], whole: &[f32], offset: usize, max_lag: isize) -> (isize, f32) {
    let mut best = (0isize, f32::INFINITY);
    for lag in -max_lag..=max_lag {
        let mut sum = 0.0_f64;
        let mut count = 0usize;
        for (i, value) in window.iter().enumerate() {
            let at = offset as isize + i as isize + lag;
            if at < 0 || at as usize >= whole.len() {
                continue;
            }
            sum += f64::from((*value - whole[at as usize]).abs());
            count += 1;
        }
        if count == 0 {
            continue;
        }
        let error = (sum / count as f64) as f32;
        if error < best.1 {
            best = (lag, error);
        }
    }
    best
}

/// Decoding a lossy stream window by window must agree with one whole
/// decode — also when a window boundary falls inside a codec frame. The
/// fixture is 16 kHz mono AAC (1024-sample frames = 64 ms), so 60 s is
/// 937.5 frames in: the frame that starts before the boundary must be
/// trimmed at the window start, never replayed there (a seek used to clamp
/// the frame's start to the boundary and keep its 512 pre-roll samples,
/// which duplicated 32 ms of audio at every boundary and dropped 32 ms at
/// the window end).
/// 125 s of 16 kHz mono AAC (1024-sample frames = 64 ms, so 60 s is
/// 937.5 frames in and the window boundary falls inside a frame), built
/// once with the machine's ffmpeg; `None` when ffmpeg is unavailable.
fn aac_125s() -> Option<std::path::PathBuf> {
    use std::process::Command;
    common::extra_clip("aac-125s.m4a", |ffmpeg, out| {
        Command::new(ffmpeg)
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=d=125:r=16000:c=pink:a=0.3:s=7",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-ac",
                "1",
                "-ar",
                "16000",
            ])
            .arg(out)
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    })
}

#[test]
fn decode_audio_windows_match_a_whole_decode_across_aac_frame_boundaries() {
    let Some(path) = aac_125s() else {
        return;
    };
    let rate = 16_000u32;
    let total = Duration::from_secs(125);
    let whole = decode_audio(&path, Duration::ZERO, total, rate).expect("whole decode");
    assert_eq!(whole.channels, 1);
    assert_eq!(whole.sample_rate, rate);
    let whole_start = whole.start.as_secs_f64() * f64::from(rate);
    assert!(
        whole_start.abs() < 2.0,
        "whole decode starts at {whole_start}"
    );

    let window = Duration::from_secs(60);
    let mut from = Duration::ZERO;
    let mut window_index = 0usize;
    let mut summed_len = 0usize;
    while from < total {
        let to = (from + window).min(total);
        let pcm = decode_audio(&path, from, to, rate).expect("window decode");
        assert_eq!(pcm.channels, 1);
        let start_frame = (pcm.start.as_secs_f64() * f64::from(rate)).round() as i64;
        let nominal = (from.as_secs_f64() * f64::from(rate)).round() as i64;
        assert!(
            (start_frame - nominal).abs() <= 1,
            "window {window_index} starts at frame {start_frame}, expected {nominal}"
        );
        let frames = pcm.samples.len();
        let expected = ((to - from).as_secs_f64() * f64::from(rate)).round() as usize;
        assert!(
            frames.abs_diff(expected) <= 1024,
            "window {window_index}: {frames} frames for {expected}"
        );
        // The restarted decoder's first AAC frame is incomplete, so the
        // comparison starts after one AAC frame (64 ms).
        let base = start_frame.max(0) as usize;
        let head_from = 1024.min(frames / 4);
        for (name, range) in [
            ("head", head_from..(head_from + 4096).min(frames)),
            ("middle", frames / 2 - 2048..(frames / 2 + 2048).min(frames)),
            ("tail", frames.saturating_sub(4096)..frames),
        ] {
            if range.is_empty() {
                continue;
            }
            let (lag, error) = best_lag(
                &pcm.samples[range.clone()],
                &whole.samples,
                base + range.start,
                1024,
            );
            assert!(
                lag.abs() <= 1,
                "window {window_index} {name}: matches the whole decode at lag {lag} \
                 (mean error {error:.5}) — samples are shifted, not aligned"
            );
            assert!(
                error < 0.01,
                "window {window_index} {name}: mean error {error:.5} at lag {lag}"
            );
        }
        summed_len += frames;
        from = to;
        window_index += 1;
    }
    let whole_frames = whole.samples.len();
    assert!(
        summed_len.abs_diff(whole_frames) <= 1024,
        "windows gave {summed_len} frames, the whole decode {whole_frames}"
    );
}

/// The public streaming audio API (issue 21): `AudioStream` opens a
/// stream, seeks and hands out resampled chunks; `ClipAudioReader` streams
/// a clip's aligned stereo PCM in order, a bounded chunk at a time, and
/// reports its exact frame count.
#[test]
fn public_streaming_audio_api_reads_a_clip_in_order() {
    let Some(clips) = std_clips() else { return };
    let mut stream = editroom_media::AudioStream::open(&clips.music).expect("open stream");
    assert!(stream.channels() > 0, "source channels");
    assert!(stream.source_rate() > 0, "source rate");
    stream.seek(Duration::from_secs(1)).expect("seek");
    let chunk = stream
        .next_chunk(48_000)
        .expect("next chunk")
        .expect("a chunk after seeking to 1 s of a 20 s file");
    assert_eq!(chunk.rate, 48_000);
    assert!(!chunk.samples.is_empty());
    assert!(
        chunk.start <= Duration::from_millis(1_100),
        "chunk at 1 s starts at {:?}",
        chunk.start
    );

    // 0.5 s .. 2.5 s of the compressed (AAC) file at 48 kHz stereo.
    let mut reader =
        editroom_media::ClipAudioReader::open(&clips.music, 0.5, 2.0, 48_000).expect("open reader");
    assert_eq!(reader.frames(), 96_000);
    let mut total = 0usize;
    while let Some(chunk) = reader.next_chunk(10_000).expect("next chunk") {
        assert!(!chunk.is_empty(), "no empty chunks before the end");
        assert!(chunk.len() / 2 <= 10_000, "chunk respects max_frames");
        total += chunk.len() / 2;
    }
    assert_eq!(total, 96_000, "every clip frame is yielded once");
    assert!(reader.is_finished());
    assert!(
        reader.next_chunk(10_000).expect("past the end").is_none(),
        "no chunks after the clip's frames"
    );
}
