//! Reversed-clip decoding benchmark: per-frame backward seek (the old
//! behaviour) vs the bounded prefetch buffer (memory-only and with external
//! spill), across several fixtures (resolution, frame rate, duration, codec
//! including HEVC). Generates its own fixtures with ffmpeg in `--work-dir`
//! unless `--clip` is given.
//!
//!     cargo run --release -p editroom-render --example reverse_bench -- \
//!         [--spill-dir /external/tmp] [--work-dir /external/tmp/wave4-render/bench] \
//!         [--clip path] [--frames N]
//!
//! Scope: software `VideoDecoder` (FFmpeg) decode + lookup only; excludes
//! compositing, encoding, audio and display. Each fixture walks its frames in
//! reversed source time (`length` down to 0), measuring the pre-decode
//! (`ReverseStore::build`) and the per-frame lookups separately, and counts
//! how many lookups are byte-identical to the direct backward-seek baseline.
//! Prints one JSON object per fixture and case to stdout; logs to stderr.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use editroom_media::{VideoBackend, VideoDecoder};
use editroom_render::reverse::{ReverseBufferConfig, ReverseStore};

#[derive(Clone, Copy, Debug)]
enum Codec {
    H264,
    Hevc,
}

impl Codec {
    fn as_str(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
        }
    }
}

struct Fixture {
    name: &'static str,
    codec: Codec,
    width: u32,
    height: u32,
    fps: u32,
    frames: usize,
}

const SUITE: &[Fixture] = &[
    Fixture {
        name: "h264_720p30_2s",
        codec: Codec::H264,
        width: 1280,
        height: 720,
        fps: 30,
        frames: 60,
    },
    Fixture {
        name: "h264_1080p24_2s",
        codec: Codec::H264,
        width: 1920,
        height: 1080,
        fps: 24,
        frames: 48,
    },
    Fixture {
        name: "h264_360p30_6s",
        codec: Codec::H264,
        width: 640,
        height: 360,
        fps: 30,
        frames: 180,
    },
    Fixture {
        name: "hevc_720p30_2s",
        codec: Codec::Hevc,
        width: 1280,
        height: 720,
        fps: 30,
        frames: 60,
    },
];

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn encoder_available(ffmpeg: &Path, name: &str) -> bool {
    Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains(name))
        .unwrap_or(false)
}

fn make_clip(ffmpeg: &Path, path: &Path, fixture: &Fixture) {
    let seconds = fixture.frames as f64 / fixture.fps as f64;
    let filter = format!(
        "testsrc2=s={}x{}:r={}:d={seconds:.3},format=yuv420p",
        fixture.width, fixture.height, fixture.fps
    );
    let gop = fixture.fps.to_string();
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        filter,
    ];
    match fixture.codec {
        Codec::H264 => {
            args.extend(
                [
                    "-c:v", "libx264", "-preset", "veryfast", "-g", &gop, "-pix_fmt", "yuv420p",
                ]
                .iter()
                .map(|s| s.to_string()),
            );
        }
        Codec::Hevc => {
            // Closed GOP (`open-gop=0`): open-GOP CRA leading pictures are
            // skipped by a dts-based avformat seek (editroom-media's
            // per-frame backward seek), so they cannot be compared
            // byte-for-byte with the direct seek baseline; see REPORT.md.
            if encoder_available(ffmpeg, "libx265") {
                let x265 = format!(
                    "log-level=error:keyint={}:min-keyint={gop}:open-gop=0",
                    fixture.fps
                );
                args.extend([
                    "-c:v".to_string(),
                    "libx265".to_string(),
                    "-preset".to_string(),
                    "veryfast".to_string(),
                    "-x265-params".to_string(),
                    x265,
                    "-pix_fmt".to_string(),
                    "yuv420p".to_string(),
                    "-tag:v".to_string(),
                    "hvc1".to_string(),
                ]);
            } else {
                eprintln!("libx265 unavailable; using hevc_videotoolbox for the HEVC fixture");
                args.extend(
                    [
                        "-c:v",
                        "hevc_videotoolbox",
                        "-pix_fmt",
                        "yuv420p",
                        "-tag:v",
                        "hvc1",
                    ]
                    .iter()
                    .map(|s| s.to_string()),
                );
            }
        }
    }
    let status = Command::new(ffmpeg)
        .args(&args)
        .arg(path)
        .status()
        .expect("run ffmpeg fixture encode");
    assert!(
        status.success(),
        "fixture encode failed: {}",
        path.display()
    );
}

struct FixtureMeta<'a> {
    name: &'a str,
    codec: &'a str,
    width: u32,
    height: u32,
    fps: u32,
    frames: usize,
}

fn run_fixture(clip: &Path, fixture: &FixtureMeta<'_>, spill_dir: Option<&Path>) {
    let FixtureMeta {
        name,
        codec,
        width,
        height,
        fps,
        frames,
    } = *fixture;
    let fps = fps.max(1);
    let length = frames as f64 / fps as f64;
    let times: Vec<f64> = (0..frames)
        .map(|i| length - (i as f64 + 0.5) / fps as f64)
        .filter(|t| *t >= 0.0)
        .collect();
    let n = times.len();
    let meta = format!(
        "\"fixture\":\"{name}\",\"codec\":\"{codec}\",\"width\":{width},\"height\":{height},\"fps\":{fps},\"frames\":{frames},\"duration_s\":{length:.3}"
    );

    // Case A: per-frame backward seek on one VideoDecoder (the old path).
    let mut decoder = VideoDecoder::open(clip, VideoBackend::Software).expect("open decoder");
    let started = Instant::now();
    let mut baseline: Vec<Vec<u8>> = Vec::with_capacity(n);
    for &t in &times {
        let frame = decoder
            .frame_at(Duration::try_from_secs_f64(t).unwrap_or(Duration::ZERO))
            .expect("baseline frame_at");
        baseline.push(frame.data);
    }
    let seek_total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let seek_mean = seek_total_ms / n as f64;
    println!(
        "{{{meta},\"case\":\"direct_backward_seek\",\"lookups\":{n},\"total_ms\":{seek_total_ms:.1},\"mean_ms\":{seek_mean:.2}}}"
    );

    // Case B: prefetch buffer, enough memory for every frame.
    let all_frames_bytes = width as usize * height as usize * 4 * frames;
    let budget = all_frames_bytes + 4 * 1024 * 1024;
    let started = Instant::now();
    let mut store = ReverseStore::build(
        clip,
        (0.0, length),
        &ReverseBufferConfig {
            max_memory_bytes: budget,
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
        } else {
            let diff: u64 = frame
                .data
                .iter()
                .zip(&baseline[i])
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            eprintln!(
                "  mismatch {name} t={t:.4}: mean_abs_diff={:.3}",
                diff as f64 / frame.data.len().max(1) as f64
            );
        }
    }
    let lookup_ms = started.elapsed().as_secs_f64() * 1000.0;
    let spilled_frames = store.spilled_frames();
    let spilled_bytes = store.spilled_bytes();
    let lookup_mean = lookup_ms / n as f64;
    println!(
        "{{{meta},\"case\":\"prefetch_memory\",\"lookups\":{n},\"budget_bytes\":{budget},\"buffered_frames\":{mem_frames},\"build_ms\":{build_ms:.1},\"lookup_total_ms\":{lookup_ms:.1},\"lookup_mean_ms\":{lookup_mean:.3},\"memory_bytes\":{mem_bytes},\"spilled_frames\":{spilled_frames},\"spilled_bytes\":{spilled_bytes},\"pixel_matches_baseline\":{matched}}}"
    );
    drop(store);

    // Case C: small memory budget with an external spill dir (if given).
    if let Some(spill) = spill_dir {
        let started = Instant::now();
        let mut store = ReverseStore::build(
            clip,
            (0.0, length),
            &ReverseBufferConfig {
                max_memory_bytes: 16 * 1024 * 1024,
                spill_dir: Some(spill.to_path_buf()),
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
            "{{{meta},\"case\":\"prefetch_spill\",\"lookups\":{n},\"buffered_frames\":{buffered},\"build_ms\":{build_ms:.1},\"lookup_total_ms\":{lookup_ms:.1},\"lookup_mean_ms\":{lookup_mean:.3},\"memory_bytes\":{mem_bytes},\"spilled_frames\":{spilled_frames},\"spilled_bytes\":{spilled_bytes},\"pixel_matches_baseline\":{matched},\"spill_dir\":\"{spill_display}\"}}"
        );
    }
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
        .unwrap_or_else(|| PathBuf::from("/Volumes/DataExt/tmp/wave4-render/bench"));
    std::fs::create_dir_all(&scratch).expect("create work dir");
    let spill_dir = arg(&args, "--spill-dir").map(PathBuf::from);
    if let Some(spill) = &spill_dir {
        std::fs::create_dir_all(spill).expect("create spill dir");
    }

    if let Some(clip) = arg(&args, "--clip") {
        // Custom single fixture: the caller supplies the frame count.
        let clip = PathBuf::from(clip);
        run_fixture(
            &clip,
            &FixtureMeta {
                name: "custom",
                codec: "custom",
                width: 0,
                height: 0,
                fps,
                frames,
            },
            spill_dir.as_deref(),
        );
        return;
    }

    for fixture in SUITE {
        let path = scratch.join(format!("reverse_fixture_{}.mp4", fixture.name));
        if !path.is_file() {
            eprintln!("generating fixture {} ({:?})", fixture.name, fixture.codec);
            make_clip(&ffmpeg, &path, fixture);
        }
        eprintln!("fixture {}: {}", fixture.name, path.display());
        run_fixture(
            &path,
            &FixtureMeta {
                name: fixture.name,
                codec: fixture.codec.as_str(),
                width: fixture.width,
                height: fixture.height,
                fps: fixture.fps,
                frames: fixture.frames,
            },
            spill_dir.as_deref(),
        );
    }
    // Keep the unused `frames` argument meaningful in help output.
    let _ = frames;
}
