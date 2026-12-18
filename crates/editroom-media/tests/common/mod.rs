//! Shared test scaffolding: finds ffmpeg, generates the fixture clips under
//! `CARGO_TARGET_DIR` (never /tmp or $HOME), and a few frame helpers.
//!
//! Every entry point returns `None` (after printing why) when the
//! environment can't support the test: no ffmpeg, no target directory, or a
//! fixture that failed to build. Skipping prints a reason; it never fakes a
//! green test.

// Each integration test binary compiles this module separately and uses a
// different subset of the helpers; the unused ones are not dead code.
#![allow(dead_code)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use editroom_media::BgraFrame;

/// The standard clips from `scripts/gen-test-media.sh`, one source of truth
/// for the media the other members' tests and demos use too.
pub struct StdClips {
    pub clip_a: PathBuf,
    pub clip_b: PathBuf,
    pub clip_c: PathBuf,
    pub music: PathBuf,
    pub voice: PathBuf,
}

static CLIPS: OnceLock<Option<StdClips>> = OnceLock::new();

/// The five standard clips, generating them once per process on first use.
/// `None` means the environment can't run these tests (reason printed).
pub fn std_clips() -> Option<&'static StdClips> {
    CLIPS
        .get_or_init(|| {
            let ffmpeg = ffmpeg_bin()?;
            let dir = media_dir()?;
            let script = manifest_dir()
                .join("../../scripts/gen-test-media.sh")
                .canonicalize()
                .ok()?;
            // The script is executable with a shebang; it finds ffmpeg
            // itself via FFMPEG_BIN.
            let status = Command::new(&script)
                .env("MEDIA_DIR", &dir)
                .env("FFMPEG_BIN", &ffmpeg)
                .status()
                .ok()?;
            if !status.success() {
                eprintln!("skipping: gen-test-media.sh failed with {status}");
                return None;
            }
            let clips = StdClips {
                clip_a: dir.join("clip-a.mp4"),
                clip_b: dir.join("clip-b.mp4"),
                clip_c: dir.join("clip-c.mov"),
                music: dir.join("music.m4a"),
                voice: dir.join("voice.wav"),
            };
            for file in [
                &clips.clip_a,
                &clips.clip_b,
                &clips.clip_c,
                &clips.music,
                &clips.voice,
            ] {
                if !file.is_file() {
                    eprintln!("skipping: {} was not generated", file.display());
                    return None;
                }
            }
            Some(clips)
        })
        .as_ref()
}

/// A test-specific fixture, built once per process when missing. `build`
/// receives the ffmpeg binary and the target path and returns true on
/// success. Files persist across runs in the target directory.
pub fn extra_clip(name: &str, build: impl Fn(&Path, &Path) -> bool) -> Option<PathBuf> {
    let ffmpeg = ffmpeg_bin()?;
    let dir = media_dir()?;
    let path = dir.join(name);
    if !path.is_file() && !build(&ffmpeg, &path) {
        eprintln!("skipping: fixture {} failed to build", path.display());
        return None;
    }
    Some(path)
}

/// A 2 s 320x240 clip remuxed with a 90-degree display matrix.
pub fn rotated_clip() -> Option<PathBuf> {
    extra_clip("rotated.mp4", |ffmpeg, out| {
        let base = out.with_file_name("rotated-base.mp4");
        let clean = |base: &Path| {
            let _ = std::fs::remove_file(base);
        };
        clean(&base);
        let first = Command::new(ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=25:d=2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-g",
                "50",
                "-sc_threshold",
                "0",
            ])
            .arg(&base)
            .status();
        let ok = first.is_ok_and(|s| s.success())
            && Command::new(ffmpeg)
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-display_rotation",
                    "90",
                ])
                .arg("-i")
                .arg(&base)
                .arg("-c")
                .arg("copy")
                .arg(out)
                .status()
                .is_ok_and(|s| s.success());
        clean(&base);
        ok
    })
}

/// A 2 s 640x360 10-bit H.264 clip (High10, yuv420p10le), no audio.
pub fn ten_bit_clip() -> Option<PathBuf> {
    extra_clip("ten-bit.mp4", |ffmpeg, out| {
        Command::new(ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=640x360:rate=25:d=2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p10le",
                "-profile:v",
                "high10",
                "-g",
                "50",
                "-sc_threshold",
                "0",
                "-an",
            ])
            .arg(out)
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// A 2 s 320x240 MPEG-4 Part 2 clip: VideoToolbox has no hwaccel for it,
/// so a VT request must fall back to software with a reason.
pub fn mpeg4_clip() -> Option<PathBuf> {
    extra_clip("mpeg4.mp4", |ffmpeg, out| {
        Command::new(ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=25:d=2",
                "-c:v",
                "mpeg4",
                "-q:v",
                "8",
                "-g",
                "50",
                "-sc_threshold",
                "0",
                "-an",
            ])
            .arg(out)
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// Peak signal-to-noise ratio between two same-size BGRA frames in dB.
pub fn psnr(a: &BgraFrame, b: &BgraFrame) -> Option<f64> {
    if (a.width, a.height) != (b.width, b.height) {
        return None;
    }
    let mut sum: u64 = 0;
    for (x, y) in a.data.iter().zip(&b.data) {
        let difference = i64::from(*x) - i64::from(*y);
        sum += (difference * difference) as u64;
    }
    if sum == 0 {
        return None; // identical
    }
    let count = a.data.len() as f64;
    let mse = sum as f64 / count;
    Some(10.0 * (255.0 * 255.0 / mse).log10())
}

/// A 10 s 3840x2160@30 clip for the (ignored) decode-throughput numbers.
/// The pattern is generated at 960x540 and scaled up: `testsrc2` at native
/// 4K is nearly incompressible (a 10 s clip encoded to 9+ GB and crawled at
/// well under 1 fps generation), while the decode workload of the scaled
/// result is a faithful 4K frame of smooth video.
pub fn clip_4k() -> Option<PathBuf> {
    extra_clip("big-4k.mp4", |ffmpeg, out| {
        Command::new(ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=960x540:rate=30",
                "-vf",
                "scale=3840:2160:flags=bilinear",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "30",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "60",
                "-keyint_min",
                "60",
                "-sc_threshold",
                "0",
                "-an",
                "-t",
                "10",
            ])
            .arg(out)
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// The ffmpeg CLI: `FFMPEG_BIN` if set, then the usual Homebrew locations,
/// then whatever is on PATH. `None` (with a reason) when there is none.
pub fn ffmpeg_bin() -> Option<PathBuf> {
    static FFMPEG: OnceLock<Option<PathBuf>> = OnceLock::new();
    FFMPEG
        .get_or_init(|| {
            if let Some(path) = std::env::var_os("FFMPEG_BIN") {
                let path = PathBuf::from(path);
                if path.is_file() {
                    return Some(path);
                }
                eprintln!(
                    "skipping: FFMPEG_BIN is set but not a file: {}",
                    path.display()
                );
                return None;
            }
            for candidate in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] {
                let path = PathBuf::from(candidate);
                if path.is_file() {
                    return Some(path);
                }
            }
            if let Ok(output) = Command::new("which").arg("ffmpeg").output()
                && output.status.success()
            {
                let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
                if path.is_file() {
                    return Some(path);
                }
            }
            eprintln!("skipping: no ffmpeg on this machine (tried FFMPEG_BIN, Homebrew, PATH)");
            None
        })
        .clone()
}

/// Where generated fixtures live: under `CARGO_TARGET_DIR` (falling back to
/// cargo's `CARGO_TARGET_TMPDIR` for integration tests) so nothing lands on
/// the internal disk. `None` (with a reason) when neither is available.
pub fn media_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let root = if let Some(target) = std::env::var_os("CARGO_TARGET_DIR") {
            PathBuf::from(target)
        } else if let Some(tmp) = std::env::var_os("CARGO_TARGET_TMPDIR") {
            // `<target>/tmp` — same external-disk tree, set by cargo for
            // integration tests when CARGO_TARGET_DIR is not exported.
            let tmp = PathBuf::from(tmp);
            match tmp.parent() {
                Some(parent) if parent.is_dir() => parent.to_path_buf(),
                _ => tmp,
            }
        } else {
            eprintln!(
                "skipping: neither CARGO_TARGET_DIR nor CARGO_TARGET_TMPDIR is set; \
                 refusing to write test media to /tmp or $HOME"
            );
            return None;
        };
        let dir = root.join("editroom-media-tests");
        if let Err(error) = std::fs::create_dir_all(&dir) {
            eprintln!("skipping: cannot create {}: {error}", dir.display());
            return None;
        }
        Some(dir)
    })
    .clone()
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// FNV-1a over the frame's pixels: a stable content hash for comparing a
/// seeked frame against its sequentially decoded twin.
pub fn frame_hash(frame: &BgraFrame) -> u64 {
    let mut hash: u64 = 0xcbf2_9f48_4222_2325;
    for &byte in &frame.data {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Distinct RGB colors among every `step`-th pixel: a blankness check (a
/// truly black or uninitialized frame has 1, a real pattern has many).
pub fn distinct_colors(frame: &BgraFrame, step: usize) -> usize {
    frame
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .step_by(step.max(1))
        .map(|pixel| (pixel[0], pixel[1], pixel[2]))
        .collect::<HashSet<_>>()
        .len()
}

/// Deterministic xorshift64* generator: stable "random" seek targets across
/// runs (no external crate, no platform RNG drift between runs).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in `[0, 1)`.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Root mean square of a sample range.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum();
    (sum / samples.len() as f64).sqrt() as f32
}
