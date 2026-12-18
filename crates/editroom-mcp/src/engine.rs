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
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use editroom_editor::commands::{CommandContext, commands};
use editroom_editor::{Edge, Editor, MarkerId, TrackSwitch};
use editroom_project::effects::{AxisMove, BlendMode, HueRange, ZoomMode, ZoomMove};
use editroom_project::{
    AssetId, ChromaKey, Clip, ClipId, ClipKind, ClipMask, ClipTransform, Equalizer,
    EqualizerPreset, FilmGrain, HueSaturation, LevelsAdjust, MIN_CLIP, Marker, MarkerTint,
    MediaAsset, MediaKind, Project, Track, TrackId, TrackKind, Transition, TransitionKind,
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
                let media: Vec<Value> = self.project().assets.iter().map(asset_json).collect();
                Ok(json!({"count": media.len(), "media": media}))
            }
            "search_media" => self.tool_search_media(args),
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
            "export_status" => {
                if self.exports.is_empty() {
                    Ok(
                        json!({"exports": [], "note": "Nothing exporting, and nothing finished recently."}),
                    )
                } else {
                    Ok(json!({"exports": self.exports}))
                }
            }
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
            "set_marker" => {
                if args.string_opt("marker_id")?.is_some() {
                    return Err(unsupported(
                        "set_marker",
                        "changing an existing marker is not available yet: the editor core has no Editor::set_marker (only add_marker/delete_marker); listed for core-parity.",
                    ));
                }
                self.tool_add_marker(args)
            }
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

    // ---- Read tools -------------------------------------------------------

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
        let query = args
            .string_opt("query")?
            .or(args.string_opt("shows")?)
            .unwrap_or_default();
        let said = args.string_opt("said")?.unwrap_or_default();
        let words: Vec<String> = query
            .split_whitespace()
            .map(|word| word.to_lowercase())
            .filter(|word| !word.is_empty())
            .collect();
        if words.is_empty() && said.trim().is_empty() {
            return Err(ToolError::new("Give query (or shows / said)."));
        }
        let mut found = Vec::new();
        if !words.is_empty() {
            for asset in &self.project().assets {
                let name = asset.name.to_lowercase();
                let path = asset.path.to_lowercase();
                let in_name = words.iter().all(|word| name.contains(word));
                let in_path = words.iter().all(|word| path.contains(word));
                if in_name || in_path {
                    found.push(json!({
                        "asset_id": uuid_string(asset.id),
                        "name": asset.name,
                        "kind": media_kind_str(asset.kind),
                        "matched_in": if in_name { "name" } else { "path" },
                    }));
                }
            }
        }
        let mut notes = Vec::new();
        if args.string_opt("shows")?.is_some() {
            notes.push("semantic scene tags are not available in this build; shows is matched against names and paths only");
        }
        if !said.trim().is_empty() {
            notes.push("transcripts are not available in this build (get_transcript is not ported); said matched nothing");
        }
        let mut out = json!({"found": found, "count": found.len(),
            "times": "Seconds in each file, like source_start."});
        if !notes.is_empty() {
            out["note"] = json!(notes.join("; "));
        }
        Ok(out)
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
        match args.string_req("action")?.as_str() {
            "play" => self.playing = true,
            "pause" => self.playing = false,
            "seek" => {
                let time = args.number_req("time")?;
                clamped = time < 0.0;
                self.playhead = snap_time(self.project(), time.max(0.0), "time")?;
            }
            _ => return Err(ToolError::new("action is play, pause or seek.")),
        }
        Ok(json!({
            "action": args.string_req("action")?,
            "playhead": round3(self.playhead),
            "playing": self.playing,
            "clamped": clamped,
            "duration": round3(self.project().duration()),
            "note": "headless MCP server: there is no media output, so play/pause only track state; seek moves the playhead (negative times clamp to 0, like the original).",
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
                collect_media_files(&resolved, &mut paths, 0)?;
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
        if let Some(track_raw) = args.string_opt("track")? {
            let target = track_id_arg(self.project(), &track_raw)?;
            if target != clip.track_id {
                return Err(unsupported(
                    "move_clip",
                    "moving a clip to another track is not available: the editor core has no move-to-track operation yet",
                ));
            }
        }
        let delta = start - clip.start;
        self.try_move(&[id], delta)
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
            if let Some(track_raw) = move_args.string_opt("track")? {
                let target = track_id_arg(self.project(), &track_raw)?;
                if target != clip.track_id {
                    return Err(unsupported(
                        "move_clips",
                        "moving a clip to another track is not available: the editor core has no move-to-track operation yet",
                    ));
                }
            }
            let this_delta = start - clip.start;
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
            ids.push(id);
        }
        self.try_move(&ids, delta.unwrap_or(0.0))
    }

    fn try_move(&mut self, ids: &[ClipId], delta: f64) -> Result<Value, ToolError> {
        let before = self.editor.revision();
        match self.editor.move_clips(ids, delta) {
            Ok(()) => {
                let mut labels = Vec::new();
                self.note_step(&mut labels, before);
                let changed = self.editor.revision() != before;
                let project = self.project();
                let clips: Vec<Value> = ids
                    .iter()
                    .filter_map(|id| project.clip(*id))
                    .map(|clip| clip_json(project, clip))
                    .collect();
                let mut extra = Map::new();
                extra.insert("clips".into(), json!(clips));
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
        if gain_db.is_none() && fade_in.is_none() && fade_out.is_none() {
            return Err(ToolError::new("Give gain_db, fade_in or fade_out."));
        }
        for (name, value) in [("fade_in", fade_in), ("fade_out", fade_out)] {
            if let Some(value) = value {
                if !value.is_finite() || value < 0.0 {
                    return Err(ToolError::new(format!("{name} must be 0 or more")));
                }
                if value > 1e-9 {
                    return Err(unsupported(
                        "set_audio",
                        "fade_in/fade_out are not editable yet: the fade fields are in the project model but the editor core has no Editor fade API; listed for core-parity.",
                    ));
                }
            }
        }
        let mut labels = Vec::new();
        if let Some(db) = gain_db {
            if !db.is_finite() {
                return Err(ToolError::new("gain_db must be a finite number"));
            }
            let clamped = db.clamp(-60.0, 12.0);
            self.apply(&mut labels, |editor| editor.set_clip_gain(clip_id, clamped))?;
        }
        let project = self.project();
        let clip = project
            .clip(clip_id)
            .map(|clip| clip_json(project, clip))
            .unwrap_or(Value::Null);
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("clip".into(), clip);
        extra.insert(
            "gain_db".into(),
            json!(gain_db.map(|db| round3(db.clamp(-60.0, 12.0)))),
        );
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
        if args.get("label").is_some_and(|v| !v.is_null()) {
            return Err(unsupported(
                "set_track",
                "renaming a track is not editable yet: the editor core has no Editor track-label API; listed for core-parity.",
            ));
        }
        if args.get("gain_db").is_some_and(|v| !v.is_null()) {
            return Err(unsupported(
                "set_track",
                "track gain_db is not editable yet: the editor core has no Editor track-gain API; listed for core-parity.",
            ));
        }
        let hidden = args.bool_opt("hidden")?;
        let muted = args.bool_opt("muted")?;
        let solo = args.bool_opt("solo")?;
        let locked = args.bool_opt("locked")?;
        if hidden.is_none() && muted.is_none() && solo.is_none() && locked.is_none() {
            return Err(ToolError::new("Give hidden, muted, solo or locked."));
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
        let mut labels = Vec::new();
        let mut applied = 0usize;
        let switches: [(TrackSwitch, Option<bool>); 4] = [
            (TrackSwitch::Hidden, hidden),
            (TrackSwitch::Muted, muted),
            (TrackSwitch::Solo, solo),
            (TrackSwitch::Locked, locked),
        ];
        for (switch, value) in switches {
            let Some(value) = value else { continue };
            let rev = self.editor.revision();
            if let Err(error) = self.editor.set_track_switch(track_id, switch, value) {
                for _ in 0..applied {
                    let _ = self.editor.undo();
                }
                labels.clear();
                return Err(ToolError::new(error.to_string()));
            }
            if self.editor.revision() != rev {
                if let Some(label) = self.top_label() {
                    labels.push(label);
                }
                applied += 1;
            }
        }
        let project = self.project();
        let track = project
            .track(track_id)
            .map(|track| track_details(project, track))
            .unwrap_or(Value::Null);
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("track".into(), track);
        Ok(self.edit_result(extra, &labels, changed))
    }

    // ---- Markers and in/out ------------------------------------------------

    fn tool_add_marker(&mut self, args: &Args<'_>) -> Result<Value, ToolError> {
        let time = args.number_req("time")?;
        let name = args.string_opt("name")?.unwrap_or_default();
        if let Some(color) = args.string_opt("color")? {
            let tint = parse_tint(&color)?;
            if tint != MarkerTint::Yellow {
                return Err(unsupported(
                    "add_marker",
                    "only yellow markers can be created in this build: Editor::add_marker always makes a yellow marker (no marker tint API); listed for core-parity.",
                ));
            }
        }
        let snapped = snap_time(self.project(), time, "time")?;
        let mut labels = Vec::new();
        let marker = self.apply(&mut labels, |editor| editor.add_marker(snapped, name))?;
        let changed = !labels.is_empty();
        let mut extra = Map::new();
        extra.insert("marker".into(), marker_json(&marker));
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
        let raw_path = args.string_req("path")?;
        if raw_path.trim().is_empty() {
            return Err(ToolError::new("path must not be empty"));
        }
        let target = absolute(&expand_tilde(&raw_path)).map_err(ToolError::new)?;
        if target
            .extension()
            .map(|ext| !ext.eq_ignore_ascii_case("mp4"))
            .unwrap_or(true)
        {
            return Err(ToolError::new(format!(
                "export path must end in .mp4 (this build exports mp4): {}",
                target.display()
            )));
        }
        self.check_export_target(&target)?;
        let overwrite = args.bool_opt("overwrite")?.unwrap_or(false);
        let timeout_seconds = args.number_opt("timeout_seconds")?.unwrap_or(240.0);
        if !timeout_seconds.is_finite() || !(1.0..=600.0).contains(&timeout_seconds) {
            return Err(ToolError::new("timeout_seconds must be between 1 and 600"));
        }
        let timeout = Duration::from_secs_f64(timeout_seconds);
        let started = Instant::now();
        let job = match self.editor.start_export_with(target.clone(), overwrite) {
            Ok(job) => job,
            Err(error) => {
                self.record_export(json!({
                    "file": target.display().to_string(),
                    "status": format!("failed: {error}"),
                }));
                return Err(ToolError::new(format!("export failed to start: {error}")));
            }
        };
        // Wait for completion, a timeout or a shutdown request.
        let stop = loop {
            if job.is_finished() {
                break None;
            }
            if self.is_shutting_down() {
                break Some(ExportStop::Shutdown);
            }
            if started.elapsed() >= timeout {
                break Some(ExportStop::Timeout(round3(timeout_seconds)));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if let Some(reason) = stop {
            job.cancel();
            // Give ffmpeg a moment to stop (killing it and removing the
            // partial file), then read the job's final result to decide the
            // status instead of assuming the cancel won.
            let grace = Instant::now() + Duration::from_secs(5);
            while !job.is_finished() && Instant::now() < grace {
                std::thread::sleep(Duration::from_millis(20));
            }
            let final_result = job.result().map(|result| match result {
                Ok(report) => Ok(report_parts(report)),
                Err(error) => Err(error.to_string()),
            });
            match final_result {
                Some(Ok((strategy, elapsed, ffprobe))) => {
                    return Ok(self.finish_export_ok(
                        &target,
                        strategy,
                        elapsed,
                        ffprobe,
                        Some("completed before cancellation took effect"),
                    ));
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
                let (strategy, elapsed, ffprobe) = report_parts(report);
                Ok(self.finish_export_ok(&target, strategy, elapsed, ffprobe, None))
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

    /// Records and returns a successful export's payload (`note` is set when
    /// the job completed just as a timeout/shutdown cancel was requested).
    fn finish_export_ok(
        &mut self,
        target: &Path,
        strategy: Value,
        elapsed: f64,
        ffprobe: Option<Value>,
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
        self.record_export(Value::Object(record));
        let mut payload = json!({
            "path": target.display().to_string(),
            "status": "done",
            "strategy": strategy,
            "elapsed_seconds": elapsed,
            "file_size_bytes": file_size,
            "ffprobe": ffprobe,
            "summary": self.summary(),
        });
        if let Some(note) = note {
            payload["note"] = json!(note);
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
fn report_parts(report: &editroom_editor::ExportReport) -> (Value, f64, Option<Value>) {
    let strategy = match &report.strategy {
        editroom_editor::Strategy::StreamCopy => json!("stream_copy"),
        editroom_editor::Strategy::Reencode { video_encoder } => {
            json!(format!("reencode:{video_encoder}"))
        }
    };
    let ffprobe = report.output.as_ref().map(|summary| {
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
    });
    (strategy, round3(report.elapsed.as_secs_f64()), ffprobe)
}

fn payload_duration(asset: &MediaAsset, fps: f64) -> f64 {
    if asset.kind == MediaKind::Image {
        return 5.0;
    }
    let frame = if fps > 0.0 { 1.0 / fps } else { 1.0 / 30.0 };
    f64::max(frame, (asset.duration * fps + 1e-6).floor() / fps)
}

fn collect_media_files(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) -> Result<(), ToolError> {
    if depth > 32 {
        return Err(ToolError::new(format!(
            "folder nesting is deeper than 32 levels at {}",
            dir.display()
        )));
    }
    let entries = fs::read_dir(dir)
        .map_err(|error| ToolError::new(format!("reading {} failed: {error}", dir.display())))?;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            ToolError::new(format!("reading {} failed: {error}", dir.display()))
        })?;
        paths.push(entry.path());
    }
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_media_files(&path, out, depth + 1)?;
        } else if editroom_editor::import::is_media_path(&path) {
            out.push(path);
            if out.len() > 10_000 {
                return Err(ToolError::new(
                    "more than 10000 media files were found in the given folders",
                ));
            }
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
            | "undo"
            | "redo"
            | "history"
    )
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
