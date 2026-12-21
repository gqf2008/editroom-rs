//! `plan` against real timelines: strategy choice, command shape, and every
//! `Unsupported` reason. Runs ffprobe and `-encoders` through the machine's
//! ffmpeg; tests skip with a printed reason when none is installed.

mod common;

use std::path::{Path, PathBuf};

use editroom_export::{ExportError, ExportPlan, Strategy, plan};
use editroom_project::{Clip, MediaAsset, Project};

/// How many plan tests built assets so far; gives each a unique uuid string.
static ASSET_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A unique, valid uuid string without depending on the uuid crate here.
fn next_id() -> String {
    let n = ASSET_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    format!("AAAAAAA0-0000-4000-8000-{n:012}")
}

/// A video `MediaAsset` record pointing at a real file on disk.
fn video_asset(path: &Path, duration: f64, has_audio: bool) -> MediaAsset {
    serde_json::from_value(serde_json::json!({
        "id": next_id(),
        "path": path.to_string_lossy(),
        "name": path.file_name().and_then(|n| n.to_str()).unwrap_or("clip"),
        "kind": "video",
        "duration": duration,
        "width": 320,
        "height": 240,
        "fps": 30,
        "hasAudio": has_audio,
    }))
    .expect("asset json parses")
}

/// An audio-only `MediaAsset` record.
fn audio_asset(path: &Path, duration: f64) -> MediaAsset {
    serde_json::from_value(serde_json::json!({
        "id": next_id(),
        "path": path.to_string_lossy(),
        "name": path.file_name().and_then(|n| n.to_str()).unwrap_or("sound"),
        "kind": "audio",
        "duration": duration,
        "hasAudio": true,
    }))
    .expect("asset json parses")
}

/// Fresh 1920x1080@30 project with the fixture assets registered.
fn fresh_project(assets: &[MediaAsset]) -> Project {
    let mut project = Project::new(1920, 1080, 30.0);
    project.assets = assets.to_vec();
    project
}

/// V1's track id.
fn v1(project: &Project) -> editroom_project::TrackId {
    project.video_tracks[0].id
}

/// A1's track id.
fn a1(project: &Project) -> editroom_project::TrackId {
    project.audio_tracks[0].id
}

/// Appends every video asset to V1/A1 in order; returns the created clips.
fn append_all(project: &mut Project) -> Vec<editroom_project::ClipId> {
    let v1_id = v1(project);
    let a1_id = a1(project);
    let ids = project
        .assets
        .iter()
        .map(|asset| asset.id)
        .collect::<Vec<_>>();
    let mut created = Vec::new();
    for asset_id in ids {
        created.extend(
            project
                .append_asset(asset_id, v1_id, a1_id)
                .expect("append works"),
        );
    }
    created
}

/// A clip pushed straight onto the timeline (for shapes `append_asset`
/// cannot build: overlaps, text, solids).
fn push_clip(
    project: &mut Project,
    track: editroom_project::TrackId,
    kind: &str,
    start: f64,
    duration: f64,
) -> editroom_project::ClipId {
    let clip: Clip = serde_json::from_value(serde_json::json!({
        "id": next_id(),
        "trackID": track.to_string(),
        "kind": kind,
        "start": start,
        "duration": duration,
    }))
    .expect("clip json parses");
    let id = clip.id;
    project.clips.push(clip);
    id
}

/// The clip's `other` map gains a key (the fields the model does not keep).
fn set_other(
    project: &mut Project,
    id: editroom_project::ClipId,
    key: &str,
    value: serde_json::Value,
) {
    let clip = project
        .clips
        .iter_mut()
        .find(|clip| clip.id == id)
        .expect("clip exists");
    clip.other.insert(key.to_string(), value);
}

/// Asserts `plan` fails with `Unsupported` and a message carrying `needle`.
fn expect_unsupported(project: &Project, ffmpeg: &Path, needle: &str) {
    match plan(project, ffmpeg) {
        Err(ExportError::Unsupported(msg)) => {
            assert!(msg.contains(needle), "message was: {msg}");
        }
        other => panic!("expected Unsupported({needle}), got {other:?}"),
    }
}

fn count(command: &[String], arg: &str) -> usize {
    command.iter().filter(|a| *a == arg).count()
}

fn has_pair(command: &[String], a: &str, b: &str) -> bool {
    command.windows(2).any(|w| w[0] == a && w[1] == b)
}

fn filter_of(plan: &ExportPlan) -> String {
    let index = plan
        .command
        .iter()
        .position(|a| a == "-filter_complex")
        .expect("reencode plans carry a filter graph");
    plan.command[index + 1].clone()
}

#[test]
fn one_untrimmed_clip_stream_copies() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("plan-copy");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert_eq!(plan.strategy, Strategy::StreamCopy);
    assert!(!has_pair(&plan.command, "-filter_complex", ""));
    assert!(!plan.command.iter().any(|a| a == "-filter_complex"));
    assert!(has_pair(&plan.command, "-c", "copy"));
    assert!(has_pair(&plan.command, "-map", "0:v:0"));
    assert!(has_pair(&plan.command, "-map", "0:a:0?"));
    assert!(plan.notes.iter().any(|note| note.contains("stream copy")));
}

#[test]
fn a_head_or_tail_trim_reencodes() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("plan-trim");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    project.set_out_point(Some(3.0));

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert!(matches!(plan.strategy, Strategy::Reencode { .. }));
    assert_eq!(plan.range, (0.0, 3.0));
    assert_eq!(plan.total, 3.0);
    // The video input reads 3s from the source head; the linked audio twin,
    // trimmed to the same range, likewise.
    let filter = filter_of(&plan);
    assert!(filter.contains("atrim=0:3"), "filter was: {filter}");
}

#[test]
fn three_sequential_clips_concat_and_mix() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let _ = common::case_dir("plan-seq");
    let sources: Vec<PathBuf> = (0..3)
        .map(|i| {
            let dir = common::case_dir(&format!("plan-seq-{i}"));
            common::gen_video(&ffmpeg, &dir, 4.0, true)
        })
        .collect();
    let assets: Vec<MediaAsset> = sources
        .iter()
        .map(|src| video_asset(src, 4.0, true))
        .collect();
    let mut project = fresh_project(&assets);
    append_all(&mut project);

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    let Strategy::Reencode { video_encoder } = &plan.strategy else {
        panic!("expected a re-encode, got {:?}", plan.strategy);
    };
    assert!(
        video_encoder == "h264_videotoolbox" || video_encoder == "libopenh264",
        "unexpected encoder {video_encoder}"
    );
    // 3 video inputs + 3 linked-audio inputs.
    assert_eq!(count(&plan.command, "-i"), 6);
    let filter = filter_of(&plan);
    assert!(
        filter.contains("concat=n=3:v=1:a=0[vout]"),
        "filter was: {filter}"
    );
    assert!(
        filter.contains("amix=inputs=3:normalize=0:dropout_transition=0"),
        "filter was: {filter}"
    );
    assert!(filter.contains("fps=30"), "filter was: {filter}");
    assert!(
        filter.contains("scale=1920:1080:force_original_aspect_ratio=decrease"),
        "filter was: {filter}"
    );
    assert!(
        filter.contains("pad=1920:1080:(ow-iw)/2:(oh-ih)/2"),
        "filter was: {filter}"
    );
    assert!(
        filter.contains("trim=end_frame=120"),
        "filter was: {filter}"
    );
    assert!(has_pair(&plan.command, "-c:v", video_encoder));
    assert!(has_pair(&plan.command, "-c:a", "aac"));
    assert!(has_pair(&plan.command, "-b:a", "192k"));
    assert!(has_pair(&plan.command, "-map", "[vout]"));
    assert!(has_pair(&plan.command, "-map", "[aout]"));
    assert!(has_pair(&plan.command, "-movflags", "+faststart"));
}

#[test]
fn a_gap_becomes_a_black_input() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let sources: Vec<PathBuf> = (0..2)
        .map(|i| {
            let case = common::case_dir(&format!("plan-gap-{i}"));
            common::gen_video(&ffmpeg, &case, 4.0, true)
        })
        .collect();
    let mut project = fresh_project(&[
        video_asset(&sources[0], 4.0, true),
        video_asset(&sources[1], 4.0, true),
    ]);
    append_all(&mut project);
    // Drag the second pair (video and its linked twin) from 4..8 to 6..10,
    // leaving a 2s hole in the middle of the picture.
    let moved: Vec<editroom_project::ClipId> = project
        .clips
        .iter()
        .filter(|clip| clip.start == 4.0)
        .map(|clip| clip.id)
        .collect();
    assert_eq!(moved.len(), 2, "the second asset made two clips");
    for id in moved {
        let clip = project
            .clips
            .iter_mut()
            .find(|clip| clip.id == id)
            .expect("clip exists");
        clip.start = 6.0;
    }

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert_eq!(plan.total, 10.0);
    assert!(
        plan.command
            .iter()
            .any(|a| a == "color=c=black:s=1920x1080:r=30:d=2"),
        "command was: {:?}",
        plan.command
    );
    let filter = filter_of(&plan);
    // clip + 2s black gap + clip = three concat segments.
    assert!(filter.contains("concat=n=3"), "filter was: {filter}");
    assert!(filter.contains("adelay=6000|6000"), "filter was: {filter}");
}

#[test]
fn muted_audio_tracks_are_skipped() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("plan-muted");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    project.set_muted(a1(&project), true).expect("mute works");

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert!(
        !has_pair(&plan.command, "-c:a", "aac"),
        "command was: {:?}",
        plan.command
    );
    let filter_amixed = plan
        .command
        .iter()
        .position(|a| a == "-filter_complex")
        .map(|index| plan.command[index + 1].contains("amix"))
        .unwrap_or(false);
    assert!(!filter_amixed, "a muted track must not reach the mix");
    assert!(
        plan.notes.iter().any(|note| note.contains("muted")),
        "notes were: {:?}",
        plan.notes
    );
}

#[test]
fn a_solo_elsewhere_silences_the_rest() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("plan-solo");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    let a2 = project.audio_tracks[1].id;
    project.set_solo(a2, true).expect("solo works");

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    let audioless = !has_pair(&plan.command, "-c:a", "aac");
    assert!(
        audioless,
        "soloed-away track must not mix: {:?}",
        plan.command
    );
    assert!(plan.notes.iter().any(|note| note.contains("solo")));
}

#[test]
fn gain_and_fades_land_in_the_audio_filter() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("plan-gain");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    let created = append_all(&mut project);
    let audio_clip = created[1];
    project.set_clip_gain(audio_clip, 3.5).expect("gain works");
    project.audio_tracks[0].gain_db = -2.0;
    let clip = project
        .clips
        .iter_mut()
        .find(|clip| clip.id == audio_clip)
        .expect("clip");
    clip.fade_in = 0.5;
    clip.fade_out = 1.0;

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    let filter = filter_of(&plan);
    assert!(filter.contains("volume=1.5dB"), "filter was: {filter}");
    assert!(
        filter.contains("afade=t=in:st=0:d=0.5"),
        "filter was: {filter}"
    );
    assert!(
        filter.contains("afade=t=out:st=3:d=1"),
        "filter was: {filter}"
    );
    assert!(filter.contains("adelay=0|0"), "filter was: {filter}");
}

#[test]
fn an_independent_audio_clip_mixes_in() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("plan-indie");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let sound = common::gen_audio(&ffmpeg, &dir, 4.0);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true), audio_asset(&sound, 4.0)]);
    append_all(&mut project);
    // The independent clip is appended after the linked ones (4..8); slide
    // it to 2..6 so two audio clips genuinely overlap in the mix.
    let sound_clip = project
        .clips
        .iter()
        .find(|clip| clip.kind == editroom_project::ClipKind::Audio && clip.link_id.is_none())
        .map(|clip| clip.id)
        .expect("the audio-only asset made a clip");
    let clip = project
        .clips
        .iter_mut()
        .find(|clip| clip.id == sound_clip)
        .expect("clip");
    clip.start = 2.0;

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    let filter = filter_of(&plan);
    assert!(filter.contains("amix=inputs=2"), "filter was: {filter}");
    assert!(filter.contains("adelay=2000|2000"), "filter was: {filter}");
}

#[test]
fn unsupported_speed() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-speed");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    let id = project
        .clips
        .iter()
        .find(|c| c.kind == editroom_project::ClipKind::Video)
        .map(|c| c.id)
        .expect("video clip");
    let clip = project.clips.iter_mut().find(|c| c.id == id).expect("clip");
    clip.speed = 2.0;
    expect_unsupported(&project, &ffmpeg, "speed is 2");
}

#[test]
fn unsupported_speed_ramp() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-ramp");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    let created = append_all(&mut project);
    set_other(
        &mut project,
        created[0],
        "ramp",
        serde_json::json!({"speed": 2}),
    );
    expect_unsupported(&project, &ffmpeg, "speed ramp");
}

#[test]
fn unsupported_reversed() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-rev");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    let created = append_all(&mut project);
    set_other(
        &mut project,
        created[0],
        "reversed",
        serde_json::json!(true),
    );
    expect_unsupported(&project, &ffmpeg, "plays backwards");
}

#[test]
fn unsupported_reversed_from() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-revfrom");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    let created = append_all(&mut project);
    set_other(
        &mut project,
        created[0],
        "reversedFrom",
        serde_json::json!({"clip": "x"}),
    );
    expect_unsupported(&project, &ffmpeg, "plays backwards");
}

#[test]
fn unsupported_freeze_frame() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-freeze");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    let created = append_all(&mut project);
    set_other(&mut project, created[0], "freeze", serde_json::json!(true));
    expect_unsupported(&project, &ffmpeg, "freeze frame");
}

#[test]
fn unsupported_transition() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-trans");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    let created = append_all(&mut project);
    set_other(
        &mut project,
        created[0],
        "transitionIn",
        serde_json::json!({"kind": "crossDissolve"}),
    );
    expect_unsupported(&project, &ffmpeg, "transition");
}

#[test]
fn unsupported_text_solid_image() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-title");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    for (kind, needle) in [("text", "Text"), ("solid", "Solid"), ("image", "Image")] {
        let track = v1(&project);
        push_clip(&mut project, track, kind, 0.0, 2.0);
        expect_unsupported(&project, &ffmpeg, needle);
        project.clips.pop();
    }
}

#[test]
fn unsupported_hdr_project() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-hdr");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    project.hdr = Some(true);
    expect_unsupported(&project, &ffmpeg, "HDR");
}

#[test]
fn unsupported_overlapping_video() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-overlap");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    let track = v1(&project);
    let asset_id = project.assets[0].id;
    let id = push_clip(&mut project, track, "video", 2.0, 4.0);
    let clip = project
        .clips
        .iter_mut()
        .find(|clip| clip.id == id)
        .expect("clip");
    clip.asset_id = Some(asset_id);
    expect_unsupported(&project, &ffmpeg, "overlap");
}

#[test]
fn unsupported_missing_asset_file() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-missing");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    project.assets[0].path = "/nonexistent/editroom-export/nope.mp4".into();
    expect_unsupported(&project, &ffmpeg, "does not exist");
}

#[test]
fn unsupported_empty_range() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-us-empty");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let mut project = fresh_project(&[video_asset(&src, 4.0, true)]);
    append_all(&mut project);
    project.set_in_point(Some(5.0));
    project.set_out_point(Some(5.0));
    expect_unsupported(&project, &ffmpeg, "range is empty");
}

#[test]
fn unsupported_no_clips_at_all() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let project = fresh_project(&[]);
    expect_unsupported(&project, &ffmpeg, "nothing to export");
}

#[test]
fn in_out_range_carries_through() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-range");
    let src = common::gen_video(&ffmpeg, &dir, 8.0, true);
    let mut project = fresh_project(&[video_asset(&src, 8.0, true)]);
    append_all(&mut project);
    project.set_in_point(Some(1.0));
    project.set_out_point(Some(5.5));

    let plan = plan(&project, &ffmpeg).expect("plan succeeds");
    assert_eq!(plan.range, (1.0, 5.5));
    assert_eq!(plan.total, 4.5);
    // The video input reads the in-range slice of the source.
    let ss = plan
        .command
        .iter()
        .position(|a| a == "-ss")
        .map(|i| plan.command[i + 1].clone());
    assert_eq!(ss.as_deref(), Some("1"), "video -ss was: {ss:?}");
    let filter = filter_of(&plan);
    assert!(filter.contains("adelay=0|0"), "filter was: {filter}");
    assert!(filter.contains("atrim=0:4.5"), "filter was: {filter}");
}

#[test]
fn ffprobe_reads_generated_fixtures() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg");
        return;
    };
    let dir = common::case_dir("plan-probe");
    let src = common::gen_video(&ffmpeg, &dir, 4.0, true);
    let summary = common::probe(&src, &ffmpeg);
    assert!(
        summary.format.contains("mp4"),
        "format was {}",
        summary.format
    );
    assert!(
        (summary.duration - 4.0).abs() <= 1.0 / 30.0,
        "duration was {}",
        summary.duration
    );
    let video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video stream");
    assert_eq!(video.codec, "h264");
    assert_eq!(video.width, Some(320));
    assert_eq!(video.height, Some(240));
    assert_eq!(video.fps, Some(30.0));
    let audio = summary
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio stream");
    assert_eq!(audio.codec, "aac");
    assert_eq!(audio.sample_rate, Some(48000));
    assert_eq!(audio.channels, Some(1), "the sine source is mono");
}

/// A fake `ffmpeg` whose `-encoders` output lists exactly `names`; used to
/// drive the encoder-selection branches without a second real ffmpeg.
fn fake_ffmpeg(dir: &Path, names: &[&str]) -> PathBuf {
    std::fs::create_dir_all(dir).expect("fake bin dir creates");
    let path = dir.join("ffmpeg");
    // Real `-encoders` lines look like " V....D libx264  ...": the parser
    // reads the second whitespace field as the encoder name. The flag may
    // sit anywhere in the argv (the crate passes -hide_banner first), so
    // the fake scans every argument.
    let list: String = names
        .iter()
        .map(|name| format!(" V....D {name}\n"))
        .collect();
    let body = format!(
        "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = -encoders ]; then\n    cat <<'LIST'\n{list}LIST\n    exit 0\n  fi\ndone\nexit 1\n"
    );
    // Atomic temp + chmod + rename: an exec never sees the file open for
    // writing (ETXTBSY on virtiofs).
    {
        use std::io::Write as _;
        static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let temp = dir.join(format!(
            ".ffmpeg.tmp-{}-{}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        {
            let mut file = std::fs::File::create(&temp).expect("fake ffmpeg temp");
            file.write_all(body.as_bytes()).expect("fake ffmpeg writes");
        }
        let mut permissions = std::fs::metadata(&temp)
            .expect("fake ffmpeg metadata")
            .permissions();
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o755);
        }
        std::fs::set_permissions(&temp, permissions).expect("chmod");
        std::fs::rename(&temp, &path).expect("fake ffmpeg rename");
    }
    path
}

/// A trimmed timeline (so the copy path cannot win) planned against a
/// controlled encoder list.
fn trimmed_project(ffmpeg: &Path) -> (Project, PathBuf) {
    let dir = common::case_dir("plan-encoder-choice");
    let src = common::gen_video(ffmpeg, &dir, 4.0, false);
    let mut project = fresh_project(&[video_asset(&src, 4.0, false)]);
    append_all(&mut project);
    project.set_out_point(Some(3.0));
    (project, dir)
}

#[test]
fn without_videotoolbox_the_plan_falls_back_to_libopenh264() {
    let Some(real) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let (project, dir) = trimmed_project(&real);
    let fake_dir = dir.join("bin");
    let fake = fake_ffmpeg(&fake_dir, &["libopenh264", "aac"]);
    let plan = plan(&project, &fake).expect("plan succeeds");
    assert_eq!(
        plan.strategy,
        Strategy::Reencode {
            video_encoder: "libopenh264".into()
        }
    );
    assert!(has_pair(&plan.command, "-c:v", "libopenh264"));
    assert!(has_pair(&plan.command, "-b:v", "12442k"));
    assert!(has_pair(&plan.command, "-pix_fmt", "yuv420p"));
    assert!(
        !plan.command.iter().any(|a| a == "libx264"),
        "GPL libx264 must never be auto-selected: {:?}",
        plan.command
    );
}

#[test]
fn gpl_libx264_alone_is_not_an_acceptable_h264_fallback() {
    let Some(real) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let (project, dir) = trimmed_project(&real);
    let fake = fake_ffmpeg(&dir.join("bin-only-x264"), &["libx264", "aac"]);
    match plan(&project, &fake) {
        Err(ExportError::Unsupported(msg)) => {
            assert!(msg.contains("no H.264 encoder"), "message was: {msg}");
        }
        other => panic!("expected Unsupported without a BSD encoder, got {other:?}"),
    }
}

#[test]
fn with_no_usable_encoder_the_plan_refuses() {
    let Some(real) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let (project, dir) = trimmed_project(&real);
    let fake = fake_ffmpeg(&dir.join("bin-empty"), &["aac", "wavpack"]);
    expect_unsupported(&project, &fake, "no H.264 encoder");
}

#[test]
fn a_broken_ffmpeg_path_is_reported() {
    let nowhere = PathBuf::from("/nonexistent/editroom-export/ffmpeg");
    let project = fresh_project(&[]);
    match plan(&project, &nowhere) {
        Err(ExportError::FfmpegNotFound) => {}
        other => panic!("expected FfmpegNotFound, got {other:?}"),
    }
}

#[test]
fn muted_clip_is_skipped_by_the_audio_plan_and_typed_eq_has_no_legacy_fallback() {
    use editroom_export::{ExportOptions, audio_render_plan, write_wav_f32};
    use editroom_project::Equalizer;

    // A clip muted by Magic's clip-level SetMute (`other["muted"]`) is
    // skipped without even looking for its file.
    let asset = audio_asset(Path::new("/nonexistent/editroom-muted.wav"), 2.0);
    let mut project = fresh_project(std::slice::from_ref(&asset));
    let a1_track = a1(&project);
    let created = project
        .append_asset(asset.id, v1(&project), a1_track)
        .expect("audio clip");
    project
        .clips
        .iter_mut()
        .find(|clip| clip.id == created[0])
        .expect("clip")
        .other
        .insert("muted".to_string(), serde_json::Value::Bool(true));
    let (plan, notes) = audio_render_plan(&project, &ExportOptions::default(), None)
        .expect("muted plan needs no file");
    assert!(plan.is_none(), "the only clip is muted");
    assert!(
        notes.iter().any(|note| note.contains("muted")),
        "mute is noted: {notes:?}"
    );

    // Unmuting reaches the decoder's missing-file error.
    project
        .clips
        .iter_mut()
        .find(|clip| clip.id == created[0])
        .expect("clip")
        .other
        .remove("muted");
    let error = audio_render_plan(&project, &ExportOptions::default(), None)
        .expect_err("a missing file is an error once audible");
    assert!(error.to_string().contains("does not exist"), "{error}");

    // A typed equalizer switched off is authoritative: the legacy `other.eq`
    // object must not be picked up as a fallback.
    let wav = common::case_dir("eq-fallback").join("eq.wav");
    write_wav_f32(&wav, &vec![0.0_f32; 4800 * 2], 48_000, 2).expect("wav");
    let live = audio_asset(&wav, 0.1);
    let mut project = fresh_project(std::slice::from_ref(&live));
    let a1_track = a1(&project);
    let clips = project
        .append_asset(live.id, v1(&project), a1_track)
        .expect("audio clip");
    let clip = project
        .clips
        .iter_mut()
        .find(|clip| clip.id == clips[0])
        .expect("clip");
    clip.eq = Some(Equalizer {
        on: false,
        cut_rumble: false,
        bass: 6.0,
        mid: 0.0,
        treble: 0.0,
        other: Default::default(),
    });
    clip.other.insert(
        "eq".to_string(),
        serde_json::json!({"on": true, "cutRumble": false, "bass": 5.0, "mid": 0.0, "treble": 0.0}),
    );
    let (plan, notes) = audio_render_plan(&project, &ExportOptions::default(), None).expect("plan");
    let clip_plan = &plan.expect("audible clip").tracks[0].clips[0];
    assert!(
        clip_plan.eq.is_none(),
        "legacy other.eq must not override a typed (off) equalizer"
    );
    assert!(
        !notes.iter().any(|n| n.contains("equalizers applied")),
        "{notes:?}"
    );
    let _ = std::fs::remove_file(&wav);
}
