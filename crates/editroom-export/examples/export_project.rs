//! Builds a timeline from plain media files and exports it — one command
//! from "素材" to "导出的 mp4" for review evidence:
//!
//! ```text
//! cargo run -p editroom-export --example export_project -- <out.mp4> <clip1> <clip2> [...]
//! ```
//!
//! Every input is probed with ffprobe, appended to V1/A1 (the first whole,
//! the rest only their first four seconds), saved as a `.room` next to the
//! output, planned and exported with progress on stderr. stdout carries
//! exactly one JSON line describing the result; the exit code is 0 on
//! success and 1 on any failure.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use editroom_export::{ExportError, Strategy, export, ffprobe, locate_ffmpeg, plan};
use editroom_project::{MediaAsset, Project};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [output, sources @ ..] = args.as_slice() else {
        eprintln!("usage: export_project <out.mp4> <clip1> <clip2> <clip3> [...]");
        return ExitCode::from(2);
    };
    if sources.len() < 3 {
        eprintln!(
            "need at least three sources to build a sequence, got {}",
            sources.len()
        );
        return ExitCode::from(2);
    }
    let Some(ffmpeg) = locate_ffmpeg() else {
        eprintln!(
            "no ffmpeg found (looked next to this program, /opt/homebrew/bin, /usr/local/bin, /usr/bin)"
        );
        return ExitCode::from(1);
    };
    eprintln!("ffmpeg: {}", ffmpeg.display());

    let mut project = Project::new(1920, 1080, 30.0);
    for (index, source) in sources.iter().enumerate() {
        let path = PathBuf::from(source);
        let summary = match ffprobe(&path, &ffmpeg) {
            Ok(summary) => summary,
            Err(err) => {
                eprintln!("cannot use {source}: {err}");
                return ExitCode::from(1);
            }
        };
        let video = summary.streams.iter().find(|stream| stream.kind == "video");
        let (width, height, fps) = video
            .map(|stream| {
                (
                    stream.width.unwrap_or(0) as i64,
                    stream.height.unwrap_or(0) as i64,
                    stream.fps.unwrap_or(30.0),
                )
            })
            .unwrap_or((0, 0, 30.0));
        let asset: MediaAsset = serde_json::from_value(serde_json::json!({
            "id": format!("CCCCCCC0-0000-4000-8000-{index:012}"),
            "path": path.to_string_lossy(),
            "name": path.file_name().and_then(|n| n.to_str()).unwrap_or("source"),
            "kind": "video",
            "duration": summary.duration,
            "width": width,
            "height": height,
            "fps": fps,
            "hasAudio": summary.streams.iter().any(|stream| stream.kind == "audio"),
        }))
        .expect("asset json parses");
        project.assets.push(asset);
    }

    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    for asset_id in project
        .assets
        .iter()
        .map(|asset| asset.id)
        .collect::<Vec<_>>()
    {
        let created = match project.append_asset(asset_id, v1, a1) {
            Ok(created) => created,
            Err(err) => {
                eprintln!("appending asset failed: {err}");
                return ExitCode::from(1);
            }
        };
        // The first clip runs whole; the rest only their first four seconds.
        if index_of_asset(&project, asset_id) > 0 {
            let limit = clip_end(&project, asset_id).min(clip_start(&project, asset_id) + 4.0);
            for id in created {
                if project.trim_tail(id, limit).is_err() {
                    eprintln!("trimming clip failed");
                    return ExitCode::from(1);
                }
            }
        }
    }

    let room = std::path::Path::new(output).with_extension("room");
    if let Err(err) = project.save(&room) {
        eprintln!("saving {} failed: {err}", room.display());
        return ExitCode::from(1);
    }
    eprintln!(
        "timeline: {}s across {} clips, saved {}",
        project.duration(),
        project.clips.len(),
        room.display()
    );

    let export_plan = match plan(&project, &ffmpeg) {
        Ok(plan) => plan,
        Err(err @ ExportError::Unsupported(_)) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
        Err(err) => {
            eprintln!("planning failed: {err}");
            return ExitCode::from(1);
        }
    };
    for note in &export_plan.notes {
        eprintln!("note: {note}");
    }
    eprintln!("command: ffmpeg {}", export_plan.command.join(" "));

    let cancelled = AtomicBool::new(false);
    let started = Instant::now();
    let report = match export(
        &export_plan,
        &ffmpeg,
        std::path::Path::new(output),
        &mut |step| {
            eprint!(
                "\r{:5.1}/{:.1}s ({:3.0}%)",
                step.out_time,
                step.total,
                100.0 * step.out_time / step.total.max(1.0)
            );
        },
        &cancelled,
    ) {
        Ok(report) => report,
        Err(err) => {
            eprintln!("\nexport failed: {err}");
            return ExitCode::from(1);
        }
    };
    eprintln!(
        "\nexported {} via {:?} in {:.2}s",
        output,
        report.strategy,
        started.elapsed().as_secs_f64()
    );

    let summary = match report.output {
        Some(summary) => summary,
        None => match ffprobe(std::path::Path::new(output), &ffmpeg) {
            Ok(summary) => summary,
            Err(err) => {
                eprintln!("export finished but the output could not be probed: {err}");
                return ExitCode::from(1);
            }
        },
    };

    // The one stdout line: machine-readable evidence for the review.
    let line = serde_json::json!({
        "output": output,
        "strategy": match &report.strategy {
            Strategy::StreamCopy => serde_json::json!("stream-copy"),
            Strategy::Reencode { video_encoder } => serde_json::json!(format!("reencode:{video_encoder}")),
        },
        "elapsedSeconds": report.elapsed.as_secs_f64(),
        "duration": summary.duration,
        "streams": summary.streams.iter().map(|stream| serde_json::json!({
            "kind": stream.kind,
            "codec": stream.codec,
            "width": stream.width,
            "height": stream.height,
            "fps": stream.fps,
            "sampleRate": stream.sample_rate,
            "channels": stream.channels,
        })).collect::<Vec<_>>(),
        "notes": export_plan.notes,
    });
    println!("{line}");

    ExitCode::SUCCESS
}

fn index_of_asset(project: &Project, asset_id: editroom_project::AssetId) -> usize {
    project
        .assets
        .iter()
        .position(|asset| asset.id == asset_id)
        .unwrap_or(0)
}

fn clip_start(project: &Project, asset_id: editroom_project::AssetId) -> f64 {
    project
        .clips
        .iter()
        .find(|clip| clip.asset_id == Some(asset_id))
        .map(|clip| clip.start)
        .unwrap_or(0.0)
}

fn clip_end(project: &Project, asset_id: editroom_project::AssetId) -> f64 {
    project
        .clips
        .iter()
        .filter(|clip| clip.asset_id == Some(asset_id))
        .map(|clip| clip.end())
        .fold(0.0, f64::max)
}
