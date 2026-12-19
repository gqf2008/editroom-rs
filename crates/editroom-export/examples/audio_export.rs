//! Builds a small timeline from real media files and exports it with the
//! audio-parity options (loudness target, DSP mix, reframe) — the
//! reproducible evidence run:
//!
//! ```text
//! cargo run -p editroom-export --example audio_export -- <out.mp4> <video> <audio> \
//!     [--lufs -14] [--shape vertical] [--height 480] [--gain-a2 -12] [--duck -8]
//! ```
//!
//! V1/A1 are the video's picture and linked sound; A2 is the audio file
//! (gain, 1.5 s ease-in fade, ducked under A1). A1's clip carries the
//! Clearer Voice equalizer. stdout is exactly one JSON line describing the
//! export; diagnostics go to stderr. Exit code 0 on success, 1 on failure.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use editroom_export::{
    Container, ExportOptions, Reframe, Shape, export, ffprobe, locate_ffmpeg, plan_with,
};
use editroom_project::{ClipKind, MediaAsset, Project};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!(
            "usage: audio_export <out> <video> <audio> [--lufs N] [--shape vertical|square|none] [--height N] [--gain-a2 dB] [--duck dB]"
        );
        return ExitCode::from(2);
    }
    let out = PathBuf::from(&args[0]);
    let video_path = PathBuf::from(&args[1]);
    let audio_path = PathBuf::from(&args[2]);
    let mut lufs: Option<f64> = None;
    let mut shape = Shape::Original;
    let mut height: Option<u32> = None;
    let mut gain_a2 = -6.0_f64;
    let mut duck_db = -8.0_f64;
    let mut i = 3;
    while i < args.len() {
        match args[i].as_str() {
            "--lufs" => {
                lufs = args.get(i + 1).and_then(|v| v.parse().ok());
                i += 2;
            }
            "--shape" => {
                shape = match args.get(i + 1).map(String::as_str) {
                    Some("vertical") => Shape::Vertical,
                    Some("square") => Shape::Square,
                    Some("portrait") => Shape::Portrait,
                    _ => Shape::Original,
                };
                i += 2;
            }
            "--height" => {
                height = args.get(i + 1).and_then(|v| v.parse().ok());
                i += 2;
            }
            "--gain-a2" => {
                gain_a2 = args
                    .get(i + 1)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(gain_a2);
                i += 2;
            }
            "--duck" => {
                duck_db = args
                    .get(i + 1)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(duck_db);
                i += 2;
            }
            other => {
                eprintln!("unknown option {other}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(ffmpeg) = locate_ffmpeg() else {
        eprintln!("no ffmpeg found");
        return ExitCode::from(1);
    };
    let probe = |path: &PathBuf, what: &str| -> Result<editroom_export::MediaSummary, String> {
        ffprobe(path, &ffmpeg).map_err(|e| format!("cannot probe {what} {}: {e}", path.display()))
    };
    let video_summary = match probe(&video_path, "video") {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let audio_summary = match probe(&audio_path, "audio") {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let video_stream = video_summary.streams.iter().find(|s| s.kind == "video");
    let width = video_stream.and_then(|s| s.width).unwrap_or(1920) as i64;
    let height_v = video_stream.and_then(|s| s.height).unwrap_or(1080) as i64;
    let mut project = Project::new(width as u32, height_v as u32, 30.0);
    let video_asset: MediaAsset = serde_json::from_value(serde_json::json!({
        "id": "EEEEEEE0-0000-4000-8000-000000000001",
        "path": video_path.to_string_lossy(),
        "name": "video",
        "kind": "video",
        "duration": video_summary.duration,
        "width": width,
        "height": height_v,
        "fps": 30,
        "hasAudio": video_summary.streams.iter().any(|s| s.kind == "audio"),
    }))
    .expect("video asset");
    let audio_asset: MediaAsset = serde_json::from_value(serde_json::json!({
        "id": "EEEEEEE0-0000-4000-8000-000000000002",
        "path": audio_path.to_string_lossy(),
        "name": "music",
        "kind": "audio",
        "duration": audio_summary.duration,
        "hasAudio": true,
    }))
    .expect("audio asset");
    let video_id = video_asset.id;
    let audio_id = audio_asset.id;
    project.assets = vec![video_asset, audio_asset];
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    let a2 = project.audio_tracks[1].id;
    if project.append_asset(video_id, v1, a1).is_err()
        || project.append_asset(audio_id, v1, a2).is_err()
    {
        eprintln!("could not append assets");
        return ExitCode::from(1);
    }
    // Trim the timeline (and A2) to the shorter of the video and 12 s so
    // the evidence export stays quick.
    let total = video_summary.duration.clamp(0.1, 12.0);
    project.set_out_point(Some(total));
    // A2: gain, ease-in fade, ducked under A1.
    project.audio_tracks[1].gain_db = gain_a2;
    project.audio_tracks[1].duck_under = Some(a1);
    project.audio_tracks[1].duck_db = duck_db;
    if let Some(clip) = project
        .clips
        .iter_mut()
        .find(|c| c.kind == ClipKind::Audio && c.track_id == a2)
    {
        clip.fade_in = 1.5;
        clip.other
            .insert("fadeInCurve".into(), serde_json::json!("easeIn"));
    }
    // A1's clip: Clearer Voice equalizer (-2, +1.5, +2.5, cutRumble).
    if let Some(clip) = project
        .clips
        .iter_mut()
        .find(|c| c.kind == ClipKind::Audio && c.track_id == a1)
    {
        clip.other.insert(
            "eq".into(),
            serde_json::json!({"on": true, "cutRumble": true, "bass": -2.0, "mid": 1.5, "treble": 2.5}),
        );
    }
    let options = ExportOptions {
        container: Container::from_path(&out).unwrap_or(Container::Mp4),
        loudness_lufs: lufs,
        true_peak_db: None,
        reframe: Reframe {
            shape,
            height,
            center_x: 0.5,
            center_y: 0.5,
        },
        include_audio: true,
        ..ExportOptions::default()
    };
    let plan = match plan_with(&project, &ffmpeg, &options) {
        Ok(plan) => plan,
        Err(e) => {
            eprintln!("plan failed: {e}");
            return ExitCode::from(1);
        }
    };
    for note in &plan.notes {
        eprintln!("note: {note}");
    }
    let cancelled = AtomicBool::new(false);
    let mut last = -1i32;
    let report = match export(
        &plan,
        &ffmpeg,
        &out,
        &mut |p| {
            let permille = (p.out_time / p.total.max(1e-9) * 1000.0) as i32;
            if permille / 100 != last {
                last = permille / 100;
                eprintln!("export: {}%", permille / 10);
            }
        },
        &cancelled,
    ) {
        Ok(report) => report,
        Err(e) => {
            eprintln!("export failed: {e}");
            return ExitCode::from(1);
        }
    };
    let audio = report.audio.as_ref();
    let streams: Vec<serde_json::Value> = report
        .output
        .as_ref()
        .map(|summary| {
            summary
                .streams
                .iter()
                .map(|stream| {
                    serde_json::json!({
                        "kind": stream.kind,
                        "codec": stream.codec,
                        "width": stream.width,
                        "height": stream.height,
                        "fps": stream.fps,
                        "sample_rate": stream.sample_rate,
                        "channels": stream.channels,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let json = serde_json::json!({
        "out": out.to_string_lossy(),
        "duration": total,
        "strategy": format!("{:?}", report.strategy),
        "elapsed_secs": report.elapsed.as_secs_f64(),
        "format": report.output.as_ref().map(|s| s.format.clone()),
        "output_duration": report.output.as_ref().map(|s| s.duration),
        "streams": streams,
        "audio": audio.map(|a| serde_json::json!({
            "frames": a.frames,
            "gain_db": a.gain_db,
            "limit_db": a.limit_db,
            "normalized": a.normalized,
            "before_lufs": a.before.as_ref().map(|l| l.lufs),
            "before_true_peak_dbtp": a.before.as_ref().map(|l| l.true_peak_db),
            "after_lufs": a.after.as_ref().map(|l| l.lufs),
            "after_true_peak_dbtp": a.after.as_ref().map(|l| l.true_peak_db),
        })),
    });
    println!("{json}");
    if out.exists() {
        ExitCode::SUCCESS
    } else {
        eprintln!("export reported success but {} is missing", out.display());
        ExitCode::from(1)
    }
}
