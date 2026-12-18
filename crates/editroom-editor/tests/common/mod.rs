//! Shared fixtures for the editor tests: tiny clips made by the machine's
//! ffmpeg, once per test binary, under `CARGO_TARGET_DIR` (never the
//! checkout, never the internal disk). A test binary that finds no ffmpeg
//! prints why and skips — it does not fail the gate on a machine that has
//! none.

// Each test binary includes this module and uses a different subset of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use editroom_editor::Editor;

/// Where the fixtures live.
pub struct Fixtures {
    /// 320×180, 30 fps, 4 s, H.264 with an AAC tone.
    pub clip1: PathBuf,
    /// Same shape, 4 s, a different tone and picture.
    pub clip2: PathBuf,
    /// 320×180, 30 fps, 6 s (longer, for trims and splits).
    pub clip3: PathBuf,
    /// Audio only: 48 kHz mono PCM, 3 s.
    pub voice: PathBuf,
    /// Bytes that are not a media file.
    pub broken: PathBuf,
    /// A folder to save projects and outputs into (each test makes its own
    /// subfolder through [`case_dir`]).
    pub scratch: PathBuf,
}

/// The fixtures, generating them on first use; `None` without ffmpeg.
pub fn fixtures() -> Option<&'static Fixtures> {
    static FIXTURES: OnceLock<Option<Arc<Fixtures>>> = OnceLock::new();
    FIXTURES
        .get_or_init(|| {
            let Some(ffmpeg) = editroom_export::locate_ffmpeg() else {
                eprintln!(
                    "SKIPPED: no ffmpeg found on this machine — every test that needs the media fixtures is skipped"
                );
                return None;
            };
            let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
            let dir = PathBuf::from(base).join("editroom-editor-tests");
            let media = dir.join("media");
            std::fs::create_dir_all(&media).expect("fixture dir creates");
            let fixtures = Fixtures {
                clip1: gen_video(&ffmpeg, &media, "clip1", 4.0, 320, 180, 440.0),
                clip2: gen_video(&ffmpeg, &media, "clip2", 4.0, 320, 180, 660.0),
                clip3: gen_video(&ffmpeg, &media, "clip3", 6.0, 320, 180, 880.0),
                voice: gen_audio(&ffmpeg, &media, "voice"),
                broken: media.join("broken.mp4"),
                scratch: dir,
            };
            std::fs::write(&fixtures.broken, b"this is not a media file at all\n")
                .expect("broken fixture");
            Some(Arc::new(fixtures))
        })
        .as_deref()
}

/// A fresh folder for one test, under the fixtures' scratch directory.
pub fn case_dir(name: &str) -> PathBuf {
    let dir = fixtures()
        .expect("ffmpeg: the test needs fixtures")
        .scratch
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("case dir creates");
    dir
}

/// An editor with the three clips and the voice imported and appended to
/// V1/A1.
pub fn editor_with_sequence() -> Editor {
    let fixtures = fixtures().expect("ffmpeg: the test needs fixtures");
    let mut editor = Editor::empty();
    let imported = editor.import(&[
        fixtures.clip1.clone(),
        fixtures.clip2.clone(),
        fixtures.clip3.clone(),
        fixtures.voice.clone(),
    ]);
    assert!(imported.failed.is_empty(), "{:?}", imported.failed);
    editor
        .append_to_timeline(&imported.added, Default::default())
        .expect("clips");
    editor
}

/// An editor opened from a project file whose sequence is the frame size of
/// the test clips (320×180), with `paths` appended `repeats` times — so an
/// export of it has little to encode. Built through the public API only: a
/// throwaway editor probes the files, the project crate writes the file.
pub fn small_editor(paths: &[PathBuf], repeats: usize) -> Editor {
    let mut probe = Editor::empty();
    let assets: Vec<_> = probe.import(paths).added;
    assert_eq!(assets.len(), paths.len(), "every path imports");
    let mut project = editroom_project::Project::new(320, 180, 30.0);
    for asset in &assets {
        project
            .assets
            .push(probe.project().asset(*asset).expect("asset").clone());
    }
    let (video, audio) = (project.video_tracks[0].id, project.audio_tracks[0].id);
    for _ in 0..repeats {
        for asset in &assets {
            project.append_asset(*asset, video, audio).expect("clips");
        }
    }
    // A folder of its own: export tests run in parallel and each builds one.
    let dir = fixtures()
        .expect("ffmpeg: the test needs fixtures")
        .scratch
        .join("small-editor")
        .join(unique_stamp().to_string());
    std::fs::create_dir_all(&dir).expect("small-editor dir");
    let room = dir.join("small.room");
    project.save(&room).expect("project file");
    Editor::open(&room).expect("open")
}

/// A name no other call shares.
fn unique_stamp() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    nanos.wrapping_add(u128::from(COUNTER.fetch_add(1, Ordering::Relaxed)))
}

/// Polls until no job is out, for at most `timeout`; returns how many
/// results arrived in total. Fails the test on a timeout.
pub fn wait_for_jobs(editor: &mut Editor, timeout: Duration) -> usize {
    let started = Instant::now();
    let mut arrived = 0;
    loop {
        arrived += editor.poll_jobs();
        if editor.pending_jobs() == 0 {
            return arrived;
        }
        assert!(
            started.elapsed() < timeout,
            "jobs did not finish in {timeout:?}; still out: {}",
            editor.pending_jobs()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A scratch file beside the fixture it will become; generation writes here
/// and renames into place, so an interrupted ffmpeg never leaves a partial
/// file under the final name.
fn scratch_media(dir: &Path, name: &str, extension: &str) -> PathBuf {
    dir.join(format!(".{name}.{}.tmp.{extension}", unique_stamp()))
}

fn publish(scratch: &Path, path: &Path) {
    if let Err(error) = std::fs::rename(scratch, path) {
        let _ = std::fs::remove_file(scratch);
        panic!(
            "cannot move fixture {} into place at {}: {error}",
            scratch.display(),
            path.display()
        );
    }
}

fn gen_video(
    ffmpeg: &Path,
    dir: &Path,
    name: &str,
    seconds: f64,
    width: u32,
    height: u32,
    tone: f64,
) -> PathBuf {
    let path = dir.join(format!("{name}.mp4"));
    if path.is_file() {
        return path;
    }
    let scratch = scratch_media(dir, name, "mp4");
    let size = format!("testsrc2=size={width}x{height}:rate=30");
    let sound = format!("sine=frequency={tone}:sample_rate=48000");
    let args = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        &size,
        "-f",
        "lavfi",
        "-i",
        &sound,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "28",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "30",
        "-c:a",
        "aac",
        "-b:a",
        "96k",
        "-t",
        &seconds.to_string(),
    ];
    run(ffmpeg, &args, &scratch);
    publish(&scratch, &path);
    path
}

fn gen_audio(ffmpeg: &Path, dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.wav"));
    if path.is_file() {
        return path;
    }
    let scratch = scratch_media(dir, name, "wav");
    let args = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=300:sample_rate=48000",
        "-ac",
        "1",
        "-c:a",
        "pcm_s16le",
        "-t",
        "3",
    ];
    run(ffmpeg, &args, &scratch);
    publish(&scratch, &path);
    path
}

/// Runs ffmpeg to completion; panics with its stderr on failure, removing
/// the partial output first.
fn run(ffmpeg: &Path, args: &[&str], output: &Path) {
    let result = Command::new(ffmpeg)
        .args(args)
        .arg(output)
        .output()
        .expect("ffmpeg spawns");
    if !result.status.success() {
        let _ = std::fs::remove_file(output);
        panic!(
            "fixture generation failed for {}: {}",
            output.display(),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[cfg(unix)]
#[test]
fn a_failed_fixture_command_removes_its_partial_output() {
    let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let dir = PathBuf::from(base).join("editroom-editor-tests/fixture-failure");
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let output = dir.join("partial.mp4");
    let _ = std::fs::remove_file(&output);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(
            Path::new("/bin/sh"),
            &["-c", "printf partial > \"$1\"; exit 1", "sh"],
            &output,
        );
    }));
    assert!(result.is_err(), "the failed command panics");
    assert!(
        !output.exists(),
        "no partial fixture is left under the final name"
    );
}
