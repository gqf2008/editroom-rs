//! Probe integration tests against the generated fixture clips.

mod common;

use std::time::Duration;

use common::std_clips;
use editroom_media::{Error, decode_audio, probe, thumbnail};

/// Tolerance for container-reported durations: one source frame.
fn frame_step(fps: f64) -> Duration {
    Duration::from_secs_f64(1.0 / fps)
}

#[test]
fn probe_reports_clip_a_facts() {
    let Some(clips) = std_clips() else { return };
    let info = probe(&clips.clip_a).expect("probe clip-a");
    assert_eq!(info.format, "mov,mp4,m4a,3gp,3g2,mj2");
    let duration = info.duration;
    let expected = Duration::from_secs(12);
    assert!(
        duration.abs_diff(expected) <= frame_step(30.0),
        "duration {duration:?} vs 12 s"
    );
    let video = info.video.as_ref().expect("clip-a has video");
    assert_eq!(video.codec, "h264");
    assert_eq!((video.width, video.height), (1280, 720));
    assert_eq!(video.pix_fmt, "yuv420p");
    assert_eq!(video.frame_rate.as_f64(), 30.0);
    assert_eq!(info.fps(), Some(30.0));
    assert_eq!(video.rotation_degrees, 0);
    assert_eq!(video.frame_count, Some(360));
    assert_eq!(video.bit_depth, 8);
    let audio = info.audio.as_ref().expect("clip-a has audio");
    assert_eq!(audio.codec, "aac");
    assert_eq!(audio.sample_rate, 48_000);
    assert_eq!(audio.channels, 2);
    assert!(info.bit_rate > 0);
}

#[test]
fn probe_reports_clip_b_and_clip_c() {
    let Some(clips) = std_clips() else { return };
    let b = probe(&clips.clip_b).expect("probe clip-b");
    let video = b.video.as_ref().expect("video");
    assert_eq!((video.width, video.height), (1920, 1080));
    assert!(b.duration.abs_diff(Duration::from_secs(10)) <= frame_step(30.0));

    let c = probe(&clips.clip_c).expect("probe clip-c");
    let video = c.video.as_ref().expect("video");
    assert_eq!(video.codec, "hevc");
    assert_eq!((video.width, video.height), (1280, 720));
    assert_eq!(video.frame_rate.as_f64(), 25.0);
    assert!(c.duration.abs_diff(Duration::from_secs(8)) <= frame_step(25.0));
    let audio = c.audio.as_ref().expect("audio");
    assert_eq!(audio.sample_rate, 48_000);
    assert_eq!(audio.channels, 2);
}

#[test]
fn probe_reports_audio_only_files() {
    let Some(clips) = std_clips() else { return };

    let music = probe(&clips.music).expect("probe music.m4a");
    assert!(music.video.is_none(), "music.m4a must have no video");
    let audio = music.audio.as_ref().expect("audio");
    assert_eq!(audio.codec, "aac");
    assert_eq!(audio.sample_rate, 44_100);
    assert_eq!(audio.channels, 2);
    assert!(music.duration.abs_diff(Duration::from_secs(20)) <= Duration::from_millis(100));

    let voice = probe(&clips.voice).expect("probe voice.wav");
    assert!(voice.video.is_none());
    let audio = voice.audio.as_ref().expect("audio");
    assert_eq!(audio.codec, "pcm_s16le");
    assert_eq!(audio.sample_rate, 48_000);
    assert_eq!(audio.channels, 1);
    assert!(voice.duration.abs_diff(Duration::from_secs(6)) <= Duration::from_millis(10));
}

/// Audio-only media probes fine but refuses frame-shaped operations.
#[test]
fn audio_only_refuses_video_operations() {
    let Some(clips) = std_clips() else { return };
    let error =
        editroom_media::VideoDecoder::open(&clips.voice, editroom_media::VideoBackend::Software)
            .err()
            .expect("audio-only file must not open as a video decoder");
    assert!(matches!(error, Error::Unsupported(_)), "{error:?}");
    let error = thumbnail(&clips.voice, Duration::from_secs(1), 200).unwrap_err();
    assert!(matches!(error, Error::Unsupported(_)), "{error:?}");
    // Audio operations work on the same file (decode a small window).
    let pcm = decode_audio(
        &clips.voice,
        Duration::from_secs(1),
        Duration::from_secs_f64(1.2),
        48_000,
    )
    .expect("decode_audio on audio-only file");
    assert_eq!(pcm.channels, 1);
    assert!(pcm.sample_rate == 48_000);
}

#[test]
fn probe_of_a_missing_file_is_not_found() {
    let error = probe(std::path::Path::new("/nonexistent/editroom-rs/missing.mp4")).unwrap_err();
    assert!(matches!(error, Error::NotFound(_)), "{error:?}");
}
