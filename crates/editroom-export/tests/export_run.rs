//! End-to-end exports through the real ffmpeg: copy and re-encode verified
//! with ffprobe, cancellation without leftovers, and monotonic progress.
//! Every test skips with a printed reason when the machine has no ffmpeg.

mod common;

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use editroom_export::{ExportError, ExportProgress, Strategy, export, plan};
use editroom_project::{MediaAsset, Project};

static ASSET_COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_id() -> String {
    let n = ASSET_COUNTER.fetch_add(1, Ordering::SeqCst) + 1;
    format!("BBBBBBB0-0000-4000-8000-{n:012}")
}

fn video_asset(path: &std::path::Path, duration: f64, has_audio: bool) -> MediaAsset {
    serde_json::from_value(serde_json::json!({
        "id": next_id(),
        "path": path.to_string_lossy(),
        "name": "fixture",
        "kind": "video",
        "duration": duration,
        "width": 320,
        "height": 240,
        "fps": 30,
        "hasAudio": has_audio,
    }))
    .expect("asset json parses")
}

fn audio_asset(path: &std::path::Path, duration: f64) -> MediaAsset {
    serde_json::from_value(serde_json::json!({
        "id": next_id(),
        "path": path.to_string_lossy(),
        "name": "sound",
        "kind": "audio",
        "duration": duration,
        "hasAudio": true,
    }))
    .expect("asset json parses")
}

/// Registers assets and appends them all to V1/A1.
fn build_project(assets: &[MediaAsset]) -> Project {
    let mut project = Project::new(1920, 1080, 30.0);
    project.assets = assets.to_vec();
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    for asset_id in assets.iter().map(|asset| asset.id).collect::<Vec<_>>() {
        project
            .append_asset(asset_id, v1, a1)
            .expect("append works");
    }
    project
}

/// ffmpeg's `mean_volume` reading for a file, in dB.
fn mean_volume(ffmpeg: &std::path::Path, file: &std::path::Path) -> f64 {
    let output = Command::new(ffmpeg)
        .arg("-hide_banner")
        .arg("-i")
        .arg(file)
        .arg("-af")
        .arg("volumedetect")
        .arg("-f")
        .arg("null")
        .arg("-")
        .output()
        .expect("ffmpeg runs for volumedetect");
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stderr.lines() {
        if let Some(rest) = line.split("mean_volume:").nth(1) {
            let value = rest.trim().trim_end_matches(" dB").trim();
            if let Ok(db) = value.parse::<f64>() {
                return db;
            }
        }
    }
    panic!("volumedetect printed no mean_volume for {file:?}; stderr was:\n{stderr}");
}

/// A tolerant frame-length comparison (±1 frame at 30 fps).
fn within_a_frame(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.0 / 30.0 + 1e-6
}

#[test]
fn stream_copy_preserves_duration_and_codecs() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("run-copy");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let project = build_project(&[video_asset(&src, 4.0, true)]);
    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert_eq!(plan.strategy, Strategy::StreamCopy);

    let out = dir.join("out.mp4");
    let cancelled = AtomicBool::new(false);
    let report = export(&plan, &ffmpeg, &out, &mut |_progress| {}, &cancelled)
        .expect("copy export succeeds");
    assert!(out.exists());
    // The command wrote to a hidden temp beside the destination; the
    // destination is the renamed result, so the command's last arg is the
    // temp path in the same directory, never the destination itself.
    let last = report.command.last().expect("command has an output");
    let last_path = std::path::Path::new(last);
    assert_ne!(last_path, out.as_path());
    assert_eq!(last_path.parent(), out.parent());
    assert!(
        last_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".editroom-tmp-")
    );
    assert!(!last_path.exists(), "the temp file was renamed away");

    let source = common::probe(&src, &ffmpeg);
    let summary = report.output.as_ref().expect("report carries the probe");
    assert!(
        within_a_frame(summary.duration, source.duration),
        "output {} vs source {}",
        summary.duration,
        source.duration
    );
    let out_video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video");
    let src_video = source
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video");
    assert_eq!(out_video.codec, src_video.codec);
    let out_audio = summary
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio");
    let src_audio = source
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio");
    assert_eq!(out_audio.codec, src_audio.codec);
}

#[test]
fn reencode_makes_the_timeline_length_with_sound() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("run-reencode");
    let sources: Vec<PathBuf> = (0..3)
        .map(|i| {
            let case = common::case_dir(&format!("run-reencode-{i}"));
            common::gen_video(&ffmpeg, &case, 4.0, true)
        })
        .collect();
    let sound = common::gen_audio(&ffmpeg, &dir, 4.0);
    let mut project = build_project(&[
        video_asset(&sources[0], 4.0, true),
        video_asset(&sources[1], 4.0, true),
        video_asset(&sources[2], 4.0, true),
        audio_asset(&sound, 4.0),
    ]);
    // The middle clip is trimmed to 2s: video clip and its linked twin.
    let linked = project
        .clips
        .iter()
        .filter(|clip| clip.start == 4.0)
        .map(|clip| clip.id)
        .collect::<Vec<_>>();
    assert_eq!(linked.len(), 2, "middle clip has a video and an audio half");
    for id in linked {
        project.trim_tail(id, 6.0).expect("trim works");
    }
    // The independent audio clip (4..8 on A1) slides to 2..6, overlapping.
    let indie = project
        .clips
        .iter()
        .find(|clip| clip.link_id.is_none() && clip.kind == editroom_project::ClipKind::Audio)
        .map(|clip| clip.id)
        .expect("independent audio clip exists");
    let clip = project
        .clips
        .iter_mut()
        .find(|clip| clip.id == indie)
        .expect("clip");
    clip.start = 2.0;

    // Timeline: video 0-4, 4-6, then a 2s black gap before 8-12 (a trim does
    // not ripple), total 12; the mix still runs the full 12s.
    assert_eq!(project.duration(), 12.0);
    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert!(matches!(plan.strategy, Strategy::Reencode { .. }));

    let out = dir.join("out.mp4");
    let cancelled = AtomicBool::new(false);
    let mut progress: Vec<ExportProgress> = Vec::new();
    let report = export(
        &plan,
        &ffmpeg,
        &out,
        &mut |step| progress.push(step),
        &cancelled,
    )
    .expect("re-encode export succeeds");
    assert!(out.exists());

    let summary = report.output.as_ref().expect("report carries the probe");
    assert!(
        within_a_frame(summary.duration, 12.0),
        "output duration {} != timeline 12",
        summary.duration
    );
    let out_video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video");
    let out_audio = summary
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio");
    assert_eq!(
        out_video.codec, "h264",
        "encoder was h264_videotoolbox or libopenh264, both h264"
    );
    assert_eq!(out_audio.codec, "aac");
    assert!(!progress.is_empty(), "progress fired");
    let loud = mean_volume(&ffmpeg, &out);
    assert!(loud > -70.0, "output is silent (mean_volume {loud} dB)");
}

#[test]
fn cancellation_kills_removes_and_leaves_no_orphan() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("run-cancel");
    // Long enough that the first progress line lands well before the encode
    // would finish on its own.
    let src = common::gen_video(&ffmpeg, &dir, 20.0, true);
    let mut project = build_project(&[video_asset(&src, 20.0, true)]);
    project.set_out_point(Some(18.0));
    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert!(matches!(plan.strategy, Strategy::Reencode { .. }));

    let out = dir.join("cancelled.mp4");
    let cancelled = AtomicBool::new(false);
    let fired = AtomicBool::new(false);
    let result = export(
        &plan,
        &ffmpeg,
        &out,
        &mut |_step| {
            if !fired.swap(true, Ordering::SeqCst) {
                cancelled.store(true, Ordering::SeqCst);
            }
        },
        &cancelled,
    );
    match result {
        Err(ExportError::Cancelled) => {}
        other => panic!("expected Cancelled, got {other:?}"),
    }
    assert!(!out.exists(), "the partial output must be removed");

    // No ffmpeg left behind carrying this run's output path.
    let listing = Command::new("ps")
        .arg("-axo")
        .arg("command=")
        .output()
        .expect("ps runs");
    let needle = out.to_string_lossy().into_owned();
    let leftover = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter(|line| line.contains("ffmpeg") && line.contains(&needle))
        .count();
    assert_eq!(
        leftover, 0,
        "an ffmpeg process outlived the cancelled export"
    );
}

#[test]
fn progress_is_monotonic_and_reaches_the_end() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("run-progress");
    let sources: Vec<PathBuf> = (0..2)
        .map(|i| {
            let case = common::case_dir(&format!("run-progress-{i}"));
            common::gen_video(&ffmpeg, &case, 4.0, true)
        })
        .collect();
    let project = build_project(&[
        video_asset(&sources[0], 4.0, true),
        video_asset(&sources[1], 4.0, true),
    ]);
    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert!(matches!(plan.strategy, Strategy::Reencode { .. }));

    let out = dir.join("out.mp4");
    let cancelled = AtomicBool::new(false);
    let mut steps: Vec<ExportProgress> = Vec::new();
    export(
        &plan,
        &ffmpeg,
        &out,
        &mut |step| steps.push(step),
        &cancelled,
    )
    .expect("export succeeds");

    assert!(!steps.is_empty(), "progress fired at least once");
    for pair in steps.windows(2) {
        assert!(
            pair[1].out_time >= pair[0].out_time,
            "progress went backwards: {:?} then {:?}",
            pair[0],
            pair[1]
        );
        assert_eq!(pair[0].total, plan.total);
    }
    let last = steps.last().expect("non-empty").out_time;
    assert!(
        last >= 0.99 * plan.total,
        "last progress {last} never reached 99% of {}",
        plan.total
    );
}

#[test]
fn a_failed_run_reports_ffmpeg_and_cleans_its_output() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("run-fail");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, false);
    let mut project = build_project(&[video_asset(&src, 4.0, false)]);
    project.set_out_point(Some(3.0));
    let plan = plan(&project, &ffmpeg).expect("plan succeeds");

    // Corrupt the source after planning: ffmpeg opens it and fails.
    std::fs::write(&src, b"this is not video at all").expect("corrupts the fixture");
    let out = dir.join("out.mp4");
    let cancelled = AtomicBool::new(false);
    let result = export(&plan, &ffmpeg, &out, &mut |_step| {}, &cancelled);
    match result {
        Err(ExportError::Ffmpeg { stderr, .. }) => {
            assert!(
                !stderr.trim().is_empty(),
                "ffmpeg's stderr travels with the error"
            );
        }
        other => panic!("expected an ffmpeg failure, got {other:?}"),
    }
    assert!(
        !out.exists(),
        "the partial output of a failed run is removed"
    );
}

/// A failed export writes to a temporary file and leaves an existing target
/// byte-for-byte intact (the old code passed -y and wrote over it in place).
#[test]
fn a_failed_run_does_not_destroy_an_existing_target() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("run-fail-keep");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, false);
    let mut project = build_project(&[video_asset(&src, 4.0, false)]);
    project.set_out_point(Some(3.0));
    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    let out = dir.join("existing.mp4");
    let sentinel = b"previous export that must survive a failed run";
    std::fs::write(&out, sentinel).expect("sentinel target");
    // Corrupt the source after planning so ffmpeg fails mid-run.
    std::fs::write(&src, b"not video").expect("corrupts the fixture");
    let cancelled = AtomicBool::new(false);
    let result = export(&plan, &ffmpeg, &out, &mut |_step| {}, &cancelled);
    assert!(result.is_err(), "the corrupted source fails the export");
    assert_eq!(
        std::fs::read(&out).expect("target still there"),
        sentinel,
        "the existing target must not be modified by a failed run"
    );
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".editroom-tmp-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary files left behind: {leftovers:?}"
    );
}

#[test]
fn an_hevc_source_stream_copies_with_the_hvc1_tag() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("run-hevc");
    let src = dir.join("hevc.mp4");
    let mut args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=30",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
        "-c:v",
        "libx265",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-t",
        "2",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(src.to_str().expect("utf8 path").to_string());
    common::run_ffmpeg(&ffmpeg, &args);

    let project = build_project(&[video_asset(&src, 2.0, true)]);
    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert_eq!(plan.strategy, Strategy::StreamCopy);
    assert!(
        plan.command
            .windows(2)
            .any(|w| w[0] == "-tag:v" && w[1] == "hvc1"),
        "command was: {:?}",
        plan.command
    );

    let out = dir.join("out.mp4");
    let cancelled = AtomicBool::new(false);
    export(&plan, &ffmpeg, &out, &mut |_step| {}, &cancelled).expect("copy succeeds");
    let summary = common::probe(&out, &ffmpeg);
    let video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video");
    assert_eq!(video.codec, "hevc");
    assert!(within_a_frame(summary.duration, 2.0));
}
