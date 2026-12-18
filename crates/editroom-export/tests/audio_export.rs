//! Audio / reframe export tests for `plan_with`: DSP audio mixing through
//! `editroom-audio`, EBU R128 loudness normalisation (verified against
//! ffmpeg's `ebur128` filter), vertical/square reframing, container paths
//! (mp4/MOV/MKV/WebM), mute/solo/ducking end to end, and cleanup of the
//! interim WAV. Tests skip with a printed reason when ffmpeg is missing.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use editroom_export::{Container, ExportOptions, Reframe, Shape, Strategy, export, plan_with};
use editroom_project::{ClipKind, MediaAsset, Project};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_id() -> String {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst) + 1;
    format!("DDDDDDD0-0000-4000-8000-{n:012}")
}

fn video_asset(path: &Path, duration: f64, width: u32, height: u32, has_audio: bool) -> MediaAsset {
    serde_json::from_value(serde_json::json!({
        "id": next_id(),
        "path": path.to_string_lossy(),
        "name": "fixture-video",
        "kind": "video",
        "duration": duration,
        "width": width,
        "height": height,
        "fps": 30,
        "hasAudio": has_audio,
    }))
    .expect("video asset json parses")
}

fn audio_asset(path: &Path, duration: f64) -> MediaAsset {
    serde_json::from_value(serde_json::json!({
        "id": next_id(),
        "path": path.to_string_lossy(),
        "name": "fixture-audio",
        "kind": "audio",
        "duration": duration,
        "hasAudio": true,
    }))
    .expect("audio asset json parses")
}

/// A 320x240 project with the fixture's video on V1 + its sound on A1 and
/// the audio fixture on A2 (both starting at 0).
fn project_with_two_audio_tracks(video: &Path, audio: &Path, seconds: f64) -> Project {
    let mut project = Project::new(320, 240, 30.0);
    let video = video_asset(video, seconds, 320, 240, true);
    let audio = audio_asset(audio, seconds);
    let video_id = video.id;
    let audio_id = audio.id;
    project.assets = vec![video, audio];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    let a2 = project.audio_tracks[1].id;
    project
        .append_asset(video_id, v1, a1)
        .expect("append video");
    project
        .append_asset(audio_id, v1, a2)
        .expect("append audio");
    project
}

/// ffmpeg's `ebur128=peak=true` summary of a file: (integrated LUFS, true
/// peak dBFS).
fn ebur128(ffmpeg: &Path, file: &Path) -> (f64, f64) {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(file)
        .args(["-filter_complex", "ebur128=peak=true", "-f", "null", "-"])
        .output()
        .expect("ffmpeg runs for ebur128");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut integrated = None;
    let mut true_peak = None;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("I:")
            && let Some(value) = rest.split_whitespace().next().and_then(|v| v.parse().ok())
        {
            integrated = Some(value);
        }
        if let Some(rest) = trimmed.strip_prefix("Peak:")
            && let Some(value) = rest.split_whitespace().next().and_then(|v| v.parse().ok())
        {
            true_peak = Some(value);
        }
    }
    (
        integrated.unwrap_or_else(|| panic!("no integrated loudness in ebur128 output:\n{stderr}")),
        true_peak.unwrap_or_else(|| panic!("no true peak in ebur128 output:\n{stderr}")),
    )
}

fn run_export(
    ffmpeg: &Path,
    plan: &editroom_export::ExportPlan,
    out: &Path,
) -> editroom_export::ExportReport {
    let cancelled = AtomicBool::new(false);
    export(plan, ffmpeg, out, &mut |_| {}, &cancelled).expect("export succeeds")
}

fn no_side_temps(dir: &Path) {
    let leftovers: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read dir")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".editroom-side-"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "interim audio WAVs left behind: {leftovers:?}"
    );
}

#[test]
fn loudness_target_and_vertical_reframe_export_hits_minus_14_lufs() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-loud-vertical");
    let src_video = common::gen_video(&ffmpeg, &dir, 3.0, true);
    let src_audio = common::gen_audio(&ffmpeg, &dir, 3.0);
    let mut project = project_with_two_audio_tracks(&src_video, &src_audio, 3.0);
    // A2 at −6 dB with a 0.5 s ease-in fade; its clip JSON carries the curve.
    project.audio_tracks[1].gain_db = -6.0;
    let a2 = project.audio_tracks[1].id;
    let clip = project
        .clips
        .iter_mut()
        .find(|c| c.kind == ClipKind::Audio && c.track_id == a2)
        .expect("A2 clip");
    clip.fade_in = 0.5;
    clip.other
        .insert("fadeInCurve".into(), serde_json::json!("easeIn"));

    let options = ExportOptions {
        loudness_lufs: Some(-14.0),
        reframe: Reframe {
            shape: Shape::Vertical,
            height: Some(240),
            ..Reframe::default()
        },
        ..ExportOptions::default()
    };
    let plan = plan_with(&project, &ffmpeg, &options).expect("plan_with succeeds");
    assert!(matches!(plan.strategy, Strategy::Reencode { .. }));
    let audio = plan
        .audio
        .as_ref()
        .expect("plan carries the DSP audio render");
    assert_eq!(audio.target_lufs, Some(-14.0));
    assert_eq!(audio.true_peak_db, -1.5);
    assert_eq!(audio.tracks.len(), 2);
    assert_eq!(audio.tracks[1].gain_db, -6.0);
    let a2_clip = audio.tracks[1].clips.first().expect("A2 clip planned");
    assert_eq!(a2_clip.fade_in, 0.5);
    assert_eq!(a2_clip.fade_in_curve, editroom_audio::FadeCurve::EaseIn);
    assert!(plan.notes.iter().any(|n| n.contains("loudness target -14")));
    assert!(plan.notes.iter().any(|n| n.contains("reframe")));
    // 320x240 sequence → 9:16 output 240x426; canvas 568x426, crop at x=164.
    let graph = plan
        .command
        .iter()
        .find(|a| a.contains("crop=240:426"))
        .expect("reframe crop in the filter graph");
    assert!(graph.contains("scale=568:426"), "{graph}");
    assert!(graph.contains("crop=240:426:164:0"), "{graph}");

    let out = dir.join("loud-vertical.mp4");
    let report = run_export(&ffmpeg, &plan, &out);
    assert!(out.exists());
    let summary = report.output.as_ref().expect("probe summary");
    let video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video");
    assert_eq!(
        (video.width, video.height),
        (Some(240), Some(426)),
        "vertical 9:16"
    );
    assert_eq!(video.codec, "h264");
    let audio_out = summary
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio");
    assert_eq!(audio_out.codec, "aac");
    assert_eq!(audio_out.sample_rate, Some(48_000));
    assert_eq!(audio_out.channels, Some(2));
    assert!(
        (summary.duration - 3.0).abs() < 0.1,
        "duration {}",
        summary.duration
    );

    // The report carries the DSP measurements: the mix measured after
    // normalising sits within 0.2 LU of the target.
    let audio_report = report.audio.as_ref().expect("audio report");
    let after = audio_report.after.as_ref().expect("measured after");
    assert!(
        (after.lufs - (-14.0)).abs() <= 0.2,
        "DSP measured {} LUFS after normalisation",
        after.lufs
    );
    assert!(
        after.true_peak_db <= -1.0 + 0.2,
        "DSP true peak {} dBTP",
        after.true_peak_db
    );
    // ffmpeg's own EBU R128 filter on the encoded mp4 agrees within ±1 LU.
    let (integrated, peak) = ebur128(&ffmpeg, &out);
    assert!(
        (integrated - (-14.0)).abs() <= 1.0,
        "ffmpeg ebur128 integrated {integrated} LUFS (target −14)"
    );
    assert!(
        peak <= -0.5,
        "ffmpeg ebur128 true peak {peak} dBFS should stay under −0.5"
    );
    no_side_temps(&dir);
}

#[test]
fn square_and_left_anchored_reframe_crops_are_planned() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-reframe-plan");
    let src_video = common::gen_video(&ffmpeg, &dir, 1.0, false);
    let mut project = Project::new(320, 240, 30.0);
    let asset = video_asset(&src_video, 1.0, 320, 240, false);
    let asset_id = asset.id;
    project.assets = vec![asset];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    project.append_asset(asset_id, v1, a1).expect("append");

    // Square from a 4:3 sequence: 240x240 from the 320x240 canvas at (40, 0).
    let square = ExportOptions {
        reframe: Reframe {
            shape: Shape::Square,
            ..Reframe::default()
        },
        ..ExportOptions::default()
    };
    let plan = plan_with(&project, &ffmpeg, &square).expect("plan square");
    assert!(
        plan.command
            .iter()
            .any(|a| a.contains("scale=320:240") && a.contains("crop=240:240:40:0")),
        "{:?}",
        plan.command
    );
    // Vertical 9:16 anchored to the left edge: canvas 568x426, x offset 0.
    let left = ExportOptions {
        reframe: Reframe {
            shape: Shape::Vertical,
            height: Some(240),
            center_x: 0.0,
            center_y: 0.5,
        },
        ..ExportOptions::default()
    };
    let plan = plan_with(&project, &ffmpeg, &left).expect("plan left");
    assert!(
        plan.command.iter().any(|a| a.contains("crop=240:426:0:0")),
        "{:?}",
        plan.command
    );
    // Custom aspect 2:1 at height 200: render 400x200, square-ish crop from
    // the 4:3 canvas (pa 1.333 > oa 2? no: 1.333 < 2 → canvas 400x300).
    let custom = ExportOptions {
        reframe: Reframe {
            shape: Shape::Custom {
                width: 2,
                height: 1,
            },
            height: Some(200),
            ..Reframe::default()
        },
        ..ExportOptions::default()
    };
    let plan = plan_with(&project, &ffmpeg, &custom).expect("plan custom");
    assert!(
        plan.command.iter().any(|a| a.contains("crop=400:200:0:50")),
        "{:?}",
        plan.command
    );
}

#[test]
fn audio_mix_plan_carries_eq_duck_curves_and_speed() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-plan-features");
    let src_video = common::gen_video(&ffmpeg, &dir, 2.0, true);
    let src_audio = common::gen_audio(&ffmpeg, &dir, 2.0);
    let mut project = project_with_two_audio_tracks(&src_video, &src_audio, 2.0);
    let a1 = project.audio_tracks[0].id;
    let a2 = project.audio_tracks[1].id;
    project.audio_tracks[0].gain_db = 1.5;
    project.audio_tracks[1].gain_db = -6.0;
    project.audio_tracks[1].duck_under = Some(a1);
    project.audio_tracks[1].duck_db = -15.0;
    // A1 clip: gain, fades with curves, EQ JSON like the original.
    let a1_clip = project
        .clips
        .iter_mut()
        .find(|c| c.kind == ClipKind::Audio && c.track_id == a1)
        .expect("A1 clip");
    a1_clip.gain_db = -3.0;
    a1_clip.fade_in = 0.2;
    a1_clip.fade_out = 0.3;
    a1_clip
        .other
        .insert("fadeInCurve".into(), serde_json::json!("easeIn"));
    a1_clip
        .other
        .insert("fadeOutCurve".into(), serde_json::json!("smooth"));
    a1_clip.other.insert(
        "eq".into(),
        serde_json::json!({"on": true, "cutRumble": true, "bass": 3.0, "mid": -2.0, "treble": 4.0}),
    );
    // A2 clip: speed 2.0 over a 2 s timeline span (4 s source would run out;
    // the decoder pads silence past the media end).
    let a2_clip = project
        .clips
        .iter_mut()
        .find(|c| c.kind == ClipKind::Audio && c.track_id == a2)
        .expect("A2 clip");
    a2_clip.speed = 2.0;
    a2_clip.other.insert(
        "voiceIsolation".into(),
        serde_json::json!({"on": true, "amount": 60.0}),
    );

    let plan = plan_with(&project, &ffmpeg, &ExportOptions::default()).expect("plan");
    let audio = plan.audio.as_ref().expect("audio plan");
    assert_eq!(audio.tracks.len(), 2);
    assert_eq!(audio.tracks[0].gain_db, 1.5);
    assert_eq!(audio.tracks[1].gain_db, -6.0);
    assert_eq!(audio.tracks[1].duck_under, Some(0));
    assert_eq!(audio.tracks[1].duck_db, -15.0);
    let planned_a1 = &audio.tracks[0].clips[0];
    assert_eq!(planned_a1.gain_db, -3.0);
    assert_eq!(planned_a1.fade_in, 0.2);
    assert_eq!(planned_a1.fade_out, 0.3);
    assert_eq!(planned_a1.fade_in_curve, editroom_audio::FadeCurve::EaseIn);
    assert_eq!(planned_a1.fade_out_curve, editroom_audio::FadeCurve::Smooth);
    let eq = planned_a1.eq.expect("EQ parsed");
    assert!(eq.on && eq.cut_rumble);
    assert_eq!((eq.bass, eq.mid, eq.treble), (3.0, -2.0, 4.0));
    assert!(audio.force_limit, "an equalizer engages the limiter");
    let planned_a2 = &audio.tracks[1].clips[0];
    assert_eq!(planned_a2.speed, 2.0);
    assert_eq!(planned_a2.voice_isolation, Some(60.0));
    assert!(plan.notes.iter().any(|n| n.contains("duck-under")));
    assert!(plan.notes.iter().any(|n| n.contains("speed != 1")));
    assert!(
        plan.notes
            .iter()
            .any(|n| n.contains("voice isolation substitute"))
    );
    assert!(plan.notes.iter().any(|n| n.contains("equalizer")));
    // Include-audio off: no audio plan, no audio stream mapped.
    let silent = ExportOptions {
        include_audio: false,
        ..ExportOptions::default()
    };
    let plan = plan_with(&project, &ffmpeg, &silent).expect("plan silent");
    assert!(plan.audio.is_none());
    assert!(!plan.command.iter().any(|a| a == "-c:a"));
    assert!(plan.notes.iter().any(|n| n.contains("excluded")));

    // True-peak ceiling must be finite and <= 0 dBTP.
    for bad in [0.5_f64, f64::NAN, f64::INFINITY, 1.0e9] {
        let options = ExportOptions {
            true_peak_db: Some(bad),
            ..ExportOptions::default()
        };
        match plan_with(&project, &ffmpeg, &options) {
            Err(editroom_export::ExportError::Unsupported(message)) => {
                assert!(message.contains("true-peak"), "{message}");
            }
            other => panic!("ceiling {bad}: expected Unsupported, got {other:?}"),
        }
    }

    // A muted track's clips are skipped (not decoded) and its effects do
    // not count toward the plan's notes or the limiter decision.
    let mut muted = project_with_two_audio_tracks(&src_video, &src_audio, 2.0);
    let muted_track = muted.audio_tracks[0].id;
    muted.audio_tracks[0].muted = true;
    let muted_clip = muted
        .clips
        .iter_mut()
        .find(|c| c.kind == ClipKind::Audio && c.track_id == muted_track)
        .expect("A1 clip");
    muted_clip.other.insert(
        "eq".into(),
        serde_json::json!({"on": true, "cutRumble": true, "bass": 3.0}),
    );
    muted_clip.other.insert(
        "voiceIsolation".into(),
        serde_json::json!({"on": true, "amount": 80.0}),
    );
    let plan = plan_with(&muted, &ffmpeg, &ExportOptions::default()).expect("plan muted");
    let audio = plan.audio.as_ref().expect("A2 still audible");
    assert!(
        audio.tracks[0].clips.is_empty(),
        "muted track not in the plan"
    );
    assert_eq!(audio.tracks[1].clips.len(), 1, "audible A2 is planned");
    assert!(!audio.force_limit, "only the muted clip had an EQ");
    assert!(
        plan.notes
            .iter()
            .any(|n| n.contains("muted") && n.contains("skipped")),
        "{:?}",
        plan.notes
    );
    assert!(
        !plan
            .notes
            .iter()
            .any(|n| n.contains("voice isolation substitute"))
    );
    assert!(!plan.notes.iter().any(|n| n.contains("equalizer")));
}

#[test]
fn mute_solo_and_duck_change_the_exported_loudness() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-mute-duck");
    let src_video = common::gen_video(&ffmpeg, &dir, 2.0, true);
    let src_audio = common::gen_audio(&ffmpeg, &dir, 2.0);

    // Baseline: both tracks audible, no ducking.
    let project = project_with_two_audio_tracks(&src_video, &src_audio, 2.0);
    let plan = plan_with(&project, &ffmpeg, &ExportOptions::default()).expect("plan base");
    let report = run_export(&ffmpeg, &plan, &dir.join("both.mp4"));
    let both = report.audio.as_ref().unwrap().before.as_ref().unwrap().lufs;

    // A2 muted: only A1's sound remains → about 3 LU quieter (two equal
    // sines sum to twice the power).
    let mut muted = project_with_two_audio_tracks(&src_video, &src_audio, 2.0);
    muted.audio_tracks[1].muted = true;
    let plan = plan_with(&muted, &ffmpeg, &ExportOptions::default()).expect("plan muted");
    let report = run_export(&ffmpeg, &plan, &dir.join("muted.mp4"));
    let one = report.audio.as_ref().unwrap().before.as_ref().unwrap().lufs;
    let delta = one - both;
    assert!(
        (-3.6..=-2.4).contains(&delta),
        "muting A2 changed loudness by {delta} LU (both {both}, one {one})"
    );

    // A2 soloed: A1 silenced → same single-track level as muting A2.
    let mut soloed = project_with_two_audio_tracks(&src_video, &src_audio, 2.0);
    soloed.audio_tracks[1].solo = true;
    let plan = plan_with(&soloed, &ffmpeg, &ExportOptions::default()).expect("plan solo");
    let report = run_export(&ffmpeg, &plan, &dir.join("solo.mp4"));
    let solo = report.audio.as_ref().unwrap().before.as_ref().unwrap().lufs;
    assert!(
        (solo - one).abs() < 0.2,
        "soloing A2 gives the same level as muting A2 ({solo} vs {one})"
    );

    // A2 ducked −12 dB under A1: with A1 continuously audible, A2 sits
    // 12 dB down for the whole clip → the sum is ~2.6 LU quieter than the
    // un-ducked two-track mix.
    let mut ducked = project_with_two_audio_tracks(&src_video, &src_audio, 2.0);
    let a1 = ducked.audio_tracks[0].id;
    ducked.audio_tracks[1].duck_under = Some(a1);
    ducked.audio_tracks[1].duck_db = -12.0;
    let plan = plan_with(&ducked, &ffmpeg, &ExportOptions::default()).expect("plan duck");
    let report = run_export(&ffmpeg, &plan, &dir.join("ducked.mp4"));
    let ducked_lufs = report.audio.as_ref().unwrap().before.as_ref().unwrap().lufs;
    let duck_delta = ducked_lufs - both;
    assert!(
        (-3.4..=-2.0).contains(&duck_delta),
        "ducking A2 by −12 dB changed loudness by {duck_delta} LU (both {both}, ducked {ducked_lufs})"
    );
    let output = Command::new(&ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(dir.join("ducked.mp4"))
        .args(["-af", "volumedetect", "-f", "null", "-"])
        .output()
        .expect("volumedetect runs");
    assert!(output.status.success());
    no_side_temps(&dir);
}

#[test]
fn mov_mkv_and_webm_containers_export_with_the_right_codecs() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-containers");
    let src_video = common::gen_video(&ffmpeg, &dir, 1.5, true);

    let cases = [
        (Container::Mov, "mov", "mov", "h264", "aac"),
        (Container::Mkv, "mkv", "matroska", "h264", "aac"),
        (Container::Webm, "webm", "webm", "vp9", "opus"),
    ];
    for (container, ext, format_needle, video_codec, audio_codec) in cases {
        let mut project = Project::new(320, 240, 30.0);
        let asset = video_asset(&src_video, 1.5, 320, 240, true);
        let asset_id = asset.id;
        project.assets = vec![asset];
        let v1 = project.video_tracks[0].id;
        let a1 = project.audio_tracks[0].id;
        project.append_asset(asset_id, v1, a1).expect("append");
        let options = ExportOptions {
            container,
            ..ExportOptions::default()
        };
        let plan = plan_with(&project, &ffmpeg, &options)
            .unwrap_or_else(|e| panic!("plan for {ext} failed: {e}"));
        assert!(plan.audio.is_some(), "{ext} carries the DSP audio");
        let out = dir.join(format!("out-{ext}.{ext}"));
        let cancelled = AtomicBool::new(false);
        match export(&plan, &ffmpeg, &out, &mut |_| {}, &cancelled) {
            Ok(report) => {
                assert!(out.exists(), "{ext} output exists");
                assert!(report.output.is_some(), "{ext} report carries a probe");
                let summary = common::probe(&out, &ffmpeg);
                assert!(
                    summary.format.contains(format_needle),
                    "{ext} format was {}",
                    summary.format
                );
                let video = summary
                    .streams
                    .iter()
                    .find(|s| s.kind == "video")
                    .expect("video");
                let audio = summary
                    .streams
                    .iter()
                    .find(|s| s.kind == "audio")
                    .expect("audio");
                assert_eq!(video.codec, video_codec, "{ext} video codec");
                assert_eq!(audio.codec, audio_codec, "{ext} audio codec");
                assert_eq!(video.width, Some(320));
                assert_eq!(video.height, Some(240));
                assert!(
                    (summary.duration - 1.5).abs() < 0.12,
                    "{ext} duration {}",
                    summary.duration
                );
            }
            Err(error) => {
                let text = error.to_string();
                if text.contains("can encode neither") || text.contains("has no Opus") {
                    eprintln!("skipping {ext}: this ffmpeg lacks its encoders: {text}");
                } else {
                    panic!("{ext} export failed: {error}");
                }
            }
        }
    }
    no_side_temps(&dir);
}

/// A silent 48 kHz stereo AAC fixture of `seconds`.
fn gen_silence(ffmpeg: &Path, dir: &Path, seconds: f64) -> PathBuf {
    let path = dir.join("silence.m4a");
    let args: Vec<String> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=48000:cl=stereo",
        "-c:a",
        "aac",
        "-b:a",
        "96k",
        "-t",
        &seconds.to_string(),
        path.to_str().expect("utf8 path"),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    common::run_ffmpeg(ffmpeg, &args);
    path
}

#[test]
fn loudness_target_on_a_silent_mix_continues_unnormalised() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-silent-target");
    let src_video = common::gen_video(&ffmpeg, &dir, 1.0, false);
    let silent = gen_silence(&ffmpeg, &dir, 1.0);
    let mut project = Project::new(320, 240, 30.0);
    let video = video_asset(&src_video, 1.0, 320, 240, false);
    let audio = audio_asset(&silent, 1.0);
    let (video_id, audio_id) = (video.id, audio.id);
    project.assets = vec![video, audio];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    project
        .append_asset(video_id, v1, a1)
        .expect("append video");
    project
        .append_asset(audio_id, v1, a1)
        .expect("append audio");

    let options = ExportOptions {
        loudness_lufs: Some(-14.0),
        ..ExportOptions::default()
    };
    let plan = plan_with(&project, &ffmpeg, &options).expect("plan");
    assert!(plan.audio.is_some());
    let out = dir.join("silent-target.mp4");
    let report = run_export(&ffmpeg, &plan, &out);
    assert!(out.exists(), "export continues even when unmeasurable");
    let audio_report = report.audio.as_ref().expect("audio report");
    assert!(!audio_report.normalized, "silent mix cannot be normalised");
    assert_eq!(audio_report.gain_db, 0.0);
    assert!(audio_report.after.is_none());
    no_side_temps(&dir);
}

#[test]
fn failure_and_cancel_leave_no_side_wav_or_output() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-cleanup");
    let src_video = common::gen_video(&ffmpeg, &dir, 2.0, false);
    let src_audio = common::gen_audio(&ffmpeg, &dir, 2.0);
    let src_audio2 = common::gen_audio(&ffmpeg, &common::case_dir("audio-cleanup-2"), 2.0);
    // Video-only V1 plus two audio-only clips on A1/A2, so corrupting the
    // video later fails inside ffmpeg after the audio WAV was rendered.
    let mut project = Project::new(320, 240, 30.0);
    let video = video_asset(&src_video, 2.0, 320, 240, false);
    let audio = audio_asset(&src_audio, 2.0);
    let audio2 = audio_asset(&src_audio2, 2.0);
    let (video_id, audio_id, audio2_id) = (video.id, audio.id, audio2.id);
    project.assets = vec![video, audio, audio2];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    let a2 = project.audio_tracks[1].id;
    project
        .append_asset(video_id, v1, a1)
        .expect("append video");
    project
        .append_asset(audio_id, v1, a1)
        .expect("append audio");
    project
        .append_asset(audio2_id, v1, a2)
        .expect("append audio2");
    let options = ExportOptions {
        loudness_lufs: Some(-14.0),
        ..ExportOptions::default()
    };
    let plan = plan_with(&project, &ffmpeg, &options).expect("plan");
    assert!(plan.audio.is_some(), "audio is rendered before ffmpeg runs");
    // Corrupt the video after planning: the audio mix is rendered and its
    // interim WAV written, then ffmpeg fails; no temp file may remain.
    std::fs::write(&src_video, b"not a video").expect("corrupts the fixture");
    let out = dir.join("failed.mp4");
    let cancelled = AtomicBool::new(false);
    match export(&plan, &ffmpeg, &out, &mut |_| {}, &cancelled) {
        Err(editroom_export::ExportError::Ffmpeg { .. }) => {}
        other => panic!("expected an ffmpeg failure, got {other:?}"),
    }
    assert!(!out.exists());
    no_side_temps(&dir);

    // Pre-cancelled export: returns Cancelled and leaves nothing behind.
    let cancelled = AtomicBool::new(true);
    let out2 = dir.join("cancelled.mp4");
    match export(&plan, &ffmpeg, &out2, &mut |_| {}, &cancelled) {
        Err(editroom_export::ExportError::Cancelled) => {}
        other => panic!("expected Cancelled, got {other:?}"),
    }
    assert!(!out2.exists());
    no_side_temps(&dir);
}

#[test]
fn pure_audio_timeline_exports_as_black_video_plus_audio() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-only-timeline");
    let sound = common::gen_audio(&ffmpeg, &dir, 1.0);
    let mut project = Project::new(320, 240, 30.0);
    let audio = audio_asset(&sound, 1.0);
    let audio_id = audio.id;
    project.assets = vec![audio];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    project
        .append_asset(audio_id, v1, a1)
        .expect("append audio");
    assert!(
        project.clips.iter().all(|c| c.kind == ClipKind::Audio),
        "audio-only timeline"
    );
    let plan = plan_with(&project, &ffmpeg, &ExportOptions::default()).expect("plan");
    assert!(plan.audio.is_some());
    assert!(
        plan.notes
            .iter()
            .any(|n| n.contains("black") && n.contains("pure-audio")),
        "{:?}",
        plan.notes
    );
    assert!(plan.command.iter().any(|a| a.contains("color=c=black")));
    let out = dir.join("audio-only.mp4");
    let report = run_export(&ffmpeg, &plan, &out);
    let summary = report.output.as_ref().expect("probe");
    let video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("black video stream");
    let audio_out = summary
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio stream");
    assert_eq!((video.width, video.height), (Some(320), Some(240)));
    assert_eq!(audio_out.codec, "aac");
    assert!(
        (summary.duration - 1.0).abs() < 0.12,
        "duration {}",
        summary.duration
    );
}

#[test]
fn video_frames_use_global_rounding_and_clip_relative_fades() {
    let Some(ffmpeg) = common::ffmpeg_or_skip() else {
        eprintln!("skipping: no ffmpeg on this machine");
        return;
    };
    let dir = common::case_dir("audio-frame-grid");
    let src_video = common::gen_video(&ffmpeg, &dir, 4.0, false);
    let mut project = Project::new(320, 240, 30.0);
    let asset = video_asset(&src_video, 4.0, 320, 240, false);
    let asset_id = asset.id;
    project.assets = vec![asset];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    project.append_asset(asset_id, v1, a1).expect("append");
    let template = project.clips[0].clone();
    project.clips.clear();
    // Three clips of 0.55 s at 30 fps: per-clip rounding would give
    // round(16.5)=17 frames each (51 total); global boundaries 0, 17, 33,
    // 50 give 17 + 16 + 17 = 50 frames (the timeline's 1.65 s = 49.5 → 50).
    for (i, start) in [0.0_f64, 0.55, 1.10].into_iter().enumerate() {
        let mut clip = template.clone();
        clip.id = format!("DDDDDDD0-0000-4000-8000-0000000009{i:02}")
            .parse()
            .expect("clip id");
        clip.other.insert("color".into(), serde_json::json!({}));
        clip.other.insert("text".into(), serde_json::json!({}));
        clip.start = start;
        clip.duration = 0.55;
        clip.source_start = 0.0;
        clip.fade_in = if i == 0 { 0.5 } else { 0.0 };
        clip.fade_out = if i == 0 { 0.25 } else { 0.0 };
        if i == 1 {
            clip.fade_in = 0.2;
        }
        project.clips.push(clip);
    }
    let plan = plan_with(&project, &ffmpeg, &ExportOptions::default()).expect("plan");
    let filter = plan
        .command
        .iter()
        .find(|a| a.contains("concat="))
        .expect("filter graph")
        .clone();
    let trims: Vec<&str> = filter
        .match_indices("trim=end_frame=")
        .map(|(i, _)| &filter[i..(i + 18).min(filter.len())])
        .collect();
    assert_eq!(trims.len(), 3, "{filter}");
    assert!(trims[0].starts_with("trim=end_frame=17"), "{trims:?}");
    assert!(trims[1].starts_with("trim=end_frame=16"), "{trims:?}");
    assert!(trims[2].starts_with("trim=end_frame=17"), "{trims:?}");
    // Clip 0: fades anchored on clip.start=0 / clip.end=0.55.
    assert!(
        filter.contains("setpts=PTS+0/TB,fade=t=in:st=0:d=0.5,fade=t=out:st=0.3:d=0.25"),
        "{filter}"
    );
    // Clip 1 (starts 0.55): fade-in anchored at its own clip.start.
    assert!(
        filter.contains("setpts=PTS+0.55/TB,fade=t=in:st=0.55:d=0.2"),
        "{filter}"
    );
}
