//! Reversed-clip decoding benchmark: per-frame backward seek (the old
//! behaviour) vs the bounded prefetch buffer (memory-only and with external
//! spill). Generates its own H.264 fixture with ffmpeg unless `--clip` is
//! given.
//!
//!     cargo run --release -p editroom-render --example reverse_bench -- \
//!         [--clip path] [--spill-dir /external/tmp] [--frames N]
//!
//! Scope: software `VideoDecoder` (FFmpeg) decode + lookup only; excludes
//! compositing, encoding, audio and display. Each case walks the clip's
//! frames in reversed source time (`length` down to 0), measuring the
//! pre-decode (`ReverseStore::build`) and the per-frame lookups separately.
//! Prints one JSON object per case to stdout; logs to stderr.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use editroom_media::{VideoBackend, VideoDecoder};
use editroom_render::reverse::{ReverseBufferConfig, ReverseStore};

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn make_clip(ffmpeg: &Path, path: &Path, frames: usize, fps: u32) {
    let seconds = frames as f64 / fps as f64;
    let filter = format!("testsrc2=s=1280x720:r={fps}:d={seconds:.3},format=yuv420p");
    let status = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &filter,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-g",
            &fps.to_string(),
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(path)
        .status()
        .expect("run ffmpeg fixture encode");
    assert!(status.success(), "fixture encode failed");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let frames: usize = arg(&args, "--frames")
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let fps = 30u32;
    let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg not found");
    let scratch = arg(&args, "--work-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/Volumes/DataExt/tmp/w3-render-reverse-bench"));
    std::fs::create_dir_all(&scratch).expect("create work dir");
    let clip = match arg(&args, "--clip") {
        Some(p) => PathBuf::from(p),
        None => {
            let p = scratch.join(format!("reverse_fixture_{frames}.mp4"));
            if !p.is_file() {
                make_clip(&ffmpeg, &p, frames, fps);
            }
            p
        }
    };
    let length = frames as f64 / fps as f64;
    let spill_dir = arg(&args, "--spill-dir").map(PathBuf::from);

    // Source times for reversed playback: from just before the end down to 0.
    let times: Vec<f64> = (0..frames)
        .map(|i| length - (i as f64 + 0.5) / fps as f64)
        .filter(|t| *t >= 0.0)
        .collect();

    // Case A: per-frame backward seek on one VideoDecoder (the old path).
    let mut decoder = VideoDecoder::open(&clip, VideoBackend::Software).expect("open decoder");
    let started = Instant::now();
    let mut baseline: Vec<Vec<u8>> = Vec::new();
    for &t in &times {
        let frame = decoder
            .frame_at(Duration::try_from_secs_f64(t).unwrap_or(Duration::ZERO))
            .expect("baseline frame_at");
        baseline.push(frame.data);
    }
    let seek_total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let n = times.len();
    let seek_mean = seek_total_ms / n as f64;
    println!(
        "{{\"case\":\"direct_backward_seek\",\"frames\":{n},\"total_ms\":{seek_total_ms:.1},\"mean_ms\":{seek_mean:.2}}}"
    );

    // Case B: prefetch buffer, enough memory for every frame.
    let started = Instant::now();
    let mut store = ReverseStore::build(
        &clip,
        (0.0, length),
        &ReverseBufferConfig {
            max_memory_bytes: 1024 * 1024 * 1024,
            spill_dir: None,
        },
    )
    .expect("memory store");
    let build_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mem_bytes = store.memory_bytes();
    let mem_frames = store.frame_count();
    let started = Instant::now();
    let mut matched = 0usize;
    for (i, &t) in times.iter().enumerate() {
        let frame = store.frame_at(t).expect("memory lookup");
        if frame.data == baseline[i] {
            matched += 1;
        }
    }
    let lookup_ms = started.elapsed().as_secs_f64() * 1000.0;
    let spilled_frames = store.spilled_frames();
    let spilled_bytes = store.spilled_bytes();
    let lookup_mean = lookup_ms / n as f64;
    println!(
        "{{\"case\":\"prefetch_memory\",\"frames\":{n},\"buffered_frames\":{mem_frames},\"build_ms\":{build_ms:.1},\"lookup_total_ms\":{lookup_ms:.1},\"lookup_mean_ms\":{lookup_mean:.3},\"memory_bytes\":{mem_bytes},\"spilled_frames\":{spilled_frames},\"spilled_bytes\":{spilled_bytes},\"pixel_matches_baseline\":{matched}}}"
    );
    drop(store);

    // Case C: tiny memory budget with an external spill dir (if given).
    if let Some(spill) = spill_dir {
        let started = Instant::now();
        let mut store = ReverseStore::build(
            &clip,
            (0.0, length),
            &ReverseBufferConfig {
                max_memory_bytes: 16 * 1024 * 1024,
                spill_dir: Some(spill.clone()),
            },
        )
        .expect("spill store");
        let build_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mem_bytes = store.memory_bytes();
        let buffered = store.frame_count();
        let spilled_frames = store.spilled_frames();
        let spilled_bytes = store.spilled_bytes();
        let started = Instant::now();
        let mut matched = 0usize;
        for (i, &t) in times.iter().enumerate() {
            let frame = store.frame_at(t).expect("spill lookup");
            if frame.data == baseline[i] {
                matched += 1;
            }
        }
        let lookup_ms = started.elapsed().as_secs_f64() * 1000.0;
        let spill_display = spill.display();
        let lookup_mean = lookup_ms / n as f64;
        println!(
            "{{\"case\":\"prefetch_spill\",\"frames\":{n},\"buffered_frames\":{buffered},\"build_ms\":{build_ms:.1},\"lookup_total_ms\":{lookup_ms:.1},\"lookup_mean_ms\":{lookup_mean:.3},\"memory_bytes\":{mem_bytes},\"spilled_frames\":{spilled_frames},\"spilled_bytes\":{spilled_bytes},\"pixel_matches_baseline\":{matched},\"spill_dir\":\"{spill_display}\"}}"
        );
    }
}
