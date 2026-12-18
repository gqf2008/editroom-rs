//! End-to-end tests of the `editroom-magic` binary: a real `.room` file
//! written, a prompt planned, dry-run leaves it untouched, apply saves the
//! result, the history file records the prompt, and errors have clear exit
//! codes with a clean stdout. No network and no ffmpeg is needed here.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use editroom_magic::new_title_clip;
use editroom_project::{ClipKind, MediaAsset, MediaKind, Project, TrackKind};
use uuid::Uuid;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_editroom-magic")
}

fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("editroom-magic-cli-tests"));
    let dir = base.join("editroom-magic-cli-tests").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn project_with_one_clip(path: &Path) -> Project {
    let mut project = Project::new(1920, 1080, 30.0);
    let video = Uuid::new_v4();
    let audio = Uuid::new_v4();
    project.assets.push(MediaAsset {
        id: video,
        path: "/media/clip-a.mp4".to_string(),
        relative_path: None,
        playable_path: None,
        name: "clip-a".to_string(),
        kind: MediaKind::Video,
        duration: 8.0,
        width: 1280,
        height: 720,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
        other: Default::default(),
    });
    project.assets.push(MediaAsset {
        id: audio,
        path: "/media/music.m4a".to_string(),
        relative_path: None,
        playable_path: None,
        name: "music".to_string(),
        kind: MediaKind::Audio,
        duration: 20.0,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio: true,
        bookmark: None,
        other: Default::default(),
    });
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    let link = Uuid::new_v4();
    let mut video_clip = new_title_clip(v1, 0.0, 8.0);
    video_clip.kind = ClipKind::Video;
    video_clip.asset_id = Some(video);
    video_clip.link_id = Some(link);
    let mut audio_clip = new_title_clip(a1, 0.0, 8.0);
    audio_clip.kind = ClipKind::Audio;
    audio_clip.asset_id = Some(video);
    audio_clip.link_id = Some(link);
    project.clips.push(video_clip);
    project.clips.push(audio_clip);
    project.save(path).expect("save project");
    project
}

fn run(args: &[&str]) -> Output {
    let mut command = Command::new(binary());
    command.args(args);
    for name in [
        "EDITROOM_MAGIC_BASE_URL",
        "EDITROOM_MAGIC_REMOTE",
        "EDITROOM_MAGIC_MODEL",
        "EDITROOM_MAGIC_OPENAI_MODEL",
        "EDITROOM_MAGIC_ANTHROPIC_MODEL",
        "EDITROOM_MAGIC_TIMEOUT",
        "EDITROOM_MAGIC_LOCAL_KEY",
        "EDITROOM_MAGIC_ALLOW_INSECURE_HTTP",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "EDITROOM_MAGIC_HISTORY",
    ] {
        command.env_remove(name);
    }
    command.output().expect("run editroom-magic")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn dry_run_prints_the_plan_and_changes_nothing() {
    let dir = scratch("dry-run");
    let room = dir.join("base.room");
    project_with_one_clip(&room);
    let before = std::fs::read(&room).expect("base room");
    let history = dir.join("history.json");

    let output = run(&[
        "--open",
        room.to_str().expect("path"),
        "--prompt",
        "在 0:05 加标记 Intro",
        "--dry-run",
        "--json",
        "--history-file",
        history.to_str().expect("path"),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr_text(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout_text(&output)).expect("json");
    assert_eq!(value["mode"], "dry-run");
    assert_eq!(value["changed"], false);
    let steps = value["steps"].as_array().expect("steps array");
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["label"], "Marker");
    assert!(steps[0]["preview"].as_str().unwrap_or("").contains("Intro"));
    assert_eq!(
        std::fs::read(&room).expect("base room"),
        before,
        "dry run touched the file"
    );
    // A dry run has no side effects: the history file is not written.
    assert!(
        !history.exists(),
        "a dry run must not write the prompt history"
    );
}

#[test]
fn apply_saves_the_edited_project_as_one_undo_step() {
    let dir = scratch("apply");
    let room = dir.join("base.room");
    project_with_one_clip(&room);
    let out = dir.join("out.room");
    let history = dir.join("history.json");

    let output = run(&[
        "--open",
        room.to_str().expect("path"),
        "--prompt",
        "在 0:05 加标记 Intro，开头加标题『Trip』",
        "--apply",
        "--save",
        out.to_str().expect("path"),
        "--json",
        "--no-history",
    ]);
    assert!(output.status.success(), "stderr: {}", stderr_text(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout_text(&output)).expect("json");
    assert_eq!(value["mode"], "apply");
    assert_eq!(value["changed"], true);
    assert_eq!(value["undo"]["steps"], 1);
    assert!(
        value["undo"]["label"]
            .as_str()
            .unwrap_or("")
            .starts_with("Magic: ")
    );

    let saved = Project::load(&out).expect("saved project loads");
    assert!(saved.markers().iter().any(|m| m.name == "Intro"));
    let title = saved
        .clips
        .iter()
        .find(|clip| clip.kind == ClipKind::Text)
        .expect("title clip");
    assert_eq!(title.text.string, "Trip");
    assert!(!history.exists(), "--no-history writes nothing");
}

#[test]
fn a_length_and_frame_request_makes_a_vertical_cut() {
    let dir = scratch("vertical");
    let room = dir.join("base.room");
    project_with_one_clip(&room);
    let out = dir.join("out.room");
    let history = dir.join("history.json");
    let output = run(&[
        "--open",
        room.to_str().expect("path"),
        "--prompt",
        "剪成 5 秒，竖屏，配乐",
        "--apply",
        "--save",
        out.to_str().expect("path"),
        "--json",
        "--history-file",
        history.to_str().expect("path"),
    ]);
    assert!(output.status.success(), "stderr: {}", stderr_text(&output));
    // An applied run with a history file records the prompt (no key inside).
    let history_text = std::fs::read_to_string(&history).expect("history file");
    assert!(history_text.contains("剪成 5 秒，竖屏，配乐"));
    assert!(!history_text.to_lowercase().contains("api_key"));
    let saved = Project::load(&out).expect("saved project loads");
    assert_eq!((saved.width, saved.height), (1080, 1920));
    assert!(saved.clips.iter().all(|clip| clip.end() <= 5.0 + 1e-6));
    assert!(
        saved.duration() > 3.5,
        "the cut uses the library: {}",
        saved.duration()
    );
    // A music bed on a free audio track (the library's only audio asset).
    assert!(
        saved
            .clips
            .iter()
            .any(|clip| clip.kind == ClipKind::Audio && clip.link_id.is_none())
    );
}

#[test]
fn an_unintelligible_request_fails_with_a_clear_message_and_exit_1() {
    let dir = scratch("nothing");
    let room = dir.join("base.room");
    project_with_one_clip(&room);
    let output = run(&[
        "--open",
        room.to_str().expect("path"),
        "--prompt",
        "hello there",
        "--dry-run",
        "--no-history",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout_text(&output).is_empty(),
        "stdout stays clean on error"
    );
    let stderr = stderr_text(&output);
    assert!(stderr.contains("nothing to do"), "stderr: {stderr}");
    let _ = TrackKind::Video;
}

#[test]
fn apply_without_save_or_export_is_a_usage_error_and_changes_nothing() {
    let dir = scratch("apply-no-output");
    let room = dir.join("base.room");
    project_with_one_clip(&room);
    let before = std::fs::read(&room).expect("base room");
    let output = run(&[
        "--open",
        room.to_str().expect("path"),
        "--prompt",
        "在 0:05 加标记 Intro",
        "--apply",
        "--no-history",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout_text(&output).is_empty(), "stdout stays clean");
    assert!(stderr_text(&output).contains("--save"));
    assert_eq!(std::fs::read(&room).expect("base room"), before);
}

#[test]
fn providers_json_keeps_remote_off_by_default() {
    let output = run(&["--providers", "--json"]);
    assert!(output.status.success(), "stderr: {}", stderr_text(&output));
    let value: serde_json::Value = serde_json::from_str(&stdout_text(&output)).expect("json");
    let providers = value["providers"].as_array().expect("providers");
    let local = providers
        .iter()
        .find(|p| p["name"] == "local")
        .expect("local");
    assert_eq!(local["available"], true);
    let openai = providers
        .iter()
        .find(|p| p["name"] == "openai-compat")
        .expect("openai");
    assert_eq!(openai["available"], false);
    let anthropic = providers
        .iter()
        .find(|p| p["name"] == "anthropic-compat")
        .expect("anthropic");
    assert_eq!(anthropic["available"], false);
}

#[test]
fn usage_errors_exit_2_and_missing_files_exit_1() {
    let output = run(&["--dry-run", "--apply"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr_text(&output).contains("--dry-run"));

    let dir = scratch("missing");
    let missing = dir.join("nope.room");
    let output = run(&[
        "--open",
        missing.to_str().expect("path"),
        "--prompt",
        "剪成 5 秒",
        "--dry-run",
        "--no-history",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout_text(&output).is_empty());

    let output = run(&["--providers"]);
    assert!(output.status.success());
    assert!(stdout_text(&output).contains("local"));
}

#[test]
fn the_remote_env_switch_is_gone_and_the_settings_file_reports_it() {
    // The legacy EDITROOM_MAGIC_REMOTE env variable must not turn remote
    // endpoints on any more: the switch is the settings file (magic.remoteEnabled).
    let dir = scratch("env-remote");
    let output = Command::new(binary())
        .args(["--providers", "--json"])
        .env("EDITROOM_MAGIC_REMOTE", "1")
        .env("EDITROOM_MAGIC_ALLOW_INSECURE_HTTP", "1")
        .env("EDITROOM_SETTINGS_PATH", dir.join("settings.json"))
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .output()
        .expect("run editroom-magic");
    assert!(output.status.success(), "{}", stderr_text(&output));
    let text = stdout_text(&output);
    let value: serde_json::Value = serde_json::from_str(&text).expect("json providers");
    let openai = value["providers"]
        .as_array()
        .and_then(|list| list.iter().find(|p| p["name"] == "openai-compat"))
        .expect("openai-compat listed");
    assert_eq!(openai["available"], serde_json::json!(false));
    assert!(
        openai["unavailable_reason"]
            .as_str()
            .unwrap_or("")
            .contains("magic.remoteEnabled")
    );
    assert!(!text.contains("EDITROOM_MAGIC_REMOTE"));
}
