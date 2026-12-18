//! Fixture tests of the CLIP tagger wrapper script's media probing contract:
//! ffprobe failure and "video stream but no extractable frame" exit non-zero
//! with a reason on stderr, while a confirmed audio-only file prints empty
//! tags and exits 0 without touching the model. No Python ML runtime or model
//! is needed: the script uses only the standard library on these paths and
//! ffprobe/ffmpeg are replaced by small shell scripts.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{scratch, shell_script};

/// The script needs a `python3` interpreter; minimal/containerised Linux
/// images may not have one, so the fixture tests skip (with a printed
/// reason) instead of failing there.
fn python3_available() -> bool {
    match Command::new("python3").arg("--version").output() {
        Ok(output) if output.status.success() => true,
        Ok(output) => {
            eprintln!(
                "clip_tagger tests skipped: `python3 --version` failed with {}",
                output.status
            );
            false
        }
        Err(error) => {
            eprintln!("clip_tagger tests skipped: python3 not available: {error}");
            false
        }
    }
}

fn script_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/analysis-clip-tagger.py")
}

fn run_script(dir: &Path, input: &Path, ffprobe: &Path, ffmpeg: &Path) -> Output {
    let mut args: Vec<String> = vec![
        script_path().display().to_string(),
        "--model-dir".to_owned(),
        dir.join("no-model-dir").display().to_string(),
        "--input".to_owned(),
        input.display().to_string(),
        "--duration".to_owned(),
        "1".to_owned(),
        "--times".to_owned(),
        "0.5".to_owned(),
        "--frames".to_owned(),
        "1".to_owned(),
        "--ffprobe".to_owned(),
        ffprobe.display().to_string(),
        "--ffmpeg".to_owned(),
        ffmpeg.display().to_string(),
    ];
    args.remove(0);
    Command::new("python3")
        .arg(script_path())
        .args(&args)
        .output()
        .expect("run python3 on the clip tagger script")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn ffprobe_failure_is_reported_and_exits_non_zero() {
    if !python3_available() {
        return;
    }
    let dir = scratch("clip-tagger-probe-fail");
    let media = dir.join("clip.wav");
    std::fs::write(&media, b"not really audio").expect("media");
    let ffprobe = shell_script(
        &dir.join("ffprobe-fail"),
        "printf 'ffprobe exploded\\n' >&2\nexit 2",
    );
    let ffmpeg = shell_script(&dir.join("ffmpeg-unused"), "exit 1");
    let output = run_script(&dir, &media, &ffprobe, &ffmpeg);
    assert!(
        !output.status.success(),
        "ffprobe failure must not be treated as audio-only"
    );
    let error = stderr(&output);
    assert!(error.contains("ffprobe failed"), "{error}");
    assert!(error.contains("ffprobe exploded"), "{error}");
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("tags"),
        "no tags JSON on failure"
    );

    // A missing ffprobe binary is also an error, not silent empty tags.
    let missing = dir.join("no-such-ffprobe");
    let output = run_script(&dir, &media, &missing, &ffmpeg);
    assert!(!output.status.success());
    let error = stderr(&output);
    assert!(error.contains("ffprobe could not be started"), "{error}");
}

#[test]
fn confirmed_audio_only_returns_empty_tags_and_exits_zero() {
    if !python3_available() {
        return;
    }
    let dir = scratch("clip-tagger-audio-only");
    let media = dir.join("voice.wav");
    std::fs::write(&media, b"audio bytes").expect("media");
    // No video stream in the ffprobe output; ffmpeg must never be called.
    let ffprobe = shell_script(&dir.join("ffprobe-audio"), "exit 0");
    let ffmpeg = shell_script(&dir.join("ffmpeg-must-not-run"), "exit 9");
    let output = run_script(&dir, &media, &ffprobe, &ffmpeg);
    assert!(
        output.status.success(),
        "audio-only must exit 0: {}",
        stderr(&output)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("tags JSON on stdout");
    assert_eq!(value, serde_json::json!({"tags": []}));
}

#[test]
fn video_stream_without_extractable_frames_exits_non_zero() {
    if !python3_available() {
        return;
    }
    let dir = scratch("clip-tagger-no-frames");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"video bytes").expect("media");
    let ffprobe = shell_script(&dir.join("ffprobe-video"), "printf '0\\n'");
    let ffmpeg = shell_script(
        &dir.join("ffmpeg-fail"),
        "printf 'decode failed\\n' >&2\nexit 1",
    );
    let output = run_script(&dir, &media, &ffprobe, &ffmpeg);
    assert!(
        !output.status.success(),
        "a video with zero extracted frames must fail"
    );
    let error = stderr(&output);
    assert!(error.contains("no frame could be extracted"), "{error}");
    assert!(error.contains("decode failed"), "{error}");
}
