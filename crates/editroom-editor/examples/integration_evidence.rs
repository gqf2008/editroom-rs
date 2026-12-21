//! Evidence export for the P2 integration workstream
//! (`docs/evidence/p2/integration/`): a small timeline with a grade + `.cube`
//! LUT, a dissolve, a ProRes 4444 alpha overlay, a title, a music bed with
//! EQ/fades, a −14 LUFS loudness target and a vertical 9:16 reframe, exported
//! through `Editor::start_composed_export`, then checked against the
//! composed preview at the same time.
//!
//! Run through `scripts/p2-integration-evidence.sh`:
//!   cargo run -p editroom-editor --example integration_evidence -- \
//!     --media-dir <dir> --work-dir <dir> --out-dir <dir>

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use editroom_editor::{ComposedExportOptions, Editor};
use editroom_export::{Container, Reframe, Shape, locate_ffmpeg};
use editroom_project::{
    Clip, ClipKind, ColorGrade, Equalizer, Project, Rgba, TextOutline, TextShadow, TextStyle,
    Transition, TransitionKind,
};
use editroom_render::{Frame, reframe_centered};

fn arg(args: &[String], key: &str) -> Option<PathBuf> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
}

fn write_lut(path: &Path) -> Result<(), Box<dyn Error>> {
    let mut text = String::from("TITLE \"warm_print\"\nLUT_3D_SIZE 17\n");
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
    fs::write(path, text)?;
    Ok(())
}

fn frame_to_png(ffmpeg: &Path, frame: &Frame, path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut child = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-s",
            &format!("{}x{}", frame.width, frame.height),
            "-r",
            "1",
            "-i",
            "-",
            "-frames:v",
            "1",
        ])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&frame.data)?;
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(std::io::Error::other(format!(
            "ffmpeg png write failed: {status}"
        )));
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let media_dir = arg(&args, "--media-dir").ok_or("missing --media-dir")?;
    let work_dir = arg(&args, "--work-dir").ok_or("missing --work-dir")?;
    let out_dir = arg(&args, "--out-dir").ok_or("missing --out-dir")?;
    // `Editor::open` requires an absolute path; resolve a relative argument
    // against the CLI's cwd here.
    let work_dir = std::path::absolute(&work_dir)?;
    fs::create_dir_all(&work_dir)?;
    fs::create_dir_all(&out_dir)?;
    let ffmpeg = locate_ffmpeg().ok_or("ffmpeg not found")?;

    let clip_a = media_dir.join("clip-a.mp4");
    let clip_b = media_dir.join("clip-b.mp4");
    let music = media_dir.join("music.m4a");
    let overlay = media_dir.join("overlay.mov");
    for path in [&clip_a, &clip_b, &music, &overlay] {
        if !path.is_file() {
            return Err(format!("missing media {}", path.display()).into());
        }
    }
    let lut = work_dir.join("warm_print.cube");
    write_lut(&lut)?;

    // Probe the media through the editor's importer.
    let mut probe = Editor::empty();
    let imported = probe.import(&[
        clip_a.clone(),
        clip_b.clone(),
        music.clone(),
        overlay.clone(),
    ]);
    if !imported.failed.is_empty() {
        return Err(format!("import failed: {:?}", imported.failed).into());
    }
    let [asset_a, asset_b, asset_music, asset_overlay] = [
        imported.added[0],
        imported.added[1],
        imported.added[2],
        imported.added[3],
    ];

    let mut project = Project::new(640, 360, 30.0);
    for id in &imported.added {
        project
            .assets
            .push(probe.project().asset(*id).expect("asset").clone());
    }
    let v1 = project.video_tracks[0].id;
    let v2 = project.add_track(editroom_project::TrackKind::Video);
    let v3 = project.add_track(editroom_project::TrackKind::Video);
    let a2 = project.add_track(editroom_project::TrackKind::Audio);

    // V1: clip-a (graded + warm_print.cube) dissolving into clip-b (Golden hour).
    let a = Clip {
        id: editroom_project::ClipId::new_v4(),
        track_id: v1,
        kind: ClipKind::Video,
        asset_id: Some(asset_a),
        start: 0.0,
        duration: 1.4,
        source_start: 0.5,
        grade: Some(ColorGrade {
            look: Some(lut.display().to_string()),
            look_intensity: 1.0,
            exposure: 0.35,
            contrast: 10.0,
            saturation: 15.0,
            temperature: 6.0,
            ..ColorGrade::default()
        }),
        ..Clip::default()
    };
    let b = Clip {
        id: editroom_project::ClipId::new_v4(),
        track_id: v1,
        kind: ClipKind::Video,
        asset_id: Some(asset_b),
        start: 1.4,
        duration: 1.0,
        source_start: 0.5,
        grade: Some(ColorGrade {
            look: Some("Golden hour".to_string()),
            look_intensity: 0.8,
            ..ColorGrade::default()
        }),
        ..Clip::default()
    };
    let b_id = b.id;
    project.clips.push(a);
    project.clips.push(b);
    project.set_transition(
        b_id,
        Some(Transition {
            kind: TransitionKind::Dissolve,
            duration: 0.5,
            ..Transition::default()
        }),
    )?;

    // V2: ProRes 4444 alpha overlay.
    project.clips.push(Clip {
        id: editroom_project::ClipId::new_v4(),
        track_id: v2,
        kind: ClipKind::Video,
        asset_id: Some(asset_overlay),
        start: 0.2,
        duration: 1.5,
        source_start: 0.0,
        ..Clip::default()
    });
    // V3: title.
    let title = Clip {
        id: editroom_project::ClipId::new_v4(),
        track_id: v3,
        kind: ClipKind::Text,
        asset_id: None,
        start: 0.5,
        duration: 1.8,
        text: TextStyle {
            string: "Editroom · Integration".to_string(),
            font_name: "Helvetica".to_string(),
            bold: true,
            size: 72.0,
            color: Rgba::WHITE,
            x: 0.5,
            y: 0.16,
            outline: Some(TextOutline {
                on: true,
                color: Rgba::BLACK,
                width: 6.0,
                other: BTreeMap::new(),
            }),
            shadow: Some(TextShadow {
                on: true,
                color: Rgba::BLACK,
                opacity: 0.6,
                blur: 10.0,
                distance: 5.0,
                angle: None,
                other: BTreeMap::new(),
            }),
            tracking: Some(2.0),
            other: BTreeMap::new(),
        },
        ..Clip::default()
    };
    project.clips.push(title);
    let timeline_duration = project.duration();
    // A2: music bed with gain, fades and EQ.
    project.clips.push(Clip {
        id: editroom_project::ClipId::new_v4(),
        track_id: a2,
        kind: ClipKind::Audio,
        asset_id: Some(asset_music),
        start: 0.0,
        duration: timeline_duration,
        gain_db: -6.0,
        fade_in: 0.2,
        fade_out: 0.4,
        eq: Some(Equalizer {
            on: true,
            cut_rumble: false,
            bass: 2.0,
            mid: 0.0,
            treble: 1.0,
            ..Equalizer::default()
        }),
        ..Clip::default()
    });
    let room = work_dir.join("integration.room");
    project.save(&room)?;
    let mut editor = Editor::open(&room)?;
    let duration = editor.project().duration();

    let options = ComposedExportOptions {
        container: Container::Mp4,
        reframe: Reframe {
            shape: Shape::Vertical,
            height: None,
            center_x: 0.5,
            center_y: 0.5,
        },
        loudness_lufs: Some(-14.0),
        true_peak_db: Some(-1.5),
        overwrite: true,
        ffmpeg: Some(ffmpeg.clone()),
        ..ComposedExportOptions::default()
    };
    let out_w = 360;
    let out_h = 640;
    let composed = work_dir.join("composed.mp4");
    let job = editor.start_composed_export(composed.clone(), options)?;
    let started = std::time::Instant::now();
    let report = loop {
        if job.is_finished() {
            break job.wait().map_err(|e| e.to_string())?.clone();
        }
        if started.elapsed() > Duration::from_secs(240) {
            return Err("export timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    fs::copy(&composed, out_dir.join("composed.mp4"))?;

    // Preview at 1.10 s (the dissolve midpoint), reframed exactly as the
    // export reframes, vs the frame extracted from the encoded file.
    let t = 1.10_f64;
    let preview = editor.render_preview_at(t)?;
    let preview_frame = Frame::from_bgra(preview.width, preview.height, preview.data.clone())
        .ok_or("preview frame size")?;
    let reframed = reframe_centered(&preview_frame, out_w, out_h, 0.5, 0.5);
    frame_to_png(&ffmpeg, &reframed, &out_dir.join("frame_direct_1.10s.png"))?;
    let diff =
        editroom_render::compare_exported_frame(&ffmpeg, &composed, out_w, out_h, t, &reframed)?;
    let threshold = 14.0;
    fs::write(
        out_dir.join("compare.txt"),
        format!(
            "composed export vs Editor::render_preview_at at t={t:.2}s\n\
             preview frame: {}x{} (sequence canvas), reframed to {out_w}x{out_h} (cover, centre 0.5,0.5) the same way the export reframes\n\
             exported frame: {out_w}x{out_h} extracted from composed.mp4 with ffmpeg -ss {t:.6}\n\
             mean absolute per-channel difference: {diff:.4} / 255\n\
             threshold: {threshold:.1}\n\
             verdict: {}\n",
            preview_frame.width,
            preview_frame.height,
            if diff < threshold { "PASS" } else { "FAIL" }
        ),
    )?;

    let mut summary = String::new();
    summary.push_str(&format!("timeline duration: {duration:.3}s\n"));
    summary.push_str(&format!("ffmpeg args: {}\n", report.command.len()));
    summary.push_str(&format!(
        "strategy: {}\n",
        match &report.strategy {
            editroom_editor::Strategy::Reencode { video_encoder } => {
                format!("reencode:{video_encoder}")
            }
            editroom_editor::Strategy::StreamCopy => "stream-copy".into(),
        }
    ));
    summary.push_str(&format!(
        "elapsed: {:.1} ms\n",
        report.elapsed.as_secs_f64() * 1000.0
    ));
    summary.push_str(&format!(
        "bytes: {}\n",
        fs::metadata(&composed).map(|m| m.len()).unwrap_or(0)
    ));
    if let Some(audio) = &report.audio {
        summary.push_str(&format!("audio frames: {}\n", audio.frames));
        summary.push_str(&format!("audio normalized: {}\n", audio.normalized));
        summary.push_str(&format!("audio gain_db: {:.2}\n", audio.gain_db));
        summary.push_str(&format!("audio limit_db: {:?}\n", audio.limit_db));
        if let Some(before) = &audio.before {
            summary.push_str(&format!(
                "audio before: {:.2} LUFS, true peak {:.2} dBTP\n",
                before.lufs, before.true_peak_db
            ));
        }
        if let Some(after) = &audio.after {
            summary.push_str(&format!(
                "audio after: {:.2} LUFS, true peak {:.2} dBTP\n",
                after.lufs, after.true_peak_db
            ));
        }
    }
    summary.push_str(&format!("mean_abs_diff: {diff:.4}\n"));
    summary.push_str(&format!("threshold: {threshold:.1}\n"));
    summary.push_str(&format!(
        "verdict: {}\n",
        if diff < threshold { "PASS" } else { "FAIL" }
    ));
    fs::write(out_dir.join("summary.txt"), &summary)?;
    print!("{summary}");
    if diff >= threshold {
        return Err(format!("export vs preview diff {diff:.4} exceeds {threshold}").into());
    }
    Ok(())
}
