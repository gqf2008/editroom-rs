//! Composed preview and composed export integration: preview pixels follow
//! grades / transitions / text / freeze / speed through the Editor, and the
//! composed export writes a reframed, loudness-normalised file whose frames
//! match the preview.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{case_dir, fixtures};
use editroom_editor::{
    ComposedExportOptions, Editor, ExportShape, PreviewFrame, TimelineTarget, TrackSwitch,
};
use editroom_export::{Container, ExportOptions as MixExportOptions, Reframe, Shape};
use editroom_project::{
    Clip, ClipKind, ColorGrade, Equalizer, ExportSettings, MediaAsset, MediaKind, Project,
    TextStyle, Track, TrackKind, Transition, TransitionKind,
};
use editroom_render::{Frame, reframe_centered};

const LIMIT: Duration = Duration::from_secs(240);

fn require_fixtures() -> &'static common::Fixtures {
    match fixtures() {
        Some(f) => f,
        None => panic!("ffmpeg fixtures are required for the integration tests"),
    }
}

/// Writes a deterministic 17³ `.cube` look (warm: red up, blue down).
fn write_lut(dir: &Path) -> PathBuf {
    let path = dir.join("warm.cube");
    let mut text = String::from("TITLE \"warm\"\nLUT_3D_SIZE 17\n");
    let n = 17;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let rf = r as f64 / (n - 1) as f64;
                let gf = g as f64 / (n - 1) as f64;
                let bf = b as f64 / (n - 1) as f64;
                let warm_r = (rf * 1.08 + 0.03).min(1.0);
                let warm_b = (bf * 0.84).max(0.0);
                text.push_str(&format!("{warm_r:.5} {gf:.5} {warm_b:.5}\n"));
            }
        }
    }
    std::fs::write(&path, text).expect("write lut");
    path
}

fn ffmpeg() -> PathBuf {
    editroom_export::locate_ffmpeg().expect("ffmpeg")
}

/// A 30 fps, 320×180 ProRes 4444 overlay with 50 % red.
fn gen_overlay(dir: &Path) -> PathBuf {
    let path = dir.join("overlay.mov");
    let status = Command::new(ffmpeg())
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=c=red@0.5:s=160x90:r=30:d=2,format=rgba",
            "-c:v",
            "prores_ks",
            "-profile:v",
            "4",
            "-pix_fmt",
            "yuva444p10le",
            "-vendor",
            "apl0",
            "-t",
            "2",
        ])
        .arg(&path)
        .status()
        .expect("ffmpeg spawns");
    assert!(status.success(), "prores_ks overlay fixture failed");
    path
}

/// A 48 kHz stereo sine WAV music bed.
fn gen_music(dir: &Path) -> PathBuf {
    let path = dir.join("music.wav");
    let status = Command::new(ffmpeg())
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:sample_rate=48000:duration=8",
            "-ac",
            "2",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&path)
        .status()
        .expect("ffmpeg spawns");
    assert!(status.success(), "music fixture failed");
    path
}

/// Two 4 s clips appended to V1/A1 (clip1 then clip2): 8 s timeline.
fn two_clip_editor(name: &str) -> (Editor, Vec<PathBuf>) {
    let f = require_fixtures();
    let dir = case_dir(name);
    let mut probe = Editor::empty();
    let imported = probe.import(&[f.clip1.clone(), f.clip2.clone(), f.clip3.clone()]);
    assert!(imported.failed.is_empty(), "{:?}", imported.failed);
    let mut project = Project::new(320, 180, 30.0);
    for id in &imported.added {
        project
            .assets
            .push(probe.project().asset(*id).expect("asset").clone());
    }
    let (v1, a1) = (project.video_tracks[0].id, project.audio_tracks[0].id);
    project
        .append_asset(imported.added[0], v1, a1)
        .expect("clip1");
    project
        .append_asset(imported.added[1], v1, a1)
        .expect("clip2");
    let room = dir.join("base.room");
    project.save(&room).expect("save room");
    (
        Editor::open(&room).expect("open"),
        vec![
            room,
            dir,
            imported.added[0].to_string().into(),
            imported.added[1].to_string().into(),
        ],
    )
}

fn video_clips(editor: &Editor) -> Vec<Clip> {
    let v1 = editor.project().video_tracks[0].id;
    let mut clips: Vec<Clip> = editor
        .project()
        .clips
        .iter()
        .filter(|c| c.track_id == v1 && c.kind == ClipKind::Video)
        .cloned()
        .collect();
    clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    clips
}

fn diff(a: &PreviewFrame, b: &PreviewFrame) -> f64 {
    a.mean_abs_diff(b).expect("same size previews")
}

#[test]
fn preview_shows_a_grade_change() {
    let (mut editor, _) = two_clip_editor("preview-grade");
    let clip = video_clips(&editor)[0].id;
    let before = editor.render_preview_at(1.0).expect("preview");
    assert_eq!((before.width, before.height), (320, 180));
    editor
        .set_grade(
            clip,
            Some(ColorGrade {
                exposure: 0.8,
                contrast: 12.0,
                saturation: 20.0,
                ..ColorGrade::default()
            }),
        )
        .expect("grade");
    let after = editor.render_preview_at(1.0).expect("preview");
    let d = diff(&before, &after);
    assert!(d > 2.0, "grade should change pixels, diff {d}");
    // Clearing the grade restores the original pixels.
    editor.clear_grade(clip).expect("clear");
    let cleared = editor.render_preview_at(1.0).expect("preview");
    assert!(diff(&cleared, &before) < 1e-6, "clear restores the picture");
}

#[test]
fn preview_shows_a_lut_look() {
    let (mut editor, _) = two_clip_editor("preview-lut");
    let clip = video_clips(&editor)[0].id;
    let before = editor.render_preview_at(1.0).expect("preview");
    let lut = write_lut(&case_dir("preview-lut-lut"));
    editor
        .set_grade(
            clip,
            Some(ColorGrade {
                look: Some(lut.display().to_string()),
                look_intensity: 1.0,
                ..ColorGrade::default()
            }),
        )
        .expect("look");
    let after = editor.render_preview_at(1.0).expect("preview");
    let d = diff(&before, &after);
    assert!(d > 1.0, "a .cube look should change pixels, diff {d}");
}

#[test]
fn preview_shows_a_dissolve_midpoint() {
    let (mut editor, _) = two_clip_editor("preview-dissolve");
    let clips = video_clips(&editor);
    let second = clips[1].id;
    let before = editor.render_preview_at(3.8).expect("before");
    editor
        .set_transition(
            second,
            Some(Transition {
                kind: TransitionKind::Dissolve,
                duration: 0.5,
                ..Transition::default()
            }),
        )
        .expect("transition");
    let after = editor.render_preview_at(3.8).expect("after");
    let d = diff(&before, &after);
    assert!(
        d > 1.0,
        "the dissolve midpoint should blend both clips, diff {d}"
    );
}

#[test]
fn preview_shows_title_text() {
    let (mut editor, _) = two_clip_editor("preview-text");
    let before = editor.render_preview_at(1.0).expect("before");
    let title = editor.add_text(0.5).expect("add text");
    let after_empty = editor.render_preview_at(1.0).expect("empty title");
    assert!(
        diff(&before, &after_empty) < 1.0,
        "an empty title draws nothing"
    );
    let mut target = editor.project().clone();
    let clip = target
        .clips
        .iter_mut()
        .find(|c| c.id == title)
        .expect("title");
    let text = TextStyle {
        string: "Integration Title".to_string(),
        ..clip.text.clone()
    };
    clip.text = text;
    editor.apply_project(target, "Type").expect("apply");
    let after = editor.render_preview_at(1.0).expect("after");
    let d = diff(&before, &after);
    assert!(d > 0.2, "title text should change pixels, diff {d}");
}

#[test]
fn preview_shows_freeze_and_speed() {
    let (mut editor, _) = two_clip_editor("preview-freeze-speed");
    let clip = video_clips(&editor)[0].id;
    let baseline = editor.render_preview_at(2.0).expect("baseline");

    let mut frozen = editor.project().clone();
    for c in &mut frozen.clips {
        if c.id == clip {
            c.freeze = Some(true);
        }
    }
    editor.apply_project(frozen, "Freeze").expect("freeze");
    let frozen_frame = editor.render_preview_at(2.0).expect("frozen");
    let d = diff(&baseline, &frozen_frame);
    assert!(d > 2.0, "a freeze frame holds another frame, diff {d}");

    editor.undo();
    let unfrozen = editor.render_preview_at(2.0).expect("unfrozen");
    assert!(
        diff(&unfrozen, &baseline) < 1e-6,
        "undo restores the preview"
    );

    editor.set_speed(&[clip], 2.0, false).expect("speed");
    let fast = editor.render_preview_at(1.0).expect("fast");
    let normal = {
        editor.undo();
        editor.render_preview_at(1.0).expect("normal")
    };
    let d = diff(&fast, &normal);
    assert!(d > 2.0, "speed 2 reads a different source frame, diff {d}");
}

/// Builds the full e2e project: two clips (grade + LUT on the first, a
/// dissolve into the second), a ProRes 4444 alpha overlay on V2, a title, a
/// music bed with EQ/fades on A2.
fn e2e_editor(name: &str) -> (Editor, PathBuf) {
    let f = require_fixtures();
    let dir = case_dir(name);
    let lut = write_lut(&dir);
    let overlay = gen_overlay(&dir);
    let music = gen_music(&dir);
    let mut probe = Editor::empty();
    let imported = probe.import(&[
        f.clip1.clone(),
        f.clip2.clone(),
        overlay.clone(),
        music.clone(),
    ]);
    assert!(imported.failed.is_empty(), "{:?}", imported.failed);
    let [clip1_asset, clip2_asset, overlay_asset, music_asset] = [
        imported.added[0],
        imported.added[1],
        imported.added[2],
        imported.added[3],
    ];
    let mut project = Project::new(320, 180, 30.0);
    for id in &imported.added {
        project
            .assets
            .push(probe.project().asset(*id).expect("asset").clone());
    }
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    let v2 = project.add_track(TrackKind::Video);
    let a2 = project.add_track(TrackKind::Audio);
    project.append_asset(clip1_asset, v1, a1).expect("clip1");
    project.append_asset(clip2_asset, v1, a1).expect("clip2");
    let video_clips: Vec<Clip> = {
        let mut c: Vec<Clip> = project
            .clips
            .iter()
            .filter(|c| c.track_id == v1 && c.kind == ClipKind::Video)
            .cloned()
            .collect();
        c.sort_by(|a, b| a.start.total_cmp(&b.start));
        c
    };
    project
        .set_grade(
            video_clips[0].id,
            Some(ColorGrade {
                look: Some(lut.display().to_string()),
                look_intensity: 1.0,
                exposure: 0.4,
                contrast: 10.0,
                saturation: 12.0,
                ..ColorGrade::default()
            }),
        )
        .expect("grade");
    project
        .set_transition(
            video_clips[1].id,
            Some(Transition {
                kind: TransitionKind::Dissolve,
                duration: 0.5,
                ..Transition::default()
            }),
        )
        .expect("transition");
    // Overlay on V2: a 160×90 ProRes 4444 frame over the whole frame.
    project.clips.push(Clip {
        id: editroom_project::ClipId::new_v4(),
        track_id: v2,
        kind: ClipKind::Video,
        asset_id: Some(overlay_asset),
        start: 0.2,
        duration: 1.5,
        source_start: 0.0,
        speed: 1.0,
        ..Clip::default()
    });
    // Music bed on A2 with gain, fades, EQ.
    project.clips.push(Clip {
        id: editroom_project::ClipId::new_v4(),
        track_id: a2,
        kind: ClipKind::Audio,
        asset_id: Some(music_asset),
        start: 0.0,
        duration: 6.0,
        source_start: 0.0,
        speed: 1.0,
        gain_db: -6.0,
        fade_in: 0.2,
        fade_out: 0.4,
        eq: Some(Equalizer {
            on: true,
            cut_rumble: false,
            bass: 2.0,
            mid: 0.0,
            treble: 0.0,
            ..Equalizer::default()
        }),
        ..Clip::default()
    });
    // Title: first free video spot (V3, or a new track).
    let title = project.add_text_clip(0.5).expect("title");
    if let Some(clip) = project.clips.iter_mut().find(|c| c.id == title) {
        clip.text = TextStyle {
            string: "Integration Title".to_string(),
            ..clip.text.clone()
        };
    }
    let room = dir.join("e2e.room");
    project.save(&room).expect("save");
    (Editor::open(&room).expect("open"), dir)
}

fn wait_job(job: &editroom_editor::ExportJob) -> Result<editroom_editor::ExportReport, String> {
    let started = Instant::now();
    let mut last = 0.0_f64;
    loop {
        let p = job.progress();
        assert!(p >= last, "progress went backwards: {last} -> {p}");
        last = p;
        if job.is_finished() {
            break;
        }
        assert!(
            started.elapsed() < LIMIT,
            "export did not finish in {LIMIT:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    match job.wait() {
        Ok(report) => Ok(report.clone()),
        Err(error) => Err(error.to_string()),
    }
}

/// Parses `ffmpeg -filter_complex ebur128=peak=true` stderr for the last
/// integrated loudness (LUFS) and true peak (dBFS) lines.
fn measure_loudness(path: &Path) -> (f64, f64) {
    let output = Command::new(ffmpeg())
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .args(["-filter_complex", "ebur128=peak=true", "-f", "null", "-"])
        .output()
        .expect("ffmpeg ebur128 spawns");
    assert!(output.status.success(), "ebur128 failed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut integrated = None;
    let mut peak = None;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("I:")
            && let Some(value) = rest.split_whitespace().next()
            && let Ok(v) = value.parse::<f64>()
        {
            integrated = Some(v);
        }
        if let Some(rest) = trimmed.strip_prefix("Peak:")
            && let Some(value) = rest.split_whitespace().next()
            && let Ok(v) = value.parse::<f64>()
        {
            peak = Some(v);
        }
    }
    (
        integrated.expect("ebur128 integrated loudness line"),
        peak.expect("ebur128 true peak line"),
    )
}

#[test]
fn composed_export_e2e_vertical_loudness_and_preview_parity() {
    let (mut editor, dir) = e2e_editor("composed-e2e");
    let output = dir.join("composed.mp4");
    let options = ComposedExportOptions {
        reframe: Reframe {
            shape: Shape::Vertical,
            height: None,
            center_x: 0.5,
            center_y: 0.5,
        },
        loudness_lufs: Some(-14.0),
        true_peak_db: Some(-1.5),
        ..ComposedExportOptions::default()
    };
    let job = editor
        .start_composed_export(output.clone(), options)
        .expect("start composed export");
    let report = wait_job(&job).expect("composed export succeeds");
    assert_eq!(job.progress(), 1.0);
    assert!(report.elapsed > Duration::ZERO);
    assert!(
        matches!(&report.strategy, editroom_editor::Strategy::Reencode { video_encoder } if !video_encoder.is_empty())
    );
    assert!(!report.command.is_empty());
    let summary = report.output.as_ref().expect("ffprobe summary");
    let video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video stream");
    assert_eq!(video.codec, "h264");
    assert_eq!(
        (video.width, video.height),
        (Some(180), Some(320)),
        "vertical 9:16"
    );
    assert!((video.fps.unwrap_or(0.0) - 30.0).abs() < 0.5);
    let audio = summary
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio stream");
    assert_eq!((audio.sample_rate, audio.channels), (Some(48000), Some(2)));
    let expected_duration = editor.project().duration();
    assert!(
        (summary.duration - expected_duration).abs() < 0.25,
        "duration {} vs timeline {expected_duration}",
        summary.duration
    );
    let audio_report = report.audio.as_ref().expect("DSP audio report");
    assert!(audio_report.normalized, "loudness target applied");

    // EBU R128: within 1.5 LU of -14 and true peak under the ceiling.
    let (integrated, peak) = measure_loudness(&output);
    assert!(
        (integrated - (-14.0)).abs() < 1.5,
        "integrated loudness {integrated} LUFS"
    );
    assert!(
        peak <= -0.4,
        "true peak {peak} dBFS should respect -1.5 dBTP"
    );

    // Frame parity: preview at sequence size, reframed exactly as the export
    // does, against the frame extracted from the encoded file.
    let t = 1.0;
    let preview = editor.render_preview_at(t).expect("preview");
    let reframed = reframe_centered(
        &Frame::from_bgra(preview.width, preview.height, preview.data.clone()).expect("frame"),
        180,
        320,
        0.5,
        0.5,
    );
    let ffmpeg = ffmpeg();
    let diff = editroom_render::compare_exported_frame(&ffmpeg, &output, 180, 320, t, &reframed)
        .expect("compare frame");
    eprintln!("composed export vs preview mean abs diff = {diff:.4}");
    assert!(diff < 14.0, "export vs preview mean abs diff {diff}");
}

#[test]
fn composed_export_range_and_overwrite_guards() {
    let (mut editor, dir) = e2e_editor("composed-range");
    let output = dir.join("range.mp4");
    let options = ComposedExportOptions {
        range: Some((1.0, 3.0)),
        ..ComposedExportOptions::default()
    };
    let job = editor
        .start_composed_export(output.clone(), options.clone())
        .expect("start range export");
    let report = wait_job(&job).expect("range export succeeds");
    let summary = report.output.as_ref().expect("summary");
    assert!(
        (summary.duration - 2.0).abs() < 0.2,
        "range export duration {}",
        summary.duration
    );
    let video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video");
    assert_eq!((video.width, video.height), (Some(320), Some(180)));

    // Existing target refused without overwrite.
    let error = editor
        .start_composed_export(output.clone(), options.clone())
        .expect_err("existing output refused");
    assert!(error.to_string().contains("already exists"), "{error}");
    // With overwrite it succeeds.
    let mut again = options.clone();
    again.overwrite = true;
    let job = editor
        .start_composed_export(output.clone(), again)
        .expect("overwrite export");
    let _ = wait_job(&job).expect("overwrite succeeds");

    // Protected paths are refused.
    let protected = dir.join("precious.room");
    std::fs::write(&protected, b"keep").expect("protected");
    let mut guarded = options.clone();
    guarded.reframe = Reframe::default();
    guarded.protected_paths = vec![protected.clone()];
    let error = editor
        .start_composed_export(protected.clone(), guarded)
        .expect_err("output equal to a protected path refused");
    assert!(error.to_string().contains("protected"), "{error}");
    // An unrelated output is fine even with that path protected.
    let mut guarded = options.clone();
    guarded.reframe = Reframe::default();
    guarded.protected_paths = vec![protected.clone()];
    let job = editor
        .start_composed_export(dir.join("other.mp4"), guarded)
        .expect("unrelated output allowed");
    let _ = wait_job(&job).expect("export with protected path succeeds");
    assert_eq!(std::fs::read(&protected).expect("still there"), b"keep");

    // The project file itself is refused.
    let room = editor.project_path().expect("project path").to_path_buf();
    let error = editor
        .start_composed_export(room, ComposedExportOptions::default())
        .expect_err("project file refused");
    assert!(error.to_string().contains("project file"), "{error}");
}

#[test]
fn composed_export_aligns_audio_to_the_video_frame_count() {
    let (mut editor, _) = two_clip_editor("composed-offgrid");
    let dir = case_dir("composed-offgrid-out");
    let output = dir.join("offgrid.mp4");
    // 1.01 s at 30 fps is not on the frame grid: it must snap to 30 frames
    // (1.0 s) and the audio mix must be exactly that long too.
    let options = ComposedExportOptions {
        range: Some((0.0, 1.01)),
        ..ComposedExportOptions::default()
    };
    let job = editor
        .start_composed_export(output.clone(), options)
        .expect("start off-grid export");
    let report = wait_job(&job).expect("off-grid export succeeds");
    let audio = report.audio.as_ref().expect("audio rendered");
    assert_eq!(
        audio.frames, 48_000,
        "one second of 48 kHz audio for 30 video frames"
    );
    let summary = report.output.as_ref().expect("ffprobe summary");
    let video = summary
        .streams
        .iter()
        .find(|s| s.kind == "video")
        .expect("video");
    let sound = summary
        .streams
        .iter()
        .find(|s| s.kind == "audio")
        .expect("audio");
    assert!(
        (summary.duration - 1.0).abs() < 0.05,
        "container duration {}",
        summary.duration
    );
    let video_duration = video.duration.unwrap_or(summary.duration);
    let audio_duration = sound.duration.unwrap_or(summary.duration);
    assert!(
        (video_duration - 1.0).abs() < 0.05 && (audio_duration - 1.0).abs() < 0.05,
        "video {video_duration} vs audio {audio_duration}"
    );
    assert!(
        (video_duration - audio_duration).abs() < 0.02,
        "video {video_duration} vs audio {audio_duration}"
    );
}

#[test]
fn composed_export_cancel_leaves_no_output_or_temp_files() {
    let (mut editor, dir) = e2e_editor("composed-cancel");
    let output = dir.join("cancelled.mp4");
    let job = editor
        .start_composed_export(output.clone(), ComposedExportOptions::default())
        .expect("start");
    job.cancel();
    let error = wait_job(&job).expect_err("cancelled export fails");
    assert!(error.to_lowercase().contains("cancel"), "{error}");
    assert!(!output.exists(), "no output after cancel");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("dir")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("cancelled") || name.ends_with(".audio.wav"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn composed_export_options_from_export_settings() {
    let mut settings = ExportSettings {
        shape: ExportShape::Vertical,
        loudness: Some(-14.0),
        true_peak_db: Some(-1.0),
        range_only: true,
        ..ExportSettings::default()
    };
    let mut project = Project::new(1920, 1080, 30.0);
    project.in_point = Some(1.0);
    project.out_point = Some(3.0);
    let options = ComposedExportOptions::from_settings(&settings, &project).expect("options");
    assert_eq!(options.container, Container::Mp4);
    assert_eq!(options.reframe.shape, Shape::Vertical);
    assert_eq!(options.loudness_lufs, Some(-14.0));
    assert_eq!(options.true_peak_db, Some(-1.0));
    assert_eq!(options.range, Some((1.0, 3.0)));
    // WAV format and explicit crop are refused, not silently ignored.
    settings.format = editroom_project::ExportFormat::Wav;
    assert!(ComposedExportOptions::from_settings(&settings, &project).is_err());
    settings.format = editroom_project::ExportFormat::Mp4;
    settings.crop = Some(editroom_project::NormalizedCrop {
        x: 0.1,
        y: 0.1,
        width: 0.8,
        height: 0.8,
    });
    assert!(ComposedExportOptions::from_settings(&settings, &project).is_err());
}

// Keep imports used only by some tests referenced.
#[allow(dead_code)]
fn _unused(
    _: TimelineTarget,
    _: TrackSwitch,
    _: TrackKind,
    _: Track,
    _: MediaAsset,
    _: MediaKind,
    _: MixExportOptions,
) {
}
