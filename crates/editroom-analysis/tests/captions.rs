//! The shared caption pipeline (`editroom_analysis::captions`): a project's
//! captioned clips → transcript words (cache first, a fresh local whisper run
//! for a miss) → the laid-out caption blocks. Uses a fake whisper CLI, so no
//! model, network or ffmpeg is needed.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{call_count, scratch, shell_script};
use editroom_analysis::{
    AnalysisConfig, CliFlavor, caption_blocks_report_with, caption_blocks_with,
    caption_transcripts_with,
};
use editroom_project::captions::CaptionTrack;
use editroom_project::{Clip, ClipKind, MediaAsset, MediaKind, Project};

const WORDS_JSON: &str = r#"{"transcription":[{"offsets":{"from":0,"to":900},"text":" quick brown","tokens":[{"text":" quick","t0":0,"t1":400},{"text":" brown","t0":450,"t1":900}]},{"offsets":{"from":1500,"to":2400},"text":" fox jumps","tokens":[{"text":" fox","t0":1500,"t1":1900},{"text":" jumps","t0":1950,"t1":2400}]}]}"#;

/// A fake whisper.cpp CLI writing `WORDS_JSON` to its `-of` base and counting
/// every invocation.
fn fake_whisper(dir: &Path, counter: &Path) -> PathBuf {
    let body = format!(
        "printf '%s\\n' \"$*\" >> \"{}\"\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-of\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nprintf '%s' '{}' > \"$out.json\"\n",
        counter.display(),
        WORDS_JSON.replace('\'', "'\\''"),
    );
    shell_script(&dir.join("fake-whisper-cli"), &body)
}

/// A fake whisper CLI that fails (exit 1, no output) whenever its arguments
/// mention `marker` (a source file name) and writes `WORDS_JSON` otherwise.
fn fake_whisper_failing_on(dir: &Path, counter: &Path, marker: &str) -> PathBuf {
    let body = format!(
        "printf '%s\\n' \"$*\" >> \"{}\"\ncase \"$*\" in *{marker}*) exit 1;; esac\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-of\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nprintf '%s' '{}' > \"$out.json\"\n",
        counter.display(),
        WORDS_JSON.replace('\'', "'\\''"),
    );
    shell_script(&dir.join("fake-whisper-cli"), &body)
}

/// A project with two captioned audio clips (the second one starting at 3 s)
/// backed by two different media files.
fn project_with_two_captioned_audio(first: &Path, second: &Path) -> Project {
    let mut project = Project::new(320, 180, 30.0);
    let track = project.audio_tracks[0].id;
    for (index, media) in [first, second].into_iter().enumerate() {
        let asset_id = editroom_project::Marker::new(index as f64, "").id;
        project.assets.push(MediaAsset {
            id: asset_id,
            path: media.display().to_string(),
            relative_path: None,
            playable_path: None,
            name: media
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "voice.wav".to_owned()),
            kind: MediaKind::Audio,
            duration: 3.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            bookmark: None,
            other: Default::default(),
        });
        project.clips.push(Clip {
            id: editroom_project::Marker::new(index as f64, "").id,
            track_id: track,
            kind: ClipKind::Audio,
            asset_id: Some(asset_id),
            start: index as f64 * 3.0,
            duration: 3.0,
            captioned: Some(true),
            ..Clip::default()
        });
    }
    project.captions = Some(CaptionTrack::default());
    project
}

fn project_with_captioned_audio(media: &Path, has_audio: bool) -> Project {
    let mut project = Project::new(320, 180, 30.0);
    let asset_id = editroom_project::Marker::new(0.0, "").id;
    project.assets.push(MediaAsset {
        id: asset_id,
        path: media.display().to_string(),
        relative_path: None,
        playable_path: None,
        name: "voice.wav".into(),
        kind: MediaKind::Audio,
        duration: 3.0,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio,
        bookmark: None,
        other: Default::default(),
    });
    let track = project.audio_tracks[0].id;
    project.clips.push(Clip {
        id: editroom_project::Marker::new(0.0, "").id,
        track_id: track,
        kind: ClipKind::Audio,
        asset_id: Some(asset_id),
        start: 0.0,
        duration: 3.0,
        captioned: Some(true),
        ..Clip::default()
    });
    project.captions = Some(CaptionTrack::default());
    project
}

fn config(script: &Path, model: &Path, cache: &Path) -> AnalysisConfig {
    AnalysisConfig {
        whisper_bin: Some(script.to_path_buf()),
        whisper_model: Some(model.to_path_buf()),
        whisper_flavor: Some(CliFlavor::WhisperCpp),
        whisper_language: Some("en".into()),
        whisper_timeout: Duration::from_secs(10),
        cache_dir: Some(cache.to_path_buf()),
        ..AnalysisConfig::default()
    }
}

#[test]
fn caption_transcripts_and_blocks_read_the_cache_first() {
    let dir = scratch("captions-blocks");
    let media = dir.join("voice.wav");
    std::fs::write(&media, b"0123456789").expect("media");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let counter = dir.join("calls.log");
    let script = fake_whisper(&dir, &counter);
    let cache = dir.join("cache");
    let config = config(&script, &model, &cache);
    let project = project_with_captioned_audio(&media, true);

    let (words, reason) = caption_transcripts_with(&project, &config);
    assert!(reason.is_none(), "reason: {reason:?}");
    let asset_id = project.clips[0].asset_id.expect("asset");
    let texts: Vec<&str> = words[&asset_id]
        .iter()
        .map(|word| word.text.as_str())
        .collect();
    assert_eq!(texts, ["quick", "brown", "fox", "jumps"]);
    assert_eq!(call_count(&counter), 1, "a cache miss transcribes once");

    let (blocks, reason) = caption_blocks_with(&project, &config);
    assert!(reason.is_none(), "reason: {reason:?}");
    assert_eq!(
        blocks.iter().map(|block| block.text()).collect::<Vec<_>>(),
        ["quick brown", "fox jumps"],
        "a 0.6 s pause splits the phrases"
    );
    assert_eq!(call_count(&counter), 1, "the second call is a cache hit");
}

#[test]
fn unavailable_provider_degrades_to_empty_blocks_with_a_reason() {
    let dir = scratch("captions-unavailable");
    let media = dir.join("voice.wav");
    std::fs::write(&media, b"0123456789").expect("media");
    let config = AnalysisConfig {
        whisper_bin: Some(dir.join("no-such-whisper")),
        whisper_model: None,
        cache_dir: Some(dir.join("cache")),
        ..AnalysisConfig::default()
    };
    let project = project_with_captioned_audio(&media, true);
    let (words, reason) = caption_transcripts_with(&project, &config);
    assert!(words.is_empty());
    assert!(reason.is_some(), "unavailable provider reports a reason");
    let (blocks, reason) = caption_blocks_with(&project, &config);
    assert!(blocks.is_empty());
    assert!(reason.is_some());
}

#[test]
fn assets_without_audio_or_offline_files_are_skipped_without_a_provider_run() {
    let dir = scratch("captions-skip");
    let media = dir.join("voice.wav");
    std::fs::write(&media, b"0123456789").expect("media");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let counter = dir.join("calls.log");
    let script = fake_whisper(&dir, &counter);
    let cache = dir.join("cache");
    let config = config(&script, &model, &cache);

    let silent = project_with_captioned_audio(&media, false);
    let (words, reason) = caption_transcripts_with(&silent, &config);
    assert!(words.is_empty(), "an asset with no audio is skipped");
    assert!(reason.is_none());
    assert_eq!(call_count(&counter), 0);

    let offline = project_with_captioned_audio(&dir.join("missing.wav"), true);
    let (words, reason) = caption_transcripts_with(&offline, &config);
    assert!(words.is_empty(), "an offline asset is skipped");
    assert!(reason.is_none());
    assert_eq!(call_count(&counter), 0, "nothing was transcribed");
}

#[test]
fn partial_transcript_failures_are_reported_alongside_the_successful_blocks() {
    let dir = scratch("captions-partial");
    let good = dir.join("good-voice.wav");
    let bad = dir.join("fail-voice.wav");
    std::fs::write(&good, b"0123456789").expect("good media");
    std::fs::write(&bad, b"0123456789").expect("bad media");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let counter = dir.join("calls.log");
    let script = fake_whisper_failing_on(&dir, &counter, "fail-voice");
    let cache = dir.join("cache");
    let config = config(&script, &model, &cache);
    let project = project_with_two_captioned_audio(&good, &bad);

    let report = caption_blocks_report_with(&project, &config);
    assert!(
        !report.blocks.is_empty(),
        "the good asset's transcript still produces blocks"
    );
    assert_eq!(report.failures.len(), 1, "failures: {:?}", report.failures);
    assert_eq!(report.failures[0].name, "fail-voice.wav");
    assert!(
        !report.failures[0].reason.is_empty(),
        "the failure carries the provider's reason"
    );
    assert!(
        report.unavailable.is_some(),
        "the legacy unavailable reason is the first failure"
    );
    let (blocks, reason) = caption_blocks_with(&project, &config);
    assert_eq!(
        blocks, report.blocks,
        "caption_blocks_with keeps its meaning"
    );
    assert_eq!(reason, report.unavailable);
}

#[test]
fn a_cached_asset_still_reports_blocks_while_another_asset_has_no_provider() {
    let dir = scratch("captions-cached-partial");
    let good = dir.join("good-voice.wav");
    let bad = dir.join("other-voice.wav");
    std::fs::write(&good, b"0123456789").expect("good media");
    std::fs::write(&bad, b"0123456789").expect("other media");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let counter = dir.join("calls.log");
    let script = fake_whisper(&dir, &counter);
    let cache = dir.join("cache");
    let config = config(&script, &model, &cache);
    // Prime the cache for the good asset only.
    let good_only = project_with_captioned_audio(&good, true);
    let (words, reason) = caption_transcripts_with(&good_only, &config);
    assert!(reason.is_none(), "reason: {reason:?}");
    assert!(!words.is_empty());
    // The provider becomes unavailable (the CLI is no longer executable)
    // while the cache keeps the good asset's transcript.
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = std::fs::metadata(&script)
            .expect("script metadata")
            .permissions();
        permissions.set_mode(0o644);
        std::fs::set_permissions(&script, permissions).expect("script chmod");
    }
    let project = project_with_two_captioned_audio(&good, &bad);
    let report = caption_blocks_report_with(&project, &config);
    assert!(
        !report.blocks.is_empty(),
        "the cached asset's words still produce blocks"
    );
    assert_eq!(report.failures.len(), 1, "failures: {:?}", report.failures);
    assert_eq!(report.failures[0].name, "other-voice.wav");
    assert!(
        report.failures[0].reason.contains("not executable")
            || report.failures[0].reason.contains("unavailable"),
        "reason: {}",
        report.failures[0].reason
    );
    assert!(report.unavailable.is_some());
}
