//! The `editroom-magic` command line: plan a request against a `.room`
//! project, preview it, apply it, save and export.
//!
//! ```text
//! editroom-magic --open <project.room> --prompt "<request>" [--dry-run]
//!     [--apply] [--save out.room] [--export out.mp4] [--overwrite]
//!     [--provider local|openai-compat|anthropic-compat] [--json]
//!     [--playhead <seconds>] [--select <clip-id>]...
//!     [--model <name>] [--base-url <url>] [--timeout <seconds>]
//!     [--history-file <path>] [--no-history]
//! editroom-magic --providers [--json]
//! ```
//!
//! - Without `--apply` the run is a dry run: the plan preview is printed and
//!   nothing is changed or saved. `--dry-run` says so explicitly.
//! - `--apply` applies the plan to the project as one undo step (the draft
//!   `Project` + `History` path, which covers every edit variant), then
//!   `--save` writes the `.room` atomically and `--export` writes an mp4
//!   through `editroom-editor`'s export job and ffmpeg.
//! - Without `--prompt`, `--open <room> --export <mp4>` exports the project
//!   as it is.
//! - stdout carries only the result (human text, or one JSON object with
//!   `--json`); logs and progress go to stderr.
//! - Exit codes: 0 ok, 1 runtime error, 2 usage error.
//! - No key is ever accepted on the command line or printed; compatible
//!   providers read their key from the environment (`OPENAI_API_KEY` /
//!   `ANTHROPIC_API_KEY`) and remote endpoints stay off unless
//!   `EDITROOM_MAGIC_REMOTE=1` is set.

use std::path::{Path, PathBuf};
use std::time::Duration;

use editroom_editor::{ComposedExportOptions, Editor};
use editroom_project::{ClipKind, History, MediaKind, Project};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::draft::{apply_plan_with_history, save_project_atomic};
use crate::error::{MagicError, Result};
use crate::history::MagicHistory;
use crate::ir::MagicPlan;
use crate::provider::{MagicContext, ProviderSettings};

/// The usage text.
pub const USAGE: &str = "\
editroom-magic — Magic (plan / preview / apply) for editroom-rs

USAGE:
  editroom-magic --open <project.room> --prompt \"<request>\" --dry-run
                 [--provider local|openai-compat|anthropic-compat] [--json]
                 [--playhead <seconds>] [--select <clip-id>]...
                 [--model <name>] [--base-url <url>] [--timeout <seconds>]
  editroom-magic --open <project.room> --prompt \"<request>\" --apply
                 (--save out.room | --export out.mp4) [--save out.room]
                 [--export out.mp4] [--overwrite]
                 [--provider ...] [--json] [--playhead <seconds>] ...
                 [--history-file <path>] [--no-history]
  editroom-magic --open <project.room> --export out.mp4 [--overwrite] [--json]
  editroom-magic --providers [--json]
  editroom-magic --help

FLAGS:
  --dry-run          print the plan preview and change nothing; a dry run has
                     no side effects (the project and the prompt history are
                     not written). It is the default without --apply.
  --apply            apply the plan to the project as one undo step; needs
                     --save and/or --export (the opened .room is never
                     overwritten in place)
  --save <path>      with --apply: write the resulting project (.room) there
  --export <path>    write an mp4 of the resulting project with ffmpeg
  --provider <name>  local (default, offline rules), openai-compat,
                     anthropic-compat (local endpoint or explicit remote)
  --json             print one JSON result object on stdout
  --playhead <sec>   the playhead the request points at (default 0)
  --select <id>      a selected clip id (repeatable)
  --base-url <url>   override the settings key magic.baseUrl (http:// or https://)
  --model <name>     override the settings key magic.model
  --timeout <sec>    override the settings key magic.timeoutSeconds
  --history-file <p> override the prompt history file
  --no-history       do not record the prompt in the history file
  --providers        list providers, their privacy notes and availability
  --overwrite        allow --export to replace an existing file

PRIVACY:
  local is the default provider and never touches the network. Remote
  openai-compat / anthropic-compat endpoints are OFF by default: they need
  magic.remoteEnabled in the settings file (Settings panel) and OPENAI_API_KEY / ANTHROPIC_API_KEY in the
  environment (never stored, never printed), and go over https://. A local
  endpoint set with magic.baseUrl (loopback or private LAN) never
  receives those environment keys: only EDITROOM_MAGIC_LOCAL_KEY is attached
  to it, and sending a key over plain http:// to a non-loopback host needs
  magic.allowInsecureHttp in the settings file.";

/// Parsed command-line arguments.
#[derive(Clone, Debug, Default)]
pub struct CliArgs {
    pub open: Option<PathBuf>,
    pub prompt: Option<String>,
    pub dry_run: bool,
    pub apply: bool,
    pub save: Option<PathBuf>,
    pub export: Option<PathBuf>,
    pub overwrite: bool,
    pub provider: Option<String>,
    pub json: bool,
    pub playhead: f64,
    pub select: Vec<Uuid>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub timeout: Option<u64>,
    pub history_file: Option<PathBuf>,
    pub no_history: bool,
    pub providers: bool,
    pub help: bool,
}

fn need_value(args: &[String], index: &mut usize, flag: &str) -> Result<String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| MagicError::Usage(format!("{flag} needs a value")))
}

/// Parses the command-line arguments (after the program name).
pub fn parse_args(args: &[String]) -> Result<CliArgs> {
    let mut parsed = CliArgs::default();
    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--help" | "-h" => parsed.help = true,
            "--open" => parsed.open = Some(PathBuf::from(need_value(args, &mut index, "--open")?)),
            "--prompt" => parsed.prompt = Some(need_value(args, &mut index, "--prompt")?),
            "--dry-run" => parsed.dry_run = true,
            "--apply" => parsed.apply = true,
            "--save" => parsed.save = Some(PathBuf::from(need_value(args, &mut index, "--save")?)),
            "--export" => {
                parsed.export = Some(PathBuf::from(need_value(args, &mut index, "--export")?))
            }
            "--overwrite" => parsed.overwrite = true,
            "--provider" => parsed.provider = Some(need_value(args, &mut index, "--provider")?),
            "--json" => parsed.json = true,
            "--playhead" => {
                let value = need_value(args, &mut index, "--playhead")?;
                parsed.playhead = value
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| {
                        MagicError::Usage(format!(
                            "--playhead needs a non-negative number of seconds, got \"{value}\""
                        ))
                    })?;
            }
            "--select" => {
                let value = need_value(args, &mut index, "--select")?;
                let id = Uuid::parse_str(&value).map_err(|_| {
                    MagicError::Usage(format!("--select needs a clip UUID, got \"{value}\""))
                })?;
                parsed.select.push(id);
            }
            "--base-url" => parsed.base_url = Some(need_value(args, &mut index, "--base-url")?),
            "--model" => parsed.model = Some(need_value(args, &mut index, "--model")?),
            "--timeout" => {
                let value = need_value(args, &mut index, "--timeout")?;
                let seconds = value
                    .parse::<u64>()
                    .ok()
                    .filter(|s| (1..=600).contains(s))
                    .ok_or_else(|| {
                        MagicError::Usage(format!(
                            "--timeout needs 1..600 seconds, got \"{value}\""
                        ))
                    })?;
                parsed.timeout = Some(seconds);
            }
            "--history-file" => {
                parsed.history_file = Some(PathBuf::from(need_value(
                    args,
                    &mut index,
                    "--history-file",
                )?))
            }
            "--no-history" => parsed.no_history = true,
            "--providers" => parsed.providers = true,
            other => {
                return Err(MagicError::Usage(format!("unknown argument \"{other}\"")));
            }
        }
        index += 1;
    }
    if parsed.dry_run && parsed.apply {
        return Err(MagicError::Usage(
            "--dry-run and --apply contradict each other".to_string(),
        ));
    }
    if parsed.apply && (parsed.save.is_some() || parsed.export.is_some()) && parsed.prompt.is_none()
    {
        return Err(MagicError::Usage(
            "--save / --export without --prompt only works with --export (export as is)"
                .to_string(),
        ));
    }
    if parsed.dry_run && (parsed.save.is_some() || parsed.export.is_some()) {
        return Err(MagicError::Usage(
            "--save / --export need --apply: a dry run changes nothing".to_string(),
        ));
    }
    if parsed.apply && parsed.prompt.is_some() && parsed.save.is_none() && parsed.export.is_none() {
        return Err(MagicError::Usage(
            "--apply needs --save <out.room> and/or --export <out.mp4>: editroom-magic never overwrites the project it opened in place".to_string(),
        ));
    }
    Ok(parsed)
}

fn settings_for(args: &CliArgs) -> ProviderSettings {
    let mut settings = ProviderSettings::from_env();
    if let Some(base_url) = &args.base_url {
        settings.base_url = Some(base_url.clone());
    }
    if let Some(model) = &args.model {
        settings.model = Some(model.clone());
    }
    if let Some(timeout) = args.timeout {
        settings.timeout = Duration::from_secs(timeout);
    }
    settings
}

fn print_json(value: &Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(error) => eprintln!("editroom-magic: cannot print JSON: {error}"),
    }
}

fn project_summary(project: &Project) -> Value {
    let clips: Vec<Value> = project
        .clips
        .iter()
        .map(|clip| {
            let mut item = json!({
                "id": clip.id.to_string(),
                "kind": format!("{:?}", clip.kind).to_lowercase(),
                "name": crate::mentions::clip_name(project, clip),
                "track": track_name(project, clip.track_id),
                "start": clip.start,
                "duration": clip.duration,
                "speed": clip.speed,
                "gain_db": clip.gain_db,
                "linked": clip.link_id.is_some(),
            });
            if let Some(object) = item.as_object_mut() {
                if clip.kind == ClipKind::Text {
                    object.insert(
                        "text".to_string(),
                        serde_json::Value::String(clip.text.string.clone()),
                    );
                }
                if let Some(grade) = &clip.grade
                    && let Ok(value) = serde_json::to_value(grade)
                {
                    object.insert("grade".to_string(), value);
                }
                if let Some(transition) = &clip.transition_in
                    && let Ok(value) = serde_json::to_value(transition)
                {
                    object.insert("transition".to_string(), value);
                }
                if let Some(freeze) = clip.other.get("freeze") {
                    object.insert("freeze".to_string(), freeze.clone());
                }
                if let Some(muted) = clip.other.get("muted") {
                    object.insert("muted".to_string(), muted.clone());
                }
                if let Some(transform) = clip.other.get("transform") {
                    object.insert("transform".to_string(), transform.clone());
                }
            }
            item
        })
        .collect();
    let markers: Vec<Value> = project
        .markers()
        .iter()
        .map(|marker| json!({"time": marker.time, "name": marker.name}))
        .collect();
    json!({
        "width": project.width,
        "height": project.height,
        "fps": project.fps,
        "duration": project.duration(),
        "clips": clips,
        "markers": markers,
        "audio_tracks": project.audio_tracks.iter().map(|track| json!({
            "name": track.name, "muted": track.muted, "gain_db": track.gain_db,
        })).collect::<Vec<_>>(),
        "loudness": project.other.get("loudness").cloned().unwrap_or(Value::Null),
    })
}

fn track_name(project: &Project, track: editroom_project::TrackId) -> String {
    if let Some(index) = project.video_tracks.iter().position(|t| t.id == track) {
        return format!("V{}", index + 1);
    }
    if let Some(index) = project.audio_tracks.iter().position(|t| t.id == track) {
        return format!("A{}", index + 1);
    }
    "?".to_string()
}

fn plan_steps_json(plan: &MagicPlan, project: Option<&Project>) -> Vec<Value> {
    plan.steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            json!({
                "index": index,
                "label": step.label,
                "preview": step.edit.describe(project),
                "after": step.after,
                "delay": step.delay,
                "perform_time": step.perform_time,
                "at": step.at,
            })
        })
        .collect()
}

fn export_summary(report: &editroom_editor::ExportReport, path: &Path) -> Value {
    let strategy = match &report.strategy {
        editroom_editor::Strategy::StreamCopy => "stream-copy".to_string(),
        editroom_editor::Strategy::Reencode { video_encoder } => {
            format!("reencode:{video_encoder}")
        }
    };
    let output = report.output.as_ref().map(|summary| {
        json!({
            "format": summary.format,
            "duration": summary.duration,
            "streams": summary.streams.iter().map(|stream| json!({
                "kind": stream.kind,
                "codec": stream.codec,
                "width": stream.width,
                "height": stream.height,
                "fps": stream.fps,
                "sample_rate": stream.sample_rate,
                "channels": stream.channels,
                "duration": stream.duration,
            })).collect::<Vec<_>>(),
        })
    });
    json!({
        "path": path.display().to_string(),
        "strategy": strategy,
        "elapsed_seconds": report.elapsed.as_secs_f64(),
        "output": output,
    })
}

/// Applies a plan's loudness target (stored in `project.other.loudness` by
/// `MagicEdit::SetLoudness`) to the editor's export settings, so the
/// composed export normalises the mix to it.
fn apply_project_loudness(editor: &mut Editor, project: &Project) {
    if let Some(loudness) = project.other.get("loudness") {
        if let Some(target) = loudness
            .get("targetLUFS")
            .and_then(serde_json::Value::as_f64)
            && editor.set_loudness_target(Some(target)).is_err()
        {
            eprintln!("editroom-magic: ignoring an invalid loudness target {target}");
        }
        if let Some(peak) = loudness
            .get("truePeakDB")
            .and_then(serde_json::Value::as_f64)
            && editor.set_true_peak(Some(peak)).is_err()
        {
            eprintln!("editroom-magic: ignoring an invalid true-peak ceiling {peak}");
        }
    }
}

/// The composed export options from the editor's export settings, carrying
/// the project's caption blocks when it has a caption track — the same
/// `caption_blocks` → `RenderSpec::captions` path the app's composed export
/// and the MCP export draw (a hidden track or no transcript words draws
/// nothing via `caption_overlay`).
fn composed_export_options(editor: &Editor, overwrite: bool) -> Result<ComposedExportOptions> {
    let mut options =
        ComposedExportOptions::from_settings(editor.export_settings(), editor.project())?;
    options.overwrite = overwrite;
    // A hidden caption track draws nothing (caption_overlay returns None):
    // no transcripts are loaded for it, and a visible track whose blocks came
    // from the cache is never described as "without captions" even when the
    // provider itself is unavailable now.
    if let Some(track) = editor.project().captions.as_ref()
        && !track.hidden
    {
        let (blocks, unavailable) = editroom_analysis::caption_blocks(editor.project());
        if blocks.is_empty()
            && let Some(reason) = unavailable
        {
            eprintln!(
                "editroom-magic: captions: transcripts unavailable ({reason}); exporting without captions"
            );
        }
        options.caption_blocks = Some(blocks);
    }
    Ok(options)
}

fn run_export(
    project: &Project,
    room_path: &Path,
    export_path: &Path,
    overwrite: bool,
    cleanup_room: bool,
) -> Result<Value> {
    // `--save`/`--export` take relative paths from the process cwd; the
    // room file is opened by absolute path (`Editor::open` refuses relative).
    let room_path = std::path::absolute(room_path)?;
    save_project_atomic(project, &room_path)?;
    let mut editor = Editor::open(&room_path)?;
    apply_project_loudness(&mut editor, project);
    let options = composed_export_options(&editor, overwrite)?;
    let job = editor.start_composed_export(export_path.to_path_buf(), options)?;
    eprintln!(
        "editroom-magic: exporting {} ({} clips) …",
        export_path.display(),
        project.clips.len()
    );
    let report = match job.wait() {
        Ok(report) => report.clone(),
        Err(error) => {
            drop(editor);
            if cleanup_room {
                let _ = std::fs::remove_file(&room_path);
            }
            return Err(MagicError::Export(error.to_string()));
        }
    };
    drop(editor);
    if cleanup_room {
        let _ = std::fs::remove_file(&room_path);
    }
    eprintln!(
        "editroom-magic: exported {} ({:.2}s)",
        export_path.display(),
        report.elapsed.as_secs_f64()
    );
    Ok(export_summary(&report, export_path))
}

fn temp_room_beside(export_path: &Path) -> PathBuf {
    let folder = export_path.parent().unwrap_or_else(|| Path::new("."));
    let name = export_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export.mp4".to_string());
    folder.join(format!(
        ".{name}.{}.editroom-magic.room",
        std::process::id()
    ))
}

fn print_providers(settings: &ProviderSettings, json_output: bool) -> Result<()> {
    let providers = settings.available();
    if json_output {
        print_json(&json!({ "providers": providers }));
        return Ok(());
    }
    println!(
        "providers (privacy: remote endpoints are off by default; keys come from the environment only):"
    );
    for info in providers {
        let status = if info.available {
            "available".to_string()
        } else {
            format!(
                "off — {}",
                info.unavailable_reason
                    .as_deref()
                    .unwrap_or("not configured")
            )
        };
        println!("- {} [{}] {}", info.name, status, info.note);
    }
    Ok(())
}

fn print_human(plan: &MagicPlan, project: Option<&Project>, mode: &str, extra: &[String]) {
    let preview = plan.preview(project);
    if !preview.is_empty() {
        print!("{preview}");
    }
    println!("{mode}");
    for line in extra {
        println!("{line}");
    }
}

fn run_inner(args: &[String]) -> Result<()> {
    let parsed = parse_args(args)?;
    if parsed.help {
        println!("{USAGE}");
        return Ok(());
    }
    let settings = settings_for(&parsed);
    if parsed.providers {
        return print_providers(&settings, parsed.json);
    }
    let Some(open_path) = parsed.open.clone() else {
        return Err(MagicError::Usage(
            "--open <project.room> is required (or --providers / --help)".to_string(),
        ));
    };
    // The CLI takes relative paths from its process cwd; resolve them here
    // because `Editor::open` refuses relative paths (issue 41).
    let open_path = std::path::absolute(&open_path)?;
    let mut project = Project::load(&open_path)?;
    if let Some(folder) = open_path.parent() {
        project.resolve_moved_media(folder);
    }
    let Some(prompt) = parsed.prompt.clone() else {
        let Some(export_path) = parsed.export.clone() else {
            return Err(MagicError::Usage(
                "--prompt is required (or --providers / --export for an export-only run)"
                    .to_string(),
            ));
        };
        if parsed.save.is_some() {
            return Err(MagicError::Usage(
                "--save needs --prompt and --apply".to_string(),
            ));
        }
        let mut editor = Editor::open(&open_path)?;
        apply_project_loudness(&mut editor, &project);
        let options = composed_export_options(&editor, parsed.overwrite)?;
        let job = editor.start_composed_export(export_path.clone(), options)?;
        eprintln!("editroom-magic: exporting {} …", export_path.display());
        let report = match job.wait() {
            Ok(report) => report.clone(),
            Err(error) => return Err(MagicError::Export(error.to_string())),
        };
        let summary = export_summary(&report, &export_path);
        if parsed.json {
            print_json(&json!({ "mode": "export", "export": summary }));
        } else {
            println!("exported {}", export_path.display());
        }
        return Ok(());
    };

    let provider_name = parsed
        .provider
        .clone()
        .unwrap_or_else(|| "local".to_string());
    let provider = settings.build(&provider_name)?;
    let context = MagicContext::from_project(
        project.clone(),
        &prompt,
        parsed.playhead,
        parsed.select.clone(),
    );
    let mut plan = provider.plan(&prompt, &context)?;
    plan.prompt = Some(prompt.clone());
    plan.choreograph()?;

    if !parsed.apply {
        let preview_lines: Vec<String> = plan
            .preview(Some(&project))
            .lines()
            .map(str::to_string)
            .collect();
        if parsed.json {
            print_json(&json!({
                "mode": "dry-run",
                "provider": provider_name,
                "prompt": prompt,
                "steps": plan_steps_json(&plan, Some(&project)),
                "preview": preview_lines,
                "changed": false,
            }));
        } else {
            print_human(
                &plan,
                Some(&project),
                &format!(
                    "dry run: {} step(s), provider {provider_name}; nothing was changed",
                    plan.steps.len()
                ),
                &[],
            );
        }
        return Ok(());
    }

    let mut doc = project.clone();
    let mut history = History::new();
    let label = plan.undo_label(&prompt);
    let draft_report = apply_plan_with_history(&mut doc, &mut history, &plan, &label)?;
    let mut saved: Option<String> = None;
    if let Some(save_path) = &parsed.save {
        save_project_atomic(&doc, save_path)?;
        saved = Some(save_path.display().to_string());
    }
    let mut export_info: Option<Value> = None;
    if let Some(export_path) = &parsed.export {
        let (room_path, cleanup) = match &parsed.save {
            Some(save_path) => (save_path.clone(), false),
            None => (temp_room_beside(export_path), true),
        };
        export_info = Some(run_export(
            &doc,
            &room_path,
            export_path,
            parsed.overwrite,
            cleanup,
        )?);
    }
    // Only a completed apply run is recorded in the prompt history; a dry
    // run has no side effects at all.
    if !parsed.no_history
        && editroom_settings::Settings::current()
            .bool(editroom_settings::keys::magic::HISTORY_ENABLED)
    {
        let path = parsed
            .history_file
            .clone()
            .unwrap_or_else(MagicHistory::default_path);
        if let Err(error) = MagicHistory::record(&path, &prompt, &provider_name) {
            eprintln!("editroom-magic: warning: {error}");
        }
    }
    if parsed.json {
        print_json(&json!({
            "mode": "apply",
            "provider": provider_name,
            "prompt": prompt,
            "changed": draft_report.changed,
            "undo": {
                "label": draft_report.undo_label,
                "steps": draft_report.undo_steps,
            },
            "steps": plan_steps_json(&plan, Some(&project)),
            "preview": plan.preview(Some(&project)).lines().collect::<Vec<_>>(),
            "saved": saved,
            "export": export_info,
            "project": project_summary(&doc),
        }));
    } else {
        let mut extra: Vec<String> = Vec::new();
        if draft_report.changed {
            extra.push(format!(
                "applied {} step(s) as one undo step (label: {})",
                plan.steps.len(),
                draft_report.undo_label
            ));
        } else {
            extra.push("the plan changed nothing".to_string());
        }
        if let Some(saved) = &saved {
            extra.push(format!("saved {saved}"));
        }
        if let Some(export) = &export_info
            && let Some(path) = export.get("path").and_then(Value::as_str)
        {
            extra.push(format!("exported {path}"));
        }
        let mode = if saved.is_some() || export_info.is_some() {
            "applied"
        } else {
            "planned (nothing was written)"
        };
        print_human(&plan, Some(&project), mode, &extra);
    }
    Ok(())
}

/// Runs the CLI and returns the process exit code: 0 ok, 1 runtime error,
/// 2 usage error. Errors and logs go to stderr; stdout stays clean.
pub fn run(args: Vec<String>) -> i32 {
    match run_inner(&args) {
        Ok(()) => 0,
        Err(MagicError::Usage(message)) => {
            eprintln!("editroom-magic: {message}");
            eprintln!("run `editroom-magic --help` for usage");
            2
        }
        Err(error) => {
            eprintln!("editroom-magic: {error}");
            1
        }
    }
}

/// Unused import guard: `ClipKind` and `MediaKind` are referenced through
/// JSON summaries only where the compiler can see them.
#[allow(dead_code)]
fn _kinds() -> (ClipKind, MediaKind) {
    (ClipKind::Video, MediaKind::Video)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_args_reads_the_documented_flags() {
        let parsed = parse_args(&args(&[
            "--open",
            "a.room",
            "--prompt",
            "cut to 10 seconds",
            "--apply",
            "--save",
            "b.room",
            "--export",
            "b.mp4",
            "--provider",
            "local",
            "--json",
            "--playhead",
            "2.5",
            "--select",
            "aaaaaaaa-0000-4000-8000-000000000001",
            "--model",
            "m",
            "--base-url",
            "http://127.0.0.1:9",
            "--timeout",
            "5",
            "--overwrite",
        ]))
        .expect("parses");
        assert_eq!(parsed.open.as_deref(), Some(Path::new("a.room")));
        assert_eq!(parsed.prompt.as_deref(), Some("cut to 10 seconds"));
        assert!(parsed.apply && !parsed.dry_run);
        assert_eq!(parsed.save.as_deref(), Some(Path::new("b.room")));
        assert_eq!(parsed.export.as_deref(), Some(Path::new("b.mp4")));
        assert_eq!(parsed.provider.as_deref(), Some("local"));
        assert!(parsed.json && parsed.overwrite);
        assert_eq!(parsed.playhead, 2.5);
        assert_eq!(parsed.select.len(), 1);
        assert_eq!(parsed.timeout, Some(5));
    }

    #[test]
    fn contradicting_or_incomplete_flags_are_usage_errors() {
        assert!(matches!(
            parse_args(&args(&["--dry-run", "--apply"])),
            Err(MagicError::Usage(_))
        ));
        assert!(matches!(
            parse_args(&args(&[
                "--open",
                "a.room",
                "--prompt",
                "x",
                "--dry-run",
                "--save",
                "b"
            ])),
            Err(MagicError::Usage(_))
        ));
        assert!(matches!(
            parse_args(&args(&["--bogus"])),
            Err(MagicError::Usage(_))
        ));
        assert!(matches!(
            parse_args(&args(&["--playhead", "abc"])),
            Err(MagicError::Usage(_))
        ));
    }

    #[test]
    fn apply_needs_save_or_export() {
        let error = parse_args(&args(&["--open", "a.room", "--prompt", "x", "--apply"]))
            .expect_err("apply without save/export");
        assert!(matches!(error, MagicError::Usage(_)), "{error:?}");
        assert!(error.to_string().contains("--save"));
        // With either output it parses.
        assert!(
            parse_args(&args(&[
                "--open", "a.room", "--prompt", "x", "--apply", "--save", "b.room"
            ]))
            .is_ok()
        );
        assert!(
            parse_args(&args(&[
                "--open", "a.room", "--prompt", "x", "--apply", "--export", "b.mp4"
            ]))
            .is_ok()
        );
    }

    #[test]
    fn providers_list_has_local_and_keeps_remote_off_by_default() {
        let settings = ProviderSettings::default();
        let providers = settings.available();
        assert!(providers.iter().any(|p| p.name == "local" && p.available));
        assert!(
            providers
                .iter()
                .any(|p| p.name == "openai-compat" && !p.available)
        );
        assert!(
            providers
                .iter()
                .any(|p| p.name == "anthropic-compat" && !p.available)
        );
    }
}
