//! Performance numbers, run on demand (they decode seconds of video):
//!
//! ```text
//! cargo test -p editroom-media --release -- --ignored --nocapture
//! ```
//!
//! Machine and session state go into the report next to these numbers;
//! they are not asserted, only printed (see AGENTS.md on evidence).

mod common;

use std::time::{Duration, Instant};

use common::{Rng, clip_4k, std_clips};
use editroom_media::{VideoBackend, VideoDecoder, filmstrip};

/// Sorts samples and reports the p50/p95/max in milliseconds.
fn percentiles(samples_ms: &mut [f64]) -> (f64, f64, f64) {
    samples_ms.sort_by(|a, b| a.total_cmp(b));
    let p = |q: f64| -> f64 {
        let index = ((samples_ms.len() as f64 * q) as usize).clamp(1, samples_ms.len()) - 1;
        samples_ms[index]
    };
    (p(0.50), p(0.95), samples_ms[samples_ms.len() - 1])
}

/// frame_at seek latency over 20 deterministic "random" moments of the
/// 1080p clip (GOP 2 s). Each measurement includes the seek, the decode
/// from the nearest keyframe to the target, and the BGRA conversion.
#[test]
#[ignore = "performance measurement; run with --ignored"]
fn seek_latency_1080p() {
    let Some(clips) = std_clips() else { return };
    let mut rng = Rng::new(0x5EED_2026_1218);
    let mut decoder = VideoDecoder::open(&clips.clip_b, VideoBackend::Software).unwrap();
    let mut samples = Vec::new();
    for _ in 0..20 {
        let t = Duration::from_secs_f64(0.1 + rng.next_f64() * 9.8);
        let started = Instant::now();
        let frame = decoder.frame_at(t).unwrap();
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!((frame.width, frame.height), (1920, 1080));
    }
    let (p50, p95, max) = percentiles(&mut samples);
    println!(
        "seek_latency: 1080p30 GOP2s, 20 frame_at calls: p50 {p50:.1} ms, p95 {p95:.1} ms, max {max:.1} ms"
    );
}

/// Sequential decode throughput of the 1080p clip.
#[test]
#[ignore = "performance measurement; run with --ignored"]
fn sequential_decode_fps_1080p() {
    let Some(clips) = std_clips() else { return };
    let mut decoder = VideoDecoder::open(&clips.clip_b, VideoBackend::Software).unwrap();
    let started = Instant::now();
    let mut frames = 0u64;
    while decoder.next_frame().unwrap().is_some() {
        frames += 1;
    }
    let secs = started.elapsed().as_secs_f64();
    println!(
        "sequential_decode: 1080p30: {frames} frames in {secs:.2} s = {:.1} fps (decode + sws + pack)",
        frames as f64 / secs
    );
}

/// Sequential decode throughput of a 4K clip.
#[test]
#[ignore = "performance measurement; run with --ignored"]
fn sequential_decode_fps_4k() {
    let Some(path) = clip_4k() else { return };
    let mut decoder = VideoDecoder::open(&path, VideoBackend::Software).unwrap();
    let started = Instant::now();
    let mut frames = 0u64;
    while decoder.next_frame().unwrap().is_some() {
        frames += 1;
    }
    let secs = started.elapsed().as_secs_f64();
    println!(
        "sequential_decode: 4K30: {frames} frames in {secs:.2} s = {:.1} fps (decode + sws + pack)",
        frames as f64 / secs
    );
}

/// A timeline-sized filmstrip: 30 thumbnails at 96 px height over the whole
/// 1080p clip, one decode pass.
#[test]
#[ignore = "performance measurement; run with --ignored"]
fn filmstrip_one_pass() {
    let Some(clips) = std_clips() else { return };
    let started = Instant::now();
    let frames = filmstrip(
        &clips.clip_b,
        Duration::ZERO,
        Duration::from_secs(10),
        30,
        96,
    )
    .unwrap();
    let secs = started.elapsed().as_secs_f64();
    println!(
        "filmstrip: 30 frames at h=96 over 10 s of 1080p30: {secs:.3} s total ({} frames)",
        frames.len()
    );
}
