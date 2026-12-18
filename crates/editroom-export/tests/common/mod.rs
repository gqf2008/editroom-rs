//! Shared fixtures for the export tests: real ffmpeg-generated clips under
//! `CARGO_TARGET_DIR` (never /tmp, never the repo), skipped with a printed
//! reason when the machine has no ffmpeg.

use std::path::{Path, PathBuf};
use std::process::Command;

use editroom_export::{MediaSummary, ffprobe, locate_ffmpeg};

/// The ffmpeg to drive tests with, or None (tests print why they skip).
pub fn ffmpeg_or_skip() -> Option<PathBuf> {
    locate_ffmpeg()
}

/// The external target directory tests may write into. Falls back to the
/// workspace's own `target/` when CARGO_TARGET_DIR is unset (the repo's
/// wrapper and scripts always set it to the external disk).
pub fn scratch() -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let dir = PathBuf::from(base).join("editroom-export-tests");
    std::fs::create_dir_all(&dir).expect("scratch dir creates");
    dir
}

/// A name no other call shares: the process id, a per-process counter and
/// the clock, so two test binaries (or two cargo runs sharing one target
/// directory) never land on the same folder.
pub fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        nanos
    )
}

/// A fresh folder for one test: `<name>-<pid>-<counter>-<nanos>` under the
/// scratch dir. Every call is a new folder (nothing is removed first), so
/// fixtures of tests running in parallel never collide (an earlier version
/// reused `<name>` and two processes sharing a target directory could
/// delete each other's media mid-test).
pub fn case_dir(name: &str) -> PathBuf {
    let dir = scratch().join(format!("{name}-{}", unique_suffix()));
    std::fs::create_dir_all(&dir).expect("case dir creates");
    dir
}

/// Runs an ffmpeg command to completion; panics with its stderr on failure.
pub fn run_ffmpeg(ffmpeg: &Path, args: &[String]) {
    let output = Command::new(ffmpeg)
        .args(args)
        .output()
        .expect("ffmpeg spawns");
    assert!(
        output.status.success(),
        "fixture generation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Generates a 320x240, 30 fps h264+aac mp4 of `seconds` length. libx264
/// makes test data only; the product never links it (AGENTS.md §11).
pub fn gen_video(ffmpeg: &Path, dir: &Path, seconds: f64, with_audio: bool) -> PathBuf {
    let path = dir.join("src.mp4");
    // `-t` sits directly before the output path: an output option that ends
    // the encode after `seconds` (both sources are infinite; `-t` placed
    // earlier would bind to the wrong input and the encode would never end).
    let secs = seconds.to_string();
    let mut args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=30",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if with_audio {
        args.extend(
            ["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]
                .iter()
                .map(|s| s.to_string()),
        );
    }
    args.extend(
        ["-c:v", "libx264", "-pix_fmt", "yuv420p"]
            .iter()
            .map(|s| s.to_string()),
    );
    if with_audio {
        args.extend(
            ["-c:a", "aac", "-b:a", "128k"]
                .iter()
                .map(|s| s.to_string()),
        );
    }
    args.push("-t".to_string());
    args.push(secs);
    args.push(path.to_str().expect("utf8 path").to_string());
    run_ffmpeg(ffmpeg, &args);
    path
}

/// Generates an aac audio-only m4a of `seconds` length at 48 kHz.
pub fn gen_audio(ffmpeg: &Path, dir: &Path, seconds: f64) -> PathBuf {
    let path = dir.join("src.m4a");
    let args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=600:sample_rate=48000",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        "-t",
        &seconds.to_string(),
        path.to_str().expect("utf8 path"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    run_ffmpeg(ffmpeg, &args);
    path
}

/// ffprobe's summary of a generated or exported file.
pub fn probe(file: &Path, ffmpeg: &Path) -> MediaSummary {
    ffprobe(file, ffmpeg).expect("probe succeeds on a fixture")
}
