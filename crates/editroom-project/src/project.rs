//! The project document: construction, JSON loading/saving in the original's
//! format, and media path stamping/resolution.
//!
//! File format facts from the original app:
//!
//! - The envelope is `SavedDocument` (`EditorModel.swift:46–49`):
//!   `{"version":1,"project":{…}}`.
//! - Saving runs `JSONEncoder` with `[.prettyPrinted, .sortedKeys]`
//!   (`EditorModel.swift`, `write(to:)`), so output is indented JSON with
//!   every object's keys sorted.
//! - Project files carry the extensions `room` or `cutplay`
//!   (`EditorModel.swift:3113`).
//! - Saving stamps each asset's `relativePath` first (`write(to:)` calls
//!   `stampRelativePaths(projectDir:)`).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::EditError;
use crate::model::{
    Clip, Marker, MediaAsset, Track, TrackKind, default_fps, default_height, default_width,
};

/// Largest project file accepted (JUSTIFICATION: a dense `.room` document is
/// well under a megabyte; 64 MiB leaves room for future fields while bound-
/// ing what a hand-edited or hostile file can allocate).
pub const MAX_PROJECT_BYTES: u64 = 64 * 1024 * 1024;

/// Hard bounds for the document's counts and numbers, checked on load and
/// save so a corrupt file cannot drive the editor into unbounded loops,
/// absurd zoom/format values or overflowing times.
const MAX_TRACKS: usize = 1024;
const MAX_CLIPS: usize = 100_000;
const MAX_ASSETS: usize = 100_000;
const MAX_MARKERS: usize = 100_000;
const MAX_DIMENSION: u32 = 32_768;
const MAX_FPS: f64 = 1000.0;
const MAX_TIME: f64 = 1.0e9;
const MAX_SPEED: f64 = 1000.0;

/// The save file's envelope (original `SavedDocument`, `EditorModel.swift:46`).
#[derive(Serialize)]
struct SavedDocumentRef<'a> {
    version: u64,
    project: &'a Project,
}

#[derive(Deserialize)]
struct SavedDocument {
    // Parsed so a file without the key fails like the original's decoder
    // does; the value itself is not interpreted yet (any version decodes).
    #[allow(dead_code)]
    version: u64,
    project: Project,
}

/// The whole project document (original `Project`, `Project.swift:605–640`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_fps")]
    pub fps: f64,
    /// HDR (HLG, Rec.2020, 10-bit); none is SDR Rec.709.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
    #[serde(rename = "settingsLocked", default)]
    pub settings_locked: bool,
    /// Bottom-up: index 0 is the bottom-most video track (V1).
    #[serde(rename = "videoTracks", default)]
    pub video_tracks: Vec<Track>,
    /// Top-down: index 0 is the top-most audio track (A1).
    #[serde(rename = "audioTracks", default)]
    pub audio_tracks: Vec<Track>,
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub assets: Vec<MediaAsset>,
    /// Remembered so repeat exports don't ask again (JSON key `exportName`).
    #[serde(
        rename = "exportName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub export_name: Option<String>,
    #[serde(rename = "exportDir", default, skip_serializing_if = "Option::is_none")]
    pub export_dir: Option<String>,
    /// Named points on the timeline; none (rather than an empty list) when
    /// there are no markers, as the original keeps it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<Vec<Marker>>,
    /// The in/out range set with I and O (JSON keys `inPoint`/`outPoint`).
    #[serde(rename = "inPoint", default, skip_serializing_if = "Option::is_none")]
    pub in_point: Option<f64>,
    #[serde(rename = "outPoint", default, skip_serializing_if = "Option::is_none")]
    pub out_point: Option<f64>,
    /// Fields this crate doesn't model yet (`magicHistory`, `captions`,
    /// `captionFixes`, `folders`, `hiddenMedia`, …), kept verbatim.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

impl Default for Project {
    fn default() -> Self {
        Project::new(1920, 1080, 30.0)
    }
}

impl Project {
    /// A fresh project: the given frame size and rate, two video and two
    /// audio tracks, nothing on them (original `Project()`).
    pub fn new(width: u32, height: u32, fps: f64) -> Project {
        Project {
            width,
            height,
            fps,
            hdr: None,
            settings_locked: false,
            video_tracks: vec![Track::new(TrackKind::Video), Track::new(TrackKind::Video)],
            audio_tracks: vec![Track::new(TrackKind::Audio), Track::new(TrackKind::Audio)],
            clips: Vec::new(),
            assets: Vec::new(),
            export_name: None,
            export_dir: None,
            markers: None,
            in_point: None,
            out_point: None,
            other: BTreeMap::new(),
        }
    }

    /// Parses a saved document (the whole `{"version":1,"project":…}` text).
    pub fn from_json(json: &str) -> Result<Project, EditError> {
        let doc: SavedDocument = serde_json::from_str(json).map_err(|error| {
            // serde_json refuses a number that overflows f64 before the
            // document is built; report it as an invalid document number.
            if error.to_string().contains("number out of range") {
                EditError::BadDocument(format!("a number is out of range: {error}"))
            } else {
                EditError::Json(error)
            }
        })?;
        let mut project = doc.project;
        inject_clip_defaults(&mut project);
        validate_project(&project)?;
        Ok(project)
    }

    /// The saved-document text for this project: pretty-printed with sorted
    /// keys, as the original's `JSONEncoder` writes it. A non-finite number
    /// (NaN or infinity) is refused instead of being written as `null`,
    /// which would make a file the original cannot open.
    pub fn to_json(&self) -> Result<String, EditError> {
        validate_project(self)?;
        let mut value = serde_json::to_value(SavedDocumentRef {
            version: 1,
            project: self,
        })?;
        sort_keys(&mut value);
        Ok(serde_json::to_string_pretty(&value)?)
    }

    /// Reads a project file (`.room` / `.cutplay`).
    ///
    /// Only a regular file up to [`MAX_PROJECT_BYTES`] is read (projects are
    /// JSON documents; a directory, device or multi-gigabyte file is refused
    /// before any allocation), then the document is validated.
    pub fn load(path: impl AsRef<Path>) -> Result<Project, EditError> {
        let path = path.as_ref();
        let metadata = std::fs::metadata(path).map_err(EditError::Io)?;
        if !metadata.is_file() {
            return Err(EditError::BadDocument(format!(
                "{} is not a regular file",
                path.display()
            )));
        }
        if metadata.len() > MAX_PROJECT_BYTES {
            return Err(EditError::BadDocument(format!(
                "{} is {} bytes; project files are limited to {MAX_PROJECT_BYTES} bytes",
                path.display(),
                metadata.len()
            )));
        }
        let mut json = String::new();
        let file = std::fs::File::open(path).map_err(EditError::Io)?;
        std::io::Read::read_to_string(
            &mut std::io::Read::take(file, MAX_PROJECT_BYTES + 1),
            &mut json,
        )
        .map_err(EditError::Io)?;
        if json.len() as u64 > MAX_PROJECT_BYTES {
            return Err(EditError::BadDocument(format!(
                "{} is larger than the {MAX_PROJECT_BYTES}-byte project limit",
                path.display()
            )));
        }
        Project::from_json(&json)
    }

    /// Writes a project file: a copy of the project with `relativePath`
    /// stamped for `path`'s folder, then the JSON text
    /// (original `EditorModel.write(to:)`).
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), EditError> {
        let path = std::path::absolute(path.as_ref())?;
        if let Ok(metadata) = std::fs::metadata(&path)
            && !metadata.is_file()
        {
            return Err(EditError::BadDocument(format!(
                "cannot save to {}: the target is not a regular file",
                path.display()
            )));
        }
        let mut saved = self.clone();
        saved.stamp_relative_paths(path.parent().unwrap_or(Path::new("")));
        let text = saved.to_json()?;
        std::fs::write(&path, text).map_err(EditError::Io)?;
        Ok(())
    }

    /// Records where each file sits relative to `project_dir`
    /// (original `Project.stampRelativePaths(projectDir:)`,
    /// `Project.swift:555–573`). Also stamped for linked folders, which are
    /// carried verbatim in `other`.
    pub fn stamp_relative_paths(&mut self, project_dir: impl AsRef<Path>) {
        let base = path_components(&project_dir.as_ref().to_string_lossy());
        for asset in &mut self.assets {
            let file = path_components(&asset.path);
            let shared = shared_prefix(&base, &file);
            let relative = join_relative(&base, &file, shared);
            asset.relative_path = Some(relative);
        }
        if let Some(Value::Array(folders)) = self.other.get_mut("folders") {
            for folder in folders {
                let Some(object) = folder.as_object_mut() else {
                    continue;
                };
                let Some(Value::String(path)) = object.get("path") else {
                    continue;
                };
                let dir = path_components(path);
                let shared = shared_prefix(&base, &dir);
                let relative = join_relative(&base, &dir, shared);
                object.insert("relativePath".to_string(), Value::String(relative));
            }
        }
    }

    /// Points assets (and linked folders) whose file has gone from its saved
    /// place at the same file relative to `project_dir`, when it's there.
    /// Returns how many assets were found that way
    /// (original `Project.resolveMovedMedia(projectDir:)`,
    /// `Project.swift:576–595`).
    pub fn resolve_moved_media(&mut self, project_dir: impl AsRef<Path>) -> usize {
        let dir = standardized(&project_dir.as_ref().to_string_lossy());
        let mut found = 0;

        // A folder brought in whole, moved along with the project:
        // everything in it moves with it.
        let moves = self.folder_moves(&dir);
        for (old, new) in moves {
            self.move_paths(&old, &new);
        }

        for asset in &mut self.assets {
            if std::path::Path::new(&asset.path).exists() {
                continue;
            }
            let Some(relative) = &asset.relative_path else {
                continue;
            };
            let candidate = join_dir_component(&dir, relative);
            if std::path::Path::new(&candidate).exists() {
                asset.path = candidate;
                found += 1;
            }
        }
        found
    }

    /// Whole folders that moved with the project: the folder's saved path is
    /// gone, and its `relativePath` points at a directory beside the project.
    fn folder_moves(&self, dir: &str) -> Vec<(String, String)> {
        let Some(Value::Array(folders)) = self.other.get("folders") else {
            return Vec::new();
        };
        folders
            .iter()
            .filter_map(|folder| {
                let object = folder.as_object()?;
                let path = object.get("path")?.as_str()?;
                if Path::new(path).exists() {
                    return None;
                }
                let relative = object.get("relativePath")?.as_str()?;
                let candidate = join_dir_component(dir, relative);
                if Path::new(&candidate).is_dir() {
                    Some((path.to_string(), candidate))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Everything at `old` (a file or folder) is now at `new`: library items,
    /// folders and hidden files under it are pointed there
    /// (original `Project.movePaths(from:to:)`, `MediaFolders.swift:92`).
    fn move_paths(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        let moved = |path: &str| -> Option<String> {
            if path == old
                || (path.len() > old.len()
                    && path.starts_with(old)
                    && path.as_bytes()[old.len()] == b'/')
            {
                Some(format!("{new}{}", &path[old.len()..]))
            } else {
                None
            }
        };
        for asset in &mut self.assets {
            if let Some(path) = moved(&asset.path) {
                asset.path = path;
            }
            if let Some(playable) = &asset.playable_path
                && let Some(path) = moved(playable)
            {
                asset.playable_path = Some(path);
            }
        }
        if let Some(Value::Array(folders)) = self.other.get_mut("folders") {
            for folder in folders {
                if let Some(object) = folder.as_object_mut()
                    && let Some(Value::String(path)) = object.get_mut("path")
                    && let Some(m) = moved(path)
                {
                    *path = m;
                }
            }
        }
        if let Some(Value::Array(hidden)) = self.other.get_mut("hiddenMedia") {
            for hidden in hidden {
                if let Value::String(path) = hidden
                    && let Some(m) = moved(path)
                {
                    *path = m;
                }
            }
        }
    }
}

/// Checks the document's numbers: a frame rate that is a positive finite
/// number, a non-empty frame size, and every stored time, level and speed
/// finite. A document that fails these can't be loaded or saved safely
/// (`EditError::BadDocument`).
fn validate_project(project: &Project) -> Result<(), EditError> {
    fn finite(what: impl FnOnce() -> String, value: f64) -> Result<(), EditError> {
        if value.is_finite() {
            Ok(())
        } else {
            Err(EditError::BadDocument(format!(
                "{} must be finite, got {value}",
                what()
            )))
        }
    }
    fn range(what: impl FnOnce() -> String, value: f64, lo: f64, hi: f64) -> Result<(), EditError> {
        if value.is_finite() && (lo..=hi).contains(&value) {
            Ok(())
        } else {
            Err(EditError::BadDocument(format!(
                "{} must be between {lo} and {hi}, got {value}",
                what()
            )))
        }
    }
    if !project.fps.is_finite() || project.fps <= 0.0 || project.fps > MAX_FPS {
        return Err(EditError::BadDocument(format!(
            "fps must be a positive finite number up to {MAX_FPS}, got {}",
            project.fps
        )));
    }
    if project.width == 0
        || project.height == 0
        || project.width > MAX_DIMENSION
        || project.height > MAX_DIMENSION
    {
        return Err(EditError::BadDocument(format!(
            "frame size must be between 1 and {MAX_DIMENSION}, got {}x{}",
            project.width, project.height
        )));
    }
    if project.video_tracks.len() + project.audio_tracks.len() > MAX_TRACKS {
        return Err(EditError::BadDocument(format!(
            "too many tracks: {} (limit {MAX_TRACKS})",
            project.video_tracks.len() + project.audio_tracks.len()
        )));
    }
    if project.clips.len() > MAX_CLIPS || project.assets.len() > MAX_ASSETS {
        return Err(EditError::BadDocument(format!(
            "too many clips/assets: {} clips, {} assets (limits {MAX_CLIPS}/{MAX_ASSETS})",
            project.clips.len(),
            project.assets.len()
        )));
    }
    if project.markers().len() > MAX_MARKERS {
        return Err(EditError::BadDocument(format!(
            "too many markers: {} (limit {MAX_MARKERS})",
            project.markers().len()
        )));
    }
    if let Some(t) = project.in_point {
        finite(|| "inPoint".to_owned(), t)
            .and_then(|()| range(|| "inPoint".to_owned(), t, 0.0, MAX_TIME))?;
    }
    if let Some(t) = project.out_point {
        finite(|| "outPoint".to_owned(), t)
            .and_then(|()| range(|| "outPoint".to_owned(), t, 0.0, MAX_TIME))?;
    }
    for track in project.video_tracks.iter().chain(&project.audio_tracks) {
        let id = track.id;
        finite(|| format!("track {id} gainDB"), track.gain_db)?;
        finite(|| format!("track {id} duckDB"), track.duck_db)?;
    }
    for clip in &project.clips {
        let id = clip.id;
        for (name, value) in [
            ("start", clip.start),
            ("duration", clip.duration),
            ("sourceStart", clip.source_start),
            ("speed", clip.speed),
            ("gainDB", clip.gain_db),
            ("fadeIn", clip.fade_in),
            ("fadeOut", clip.fade_out),
        ] {
            finite(|| format!("clip {id} {name}"), value)?;
        }
        // Starts may be slightly negative in imported documents (the
        // original clamps edits at zero but keeps the document); only their
        // magnitude is bounded.
        range(
            || format!("clip {id} start"),
            clip.start,
            -MAX_TIME,
            MAX_TIME,
        )?;
        range(
            || format!("clip {id} duration"),
            clip.duration,
            0.0,
            MAX_TIME,
        )?;
        range(
            || format!("clip {id} sourceStart"),
            clip.source_start,
            -MAX_TIME,
            MAX_TIME,
        )?;
        range(|| format!("clip {id} speed"), clip.speed, 1.0e-4, MAX_SPEED)?;
        range(|| format!("clip {id} fadeIn"), clip.fade_in, 0.0, MAX_TIME)?;
        range(
            || format!("clip {id} fadeOut"),
            clip.fade_out,
            0.0,
            MAX_TIME,
        )?;
    }
    for asset in &project.assets {
        let id = asset.id;
        finite(|| format!("asset {id} duration"), asset.duration)?;
        finite(|| format!("asset {id} fps"), asset.fps)?;
        range(
            || format!("asset {id} duration"),
            asset.duration,
            0.0,
            MAX_TIME,
        )?;
        range(|| format!("asset {id} fps"), asset.fps, 0.0, MAX_FPS)?;
    }
    for marker in project.markers() {
        let id = marker.id;
        finite(|| format!("marker {id} time"), marker.time)?;
        range(|| format!("marker {id} time"), marker.time, 0.0, MAX_TIME)?;
    }
    Ok(())
}

/// Clips the original wrote always carry `color` and `text`: its decoder
/// requires both keys on every clip. A file without them can't have come
/// from the original, but it is read anyway — and the defaults filled in,
/// so what this crate saves stays readable there
/// (original `Clip` defaults, `Project.swift:167`).
fn inject_clip_defaults(project: &mut Project) {
    for clip in &mut project.clips {
        clip.other
            .entry("color".to_string())
            .or_insert_with(crate::edit::default_color);
        clip.other
            .entry("text".to_string())
            .or_insert_with(crate::edit::default_text);
    }
}

/// Sorts every object's keys, mirroring the original's `.sortedKeys`.
///
/// Done by hand rather than relying on `serde_json::Map` being a `BTreeMap`:
/// another workspace member could switch it to an insertion-ordered map by
/// enabling `preserve_order`, and key order would silently drift.
fn sort_keys(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let mut pairs: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            for (_, inner) in &mut pairs {
                sort_keys(inner);
            }
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            *map = pairs.into_iter().collect();
        }
        Value::Array(items) => {
            for item in items {
                sort_keys(item);
            }
        }
        _ => {}
    }
}

/// Lexical path components, the way `URL.pathComponents` counts them for
/// standardized paths: no empty pieces, `.` dropped, `..` resolved where it
/// can be. An absolute path never climbs above its root; a relative path may
/// start with `..`.
fn path_components(path: &str) -> Vec<String> {
    let absolute = path.starts_with('/');
    let mut out: Vec<String> = Vec::new();
    for piece in path.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                if absolute && out.is_empty() {
                    // Already at the root; standardized URLs stay there.
                } else if (!absolute && out.is_empty())
                    || out.last().map(String::as_str) == Some("..")
                {
                    out.push("..".to_string());
                } else {
                    out.pop();
                }
            }
            piece => out.push(piece.to_string()),
        }
    }
    out
}

/// How many leading components the two paths share.
fn shared_prefix(base: &[String], file: &[String]) -> usize {
    base.iter().zip(file).take_while(|(a, b)| a == b).count()
}

/// The tail of `file` after the shared prefix, with `..` for the rest of
/// `base`, joined with `/` (original `stampRelativePaths`).
fn join_relative(base: &[String], file: &[String], shared: usize) -> String {
    let mut parts: Vec<&str> = vec![".."; base.len().saturating_sub(shared)];
    parts.extend(file.iter().skip(shared).map(String::as_str));
    parts.join("/")
}

/// Joins a directory and a relative piece, then resolves it lexically, the
/// way `URL(appendPathComponent:).standardizedFileURL.path` would.
fn join_dir_component(dir: &str, relative: &str) -> String {
    if dir.is_empty() || dir == "/" {
        standardized(relative)
    } else {
        standardized(&format!("{dir}/{relative}"))
    }
}

/// The path rebuilt from its lexical components: `/a/b` for absolute, `a/b`
/// (possibly leading `..`) for relative.
fn standardized(path: &str) -> String {
    let absolute = path.starts_with('/');
    let joined = path_components(path).join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_components_resolve_dotdot_lexically() {
        assert_eq!(path_components("/a/./b/../c"), vec!["a", "c"]);
        assert_eq!(
            path_components("/../x"),
            vec!["x"],
            "cannot climb above root"
        );
        assert_eq!(path_components("../x"), vec!["..", "x"]);
        assert_eq!(path_components("a//b/"), vec!["a", "b"]);
        assert!(path_components("").is_empty());
    }

    #[test]
    fn standardized_rebuilds_paths() {
        assert_eq!(standardized("/a/./b/../c/"), "/a/c");
        assert_eq!(standardized("../x"), "../x");
    }

    #[test]
    fn relative_path_climbs_out_of_the_project_dir() {
        let base = path_components("/Users/me/Films/Project");
        let file = path_components("/Users/me/Media/a.mov");
        let shared = shared_prefix(&base, &file);
        assert_eq!(join_relative(&base, &file, shared), "../../Media/a.mov");
    }

    #[test]
    fn sort_keys_orders_nested_objects() {
        let mut value: Value =
            serde_json::from_str(r#"{"b":{"y":1,"a":2},"a":[{},{"z":1,"c":2}]}"#).expect("json");
        sort_keys(&mut value);
        assert_eq!(
            serde_json::to_string(&value).expect("json"),
            r#"{"a":[{},{"c":2,"z":1}],"b":{"a":2,"y":1}}"#
        );
    }

    #[test]
    fn envelope_carries_version_and_project() {
        let project = Project::new(640, 360, 24.0);
        let doc: SavedDocument =
            serde_json::from_str(&project.to_json().expect("json")).expect("own output re-reads");
        assert_eq!(doc.version, 1);
        assert_eq!(doc.project.width, 640);
    }

    #[test]
    fn load_rejects_directories_and_oversized_files() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-project-tests").join("load-limits");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let error = Project::load(&dir).expect_err("a directory is not a project file");
        assert!(matches!(error, EditError::BadDocument(_)), "{error:?}");

        let big = dir.join("big.room");
        let file = std::fs::File::create(&big).expect("create");
        file.set_len(MAX_PROJECT_BYTES + 1).expect("sparse length");
        let error = Project::load(&big).expect_err("oversized file is refused");
        assert!(matches!(error, EditError::BadDocument(_)), "{error:?}");
    }

    #[test]
    fn document_number_ranges_are_validated() {
        let mut project = Project::new(640, 360, 30.0);
        project.fps = 0.0;
        assert!(project.to_json().is_err(), "zero fps");
        project.fps = 30.0;
        project.width = 0;
        assert!(project.to_json().is_err(), "zero width");
        project.width = 640;
        project.fps = 1.0e6;
        assert!(project.to_json().is_err(), "absurd fps");
        project.fps = 30.0;

        // A clip with a negative duration or zero/negative speed is refused.
        let asset: MediaAsset = serde_json::from_value(serde_json::json!({
            "id": "BBBBBBB0-0000-4000-8000-000000000001",
            "path": "/media/x.mp4",
            "name": "x",
            "kind": "video",
            "duration": 4.0,
            "width": 640,
            "height": 360,
            "fps": 30,
            "hasAudio": true,
        }))
        .expect("asset");
        let video = project.video_tracks[0].id;
        let audio = project.audio_tracks[0].id;
        project.assets.push(asset.clone());
        project
            .append_asset(asset.id, video, audio)
            .expect("append");
        project.clips[0].duration = -1.0;
        assert!(project.to_json().is_err(), "negative clip duration");
        project.clips[0].duration = 4.0;
        project.clips[0].speed = 0.0;
        assert!(project.to_json().is_err(), "zero clip speed");
        project.clips[0].speed = 1.0e9;
        assert!(project.to_json().is_err(), "absurd clip speed");
        project.clips[0].speed = 1.0;
        project.assets[0].duration = -2.0;
        assert!(project.to_json().is_err(), "negative asset duration");
        project.assets[0].duration = 4.0;
        assert!(project.to_json().is_ok(), "valid document still saves");
    }
}
