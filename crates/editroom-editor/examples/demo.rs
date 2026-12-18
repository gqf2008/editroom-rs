//! One command from media files to a saved project and an exported mp4 —
//! the reproducible path the review evidence is made with.
//!
//! ```text
//! cargo run -p editroom-editor --example demo -- \
//!     [--project out.room] [--export out.mp4] [--script "…"] <clip1> <clip2> [...]
//! ```
//!
//! Steps: import every clip, append them to V1/A1 (`append_to_timeline`),
//! run the optional edit script, save the project (`--project`), export it
//! (`--export`) and wait for the export to finish. stdout carries exactly
//! one line of JSON — project path, clip counts, the undo stack's labels,
//! and the export's strategy, time, and the output's streams as `ffprobe`
//! read them; progress and notes go to stderr. Exit code 0 on success, 1 on
//! a failure, 2 on bad usage.
//!
//! # Script syntax
//!
//! Statements are separated by `;`. Every statement is one editor call (one
//! undo step when it changes the document). A *clip reference* is `vN` or
//! `aN` — the N-th video or audio clip on the timeline, 1-based, earliest
//! first — `last` for the newest clip, or `all` for every clip. Track
//! references are `vN` / `aN` (V1 is the bottom video track).
//!
//! | Statement | Effect |
//! | --- | --- |
//! | `split <t>` | split at playhead time `t`, limited to the current selection (`Editor::split_at`) |
//! | `split <clip> at <t>` | split that clip and its linked partner (`Editor::split`) |
//! | `trim <clip> head <t>` / `trim <clip> tail <t>` | trim the clip's edge to timeline time `t` |
//! | `delete [<clip>…]` | lift the clips (and what's linked); no clips named: the selection |
//! | `ripple-delete [<clip>…]` | delete and close the gap |
//! | `select [<clip>…]` | replace the selection |
//! | `undo` / `redo` | one step back or forward |
//! | `marker <t> [name…]` | add a marker (default name: "Marker N") |
//! | `in <t>` / `out <t>` / `clear-in-out` | the in/out points |
//! | `mute <track> on\|off`, `solo`, `hide`, `lock` | a track switch |
//! | `gain <clip> <db>` | a clip's gain in dB |
//!
//! The selection starts as every clip appended to the timeline.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use editroom_editor::{Edge, Editor, Strategy, TimelineTarget, TrackSwitch};
use editroom_export::{ffprobe, locate_ffmpeg};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut project_path: Option<PathBuf> = None;
    let mut export_path: Option<PathBuf> = None;
    let mut script = String::new();
    let mut sources: Vec<PathBuf> = Vec::new();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--project" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    return usage("--project needs a path");
                };
                project_path = Some(PathBuf::from(value));
            }
            "--export" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    return usage("--export needs a path");
                };
                export_path = Some(PathBuf::from(value));
            }
            "--script" => {
                index += 1;
                let Some(value) = args.get(index) else {
                    return usage("--script needs statements");
                };
                script = value.clone();
            }
            "--help" | "-h" => return usage(""),
            flag if flag.starts_with("--") => return usage(&format!("unknown option {flag}")),
            source => sources.push(PathBuf::from(source)),
        }
        index += 1;
    }
    if sources.is_empty() {
        return usage("give at least one media file");
    }

    let mut editor = Editor::empty();
    let outcome = editor.import(&sources);
    for (path, error) in &outcome.failed {
        eprintln!("import failed: {}: {error}", path.display());
    }
    if !outcome.failed.is_empty() {
        return ExitCode::from(1);
    }
    let created = match editor.append_to_timeline(&outcome.added, TimelineTarget::default()) {
        Ok(created) => created,
        Err(error) => {
            eprintln!("append failed: {error}");
            return ExitCode::from(1);
        }
    };
    let mut selection = created;
    if let Err(message) = run_script(&mut editor, &script, &mut selection) {
        eprintln!("script: {message}");
        return ExitCode::from(1);
    }

    let saved: Option<PathBuf> = match &project_path {
        Some(path) => {
            if let Err(error) = editor.save(path) {
                eprintln!("saving {} failed: {error}", path.display());
                return ExitCode::from(1);
            }
            eprintln!("saved {}", path.display());
            Some(absolute(path))
        }
        None => None,
    };

    let mut export_json = String::from("null");
    if let Some(output) = &export_path {
        if let Some(parent) = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            eprintln!("cannot create {}: {error}", parent.display());
            return ExitCode::from(1);
        }
        let started = Instant::now();
        let job = match editor.start_export(output.clone()) {
            Ok(job) => job,
            Err(error) => {
                eprintln!("export failed to start: {error}");
                return ExitCode::from(1);
            }
        };
        let report = match job.wait() {
            Ok(report) => report,
            Err(error) => {
                eprintln!("export failed: {error}");
                return ExitCode::from(1);
            }
        };
        eprintln!(
            "exported {} in {:.2}s ({})",
            output.display(),
            started.elapsed().as_secs_f64(),
            job.progress()
        );
        let summary = match &report.output {
            Some(summary) => summary.clone(),
            None => {
                let Some(ffmpeg) = locate_ffmpeg() else {
                    eprintln!("no ffmpeg to probe the output with");
                    return ExitCode::from(1);
                };
                match ffprobe(output, &ffmpeg) {
                    Ok(summary) => summary,
                    Err(error) => {
                        eprintln!("export finished but ffprobe failed: {error}");
                        return ExitCode::from(1);
                    }
                }
            }
        };
        let strategy = match &report.strategy {
            Strategy::StreamCopy => "stream-copy".to_owned(),
            Strategy::Reencode { video_encoder } => format!("reencode:{video_encoder}"),
        };
        let streams: Vec<String> = summary
            .streams
            .iter()
            .map(|stream| {
                let mut fields = vec![
                    format!("\"kind\":{}", json_string(&stream.kind)),
                    format!("\"codec\":{}", json_string(&stream.codec)),
                ];
                if let Some(width) = stream.width {
                    fields.push(format!("\"width\":{width}"));
                }
                if let Some(height) = stream.height {
                    fields.push(format!("\"height\":{height}"));
                }
                if let Some(fps) = stream.fps {
                    fields.push(format!("\"fps\":{}", json_number(fps)));
                }
                if let Some(rate) = stream.sample_rate {
                    fields.push(format!("\"sampleRate\":{rate}"));
                }
                if let Some(channels) = stream.channels {
                    fields.push(format!("\"channels\":{channels}"));
                }
                format!("{{{}}}", fields.join(","))
            })
            .collect();
        export_json = format!(
            "{{\"output\":{},\"strategy\":{},\"elapsedSeconds\":{},\"exportSeconds\":{},\"duration\":{},\"streams\":[{}]}}",
            json_string(&absolute(output).to_string_lossy()),
            json_string(&strategy),
            json_number(report.elapsed.as_secs_f64()),
            json_number(started.elapsed().as_secs_f64()),
            json_number(summary.duration),
            streams.join(","),
        );
    }

    let project = editor.project();
    let video = project
        .clips
        .iter()
        .filter(|clip| clip.kind.track_kind() == editroom_project::TrackKind::Video)
        .count();
    let audio = project.clips.len() - video;
    let undo: Vec<String> = editor.history().labels().map(json_string).collect();
    let project_json = match &saved {
        Some(path) => json_string(&path.to_string_lossy()),
        None => "null".to_owned(),
    };
    println!(
        "{{\"project\":{project_json},\"clips\":{{\"video\":{video},\"audio\":{audio}}},\"duration\":{},\"undo\":[{}],\"export\":{export_json}}}",
        json_number(project.duration()),
        undo.join(","),
    );
    ExitCode::SUCCESS
}

fn usage(problem: &str) -> ExitCode {
    if !problem.is_empty() {
        eprintln!("demo: {problem}");
    }
    eprintln!(
        "usage: demo [--project out.room] [--export out.mp4] [--script \"…\"] <clip1> <clip2> [...]"
    );
    eprintln!("script statements (separated by ';'): split <t> | split <clip> at <t> |");
    eprintln!("  trim <clip> head|tail <t> | delete [<clip>…] | ripple-delete [<clip>…] |");
    eprintln!("  select [<clip>…] | undo | redo | marker <t> [name…] | in <t> | out <t> |");
    eprintln!("  clear-in-out | mute|solo|hide|lock <track> on|off | gain <clip> <db>");
    eprintln!("clip refs: vN, aN (1-based, earliest first), last, all; tracks: vN, aN");
    ExitCode::from(2)
}

/// Runs the edit script; errors name the statement.
fn run_script(
    editor: &mut Editor,
    script: &str,
    selection: &mut Vec<editroom_project::ClipId>,
) -> Result<(), String> {
    for statement in script.split(';') {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = statement.split_whitespace().collect();
        let fail = |why: String| format!("`{statement}`: {why}");
        match tokens[0] {
            "split" if tokens.len() == 2 => {
                let t = time(tokens[1]).map_err(&fail)?;
                let pieces = editor
                    .split_at(t, selection)
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("split at {t}: {} new clip(s)", pieces.len());
            }
            "split" if tokens.len() == 4 && tokens[2] == "at" => {
                let clip = resolve_one(editor, tokens[1]).map_err(&fail)?;
                let t = time(tokens[3]).map_err(&fail)?;
                let pieces = editor.split(clip, t).map_err(|e| fail(e.to_string()))?;
                eprintln!("split clip at {t}: {} new clip(s)", pieces.len());
            }
            "trim" if tokens.len() == 4 => {
                let clip = resolve_one(editor, tokens[1]).map_err(&fail)?;
                let edge = match tokens[2] {
                    "head" => Edge::Head,
                    "tail" => Edge::Tail,
                    other => return Err(fail(format!("edge must be head or tail, not {other}"))),
                };
                let to = time(tokens[3]).map_err(&fail)?;
                editor
                    .trim(clip, edge, to)
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("trimmed {edge:?} to {to}");
            }
            "delete" | "ripple-delete" => {
                let ripple = tokens[0] == "ripple-delete";
                let clips = resolve_many(editor, &tokens[1..], selection).map_err(&fail)?;
                editor
                    .delete(&clips, ripple)
                    .map_err(|e| fail(e.to_string()))?;
                selection.retain(|id| !clips.contains(id));
                eprintln!("{} {} clip(s)", tokens[0], clips.len());
            }
            "select" => {
                *selection = if tokens.len() == 1 {
                    editor.project().clips.iter().map(|clip| clip.id).collect()
                } else {
                    resolve_many(editor, &tokens[1..], selection).map_err(&fail)?
                };
                eprintln!("selected {} clip(s)", selection.len());
            }
            "undo" if tokens.len() == 1 => {
                let undone = editor.undo();
                eprintln!("undo: {}", if undone { "done" } else { "nothing to undo" });
            }
            "redo" if tokens.len() == 1 => {
                let redone = editor.redo();
                eprintln!("redo: {}", if redone { "done" } else { "nothing to redo" });
            }
            "marker" if tokens.len() >= 2 => {
                let t = time(tokens[1]).map_err(&fail)?;
                let name = tokens[2..].join(" ");
                let marker = editor
                    .add_marker(t, name)
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("marker `{}` at {:.3}s", marker.name, marker.time);
            }
            "in" if tokens.len() == 2 => {
                editor
                    .set_in_point(Some(time(tokens[1]).map_err(&fail)?))
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("in point set");
            }
            "out" if tokens.len() == 2 => {
                editor
                    .set_out_point(Some(time(tokens[1]).map_err(&fail)?))
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("out point set");
            }
            "clear-in-out" if tokens.len() == 1 => {
                editor.set_in_point(None).map_err(|e| fail(e.to_string()))?;
                editor
                    .set_out_point(None)
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("in and out points cleared");
            }
            "mute" | "solo" | "hide" | "lock" if tokens.len() == 3 => {
                let (switch, on) = match (tokens[0], tokens[2]) {
                    ("mute", "on") => (TrackSwitch::Muted, true),
                    ("mute", "off") => (TrackSwitch::Muted, false),
                    ("solo", "on") => (TrackSwitch::Solo, true),
                    ("solo", "off") => (TrackSwitch::Solo, false),
                    ("hide", "on") => (TrackSwitch::Hidden, true),
                    ("hide", "off") => (TrackSwitch::Hidden, false),
                    ("lock", "on") => (TrackSwitch::Locked, true),
                    ("lock", "off") => (TrackSwitch::Locked, false),
                    (_, other) => return Err(fail(format!("expected on or off, not {other}"))),
                };
                let track = resolve_track(editor, tokens[1]).map_err(&fail)?;
                editor
                    .set_track_switch(track, switch, on)
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("{switch:?} {on} on track");
            }
            "gain" if tokens.len() == 3 => {
                let clip = resolve_one(editor, tokens[1]).map_err(&fail)?;
                let db: f64 = tokens[2]
                    .parse()
                    .map_err(|_| fail(format!("{} is not a number", tokens[2])))?;
                editor
                    .set_clip_gain(clip, db)
                    .map_err(|e| fail(e.to_string()))?;
                eprintln!("clip gain {db} dB");
            }
            _ => return Err(fail("unknown statement".to_owned())),
        }
    }
    Ok(())
}

fn time(token: &str) -> Result<f64, String> {
    token
        .parse::<f64>()
        .map_err(|_| format!("{token} is not a time in seconds"))
}

/// The clips a clip reference names.
fn resolve_many(
    editor: &Editor,
    refs: &[&str],
    selection: &[editroom_project::ClipId],
) -> Result<Vec<editroom_project::ClipId>, String> {
    if refs.is_empty() {
        if selection.is_empty() {
            return Err("no clip named and the selection is empty".to_owned());
        }
        return Ok(selection.to_vec());
    }
    let mut out = Vec::new();
    for reference in refs {
        if *reference == "all" {
            out.extend(editor.project().clips.iter().map(|clip| clip.id));
        } else {
            out.push(resolve_one(editor, reference)?);
        }
    }
    Ok(out)
}

/// One clip reference: `vN`, `aN`, `last`, or a full clip id.
fn resolve_one(editor: &Editor, reference: &str) -> Result<editroom_project::ClipId, String> {
    let project = editor.project();
    if reference == "last" {
        return project
            .clips
            .last()
            .map(|clip| clip.id)
            .ok_or_else(|| "the timeline is empty".to_owned());
    }
    let parsed = reference
        .strip_prefix('v')
        .map(|n| (editroom_project::TrackKind::Video, n))
        .or_else(|| {
            reference
                .strip_prefix('a')
                .map(|n| (editroom_project::TrackKind::Audio, n))
        });
    if let Some((kind, number)) = parsed
        && let Ok(number) = number.parse::<usize>()
        && number >= 1
    {
        let mut clips: Vec<_> = project
            .clips
            .iter()
            .filter(|clip| clip.kind.track_kind() == kind)
            .collect();
        clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        return clips
            .get(number - 1)
            .map(|clip| clip.id)
            .ok_or_else(|| format!("there is no {reference} ({} {kind} clips)", clips.len()));
    }
    if let Ok(id) = reference.parse::<editroom_project::ClipId>()
        && project.clip(id).is_some()
    {
        return Ok(id);
    }
    Err(format!("no clip matches `{reference}`"))
}

/// A track reference: `vN` or `aN` (1-based: `v1` is V1).
fn resolve_track(editor: &Editor, reference: &str) -> Result<editroom_project::TrackId, String> {
    let (tracks, number) = if let Some(number) = reference.strip_prefix('v') {
        (&editor.project().video_tracks, number)
    } else if let Some(number) = reference.strip_prefix('a') {
        (&editor.project().audio_tracks, number)
    } else {
        return Err(format!("no track matches `{reference}` (try v1 or a1)"));
    };
    let number: usize = number
        .parse()
        .map_err(|_| format!("no track matches `{reference}`"))?;
    tracks
        .get(number.wrapping_sub(1))
        .map(|track| track.id)
        .ok_or_else(|| format!("there is no {reference}"))
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A JSON string literal, escaped as RFC 8259 asks (the crate has no JSON
/// dependency; the one line this program prints is small enough to write).
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", control as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// A JSON number; anything not finite is `null` (JSON has no NaN).
fn json_number(value: f64) -> String {
    if value.is_finite() {
        format!("{value}")
    } else {
        "null".to_owned()
    }
}
