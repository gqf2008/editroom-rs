//! Headless `editroom-app --export` draws the project's captions: a black
//! clip with a tone, a fake whisper CLI (settings file, no model or network)
//! and the real binary; stdout stays clean (logs on stderr) and the exported
//! frame is decoded with ffmpeg and checked for caption pixels.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use editroom_project::captions::{CaptionStyle, CaptionTrack};
use editroom_project::{ClipKind, MediaAsset, MediaKind, Project};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_editroom-app")
}

fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("editroom-app-tests"));
    let dir = base
        .join("editroom-app-tests")
        .join("headless-captions")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(bin) = std::env::var_os("FFMPEG_BIN") {
        let path = PathBuf::from(bin);
        if path.is_file() {
            return Some(path);
        }
    }
    [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
}

fn shell_script(path: &Path, body: &str) -> PathBuf {
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt;
    let temp = path.with_extension("tmp");
    {
        let mut file = std::fs::File::create(&temp).expect("script temp");
        file.write_all(body.as_bytes()).expect("script body");
    }
    let mut permissions = std::fs::metadata(&temp)
        .expect("script metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&temp, permissions).expect("script chmod");
    std::fs::rename(&temp, path).expect("script rename");
    path.to_path_buf()
}

/// A fake whisper.cpp CLI: one phrase (`hello world`) across 0–1.5 s.
fn fake_whisper(dir: &Path) -> PathBuf {
    let json = r#"{"transcription":[{"offsets":{"from":0,"to":1500},"text":" hello world","tokens":[{"text":" hello","t0":0,"t1":750},{"text":" world","t0":750,"t1":1500}]}]}"#;
    let body = format!(
        "#!/bin/sh\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-of\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nprintf '%s' '{}' > \"$out.json\"\n",
        json.replace('\'', "'\\''")
    );
    shell_script(&dir.join("fake-whisper-cli"), &body)
}

/// A 2 s black 320×180 clip with a tone.
fn make_clip(ffmpeg: &Path, dir: &Path) -> PathBuf {
    let out = dir.join("clip.mp4");
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x180:r=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&out)
        .status()
        .expect("ffmpeg spawns");
    assert!(status.success(), "ffmpeg made the clip");
    out
}

fn caption_project(clip: &Path, hidden: bool) -> Project {
    let mut project = Project::new(320, 180, 30.0);
    let asset_id = editroom_project::Marker::new(0.0, "").id;
    project.assets.push(MediaAsset {
        id: asset_id,
        path: clip.display().to_string(),
        relative_path: None,
        playable_path: None,
        name: "clip".into(),
        kind: MediaKind::Video,
        duration: 2.0,
        width: 320,
        height: 180,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
        other: Default::default(),
    });
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    project
        .append_asset(asset_id, v1, a1)
        .expect("append asset");
    for clip in &mut project.clips {
        if clip.kind == ClipKind::Audio {
            clip.captioned = Some(true);
        }
    }
    project.captions = Some(CaptionTrack {
        hidden,
        style: CaptionStyle {
            size: 90.0,
            outline: false,
            highlight: false,
            ..CaptionStyle::default()
        },
        other: Default::default(),
    });
    project
}

fn bright_pixels(ffmpeg: &Path, video: &Path, at: f64) -> usize {
    let output = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &at.to_string(),
            "-i",
        ])
        .arg(video)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("ffmpeg frame");
    assert!(output.status.success(), "ffmpeg extracted a frame");
    output
        .stdout
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|pixel| pixel[0].max(pixel[1]).max(pixel[2]) > 128)
        .count()
}

fn export(room: &Path, out: &Path, settings: &Path) -> Output {
    let mut command = Command::new(binary());
    command
        .args([
            "--open",
            room.to_str().expect("room path"),
            "--export",
            out.to_str().expect("out path"),
            "--overwrite",
        ])
        .env("EDITROOM_SETTINGS_PATH", settings);
    for name in [
        "EDITROOM_WHISPER_BIN",
        "EDITROOM_WHISPER_MODEL",
        "EDITROOM_WHISPER_FLAVOR",
        "EDITROOM_ANALYSIS_CACHE",
    ] {
        command.env_remove(name);
    }
    command.output().expect("run editroom-app")
}

#[test]
fn headless_export_draws_captions_and_honours_hidden() {
    let Some(ffmpeg) = find_ffmpeg() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = scratch("captions");
    let clip = make_clip(&ffmpeg, &dir);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let script = fake_whisper(&dir);
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        serde_json::to_string(&serde_json::json!({
            "analysis.whisperBin": script.display().to_string(),
            "analysis.whisperModel": model.display().to_string(),
            "analysis.whisperFlavor": "whisper-cpp",
            "analysis.whisperLanguage": "en",
            "analysis.cacheDir": dir.join("analysis-cache").display().to_string(),
        }))
        .expect("settings JSON"),
    )
    .expect("write settings");

    let room = dir.join("visible.room");
    caption_project(&clip, false)
        .save(&room)
        .expect("save room");
    let out = dir.join("visible.mp4");
    let result = export(&room, &out, &settings);
    assert!(
        result.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        result.stdout.is_empty(),
        "stdout stays clean: {:?}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(out.is_file());
    let drawn = bright_pixels(&ffmpeg, &out, 0.2);
    assert!(drawn > 20, "caption pixels in the export: {drawn}");

    // The same project with a hidden caption track exports no caption pixels.
    let hidden_room = dir.join("hidden.room");
    caption_project(&clip, true)
        .save(&hidden_room)
        .expect("save hidden room");
    let hidden_out = dir.join("hidden.mp4");
    let result = export(&hidden_room, &hidden_out, &settings);
    assert!(
        result.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let hidden = bright_pixels(&ffmpeg, &hidden_out, 0.2);
    assert_eq!(hidden, 0, "hidden track draws no captions: {hidden}");
}

/// Settings pointing the analysis provider at the fake whisper CLI (with a
/// fresh cache directory under `dir`).
fn whisper_settings(dir: &Path, script: &Path, model: &Path) -> PathBuf {
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        serde_json::to_string(&serde_json::json!({
            "analysis.whisperBin": script.display().to_string(),
            "analysis.whisperModel": model.display().to_string(),
            "analysis.whisperFlavor": "whisper-cpp",
            "analysis.whisperLanguage": "en",
            "analysis.cacheDir": dir.join("analysis-cache").display().to_string(),
        }))
        .expect("settings JSON"),
    )
    .expect("write settings");
    settings
}

#[test]
fn headless_export_with_captions_keeps_the_in_out_range() {
    let Some(ffmpeg) = find_ffmpeg() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = scratch("range");
    let clip = make_clip(&ffmpeg, &dir);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let script = fake_whisper(&dir);
    let settings = whisper_settings(&dir, &script, &model);

    let mut project = caption_project(&clip, false);
    project.in_point = Some(0.4);
    project.out_point = Some(1.2);
    let room = dir.join("range.room");
    project.save(&room).expect("save room");
    let out = dir.join("range.mp4");
    let result = export(&room, &out, &settings);
    assert!(
        result.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        result.stdout.is_empty(),
        "stdout stays clean: {:?}",
        String::from_utf8_lossy(&result.stdout)
    );
    // The composed path carries the project's in/out range over: the export
    // lasts out − in (0.8 s), not the 2 s clip.
    let info = editroom_media::probe(&out).expect("probe the export");
    let duration = info.duration.as_secs_f64();
    assert!(
        (duration - 0.8).abs() < 0.2,
        "in/out range preserved: {duration:.3}s (expected ~0.8s)"
    );
    // The captions still draw inside the ranged export (export t=0.2 is
    // timeline 0.6, inside the 0–1.5 s caption).
    let drawn = bright_pixels(&ffmpeg, &out, 0.2);
    assert!(drawn > 20, "caption pixels in the ranged export: {drawn}");
}

#[test]
fn headless_export_without_transcripts_falls_back_to_the_simple_path() {
    let Some(ffmpeg) = find_ffmpeg() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = scratch("no-transcripts");
    let clip = make_clip(&ffmpeg, &dir);
    // A visible caption track, an empty cache and a provider that cannot run.
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        serde_json::to_string(&serde_json::json!({
            "analysis.whisperBin": dir.join("no-such-whisper").display().to_string(),
            "analysis.whisperModel": dir.join("no-such-model.bin").display().to_string(),
            "analysis.whisperFlavor": "whisper-cpp",
            "analysis.cacheDir": dir.join("analysis-cache").display().to_string(),
        }))
        .expect("settings JSON"),
    )
    .expect("write settings");
    let room = dir.join("no-transcript.room");
    caption_project(&clip, false)
        .save(&room)
        .expect("save room");
    let out = dir.join("no-transcript.mp4");
    let result = export(&room, &out, &settings);
    assert!(
        result.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        result.stdout.is_empty(),
        "stdout stays clean: {:?}",
        String::from_utf8_lossy(&result.stdout)
    );
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("transcripts unavailable") && stderr.contains("exporting without captions"),
        "the fallback explains why no captions were drawn: {stderr}"
    );
    assert!(out.is_file(), "the simple export path still wrote the file");
    assert_eq!(
        bright_pixels(&ffmpeg, &out, 0.2),
        0,
        "no transcript words means no caption pixels"
    );
}
