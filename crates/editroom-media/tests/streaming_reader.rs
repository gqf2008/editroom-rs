//! Issue 21: the public `ClipAudioReader` streams a clip's aligned stereo
//! PCM in bounded chunks and yields exactly the bits of the whole-clip
//! decode (`decode_audio_stereo` + alignment), for PCM sources and for the
//! compressed codecs the exporter used to decode whole (AAC, MP3, FLAC).
//!
//! An integration test (separate binary) on purpose: the unit tests of
//! `editroom-media`'s lib binary include the pool's allocation-counting
//! tests ("other unit tests never allocate a MiB"), and these fixtures and
//! whole-clip references are larger than 1 MiB.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use editroom_media::{ClipAudioReader, decode_audio_stereo};

fn test_dir() -> Option<PathBuf> {
    let base =
        std::env::var_os("CARGO_TARGET_DIR").or_else(|| std::env::var_os("CARGO_TARGET_TMPDIR"))?;
    let dir = PathBuf::from(base).join("editroom-media-tests");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
    let data_len = (samples.len() * 2) as u32;
    let mut file = std::fs::File::create(path).expect("create wav");
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    file.write_all(&16u32.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
    file.write_all(&channels.to_le_bytes()).unwrap();
    file.write_all(&rate.to_le_bytes()).unwrap();
    let byte_rate = rate * u32::from(channels) * 2;
    file.write_all(&byte_rate.to_le_bytes()).unwrap();
    file.write_all(&(channels * 2).to_le_bytes()).unwrap();
    file.write_all(&16u16.to_le_bytes()).unwrap();
    file.write_all(b"data").unwrap();
    file.write_all(&data_len.to_le_bytes()).unwrap();
    for sample in samples {
        file.write_all(&sample.to_le_bytes()).unwrap();
    }
}

/// The exporter's pre-streaming reference: the whole clip decoded at once
/// (`decode_audio_stereo`) and aligned/trimmed to `want_frames`.
fn whole_clip_reference(path: &Path, start: f64, span: f64, rate: u32) -> Vec<f32> {
    let from = Duration::from_secs_f64(start.max(0.0));
    let to = Duration::from_secs_f64((start.max(0.0) + span.max(0.0)).max(0.0));
    let want_frames = (span.max(0.0) * f64::from(rate)).round() as usize;
    let pcm = decode_audio_stereo(path, from, to, rate).expect("whole decode");
    let mut samples = pcm.samples;
    let delta = pcm.start.as_secs_f64() - from.as_secs_f64();
    let shift = (delta * f64::from(rate)).round() as i64;
    if shift > 0 {
        let mut padded = vec![0.0_f32; shift as usize * 2];
        padded.extend_from_slice(&samples);
        samples = padded;
    } else if shift < 0 {
        let skip = ((-shift) as usize * 2).min(samples.len());
        samples.drain(..skip);
    }
    samples.resize(want_frames * 2, 0.0);
    samples
}

fn stream_clip(path: &Path, start: f64, span: f64, rate: u32, max_frames: usize) -> Vec<f32> {
    let mut reader = ClipAudioReader::open(path, start, span, rate).expect("open reader");
    let mut out = Vec::new();
    while let Some(chunk) = reader.next_chunk(max_frames).expect("next chunk") {
        assert!(chunk.len() / 2 <= max_frames, "chunk over max_frames");
        out.extend_from_slice(&chunk);
    }
    assert_eq!(out.len(), reader.frames() * 2, "reader length");
    out
}

fn assert_matches_whole(label: &str, path: &Path) {
    let cases: [(f64, f64); 5] = [
        (0.0, 3.0),
        (0.3, 1.7),
        (1.0, 0.5),
        (0.0, 2.0),
        (2.6, 1.5), // past the end: zero padded tail
    ];
    for (start, span) in cases {
        let reference = whole_clip_reference(path, start, span, 48_000);
        for max_frames in [1, 4096, 7_777, 1_000_000] {
            let streamed = stream_clip(path, start, span, 48_000, max_frames);
            assert_eq!(
                streamed.len(),
                reference.len(),
                "{label} start={start} span={span} max={max_frames}: length"
            );
            let first = streamed
                .iter()
                .zip(&reference)
                .position(|(a, b)| a.to_bits() != b.to_bits());
            assert!(
                first.is_none(),
                "{label} start={start} span={span} max={max_frames}: sample {first:?} differs ({:?} vs {:?})",
                first.map(|i| streamed[i]),
                first.map(|i| reference[i])
            );
        }
    }
}

/// The streaming clip reader yields the same bits as the whole-clip decode
/// with alignment, for PCM (44.1 kHz, 48 kHz, 8 kHz) and for the compressed
/// codecs the exporter used to decode whole (AAC, MP3, FLAC), across chunk
/// sizes and clips that start mid-stream or end past the file.
#[test]
fn clip_audio_reader_matches_the_whole_clip_decode_for_pcm_and_compressed() {
    let Some(dir) = test_dir() else {
        eprintln!("skipping: no CARGO_TARGET_DIR/CARGO_TARGET_TMPDIR");
        return;
    };
    let tag = format!("{}-{}", std::process::id(), common::unique_suffix());
    // PCM WAVs at three source rates (stereo 44.1 kHz, stereo 48 kHz,
    // mono 8 kHz) -> resampling + channel spread + non-grid starts.
    for (rate, channels) in [(44_100u32, 2u16), (48_000, 2), (8_000, 1)] {
        let path = dir.join(format!("stream-wav-{rate}-{tag}.wav"));
        let frames = (rate as usize) * 3;
        let mut samples = Vec::with_capacity(frames * usize::from(channels));
        for frame in 0..frames {
            let t = frame as f64 / f64::from(rate);
            let value = (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.4;
            for ch in 0..usize::from(channels) {
                let with_ch = value + 0.05 * ch as f64;
                samples.push((with_ch * 32767.0) as i16);
            }
        }
        write_wav(&path, rate, channels, &samples);
        assert_matches_whole(&format!("wav-{rate}"), &path);
        let _ = std::fs::remove_file(&path);
    }

    let Some(ffmpeg) = common::ffmpeg_bin() else {
        eprintln!("skipping the compressed clip reader checks: no ffmpeg");
        return;
    };
    let fixtures: [(&str, &[&str]); 4] = [
        (
            "stream-aac.m4a",
            &["-c:a", "aac", "-b:a", "128k", "-ar", "44100"],
        ),
        (
            "stream-mp3.mp3",
            &["-c:a", "libmp3lame", "-b:a", "128k", "-ar", "44100"],
        ),
        ("stream-flac.flac", &["-c:a", "flac", "-ar", "44100"]),
        (
            "stream-aac48.m4a",
            &["-c:a", "aac", "-b:a", "128k", "-ar", "48000"],
        ),
    ];
    let mut compared = 0;
    for (name, args) in fixtures {
        let path = dir.join(format!("{tag}-{name}"));
        let mut command = Command::new(&ffmpeg);
        command
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=d=3:r=44100:c=pink:a=0.2:s=7",
            ])
            .args(args)
            .arg(&path);
        let ok = command.status().is_ok_and(|status| status.success());
        let path = if ok {
            path
        } else {
            eprintln!("skipping {name}: this ffmpeg cannot encode it");
            let _ = std::fs::remove_file(&path);
            continue;
        };
        assert_matches_whole(name, &path);
        let _ = std::fs::remove_file(&path);
        compared += 1;
    }
    assert!(compared > 0, "no compressed fixture could be generated");
    let _ = dir;
}
