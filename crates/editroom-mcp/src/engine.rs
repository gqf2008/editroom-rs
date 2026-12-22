//! The tool engine: one headless `Editor`, the server's playhead/export
//! state, and every tool handler.
//!
//! Handlers use only the public `editroom_editor::Editor` /
//! `editroom_project::Project` APIs. Where the editor core has no operation
//! yet (moving, grades, transitions, speed, text, freeze, duplicate, detach
//! audio, fades, track label/gain, source offsets on add) the tool validates
//! its arguments and answers with a clear `unsupported` error naming the
//! missing capability — those are listed for core-parity in the report.

use std::cmp::Ordering as CmpOrdering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use editroom_editor::commands::{CommandContext, commands};
use editroom_editor::{ComposedExportOptions, Edge, Editor, MarkerId, TrackSwitch};
use editroom_project::effects::{AxisMove, BlendMode, HueRange, ZoomMode, ZoomMove};
use editroom_project::{
    AssetId, CaptionBlock, CaptionStyle, CaptionTrack, ChromaKey, Clip, ClipId, ClipKind, ClipMask,
    ClipTransform, Equalizer, EqualizerPreset, ExportCodec, ExportFormat, ExportQuality,
    ExportSettings, ExportShape, FadeCurve, FilmGrain, HueSaturation, LevelsAdjust, MIN_CLIP,
    Marker, MarkerTint, MediaAsset, MediaKind, Project, Rgba, TextOutline, TextShadow, Track,
    TrackId, TrackKind, Transition, TransitionKind,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::protocol::ToolError;
use crate::server::InitialProject;
use crate::util::{absolute, expand_tilde, paths_equal, round3, uuid_string};
use crate::worker::WorkerHandler;

/// A tiny helper so the match arms read like `ToolError::new("...")`.
impl ToolError {
    fn missing(key: &str) -> ToolError {
        ToolError::new(format!("missing required argument `{key}`"))
    }
}

fn unsupported(tool: &str, detail: &str) -> ToolError {
    ToolError::new(format!("{tool} is unsupported in this build: {detail}"))
}

/// The state one server owns (on the worker thread for HTTP, inline for stdio).
pub(crate) struct Engine {
    editor: Editor,
    playhead: f64,
    playing: bool,
    exports: Vec<Value>,
    auto_save: Option<PathBuf>,
    /// Set by the worker when the server is shutting down: long calls (the
    /// export wait loop) notice it and cancel.
    shutdown: Arc<AtomicBool>,
}

impl Engine {
    /// Builds the engine: an empty project or one opened from disk, plus the
    /// optional auto-save path (`--save`).
    pub(crate) fn new(
        project: InitialProject,
        auto_save: Option<PathBuf>,
    ) -> Result<Engine, String> {
        let editor = match project {
            InitialProject::New => Editor::empty(),
            InitialProject::Open(path) => {
                let resolved = absolute(&path)?;
                Editor::open(&resolved)
                    .map_err(|error| format!("cannot open project {}: {error}", path.display()))?
            }
        };
        let auto_save = match auto_save {
            Some(path) => {
                let resolved = absolute(&path)?;
                if !editroom_editor::is_project_file(&resolved) {
                    return Err(format!(
                        "the --save path {} must end in .room or .cutplay (a project file)",
                        resolved.display()
                    ));
                }
                if let Ok(meta) = fs::metadata(&resolved)
                    && meta.is_dir()
                {
                    return Err(format!(
                        "the --save path {} is a directory",
                        resolved.display()
                    ));
                }
                Some(resolved)
            }
            None => None,
        };
        Ok(Engine {
            editor,
            playhead: 0.0,
            playing: false,
            exports: Vec::new(),
            auto_save,
            shutdown: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Saves a dirty document on shutdown when `--save` was given; cancels a
    /// still-running export first.
    pub(crate) fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(job) = self.editor.active_export()
            && !job.is_finished()
        {
            job.cancel();
        }
        if self.editor.is_dirty()
            && let Some(path) = self.auto_save.clone()
        {
            if let Err(error) = self.check_save_target(&path, false) {
                eprintln!(
                    "editroom-mcp: refusing to auto-save to {} on shutdown: {}",
                    path.display(),
                    error.message
                );
                return;
            }
            match self.editor.save(&path) {
                Ok(()) => eprintln!(
                    "editroom-mcp: saved the project to {} on shutdown",
                    path.display()
                ),
                Err(error) => eprintln!(
                    "editroom-mcp: could not save the project to {} on shutdown: {error}",
                    path.display()
                ),
            }
        }
    }

    /// Whether the server asked the worker to stop (checked by the export
    /// wait loop).
    fn is_shutting_down(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    /// Validates a save target before `Editor::save` may write it:
    /// - explicit `path` and the `--save` target must be a project file
    ///   (`.room` / `.cutplay`, case-insensitive);
    /// - never a directory, never any library asset (its `path` or
    ///   `playablePath`), never the active export target;
    /// - an explicit path that already exists is refused unless it is the
    ///   project's own file or the `--save` target (so a stray path cannot
    ///   clobber another file or project).
    ///
    /// Comparisons use `paths_equal`, which resolves symlinks, case-folded
    /// volumes and missing targets (see `util::paths_equal`).
    fn check_save_target(&self, target: &Path, explicit: bool) -> Result<(), ToolError> {
        let is_auto_save = self
            .auto_save
            .as_ref()
            .is_some_and(|auto| paths_equal(auto, target));
        if (explicit || is_auto_save) && !editroom_editor::is_project_file(target) {
            return Err(ToolError::new(format!(
                "save path must end in .room or .cutplay (a project file): {}",
                target.display()
            )));
        }
        if let Ok(meta) = fs::metadata(target)
            && meta.is_dir()
        {
            return Err(ToolError::new(format!(
                "cannot save the project to {}: the target is a directory",
                target.display()
            )));
        }
        for asset in &self.project().assets {
            for candidate in [asset.path.as_str(), asset.url()] {
                if paths_equal(target, Path::new(candidate)) {
                    return Err(ToolError::new(format!(
                        "refusing to save the project over media {}: choose a different project path",
                        target.display()
                    )));
                }
            }
        }
        if let Some(job) = self.editor.active_export()
            && paths_equal(target, job.output())
        {
            return Err(ToolError::new(format!(
                "refusing to save the project over the export target {}: choose a different project path",
                target.display()
            )));
        }
        let is_own_file = self
            .editor
            .project_path()
            .is_some_and(|current| paths_equal(target, current));
        if explicit && !is_own_file && !is_auto_save && target.exists() {
            return Err(ToolError::new(format!(
                "refusing to overwrite existing file {}: choose a new path (only the project's own file or the --save target may be overwritten)",
                target.display()
            )));
        }
        Ok(())
    }

    /// Validates an export target against the project file, the library's
    /// media and the `--save` file with normalized comparisons (the editor
    /// core's own export guard is lexical; this closes symlink / case gaps
    /// before `Editor::start_export_with` runs).
    fn check_export_target(&self, target: &Path) -> Result<(), ToolError> {
        if let Some(project) = self.editor.project_path()
            && paths_equal(target, project)
        {
            return Err(ToolError::new(format!(
                "refusing to export over the project file {}: choose a different path",
                target.display()
            )));
        }
        for asset in &self.project().assets {
            for candidate in [asset.path.as_str(), asset.url()] {
                if paths_equal(target, Path::new(candidate)) {
                    return Err(ToolError::new(format!(
                        "refusing to export over media {}: choose a different path",
                        target.display()
                    )));
                }
            }
        }
        if let Some(auto) = &self.auto_save
            && paths_equal(target, auto)
        {
            return Err(ToolError::new(format!(
                "refusing to export over the project's --save file {}: choose a different path",
                target.display()
            )));
        }
        Ok(())
    }

    /// Undoes the `steps` most recent editor steps when a multi-step tool
    /// fails part-way. The document content is restored; the history keeps
    /// the undone steps on its redo stack and the dirty flag stays set
    /// (the public Editor API has no reset for those).
    fn rollback_steps(&mut self, steps: usize) {
        for _ in 0..steps {
            if !self.editor.undo() {
                break;
            }
        }
    }

    fn project(&self) -> &Project {
        self.editor.project()
    }

    fn top_label(&self) -> Option<String> {
        self.editor.history().labels().last().map(str::to_owned)
    }

    /// Runs one editor call, mapping its error to a tool error and recording
    /// the undo label when the document changed.
    fn apply<T>(
        &mut self,
        labels: &mut Vec<String>,
        action: impl FnOnce(&mut Editor) -> Result<T, editroom_editor::EditorError>,
    ) -> Result<T, ToolError> {
        let before = self.editor.revision();
        match action(&mut self.editor) {
            Ok(value) => {
                if self.editor.revision() != before
                    && let Some(label) = self.top_label()
                {
                    labels.push(label);
                }
                Ok(value)
            }
            Err(error) => Err(ToolError::new(error.to_string())),
        }
    }

    /// Records a step for edits whose Editor method returns `()` / bool.
    fn note_step(&self, labels: &mut Vec<String>, before: u64) {
        if self.editor.revision() != before
            && let Some(label) = self.top_label()
        {
            labels.push(label);
        }
    }

    fn summary(&self) -> Value {
        let project = self.project();
        json!({
            "duration": round3(project.duration()),
            "clip_count": project.clips.len(),
            "track_count": project.video_tracks.len() + project.audio_tracks.len(),
            "video_tracks": project.video_tracks.len(),
            "audio_tracks": project.audio_tracks.len(),
            "marker_count": project.markers().len(),
            "dirty": self.editor.is_dirty(),
            "revision": self.editor.revision(),
            "playhead": round3(self.playhead),
        })
    }

    fn range_value(&self) -> Value {
        let project = self.project();
        json!({
            "in": project.in_point.map(round3),
            "out": project.out_point.map(round3),
        })
    }

    fn in_out_value(&self) -> Value {
        let project = self.project();
        if project.in_point.is_none() && project.out_point.is_none() {
            Value::Null
        } else {
            self.range_value()
        }
    }

    fn markers_value(&self) -> Value {
        let markers: Vec<Value> = self.project().markers().iter().map(marker_json).collect();
        json!(markers)
    }

    fn tracks_value(&self) -> Value {
        let project = self.project();
        let mut tracks = Vec::new();
        // Video tracks are drawn highest first (Vn … V1), audio A1 … An.
        for (index, track) in project.video_tracks.iter().enumerate().rev() {
            let mut object = Map::new();
            object.insert("id".into(), json!(uuid_string(track.id)));
            object.insert("name".into(), json!(format!("V{}", index + 1)));
            object.insert("kind".into(), json!("video"));
            object.insert("index".into(), json!(index + 1));
            if let Some(label) = track.name.as_deref().filter(|l| !l.is_empty()) {
                object.insert("label".into(), json!(label));
            }
            object.insert("hidden".into(), json!(track.hidden));
            object.insert("locked".into(), json!(track.locked));
            tracks.push(Value::Object(object));
        }
        for (index, track) in project.audio_tracks.iter().enumerate() {
            let mut object = Map::new();
            object.insert("id".into(), json!(uuid_string(track.id)));
            object.insert("name".into(), json!(format!("A{}", index + 1)));
            object.insert("kind".into(), json!("audio"));
            object.insert("index".into(), json!(index + 1));
            if let Some(label) = track.name.as_deref().filter(|l| !l.is_empty()) {
                object.insert("label".into(), json!(label));
            }
            object.insert("muted".into(), json!(track.muted));
            object.insert("solo".into(), json!(track.solo));
            object.insert("locked".into(), json!(track.locked));
            object.insert("gain_db".into(), json!(round3(track.gain_db)));
            tracks.push(Value::Object(object));
        }
        json!(tracks)
    }

    /// Clips sorted the way the original's `get_project` orders them: by
    /// track name, then start time, with the id as a stable tie-break.
    fn clips_sorted(&self, track_filter: Option<TrackId>) -> Vec<Value> {
        let project = self.project();
        let mut clips: Vec<&Clip> = project
            .clips
            .iter()
            .filter(|clip| track_filter.is_none_or(|track| clip.track_id == track))
            .collect();
        clips.sort_by(|a, b| compare_clips(project, a, b));
        clips
            .into_iter()
            .map(|clip| clip_json(project, clip))
            .collect()
    }

    fn project_value(&self) -> Value {
        let project = self.project();
        json!({
            "name": self.editor.title(),
            "path": self.editor.project_path().map(|p| p.display().to_string()),
            "dirty": self.editor.is_dirty(),
            "revision": self.editor.revision(),
            "sequence": {
                "width": project.width,
                "height": project.height,
                "fps": project.fps,
                "hdr": project.hdr.unwrap_or(false),
                "duration": round3(project.duration()),
            },
            "playhead": round3(self.playhead),
            "tracks": self.tracks_value(),
            "clips": self.clips_sorted(None),
            "markers": self.markers_value(),
            "in_out": self.in_out_value(),
            "media_count": project.assets.len(),
        })
    }

    /// Combines a tool's extra fields with the common edit report.
    fn edit_result(
        &self,
        mut extra: Map<String, Value>,
        labels: &[String],
        changed: bool,
    ) -> Value {
        extra.insert("changed".into(), json!(changed));
        extra.insert(
            "undo_label".into(),
            json!(labels.last().map(String::as_str)),
        );
        extra.insert("undo_labels".into(), json!(labels));
        extra.insert("undo_steps".into(), json!(labels.len()));
        extra.insert("summary".into(), self.summary());
        Value::Object(extra)
    }

    /// Auto-save after a successful mutating tool when `--save` was given.
    fn post_process(&mut self, name: &str, mut value: Value) -> Value {
        if !is_mutating(name) || self.auto_save.is_none() || !self.editor.is_dirty() {
            return value;
        }
        let path = self.auto_save.clone().expect("checked above");
        if let Err(error) = self.check_save_target(&path, false) {
            eprintln!(
                "editroom-mcp: auto-save to {} refused: {}",
                path.display(),
                error.message
            );
            if let Some(object) = value.as_object_mut() {
                object.insert("autosave_error".into(), json!(error.message));
            }
            return value;
        }
        match self.editor.save(&path) {
            Ok(()) => {
                let saved_to = path.display().to_string();
                if let Some(object) = value.as_object_mut() {
                    object.insert("autosaved_to".into(), json!(saved_to));
                    object.insert("saved_to".into(), json!(saved_to));
                    object.insert("summary".into(), self.summary());
                }
                value
            }
            Err(error) => {
                eprintln!(
                    "editroom-mcp: auto-save to {} failed: {error}",
                    path.display()
                );
                if let Some(object) = value.as_object_mut() {
                    object.insert("autosave_error".into(), json!(error.to_string()));
                }
                value
            }
        }
    }

    /// The public entry used by the stdio loop and the worker adapter: runs
    /// a tool and applies auto-save.
    pub(crate) fn call_tool(
        &mut self,
        name: &str,
        args: Map<String, Value>,
    ) -> Result<Value, ToolError> {
        match self.handle_tool(name, &Args { map: &args }) {
            Ok(value) => Ok(self.post_process(name, value)),
            Err(error) => Err(error),
        }
    }

    fn handle_tool(&mut self, name: &str, args: &Args<'_>) -> Result<Value, ToolError> {
        // Canonicalise the aliases the original client vocabulary uses.
        let canonical = match name {
            "add_title" => "add_text",
            "duplicate_clip" => "duplicate",
            "set_transition" => "add_transition",
            "save_project" => "save",
            other => other,
        };
        validate_known_args(name, canonical, args.map)?;
        match canonical {
            "get_project" => Ok(self.project_value()),
            "get_timeline" => {
                let project = self.project();
                Ok(json!({
                    "duration": round3(project.duration()),
                    "width": project.width,
                    "height": project.height,
                    "fps": project.fps,
                    "playhead": round3(self.playhead),
                    "tracks": self.tracks_value(),
                    "clips": self.clips_sorted(None),
                    "markers": self.markers_value(),
                    "in_out": self.in_out_value(),
                }))
            }
            "list_clips" => {
                let filter = match args.string_opt("track")? {
                    Some(raw) => Some(track_id_arg(self.project(), &raw)?),
                    None => None,
                };
                let clips = self.clips_sorted(filter);
                Ok(json!({"count": clips.len(), "clips": clips}))
            }
            "get_clip" => self.tool_get_clip(args),
            "list_media" => {
                let media: Vec<Value> = self
                    .project()
                    .assets
                    .iter()
                    .map(|asset| {
                        let mut value = asset_json(asset);
                        if let Some(note) = crate::analysis::load_note(Path::new(&asset.path)) {
                            value["notes"] = json!(note);
                        }
                        value
                    })
                    .collect();
                Ok(json!({"count": media.len(), "media": media}))
            }
            "search_media" => self.tool_search_media(args),
            "download_media" => self.tool_download_media(args),
            "analyze_media" => self.tool_analyze_media(args),
            "get_transcript" => self.tool_get_transcript(args),
            "look_at_media" => self.tool_look_at_media(args),
            "note_media" => self.tool_note_media(args),
            "get_frame" => self.tool_get_frame(args),
            "set_captions" => self.tool_set_captions(args),
            "remove_range" => self.tool_remove_range(args),
            "list_looks" => Ok(json!(editroom_project::grade::BUILT_IN_LOOKS)),
            "auto_edit" => self.tool_auto_edit(),
            "set_title_style" => self.tool_set_title_style(args),
            "add_solid" => self.tool_add_solid(args),
            "set_solid_color" => self.tool_set_solid_color(args),
            "get_markers" => {
                let markers = self.markers_value();
                let count = markers.as_array().map(Vec::len).unwrap_or(0);
                Ok(json!({"count": count, "markers": markers}))
            }
            "get_playhead" => Ok(json!({
                "playhead": round3(self.playhead),
                "playing": self.playing,
                "duration": round3(self.project().duration()),
            })),
            "set_playhead" => self.tool_set_playhead(args),
            "playback" => self.tool_playback(args),
            "list_commands" => self.tool_list_commands(),
            "get_settings" => self.tool_get_settings(),
            "set_setting" => self.tool_set_setting(args),
            "find_clip" => self.tool_find_clip(args),
            "find_empty_space" => self.tool_find_empty_space(args),
            "clip_at_time" => self.tool_clip_at_time(args),
            "get_grade" => self.tool_get_grade(args),
            "export_status" => Ok(self.tool_export_status()),
            "import_media" => self.tool_import_media(args),
            "open_project" => self.tool_open_project(args),
            "add_clip" => self.tool_add_clip(args),
            "move_clip" => self.tool_move_clip(args),
            "move_clips" => self.tool_move_clips(args),
            "trim_clip" => self.tool_trim_clip(args),
            "split_clip" => self.tool_split_clip(args),
            "split_at_playhead" => self.tool_split_at_playhead(args),
            "delete_clip" => {
                let id = self.clip_arg(args, "clip_id")?;
                let deleted = self.delete_ids(&[id], false)?;
                Ok(deleted)
            }
            "delete_clips" => self.tool_delete_clips(args, false),
            "ripple_delete" => self.tool_delete_clips(args, true),
            "duplicate" => self.tool_duplicate(args),
            "detach_audio" => {
                let id = self.clip_arg(args, "clip_id")?;
                let mut labels = Vec::new();
                self.apply(&mut labels, |editor| editor.detach_audio(&[id]))?;
                let changed = !labels.is_empty();
                let mut extra = Map::new();
                extra.insert(
                    "clips".into(),
                    json!(self.clips_json(&linked_group(self.project(), id))),
                );
                Ok(self.edit_result(extra, &labels, changed))
            }
            "freeze_frame" => self.tool_freeze_frame(args),
            "add_text" => self.tool_add_text(args),
            "set_clip_gain" => self.tool_set_clip_gain(args),
            "set_audio" => self.tool_set_audio(args),
            "set_track_mute" => self.tool_track_switch(args, TrackSwitch::Muted, "muted"),
            "set_track_solo" => self.tool_track_switch(args, TrackSwitch::Solo, "solo"),
            "set_track" => self.tool_set_track(args),
            "add_marker" => self.tool_add_marker(args),
            "set_marker" => self.tool_set_marker(args),
            "delete_marker" => self.tool_delete_marker(args),
            "delete_markers" => self.tool_delete_markers(args),
            "set_in_point" => self.tool_set_in_point(args),
            "set_out_point" => self.tool_set_out_point(args),
            "clear_in_out" => self.tool_clear_in_out(),
            "set_in_out" => self.tool_set_in_out(args),
            "set_grade" => self.tool_set_grade(args),
            "add_transition" => self.tool_add_transition(args),
            "set_speed" => self.tool_set_speed(args),
            "set_speed_ramp" => self.tool_set_speed_ramp(args),
            "reverse_clip" => self.tool_reverse_clip(args),
            "add_track" => self.tool_add_track(args),
            "set_sequence" => self.tool_set_sequence(args),
            "set_effects" => self.tool_set_effects(args),
            "set_transform" => self.tool_set_transform(args),
            "undo" => self.tool_undo(),
            "redo" => self.tool_redo(),
            "history" => match args.string_req("action")?.as_str() {
                "undo" => self.tool_undo(),
                "redo" => self.tool_redo(),
                _ => Err(ToolError::new("action is undo or redo.")),
            },
            "save" => self.tool_save(args),
            "export" => self.tool_export(args),
            other => Err(ToolError::new(format!("Unknown tool: {other}"))),
        }
    }

    // ---- Wave 3 C: the remaining original tools ---------------------------

    fn asset_arg(&self, args: &Args<'_>, key: &str) -> Result<MediaAsset, ToolError> {
        let raw = args.string_req(key)?;
        let id = parse_uuid(&raw, "asset id")?;
        self.project().asset(id).cloned().ok_or_else(|| {
            ToolError::new(format!("No media with id {raw}; list_media lists them."))
        })
    }

    /// Where `download_media` saves: a "Downloaded Music" folder beside the
    /// project (or its --save target), else beside the settings file.
    fn download_folder(&self) -> Result<PathBuf, ToolError> {
        let base = self
            .editor
            .project_path()
            .and_then(|path| path.parent())
            .map(Path::to_path_buf)
            .or_else(|| {
                self.auto_save
                    .as_ref()
                    .and_then(|path| path.parent())
                    .map(Path::to_path_buf)
            })
            .or_else(|| crate::settings::path().parent().map(Path::to_path_buf))
            .ok_or_else(|| {
                ToolError::new("no Downloaded Music folder could be chosen; save the project first")
            })?;
        Ok(base.join("Downloaded Music"))
    }

    fn tool_download_media(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let settings = editroom_settings::Settings::current();
        if !crate::settings::allow_download(settings) {
            return Err(ToolError::new(
                "download_media is off: turn on mcp.allowDownload in the settings file (the Settings panel) first. Nothing is fetched from the network while it is off.",
            ));
        }
        let url = args.string_req("url")?;
        if url.trim().is_empty() {
            return Err(ToolError::new(
                "url is needed: the https link to the audio file.",
            ));
        }
        let name = args.string_opt("name")?;
        let source_page = args.string_opt("source_page")?;
        let licence = args.string_opt("licence")?;
        let folder = self.download_folder()?;
        if let Ok(meta) = fs::symlink_metadata(&folder)
            && (meta.file_type().is_symlink() || !meta.is_dir())
        {
            return Err(ToolError::new(format!(
                "{} is not a plain folder; refusing to download into it",
                folder.display()
            )));
        }
        let fetched = crate::download::fetch(&crate::download::Request {
            url: &url,
            name: name.as_deref(),
            folder: &folder,
        })?;
        // The saved path must sit directly in the chosen folder.
        let canonical_folder = fs::canonicalize(&folder).map_err(|error| {
            let _ = fs::remove_file(&fetched.path);
            ToolError::new(format!("cannot resolve {}: {error}", folder.display()))
        })?;
        let canonical_dest = fs::canonicalize(&fetched.path).map_err(|error| {
            let _ = fs::remove_file(&fetched.path);
            ToolError::new(format!(
                "cannot resolve {}: {error}",
                fetched.path.display()
            ))
        })?;
        if canonical_dest.parent() != Some(canonical_folder.as_path()) {
            let _ = fs::remove_file(&fetched.path);
            return Err(ToolError::new(format!(
                "the download did not land inside {}",
                folder.display()
            )));
        }
        // Only keep it if it really is sound, at least a second long (the
        // original's AVAsset check).
        let playable = editroom_media::probe(&fetched.path)
            .is_ok_and(|info| info.audio.is_some() && info.duration.as_secs_f64() >= 1.0 - 1e-6);
        if !playable {
            let _ = fs::remove_file(&fetched.path);
            return Err(ToolError::new(
                "That file isn't audio Editroom can play. Find the direct link to an .mp3 or .wav.",
            ));
        }
        let before = self.editor.revision();
        let outcome = self.editor.import(std::slice::from_ref(&fetched.path));
        let mut labels = Vec::new();
        self.note_step(&mut labels, before);
        let changed = self.editor.revision() != before;
        let Some(asset_id) = outcome.added.first().copied() else {
            let _ = fs::remove_file(&fetched.path);
            let detail = outcome
                .failed
                .first()
                .map(|(_, error)| error.to_string())
                .unwrap_or_else(|| "not a media file".to_owned());
            return Err(ToolError::new(format!(
                "Downloaded it, but couldn't add it to the library: {detail}"
            )));
        };
        if let Err(error) = crate::download::record_source(
            &folder,
            &fetched.path,
            &fetched.final_url,
            source_page.as_deref(),
            licence.as_deref(),
        ) {
            // Write the source note only after the import succeeded; on
            // failure roll both back so nothing is left half-added.
            if changed {
                let _ = self.editor.undo();
            }
            let _ = fs::remove_file(&fetched.path);
            return Err(error);
        }
        let asset =
            self.project().asset(asset_id).cloned().ok_or_else(|| {
                ToolError::new("Downloaded it, but couldn't add it to the library.")
            })?;
        let mut extra = Map::new();
        extra.insert("added".into(), json!(asset_json(&asset)));
        extra.insert("saved_to".into(), json!(fetched.path.display().to_string()));
        extra.insert("bytes".into(), json!(fetched.bytes));
        extra.insert(
            "note".into(),
            json!("In the library now; add it with add_clip."),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_analyze_media(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let asset = self.asset_arg(args, "asset_id")?;
        if let Some(moment) = args.number_opt("moment_length")?
            && (!moment.is_finite() || moment <= 0.0)
        {
            return Err(ToolError::new("moment_length must be a positive number"));
        }
        let path = PathBuf::from(asset.url());
        if !path.is_file() {
            return Err(ToolError::new(format!("No file at {}", path.display())));
        }
        if asset.kind == MediaKind::Audio {
            crate::analysis::analyze_audio(&path, asset.duration)
        } else {
            Ok(crate::analysis::analyze_video(&path, &asset))
        }
    }

    fn tool_get_transcript(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let asset = self.asset_arg(args, "asset_id")?;
        let words = args.bool_opt("words")?.unwrap_or(false);
        let provider = crate::analysis::transcript_provider();
        Ok(crate::analysis::transcript(&provider, &asset, words))
    }

    fn tool_look_at_media(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let asset = self.asset_arg(args, "asset_id")?;
        if asset.kind == MediaKind::Audio {
            return Err(ToolError::new(format!(
                "{} is sound only; analyze_media finds its beats.",
                asset.name
            )));
        }
        let frames = match args.number_opt("frames")? {
            Some(value) if value.fract() == 0.0 && (1.0..=12.0).contains(&value) => value as usize,
            Some(_) => return Err(ToolError::new("frames must be a whole number from 1 to 12")),
            None => 6,
        };
        let times = match args.get("times") {
            None | Some(Value::Null) => None,
            Some(Value::Array(items)) => {
                if items.len() > 12 {
                    return Err(ToolError::new("times lists at most 12 times"));
                }
                let mut out = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    let Some(t) = item.as_f64().filter(|v| v.is_finite()) else {
                        return Err(ToolError::new(format!(
                            "times[{index}] must be a finite number"
                        )));
                    };
                    if t < 0.0 {
                        return Err(ToolError::new(format!("times[{index}] must be 0 or more")));
                    }
                    out.push(t);
                }
                Some(out)
            }
            Some(_) => return Err(ToolError::new("times must be an array of numbers")),
        };
        let path = PathBuf::from(asset.url());
        if !path.is_file() {
            return Err(ToolError::new(format!("No file at {}", path.display())));
        }
        let (data, sheet_times, width, height) =
            crate::analysis::contact_sheet_jpeg(&path, frames, times)?;
        let note = if asset.kind == MediaKind::Image {
            format!("{}, a photo.", asset.name)
        } else {
            let list: Vec<String> = sheet_times.iter().map(|t| format!("{:.1}s", t)).collect();
            format!(
                "{}, {}s long. Frames at {}, left to right, top to bottom.",
                asset.name,
                round3(asset.duration),
                list.join(", ")
            )
        };
        let saved = match crate::analysis::load_note(Path::new(&asset.path)) {
            Some(text) => {
                format!(" Its saved notes: {text} Update them with note_media if you see more.")
            }
            None => " Save what you see with note_media.".to_owned(),
        };
        Ok(json!({
            "__mcp_content": [
                {"type": "image", "data": data, "mimeType": "image/jpeg"},
                {"type": "text", "text": format!("{note}{saved}")},
            ],
            "asset_id": uuid_string(asset.id),
            "width": width,
            "height": height,
            "times": sheet_times.iter().map(|t| round3(*t)).collect::<Vec<_>>(),
        }))
    }

    fn tool_note_media(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let asset = self.asset_arg(args, "asset_id")?;
        let notes = args.string_req("notes")?.trim().to_owned();
        if notes.is_empty() {
            return Err(ToolError::new("Give notes: what's in it, with times."));
        }
        crate::analysis::save_note(Path::new(&asset.path), &notes)?;
        Ok(json!({
            "saved": true,
            "asset_id": uuid_string(asset.id),
            "name": asset.name,
            "text": format!("Saved. list_media will show it with {}.", asset.name),
        }))
    }

    fn tool_get_frame(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        if self.project().clips.is_empty() {
            return Err(ToolError::new("The timeline is empty."));
        }
        let t = args.number_opt("time")?.unwrap_or(self.playhead);
        if !t.is_finite() || t < 0.0 {
            return Err(ToolError::new("time must be 0 or more"));
        }
        // Captions: the project's caption blocks (transcripts from the
        // analysis cache or a local whisper run, laid out by
        // `CaptionLayout::blocks`) go through the same overlay the preview
        // and the composed export draw; a hidden track draws nothing.
        // The unavailable note is only for a frame that actually has no
        // captions: cached transcripts with the provider currently unavailable
        // still draw, and must not be labelled "unavailable". When some
        // captioned assets produced blocks but others failed or had no
        // provider, the frame still draws and gets a short partial-transcript
        // note instead of silently dropping the missing assets.
        let (caption_blocks, caption_note, partial_note) = {
            let project = self.project();
            if project.captions.as_ref().is_some_and(|track| !track.hidden) {
                let report = editroom_analysis::caption_blocks_report(project);
                if report.blocks.is_empty() {
                    (Some(report.blocks), report.unavailable, None)
                } else if report.failures.is_empty() {
                    (Some(report.blocks), None, None)
                } else {
                    (
                        Some(report.blocks),
                        None,
                        Some(format!(
                            "partial transcripts ({})",
                            caption_failure_summary(&report.failures)
                        )),
                    )
                }
            } else {
                (None, None, None)
            }
        };
        let frame = self
            .editor
            .render_preview_at_with_captions(t, caption_blocks.as_deref())
            .map_err(|error| {
                ToolError::new(format!(
                    "Couldn't render a frame at {}s: {error}",
                    round3(t)
                ))
            })?;
        let (data, width, height) =
            crate::analysis::frame_png(&frame, crate::analysis::FRAME_MAX_SIDE)?;
        let notes = self.editor.preview_notes();
        let mut text = format!("Frame at {}s.", round3(t));
        if !notes.is_empty() {
            text.push_str(&format!(" Notes: {}.", notes.join("; ")));
        }
        if let Some(reason) = &caption_note {
            text.push_str(&format!(" Captions: transcripts unavailable ({reason})."));
        }
        if let Some(partial) = &partial_note {
            text.push_str(&format!(" Captions: {partial}."));
        }
        Ok(json!({
            "__mcp_content": [
                {"type": "image", "data": data, "mimeType": "image/png"},
                {"type": "text", "text": text},
            ],
            "time": round3(t),
            "width": width,
            "height": height,
        }))
    }

    fn tool_remove_range(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let project = self.project();
        let raw_start = args.number_req("start")?;
        let raw_end = args.number_req("end")?;
        if !raw_start.is_finite() || !raw_end.is_finite() {
            return Err(ToolError::new(
                "end has to be after start (and start 0 or more).",
            ));
        }
        let a = raw_start.max(0.0);
        let b = raw_end.max(0.0);
        let fps = project.fps.max(1.0 / 1000.0);
        let a = project.snap_frame(a);
        let b = project.snap_frame(b);
        if raw_start < 0.0 || b <= a + 0.5 / fps {
            return Err(ToolError::new(
                "end has to be after start (and start 0 or more).",
            ));
        }
        let tracks: Vec<TrackId> = match args.string_array_opt("tracks")? {
            Some(names) if !names.is_empty() => {
                let mut out = Vec::new();
                for name in names {
                    let id = track_id_arg(project, &name)?;
                    if !out.contains(&id) {
                        out.push(id);
                    }
                }
                out
            }
            _ => project
                .video_tracks
                .iter()
                .chain(project.audio_tracks.iter())
                .filter(|track| !track.locked)
                .map(|track| track.id)
                .collect(),
        };
        let tracks: Vec<TrackId> = tracks
            .into_iter()
            .filter(|id| !project.is_locked(*id))
            .collect();
        if tracks.is_empty() {
            return Err(ToolError::new("Every track is locked."));
        }
        let track_count = tracks.len();
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Ripple Delete", |project| {
            project.ripple_remove(a, b, &tracks);
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let message = format!(
            "Took {}s out ({}–{}s) on {} track{}; everything after it moved up.",
            round3(b - a),
            round3(a),
            round3(b),
            track_count,
            if track_count == 1 { "" } else { "s" }
        );
        let mut extra = Map::new();
        extra.insert(
            "removed".into(),
            json!({"start": round3(a), "end": round3(b), "duration": round3(b - a)}),
        );
        extra.insert("tracks".into(), json!(track_count));
        extra.insert("message".into(), json!(message));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_auto_edit(&mut self) -> Result<Value, ToolError> {
        let project = self.project().clone();
        let mut recipe = editroom_magic::LocalRecipe::default();
        if project
            .assets
            .iter()
            .any(|asset| asset.kind == MediaKind::Audio && asset.duration >= 8.0)
        {
            recipe.music = editroom_magic::MusicChoice::Add;
        }
        let decision = editroom_magic::AutoPlanner::decide(&project, &recipe, None)
            .map_err(|error| ToolError::new(error.to_string()))?;
        let edits = editroom_magic::Choreographer::choreograph(&project, &decision, &recipe)
            .map_err(|error| ToolError::new(error.to_string()))?;
        let plan = editroom_magic::plan_from_edits(&project, edits)
            .map_err(|error| ToolError::new(error.to_string()))?;
        let before = self.editor.revision();
        editroom_magic::apply_plan(&mut self.editor, &plan)
            .map_err(|error| ToolError::new(error.to_string()))?;
        let mut labels = Vec::new();
        self.note_step(&mut labels, before);
        let changed = self.editor.revision() != before;
        let mut value = self.project_value();
        if let Some(object) = value.as_object_mut() {
            object.insert("changed".into(), json!(changed));
            object.insert("undo_label".into(), json!(labels.last()));
            object.insert("undo_labels".into(), json!(labels));
            object.insert("undo_steps".into(), json!(labels.len()));
            object.insert(
                "plan".into(),
                json!({
                    "shots": decision.shots.len(),
                    "seconds": round3(decision.total),
                    "music": decision.music.is_some(),
                    "title": decision.title,
                }),
            );
        }
        Ok(value)
    }

    // ---- Captions ---------------------------------------------------------

    fn tool_set_captions(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let raw_ids = args.string_array_opt("clip_ids")?.unwrap_or_default();
        let mut given: Vec<ClipId> = Vec::new();
        for raw in &raw_ids {
            let id = parse_uuid(raw, "clip id")?;
            if self.project().clip(id).is_none() {
                return Err(ToolError::new(format!(
                    "No clip with id {raw}. get_project has them."
                )));
            }
            if !given.contains(&id) {
                given.push(id);
            }
        }
        let remove = args.bool_opt("remove")?.unwrap_or(false);
        let hidden = args.bool_opt("hidden")?;
        let mut style = self
            .project()
            .captions
            .as_ref()
            .map(|track| track.style.clone())
            .unwrap_or_default();
        let style_changed = apply_caption_style_args(args, &mut style)?;

        // Parse caption fixes up front so a bad edit never changes the document.
        let mut edit_specs: Vec<(f64, String)> = Vec::new();
        match args.get("edit") {
            None | Some(Value::Null) => {}
            Some(Value::Array(items)) => {
                for (index, item) in items.iter().enumerate() {
                    let Some(object) = item.as_object() else {
                        return Err(ToolError::new(format!(
                            "edit[{index}] must be an object with at and text"
                        )));
                    };
                    let Some(at) = object.get("at").and_then(Value::as_f64) else {
                        return Err(ToolError::new(format!(
                            "edit[{index}] needs at (a number, timeline seconds)"
                        )));
                    };
                    let Some(text) = object.get("text").and_then(Value::as_str) else {
                        return Err(ToolError::new(format!(
                            "edit[{index}] needs text (a string)"
                        )));
                    };
                    if !at.is_finite() {
                        return Err(ToolError::new(format!(
                            "edit[{index}].at must be a finite number"
                        )));
                    }
                    edit_specs.push((at, text.to_owned()));
                }
            }
            Some(_) => return Err(ToolError::new("edit must be an array of {at, text}")),
        }

        if remove {
            let targets: Vec<ClipId> = if given.is_empty() {
                Vec::new()
            } else {
                self.project().caption_targets(&given)
            };
            let mut labels = Vec::new();
            self.apply_project_change(&mut labels, "Captions", |project| {
                if given.is_empty() {
                    project.remove_caption_track();
                } else {
                    project.remove_captions(&targets);
                }
                Ok(())
            })?;
            let changed = !labels.is_empty();
            let (transcripts, unavailable) = editroom_analysis::caption_transcripts(self.project());
            let mut extra = Map::new();
            extra.insert(
                "captions".into(),
                captions_json(self.project(), &transcripts),
            );
            if let Some(reason) = unavailable {
                extra.insert(
                    "note".into(),
                    json!(format!("transcripts unavailable ({reason})")),
                );
            }
            return Ok(self.edit_result(extra, &labels, changed));
        }

        let project = self.project();
        let had_captions = project.captions.is_some();
        let candidate_targets: Vec<ClipId> = if given.is_empty() {
            if had_captions {
                Vec::new()
            } else {
                project.default_caption_targets()
            }
        } else {
            project.caption_targets(&given)
        };
        let targets: Vec<ClipId> = candidate_targets
            .into_iter()
            .filter(|id| {
                project
                    .clip(*id)
                    .is_some_and(|clip| !project.is_locked(clip.track_id))
            })
            .collect();
        if !given.is_empty() && targets.is_empty() {
            return Err(ToolError::new("Those clips have no sound to caption."));
        }
        if !had_captions && targets.is_empty() {
            return Err(ToolError::new(
                "There's no one talking to caption: give clip_ids of clips with speech.",
            ));
        }
        if !edit_specs.is_empty() && !had_captions && targets.is_empty() {
            return Err(ToolError::new("There are no captions to edit."));
        }

        // The project as it will be once captions are added and styled, so
        // edits are found on the blocks the caller will see.
        let mut after = project.clone();
        if !targets.is_empty() {
            after.add_captions(&targets);
        }
        if after.captions.is_none() {
            after.captions = Some(CaptionTrack::default());
        }
        if let Some(track) = after.captions.as_mut() {
            track.style = style.clone();
            if let Some(hidden) = hidden {
                track.hidden = hidden;
            }
        }
        let (transcripts, unavailable) = editroom_analysis::caption_transcripts(&after);
        let mut fixes: Vec<(CaptionBlock, String)> = Vec::new();
        if !edit_specs.is_empty() {
            let blocks = editroom_project::captions::CaptionLayout::blocks(&after, &|id: Uuid| {
                transcripts.get(&id).cloned()
            });
            for (at, text) in &edit_specs {
                let near = blocks
                    .iter()
                    .find(|block| *at >= block.start && *at < block.end)
                    .or_else(|| {
                        blocks
                            .iter()
                            .min_by(|a, b| {
                                let da = ((a.start + a.end) / 2.0 - at).abs();
                                let db = ((b.start + b.end) / 2.0 - at).abs();
                                da.total_cmp(&db)
                            })
                            .filter(|block| *at >= block.start - 0.5 && *at < block.end + 0.5)
                    });
                let Some(block) = near else {
                    return Err(ToolError::new(format!("No caption at {:.2}s.", at)));
                };
                fixes.push((block.clone(), text.clone()));
            }
        }
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Captions", |project| {
            if !targets.is_empty() {
                project.add_captions(&targets);
            }
            if project.captions.is_none() {
                project.captions = Some(CaptionTrack::default());
            }
            if let Some(track) = project.captions.as_mut() {
                track.style = style.clone();
                if let Some(hidden) = hidden {
                    track.hidden = hidden;
                }
            }
            for (block, text) in &fixes {
                project.set_caption_text(block, text);
            }
            Ok(())
        })?;
        let _ = style_changed;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert(
            "captions".into(),
            captions_json(self.project(), &transcripts),
        );
        if let Some(reason) = unavailable {
            extra.insert(
                "note".into(),
                json!(format!(
                    "transcripts unavailable ({reason}); caption flags and style are stored, and captions fill in once a whisper-compatible CLI is configured (analysis.* settings)"
                )),
            );
        }
        Ok(self.edit_result(extra, &labels, changed))
    }

    // ---- Title style, solids, markers ------------------------------------

    fn tool_set_title_style(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let raw_ids: Vec<String> = match args.string_array_opt("clip_ids")? {
            Some(ids) if !ids.is_empty() => ids,
            _ => match args.string_opt("clip_id")? {
                Some(id) => vec![id],
                None => {
                    return Err(ToolError::new(
                        "clip_id or clip_ids is needed (see get_project).",
                    ));
                }
            },
        };
        let mut ids: Vec<ClipId> = Vec::new();
        for raw in &raw_ids {
            let id = parse_uuid(raw, "clip id")?;
            let Some(clip) = self.project().clip(id) else {
                return Err(ToolError::new(format!(
                    "No clip with id {raw}. get_project has them."
                )));
            };
            if clip.kind != ClipKind::Text {
                let name = clip
                    .asset_id
                    .and_then(|asset| self.project().asset(asset))
                    .map(|asset| asset.name.clone())
                    .unwrap_or_else(|| kind_str(clip.kind).to_owned());
                return Err(ToolError::new(format!("{name} isn't a title.")));
            }
            if self.project().is_locked(clip.track_id) {
                let name = clip
                    .asset_id
                    .and_then(|asset| self.project().asset(asset))
                    .map(|asset| asset.name.clone())
                    .unwrap_or_else(|| "The title".to_owned());
                return Err(ToolError::new(format!("{name} is on a locked track.")));
            }
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let font = args.string_opt("font")?.map(|f| {
            let trimmed = f.trim().to_owned();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("system") {
                String::new()
            } else {
                trimmed
            }
        });
        let color = match args.string_opt("color")? {
            Some(raw) => Some(parse_hex_color(&raw)?),
            None => None,
        };
        let words = args.string_opt("text")?;
        let size = args.number_opt("size")?.map(|v| v.clamp(12.0, 600.0));
        let bold = args.bool_opt("bold")?;
        let x = args.number_opt("x")?.map(|v| v.clamp(0.0, 1.0));
        let y = args.number_opt("y")?.map(|v| v.clamp(0.0, 1.0));
        let outline_on = args.bool_opt("outline")?;
        let outline_color = match args.string_opt("outline_color")? {
            Some(raw) => Some(parse_hex_color(&raw)?),
            None => None,
        };
        let outline_width = args
            .number_opt("outline_width")?
            .map(|v| v.clamp(1.0, 40.0));
        let shadow_on = args.bool_opt("shadow")?;
        let shadow_color = match args.string_opt("shadow_color")? {
            Some(raw) => Some(parse_hex_color(&raw)?),
            None => None,
        };
        let shadow_opacity = args
            .number_opt("shadow_opacity")?
            .map(|v| v.clamp(0.0, 1.0));
        let shadow_blur = args.number_opt("shadow_blur")?.map(|v| v.clamp(0.0, 60.0));
        let shadow_distance = args
            .number_opt("shadow_distance")?
            .map(|v| v.clamp(0.0, 60.0));
        let shadow_angle = args.number_opt("shadow_angle")?.map(|a| {
            let r = a.rem_euclid(360.0);
            if (r - 360.0).abs() < 1e-9 { 0.0 } else { r }
        });
        let tracking = args.number_opt("tracking")?.map(|v| v.clamp(-50.0, 100.0));
        let outline_set =
            outline_on.is_some() || outline_color.is_some() || outline_width.is_some();
        let shadow_set = shadow_on.is_some()
            || shadow_color.is_some()
            || shadow_opacity.is_some()
            || shadow_blur.is_some()
            || shadow_distance.is_some()
            || shadow_angle.is_some();
        if font.is_none()
            && color.is_none()
            && words.is_none()
            && size.is_none()
            && bold.is_none()
            && x.is_none()
            && y.is_none()
            && tracking.is_none()
            && !outline_set
            && !shadow_set
        {
            return Err(ToolError::new(
                "Give at least one of text, font, size, bold, color, x, y, tracking, outline…, shadow….",
            ));
        }
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Title style", |project| {
            for id in &ids {
                let Some(index) = project.clips.iter().position(|clip| clip.id == *id) else {
                    continue;
                };
                let style = &mut project.clips[index].text;
                if let Some(words) = &words {
                    style.string = words.clone();
                }
                if let Some(font) = &font {
                    style.font_name = font.clone();
                }
                if let Some(color) = color {
                    style.color = color;
                }
                if let Some(size) = size {
                    style.size = size;
                }
                if let Some(bold) = bold {
                    style.bold = bold;
                }
                if let Some(x) = x {
                    style.x = x;
                }
                if let Some(y) = y {
                    style.y = y;
                }
                if let Some(tracking) = tracking {
                    style.tracking = if tracking == 0.0 {
                        None
                    } else {
                        Some(tracking)
                    };
                }
                if outline_set {
                    let outline = style.outline.get_or_insert_with(TextOutline::default);
                    outline.on = outline_on.unwrap_or(true);
                    if let Some(color) = outline_color {
                        outline.color = color;
                    }
                    if let Some(width) = outline_width {
                        outline.width = width;
                    }
                }
                if shadow_set {
                    let shadow = style.shadow.get_or_insert_with(TextShadow::default);
                    shadow.on = shadow_on.unwrap_or(true);
                    if let Some(color) = shadow_color {
                        shadow.color = color;
                    }
                    if let Some(opacity) = shadow_opacity {
                        shadow.opacity = opacity;
                    }
                    if let Some(blur) = shadow_blur {
                        shadow.blur = blur;
                    }
                    if let Some(distance) = shadow_distance {
                        shadow.distance = distance;
                    }
                    if let Some(angle) = shadow_angle {
                        shadow.angle = if (angle - 180.0).abs() < 1e-9 {
                            None
                        } else {
                            Some(angle)
                        };
                    }
                }
            }
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clips".into(), json!(self.clips_json(&ids)));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_add_solid(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let color = match args.string_opt("color")? {
            Some(raw) => parse_hex_color(&raw)?,
            None => Rgba::BLACK,
        };
        let raw_start = args.number_opt("start")?.unwrap_or(0.0);
        if !raw_start.is_finite() {
            return Err(ToolError::new("start is not a number"));
        }
        let start = snap_time(self.project(), raw_start, "start")?;
        let raw_duration = args.number_opt("duration")?.unwrap_or(3.0);
        if !raw_duration.is_finite() || raw_duration <= 0.0 {
            return Err(ToolError::new("duration must be a positive number"));
        }
        let fps = self.project().fps.max(1.0 / 1000.0);
        let minimum = MIN_CLIP.max(1.0 / fps);
        if raw_duration < minimum - 1e-9 {
            return Err(ToolError::new(format!(
                "duration {raw_duration}s is shorter than the minimum clip length {minimum:.6}s"
            )));
        }
        let duration = self.project().snap_frame(raw_duration);
        if duration < minimum - 1e-9 {
            return Err(ToolError::new(format!(
                "duration {raw_duration}s snaps to {duration:.6}s, shorter than the minimum clip length {minimum:.6}s"
            )));
        }
        let explicit_track = match args.string_opt("track")? {
            Some(raw) => {
                let (kind, index) = parse_track_ref(self.project(), &raw)?;
                if kind != TrackKind::Video {
                    return Err(ToolError::new(format!(
                        "{raw} is an audio track; solids sit on video tracks"
                    )));
                }
                let track = self.project().video_tracks[index].id;
                if self.project().is_locked(track) {
                    return Err(ToolError::new(format!(
                        "track {raw} is locked; unlock it before adding a solid"
                    )));
                }
                Some(track)
            }
            None => None,
        };
        let mut labels = Vec::new();
        let id = self.apply_project_change(&mut labels, "Add Solid", |project| {
            let track = match explicit_track {
                Some(track) => track,
                None => project
                    .video_tracks
                    .iter()
                    .find(|track| {
                        !track.locked
                            && !project.clips.iter().any(|clip| {
                                clip.track_id == track.id
                                    && clip.start < start + duration
                                    && clip.end() > start
                            })
                    })
                    .map(|track| track.id)
                    .unwrap_or_else(|| project.add_track(TrackKind::Video)),
            };
            let clip = Clip {
                id: ClipId::new_v4(),
                track_id: track,
                kind: ClipKind::Solid,
                start,
                duration,
                color,
                ..Clip::default()
            };
            let id = clip.id;
            project.clips.push(clip);
            if explicit_track.is_some() {
                project.resolve_overlaps(&[id]);
            }
            Ok(id)
        })?;
        let changed = !labels.is_empty();
        let clip = self.project().clip(id).expect("new solid").clone();
        let mut extra = Map::new();
        extra.insert("clip_id".into(), json!(uuid_string(id)));
        extra.insert(
            "track".into(),
            json!(track_name(self.project(), clip.track_id)),
        );
        extra.insert("clip".into(), json!(clip_json(self.project(), &clip)));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_solid_color(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let raw_color = args.string_req("color")?;
        let color = parse_hex_color(&raw_color)?;
        let clip = self.ensure_clip_unlocked(id)?;
        if clip.kind != ClipKind::Solid {
            return Err(ToolError::new("That clip isn't a solid."));
        }
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Color", |project| {
            if let Some(found) = project.clips.iter_mut().find(|clip| clip.id == id) {
                found.color = color;
            }
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clips".into(), json!(self.clips_json(&[id])));
        Ok(self.edit_result(extra, &labels, changed))
    }

    // ---- Read tools -------------------------------------------------------

    fn tool_export_status(&mut self) -> Value {
        if let Some(job) = self.editor.active_export().cloned() {
            let file = job.output().display().to_string();
            if job.is_finished() {
                let (status, extra) = match job.result() {
                    Some(Ok(report)) => {
                        let (strategy, elapsed, ffprobe, audio) = report_parts(report);
                        (
                            "done".to_owned(),
                            Some(json!({
                                "strategy": strategy,
                                "elapsed_seconds": elapsed,
                                "ffprobe": ffprobe,
                                "audio": audio,
                            })),
                        )
                    }
                    Some(Err(error)) => (format!("failed: {error}"), None),
                    None => ("running".to_owned(), None),
                };
                if let Some(record) = self.exports.iter_mut().rev().find(|record| {
                    record.get("file").and_then(Value::as_str) == Some(file.as_str())
                }) {
                    record["status"] = json!(status);
                    if let Some(Value::Object(extra)) = extra
                        && let Some(object) = record.as_object_mut()
                    {
                        for (key, value) in extra {
                            object.entry(key).or_insert(value);
                        }
                    }
                }
            } else if let Some(record) =
                self.exports.iter_mut().rev().find(|record| {
                    record.get("file").and_then(Value::as_str) == Some(file.as_str())
                })
                && record.get("status").and_then(Value::as_str) == Some("started")
            {
                record["status"] = json!("running");
                record["progress"] = json!(round3(job.progress()));
            }
        }
        if self.exports.is_empty() {
            json!({"exports": [], "note": "Nothing exporting, and nothing finished recently."})
        } else {
            json!({"exports": self.exports})
        }
    }

    fn tool_get_clip(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let project = self.project();
        let clip = if let Some(raw) = args.string_opt("clip_id")?.or(args.string_opt("id")?) {
            let id = parse_uuid(&raw, "clip id")?;
            project.clip(id).ok_or_else(|| {
                ToolError::new(format!("No clip with id {raw}; list_clips lists them."))
            })?
        } else if let Some(index) = args.number_opt("index")? {
            if index.fract() != 0.0 || index < 0.0 {
                return Err(ToolError::new("index must be a non-negative integer"));
            }
            let index = index as usize;
            project.clips.get(index).ok_or_else(|| {
                ToolError::new(format!(
                    "clip index {index} is out of range (the project has {} clips)",
                    project.clips.len()
                ))
            })?
        } else {
            return Err(ToolError::new("give clip_id or index"));
        };
        Ok(clip_json(project, clip))
    }

    fn tool_search_media(&self, args: &Args<'_>) -> Result<Value, ToolError> {
        let query = args.string_opt("query")?;
        let shows = args.string_opt("shows")?;
        let said = args.string_opt("said")?.unwrap_or_default();
        let shows_query = shows
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .or_else(|| {
                query
                    .as_deref()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
            })
            .unwrap_or("");
        if shows_query.is_empty() && said.trim().is_empty() {
            return Err(ToolError::new("Give query (or shows / said)."));
        }
        Ok(crate::analysis::search(self.project(), shows_query, &said))
    }

    fn tool_set_playhead(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let time = args.number_req("time")?;
        let clamped = time < 0.0;
        let snapped = snap_time(self.project(), time.max(0.0), "time")?;
        let old = self.playhead;
        self.playhead = snapped;
        Ok(json!({
            "playhead": round3(snapped),
            "requested": round3(time),
            "clamped": clamped,
            "changed": (snapped - old).abs() > 1e-9,
            "duration": round3(self.project().duration()),
        }))
    }

    fn tool_playback(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let mut clamped = false;
        let action = args.string_req("action")?;
        match action.as_str() {
            "play" => self.playing = true,
            "pause" => self.playing = false,
            "seek" => {
                let time = args.number_req("time")?;
                clamped = time < 0.0;
                self.playhead = snap_time(self.project(), time.max(0.0), "time")?;
            }
            _ => return Err(ToolError::new("action is play, pause or seek.")),
        }
        let audio_output = match editroom_media::default_output_device() {
            Ok(device) => json!({
                "available": true,
                "device": device.name,
                "sample_rate": device.sample_rate,
                "channels": device.channels,
            }),
            Err(error) => json!({
                "available": false,
                "reason": error.to_string(),
            }),
        };
        Ok(json!({
            "action": action,
            "playhead": round3(self.playhead),
            "playing": self.playing,
            "clamped": clamped,
            "duration": round3(self.project().duration()),
            "audio_output": audio_output,
            "video_backend": "software",
            "note": "headless MCP server: no frames or sound are rendered or played, so play/pause only track transport state and seek moves the playhead (negative times clamp to 0, like the original). The audio_output entry reports the machine's default cpal output device and format.",
        }))
    }

    fn tool_list_commands(&self) -> Result<Value, ToolError> {
        let engine = self;
        let context = CommandContext {
            playhead: engine.playhead,
            selection: Vec::new(),
            pointer: None,
        };
        let list: Vec<Value> = commands()
            .iter()
            .map(|spec| {
                json!({
                    "id": spec.id.0,
                    "title": spec.title,
                    "menu": format!("{:?}", spec.menu).to_lowercase(),
                    "shortcuts": spec.shortcuts,
                    "enabled": (spec.enabled)(&engine.editor, &context),
                })
            })
            .collect();
        Ok(json!({"count": list.len(), "commands": list}))
    }

    fn tool_get_settings(&self) -> Result<Value, ToolError> {
        let settings = editroom_settings::Settings::current();
        Ok(json!({
            "path": crate::settings::path().display().to_string(),
            "settings": crate::settings::snapshot(settings),
            "note": "Behaviour switches live in the settings file (docs/SETTINGS.md); every read is hot-reloaded.",
        }))
    }

    fn tool_set_setting(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let key = args.string_req("key")?;
        let value = args
            .get("value")
            .cloned()
            .ok_or_else(|| ToolError::new("missing required argument `value`"))?;
        let settings = editroom_settings::Settings::current();
        let stored = crate::settings::set(settings, &key, value).map_err(ToolError::new)?;
        Ok(json!({
            "key": key,
            "value": stored,
            "path": crate::settings::path().display().to_string(),
            "changed": true,
        }))
    }

    fn tool_find_clip(&self, args: &Args<'_>) -> Result<Value, ToolError> {
        let name_filter = args
            .string_opt("name")?
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        let time = match args.number_opt("time")? {
            Some(value) => {
                if value < 0.0 {
                    return Err(ToolError::new("time must be 0 or more"));
                }
                Some(value)
            }
            None => None,
        };
        if name_filter.is_none() && time.is_none() && args.string_opt("track")?.is_none() {
            return Err(ToolError::new("Give name and/or time."));
        }
        let track_filter = match args.string_opt("track")? {
            Some(raw) => Some(track_id_arg(self.project(), &raw)?),
            None => None,
        };
        let kind_filter = match args.string_opt("kind")? {
            Some(raw) => Some(parse_clip_kind(&raw)?),
            None => None,
        };
        let project = self.project();
        let mut matches: Vec<&Clip> = project
            .clips
            .iter()
            .filter(|clip| {
                if let Some(track) = track_filter
                    && clip.track_id != track
                {
                    return false;
                }
                if let Some(kind) = kind_filter
                    && clip.kind != kind
                {
                    return false;
                }
                if let Some(time) = time
                    && !(clip.start <= time && time < clip.end())
                {
                    return false;
                }
                if let Some(word) = &name_filter {
                    let name = clip
                        .asset_id
                        .and_then(|id| project.asset(id))
                        .map(|asset| asset.name.to_lowercase())
                        .unwrap_or_default();
                    if !name.contains(word) {
                        return false;
                    }
                }
                true
            })
            .collect();
        matches.sort_by(|a, b| compare_clips(project, a, b));
        let clips: Vec<Value> = matches.into_iter().map(|c| clip_json(project, c)).collect();
        Ok(json!({"count": clips.len(), "matches": clips}))
    }

    fn tool_find_empty_space(&self, args: &Args<'_>) -> Result<Value, ToolError> {
        let needed = args.number_req("duration")?;
        if !needed.is_finite() || needed <= 0.0 {
            return Err(ToolError::new("duration must be a positive number"));
        }
        let track_raw = args.string_opt("track")?.unwrap_or_else(|| "V1".to_owned());
        let (kind, index) = parse_track_ref(self.project(), &track_raw)?;
        let project = self.project();
        let track_id = match kind {
            TrackKind::Video => project.video_tracks[index].id,
            TrackKind::Audio => project.audio_tracks[index].id,
        };
        let after = args.number_opt("after")?.unwrap_or(0.0);
        if !after.is_finite() || after < 0.0 {
            return Err(ToolError::new("after must be 0 or more"));
        }
        let before = args.number_opt("before")?;
        if let Some(limit) = before {
            if !limit.is_finite() {
                return Err(ToolError::new("before must be a finite number"));
            }
            if limit <= after {
                return Err(ToolError::new("before must be greater than after"));
            }
        }
        let track_name_text = format_track_name(kind, index);
        let mut cursor = after;
        for clip in project.clips_on(track_id) {
            if clip.end() <= cursor + 1e-9 {
                continue;
            }
            if clip.start > cursor + 1e-9 {
                let gap_end = clip.start;
                if gap_end - cursor >= needed - 1e-9 {
                    let end = cursor + needed;
                    if before.is_none_or(|limit| end <= limit + 1e-9) {
                        return Ok(json!({
                            "found": true,
                            "track": track_name_text,
                            "start": round3(cursor),
                            "end": round3(end),
                            "gap_end": round3(gap_end),
                            "available": round3(gap_end - cursor),
                        }));
                    }
                }
            }
            cursor = cursor.max(clip.end());
            if let Some(limit) = before
                && cursor >= limit - 1e-9
            {
                break;
            }
        }
        let end = cursor + needed;
        let within = before.is_none_or(|limit| end <= limit + 1e-9);
        if within {
            Ok(json!({
                "found": true,
                "track": track_name_text,
                "start": round3(cursor),
                "end": round3(end),
                "gap_end": Value::Null,
                "available": Value::Null,
            }))
        } else {
            Ok(json!({
                "found": false,
                "track": track_name_text,
                "note": format!("no gap of {needed}s on {track_name_text} at or after {} and before {}", round3(after), round3(before.unwrap_or(0.0))),
            }))
        }
    }

    fn tool_clip_at_time(&self, args: &Args<'_>) -> Result<Value, ToolError> {
        let time = args.number_req("time")?;
        if !time.is_finite() || time < 0.0 {
            return Err(ToolError::new("time must be 0 or more"));
        }
        let project = self.project();
        let mut clips: Vec<&Clip> = Vec::new();
        if let Some(raw) = args.string_opt("track")? {
            let track = track_id_arg(project, &raw)?;
            if let Some(clip) = project.clip_at(track, time) {
                clips.push(clip);
            }
        } else {
            clips.extend(
                project
                    .clips
                    .iter()
                    .filter(|clip| clip.start <= time && time < clip.end()),
            );
            clips.sort_by(|a, b| compare_clips(project, a, b));
        }
        let out: Vec<Value> = clips.into_iter().map(|c| clip_json(project, c)).collect();
        Ok(json!({"time": round3(time), "count": out.len(), "clips": out}))
    }

    // ---- Import and project files ----------------------------------------

    fn tool_import_media(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let raw_paths = args.string_array_req("paths")?;
        if raw_paths.is_empty() {
            return Err(ToolError::new(
                "paths must list at least one file or folder",
            ));
        }
        let before = self.editor.revision();
        let existing: HashSet<AssetId> = self.project().assets.iter().map(|a| a.id).collect();
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        for raw in &raw_paths {
            if raw.trim().is_empty() {
                return Err(ToolError::new("paths must not contain empty strings"));
            }
            let expanded = expand_tilde(raw);
            let resolved = absolute(&expanded).map_err(ToolError::new)?;
            if !resolved.exists() {
                missing.push(resolved.display().to_string());
                continue;
            }
            if resolved.is_dir() {
                collect_media_files(&resolved, &mut paths, &mut warnings)?;
            } else {
                paths.push(resolved);
            }
        }
        if !missing.is_empty() {
            return Err(ToolError::new(format!("No file at {}", missing.join(", "))));
        }
        let outcome = self.editor.import(&paths);
        let mut labels = Vec::new();
        self.note_step(&mut labels, before);
        let changed = self.editor.revision() != before;
        let project = self.project();
        let imported: Vec<Value> = outcome
            .added
            .iter()
            .filter_map(|id| project.asset(*id))
            .map(|asset| {
                let mut value = asset_json(asset);
                if let Some(object) = value.as_object_mut() {
                    object.insert("new".into(), json!(!existing.contains(&asset.id)));
                }
                value
            })
            .collect();
        let failed: Vec<Value> = outcome
            .failed
            .iter()
            .map(|(path, error)| json!({"path": path.display().to_string(), "error": error.to_string()}))
            .collect();
        let mut extra = Map::new();
        extra.insert("imported".into(), json!(imported));
        extra.insert("failed".into(), json!(failed));
        extra.insert("warnings".into(), json!(warnings));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_open_project(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let raw = args.string_req("path")?;
        let force = args.bool_opt("force")?.unwrap_or(false);
        if !force && self.editor.is_dirty() {
            return Err(ToolError::new(
                "the current project has unsaved changes; save it first or pass force: true",
            ));
        }
        let (editor, opened) = if raw.trim().eq_ignore_ascii_case("new") {
            (Editor::empty(), "new".to_owned())
        } else {
            let expanded = expand_tilde(&raw);
            let resolved = absolute(&expanded).map_err(ToolError::new)?;
            let editor = Editor::open(&resolved).map_err(|error| {
                ToolError::new(format!("cannot open {}: {error}", expanded.display()))
            })?;
            (editor, resolved.display().to_string())
        };
        let auto_save_cleared = self.auto_save.take().is_some();
        self.editor = editor;
        self.playhead = 0.0;
        self.playing = false;
        self.exports.clear();
        Ok(json!({
            "opened": opened,
            "auto_save_cleared": auto_save_cleared,
            "summary": self.summary(),
            "project": self.project_value(),
        }))
    }

    // ---- Adding clips -----------------------------------------------------

    fn tool_add_clip(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let before_rev = self.editor.revision();
        let mut labels: Vec<String> = Vec::new();
        let mut imported_asset: Option<Value> = None;
        // Resolve the media without touching the document: a path outside
        // the library is probed (`probe_asset`) and only imported after all
        // arguments have validated, so a rejected call leaves neither a new
        // asset nor an undo step behind.
        let mut pending_import: Option<PathBuf> = None;
        let asset: MediaAsset = if let Some(raw) = args.string_opt("asset_id")? {
            let id = parse_uuid(&raw, "asset id")?;
            self.project().asset(id).cloned().ok_or_else(|| {
                ToolError::new(format!("No media with id {raw}; list_media lists them."))
            })?
        } else if let Some(raw) = args.string_opt("path")? {
            if raw.trim().is_empty() {
                return Err(ToolError::new("path must not be empty"));
            }
            let resolved = absolute(&expand_tilde(&raw)).map_err(ToolError::new)?;
            if !resolved.exists() {
                return Err(ToolError::new(format!("No file at {}", resolved.display())));
            }
            if resolved.is_dir() {
                return Err(ToolError::new(format!(
                    "{} is a folder; import_media takes folders and add_clip needs a media file",
                    resolved.display()
                )));
            }
            if let Some(existing) = self
                .project()
                .assets
                .iter()
                .find(|asset| {
                    paths_equal(Path::new(asset.url()), &resolved)
                        || paths_equal(Path::new(&asset.path), &resolved)
                })
                .cloned()
            {
                existing
            } else {
                let probed = editroom_editor::import::probe_asset(&resolved).map_err(|error| {
                    ToolError::new(format!("could not import {}: {error}", resolved.display()))
                })?;
                pending_import = Some(resolved);
                probed
            }
        } else {
            return Err(ToolError::new("give asset_id (from list_media) or path"));
        };

        // Which track? Validate the track, its kind and its lock before any
        // document change (a locked track used to import the media first).
        let default_track = if asset.kind == MediaKind::Audio {
            "A1"
        } else {
            "V1"
        };
        let track_raw = args
            .string_opt("track")?
            .unwrap_or_else(|| default_track.to_owned());
        let (kind, index) = parse_track_ref(self.project(), &track_raw)?;
        match (asset.kind, kind) {
            (MediaKind::Audio, TrackKind::Audio) => {}
            (MediaKind::Audio, TrackKind::Video) => {
                return Err(ToolError::new(format!(
                    "{} is audio only; place it on an audio track like A1",
                    asset.name
                )));
            }
            (_, TrackKind::Video) => {}
            (_, TrackKind::Audio) => {
                return Err(ToolError::new(format!(
                    "{} is picture media; place it on a video track like V1",
                    asset.name
                )));
            }
        }
        let (fps, frame, expected_start, track_locked) = {
            let project = self.project();
            let fps = project.fps;
            let frame = if fps > 0.0 { 1.0 / fps } else { 1.0 / 30.0 };
            let track_id = match kind {
                TrackKind::Video => project.video_tracks[index].id,
                TrackKind::Audio => project.audio_tracks[index].id,
            };
            (
                fps,
                frame,
                project.end_of_track(track_id),
                project.is_locked(track_id),
            )
        };
        if track_locked {
            return Err(ToolError::new(format!(
                "track {track_raw} is locked; unlock it before adding a clip"
            )));
        }
        // Placement: any start/source_start/duration that fits the media.
        let track_end = expected_start;
        let start_raw = args.number_opt("start")?;
        let start = match start_raw {
            Some(value) => snap_time(self.project(), value, "start")?,
            None => track_end,
        };
        let is_image = asset.kind == MediaKind::Image;
        // Stills are not limited by a file length: up to an hour by default
        // (matching the original's free image duration), default 5 s.
        let available = if is_image {
            3600.0
        } else {
            payload_duration(&asset, fps)
        };
        let raw_source = args.number_opt("source_start")?.unwrap_or(0.0);
        if !raw_source.is_finite() || raw_source < 0.0 {
            return Err(ToolError::new("source_start must be 0 or more"));
        }
        let source_start = if is_image { 0.0 } else { raw_source };
        if source_start >= available - 1e-9 {
            return Err(ToolError::new(format!(
                "source_start {source_start}s is at or past the end of {} ({}s available)",
                asset.name,
                round3(available)
            )));
        }
        let remaining = available - source_start;
        let duration_req = args.number_opt("duration")?;
        let default_duration = if is_image { 5.0 } else { remaining };
        let duration = duration_req.unwrap_or(default_duration);
        if !duration.is_finite() || duration <= 0.0 {
            return Err(ToolError::new("duration must be a positive number"));
        }
        let minimum = MIN_CLIP.max(frame);
        if duration < minimum - 1e-9 {
            return Err(ToolError::new(format!(
                "duration {duration}s is shorter than the minimum clip length {minimum:.6}s"
            )));
        }
        if duration > remaining + 1e-6 {
            return Err(ToolError::new(format!(
                "source_start {source_start}s + duration {duration}s is longer than {} ({}s available)",
                asset.name,
                round3(available)
            )));
        }
        let trimmed = duration_req.is_some() && duration < remaining - 1e-6;

        // All validation passed: make the changes, rolling back the steps of
        // this call if the placement fails.
        if let Some(import_path) = pending_import {
            let rev = self.editor.revision();
            let outcome = self.editor.import(std::slice::from_ref(&import_path));
            self.note_step(&mut labels, rev);
            if let Some((_, error)) = outcome.failed.first() {
                let message = error.to_string();
                self.rollback_steps(labels.len());
                return Err(ToolError::new(format!(
                    "could not import {}: {message}",
                    import_path.display()
                )));
            }
            let Some(id) = outcome.added.first().copied() else {
                self.rollback_steps(labels.len());
                return Err(ToolError::new(format!(
                    "could not import {}",
                    import_path.display()
                )));
            };
            let Some(imported) = self.project().asset(id).cloned() else {
                self.rollback_steps(labels.len());
                return Err(ToolError::new(
                    "the imported media disappeared from the library",
                ));
            };
            imported_asset = Some(asset_json(&imported));
        }
        let resolved_asset = imported_asset
            .as_ref()
            .and_then(|value| value.get("id").and_then(Value::as_str))
            .and_then(|raw| parse_uuid(raw, "asset id").ok())
            .unwrap_or(asset.id);
        let kind_for_clips = asset.kind;
        let has_audio = asset.has_audio;
        let created: Vec<ClipId> =
            match self.apply_project_change(&mut labels, "Add to Timeline", |project| {
                let (video_track, audio_track) = match kind {
                    TrackKind::Video => {
                        let v = project.video_tracks[index].id;
                        let a = project.audio_tracks.first().map(|t| t.id);
                        (Some(v), a)
                    }
                    TrackKind::Audio => {
                        let a = project.audio_tracks[index].id;
                        (None, Some(a))
                    }
                };
                let link =
                    (matches!(kind_for_clips, MediaKind::Video) && has_audio).then(ClipId::new_v4);
                let mut added = Vec::new();
                let mut push_clip =
                    |track: TrackId, clip_kind: ClipKind, link_id: Option<ClipId>| {
                        let clip = Clip {
                            id: ClipId::new_v4(),
                            track_id: track,
                            kind: clip_kind,
                            asset_id: Some(resolved_asset),
                            start,
                            duration,
                            source_start,
                            speed: 1.0,
                            link_id,
                            ..Clip::default()
                        };
                        added.push(clip.id);
                        project.clips.push(clip);
                    };
                match kind_for_clips {
                    MediaKind::Audio => {
                        let a = audio_track.ok_or_else(|| {
                            ToolError::new("the project has no audio track to place the clip on")
                        })?;
                        push_clip(a, ClipKind::Audio, None);
                    }
                    MediaKind::Image => {
                        let v = video_track.ok_or_else(|| {
                            ToolError::new("the project has no video track to place the clip on")
                        })?;
                        push_clip(v, ClipKind::Image, None);
                    }
                    MediaKind::Video if has_audio => {
                        let v = video_track.ok_or_else(|| {
                            ToolError::new("the project has no video track to place the clip on")
                        })?;
                        let a = audio_track.ok_or_else(|| {
                            ToolError::new("the video has sound but the project has no audio track")
                        })?;
                        push_clip(v, ClipKind::Video, link);
                        push_clip(a, ClipKind::Audio, link);
                    }
                    MediaKind::Video => {
                        let v = video_track.ok_or_else(|| {
                            ToolError::new("the project has no video track to place the clip on")
                        })?;
                        push_clip(v, ClipKind::Video, None);
                    }
                }
                project.resolve_overlaps(&added);
                Ok(added)
            }) {
                Ok(created) => created,
                Err(error) => {
                    self.rollback_steps(labels.len());
                    return Err(error);
                }
            };
        let project = self.project();
        let clips: Vec<Value> = created
            .iter()
            .filter_map(|id| project.clip(*id))
            .map(|clip| clip_json(project, clip))
            .collect();
        let changed = self.editor.revision() != before_rev;
        let mut extra = Map::new();
        extra.insert("added".into(), json!(clips));
        extra.insert(
            "added_ids".into(),
            json!(
                created
                    .iter()
                    .map(|id| uuid_string(*id))
                    .collect::<Vec<_>>()
            ),
        );
        extra.insert("asset_id".into(), json!(uuid_string(resolved_asset)));
        extra.insert("track".into(), json!(format_track_name(kind, index)));
        extra.insert("trimmed".into(), json!(trimmed));
        if let Some(imported) = imported_asset {
            extra.insert("imported_asset".into(), imported);
        }
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_move_clip(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let start = args.number_req("start")?;
        if !start.is_finite() || start < 0.0 {
            return Err(ToolError::new("start must be 0 or more"));
        }
        let clip = self
            .project()
            .clip(id)
            .cloned()
            .ok_or_else(|| ToolError::new("clip disappeared"))?;
        let track_delta = match args.string_opt("track")? {
            Some(track_raw) => self.track_delta_for(&clip, &track_raw)?,
            None => 0,
        };
        let snapped = snap_time(self.project(), start, "start")?;
        let delta = snapped - clip.start;
        self.try_move(&[id], delta, track_delta)
    }

    fn tool_move_clips(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let raw_moves = args
            .get("moves")
            .and_then(Value::as_array)
            .ok_or_else(|| ToolError::missing("moves"))?
            .clone();
        if raw_moves.is_empty() {
            return Err(ToolError::new("moves must list at least one clip"));
        }
        let mut ids: Vec<ClipId> = Vec::new();
        let mut delta: Option<f64> = None;
        let mut track_delta: Option<i32> = None;
        for (position, item) in raw_moves.iter().enumerate() {
            let object = item
                .as_object()
                .ok_or_else(|| ToolError::new(format!("moves[{position}] must be an object")))?;
            let move_args = Args { map: object };
            let id = self.clip_arg(&move_args, "clip_id")?;
            let start = move_args.number_req("start")?;
            if !start.is_finite() || start < 0.0 {
                return Err(ToolError::new("start must be 0 or more"));
            }
            let clip = self
                .project()
                .clip(id)
                .cloned()
                .ok_or_else(|| ToolError::new("clip disappeared"))?;
            let this_track_delta = match move_args.string_opt("track")? {
                Some(track_raw) => self.track_delta_for(&clip, &track_raw)?,
                None => 0,
            };
            let snapped = snap_time(self.project(), start, "start")?;
            let this_delta = snapped - clip.start;
            match delta {
                Some(existing) if (existing - this_delta).abs() > 1e-9 => {
                    return Err(unsupported(
                        "move_clips",
                        "moves with different target times cannot be expressed as one Editor::move_clips(&ids, delta) call",
                    ));
                }
                None => delta = Some(this_delta),
                _ => {}
            }
            match track_delta {
                Some(existing) if existing != this_track_delta => {
                    return Err(unsupported(
                        "move_clips",
                        "moves to different tracks cannot be expressed as one track_delta for the group",
                    ));
                }
                None => track_delta = Some(this_track_delta),
                _ => {}
            }
            ids.push(id);
        }
        self.try_move(&ids, delta.unwrap_or(0.0), track_delta.unwrap_or(0))
    }

    /// The track index change needed to move `clip` to `raw` (same kind of
    /// track only), refusing a track of the other kind or an unknown track.
    fn track_delta_for(&self, clip: &Clip, raw: &str) -> Result<i32, ToolError> {
        let project = self.project();
        let (target_kind, target_index) = parse_track_ref(project, raw)?;
        let clip_kind = clip.kind.track_kind();
        if target_kind != clip_kind {
            return Err(ToolError::new(format!(
                "{raw} is a {} track; the clip is {}",
                if target_kind == TrackKind::Video {
                    "video"
                } else {
                    "audio"
                },
                kind_str(clip.kind)
            )));
        }
        let tracks = if clip_kind == TrackKind::Video {
            &project.video_tracks
        } else {
            &project.audio_tracks
        };
        let current = tracks
            .iter()
            .position(|track| track.id == clip.track_id)
            .ok_or_else(|| {
                ToolError::new(format!("clip {} is not on a track", uuid_string(clip.id)))
            })?;
        Ok(target_index as i32 - current as i32)
    }

    fn try_move(
        &mut self,
        ids: &[ClipId],
        delta: f64,
        track_delta: i32,
    ) -> Result<Value, ToolError> {
        let before = self.editor.revision();
        let options = editroom_project::MoveOptions {
            track_delta,
            snap_tolerance: None,
        };
        match self.editor.move_clips_with(ids, delta, options) {
            Ok(applied) => {
                let mut labels = Vec::new();
                self.note_step(&mut labels, before);
                let changed = self.editor.revision() != before;
                let project = self.project();
                let mut group: Vec<ClipId> = Vec::new();
                for id in ids {
                    for member in linked_group(project, *id) {
                        if !group.contains(&member) {
                            group.push(member);
                        }
                    }
                }
                let clips: Vec<Value> = group
                    .iter()
                    .filter_map(|id| project.clip(*id))
                    .map(|clip| clip_json(project, clip))
                    .collect();
                let mut extra = Map::new();
                extra.insert("clips".into(), json!(clips));
                extra.insert("applied_delta".into(), json!(round3(applied)));
                Ok(self.edit_result(extra, &labels, changed))
            }
            Err(editroom_editor::EditorError::Unimplemented(message)) => Err(unsupported(
                "move_clip",
                &format!("{message}; listed for core-parity."),
            )),
            Err(error) => Err(ToolError::new(error.to_string())),
        }
    }

    // ---- Trimming, splitting, deleting ------------------------------------

    fn tool_trim_clip(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let clip_id = self.clip_arg(args, "clip_id")?;
        let clip = self
            .project()
            .clip(clip_id)
            .cloned()
            .ok_or_else(|| ToolError::new("clip disappeared"))?;
        let start = args.number_opt("start")?;
        let end = args.number_opt("end")?;
        let edge_raw = args.string_opt("edge")?;
        let to = args.number_opt("to")?;
        if edge_raw.is_some() || to.is_some() {
            if start.is_some() || end.is_some() {
                return Err(ToolError::new("give either start/end or edge/to, not both"));
            }
            let Some(edge_raw) = edge_raw else {
                return Err(ToolError::new("edge is needed with to (head or tail)"));
            };
            let Some(to) = to else {
                return Err(ToolError::new("to is needed with edge"));
            };
            let edge = match edge_raw.as_str() {
                "head" | "start" => Edge::Head,
                "tail" | "end" => Edge::Tail,
                _ => return Err(ToolError::new("edge is head or tail.")),
            };
            return self.apply_trim(clip_id, &clip, edge, to, Vec::new());
        }
        if start.is_none() && end.is_none() {
            return Err(ToolError::new("give start and/or end (or edge and to)"));
        }
        let mut labels = Vec::new();
        let mut changed = false;
        let mut did_head = false;
        if let Some(new_start) = start {
            let snapped = snap_time(self.project(), new_start, "start")?;
            if (snapped - clip.start).abs() > 1e-9 {
                let rev = self.editor.revision();
                let group = linked_group(self.project(), clip_id);
                if let Err(error) = self.editor.trim_group(&group, Edge::Head, snapped) {
                    return Err(ToolError::new(error.to_string()));
                }
                self.note_step(&mut labels, rev);
                did_head = true;
                changed = true;
            }
        }
        if let Some(new_end) = end {
            let snapped = snap_time(self.project(), new_end, "end")?;
            let current = self
                .project()
                .clip(clip_id)
                .cloned()
                .ok_or_else(|| ToolError::new("clip disappeared"))?;
            if (snapped - current.end()).abs() > 1e-9 {
                let rev = self.editor.revision();
                let group = linked_group(self.project(), clip_id);
                if let Err(error) = self.editor.trim_group(&group, Edge::Tail, snapped) {
                    if did_head {
                        let _ = self.editor.undo();
                        labels.pop();
                    }
                    return Err(ToolError::new(if did_head {
                        format!("{error} (the head trim was rolled back)")
                    } else {
                        error.to_string()
                    }));
                }
                self.note_step(&mut labels, rev);
                changed = true;
            }
        }
        let project = self.project();
        let group = linked_group(project, clip_id);
        let clips: Vec<Value> = group
            .iter()
            .filter_map(|id| project.clip(*id))
            .map(|clip| clip_json(project, clip))
            .collect();
        let mut extra = Map::new();
        extra.insert("clip".into(), clips.first().cloned().unwrap_or(Value::Null));
        extra.insert("clips".into(), json!(clips));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn apply_trim(
        &mut self,
        clip_id: ClipId,
        clip: &Clip,
        edge: Edge,
        to: f64,
        mut labels: Vec<String>,
    ) -> Result<Value, ToolError> {
        let snapped = snap_time(
            self.project(),
            to,
            match edge {
                Edge::Head => "start",
                Edge::Tail => "end",
            },
        )?;
        let reference = match edge {
            Edge::Head => clip.start,
            Edge::Tail => clip.end(),
        };
        let mut changed = false;
        if (snapped - reference).abs() > 1e-9 {
            let group = linked_group(self.project(), clip_id);
            let rev = self.editor.revision();
            self.editor
                .trim_group(&group, edge, snapped)
                .map_err(|error| ToolError::new(error.to_string()))?;
            self.note_step(&mut labels, rev);
            changed = true;
        }
        let project = self.project();
        let group = linked_group(project, clip_id);
        let clips: Vec<Value> = group
            .iter()
            .filter_map(|id| project.clip(*id))
            .map(|clip| clip_json(project, clip))
            .collect();
        let mut extra = Map::new();
        extra.insert("clip".into(), clips.first().cloned().unwrap_or(Value::Null));
        extra.insert("clips".into(), json!(clips));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_split_clip(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let clip_id = self.clip_arg(args, "clip_id")?;
        let at = args.number_req("at")?;
        let project = self.project();
        let fps = project.fps;
        let clip = project
            .clip(clip_id)
            .cloned()
            .ok_or_else(|| ToolError::new("clip disappeared"))?;
        let snapped = snap_time(project, at, "at")?;
        let half = 0.5 / fps;
        if !(snapped > clip.start + half && snapped < clip.end() - half) {
            return Err(ToolError::new(format!(
                "{}s isn't inside the clip ({}–{})",
                round3(snapped),
                round3(clip.start),
                round3(clip.end())
            )));
        }
        let left_ids = linked_group(project, clip_id);
        let mut labels = Vec::new();
        let right_ids = self.apply(&mut labels, |editor| editor.split(clip_id, snapped))?;
        if right_ids.is_empty() {
            return Err(ToolError::new(format!(
                "splitting at {}s produced no pieces",
                round3(snapped)
            )));
        }
        let project = self.project();
        let left: Vec<Value> = left_ids
            .iter()
            .filter_map(|id| project.clip(*id))
            .map(|clip| clip_json(project, clip))
            .collect();
        let right: Vec<Value> = right_ids
            .iter()
            .filter_map(|id| project.clip(*id))
            .map(|clip| clip_json(project, clip))
            .collect();
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("at".into(), json!(round3(snapped)));
        extra.insert("left".into(), json!(left));
        extra.insert("right".into(), json!(right));
        extra.insert(
            "right_ids".into(),
            json!(
                right_ids
                    .iter()
                    .map(|id| uuid_string(*id))
                    .collect::<Vec<_>>()
            ),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_split_at_playhead(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let time = match args.number_opt("time")? {
            Some(value) => value,
            None => self.playhead,
        };
        let snapped = snap_time(self.project(), time, "time")?;
        let selection: Vec<ClipId> = match args.string_array_opt("clip_ids")? {
            Some(raw_ids) => {
                let mut ids = Vec::new();
                for raw in raw_ids {
                    let id = parse_uuid(&raw, "clip id")?;
                    if self.project().clip(id).is_none() {
                        return Err(ToolError::new(format!(
                            "No clip with id {raw}; get_project lists them."
                        )));
                    }
                    ids.push(id);
                }
                ids
            }
            None => Vec::new(),
        };
        let mut labels = Vec::new();
        let right_ids = self.apply(&mut labels, |editor| editor.split_at(snapped, &selection))?;
        let project = self.project();
        let right: Vec<Value> = right_ids
            .iter()
            .filter_map(|id| project.clip(*id))
            .map(|clip| clip_json(project, clip))
            .collect();
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("at".into(), json!(round3(snapped)));
        extra.insert("right".into(), json!(right));
        extra.insert(
            "right_ids".into(),
            json!(
                right_ids
                    .iter()
                    .map(|id| uuid_string(*id))
                    .collect::<Vec<_>>()
            ),
        );
        if right_ids.is_empty() {
            extra.insert(
                "note".into(),
                json!("nothing crossed that time, so the timeline is unchanged"),
            );
        }
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_delete_clips(
        &mut self,
        args: &Args<'_>,
        force_ripple: bool,
    ) -> Result<Value, ToolError> {
        let raw_ids = args.string_array_req("clip_ids")?;
        if raw_ids.is_empty() {
            return Err(ToolError::new("clip_ids must list at least one clip"));
        }
        let ripple = force_ripple || args.bool_opt("ripple")?.unwrap_or(false);
        let mut ids = Vec::new();
        for raw in raw_ids {
            let id = parse_uuid(&raw, "clip id")?;
            if self.project().clip(id).is_none() {
                return Err(ToolError::new(format!(
                    "No clip with id {raw}; get_project lists them."
                )));
            }
            ids.push(id);
        }
        self.delete_ids(&ids, ripple)
    }

    fn delete_ids(&mut self, ids: &[ClipId], ripple: bool) -> Result<Value, ToolError> {
        let before_ids: BTreeSet<ClipId> = self.project().clips.iter().map(|c| c.id).collect();
        let before = self.editor.revision();
        let mut labels = Vec::new();
        self.apply(&mut labels, |editor| editor.delete(ids, ripple))?;
        let after_ids: BTreeSet<ClipId> = self.project().clips.iter().map(|c| c.id).collect();
        let removed: Vec<ClipId> = before_ids.difference(&after_ids).copied().collect();
        if removed.is_empty() {
            return Err(ToolError::new("Nothing was deleted (locked tracks?)"));
        }
        let changed = self.editor.revision() != before;
        let mut extra = Map::new();
        extra.insert("ripple".into(), json!(ripple));
        extra.insert("count".into(), json!(removed.len()));
        extra.insert(
            "deleted_ids".into(),
            json!(
                removed
                    .iter()
                    .map(|id| uuid_string(*id))
                    .collect::<Vec<_>>()
            ),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    // ---- Gain, audio, tracks ----------------------------------------------

    fn tool_set_clip_gain(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let clip_id = self.clip_arg(args, "clip_id")?;
        let db = args.number_req("gain_db")?;
        if !db.is_finite() {
            return Err(ToolError::new("gain_db must be a finite number"));
        }
        let clamped = db.clamp(-60.0, 12.0);
        let mut labels = Vec::new();
        self.apply(&mut labels, |editor| editor.set_clip_gain(clip_id, clamped))?;
        let project = self.project();
        let clip = project
            .clip(clip_id)
            .map(|clip| clip_json(project, clip))
            .unwrap_or(Value::Null);
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clip".into(), clip);
        extra.insert("gain_db".into(), json!(round3(clamped)));
        extra.insert("clamped".into(), json!((clamped - db).abs() > 1e-9));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_audio(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let clip_id = self.clip_arg(args, "clip_id")?;
        let gain_db = args.number_opt("gain_db")?;
        let fade_in = args.number_opt("fade_in")?;
        let fade_out = args.number_opt("fade_out")?;
        let in_curve = match args.string_opt("fade_in_curve")? {
            Some(raw) => Some(parse_fade_curve(&raw)?),
            None => None,
        };
        let out_curve = match args.string_opt("fade_out_curve")? {
            Some(raw) => Some(parse_fade_curve(&raw)?),
            None => None,
        };
        if gain_db.is_none()
            && fade_in.is_none()
            && fade_out.is_none()
            && in_curve.is_none()
            && out_curve.is_none()
        {
            return Err(ToolError::new(
                "Give gain_db, fade_in, fade_out or a fade curve.",
            ));
        }
        for (name, value) in [("fade_in", fade_in), ("fade_out", fade_out)] {
            if let Some(value) = value
                && (!value.is_finite() || value < 0.0)
            {
                return Err(ToolError::new(format!("{name} must be 0 or more")));
            }
        }
        if let Some(db) = gain_db
            && !db.is_finite()
        {
            return Err(ToolError::new("gain_db must be a finite number"));
        }
        let _clip = self.ensure_clip_unlocked(clip_id)?;
        let clamped_gain = gain_db.map(|db| db.clamp(-60.0, 12.0));
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Set Audio", |project| {
            let Some(found) = project.clips.iter_mut().find(|clip| clip.id == clip_id) else {
                return Err(ToolError::new("clip disappeared"));
            };
            if let Some(db) = clamped_gain {
                found.gain_db = db;
            }
            if let Some(value) = fade_in {
                found.fade_in = value.min(found.duration.max(0.0));
            }
            if let Some(value) = fade_out {
                found.fade_out = value.min(found.duration.max(0.0));
            }
            if let Some(curve) = in_curve {
                found.fade_in_curve = Some(curve);
            }
            if let Some(curve) = out_curve {
                found.fade_out_curve = Some(curve);
            }
            found.clamp_fades();
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let project = self.project();
        let clip = project
            .clip(clip_id)
            .map(|clip| clip_json(project, clip))
            .unwrap_or(Value::Null);
        let mut extra = Map::new();
        extra.insert("clip".into(), clip);
        extra.insert("gain_db".into(), json!(clamped_gain.map(round3)));
        extra.insert(
            "fade_in".into(),
            json!(self.project().clip(clip_id).map(|c| round3(c.fade_in))),
        );
        extra.insert(
            "fade_out".into(),
            json!(self.project().clip(clip_id).map(|c| round3(c.fade_out))),
        );
        extra.insert(
            "fade_in_curve".into(),
            json!(
                self.project()
                    .clip(clip_id)
                    .and_then(|c| c.fade_in_curve)
                    .map(|c| serde_json::to_value(c).unwrap_or(Value::Null))
            ),
        );
        extra.insert(
            "fade_out_curve".into(),
            json!(
                self.project()
                    .clip(clip_id)
                    .and_then(|c| c.fade_out_curve)
                    .map(|c| serde_json::to_value(c).unwrap_or(Value::Null))
            ),
        );
        let _ = clip;
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_track_switch(
        &mut self,
        args: &Args<'_>,
        switch: TrackSwitch,
        key: &str,
    ) -> Result<Value, ToolError> {
        let raw_track = args.string_req("track")?;
        let track_id = track_id_arg(self.project(), &raw_track)?;
        let on = args.bool_req(key)?;
        let mut labels = Vec::new();
        self.apply(&mut labels, |editor| {
            editor.set_track_switch(track_id, switch, on)
        })?;
        let project = self.project();
        let track = project
            .track(track_id)
            .map(|track| track_details(project, track))
            .unwrap_or(Value::Null);
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("track".into(), track);
        extra.insert(key.into(), json!(on));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_track(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let raw_track = args.string_req("track")?;
        let track_id = track_id_arg(self.project(), &raw_track)?;
        let label = args.string_opt("label")?;
        let hidden = args.bool_opt("hidden")?;
        let muted = args.bool_opt("muted")?;
        let solo = args.bool_opt("solo")?;
        let locked = args.bool_opt("locked")?;
        let gain_db = args.number_opt("gain_db")?;
        if label.is_none()
            && hidden.is_none()
            && muted.is_none()
            && solo.is_none()
            && locked.is_none()
            && gain_db.is_none()
        {
            return Err(ToolError::new(
                "Give label, hidden, muted, solo, locked or gain_db.",
            ));
        }
        if let Some(db) = gain_db
            && !db.is_finite()
        {
            return Err(ToolError::new("gain_db must be a finite number"));
        }
        let kind = self
            .project()
            .track(track_id)
            .map(|track| track.kind)
            .ok_or_else(|| ToolError::new(format!("There's no track {raw_track}.")))?;
        if hidden.is_some() && kind != TrackKind::Video {
            return Err(ToolError::new(format!(
                "hidden applies to video tracks only; track {raw_track} is an audio track"
            )));
        }
        if solo.is_some() && kind != TrackKind::Audio {
            return Err(ToolError::new(format!(
                "solo applies to audio tracks only; track {raw_track} is a video track"
            )));
        }
        let clamped_gain = gain_db.map(|db| db.clamp(-60.0, 12.0));
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Track", |project| {
            let track = project
                .video_tracks
                .iter_mut()
                .chain(project.audio_tracks.iter_mut())
                .find(|track| track.id == track_id)
                .ok_or_else(|| ToolError::new(format!("There's no track {raw_track}.")))?;
            if let Some(label) = &label {
                track.rename(label);
            }
            if let Some(value) = hidden {
                track.hidden = value;
            }
            if let Some(value) = muted {
                track.muted = value;
            }
            if let Some(value) = solo {
                track.solo = value;
            }
            if let Some(value) = locked {
                track.locked = value;
            }
            if let Some(value) = clamped_gain {
                track.gain_db = value;
            }
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let project = self.project();
        let track = project
            .track(track_id)
            .map(|track| track_details(project, track))
            .unwrap_or(Value::Null);
        let mut extra = Map::new();
        extra.insert("track".into(), track);
        Ok(self.edit_result(extra, &labels, changed))
    }

    // ---- Markers and in/out ------------------------------------------------

    fn tool_add_marker(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        self.set_marker_common(args, false)
    }

    fn tool_set_marker(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        self.set_marker_common(args, true)
    }

    fn set_marker_common(
        &mut self,
        args: &Args<'_>,
        allow_modify: bool,
    ) -> Result<Value, ToolError> {
        let tint = match args.string_opt("color")? {
            Some(raw) => Some(parse_tint(&raw)?),
            None => None,
        };
        let raw_time = args.number_opt("time")?;
        let name = args.string_opt("name")?;
        let marker_id = if allow_modify {
            args.string_opt("marker_id")?
        } else {
            None
        };
        if let Some(raw_id) = marker_id {
            let id = parse_uuid(&raw_id, "marker id")?;
            if !self
                .project()
                .markers()
                .iter()
                .any(|marker| marker.id == id)
            {
                return Err(ToolError::new(format!(
                    "No marker {raw_id}; get_project lists them."
                )));
            }
            let time = match raw_time {
                Some(value) => Some(snap_time(self.project(), value, "time")?),
                None => None,
            };
            let mut labels = Vec::new();
            self.apply_project_change(&mut labels, "Marker", |project| {
                if let Some(markers) = &mut project.markers
                    && let Some(marker) = markers.iter_mut().find(|marker| marker.id == id)
                {
                    if let Some(time) = time {
                        marker.time = time;
                    }
                    if let Some(name) = &name {
                        marker.name = name.clone();
                    }
                    if let Some(tint) = tint {
                        marker.tint = tint;
                    }
                }
                Ok(())
            })?;
            let marker = self
                .project()
                .markers()
                .iter()
                .find(|marker| marker.id == id)
                .cloned()
                .ok_or_else(|| ToolError::new("The marker didn't stick."))?;
            let changed = !labels.is_empty();
            let mut extra = Map::new();
            extra.insert("id".into(), json!(uuid_string(marker.id)));
            extra.insert("time".into(), json!(round3(marker.time)));
            extra.insert("name".into(), json!(marker.name));
            extra.insert("color".into(), json!(tint_str(marker.tint)));
            extra.insert("marker".into(), json!(marker_json(&marker)));
            extra.insert("markers".into(), self.markers_value());
            return Ok(self.edit_result(extra, &labels, changed));
        }
        let Some(raw_time) = raw_time else {
            return Err(ToolError::new("time is needed for a new marker."));
        };
        let snapped = snap_time(self.project(), raw_time, "time")?;
        let marker_name = name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("Marker {}", self.project().markers().len() + 1));
        let marker_tint = tint.unwrap_or(MarkerTint::Yellow);
        let mut labels = Vec::new();
        let marker = self.apply_project_change(&mut labels, "Add Marker", |project| {
            let half = 0.5 / project.fps.max(1e-6);
            if project
                .markers()
                .iter()
                .any(|marker| (marker.time - snapped).abs() < half)
            {
                return Err(ToolError::new(format!(
                    "a marker already sits within half a frame of {snapped:.6}s"
                )));
            }
            let marker = Marker {
                id: Uuid::new_v4(),
                time: snapped,
                name: marker_name.clone(),
                tint: marker_tint,
            };
            project
                .markers
                .get_or_insert_with(Vec::new)
                .push(marker.clone());
            Ok(marker)
        })?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("id".into(), json!(uuid_string(marker.id)));
        extra.insert("time".into(), json!(round3(marker.time)));
        extra.insert("name".into(), json!(marker.name));
        extra.insert("color".into(), json!(tint_str(marker.tint)));
        extra.insert("marker".into(), json!(marker_json(&marker)));
        extra.insert("markers".into(), self.markers_value());
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_delete_marker(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let raw = args.string_req("marker_id")?;
        let id = parse_uuid(&raw, "marker id")?;
        if !self
            .project()
            .markers()
            .iter()
            .any(|marker| marker.id == id)
        {
            return Err(ToolError::new(format!(
                "No marker with id {raw}; get_markers lists them."
            )));
        }
        let before = self.editor.revision();
        let mut labels = Vec::new();
        self.editor.delete_marker(id);
        self.note_step(&mut labels, before);
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("deleted".into(), json!(uuid_string(id)));
        extra.insert("markers".into(), self.markers_value());
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_delete_markers(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let ids: Vec<MarkerId> = if args.bool_opt("all")?.unwrap_or(false) {
            self.project().markers().iter().map(|m| m.id).collect()
        } else {
            let raw_ids = args
                .string_array_opt("marker_ids")?
                .ok_or_else(|| ToolError::new("Give marker_ids, or all: true."))?;
            if raw_ids.is_empty() {
                return Err(ToolError::new("Give marker_ids, or all: true."));
            }
            let mut ids = Vec::new();
            for raw in raw_ids {
                let id = parse_uuid(&raw, "marker id")?;
                if !self
                    .project()
                    .markers()
                    .iter()
                    .any(|marker| marker.id == id)
                {
                    return Err(ToolError::new(format!(
                        "No marker with id {raw}; get_markers lists them."
                    )));
                }
                ids.push(id);
            }
            ids
        };
        if ids.is_empty() {
            return Err(ToolError::new("There are no markers to delete."));
        }
        let mut labels = Vec::new();
        for id in &ids {
            let before = self.editor.revision();
            self.editor.delete_marker(*id);
            self.note_step(&mut labels, before);
        }
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("deleted".into(), json!(ids.len()));
        extra.insert("markers".into(), self.markers_value());
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_in_point(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        self.set_point(args, true)
    }

    fn tool_set_out_point(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        self.set_point(args, false)
    }

    fn set_point(&mut self, args: &Args<'_>, is_in: bool) -> Result<Value, ToolError> {
        let clear = args.bool_opt("clear")?.unwrap_or(false);
        let time_value = args.get("time");
        let time = if clear || matches!(time_value, Some(Value::Null)) {
            None
        } else {
            Some(args.number_req("time")?)
        };
        let snapped = match time {
            Some(value) => Some(snap_time(self.project(), value, "time")?),
            None => None,
        };
        let before = self.editor.revision();
        let mut labels = Vec::new();
        if is_in {
            self.editor
                .set_in_point(snapped)
                .map_err(|error| ToolError::new(error.to_string()))?;
        } else {
            self.editor
                .set_out_point(snapped)
                .map_err(|error| ToolError::new(error.to_string()))?;
        }
        self.note_step(&mut labels, before);
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("range".into(), self.range_value());
        extra.insert("in".into(), json!(self.project().in_point.map(round3)));
        extra.insert("out".into(), json!(self.project().out_point.map(round3)));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_clear_in_out(&mut self) -> Result<Value, ToolError> {
        let before = self.editor.revision();
        let mut labels = Vec::new();
        self.editor.clear_in_out();
        self.note_step(&mut labels, before);
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("range".into(), self.range_value());
        extra.insert("in".into(), Value::Null);
        extra.insert("out".into(), Value::Null);
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_in_out(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        if args.bool_opt("clear")?.unwrap_or(false) {
            return self.tool_clear_in_out();
        }
        let in_raw = args.number_opt("in")?;
        let out_raw = args.number_opt("out")?;
        if in_raw.is_none() && out_raw.is_none() {
            return Err(ToolError::new("Give in and/or out, or clear: true."));
        }
        let in_snap = match in_raw {
            Some(value) => Some(snap_time(self.project(), value, "in")?),
            None => None,
        };
        let out_snap = match out_raw {
            Some(value) => Some(snap_time(self.project(), value, "out")?),
            None => None,
        };
        if let (Some(start), Some(end)) = (in_snap, out_snap)
            && end <= start
        {
            return Err(ToolError::new("out has to be after in."));
        }
        let before = self.editor.revision();
        let mut labels = Vec::new();
        self.editor
            .set_in_out(in_snap, out_snap)
            .map_err(|error| ToolError::new(error.to_string()))?;
        self.note_step(&mut labels, before);
        let changed = self.editor.revision() != before;
        let mut extra = Map::new();
        extra.insert("range".into(), self.range_value());
        extra.insert("in".into(), json!(self.project().in_point.map(round3)));
        extra.insert("out".into(), json!(self.project().out_point.map(round3)));
        Ok(self.edit_result(extra, &labels, changed))
    }

    // ---- History, save, export ---------------------------------------------

    fn tool_undo(&mut self) -> Result<Value, ToolError> {
        if !self.editor.history().can_undo() {
            return Err(ToolError::new("Nothing to undo."));
        }
        let label = self.top_label();
        let done = self.editor.undo();
        if !done {
            return Err(ToolError::new("Nothing to undo."));
        }
        let mut labels = Vec::new();
        if let Some(label) = label {
            labels.push(label);
        }
        let changed = true;
        let mut extra = Map::new();
        extra.insert("undone".into(), json!(true));
        extra.insert("can_undo".into(), json!(self.editor.history().can_undo()));
        extra.insert("can_redo".into(), json!(self.editor.history().can_redo()));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_redo(&mut self) -> Result<Value, ToolError> {
        if !self.editor.history().can_redo() {
            return Err(ToolError::new("Nothing to redo."));
        }
        let done = self.editor.redo();
        if !done {
            return Err(ToolError::new("Nothing to redo."));
        }
        let labels: Vec<String> = self.top_label().into_iter().collect();
        let changed = true;
        let mut extra = Map::new();
        extra.insert("redone".into(), json!(true));
        extra.insert("can_undo".into(), json!(self.editor.history().can_undo()));
        extra.insert("can_redo".into(), json!(self.editor.history().can_redo()));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_save(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let explicit = args.string_opt("path")?;
        let (path, is_explicit) = if let Some(raw) = explicit {
            if raw.trim().is_empty() {
                return Err(ToolError::new("path must not be empty"));
            }
            (absolute(&expand_tilde(&raw)).map_err(ToolError::new)?, true)
        } else if let Some(auto) = &self.auto_save {
            (auto.clone(), false)
        } else if let Some(current) = self.editor.project_path() {
            (current.to_path_buf(), false)
        } else {
            return Err(ToolError::new(
                "This project has never been saved; pass path or start the server with --save <path>.",
            ));
        };
        self.check_save_target(&path, is_explicit)?;
        self.editor.save(&path).map_err(|error| {
            ToolError::new(format!("saving {} failed: {error}", path.display()))
        })?;
        Ok(json!({
            "saved_to": path.display().to_string(),
            "title": self.editor.title(),
            "dirty": self.editor.is_dirty(),
            "revision": self.editor.revision(),
            "summary": self.summary(),
        }))
    }

    fn tool_export(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        if self.is_shutting_down() {
            return Err(ToolError::new("export cancelled: server is shutting down"));
        }
        let timeout_seconds = args.number_opt("timeout_seconds")?.unwrap_or(240.0);
        if !timeout_seconds.is_finite() || !(1.0..=600.0).contains(&timeout_seconds) {
            return Err(ToolError::new("timeout_seconds must be between 1 and 600"));
        }
        let overwrite = args.bool_opt("overwrite")?.unwrap_or(false);
        let wait = args.bool_opt("wait")?.unwrap_or(true);

        let format = match args.string_opt("format")?.as_deref() {
            None | Some("video") => ExportFormat::Mp4,
            Some("audio") => ExportFormat::Wav,
            Some(_) => return Err(ToolError::new("format is video or audio.")),
        };
        let shape = match args.string_opt("shape")?.as_deref() {
            None | Some("original") => ExportShape::Original,
            Some("vertical") => ExportShape::Vertical,
            Some("square") => ExportShape::Square,
            Some("portrait") => ExportShape::Portrait,
            Some(_) => {
                return Err(ToolError::new(
                    "shape is original, vertical, square or portrait.",
                ));
            }
        };
        let height = match args.number_opt("height")? {
            Some(value) => {
                if value.fract() != 0.0 || !(144.0..=4320.0).contains(&value) {
                    return Err(ToolError::new("height is 144…4320."));
                }
                Some(value as u32)
            }
            None => None,
        };
        let codec = match args.string_opt("codec")?.as_deref() {
            None | Some("h264") => ExportCodec::H264,
            Some("hevc") => ExportCodec::Hevc,
            Some(_) => return Err(ToolError::new("codec is h264 or hevc.")),
        };
        let quality = match args.string_opt("quality")?.as_deref() {
            None | Some("high") => ExportQuality::High,
            Some("web") => ExportQuality::Web,
            Some(_) => return Err(ToolError::new("quality is high or web.")),
        };
        let include_audio = args.bool_opt("include_audio")?.unwrap_or(true);
        let loudness = match args.number_opt("loudness")? {
            Some(value) => {
                if !(-40.0..=-5.0).contains(&value) {
                    return Err(ToolError::new(
                        "loudness is a LUFS target, -40…-5 (like -14).",
                    ));
                }
                Some(value)
            }
            None => None,
        };
        let range_only = args.bool_opt("range_only")?.unwrap_or(false);
        let reframe_x = args.number_opt("reframe_x")?.unwrap_or(0.5).clamp(0.0, 1.0);
        let reframe_y = args.number_opt("reframe_y")?.unwrap_or(0.5).clamp(0.0, 1.0);
        let project = self.project().clone();
        let range = if range_only {
            if project.in_point.is_none() && project.out_point.is_none() {
                return Err(ToolError::new(
                    "There's no in/out range; set_in_out sets one.",
                ));
            }
            let a = project.in_point.unwrap_or(0.0).max(0.0);
            let b = project.out_point.unwrap_or_else(|| project.duration());
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            if hi - lo < 1.0 / project.fps.max(1e-6) {
                return Err(ToolError::new(
                    "There's no in/out range; set_in_out sets one.",
                ));
            }
            Some((lo, hi))
        } else {
            None
        };

        let expected_ext = if format == ExportFormat::Wav {
            "wav"
        } else {
            "mp4"
        };
        let target = if let Some(raw_path) = args.string_opt("path")? {
            if raw_path.trim().is_empty() {
                return Err(ToolError::new("path must not be empty"));
            }
            let out = absolute(&expand_tilde(&raw_path)).map_err(ToolError::new)?;
            let extension = out.extension().and_then(|ext| ext.to_str()).unwrap_or("");
            if !extension.eq_ignore_ascii_case(expected_ext) {
                return Err(ToolError::new(format!(
                    "export path must end in .{expected_ext} ({})",
                    if format == ExportFormat::Wav {
                        "an audio wav"
                    } else {
                        "this build exports mp4"
                    }
                )));
            }
            out
        } else {
            let folder = self.export_folder(&project)?;
            let raw_name = args.string_opt("name")?.unwrap_or_else(|| {
                project
                    .export_name
                    .clone()
                    .unwrap_or_else(|| self.editor.title().to_owned())
            });
            let base = sanitize_export_name(&raw_name);
            let mut candidate = folder.join(format!("{base}.{expected_ext}"));
            let mut n = 2;
            while candidate.exists()
                || self.exports.iter().any(|record| {
                    record.get("file").and_then(Value::as_str)
                        == Some(candidate.to_string_lossy().as_ref())
                })
            {
                candidate = folder.join(format!("{base} {n}.{expected_ext}"));
                n += 1;
            }
            if candidate.parent() != Some(folder.as_path()) {
                return Err(ToolError::new(format!(
                    "the export name {base:?} did not stay inside {}",
                    folder.display()
                )));
            }
            candidate
        };
        self.check_export_target(&target)?;
        let settings_echo = if format == ExportFormat::Wav {
            let mut ignored: Vec<&str> = Vec::new();
            for key in [
                "shape",
                "height",
                "codec",
                "quality",
                "reframe_x",
                "reframe_y",
            ] {
                if args.get(key).is_some_and(|value| !value.is_null()) {
                    ignored.push(key);
                }
            }
            let mut echo = Map::new();
            echo.insert("format".into(), json!("audio"));
            if let Some(value) = loudness {
                echo.insert("loudness".into(), json!(value));
            }
            echo.insert("range_only".into(), json!(range_only));
            echo.insert("include_audio".into(), json!(true));
            echo.insert("not_applied".into(), json!(ignored));
            Value::Object(echo)
        } else {
            let mut echo = Map::new();
            echo.insert("format".into(), json!("video"));
            echo.insert(
                "shape".into(),
                json!(match shape {
                    ExportShape::Original => "original",
                    ExportShape::Vertical => "vertical",
                    ExportShape::Square => "square",
                    ExportShape::Portrait => "portrait",
                }),
            );
            if let Some(value) = height {
                echo.insert("height".into(), json!(value));
            }
            echo.insert(
                "codec".into(),
                json!(match codec {
                    ExportCodec::H264 => "h264",
                    ExportCodec::Hevc => "hevc",
                }),
            );
            echo.insert(
                "quality".into(),
                json!(match quality {
                    ExportQuality::High => "high",
                    ExportQuality::Web => "web",
                }),
            );
            echo.insert("include_audio".into(), json!(include_audio));
            if let Some(value) = loudness {
                echo.insert("loudness".into(), json!(value));
            }
            echo.insert("range_only".into(), json!(range_only));
            echo.insert("reframe_x".into(), json!(round3(reframe_x)));
            echo.insert("reframe_y".into(), json!(round3(reframe_y)));
            echo.insert("not_applied".into(), json!(Vec::<&str>::new()));
            Value::Object(echo)
        };

        if format == ExportFormat::Wav {
            if !include_audio {
                return Err(ToolError::new(
                    "include_audio: false leaves nothing to write for format audio.",
                ));
            }
            if !project
                .clips
                .iter()
                .any(|clip| clip.kind == editroom_project::ClipKind::Audio)
            {
                return Err(ToolError::new("There's no sound on the timeline."));
            }
            // The audio export runs on the same ExportJob machinery as the
            // video export: wait / wait:false, timeout_seconds, cancel on
            // shutdown and export_status all behave the same way.
            let mut options = ComposedExportOptions {
                loudness_lufs: loudness,
                overwrite,
                range,
                ..ComposedExportOptions::default()
            };
            if let Some(auto) = &self.auto_save {
                options.protected_paths.push(auto.clone());
            }
            let started = Instant::now();
            let job = match self.editor.start_wav_export(target.clone(), options) {
                Ok(job) => job,
                Err(error) => {
                    self.record_export(json!({
                        "file": target.display().to_string(),
                        "status": format!("failed: {error}"),
                        "format": "audio",
                    }));
                    return Err(ToolError::new(format!("export failed to start: {error}")));
                }
            };
            if !wait {
                self.record_export(json!({
                    "file": target.display().to_string(),
                    "status": "started",
                    "format": "audio",
                }));
                return Ok(json!({
                    "file": target.display().to_string(),
                    "path": target.display().to_string(),
                    "status": "started",
                    "format": "audio",
                    "settings": settings_echo,
                    "note": "audio export started in the background; export_status says how it is going",
                }));
            }
            let stop = self.wait_for_export(&job, timeout_seconds, started);
            if stop.is_some() {
                job.cancel();
                let grace = Instant::now() + Duration::from_secs(5);
                while !job.is_finished() && Instant::now() < grace {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            return match job.wait() {
                Ok(report) => {
                    let (strategy, elapsed, ffprobe, audio) = report_parts(report);
                    let note = stop
                        .as_ref()
                        .map(|_| "completed before cancellation took effect");
                    let mut payload = self.finish_export_ok(
                        &target, strategy, elapsed, ffprobe, audio, loudness, note,
                    );
                    payload["format"] = json!("audio");
                    if let Some(audio) = payload.get("audio").cloned() {
                        payload["audio_mix"] = json!({
                            "normalized": audio["normalized"],
                            "gain_db": audio["gain_db"],
                            "limit_db": audio["limit_db"],
                        });
                    }
                    payload["settings"] = settings_echo;
                    Ok(payload)
                }
                Err(error) => {
                    let message = error.to_string();
                    let cancelled = message.to_lowercase().contains("cancel");
                    let status = match (&stop, cancelled) {
                        (Some(ExportStop::Shutdown), _) => "cancelled: shutdown".to_owned(),
                        (Some(ExportStop::Timeout(_)), true) => "cancelled: timeout".to_owned(),
                        _ => format!("failed: {message}"),
                    };
                    self.record_export(json!({
                        "file": target.display().to_string(),
                        "status": status,
                        "format": "audio",
                    }));
                    Err(ToolError::new(match &stop {
                        Some(ExportStop::Shutdown) => {
                            format!("export cancelled: server is shutting down ({message})")
                        }
                        Some(ExportStop::Timeout(seconds)) if cancelled => format!(
                            "export timed out after {seconds}s and was cancelled: {}",
                            target.display()
                        ),
                        Some(ExportStop::Timeout(seconds)) => format!(
                            "export failed while being cancelled after {seconds}s: {message}"
                        ),
                        None => format!("the export failed: {message}"),
                    }))
                }
            };
        }
        let settings = ExportSettings {
            format: ExportFormat::Mp4,
            height,
            codec,
            quality,
            include_audio,
            loudness,
            true_peak_db: None,
            shape,
            custom_size: None,
            reframe: (reframe_x, reframe_y),
            crop: None,
            range_only: range.is_some(),
        };
        let mut options = ComposedExportOptions::from_settings(&settings, &project)
            .map_err(|error| ToolError::new(format!("export failed to start: {error}")))?;
        options.range = range;
        options.overwrite = overwrite;
        if let Some(auto) = &self.auto_save {
            options.protected_paths.push(auto.clone());
        }
        // Captions: the same transcripts `set_captions` reads (the analysis
        // cache, or a fresh local whisper run when a provider is available);
        // the compositor draws them over the picture (hidden tracks draw
        // nothing via `caption_overlay`).
        if project.captions.is_some() {
            let (blocks, _unavailable) = editroom_analysis::caption_blocks(&project);
            options.caption_blocks = Some(blocks);
        }
        let size = {
            let (w, h) = options.reframe.render_size(project.width, project.height);
            format!("{w}×{h}")
        };
        let started = Instant::now();
        let job = match self.editor.start_composed_export(target.clone(), options) {
            Ok(job) => job,
            Err(error) => {
                self.record_export(json!({
                    "file": target.display().to_string(),
                    "status": format!("failed: {error}"),
                }));
                return Err(ToolError::new(format!("export failed to start: {error}")));
            }
        };
        if !wait {
            self.record_export(json!({
                "file": target.display().to_string(),
                "status": "started",
            }));
            return Ok(json!({
                "file": target.display().to_string(),
                "path": target.display().to_string(),
                "size": size,
                "status": "started",
                "settings": settings_echo,
                "note": "export started in the background; export_status says how it is going",
            }));
        }
        // Wait for completion, a timeout or a shutdown request.
        let stop = self.wait_for_export(&job, timeout_seconds, started);
        if let Some(reason) = stop {
            job.cancel();
            let grace = Instant::now() + Duration::from_secs(5);
            while !job.is_finished() && Instant::now() < grace {
                std::thread::sleep(Duration::from_millis(20));
            }
            let final_result = job.result().map(|result| match result {
                Ok(report) => Ok(report_parts(report)),
                Err(error) => Err(error.to_string()),
            });
            match final_result {
                Some(Ok((strategy, elapsed, ffprobe, audio))) => {
                    let mut payload = self.finish_export_ok(
                        &target,
                        strategy,
                        elapsed,
                        ffprobe,
                        audio,
                        loudness,
                        Some("completed before cancellation took effect"),
                    );
                    payload["settings"] = settings_echo.clone();
                    return Ok(payload);
                }
                Some(Err(message)) => {
                    let cancelled = message.to_lowercase().contains("cancel");
                    let status = match (&reason, cancelled) {
                        (ExportStop::Shutdown, _) => "cancelled: shutdown".to_owned(),
                        (ExportStop::Timeout(_), true) => "cancelled: timeout".to_owned(),
                        (ExportStop::Timeout(_), false) => format!("failed: {message}"),
                    };
                    self.record_export(json!({
                        "file": target.display().to_string(),
                        "status": status,
                    }));
                    return Err(ToolError::new(match &reason {
                        ExportStop::Shutdown => {
                            format!("export cancelled: server is shutting down ({message})")
                        }
                        ExportStop::Timeout(seconds) if cancelled => format!(
                            "export timed out after {seconds}s and was cancelled: {}",
                            target.display()
                        ),
                        ExportStop::Timeout(seconds) => format!(
                            "export failed while being cancelled after {seconds}s: {message}"
                        ),
                    }));
                }
                None => {
                    let status = match reason {
                        ExportStop::Shutdown => "cancelling: shutdown",
                        ExportStop::Timeout(_) => "cancelling: timeout",
                    };
                    self.record_export(json!({
                        "file": target.display().to_string(),
                        "status": status,
                    }));
                    return Err(ToolError::new(match reason {
                        ExportStop::Shutdown => format!(
                            "export cancellation was requested (server shutting down) but ffmpeg has not stopped yet: {}",
                            target.display()
                        ),
                        ExportStop::Timeout(seconds) => format!(
                            "export timed out after {seconds}s; cancellation was requested but ffmpeg has not stopped yet: {}",
                            target.display()
                        ),
                    }));
                }
            }
        }
        match job.wait() {
            Ok(report) => {
                let (strategy, elapsed, ffprobe, audio) = report_parts(report);
                let mut payload = self
                    .finish_export_ok(&target, strategy, elapsed, ffprobe, audio, loudness, None);
                payload["settings"] = settings_echo.clone();
                Ok(payload)
            }
            Err(error) => {
                let message = error.to_string();
                self.record_export(json!({
                    "file": target.display().to_string(),
                    "status": format!("failed: {message}"),
                }));
                Err(ToolError::new(format!("the export failed: {message}")))
            }
        }
    }

    /// Folder for a named export: the project's remembered export folder,
    /// else beside the project (or its --save file), else Movies, else the
    /// settings folder.
    fn export_folder(&self, project: &Project) -> Result<PathBuf, ToolError> {
        if let Some(dir) = project.export_dir.as_deref() {
            let expanded = expand_tilde(dir);
            if expanded.is_dir() {
                return Ok(expanded);
            }
        }
        if let Some(dir) = self
            .editor
            .project_path()
            .and_then(|path| path.parent())
            .or_else(|| self.auto_save.as_ref().and_then(|path| path.parent()))
        {
            return Ok(dir.to_path_buf());
        }
        if let Some(home) = std::env::var_os("HOME") {
            let movies = PathBuf::from(&home).join("Movies");
            if movies.is_dir() {
                return Ok(movies);
            }
            return Ok(PathBuf::from(home));
        }
        crate::settings::path()
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| ToolError::new("no folder to export into; pass path"))
    }

    /// Waits for an export job to finish, hit `timeout_seconds`, or see a
    /// shutdown request (`None` when it finished).
    fn wait_for_export(
        &self,
        job: &editroom_editor::ExportJob,
        timeout_seconds: f64,
        started: Instant,
    ) -> Option<ExportStop> {
        let timeout = Duration::from_secs_f64(timeout_seconds);
        loop {
            if job.is_finished() {
                return None;
            }
            if self.is_shutting_down() {
                return Some(ExportStop::Shutdown);
            }
            if started.elapsed() >= timeout {
                return Some(ExportStop::Timeout(round3(timeout_seconds)));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Records and returns a successful export's payload (`note` is set when
    /// the job completed just as a timeout/shutdown cancel was requested).
    #[allow(clippy::too_many_arguments)]
    fn finish_export_ok(
        &mut self,
        target: &Path,
        strategy: Value,
        elapsed: f64,
        ffprobe: Option<Value>,
        audio: Option<Value>,
        loudness_target: Option<f64>,
        note: Option<&str>,
    ) -> Value {
        let file_size = fs::metadata(target).ok().map(|meta| meta.len());
        let mut record = Map::new();
        record.insert("file".into(), json!(target.display().to_string()));
        record.insert("status".into(), json!("done"));
        record.insert("strategy".into(), strategy.clone());
        if let Some(Value::Object(probe)) = &ffprobe
            && let Some(duration) = probe.get("duration")
        {
            record.insert("duration".into(), duration.clone());
        }
        if let Some(audio) = &audio
            && let Some(lufs) = audio.get("loudness_lufs")
        {
            record.insert("loudness_lufs".into(), lufs.clone());
        }
        self.record_export(Value::Object(record));
        let mut payload = json!({
            "file": target.display().to_string(),
            "path": target.display().to_string(),
            "status": "done",
            "strategy": strategy,
            "elapsed_seconds": elapsed,
            "file_size_bytes": file_size,
            "ffprobe": ffprobe,
            "summary": self.summary(),
        });
        if let Some(audio) = audio {
            if let Some(lufs) = audio.get("loudness_lufs") {
                payload["loudness_lufs"] = lufs.clone();
                if let Some(target_lufs) = loudness_target
                    && let Some(lufs_value) = lufs.as_f64()
                    && (lufs_value - target_lufs).abs() > 1.0
                {
                    payload["note"] = json!(format!(
                        "The target was {:.0} LUFS; the sound is too quiet or too short to reach it.",
                        target_lufs
                    ));
                }
            }
            if let Some(peak) = audio.get("true_peak_dbtp") {
                payload["true_peak_dbtp"] = peak.clone();
            }
            payload["audio"] = audio;
        }
        if let Some(note) = note {
            match payload.get_mut("note") {
                Some(Value::String(existing)) => {
                    existing.push_str("; ");
                    existing.push_str(note);
                }
                _ => payload["note"] = json!(note),
            }
        }
        payload
    }

    fn record_export(&mut self, record: Value) {
        self.exports.push(record);
        if self.exports.len() > 20 {
            self.exports.remove(0);
        }
    }

    // ---- P2 parity tools (grades, transitions, speed, text, effects) ------

    /// Runs a change against a clone of the project and installs the result
    /// as one undo step through [`Editor::apply_project`].
    fn apply_project_change<T>(
        &mut self,
        labels: &mut Vec<String>,
        label: &str,
        change: impl FnOnce(&mut Project) -> Result<T, ToolError>,
    ) -> Result<T, ToolError> {
        let before = self.editor.revision();
        let mut target = self.project().clone();
        let value = change(&mut target)?;
        self.editor
            .apply_project(target, label)
            .map_err(|error| ToolError::new(error.to_string()))?;
        self.note_step(labels, before);
        Ok(value)
    }

    fn clips_json(&self, ids: &[ClipId]) -> Vec<Value> {
        let project = self.project();
        ids.iter()
            .filter_map(|id| project.clip(*id))
            .map(|clip| clip_json(project, clip))
            .collect()
    }

    fn ensure_clip_unlocked(&self, id: ClipId) -> Result<Clip, ToolError> {
        let clip = self
            .project()
            .clip(id)
            .cloned()
            .ok_or_else(|| ToolError::new(format!("No clip with id {}", uuid_string(id))))?;
        if self.project().is_locked(clip.track_id) {
            return Err(ToolError::new(format!(
                "track {} is locked; unlock it first",
                track_name(self.project(), clip.track_id)
            )));
        }
        Ok(clip)
    }

    fn tool_get_grade(&self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let clip = self.project().clip(id).expect("clip_arg checked the clip");
        let grade = clip.grade.clone().unwrap_or_default();
        Ok(json!({
            "clip_id": uuid_string(id),
            "grade": serde_json::to_value(&grade).unwrap_or(Value::Null),
            "graded": clip.grade.as_ref().is_some_and(|g| g.is_graded()),
            "clip": clip_json(self.project(), clip),
        }))
    }

    fn tool_set_grade(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let clips = self.clip_ids_or_single(args)?;
        let look_raw = args.string_opt("look")?;
        let look_intensity = args.number_opt("look_intensity")?;
        let exposure = args.number_opt("exposure")?;
        let contrast = args.number_opt("contrast")?;
        let saturation = args.number_opt("saturation")?;
        let temperature = args.number_opt("temperature")?;
        let tint = args.number_opt("tint")?;
        let shadows_level = args.number_opt("shadows_level")?;
        let midtones_level = args.number_opt("midtones_level")?;
        let highlights_level = args.number_opt("highlights_level")?;
        let enabled = args.bool_opt("enabled")?;
        let look_expects = args.string_opt("look_expects")?;
        if look_raw.is_none()
            && look_intensity.is_none()
            && exposure.is_none()
            && contrast.is_none()
            && saturation.is_none()
            && temperature.is_none()
            && tint.is_none()
            && shadows_level.is_none()
            && midtones_level.is_none()
            && highlights_level.is_none()
            && enabled.is_none()
            && look_expects.is_none()
        {
            return Err(ToolError::new(
                "Nothing to change: give clip_ids and at least one setting.",
            ));
        }
        let look = match &look_raw {
            Some(raw) => validate_look(raw)?,
            None => None,
        };
        let look_given = look_raw.is_some();
        let look_expects = match look_expects.as_deref() {
            Some("log") => Some(true),
            Some("rec709") => Some(false),
            Some(other) => {
                return Err(ToolError::new(format!(
                    "look_expects is log or rec709 (got {other})."
                )));
            }
            None => None,
        };
        for id in &clips {
            let clip = self.ensure_clip_unlocked(*id)?;
            match clip.kind {
                ClipKind::Video | ClipKind::Image => {}
                ClipKind::Audio => {
                    return Err(ToolError::new(format!(
                        "clip {} is sound; it has no color",
                        uuid_string(*id)
                    )));
                }
                ClipKind::Text => {
                    return Err(ToolError::new(format!(
                        "clip {} is a title: its color, outline and shadow are set with set_title_style",
                        uuid_string(*id)
                    )));
                }
                ClipKind::Solid => {
                    return Err(ToolError::new(format!(
                        "clip {} is a solid: its color is set with set_solid_color",
                        uuid_string(*id)
                    )));
                }
            }
        }
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Color", |project| {
            for id in &clips {
                let clip = project
                    .clips
                    .iter_mut()
                    .find(|c| c.id == *id)
                    .ok_or_else(|| {
                        ToolError::new(format!("clip {} disappeared", uuid_string(*id)))
                    })?;
                let mut grade = clip.grade.clone().unwrap_or_default();
                if look_given {
                    grade.look = look.clone();
                }
                if let Some(v) = look_intensity {
                    grade.look_intensity = v.clamp(0.0, 1.0);
                }
                if let Some(v) = exposure {
                    grade.exposure = v.clamp(-2.0, 2.0);
                }
                if let Some(v) = contrast {
                    grade.contrast = v.clamp(-50.0, 50.0);
                }
                if let Some(v) = saturation {
                    grade.saturation = v.clamp(-100.0, 100.0);
                }
                if let Some(v) = temperature {
                    grade.temperature = v.clamp(-50.0, 50.0);
                }
                if let Some(v) = tint {
                    grade.tint = v.clamp(-50.0, 50.0);
                }
                if let Some(v) = shadows_level {
                    grade.shadows_level = v.clamp(-100.0, 100.0);
                }
                if let Some(v) = midtones_level {
                    grade.midtones_level = v.clamp(-100.0, 100.0);
                }
                if let Some(v) = highlights_level {
                    grade.highlights_level = v.clamp(-100.0, 100.0);
                }
                if let Some(enabled) = enabled {
                    grade.off = !enabled;
                }
                if let Some(log) = look_expects {
                    grade.look_is_log = if log { Some(true) } else { None };
                }
                clip.grade = if grade.is_neutral() {
                    None
                } else {
                    Some(grade)
                };
            }
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clips".into(), json!(self.clips_json(&clips)));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_add_transition(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let kind_raw = args.string_req("kind")?;
        let duration = args.number_opt("duration")?.unwrap_or(0.5);
        if !duration.is_finite() || duration < 0.0 {
            return Err(ToolError::new("duration must be a non-negative number"));
        }
        let kind = match kind_raw.trim().to_ascii_lowercase().as_str() {
            "dissolve" => Some(TransitionKind::Dissolve),
            "dip_to_black" | "diptoblack" | "dip-to-black" => Some(TransitionKind::DipToBlack),
            "wipe" => Some(TransitionKind::Wipe),
            "none" => None,
            _ => {
                return Err(ToolError::new(
                    "kind is dissolve, dipToBlack, wipe or none.",
                ));
            }
        };
        let mut labels = Vec::new();
        match kind {
            Some(kind) => {
                let transition = Transition {
                    kind,
                    duration,
                    ..Transition::default()
                };
                self.apply(&mut labels, |editor| {
                    editor.set_transition(id, Some(transition))
                })?;
            }
            None => {
                self.apply(&mut labels, |editor| editor.remove_transition(id))?;
            }
        }
        let changed = !labels.is_empty();
        let clip = self.project().clip(id).expect("checked");
        let mut extra = Map::new();
        extra.insert(
            "transition_in".into(),
            serde_json::to_value(&clip.transition_in).unwrap_or(Value::Null),
        );
        extra.insert("clip".into(), clip_json(self.project(), clip));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_speed(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let speed = args.number_req("speed")?;
        if !speed.is_finite() || !(0.05..=100.0).contains(&speed) {
            return Err(ToolError::new("speed must be between 0.05 and 100."));
        }
        self.ensure_clip_unlocked(id)?;
        let mut labels = Vec::new();
        self.apply(&mut labels, |editor| editor.set_speed(&[id], speed, false))?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert(
            "clips".into(),
            json!(self.clips_json(&linked_group(self.project(), id))),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_speed_ramp(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let clip = self.ensure_clip_unlocked(id)?;
        if !clip.plays_source() {
            return Err(ToolError::new("Only video and sound clips have a speed."));
        }
        let ids: Vec<ClipId> = linked_group(self.project(), id)
            .into_iter()
            .filter(|cid| {
                self.project()
                    .clip(*cid)
                    .is_some_and(|c| !self.project().is_locked(c.track_id))
            })
            .collect();
        let mut labels = Vec::new();
        if args.bool_opt("remove")?.unwrap_or(false) {
            self.apply_project_change(&mut labels, "No ramp", |project| {
                project.retime(&ids, false, |c| c.ramp = None);
                Ok(())
            })?;
            let changed = !labels.is_empty();
            let mut extra = Map::new();
            extra.insert("clips".into(), json!(self.clips_json(&ids)));
            return Ok(self.edit_result(extra, &labels, changed));
        }
        let Some(speed_raw) = args.number_opt("speed")? else {
            return Err(ToolError::new("speed is needed (or remove: true)."));
        };
        let speed = speed_raw.clamp(0.05, 100.0);
        let s0 = clip.source_start;
        let length = clip.source_length().max(1e-6);
        let s1 = s0 + length;
        let ease = args.number_opt("ease")?.unwrap_or(0.4).max(0.04);
        let around = args.number_opt("around")?.unwrap_or(1.0).clamp(0.05, 100.0);
        let from = args.number_opt("from")?.map(|value| value.clamp(s0, s1));
        let to = args
            .number_opt("to")?
            .map(|value| value.clamp(from.unwrap_or(s0), s1));
        if from.is_none() && to.is_none() {
            return Err(ToolError::new(
                "Give from and/or to (seconds in the file); for one speed throughout, use set_speed.",
            ));
        }
        let f = |s: f64| ((s - s0) / length).clamp(0.0, 1.0);
        let mut points = (0.0, 0.0, 1.0, 1.0);
        if let Some(from) = from
            && from > s0 + 1e-3
        {
            points.0 = f(from - ease);
            points.1 = f(from);
        }
        if let Some(to) = to
            && to < s1 - 1e-3
        {
            points.2 = f(to);
            points.3 = f(to + ease);
        }
        if points.1 - points.0 < 0.001 && points.3 - points.2 < 0.001 {
            return Err(ToolError::new(format!(
                "That ramp would sit outside the clip: from and to should be inside its part of the file ({:.2}–{:.2}s).",
                s0, s1
            )));
        }
        let label = if speed < around {
            "Slow-mo ramp"
        } else {
            "Speed ramp"
        };
        self.apply_project_change(&mut labels, label, |project| {
            project
                .set_ramp(&ids, speed, points, around, around, false)
                .map_err(|error| ToolError::new(error.to_string()))?;
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clips".into(), json!(self.clips_json(&ids)));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_duplicate(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let start = match args.number_opt("start")? {
            Some(value) => Some(snap_time(self.project(), value, "start")?),
            None => None,
        };
        let mut labels = Vec::new();
        let copies = self.apply_project_change(&mut labels, "Duplicate", |project| {
            let copies = project
                .duplicate_clips(&[id])
                .map_err(|error| ToolError::new(error.to_string()))?;
            if copies.is_empty() {
                return Err(ToolError::new(
                    "nothing to duplicate: the clip is locked or gone",
                ));
            }
            if let Some(start) = start {
                let first = copies
                    .iter()
                    .filter_map(|c| project.clip(*c))
                    .map(|c| c.start)
                    .fold(f64::INFINITY, f64::min);
                let delta = start - first;
                if delta.abs() > 1e-9 {
                    project
                        .move_clips(&copies, delta, editroom_project::MoveOptions::default())
                        .map_err(|error| ToolError::new(error.to_string()))?;
                }
            }
            Ok(copies)
        })?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert(
            "copied_ids".into(),
            json!(copies.iter().map(|id| uuid_string(*id)).collect::<Vec<_>>()),
        );
        extra.insert("copies".into(), json!(self.clips_json(&copies)));
        extra.insert(
            "copy".into(),
            json!(self.clips_json(&copies).into_iter().next()),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_freeze_frame(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let clip = self.ensure_clip_unlocked(id)?;
        if clip.kind != ClipKind::Video {
            return Err(ToolError::new(format!(
                "clip {} is {}; freeze frame works on video clips",
                uuid_string(id),
                kind_str(clip.kind)
            )));
        }
        let at = match args.number_opt("at")? {
            Some(value) => snap_time(self.project(), value, "at")?,
            None => clip.start + clip.duration / 2.0,
        };
        let seconds = args.number_opt("seconds")?.unwrap_or(2.0);
        if !seconds.is_finite() || seconds <= 0.0 {
            return Err(ToolError::new("seconds must be a positive number"));
        }
        let mut labels = Vec::new();
        let new_id = self.apply(&mut labels, |editor| editor.freeze_frame(id, at, seconds))?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clip_id".into(), json!(uuid_string(new_id)));
        extra.insert(
            "clip".into(),
            json!(clip_json(
                self.project(),
                self.project().clip(new_id).expect("new clip")
            )),
        );
        extra.insert(
            "clips".into(),
            json!(self.clips_json(&linked_group(self.project(), new_id))),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_add_text(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let words = args.string_req("text")?.trim().to_string();
        if words.is_empty() {
            return Err(ToolError::new("The title needs some text."));
        }
        let fps = self.project().fps.max(1.0 / 1000.0);
        let raw_start = args.number_opt("start")?.unwrap_or(0.0).max(0.0);
        if !raw_start.is_finite() {
            return Err(ToolError::new("start is not a number"));
        }
        let start = self.project().snap_frame(raw_start);
        let raw_duration = args.number_opt("duration")?.unwrap_or(3.0);
        if !raw_duration.is_finite() || raw_duration <= 0.0 {
            return Err(ToolError::new("duration must be a positive number"));
        }
        let minimum = MIN_CLIP.max(1.0 / fps);
        if raw_duration < minimum - 1e-9 {
            return Err(ToolError::new(format!(
                "duration {raw_duration}s is shorter than the minimum clip length {minimum:.6}s"
            )));
        }
        let duration = self.project().snap_frame(raw_duration);
        if duration < minimum - 1e-9 {
            return Err(ToolError::new(format!(
                "duration {raw_duration}s snaps to {duration:.6}s, shorter than the minimum clip length {minimum:.6}s"
            )));
        }
        let explicit_track = match args.string_opt("track")? {
            Some(raw) => {
                let (kind, index) = parse_track_ref(self.project(), &raw)?;
                if kind != TrackKind::Video {
                    return Err(ToolError::new(format!(
                        "{raw} is an audio track; titles sit on video tracks"
                    )));
                }
                let track = self.project().video_tracks[index].id;
                if self.project().is_locked(track) {
                    return Err(ToolError::new(format!(
                        "track {raw} is locked; unlock it before adding a title"
                    )));
                }
                Some(track)
            }
            None => None,
        };
        let text = editroom_project::TextStyle {
            string: words,
            ..editroom_project::TextStyle::default()
        };
        let mut labels = Vec::new();
        let id = self.apply_project_change(&mut labels, "Add Title", |project| {
            let track = match explicit_track {
                Some(track) => track,
                None => {
                    let free = project
                        .video_tracks
                        .iter()
                        .skip(1)
                        .find(|track| {
                            !project.clips.iter().any(|clip| {
                                clip.track_id == track.id
                                    && clip.start < start + duration
                                    && clip.end() > start
                            })
                        })
                        .map(|track| track.id);
                    match free {
                        Some(track) => track,
                        None => project.add_track(TrackKind::Video),
                    }
                }
            };
            let clip = Clip {
                id: ClipId::new_v4(),
                track_id: track,
                kind: ClipKind::Text,
                start,
                duration,
                text: text.clone(),
                ..Clip::default()
            };
            let id = clip.id;
            project.clips.push(clip);
            if explicit_track.is_some() {
                project.resolve_overlaps(&[id]);
            }
            Ok(id)
        })?;
        let changed = !labels.is_empty();
        let clip = self.project().clip(id).expect("new title");
        let track_label = track_name(self.project(), clip.track_id);
        let mut extra = Map::new();
        extra.insert("clip_id".into(), json!(uuid_string(id)));
        extra.insert("clip".into(), json!(clip_json(self.project(), clip)));
        extra.insert("track".into(), json!(track_label));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_reverse_clip(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let mut labels = Vec::new();
        let clips = self.apply(&mut labels, |editor| editor.reverse(&[id]))?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert(
            "reversed".into(),
            json!(
                self.project()
                    .clip(id)
                    .and_then(|c| c.reversed)
                    .unwrap_or(false)
            ),
        );
        extra.insert("clips".into(), json!(self.clips_json(&clips)));
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_add_track(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let kind_raw = args.string_req("kind")?;
        let kind = match kind_raw.trim().to_ascii_lowercase().as_str() {
            "video" => TrackKind::Video,
            "audio" => TrackKind::Audio,
            _ => return Err(ToolError::new("kind is video or audio.")),
        };
        let label = args.string_opt("label")?;
        let mut labels = Vec::new();
        let track = self.apply_project_change(&mut labels, "Add Track", |project| {
            let track = project.add_track(kind);
            if let Some(label) = label.as_deref() {
                let trimmed = label.trim();
                let name = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
                let tracks = match kind {
                    TrackKind::Video => &mut project.video_tracks,
                    TrackKind::Audio => &mut project.audio_tracks,
                };
                if let Some(found) = tracks.iter_mut().find(|t| t.id == track) {
                    found.name = name;
                }
            }
            Ok(track)
        })?;
        let changed = !labels.is_empty();
        let project = self.project();
        let (track_kind, index) = project.track_index(track).unwrap_or((kind, 0));
        let mut extra = Map::new();
        extra.insert("track_id".into(), json!(uuid_string(track)));
        extra.insert(
            "track_name".into(),
            json!(format_track_name(track_kind, index)),
        );
        extra.insert(
            "track".into(),
            json!(track_details(
                project,
                project.track(track).expect("added track")
            )),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_sequence(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let width_raw = args.number_req("width")?;
        let height_raw = args.number_req("height")?;
        let dim = |value: f64, what: &str| -> Result<u32, ToolError> {
            if !value.is_finite() || value < 2.0 || value > 16384.0 || value.fract() != 0.0 {
                return Err(ToolError::new(format!(
                    "{what} must be a whole number between 2 and 16384"
                )));
            }
            Ok(value as u32)
        };
        let width = dim(width_raw, "width")?;
        let height = dim(height_raw, "height")?;
        let fps = args.number_opt("fps")?;
        if let Some(fps) = fps
            && (!fps.is_finite() || fps <= 0.0 || fps > 1000.0)
        {
            return Err(ToolError::new(
                "fps must be a positive number (at most 1000)",
            ));
        }
        let hdr = args.bool_opt("hdr")?;
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Set Sequence", |project| {
            project
                .set_sequence(width, height)
                .map_err(|error| ToolError::new(error.to_string()))?;
            if let Some(fps) = fps {
                project
                    .set_fps(fps)
                    .map_err(|error| ToolError::new(error.to_string()))?;
            }
            if let Some(hdr) = hdr {
                project.set_hdr(hdr);
            }
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let project = self.project();
        let mut extra = Map::new();
        extra.insert(
            "sequence".into(),
            json!({
                "width": project.width,
                "height": project.height,
                "fps": project.fps,
                "hdr": project.hdr.unwrap_or(false),
                "duration": round3(project.duration()),
            }),
        );
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_effects(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let clip = self.ensure_clip_unlocked(id)?;
        let effect_keys = [
            "voice_isolation",
            "equalizer",
            "hue_saturation",
            "levels",
            "mask",
            "blend",
            "grain",
            "green_screen",
        ];
        let provided: Vec<&str> = effect_keys
            .iter()
            .copied()
            .filter(|key| args.get(key).is_some())
            .collect();
        if provided.is_empty() {
            return Err(ToolError::new(
                "Nothing to change: give clip_id and at least one of voice_isolation, equalizer, hue_saturation, levels, mask, blend, grain or green_screen.",
            ));
        }
        let is_audio = clip.kind == ClipKind::Audio;
        let sound_ids: Vec<ClipId> = if is_audio {
            vec![clip.id]
        } else if let Some(link) = clip.link_id {
            self.project()
                .clips
                .iter()
                .filter(|c| c.kind == ClipKind::Audio && c.link_id == Some(link))
                .map(|c| c.id)
                .collect()
        } else {
            Vec::new()
        };
        let clip_display = clip
            .asset_id
            .and_then(|asset| self.project().asset(asset))
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| match clip.kind {
                ClipKind::Solid => "Solid".to_string(),
                ClipKind::Text => "Title".to_string(),
                _ => uuid_string(clip.id),
            });

        // ---- Sound effects: voice_isolation / equalizer --------------------
        #[derive(Clone)]
        struct VoicePatch {
            removed: bool,
            on: Option<bool>,
            amount: Option<f64>,
        }
        #[derive(Clone)]
        struct EqPatch {
            removed: bool,
            preset: Option<Equalizer>,
            on: Option<bool>,
            bass: Option<f64>,
            mid: Option<f64>,
            treble: Option<f64>,
            low_cut: Option<bool>,
        }
        let mut voice_patch: Option<VoicePatch> = None;
        if let Some(value) = args.get("voice_isolation") {
            let removed = effect_removed(value, "voice_isolation")?;
            let mut patch = VoicePatch {
                removed,
                on: None,
                amount: None,
            };
            if !removed {
                let empty = Map::new();
                let object = effect_object(value, "voice_isolation", &["remove", "on", "amount"])?
                    .unwrap_or(&empty);
                let oa = Args { map: object };
                patch.on = oa.bool_opt("on")?;
                patch.amount = oa.number_opt("amount")?;
            }
            if sound_ids.is_empty() {
                return Err(ToolError::new(format!(
                    "{clip_display} has no sound to enhance."
                )));
            }
            voice_patch = Some(patch);
        }
        let mut eq_patch: Option<EqPatch> = None;
        if let Some(value) = args.get("equalizer") {
            let removed = effect_removed(value, "equalizer")?;
            let mut patch = EqPatch {
                removed,
                preset: None,
                on: None,
                bass: None,
                mid: None,
                treble: None,
                low_cut: None,
            };
            if !removed {
                let empty = Map::new();
                let object = effect_object(
                    value,
                    "equalizer",
                    &["remove", "on", "preset", "bass", "mid", "treble", "low_cut"],
                )?
                .unwrap_or(&empty);
                let oa = Args { map: object };
                if let Some(preset_key) = oa.string_opt("preset")? {
                    let key = preset_key.trim().to_lowercase();
                    if key != "flat" {
                        let found = EqualizerPreset::ALL
                            .iter()
                            .copied()
                            .find(|preset| preset.key() == key)
                            .ok_or_else(|| {
                                let mut keys: Vec<String> = vec!["flat".to_string()];
                                keys.extend(EqualizerPreset::ALL.iter().map(|p| p.key()));
                                ToolError::new(format!("preset is one of {}.", keys.join(", ")))
                            })?;
                        patch.preset = Some(found.equalizer());
                    } else {
                        patch.preset = Some(Equalizer::default());
                    }
                }
                patch.on = oa.bool_opt("on")?;
                patch.bass = oa.number_opt("bass")?;
                patch.mid = oa.number_opt("mid")?;
                patch.treble = oa.number_opt("treble")?;
                patch.low_cut = oa.bool_opt("low_cut")?;
            }
            if sound_ids.is_empty() {
                return Err(ToolError::new(format!(
                    "{clip_display} has no sound to equalize."
                )));
            }
            eq_patch = Some(patch);
        }

        // ---- Picture effects ------------------------------------------------
        let mut mask_patch: Option<Option<ClipMask>> = None;
        if let Some(value) = args.get("mask") {
            mask_patch = Some(if effect_removed(value, "mask")? {
                None
            } else {
                let empty = Map::new();
                let object = effect_object(
                    value,
                    "mask",
                    &[
                        "remove", "on", "x", "y", "width", "height", "corners", "feather", "shadow",
                    ],
                )?
                .unwrap_or(&empty);
                let oa = Args { map: object };
                let mut m = clip.mask.clone().unwrap_or_default();
                m.on = oa.bool_opt("on")?.unwrap_or(true);
                if let Some(v) = oa.number_opt("x")? {
                    m.x = v.clamp(-1.0, 2.0);
                }
                if let Some(v) = oa.number_opt("y")? {
                    m.y = v.clamp(-1.0, 2.0);
                }
                if let Some(v) = oa.number_opt("width")? {
                    m.width = v.clamp(0.02, 2.0);
                }
                if let Some(v) = oa.number_opt("height")? {
                    m.height = v.clamp(0.02, 2.0);
                }
                if let Some(v) = oa.number_opt("corners")? {
                    m.corners = v.clamp(0.0, 100.0);
                }
                if let Some(v) = oa.number_opt("feather")? {
                    m.feather = v.clamp(0.0, 200.0);
                }
                if let Some(v) = oa.number_opt("shadow")? {
                    m.shadow = Some(v.clamp(0.0, 100.0));
                }
                Some(m)
            });
        }
        let mut green_patch: Option<Option<ChromaKey>> = None;
        if let Some(value) = args.get("green_screen") {
            green_patch = Some(if effect_removed(value, "green_screen")? {
                None
            } else {
                if clip.kind == ClipKind::Solid {
                    return Err(ToolError::new("A solid has no screen to take out."));
                }
                let empty = Map::new();
                let object = effect_object(
                    value,
                    "green_screen",
                    &["remove", "on", "screen", "threshold", "feather"],
                )?
                .unwrap_or(&empty);
                let oa = Args { map: object };
                let mut k = clip.green_screen.clone().unwrap_or_default();
                k.on = oa.bool_opt("on")?.unwrap_or(true);
                if let Some(screen) = oa.string_opt("screen")? {
                    match screen.trim().to_ascii_lowercase().as_str() {
                        "green" => k.blue = false,
                        "blue" => k.blue = true,
                        other => {
                            return Err(ToolError::new(format!(
                                "screen is green or blue (got {other})."
                            )));
                        }
                    }
                }
                if let Some(v) = oa.number_opt("threshold")? {
                    k.threshold = v.clamp(0.0, 100.0);
                }
                if let Some(v) = oa.number_opt("feather")? {
                    k.feather = v.clamp(0.0, 100.0);
                }
                Some(k)
            });
        }
        let mut blend_patch: Option<Option<editroom_project::ClipBlend>> = None;
        if let Some(value) = args.get("blend") {
            blend_patch = Some(if effect_removed(value, "blend")? {
                None
            } else {
                let empty = Map::new();
                let object = effect_object(value, "blend", &["remove", "on", "mode", "opacity"])?
                    .unwrap_or(&empty);
                let oa = Args { map: object };
                let mut b = clip.blend.clone().unwrap_or_default();
                b.on = oa.bool_opt("on")?.unwrap_or(true);
                if let Some(name) = oa.string_opt("mode")? {
                    let mode = BlendMode::from_key(&name).ok_or_else(|| {
                        let keys: Vec<String> = [
                            BlendMode::Normal,
                            BlendMode::Darken,
                            BlendMode::Multiply,
                            BlendMode::ColorBurn,
                            BlendMode::LinearBurn,
                            BlendMode::Lighten,
                            BlendMode::Screen,
                            BlendMode::ColorDodge,
                            BlendMode::Add,
                            BlendMode::Overlay,
                            BlendMode::SoftLight,
                            BlendMode::HardLight,
                            BlendMode::Difference,
                            BlendMode::Exclusion,
                            BlendMode::Hue,
                            BlendMode::Saturation,
                            BlendMode::Color,
                            BlendMode::Luminosity,
                        ]
                        .iter()
                        .map(|m| m.key())
                        .collect();
                        ToolError::new(format!(
                            "No blend mode {name}. One of: {}.",
                            keys.join(", ")
                        ))
                    })?;
                    b.mode = mode;
                }
                if let Some(v) = oa.number_opt("opacity")? {
                    b.opacity = v.clamp(0.0, 100.0);
                }
                Some(b)
            });
        }
        let mut grain_patch: Option<Option<FilmGrain>> = None;
        if let Some(value) = args.get("grain") {
            grain_patch = Some(if effect_removed(value, "grain")? {
                None
            } else {
                let empty = Map::new();
                let object = effect_object(
                    value,
                    "grain",
                    &["remove", "on", "amount", "size", "roughness", "chroma"],
                )?
                .unwrap_or(&empty);
                let oa = Args { map: object };
                let mut g = clip.grain.clone().unwrap_or_default();
                g.on = oa.bool_opt("on")?.unwrap_or(true);
                if let Some(v) = oa.number_opt("amount")? {
                    g.amount = v.clamp(0.0, 100.0);
                }
                if let Some(v) = oa.number_opt("size")? {
                    g.size = v.clamp(0.0, 100.0);
                }
                if let Some(v) = oa.number_opt("roughness")? {
                    g.roughness = v.clamp(0.0, 100.0);
                }
                if let Some(v) = oa.number_opt("chroma")? {
                    g.chroma = Some(v.clamp(0.0, 100.0));
                }
                Some(g)
            });
        }
        let footage = matches!(clip.kind, ClipKind::Video | ClipKind::Image);
        let mut hue_patch: Option<Option<HueSaturation>> = None;
        if let Some(value) = args.get("hue_saturation") {
            if effect_removed(value, "hue_saturation")? {
                hue_patch = Some(None);
            } else {
                if !footage {
                    return Err(ToolError::new("Hue/Saturation is for video and photos."));
                }
                let empty = Map::new();
                let object = effect_object(
                    value,
                    "hue_saturation",
                    &["remove", "on", "range", "hue", "saturation", "lightness"],
                )?
                .unwrap_or(&empty);
                let oa = Args { map: object };
                let mut v = clip.hue_saturation.clone().unwrap_or_default();
                v.on = oa.bool_opt("on")?.unwrap_or(true);
                let range = match oa.string_opt("range")?.as_deref() {
                    None | Some("") => HueRange::Master,
                    Some(raw) => match raw.trim().to_ascii_lowercase().as_str() {
                        "master" => HueRange::Master,
                        "reds" => HueRange::Reds,
                        "yellows" => HueRange::Yellows,
                        "greens" => HueRange::Greens,
                        "cyans" => HueRange::Cyans,
                        "blues" => HueRange::Blues,
                        "magentas" => HueRange::Magentas,
                        other => {
                            return Err(ToolError::new(format!(
                                "range is master, reds, yellows, greens, cyans, blues or magentas (got {other})."
                            )));
                        }
                    },
                };
                let mut shift = v.shift(range);
                if let Some(x) = oa.number_opt("hue")? {
                    shift.hue = x.clamp(-180.0, 180.0);
                }
                if let Some(x) = oa.number_opt("saturation")? {
                    shift.saturation = x.clamp(-100.0, 100.0);
                }
                if let Some(x) = oa.number_opt("lightness")? {
                    shift.lightness = x.clamp(-100.0, 100.0);
                }
                if shift.is_zero() {
                    v.shifts.remove(&range);
                } else {
                    v.shifts.insert(range, shift);
                }
                hue_patch = Some(Some(v));
            }
        }
        let mut levels_patch: Option<Option<LevelsAdjust>> = None;
        if let Some(value) = args.get("levels") {
            if effect_removed(value, "levels")? {
                levels_patch = Some(None);
            } else {
                if !footage {
                    return Err(ToolError::new("Levels is for video and photos."));
                }
                let empty = Map::new();
                let object = effect_object(
                    value,
                    "levels",
                    &["remove", "on", "black", "white", "midtones"],
                )?
                .unwrap_or(&empty);
                let oa = Args { map: object };
                let mut v = clip.levels.clone().unwrap_or_default();
                v.on = oa.bool_opt("on")?.unwrap_or(true);
                if let Some(x) = oa.number_opt("black")? {
                    v.black = x.clamp(0.0, 254.0);
                }
                if let Some(x) = oa.number_opt("white")? {
                    v.white = x.clamp(1.0, 255.0);
                }
                if let Some(x) = oa.number_opt("midtones")? {
                    v.midtones = v.midtones_at(x);
                }
                if v.white <= v.black {
                    v.white = (v.black + 1.0).min(255.0);
                }
                levels_patch = Some(Some(v));
            }
        }

        let picture_fields_touched = mask_patch.is_some()
            || green_patch.is_some()
            || blend_patch.is_some()
            || grain_patch.is_some()
            || hue_patch.is_some()
            || levels_patch.is_some();
        if is_audio {
            if picture_fields_touched {
                return Err(ToolError::new(
                    "Sound takes voice_isolation and equalizer; the other effects are for pictures.",
                ));
            }
        } else if !clip.is_transformable() {
            return Err(ToolError::new(if clip.kind == ClipKind::Text {
                "Titles have their own outline and shadow: set_title_style."
            } else {
                "Sound has no picture."
            }));
        }
        let (voice_patch, eq_patch) = (voice_patch, eq_patch);
        let (mask_patch, green_patch, blend_patch) = (mask_patch, green_patch, blend_patch);
        let (grain_patch, hue_patch, levels_patch) = (grain_patch, hue_patch, levels_patch);
        let sound_targets = sound_ids.clone();
        let picture_target = (!is_audio).then_some(id);
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Effects", |project| {
            for sound_id in &sound_targets {
                let Some(sound) = project.clips.iter_mut().find(|c| c.id == *sound_id) else {
                    continue;
                };
                if let Some(patch) = &voice_patch {
                    if patch.removed {
                        sound.voice_isolation = None;
                    } else {
                        let mut e = sound.voice_isolation.clone().unwrap_or_default();
                        e.on = patch.on.unwrap_or(true);
                        if let Some(amount) = patch.amount {
                            e.amount = amount.clamp(0.0, 100.0);
                        }
                        sound.voice_isolation = Some(e);
                    }
                }
                if let Some(patch) = &eq_patch {
                    if patch.removed {
                        sound.eq = None;
                    } else {
                        let mut e = patch
                            .preset
                            .clone()
                            .or_else(|| sound.eq.clone())
                            .unwrap_or_default();
                        e.on = patch.on.unwrap_or(true);
                        if let Some(v) = patch.bass {
                            e.bass = v.clamp(Equalizer::DB_RANGE.0, Equalizer::DB_RANGE.1);
                        }
                        if let Some(v) = patch.mid {
                            e.mid = v.clamp(Equalizer::DB_RANGE.0, Equalizer::DB_RANGE.1);
                        }
                        if let Some(v) = patch.treble {
                            e.treble = v.clamp(Equalizer::DB_RANGE.0, Equalizer::DB_RANGE.1);
                        }
                        if let Some(cut) = patch.low_cut {
                            e.cut_rumble = cut;
                        }
                        sound.eq = Some(e);
                    }
                }
            }
            if let Some(target) = picture_target
                && let Some(picture) = project.clips.iter_mut().find(|c| c.id == target)
            {
                if let Some(patch) = &mask_patch {
                    picture.mask = patch.clone();
                }
                if let Some(patch) = &green_patch {
                    picture.green_screen = patch.clone();
                }
                if let Some(patch) = &blend_patch {
                    picture.blend = patch.clone();
                }
                if let Some(patch) = &grain_patch {
                    picture.grain = patch.clone();
                }
                if let Some(patch) = &hue_patch {
                    picture.hue_saturation = patch.clone();
                }
                if let Some(patch) = &levels_patch {
                    picture.levels = patch.clone();
                }
            }
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let mut affected = vec![id];
        if !is_audio && (voice_patch.is_some() || eq_patch.is_some()) {
            affected.extend(sound_targets.iter().copied());
        }
        let mut extra = Map::new();
        extra.insert("clips".into(), json!(self.clips_json(&affected)));
        // Effects stored on the model that the current composed renderer does
        // not draw yet are reported, never silently implied to be visible.
        let mut unsupported = Vec::new();
        if let Some(picture) = self.project().clip(id)
            && picture.kind != ClipKind::Audio
        {
            if picture.mask.as_ref().is_some_and(|m| m.on) {
                unsupported.push("mask");
            }
            if picture.green_screen.as_ref().is_some_and(|k| k.on) {
                unsupported.push("green_screen");
            }
            if picture
                .hue_saturation
                .as_ref()
                .is_some_and(|h| h.on && !h.is_neutral())
            {
                unsupported.push("hue_saturation");
            }
            if picture
                .levels
                .as_ref()
                .is_some_and(|l| l.on && !l.is_neutral())
            {
                unsupported.push("levels");
            }
            if picture.grain.as_ref().is_some_and(|g| g.on) {
                unsupported.push("grain");
            }
        }
        extra.insert("unsupported_effects".into(), json!(unsupported));
        if !unsupported.is_empty() {
            extra.insert(
                "note".into(),
                json!(format!(
                    "stored on the clip; the current composed renderer does not draw: {}",
                    unsupported.join(", ")
                )),
            );
        }
        Ok(self.edit_result(extra, &labels, changed))
    }

    fn tool_set_transform(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let id = self.clip_arg(args, "clip_id")?;
        let clip = self.ensure_clip_unlocked(id)?;
        if !clip.is_transformable() {
            return Err(ToolError::new(if clip.kind == ClipKind::Text {
                "Titles are placed with set_title_style."
            } else {
                "Sound has no picture to move."
            }));
        }
        let reset =
            args.bool_opt("reset")?.unwrap_or(false) || args.bool_opt("remove")?.unwrap_or(false);
        let mut tf = if reset {
            ClipTransform::default()
        } else {
            clip.transform.clone().unwrap_or_default()
        };
        if let Some(s) = args.number_opt("scale")? {
            tf.scale = s.clamp(ClipTransform::SCALE_RANGE.0, ClipTransform::SCALE_RANGE.1);
        }
        if let Some(x) = args.number_opt("x")? {
            tf.x = x.clamp(-5.0, 5.0);
        }
        if let Some(y) = args.number_opt("y")? {
            tf.y = y.clamp(-5.0, 5.0);
        }
        let length = clip.duration;
        if let Some(zoom) = args.string_opt("zoom")? {
            match zoom.as_str() {
                "off" => tf.zoom = None,
                "in" | "in_out" | "out" => {
                    let mode = match zoom.as_str() {
                        "in" => ZoomMode::ZoomIn,
                        "out" => ZoomMode::ZoomOut,
                        _ => ZoomMode::InOut,
                    };
                    if args.number_opt("scale")?.is_none() && tf.scale <= 1.01 {
                        tf.scale = 2.0;
                    }
                    let mut move_ = ZoomMove::starter(mode, length);
                    let default_span = if move_.p2 - move_.p1 > 0.0 {
                        move_.p2 - move_.p1
                    } else {
                        move_.p4 - move_.p3
                    };
                    let cap = if mode == ZoomMode::InOut {
                        length / 2.0
                    } else {
                        length
                    };
                    let span = match args.number_opt("zoom_seconds")? {
                        Some(s) => s.max(0.05).min(cap),
                        None => default_span,
                    };
                    let start = args.number_opt("zoom_start")?;
                    match mode {
                        ZoomMode::ZoomIn => {
                            move_.p1 = start.unwrap_or(0.0);
                            move_.p2 = move_.p1 + span;
                            move_.p3 = length;
                            move_.p4 = length;
                        }
                        ZoomMode::ZoomOut => {
                            move_.p1 = 0.0;
                            move_.p2 = 0.0;
                            move_.p3 = start.unwrap_or(length - span);
                            move_.p4 = move_.p3 + span;
                        }
                        ZoomMode::InOut => {
                            move_.p1 = start.unwrap_or(0.0);
                            move_.p2 = move_.p1 + span;
                            move_.p3 = move_.p2.max(length - span);
                            move_.p4 = length;
                        }
                    }
                    if let Some(smooth) = args.bool_opt("zoom_smooth")? {
                        move_.smooth = smooth;
                    }
                    if let Some(from) = args.number_opt("zoom_from")? {
                        let clamped =
                            from.clamp(ClipTransform::SCALE_RANGE.0, ClipTransform::SCALE_RANGE.1);
                        move_.from = if (clamped - 1.0).abs() < 1e-4 {
                            None
                        } else {
                            Some(clamped)
                        };
                    }
                    move_.fit(length);
                    tf.zoom = Some(move_);
                }
                _ => return Err(ToolError::new("zoom is in, in_out, out or off.")),
            }
        } else {
            if let Some(smooth) = args.bool_opt("zoom_smooth")?
                && let Some(zm) = tf.zoom.as_mut()
            {
                zm.smooth = smooth;
            }
            if let Some(from) = args.number_opt("zoom_from")?
                && let Some(zm) = tf.zoom.as_mut()
            {
                let clamped =
                    from.clamp(ClipTransform::SCALE_RANGE.0, ClipTransform::SCALE_RANGE.1);
                zm.from = if (clamped - 1.0).abs() < 1e-4 {
                    None
                } else {
                    Some(clamped)
                };
            }
        }
        if let Some(fx) = args.number_opt("focus_x")? {
            tf.x = (-(fx.clamp(0.0, 1.0) - 0.5) * tf.scale).clamp(-5.0, 5.0);
        }
        if let Some(fy) = args.number_opt("focus_y")? {
            tf.y = (-(fy.clamp(0.0, 1.0) - 0.5) * tf.scale).clamp(-5.0, 5.0);
        }

        // Animated X / Y position moves (pan / tilt / dolly) — original
        // `parseAxisMove`.
        let scale = tf.scale;
        let parse_axis = |args: &Args<'_>,
                          prefix: &str,
                          focus_key: &str,
                          existing: Option<&AxisMove>|
         -> Result<Option<AxisMove>, ToolError> {
            let explicit_mode = args.string_opt(&format!("{prefix}_move"))?;
            let from_raw = args.number_opt(&format!("{prefix}_from"))?;
            let from_focus = args
                .number_opt(focus_key)?
                .map(|v| (-((v.clamp(0.0, 1.0)) - 0.5) * scale).clamp(-5.0, 5.0));
            let from_val = from_focus.or(from_raw).map(|v| v.clamp(-5.0, 5.0));
            let smooth_arg = args.bool_opt(&format!("{prefix}_smooth"))?;
            let sec_arg = args.number_opt(&format!("{prefix}_seconds"))?;
            let start_arg = args.number_opt(&format!("{prefix}_start"))?;
            let mode_str = explicit_mode.clone().or_else(|| {
                if from_val.is_some() && existing.is_none() {
                    Some("in".to_string())
                } else {
                    None
                }
            });
            if let Some(mode_str) = mode_str {
                let mode = match mode_str.as_str() {
                    "off" => return Ok(None),
                    "in" => ZoomMode::ZoomIn,
                    "out" => ZoomMode::ZoomOut,
                    "in_out" => ZoomMode::InOut,
                    other => {
                        return Err(ToolError::new(format!(
                            "{prefix}_move is in, in_out, out or off (got {other})."
                        )));
                    }
                };
                let from = from_val.or(existing.map(|e| e.from)).unwrap_or(0.0);
                let mut move_ = AxisMove::starter(mode, from, length);
                let default_span = if explicit_mode.is_none() && mode == ZoomMode::ZoomIn {
                    length
                } else if move_.p2 - move_.p1 > 0.0 {
                    move_.p2 - move_.p1
                } else {
                    move_.p4 - move_.p3
                };
                let cap = if mode == ZoomMode::InOut {
                    length / 2.0
                } else {
                    length
                };
                let span = match sec_arg {
                    Some(s) => s.max(0.05).min(cap),
                    None => default_span,
                };
                match mode {
                    ZoomMode::ZoomIn => {
                        move_.p1 = start_arg.unwrap_or(0.0);
                        move_.p2 = move_.p1 + span;
                        move_.p3 = length;
                        move_.p4 = length;
                    }
                    ZoomMode::ZoomOut => {
                        move_.p1 = 0.0;
                        move_.p2 = 0.0;
                        move_.p3 = start_arg.unwrap_or(length - span);
                        move_.p4 = move_.p3 + span;
                    }
                    ZoomMode::InOut => {
                        move_.p1 = start_arg.unwrap_or(0.0);
                        move_.p2 = move_.p1 + span;
                        move_.p3 = move_.p2.max(length - span);
                        move_.p4 = length;
                    }
                }
                move_.smooth = smooth_arg.or(existing.map(|e| e.smooth)).unwrap_or(true);
                move_.fit(length);
                return Ok(Some(move_));
            }
            let Some(mut cur) = existing.cloned() else {
                return Ok(None);
            };
            if let Some(from_val) = from_val {
                cur.from = from_val;
            }
            if let Some(smooth_arg) = smooth_arg {
                cur.smooth = smooth_arg;
            }
            if sec_arg.is_some() || start_arg.is_some() {
                let cap = if cur.mode == ZoomMode::InOut {
                    length / 2.0
                } else {
                    length
                };
                let span = match sec_arg {
                    Some(s) => s.max(0.05).min(cap),
                    None => {
                        if cur.mode == ZoomMode::ZoomOut {
                            cur.p4 - cur.p3
                        } else {
                            cur.p2 - cur.p1
                        }
                    }
                };
                match cur.mode {
                    ZoomMode::ZoomIn => {
                        cur.p1 = start_arg.unwrap_or(cur.p1);
                        cur.p2 = cur.p1 + span;
                        cur.p3 = length;
                        cur.p4 = length;
                    }
                    ZoomMode::ZoomOut => {
                        cur.p1 = 0.0;
                        cur.p2 = 0.0;
                        cur.p3 = start_arg.unwrap_or(length - span);
                        cur.p4 = cur.p3 + span;
                    }
                    ZoomMode::InOut => {
                        cur.p1 = start_arg.unwrap_or(cur.p1);
                        cur.p2 = cur.p1 + span;
                        cur.p3 = cur.p2.max(length - span);
                        cur.p4 = length;
                    }
                }
                cur.fit(length);
            }
            Ok(Some(cur))
        };
        tf.x_move = parse_axis(args, "x", "from_focus_x", tf.x_move.as_ref())?;
        tf.y_move = parse_axis(args, "y", "from_focus_y", tf.y_move.as_ref())?;
        tf.clamp_offsets();
        let set = tf;
        let mut labels = Vec::new();
        self.apply_project_change(&mut labels, "Transform", |project| {
            let clip = project
                .clips
                .iter_mut()
                .find(|c| c.id == id)
                .ok_or_else(|| ToolError::new(format!("clip {} disappeared", uuid_string(id))))?;
            clip.transform = if set.is_identity() {
                None
            } else {
                Some(set.clone())
            };
            Ok(())
        })?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clips".into(), json!(self.clips_json(&[id])));
        Ok(self.edit_result(extra, &labels, changed))
    }

    // ---- Shared argument helpers -------------------------------------------

    fn clip_arg(&self, args: &Args<'_>, key: &str) -> Result<ClipId, ToolError> {
        let raw = args.string_req(key)?;
        let id = parse_uuid(&raw, "clip id")?;
        if self.project().clip(id).is_none() {
            return Err(ToolError::new(format!(
                "No clip with id {raw}; get_project lists them."
            )));
        }
        Ok(id)
    }

    fn clip_ids_or_single(&self, args: &Args<'_>) -> Result<Vec<ClipId>, ToolError> {
        let raw_ids = if let Some(list) = args.string_array_opt("clip_ids")? {
            list
        } else if let Some(single) = args.string_opt("clip_id")? {
            vec![single]
        } else {
            return Err(ToolError::new("give clip_ids or clip_id"));
        };
        if raw_ids.is_empty() {
            return Err(ToolError::new("clip_ids must not be empty"));
        }
        let mut ids = Vec::new();
        for raw in raw_ids {
            let id = parse_uuid(&raw, "clip id")?;
            if self.project().clip(id).is_none() {
                return Err(ToolError::new(format!(
                    "No clip with id {raw}; get_project lists them."
                )));
            }
            ids.push(id);
        }
        Ok(ids)
    }
}

impl WorkerHandler for Engine {
    fn call(&mut self, name: &str, args: Value) -> Result<Value, ToolError> {
        let map = match args {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        self.call_tool(name, map)
    }

    fn shutdown(&mut self) {
        Engine::shutdown(self);
    }

    fn cancel_flag(&self) -> Option<Arc<AtomicBool>> {
        Some(Arc::clone(&self.shutdown))
    }
}

// ---- Argument reader -------------------------------------------------------

struct Args<'a> {
    map: &'a Map<String, Value>,
}

impl Args<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }

    fn string_opt(&self, key: &str) -> Result<Option<String>, ToolError> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(ToolError::new(format!("argument `{key}` must be a string"))),
        }
    }

    fn string_req(&self, key: &str) -> Result<String, ToolError> {
        self.string_opt(key)?.ok_or_else(|| ToolError::missing(key))
    }

    fn number_opt(&self, key: &str) -> Result<Option<f64>, ToolError> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Number(number)) => number
                .as_f64()
                .filter(|value| value.is_finite())
                .map(Some)
                .ok_or_else(|| ToolError::new(format!("argument `{key}` is not a finite number"))),
            Some(_) => Err(ToolError::new(format!("argument `{key}` must be a number"))),
        }
    }

    fn number_req(&self, key: &str) -> Result<f64, ToolError> {
        self.number_opt(key)?.ok_or_else(|| ToolError::missing(key))
    }

    fn bool_opt(&self, key: &str) -> Result<Option<bool>, ToolError> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(*value)),
            Some(_) => Err(ToolError::new(format!(
                "argument `{key}` must be true or false"
            ))),
        }
    }

    fn bool_req(&self, key: &str) -> Result<bool, ToolError> {
        self.bool_opt(key)?.ok_or_else(|| ToolError::missing(key))
    }

    fn string_array_opt(&self, key: &str) -> Result<Option<Vec<String>>, ToolError> {
        match self.map.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let Some(text) = item.as_str() else {
                        return Err(ToolError::new(format!(
                            "argument `{key}` must be an array of strings"
                        )));
                    };
                    out.push(text.to_owned());
                }
                Ok(Some(out))
            }
            Some(_) => Err(ToolError::new(format!(
                "argument `{key}` must be an array of strings"
            ))),
        }
    }

    fn string_array_req(&self, key: &str) -> Result<Vec<String>, ToolError> {
        self.string_array_opt(key)?
            .ok_or_else(|| ToolError::missing(key))
    }
}

// ---- Value helpers ---------------------------------------------------------

/// The base file name for a named export: path separators (`/`, `\`, `:`)
/// and control characters become `-`, trimmed; blank or dot-only names
/// become `Untitled`.
/// A bounded summary of the captioned assets whose transcripts could not be
/// obtained, for `get_frame`'s partial-transcript note:
/// `N failed/unavailable: name (reason); ...`.
fn caption_failure_summary(failures: &[editroom_analysis::CaptionFailure]) -> String {
    const MAX_LISTED: usize = 3;
    const MAX_REASON_CHARS: usize = 80;
    let mut parts: Vec<String> = Vec::new();
    for failure in failures.iter().take(MAX_LISTED) {
        let mut reason: String = failure.reason.chars().take(MAX_REASON_CHARS).collect();
        if failure.reason.chars().count() > MAX_REASON_CHARS {
            reason.push_str("...");
        }
        parts.push(format!("{} ({reason})", failure.name));
    }
    let mut summary = format!(
        "{} failed/unavailable: {}",
        failures.len(),
        parts.join("; ")
    );
    if failures.len() > MAX_LISTED {
        summary.push_str(&format!("; +{} more", failures.len() - MAX_LISTED));
    }
    summary
}

fn sanitize_export_name(raw: &str) -> String {
    let replaced: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "Untitled".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn parse_hex_color(raw: &str) -> Result<Rgba, ToolError> {
    let text = raw.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ToolError::new("Colors are hex, like #FF4A1C."));
    }
    let value = u32::from_str_radix(hex, 16).expect("six hex digits");
    Ok(Rgba {
        r: f64::from((value >> 16) & 0xff) / 255.0,
        g: f64::from((value >> 8) & 0xff) / 255.0,
        b: f64::from(value & 0xff) / 255.0,
        a: 1.0,
    })
}

fn hex_color(color: &Rgba) -> String {
    let channel = |v: f64| ((v.clamp(0.0, 1.0) * 255.0).round() as u32).min(255);
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

fn parse_fade_curve(raw: &str) -> Result<FadeCurve, ToolError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "linear" => Ok(FadeCurve::Linear),
        "easein" | "ease_in" | "ease-in" | "exponential" => Ok(FadeCurve::EaseIn),
        "easeout" | "ease_out" | "ease-out" | "logarithmic" => Ok(FadeCurve::EaseOut),
        "smooth" | "s-curve" | "scurve" => Ok(FadeCurve::Smooth),
        _ => Err(ToolError::new(
            "fade curve is linear, easeIn (exponential), easeOut (logarithmic) or smooth.",
        )),
    }
}

/// Applies `set_captions`' style arguments to `style` in place; returns
/// whether any style argument was given.
fn apply_caption_style_args(args: &Args<'_>, style: &mut CaptionStyle) -> Result<bool, ToolError> {
    let mut any = false;
    if let Some(value) = args.number_opt("size")? {
        any = true;
        style.size = value.clamp(CaptionStyle::SIZE_RANGE.0, CaptionStyle::SIZE_RANGE.1);
    }
    if let Some(value) = args.number_opt("position")? {
        any = true;
        style.y = value.clamp(0.1, 0.95);
    }
    if let Some(value) = args.bool_opt("highlight")? {
        any = true;
        style.highlight = value;
    }
    if let Some(raw) = args.string_opt("font")? {
        any = true;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("system") {
            style.font_name = None;
        } else if trimmed.chars().any(char::is_control) {
            return Err(ToolError::new(
                "font must be a font family name without control characters.",
            ));
        } else {
            style.font_name = Some(trimmed.to_owned());
        }
    }
    if let Some(value) = args.bool_opt("bold")? {
        any = true;
        style.bold = if value { None } else { Some(false) };
    }
    if let Some(value) = args.number_opt("tracking")? {
        any = true;
        let clamped = value.clamp(
            CaptionStyle::TRACKING_RANGE.0,
            CaptionStyle::TRACKING_RANGE.1,
        );
        style.tracking = if clamped == 0.0 { None } else { Some(clamped) };
    }
    if let Some(raw) = args.string_opt("color")? {
        any = true;
        style.text_color = parse_hex_color(&raw)?;
    }
    if let Some(raw) = args.string_opt("highlight_color")? {
        any = true;
        style.highlight_color = parse_hex_color(&raw)?;
    }
    if let Some(value) = args.bool_opt("outline")? {
        any = true;
        style.outline = value;
    }
    if let Some(raw) = args.string_opt("outline_color")? {
        any = true;
        style.outline_color = parse_hex_color(&raw)?;
    }
    let shadow_on = args.bool_opt("shadow")?;
    let shadow_color = match args.string_opt("shadow_color")? {
        Some(raw) => Some(parse_hex_color(&raw)?),
        None => None,
    };
    let shadow_opacity = args.number_opt("shadow_opacity")?;
    let shadow_blur = args.number_opt("shadow_blur")?;
    let shadow_distance = args.number_opt("shadow_distance")?;
    let shadow_angle = args.number_opt("shadow_angle")?;
    if shadow_on.is_some()
        || shadow_color.is_some()
        || shadow_opacity.is_some()
        || shadow_blur.is_some()
        || shadow_distance.is_some()
        || shadow_angle.is_some()
    {
        any = true;
        let shadow = style.shadow.get_or_insert_with(TextShadow::default);
        shadow.on = shadow_on.unwrap_or(true);
        if let Some(color) = shadow_color {
            shadow.color = color;
        }
        if let Some(opacity) = shadow_opacity {
            shadow.opacity = opacity.clamp(0.0, 1.0);
        }
        if let Some(blur) = shadow_blur {
            shadow.blur = blur.clamp(0.0, 60.0);
        }
        if let Some(distance) = shadow_distance {
            shadow.distance = distance.clamp(0.0, 60.0);
        }
        if let Some(angle) = shadow_angle {
            let r = angle.rem_euclid(360.0);
            let r = if (r - 360.0).abs() < 1e-9 { 0.0 } else { r };
            shadow.angle = if (r - 180.0).abs() < 1e-9 {
                None
            } else {
                Some(r)
            };
        }
    }
    if let Some(raw) = args.string_opt("align")? {
        any = true;
        style.align = match raw.trim().to_ascii_lowercase().as_str() {
            "left" => Some(editroom_project::captions::CaptionAlign::Left),
            "center" => None,
            "right" => Some(editroom_project::captions::CaptionAlign::Right),
            _ => return Err(ToolError::new("align is left, center or right.")),
        };
    }
    if let Some(value) = args.number_opt("x")? {
        any = true;
        let clamped = value.clamp(0.0, 1.0);
        let resting = CaptionStyle::resting_across(style.alignment());
        style.x = if (clamped - resting).abs() < 1e-9 {
            None
        } else {
            Some(clamped)
        };
    }
    if let Some(value) = args.bool_opt("reveal")? {
        any = true;
        style.reveal = if value { Some(true) } else { None };
    }
    Ok(any)
}

fn caption_style_json(style: &CaptionStyle) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("size".into(), json!(style.size));
    out.insert("position".into(), json!(style.y));
    out.insert("highlight".into(), json!(style.highlight));
    out.insert("color".into(), json!(hex_color(&style.text_color)));
    out.insert(
        "highlight_color".into(),
        json!(hex_color(&style.highlight_color)),
    );
    out.insert("outline".into(), json!(style.outline));
    out.insert(
        "outline_color".into(),
        json!(hex_color(&style.outline_color)),
    );
    if let Some(font) = style.font_name.as_deref().filter(|f| !f.is_empty()) {
        out.insert("font".into(), json!(font));
    }
    if style.bold == Some(false) {
        out.insert("bold".into(), json!(false));
    }
    if let Some(tracking) = style.tracking {
        out.insert("tracking".into(), json!(round3(tracking)));
    }
    if let Some(shadow) = &style.shadow {
        out.insert(
            "shadow".into(),
            json!({
                "on": shadow.on,
                "color": hex_color(&shadow.color),
                "opacity": round3(shadow.opacity),
                "blur": round3(shadow.blur),
                "distance": round3(shadow.distance),
                "angle": round3(shadow.angle.unwrap_or(180.0)),
            }),
        );
    }
    if style.alignment() != editroom_project::captions::CaptionAlign::Center {
        let align = match style.alignment() {
            editroom_project::captions::CaptionAlign::Left => "left",
            editroom_project::captions::CaptionAlign::Right => "right",
            editroom_project::captions::CaptionAlign::Center => "center",
        };
        out.insert("align".into(), json!(align));
    }
    if let Some(x) = style.x {
        out.insert("x".into(), json!(round3(x)));
    }
    if style.reveals() {
        out.insert("reveal".into(), json!(true));
    }
    out
}

fn captions_json(
    project: &Project,
    transcripts: &HashMap<Uuid, Vec<editroom_project::captions::TranscriptWord>>,
) -> Value {
    let Some(track) = &project.captions else {
        return Value::Null;
    };
    let blocks = editroom_project::captions::CaptionLayout::blocks(project, &|id: Uuid| {
        transcripts.get(&id).cloned()
    });
    let mut out = caption_style_json(&track.style);
    out.insert("hidden".into(), json!(track.hidden));
    out.insert(
        "clip_ids".into(),
        json!(
            project
                .captioned_clips()
                .iter()
                .map(|clip| uuid_string(clip.id))
                .collect::<Vec<_>>()
        ),
    );
    out.insert("count".into(), json!(blocks.len()));
    out.insert(
        "captions".into(),
        json!(
            blocks
                .iter()
                .take(60)
                .map(|block| json!({
                    "start": round3(block.start),
                    "end": round3(block.end),
                    "text": block.text(),
                }))
                .collect::<Vec<_>>()
        ),
    );
    Value::Object(out)
}

fn parse_uuid(raw: &str, what: &str) -> Result<Uuid, ToolError> {
    Uuid::parse_str(raw.trim())
        .map_err(|_| ToolError::new(format!("invalid {what}: `{raw}` is not a UUID")))
}

fn parse_tint(raw: &str) -> Result<MarkerTint, ToolError> {
    match raw.trim().to_lowercase().as_str() {
        "white" => Ok(MarkerTint::White),
        "yellow" => Ok(MarkerTint::Yellow),
        "green" => Ok(MarkerTint::Green),
        "blue" => Ok(MarkerTint::Blue),
        "purple" => Ok(MarkerTint::Purple),
        "red" => Ok(MarkerTint::Red),
        _ => Err(ToolError::new(
            "color is white, yellow, green, blue, purple or red.",
        )),
    }
}

fn tint_str(tint: MarkerTint) -> &'static str {
    match tint {
        MarkerTint::White => "white",
        MarkerTint::Yellow => "yellow",
        MarkerTint::Green => "green",
        MarkerTint::Blue => "blue",
        MarkerTint::Purple => "purple",
        MarkerTint::Red => "red",
    }
}

/// Rejects arguments the tool's JSON Schema does not declare, instead of
/// silently dropping them (a client sending `{zoom: "in"}` to a tool that
/// does not know `zoom` must be told, not get a fake success).
fn validate_known_args(
    name: &str,
    canonical: &str,
    args: &Map<String, Value>,
) -> Result<(), ToolError> {
    let defs = crate::tools::definitions();
    let def = defs
        .iter()
        .find(|def| def.get("name").and_then(Value::as_str) == Some(name))
        .or_else(|| {
            defs.iter()
                .find(|def| def.get("name").and_then(Value::as_str) == Some(canonical))
        });
    let Some(props) = def
        .and_then(|def| def.get("inputSchema"))
        .and_then(|schema| schema.get("properties"))
        .and_then(Value::as_object)
    else {
        return Ok(());
    };
    for key in args.keys() {
        if !props.contains_key(key) {
            let allowed: Vec<&str> = props.keys().map(String::as_str).collect();
            return Err(ToolError::new(format!(
                "unknown argument `{key}` for tool `{name}`; allowed arguments: {}",
                if allowed.is_empty() {
                    "(none)".to_string()
                } else {
                    allowed.join(", ")
                }
            )));
        }
    }
    Ok(())
}

fn reject_unknown_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    what: &str,
) -> Result<(), ToolError> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ToolError::new(format!(
                "unknown field `{key}` in {what}; allowed: {}",
                allowed.join(", ")
            )));
        }
    }
    Ok(())
}

/// Whether an effect value asks to take the effect off (`false`, `null`, or
/// `{"remove": true}`).
fn effect_removed(value: &Value, what: &str) -> Result<bool, ToolError> {
    match value {
        Value::Bool(false) | Value::Null => Ok(true),
        Value::Bool(true) => Ok(false),
        Value::Object(object) => match object.get("remove") {
            Some(Value::Bool(true)) => Ok(true),
            None | Some(Value::Bool(false)) => Ok(false),
            Some(_) => Err(ToolError::new(format!(
                "{what}.remove must be true or false"
            ))),
        },
        _ => Err(ToolError::new(format!(
            "{what} must be an object (or false / {{remove: true}} to take it off)"
        ))),
    }
}

/// The object of an effect value, rejecting unknown fields; `None` for
/// `true`/`null`/`false` (the caller creates a default effect for `true`).
fn effect_object<'a>(
    value: &'a Value,
    what: &str,
    allowed: &[&str],
) -> Result<Option<&'a Map<String, Value>>, ToolError> {
    match value {
        Value::Bool(_) | Value::Null => Ok(None),
        Value::Object(object) => {
            reject_unknown_keys(object, allowed, what)?;
            Ok(Some(object))
        }
        _ => Err(ToolError::new(format!("{what} must be an object"))),
    }
}

/// Validates a `set_grade` look: a built-in look name, `"none"` (clears it),
/// or an existing readable `.cube` file path.
fn validate_look(raw: &str) -> Result<Option<String>, ToolError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    if editroom_project::grade::is_built_in_look(trimmed) {
        return Ok(Some(trimmed.to_string()));
    }
    let path = expand_tilde(trimmed);
    if path
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".cube")
    {
        if !path.is_file() {
            return Err(ToolError::new(format!("No file at {}.", path.display())));
        }
        let text = fs::read_to_string(&path)
            .map_err(|error| ToolError::new(format!("Cannot read {}: {error}", path.display())))?;
        let readable = text.lines().any(|line| {
            let line = line.trim();
            line.starts_with("LUT_3D_SIZE") || line.starts_with("LUT_1D_SIZE")
        });
        if !readable {
            return Err(ToolError::new(format!(
                "{} isn't a 3D .cube LUT Editroom can read (it needs a LUT_3D_SIZE line and that many³ rows of three numbers).",
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            )));
        }
        let absolute_path = absolute(&path).map_err(ToolError::new)?;
        return Ok(Some(absolute_path.display().to_string()));
    }
    Err(ToolError::new(format!(
        "No look called {trimmed}. list_looks has the built-in ones."
    )))
}

fn parse_clip_kind(raw: &str) -> Result<ClipKind, ToolError> {
    match raw.trim().to_lowercase().as_str() {
        "video" => Ok(ClipKind::Video),
        "audio" => Ok(ClipKind::Audio),
        "image" => Ok(ClipKind::Image),
        "solid" => Ok(ClipKind::Solid),
        "text" => Ok(ClipKind::Text),
        _ => Err(ToolError::new(
            "kind is video, audio, image, solid or text.",
        )),
    }
}

fn kind_str(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Video => "video",
        ClipKind::Audio => "audio",
        ClipKind::Image => "image",
        ClipKind::Solid => "solid",
        ClipKind::Text => "text",
    }
}

fn media_kind_str(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
        MediaKind::Image => "image",
    }
}

/// Snaps a time to the project's frame grid, refusing negative or
/// frame-grid-overflowing values.
fn snap_time(project: &Project, value: f64, what: &str) -> Result<f64, ToolError> {
    if !value.is_finite() {
        return Err(ToolError::new(format!("{what} is not a number")));
    }
    if value < 0.0 {
        return Err(ToolError::new(format!("{what} must be 0 or more")));
    }
    let snapped = project.snap_frame(value);
    if !snapped.is_finite() {
        return Err(ToolError::new(format!(
            "{what} is too large for the frame grid"
        )));
    }
    Ok(snapped)
}

fn parse_track_ref(project: &Project, raw: &str) -> Result<(TrackKind, usize), ToolError> {
    let text = raw.trim();
    if let Ok(id) = Uuid::parse_str(text)
        && let Some((kind, index)) = project.track_index(id)
    {
        return Ok((kind, index));
    }
    let upper = text.to_uppercase();
    if let Some(rest) = upper.strip_prefix('V')
        && let Ok(number) = rest.parse::<usize>()
        && number >= 1
        && number <= project.video_tracks.len()
    {
        return Ok((TrackKind::Video, number - 1));
    }
    if let Some(rest) = upper.strip_prefix('A')
        && let Ok(number) = rest.parse::<usize>()
        && number >= 1
        && number <= project.audio_tracks.len()
    {
        return Ok((TrackKind::Audio, number - 1));
    }
    Err(ToolError::new(format!(
        "There's no track {raw}; tracks are V1, V2… and A1, A2… (or a track id from get_project)."
    )))
}

fn track_id_arg(project: &Project, raw: &str) -> Result<TrackId, ToolError> {
    let (kind, index) = parse_track_ref(project, raw)?;
    Ok(match kind {
        TrackKind::Video => project.video_tracks[index].id,
        TrackKind::Audio => project.audio_tracks[index].id,
    })
}

fn format_track_name(kind: TrackKind, index: usize) -> String {
    match kind {
        TrackKind::Video => format!("V{}", index + 1),
        TrackKind::Audio => format!("A{}", index + 1),
    }
}

fn track_name(project: &Project, track_id: TrackId) -> String {
    match project.track_index(track_id) {
        Some((kind, index)) => format_track_name(kind, index),
        None => String::new(),
    }
}

/// Numeric track order for clip listings: audio tracks (A1, A2, … A10) first,
/// then video tracks (V1, V2, … V10), by track index rather than by the
/// lexicographic spelling (`V10` sorts after `V2`, not before it).
fn track_order(project: &Project, track_id: TrackId) -> (u8, usize) {
    match project.track_index(track_id) {
        Some((TrackKind::Audio, index)) => (0, index),
        Some((TrackKind::Video, index)) => (1, index),
        None => (2, usize::MAX),
    }
}

/// Clip order for `get_project`, `list_clips`, `find_clip` and
/// `clip_at_time`: track order, then start time, then id.
fn compare_clips(project: &Project, a: &Clip, b: &Clip) -> CmpOrdering {
    track_order(project, a.track_id)
        .cmp(&track_order(project, b.track_id))
        .then_with(|| a.start.partial_cmp(&b.start).unwrap_or(CmpOrdering::Equal))
        .then_with(|| uuid_string(a.id).cmp(&uuid_string(b.id)))
}

fn track_details(project: &Project, track: &Track) -> Value {
    let (kind, index) = project.track_index(track.id).unwrap_or((track.kind, 0));
    let mut object = Map::new();
    object.insert("id".into(), json!(uuid_string(track.id)));
    object.insert("name".into(), json!(format_track_name(kind, index)));
    object.insert("kind".into(), json!(kind.to_string()));
    if let Some(label) = track.name.as_deref().filter(|l| !l.is_empty()) {
        object.insert("label".into(), json!(label));
    }
    object.insert("hidden".into(), json!(track.hidden));
    object.insert("muted".into(), json!(track.muted));
    object.insert("solo".into(), json!(track.solo));
    object.insert("locked".into(), json!(track.locked));
    object.insert("gain_db".into(), json!(round3(track.gain_db)));
    Value::Object(object)
}

fn marker_json(marker: &Marker) -> Value {
    json!({
        "id": uuid_string(marker.id),
        "time": round3(marker.time),
        "name": marker.name,
        "color": tint_str(marker.tint),
    })
}

fn asset_json(asset: &MediaAsset) -> Value {
    let path = Path::new(asset.url());
    let folder = path
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    json!({
        "id": uuid_string(asset.id),
        "name": asset.name,
        "kind": media_kind_str(asset.kind),
        "path": asset.path,
        "folder": folder,
        "duration": round3(asset.duration),
        "width": asset.width,
        "height": asset.height,
        "fps": round3(asset.fps),
        "has_audio": asset.has_audio,
        "missing": !path.exists(),
    })
}

fn clip_json(project: &Project, clip: &Clip) -> Value {
    let name = clip
        .asset_id
        .and_then(|id| project.asset(id))
        .map(|asset| asset.name.clone())
        .unwrap_or_else(|| match clip.kind {
            ClipKind::Solid => "Solid".to_owned(),
            ClipKind::Text => "Title".to_owned(),
            _ => String::new(),
        });
    let mut object = Map::new();
    object.insert("id".into(), json!(uuid_string(clip.id)));
    object.insert("name".into(), json!(name));
    object.insert("kind".into(), json!(kind_str(clip.kind)));
    object.insert("track".into(), json!(track_name(project, clip.track_id)));
    object.insert("start".into(), json!(round3(clip.start)));
    object.insert("end".into(), json!(round3(clip.end())));
    object.insert("duration".into(), json!(round3(clip.duration)));
    if clip.kind.uses_source() {
        object.insert("source_start".into(), json!(round3(clip.source_start)));
        object.insert(
            "asset_id".into(),
            json!(clip.asset_id.map(uuid_string).unwrap_or_default()),
        );
    }
    if (clip.speed - 1.0).abs() > 1e-9 {
        object.insert("speed".into(), json!(clip.speed));
    }
    if clip
        .other
        .get("freeze")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        object.insert("freeze_frame".into(), json!(true));
    }
    if let Some(link) = clip.link_id
        && let Some(other) = project
            .clips
            .iter()
            .find(|other| other.id != clip.id && other.link_id == Some(link))
    {
        object.insert("linked_to".into(), json!(uuid_string(other.id)));
    }
    if clip.kind == ClipKind::Audio || clip.gain_db != 0.0 {
        object.insert("gain_db".into(), json!(round3(clip.gain_db)));
    }
    if clip.fade_in > 0.0 {
        object.insert("fade_in".into(), json!(round3(clip.fade_in)));
    }
    if clip.fade_out > 0.0 {
        object.insert("fade_out".into(), json!(round3(clip.fade_out)));
    }
    if let Some(transition) = &clip.transition_in {
        object.insert(
            "transition_in".into(),
            serde_json::to_value(transition).unwrap_or(Value::Null),
        );
    } else if let Some(transition) = clip.other.get("transitionIn")
        && !transition.is_null()
    {
        object.insert("transition_in".into(), transition.clone());
    }
    if let Some(grade) = &clip.grade {
        object.insert(
            "grade".into(),
            serde_json::to_value(grade).unwrap_or(Value::Null),
        );
    }
    if let Some(transform) = &clip.transform {
        object.insert(
            "transform".into(),
            serde_json::to_value(transform).unwrap_or(Value::Null),
        );
    }
    if clip.freeze == Some(true) {
        object.insert("freeze_frame".into(), json!(true));
    }
    if clip.reversed == Some(true) {
        object.insert("reversed".into(), json!(true));
    }
    if clip.kind == ClipKind::Text {
        object.insert("text".into(), json!(clip.text.string));
        let mut style = json!({
            "font": if clip.text.font_name.is_empty() { "System" } else { clip.text.font_name.as_str() },
            "size": round3(clip.text.size),
            "bold": clip.text.bold,
            "color": hex_color(&clip.text.color),
            "x": round3(clip.text.x),
            "y": round3(clip.text.y),
        });
        if let Some(tracking) = clip.text.tracking {
            style["tracking"] = json!(round3(tracking));
        }
        if let Some(outline) = &clip.text.outline {
            style["outline"] = json!({
                "on": outline.on,
                "color": hex_color(&outline.color),
                "width": round3(outline.width),
            });
        }
        if let Some(shadow) = &clip.text.shadow {
            style["shadow"] = json!({
                "on": shadow.on,
                "color": hex_color(&shadow.color),
                "opacity": round3(shadow.opacity),
                "blur": round3(shadow.blur),
                "distance": round3(shadow.distance),
                "angle": round3(shadow.angle.unwrap_or(180.0)),
            });
        }
        object.insert("style".into(), style);
    }
    if clip.kind == ClipKind::Solid {
        object.insert("color".into(), json!(hex_color(&clip.color)));
    }
    Value::Object(object)
}

/// The clip plus every clip sharing its link id (the original's `linked`).
fn linked_group(project: &Project, clip_id: ClipId) -> Vec<ClipId> {
    let Some(clip) = project.clip(clip_id) else {
        return vec![clip_id];
    };
    let mut ids = vec![clip_id];
    if let Some(link) = clip.link_id {
        for other in &project.clips {
            if other.id != clip_id && other.link_id == Some(link) && !ids.contains(&other.id) {
                ids.push(other.id);
            }
        }
    }
    ids
}

/// Why the export wait loop stopped before the job finished.
enum ExportStop {
    Timeout(f64),
    Shutdown,
}

/// Extracts the owned, serialisable parts of an `ExportReport`.
fn summary_json(summary: &editroom_export::MediaSummary) -> Value {
    json!({
        "format": summary.format,
        "duration": round3(summary.duration),
        "streams": summary.streams.iter().map(|stream| json!({
            "kind": stream.kind,
            "codec": stream.codec,
            "width": stream.width,
            "height": stream.height,
            "fps": stream.fps.map(round3),
            "sample_rate": stream.sample_rate,
            "channels": stream.channels,
            "duration": stream.duration.map(round3),
        })).collect::<Vec<_>>(),
    })
}

fn report_parts(
    report: &editroom_editor::ExportReport,
) -> (Value, f64, Option<Value>, Option<Value>) {
    let strategy = match &report.strategy {
        editroom_editor::Strategy::StreamCopy => json!("stream_copy"),
        editroom_editor::Strategy::Reencode { video_encoder }
            if video_encoder == editroom_export::AUDIO_MIX_ENCODER =>
        {
            json!("audio_mix")
        }
        editroom_editor::Strategy::Reencode { video_encoder } => {
            json!(format!("reencode:{video_encoder}"))
        }
    };
    let ffprobe = report.output.as_ref().map(summary_json);
    let audio = report.audio.as_ref().map(|audio| {
        let mut value = json!({
            "gain_db": round3(audio.gain_db),
            "limit_db": audio.limit_db.map(round3),
            "normalized": audio.normalized,
        });
        if let Some(after) = audio.after.as_ref() {
            value["loudness_lufs"] = json!(round3(after.lufs));
            value["true_peak_dbtp"] = json!(round3(after.true_peak_db));
        }
        value
    });
    (
        strategy,
        round3(report.elapsed.as_secs_f64()),
        ffprobe,
        audio,
    )
}

fn payload_duration(asset: &MediaAsset, fps: f64) -> f64 {
    if asset.kind == MediaKind::Image {
        return 5.0;
    }
    let frame = if fps > 0.0 { 1.0 / fps } else { 1.0 / 30.0 };
    f64::max(frame, (asset.duration * fps + 1e-6).floor() / fps)
}

/// Collects the media files under `dir` with the project's folder rules
/// (`Folder::media_files_reporting`: hidden files, macOS hidden flags and
/// package contents skipped) — the same scan the app's folder import uses.
/// The tool's own limits stay here: nesting deeper than 32 levels below `dir`
/// and more than 10000 files across the call are refused.
///
/// `dir` itself must be readable (a failure is a tool error); an unreadable
/// subfolder or entry is skipped, logged to stderr and pushed to `warnings`
/// so the tool result reports it by name.
fn collect_media_files(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    warnings: &mut Vec<String>,
) -> Result<(), ToolError> {
    std::fs::read_dir(dir)
        .map_err(|error| ToolError::new(format!("reading {} failed: {error}", dir.display())))?;
    let root = dir.to_string_lossy();
    let root_depth = dir.components().count();
    let (files, unreadable) = editroom_project::Folder::media_files_reporting(&root);
    for warning in unreadable {
        eprintln!("editroom-mcp: {warning}");
        warnings.push(warning);
    }
    for file in files {
        let path = PathBuf::from(&file);
        // A file directly in `dir` sits at 1 component below it; 32 nested
        // folders means 32 directory levels (33 components with the file).
        let depth = path
            .components()
            .count()
            .saturating_sub(root_depth)
            .saturating_sub(1);
        if depth > 32 {
            return Err(ToolError::new(format!(
                "folder nesting is deeper than 32 levels at {}",
                path.display()
            )));
        }
        out.push(path);
        if out.len() > 10_000 {
            return Err(ToolError::new(
                "more than 10000 media files were found in the given folders",
            ));
        }
    }
    Ok(())
}

/// Tools that can change the project document (used for auto-save and the
/// `changed` bookkeeping). Read tools, playhead state, save/export and
/// open_project are deliberately not here.
fn is_mutating(name: &str) -> bool {
    matches!(
        name,
        "import_media"
            | "download_media"
            | "add_clip"
            | "move_clip"
            | "move_clips"
            | "trim_clip"
            | "split_clip"
            | "split_at_playhead"
            | "delete_clip"
            | "delete_clips"
            | "ripple_delete"
            | "duplicate"
            | "duplicate_clip"
            | "detach_audio"
            | "freeze_frame"
            | "add_text"
            | "add_title"
            | "set_clip_gain"
            | "set_audio"
            | "set_track_mute"
            | "set_track_solo"
            | "set_track"
            | "add_marker"
            | "set_marker"
            | "delete_marker"
            | "delete_markers"
            | "set_in_point"
            | "set_out_point"
            | "clear_in_out"
            | "set_in_out"
            | "set_grade"
            | "add_transition"
            | "set_transition"
            | "set_speed"
            | "set_speed_ramp"
            | "reverse_clip"
            | "add_track"
            | "set_sequence"
            | "set_effects"
            | "set_transform"
            | "set_captions"
            | "remove_range"
            | "auto_edit"
            | "set_title_style"
            | "add_solid"
            | "set_solid_color"
            | "undo"
            | "redo"
            | "history"
    )
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
