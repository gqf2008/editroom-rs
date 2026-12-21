//! The scriptable command line over `editroom_editor::Editor`: headless
//! `--export` runs, and the edit options (`--import`, `--append`,
//! `--select`, `--split`, `--marker`, `--trim`, `--save`) applied both to a
//! headless run and when opening the window with a project.
//!
//! Order of the edit options (the same in a headless run and in the window):
//! open/new → import → append → select → split → marker → trim → save. The
//! clip indices of `--select` and `--trim` are 0-based positions in the
//! timeline's clip list **at the step where they apply**: `--select` before
//! `--split` (so a split can be aimed at a chosen clip), `--trim` after it.
//!
//! Every error is reported on stderr; stdout stays clean.

use std::path::{Path, PathBuf};
use std::time::Duration;

use editroom_editor::{ComposedExportOptions, Edge, Editor, TimelineTarget};

use crate::capture::{Args, TrimSide};

/// Builds an `Editor` from the project flags and applies the scripted edits.
///
/// `--open` opens an existing `.room` / `.cutplay` file; otherwise the
/// session starts from `Editor::empty()` (`--new`, `--import`, …).
pub fn build_editor(args: &Args) -> Result<Editor, String> {
    let mut editor = match &args.open {
        Some(path) => {
            // CLI `--open` keeps cwd semantics: resolve the relative path
            // here and print the resolved absolute path, as `--save` does.
            let resolved = resolve_from_cwd(path)
                .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
            eprintln!("editroom-app: opening {}", resolved.display());
            Editor::open(&resolved)
                .map_err(|error| format!("cannot open {}: {error}", resolved.display()))?
        }
        None => Editor::empty(),
    };
    apply_actions(&mut editor, args)?;
    Ok(editor)
}

/// Applies the scripted edits of `args` to `editor`, in the documented
/// order. Stops at the first failure with a readable message.
pub fn apply_actions(editor: &mut Editor, args: &Args) -> Result<(), String> {
    let mut imported = Vec::new();
    if !args.imports.is_empty() {
        let outcome = editor.import(&args.imports);
        if !outcome.failed.is_empty() {
            for (path, error) in &outcome.failed {
                eprintln!("editroom-app: import failed {}: {error}", path.display());
            }
            let mut msg = format!("{} file(s) could not be imported:", outcome.failed.len());
            for (path, error) in &outcome.failed {
                msg.push_str(&format!("\n  {}: {error}", path.display()));
            }
            return Err(msg);
        }
        imported = outcome.added;
    }
    if args.append {
        if imported.is_empty() {
            eprintln!("editroom-app: --append: nothing was imported, timeline unchanged");
        } else {
            editor
                .append_to_timeline(&imported, TimelineTarget::default())
                .map_err(|error| format!("append: {error}"))?;
        }
    }
    let mut selection = Vec::new();
    if let Some(index) = args.select {
        let clips = editor.timeline_snapshot().clips;
        let clip = clips
            .get(index)
            .ok_or_else(|| format!("--select {index}: the timeline has {} clip(s)", clips.len()))?;
        selection = vec![clip.id];
    }
    if let Some(at) = args.split {
        editor
            .split_at(at, &selection)
            .map_err(|error| format!("split at {at}: {error}"))?;
    }
    for (at, name) in &args.markers {
        editor
            .add_marker(*at, name.clone())
            .map_err(|error| format!("marker at {at}: {error}"))?;
    }
    if let Some(trim) = &args.trim {
        let clips = editor.timeline_snapshot().clips;
        let clip = clips.get(trim.clip).ok_or_else(|| {
            format!(
                "--trim {}: the timeline has {} clip(s)",
                trim.clip,
                clips.len()
            )
        })?;
        let edge = match trim.edge {
            TrimSide::Head => Edge::Head,
            TrimSide::Tail => Edge::Tail,
        };
        // Trim the clip together with its linked group (the picture and its
        // own sound, or the pieces of a trimmed linked pair) by one shared
        // delta, exactly like the GUI's trim_group: trimming only one half
        // left the linked audio longer than the video.
        let mut group = vec![clip.id];
        if let Some(link) = clip.link {
            for other in &clips {
                if other.id != clip.id && other.link == Some(link) {
                    group.push(other.id);
                }
            }
        }
        editor
            .trim_group(&group, edge, trim.to)
            .map_err(|error| format!("trim clip {}: {error}", trim.clip))?;
    }
    if let Some(path) = &args.save {
        // CLI `--save` keeps cwd semantics (as `--open` does): relative
        // paths resolve against the process cwd before `Editor::save`,
        // unlike the Save As dialog's project-folder / HOME rule (issue 30).
        let resolved = resolve_from_cwd(path)?;
        editor
            .save(&resolved)
            .map_err(|error| format!("save {}: {error}", resolved.display()))?;
        eprintln!("editroom-app: saved {}", resolved.display());
    }
    Ok(())
}

/// Resolves a CLI `--open`/`--save` / script `open`/`save` path: relative
/// paths are taken from the process cwd, not the app dialog rules.
pub(crate) fn resolve_from_cwd(path: &Path) -> Result<PathBuf, String> {
    let cwd = std::env::current_dir()
        .map_err(|error| format!("cannot read the current directory: {error}"))?;
    Ok(resolve_against_cwd(&cwd, path))
}

/// Pure core of [`resolve_from_cwd`]: absolute paths stay; relative paths
/// are joined to `cwd`. `cwd` is passed so the rule is unit-testable.
fn resolve_against_cwd(cwd: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// The caption blocks for a headless `--export`: when the project has a
/// visible caption track, the shared caption pipeline (transcripts from the
/// analysis cache, or a fresh local whisper run when a provider is
/// available; `analysis.*` settings) laid out by `CaptionLayout::blocks`.
/// `None` for no track, a hidden track, or no transcript words — the export
/// then stays on the simple plan path and draws no captions (the same
/// "no transcripts, no captions" behaviour as the app and MCP exports).
fn export_caption_blocks(editor: &Editor) -> Option<Vec<editroom_project::CaptionBlock>> {
    let project = editor.project();
    let track = project.captions.as_ref()?;
    if track.hidden {
        return None;
    }
    let (blocks, unavailable) = editroom_analysis::caption_blocks(project);
    if blocks.is_empty() {
        if let Some(reason) = unavailable {
            eprintln!(
                "editroom-app: captions: transcripts unavailable ({reason}); exporting without captions"
            );
        }
        return None;
    }
    Some(blocks)
}

/// Starts the headless export: the simple plan path normally, and the
/// composed export (the same `RenderSpec::captions` pipeline the app and
/// MCP exports use) when the project has caption blocks to draw. The
/// project's in/out range carries over because the simple plan always
/// clips to it.
fn start_headless_export(
    editor: &mut Editor,
    output: &Path,
    overwrite: bool,
) -> Result<editroom_editor::ExportJob, editroom_editor::EditorError> {
    let Some(blocks) = export_caption_blocks(editor) else {
        return editor.start_export_with(output.to_path_buf(), overwrite);
    };
    let mut options =
        ComposedExportOptions::from_settings(editor.export_settings(), editor.project())?;
    options.overwrite = overwrite;
    let project = editor.project();
    if project.in_point.is_some() || project.out_point.is_some() {
        let start = project.in_point.unwrap_or(0.0).max(0.0);
        let end = project.out_point.unwrap_or_else(|| project.duration());
        options.range = Some((start, end));
    }
    options.caption_blocks = Some(blocks);
    editor.start_composed_export(output.to_path_buf(), options)
}

/// Runs a headless invocation: applies the edits, then -- when `--export` is
/// given -- starts the export, waits for it and reports progress on stderr.
/// Returns the process exit code: 0 on success, 1 on any failure.
pub fn run_headless(args: &Args) -> i32 {
    let mut editor = match build_editor(args) {
        Ok(editor) => editor,
        Err(error) => {
            eprintln!("editroom-app: {error}");
            return 1;
        }
    };
    let Some(output) = &args.export else {
        return 0;
    };
    let job = match start_headless_export(&mut editor, output, args.overwrite) {
        Ok(job) => job,
        Err(error) => {
            eprintln!("editroom-app: export failed to start: {error}");
            return 1;
        }
    };
    let mut last_permille = i32::MIN;
    loop {
        let permille = (job.progress() * 1000.0).round() as i32;
        if permille != last_permille {
            last_permille = permille;
            eprintln!("editroom-app: export {:3}%", permille / 10);
        }
        if job.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    match job.result() {
        Some(Ok(report)) => {
            eprintln!(
                "editroom-app: exported {} ({:?} strategy, {:.2}s)",
                output.display(),
                report.strategy,
                report.elapsed.as_secs_f64()
            );
            0
        }
        Some(Err(error)) => {
            eprintln!("editroom-app: export failed: {error}");
            1
        }
        None => {
            eprintln!("editroom-app: export finished without a result");
            1
        }
    }
}

/// The default export path for a project: `~/Movies/<title>.mp4` when the
/// project has no file yet, else `<project folder>/<title>.mp4`. The home
/// directory is the platform's (`$HOME` on Unix, `%USERPROFILE%` on Windows).
pub fn default_export_path(project_path: Option<&Path>, title: &str) -> PathBuf {
    let folder = match project_path.and_then(Path::parent) {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => default_export_folder(editroom_magic::history::home_dir().as_deref()),
    };
    let safe: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = if safe.trim().is_empty() {
        "Untitled".to_string()
    } else {
        safe
    };
    folder.join(format!("{stem}.mp4"))
}

/// `~/Movies` — the folder [`default_export_path`] uses for a project that
/// has not been saved yet; `./Movies` when no home directory is known.
fn default_export_folder(home: Option<&Path>) -> PathBuf {
    home.map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Movies")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend as _;
    use editroom_editor::is_project_file;
    use std::process::Command;

    fn scratch_dir(name: &str) -> PathBuf {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-app-tests").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn have_ffmpeg() -> bool {
        Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_ok_and(|out| out.status.success())
    }

    /// Generates a short synthetic video (with sound) with ffmpeg; returns
    /// false when ffmpeg cannot make it (the tests skip then).
    fn gen_video(dir: &Path, name: &str, seconds: f64) -> Option<PathBuf> {
        let out = dir.join(name);
        let status = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error"])
            .args(["-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size=160x90:rate=30:duration={seconds}"))
            .args(["-f", "lavfi", "-i"])
            .arg(format!("sine=frequency=440:duration={seconds}"))
            .args([
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-preset",
                "ultrafast",
            ])
            .args(["-c:a", "aac", "-shortest"])
            .arg(&out)
            .status()
            .ok()?;
        status.success().then_some(out)
    }

    fn gen_audio(dir: &Path, name: &str, seconds: f64) -> Option<PathBuf> {
        let out = dir.join(name);
        let status = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error"])
            .args(["-f", "lavfi", "-i"])
            .arg(format!("sine=frequency=220:duration={seconds}"))
            .args(["-c:a", "aac", "-b:a", "64k"])
            .arg(&out)
            .status()
            .ok()?;
        status.success().then_some(out)
    }

    #[test]
    fn empty_project_maps_to_an_empty_workspace() {
        let mut backend = crate::backend::EditorBackend::new(Editor::empty());
        let view = backend.snapshot();
        assert!(view.editable);
        assert!(view.empty);
        assert_eq!(view.project_name, "Untitled");
        assert!(view.saved);
        assert!(view.ready);
        assert_eq!(view.decode_failures, 0);
        assert!(view.library.is_empty());
        assert!(view.timeline.clips.is_empty());
        assert_eq!(view.transport.duration, 0.0);
        assert_eq!(view.transport.position, 0.0);
        // Project::new has two video tracks and two audio tracks.
        let labels: Vec<&str> = view
            .timeline
            .tracks
            .iter()
            .map(|t| t.label.as_str())
            .collect();
        assert_eq!(labels, ["V2", "V1", "A1", "A2"]);
        backend.shutdown();
    }

    #[test]
    fn scripted_cli_chain_round_trips_a_project_and_exports() {
        if !have_ffmpeg() {
            eprintln!("SKIPPED: no ffmpeg on this machine");
            return;
        }
        let dir = scratch_dir("cli-chain");
        let Some(video) = gen_video(&dir, "clip-a.mp4", 2.0) else {
            eprintln!("SKIPPED: ffmpeg could not encode the test clip");
            return;
        };
        let Some(audio) = gen_audio(&dir, "music.m4a", 1.5) else {
            eprintln!("SKIPPED: ffmpeg could not encode the test audio");
            return;
        };
        let room = dir.join("cut.room");
        let out = dir.join("out.mp4");

        // The headless run is exactly what `--export` invokes: import two
        // files, append them to V1/A1, split at 0.8 s, mark 1.0 s, trim the
        // first clip's tail to 0.5 s, save the .room and export the mp4.
        let args = Args {
            imports: vec![video.clone(), audio.clone()],
            append: true,
            split: Some(0.8),
            markers: vec![(1.0, "Intro".into())],
            trim: Some(crate::capture::TrimSpec {
                clip: 0,
                edge: TrimSide::Tail,
                to: 0.5,
            }),
            save: Some(room.clone()),
            export: Some(out.clone()),
            ..Default::default()
        };
        let code = run_headless(&args);
        assert_eq!(code, 0, "headless chain exit code");
        assert!(room.is_file(), "the .room file was written");
        assert!(is_project_file(&room));
        assert!(out.is_file(), "the export exists");

        // The export probes as a playable video of the project's format
        // (Editor::empty is 1920×1080 at 30 fps).
        let info = editroom_media::probe(&out).expect("ffprobe reads the export");
        let video_info = info.video.expect("export has a video stream");
        assert_eq!((video_info.width, video_info.height), (1920, 1080));
        assert!(info.audio.is_some(), "export keeps the audio stream");
        assert!(info.duration.as_secs_f64() > 0.5, "export has duration");

        // Re-opening the saved project reads back clips, mark, trim and the
        // trimmed duration (the split produced two V1 pieces plus A1 links).
        let reopened = Editor::open(&room).expect("reopen the .room");
        let snap = reopened.timeline_snapshot();
        assert_eq!(snap.markers.len(), 1);
        assert_eq!(snap.markers[0].name, "Intro");
        assert!((snap.markers[0].time - 1.0).abs() < 0.2);
        assert!(snap.clips.len() >= 3, "split left more than one clip");
        let first_video = snap
            .clips
            .iter()
            .find(|c| c.kind == editroom_project::ClipKind::Video)
            .expect("a video clip");
        assert!(
            (first_video.duration - 0.5).abs() < 1e-6,
            "trim applied: {}",
            first_video.duration
        );
        // The linked audio piece moved by the same delta: both halves of the
        // trimmed linked pair end together (no audio-only tail / hole).
        if let Some(link) = first_video.link {
            let linked: Vec<_> = snap
                .clips
                .iter()
                .filter(|clip| clip.link == Some(link))
                .collect();
            assert!(
                linked.len() >= 2,
                "the split kept the first clip and its linked partner"
            );
            for clip in &linked {
                assert!(
                    (clip.start - first_video.start).abs() < 1e-6
                        && (clip.end() - first_video.end()).abs() < 1e-6,
                    "linked clip {:?} {}..{} does not match the trimmed video {}..{}",
                    clip.kind,
                    clip.start,
                    clip.end(),
                    first_video.start,
                    first_video.end()
                );
            }
        }
        // Every linked group on the reopened timeline stays time-aligned
        // after split + trim (split created linked right-hand pieces too).
        for a in &snap.clips {
            if let Some(link) = a.link {
                for b in snap.clips.iter().filter(|b| b.link == Some(link)) {
                    assert!(
                        (a.start - b.start).abs() < 1e-6 && (a.end() - b.end()).abs() < 1e-6,
                        "linked group {link:?} drifted: {:?} {}..{} vs {:?} {}..{}",
                        a.kind,
                        a.start,
                        a.end(),
                        b.kind,
                        b.start,
                        b.end()
                    );
                }
            }
        }

        // The backend maps the reopened project onto the window's view
        // models: library items, tracks, clips on V1/A1, markers, title.
        let mut backend = crate::backend::EditorBackend::new(reopened);
        // Poll until the background jobs (thumbnails, filmstrips, waveforms,
        // the still frame) have settled: each snapshot() polls the inbox
        // without blocking.
        let mut view = backend.snapshot();
        for _ in 0..400 {
            let visuals_done = view.timeline.clips.iter().all(|clip| match clip.kind {
                crate::view_model::ClipKind::Video => clip.film_tiles.is_some(),
                _ => true,
            }) && view
                .timeline
                .clips
                .iter()
                .all(|clip| clip.waveform.is_some())
                && view
                    .library
                    .iter()
                    .filter(|item| !item.audio_only)
                    .all(|item| item.thumb.is_some());
            if view.ready && visuals_done {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
            view = backend.snapshot();
        }
        assert!(
            view.ready,
            "the backend reports ready once its jobs settled"
        );
        assert!(
            view.timeline
                .clips
                .iter()
                .filter(|clip| clip.kind == crate::view_model::ClipKind::Video)
                .all(|clip| clip.film_tiles.is_some()),
            "every video clip has its filmstrip"
        );
        assert!(
            view.timeline
                .clips
                .iter()
                .all(|clip| clip.waveform.is_some()),
            "every clip with sound has its waveform"
        );
        assert!(
            view.library
                .iter()
                .filter(|item| !item.audio_only)
                .all(|item| item.thumb.is_some()),
            "every visual library item has a poster"
        );
        assert!(
            view.transport.frame.is_some(),
            "the still frame at the playhead arrived"
        );
        // Real metadata on the library items: duration, pixels, poster.
        let video_item = view
            .library
            .iter()
            .find(|item| item.name == "clip-a")
            .unwrap();
        assert!((video_item.duration - 2.0).abs() < 0.1);
        assert_eq!((video_item.width, video_item.height), (160, 90));
        let audio_item = view
            .library
            .iter()
            .find(|item| item.name == "music")
            .unwrap();
        assert!(audio_item.audio_only);
        assert_eq!((audio_item.width, audio_item.height), (0, 0));
        assert!(audio_item.thumb.is_none());
        assert!(view.editable);
        assert_eq!(view.project_name, "cut");
        assert!(view.saved);
        assert!(!view.empty);
        assert_eq!(view.library.len(), 2, "both imported assets are listed");
        assert_eq!(view.timeline.clips.len(), snap.clips.len());
        assert!(
            view.timeline
                .clips
                .iter()
                .any(|c| c.track == 1 && c.kind == crate::view_model::ClipKind::Video),
            "a video clip on V1: {:?}",
            view.timeline
                .clips
                .iter()
                .map(|c| (c.track, c.name.clone(), c.start, c.duration))
                .collect::<Vec<_>>()
        );
        assert!(
            view.timeline
                .clips
                .iter()
                .any(|c| c.track == 2 && c.kind == crate::view_model::ClipKind::Audio)
        );
        assert_eq!(view.timeline.markers.len(), 1);
        assert_eq!(view.timeline.markers[0].name, "Intro");
        assert!((view.transport.duration - snap.duration).abs() < 1e-6);

        // Deleting the click-selected marker removes it as one undo step.
        backend
            .delete_marker(snap.markers[0].id)
            .expect("delete marker");
        let view = backend.snapshot();
        assert!(view.timeline.markers.is_empty());
        backend.shutdown();

        // The scripted flags round trip through the same parser used by the
        // binary: `--open` + `--export` alone re-exports the project.
        let args2 = Args {
            open: Some(room.clone()),
            export: Some(dir.join("out2.mp4")),
            ..Default::default()
        };
        assert_eq!(run_headless(&args2), 0);
        assert!(dir.join("out2.mp4").is_file());

        // An existing export target is refused without --overwrite and left
        // untouched; --overwrite replaces it.
        let before = std::fs::read(dir.join("out2.mp4")).expect("first export bytes");
        let refused = Args {
            overwrite: false,
            ..args2.clone()
        };
        assert_ne!(
            run_headless(&refused),
            0,
            "existing target needs --overwrite"
        );
        assert_eq!(
            std::fs::read(dir.join("out2.mp4")).expect("bytes after refusal"),
            before,
            "the refused export did not touch the existing file"
        );
        let allowed = Args {
            overwrite: true,
            ..args2.clone()
        };
        assert_eq!(run_headless(&allowed), 0, "--overwrite replaces the target");
        assert!(dir.join("out2.mp4").is_file());

        // The exporter refuses to overwrite the project file or a source
        // media file even with --overwrite.
        let room_bytes = std::fs::read(&room).expect("room bytes");
        let over_project = Args {
            open: Some(room.clone()),
            export: Some(room.clone()),
            overwrite: true,
            ..Default::default()
        };
        assert_ne!(
            run_headless(&over_project),
            0,
            "exporting over the project file is refused"
        );
        assert_eq!(
            std::fs::read(&room).expect("room bytes after refusal"),
            room_bytes
        );
        let clip_bytes = std::fs::read(&video).expect("clip bytes");
        let over_asset = Args {
            open: Some(room.clone()),
            export: Some(video.clone()),
            overwrite: true,
            ..Default::default()
        };
        assert_ne!(
            run_headless(&over_asset),
            0,
            "exporting over a source asset is refused"
        );
        assert_eq!(
            std::fs::read(&video).expect("clip bytes after refusal"),
            clip_bytes
        );
    }
    #[test]
    fn default_export_path_uses_the_project_folder_or_the_home_movies_folder() {
        // A saved project exports next to its project file.
        let saved = default_export_path(Some(Path::new("/work/demo.room")), "Cut 1");
        assert_eq!(saved, PathBuf::from("/work/Cut 1.mp4"));
        // A project without a folder part falls back to ~/Movies.
        assert_eq!(
            default_export_folder(Some(Path::new("/home/u"))),
            PathBuf::from("/home/u/Movies")
        );
        assert_eq!(
            default_export_folder(None),
            PathBuf::from("./Movies"),
            "no home directory: the working directory"
        );
        // Unsafe characters in the title are replaced; the folder is Movies.
        let unsaved = default_export_path(None, "a:b?c");
        assert_eq!(
            unsaved.file_name().and_then(|n| n.to_str()),
            Some("a_b_c.mp4")
        );
        assert!(
            unsaved.ends_with("Movies/a_b_c.mp4"),
            "{}",
            unsaved.display()
        );
    }

    #[test]
    fn cli_save_relative_paths_resolve_from_the_process_cwd() {
        let cwd = Path::new("/a/cwd");
        assert_eq!(
            resolve_against_cwd(cwd, Path::new("rel.room")),
            PathBuf::from("/a/cwd/rel.room")
        );
        assert_eq!(
            resolve_against_cwd(cwd, Path::new("sub/../rel.room")),
            PathBuf::from("/a/cwd/sub/../rel.room"),
            "the OS resolves `..` later; the base is the cwd"
        );
        let absolute = Path::new("/elsewhere/out.room");
        assert_eq!(resolve_against_cwd(cwd, absolute), absolute);
        // A real relative `--save` through `apply_actions`: the file lands
        // under the actual cwd, not beside the open project's file or HOME.
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base
            .join("editroom-app-tests")
            .join(format!("cli-relative-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let actual_cwd = std::env::current_dir().expect("cwd");
        // A path relative to the process cwd that names a scratch file.
        let target = dir.join("rel-cli.room");
        let relative = relative_path_between(&actual_cwd, &target);
        assert!(relative.is_relative(), "{relative:?}");
        let args = Args {
            save: Some(relative.clone()),
            ..Default::default()
        };
        let mut editor = Editor::empty();
        apply_actions(&mut editor, &args).expect("relative --save");
        assert!(target.is_file(), "saved at cwd-relative path {target:?}");
        let saved_path = editor.project_path().expect("project path");
        assert!(
            saved_path.is_absolute(),
            "the project path is absolute: {saved_path:?}"
        );
        assert!(
            saved_path.starts_with(&actual_cwd),
            "resolved from the process cwd ({actual_cwd:?}): {saved_path:?}"
        );
        assert_eq!(
            std::fs::canonicalize(saved_path).expect("canonical saved"),
            std::fs::canonicalize(&target).expect("canonical target"),
            "same file as the cwd-relative path"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_open_relative_paths_resolve_from_the_process_cwd() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base
            .join("editroom-app-tests")
            .join(format!("cli-relative-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let room = dir.join("rel-open.room");
        Editor::empty().save(&room).expect("save scratch room");
        let actual_cwd = std::env::current_dir().expect("cwd");
        let relative = relative_path_between(&actual_cwd, &room);
        assert!(relative.is_relative(), "{relative:?}");
        let args = Args {
            open: Some(relative.clone()),
            ..Default::default()
        };
        let opened = build_editor(&args).expect("relative --open resolves from cwd");
        let opened_path = opened.project_path().expect("project path");
        assert!(opened_path.is_absolute(), "{opened_path:?}");
        assert_eq!(
            std::fs::canonicalize(opened_path).expect("canonical opened"),
            std::fs::canonicalize(&room).expect("canonical room"),
            "--open resolved relative to the process cwd ({actual_cwd:?})"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Lexical relative path from `from` to `to` (both absolute).
    fn relative_path_between(from: &Path, to: &Path) -> PathBuf {
        let from: Vec<_> = from.components().collect();
        let to: Vec<_> = to.components().collect();
        let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
        let mut out = PathBuf::new();
        for _ in shared..from.len() {
            out.push("..");
        }
        for part in &to[shared..] {
            out.push(part.as_os_str());
        }
        out
    }
}
