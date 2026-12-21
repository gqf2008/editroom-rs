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
use uuid::Uuid;

use crate::captions::{CaptionFix, CaptionTrack};
use crate::folders::{Folder, MediaTree};
use crate::model::{
    Clip, Marker, MediaAsset, Track, TrackKind, default_fps, default_height, default_width,
};
use crate::{AssetId, EditError};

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
pub(crate) const MAX_TIME: f64 = 1.0e9;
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
    /// The caption track, when there is one (see `captions.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captions: Option<CaptionTrack>,
    /// Words fixed or left out on captions, by file.
    #[serde(
        rename = "captionFixes",
        default,
        with = "crate::serde_uuid::map",
        skip_serializing_if = "Option::is_none"
    )]
    pub caption_fixes: Option<BTreeMap<Uuid, Vec<CaptionFix>>>,
    /// Folders on disk brought in whole, which the Media panel mirrors
    /// (`MediaFolders.swift`); omitted when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<Folder>>,
    /// Files (or whole folders) in those folders taken out of the project,
    /// so they don't come back when the folder is next looked at; omitted
    /// when empty.
    #[serde(
        rename = "hiddenMedia",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub hidden_media: Option<Vec<String>>,
    /// Fields this crate doesn't model yet (`magicHistory`, …), kept
    /// verbatim.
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
            captions: None,
            caption_fixes: None,
            folders: None,
            hidden_media: None,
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
        let project = doc.project;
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
    /// `Project.swift:555–573`). Linked folders are stamped the same way.
    pub fn stamp_relative_paths(&mut self, project_dir: impl AsRef<Path>) {
        let dir = project_dir.as_ref().to_string_lossy();
        for asset in &mut self.assets {
            asset.relative_path = Some(relative_path(&dir, &asset.path));
        }
        if let Some(folders) = &mut self.folders {
            for folder in folders {
                folder.relative_path = Some(relative_path(&dir, &folder.path));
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
        let Some(folders) = &self.folders else {
            return Vec::new();
        };
        folders
            .iter()
            .filter_map(|folder| {
                if Path::new(&folder.path).exists() {
                    return None;
                }
                let relative = folder.relative_path.as_deref()?;
                let candidate = join_dir_component(dir, relative);
                if Path::new(&candidate).is_dir() {
                    Some((folder.path.clone(), candidate))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Everything at `old` (a file or folder) is now at `new`: library items,
    /// folders and hidden files under it are pointed there
    /// (original `Project.movePaths(from:to:)`, `MediaFolders.swift:92`).
    pub fn move_paths(&mut self, old: &str, new: &str) {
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
        if let Some(folders) = &mut self.folders {
            for folder in folders {
                if let Some(path) = moved(&folder.path) {
                    folder.path = path;
                }
            }
        }
        if let Some(hidden) = &mut self.hidden_media {
            for path in hidden {
                if let Some(m) = moved(path) {
                    *path = m;
                }
            }
        }
    }

    /// The folder brought in whole that holds `path`, if any (the innermost
    /// when they are nested) (original `Project.linkedFolder(holding:)`).
    pub fn linked_folder(&self, path: &str) -> Option<&Folder> {
        self.folders
            .as_ref()?
            .iter()
            .filter(|folder| Folder::contains(&folder.path, path))
            .max_by_key(|folder| folder.path.len())
    }

    /// Whether a file in a linked folder was taken out of the project
    /// (original `Project.isHidden(_:)`). Used by the folder tree's tests and
    /// the folder disk scan (issue 39).
    pub fn is_hidden(&self, path: &str) -> bool {
        self.hidden_media
            .as_ref()
            .is_some_and(|hidden| hidden.iter().any(|h| Folder::contains(h, path)))
    }

    /// Starts following a folder brought in whole (original
    /// `EditorModel.linkFolder`, `EditorModel.swift:1744–1758`):
    ///
    /// - everything left out of it comes back (`hiddenMedia` entries inside
    ///   it or holding it are dropped);
    /// - a folder already inside a linked folder is not linked again
    ///   (`(None, true)`);
    /// - linked folders inside it become part of it;
    /// - otherwise a new [`Folder`] with `bookmark` is added (`(Some(folder),
    ///   false)`).
    pub fn link_folder(&mut self, path: &str, bookmark: Option<String>) -> (Option<Folder>, bool) {
        if let Some(hidden) = &mut self.hidden_media {
            hidden.retain(|h| !(Folder::contains(path, h) || Folder::contains(h, path)));
            if hidden.is_empty() {
                self.hidden_media = None;
            }
        }
        if self.linked_folder(path).is_some() {
            return (None, true);
        }
        let mut folder = Folder::new(path);
        folder.bookmark = bookmark;
        let mut list: Vec<Folder> = self
            .folders
            .take()
            .unwrap_or_default()
            .into_iter()
            .filter(|existing| !Folder::contains(path, &existing.path))
            .collect();
        list.push(folder.clone());
        self.folders = Some(list);
        (Some(folder), false)
    }

    /// Brings a file (or package) back into the project when it was left out
    /// of a linked folder: the `hiddenMedia` entries holding it are dropped
    /// (original `importFiles`'s `hiddenMedia?.removeAll { contains($0, path) }`,
    /// `EditorModel.swift:1633`).
    pub fn unhide_path(&mut self, path: &str) {
        let Some(hidden) = &mut self.hidden_media else {
            return;
        };
        hidden.retain(|h| !Folder::contains(h, path));
        if hidden.is_empty() {
            self.hidden_media = None;
        }
    }

    /// Linked folders with nothing left in the project are let go
    /// (original `Project.pruneFolders`). Hidden files outside every
    /// remaining folder don't matter any more and are dropped too; an empty
    /// list is stored as none.
    pub fn prune_folders(&mut self) {
        let Some(folders) = self.folders.take() else {
            return;
        };
        let kept: Vec<Folder> = folders
            .into_iter()
            .filter(|folder| {
                self.assets
                    .iter()
                    .any(|asset| Folder::contains(&folder.path, &asset.path))
            })
            .collect();
        self.folders = if kept.is_empty() { None } else { Some(kept) };
        let hidden = self.hidden_media.take().map(|hidden| {
            hidden
                .into_iter()
                .filter(|h| {
                    self.folders
                        .as_ref()
                        .is_some_and(|k| k.iter().any(|folder| Folder::contains(&folder.path, h)))
                })
                .collect::<Vec<_>>()
        });
        self.hidden_media = hidden.filter(|hidden| !hidden.is_empty());
    }

    /// Takes items out of the project (the files stay where they are), with
    /// any clips that use them: one undo step brings them all back
    /// (original `EditorModel.removeAssets(_:folders:)`,
    /// `EditorModel.swift:2009–2067`).
    ///
    /// `folders`: whole folders in the Media panel going too, with
    /// everything in them. A picked linked folder is removed from `folders`;
    /// any other picked folder path and the files taken out of a linked
    /// folder are recorded in `hiddenMedia` so they don't come back.
    /// Returns the removed asset ids.
    pub fn remove_assets(&mut self, assets: &[AssetId], folders: &[String]) -> Vec<AssetId> {
        let mut tree = MediaTree::from_folders(self.folders.as_deref().unwrap_or(&[]));
        tree.place_assets(self.assets.iter().map(|asset| asset.path.as_str()));
        let in_folders: std::collections::HashSet<AssetId> = folders
            .iter()
            .flat_map(|folder| tree.assets_under(folder, &self.assets))
            .map(|asset| asset.id)
            .collect();
        let picked: std::collections::HashSet<AssetId> = assets.iter().copied().collect();
        let loose: std::collections::HashSet<AssetId> =
            picked.difference(&in_folders).copied().collect();
        let ids: std::collections::HashSet<AssetId> =
            loose.iter().chain(in_folders.iter()).copied().collect();
        if ids.is_empty() {
            if folders.is_empty() {
                return Vec::new();
            }
            // Folders with nothing in them (missing ones, say): just let go.
            if let Some(list) = &mut self.folders {
                list.retain(|folder| !folders.contains(&folder.path));
            }
            self.prune_folders();
            return Vec::new();
        }
        let mut hidden = self.hidden_media.take().unwrap_or_default();
        for folder in folders {
            let linked = self
                .folders
                .as_ref()
                .is_some_and(|list| list.iter().any(|f| f.path == *folder));
            if linked {
                if let Some(list) = &mut self.folders {
                    list.retain(|f| f.path != *folder);
                }
            } else {
                hidden.push(folder.clone());
            }
        }
        // Files in a linked folder are left out of it from now on, so they
        // don't come back.
        let hidden_from_assets: Vec<String> = self
            .assets
            .iter()
            .filter(|asset| loose.contains(&asset.id) && self.linked_folder(&asset.path).is_some())
            .map(|asset| asset.path.clone())
            .collect();
        hidden.extend(hidden_from_assets);
        self.hidden_media = if hidden.is_empty() {
            None
        } else {
            Some(hidden)
        };
        self.clips
            .retain(|clip| !clip.asset_id.is_some_and(|id| ids.contains(&id)));
        self.assets.retain(|asset| !ids.contains(&asset.id));
        self.prune_folders();
        let mut removed: Vec<AssetId> = ids.into_iter().collect();
        removed.sort();
        removed
    }

    /// Takes a folder in the Media panel out of the project, with everything
    /// in it (original `EditorModel.removeFolder(_:)`).
    pub fn remove_folder(&mut self, folder: &str) -> Vec<AssetId> {
        self.remove_assets(&[], &[folder.to_string()])
    }

    /// Trims clips that run past the end of a shorter reloaded file, or
    /// drops clips that start past it (original `Project.fitClips(toMedia:)`,
    /// `Project.swift:1296–1312`). One undo step when it changes anything.
    pub fn fit_clips_to_media(&mut self, ids: &[AssetId]) {
        let mut gone = std::collections::HashSet::new();
        for i in 0..self.clips.len() {
            let clip = self.clips[i].clone();
            let Some(asset_id) = clip.asset_id else {
                continue;
            };
            if !ids.contains(&asset_id) {
                continue;
            }
            let Some(limit) = self.source_limit(&clip) else {
                continue;
            };
            if limit <= 0.0 || clip.source_start + clip.source_length() <= limit + 1e-4 {
                continue;
            }
            if clip.source_start >= limit - 1e-3 {
                gone.insert(clip.id);
                continue;
            }
            // Where on the timeline the clip reaches the file's end.
            let (mut lo, mut hi) = (clip.start, clip.end());
            for _ in 0..40 {
                let m = (lo + hi) / 2.0;
                if clip.source_time_at(m) < limit {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            self.clips[i].trim_tail_to(lo);
        }
        self.clips.retain(|clip| !gone.contains(&clip.id));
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
        let finite_msg = |what: &str, value: f64| -> Result<(), EditError> {
            if value.is_finite() {
                Ok(())
            } else {
                Err(EditError::BadDocument(format!(
                    "clip {id} {what} must be finite, got {value}"
                )))
            }
        };
        let range_msg = |what: &str, value: f64, lo: f64, hi: f64| -> Result<(), EditError> {
            if value.is_finite() && (lo..=hi).contains(&value) {
                Ok(())
            } else {
                Err(EditError::BadDocument(format!(
                    "clip {id} {what} must be between {lo} and {hi}, got {value}"
                )))
            }
        };
        validate_clip_details(clip, &finite_msg, &range_msg)?;
    }
    if let Some(captions) = &project.captions {
        let style = &captions.style;
        for (name, value) in [
            ("size", style.size),
            ("y", style.y),
            ("textColor.r", style.text_color.r),
            ("textColor.g", style.text_color.g),
            ("textColor.b", style.text_color.b),
            ("textColor.a", style.text_color.a),
            ("highlightColor.r", style.highlight_color.r),
            ("highlightColor.g", style.highlight_color.g),
            ("highlightColor.b", style.highlight_color.b),
            ("highlightColor.a", style.highlight_color.a),
            ("outlineColor.r", style.outline_color.r),
            ("outlineColor.g", style.outline_color.g),
            ("outlineColor.b", style.outline_color.b),
            ("outlineColor.a", style.outline_color.a),
        ] {
            finite(|| format!("caption style {name}"), value)?;
        }
        if let Some(tracking) = style.tracking {
            finite(|| "caption style tracking".to_owned(), tracking)?;
        }
        if let Some(x) = style.x {
            finite(|| "caption style x".to_owned(), x)?;
        }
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

/// Validates the modelled extension fields on one clip (grade, transform,
/// transition, ramp, text and effects): their numbers must be finite and
/// inside the ranges the original's controls produce, so a corrupt document
/// cannot store NaN or absurd values.
fn validate_clip_details(
    clip: &Clip,
    finite: &impl Fn(&str, f64) -> Result<(), EditError>,
    range: &impl Fn(&str, f64, f64, f64) -> Result<(), EditError>,
) -> Result<(), EditError> {
    for (name, value) in [
        ("color.r", clip.color.r),
        ("color.g", clip.color.g),
        ("color.b", clip.color.b),
        ("color.a", clip.color.a),
        ("text.size", clip.text.size),
        ("text.x", clip.text.x),
        ("text.y", clip.text.y),
        ("text.color.r", clip.text.color.r),
        ("text.color.g", clip.text.color.g),
        ("text.color.b", clip.text.color.b),
        ("text.color.a", clip.text.color.a),
    ] {
        finite(name, value)?;
    }
    if let Some(o) = &clip.text.outline {
        finite("text.outline.width", o.width)?;
    }
    if let Some(s) = &clip.text.shadow {
        for (name, value) in [
            ("opacity", s.opacity),
            ("blur", s.blur),
            ("distance", s.distance),
        ] {
            finite(&format!("text.shadow.{name}"), value)?;
        }
        if let Some(angle) = s.angle {
            finite("text.shadow.angle", angle)?;
        }
    }
    if let Some(t) = clip.text.tracking {
        finite("text.tracking", t)?;
    }
    if let Some(g) = &clip.grade {
        for (name, value) in [
            ("lookIntensity", g.look_intensity),
            ("exposure", g.exposure),
            ("contrast", g.contrast),
            ("saturation", g.saturation),
            ("temperature", g.temperature),
            ("tint", g.tint),
            ("shadows.x", g.shadows.x),
            ("shadows.y", g.shadows.y),
            ("midtones.x", g.midtones.x),
            ("midtones.y", g.midtones.y),
            ("highlights.x", g.highlights.x),
            ("highlights.y", g.highlights.y),
            ("shadowsLevel", g.shadows_level),
            ("midtonesLevel", g.midtones_level),
            ("highlightsLevel", g.highlights_level),
        ] {
            finite(&format!("grade.{name}"), value)?;
        }
    }
    if let Some(transform) = &clip.transform {
        range("transform.scale", transform.scale, 0.0001, MAX_SPEED)?;
        for (name, value) in [("x", transform.x), ("y", transform.y)] {
            finite(&format!("transform.{name}"), value)?;
        }
        if let Some(z) = &transform.zoom {
            if let Some(from) = z.from {
                finite("transform.zoom.from", from)?;
            }
            for (name, value) in [("p1", z.p1), ("p2", z.p2), ("p3", z.p3), ("p4", z.p4)] {
                finite(&format!("transform.zoom.{name}"), value)?;
            }
        }
        for (label, m) in [("xMove", &transform.x_move), ("yMove", &transform.y_move)] {
            if let Some(m) = m {
                for (name, value) in [
                    ("from", m.from),
                    ("p1", m.p1),
                    ("p2", m.p2),
                    ("p3", m.p3),
                    ("p4", m.p4),
                ] {
                    finite(&format!("transform.{label}.{name}"), value)?;
                }
            }
        }
    }
    if let Some(t) = &clip.transition_in {
        range("transitionIn.duration", t.duration, 0.0, MAX_TIME)?;
    }
    if let Some(r) = &clip.ramp {
        range("ramp.startSpeed", r.start_speed, 1.0e-4, MAX_SPEED)?;
        range("ramp.endSpeed", r.end_speed, 1.0e-4, MAX_SPEED)?;
        for (name, value) in [
            ("inFrom", r.in_from),
            ("inTo", r.in_to),
            ("outFrom", r.out_from),
            ("outTo", r.out_to),
        ] {
            finite(&format!("ramp.{name}"), value)?;
        }
    }
    if let Some(rs) = &clip.reversed_from {
        finite("reversedFrom.sourceStart", rs.source_start)?;
    }
    if let Some(b) = &clip.blend {
        range("blend.opacity", b.opacity, 0.0, 100.0)?;
    }
    if let Some(m) = &clip.mask {
        for (name, value) in [
            ("x", m.x),
            ("y", m.y),
            ("width", m.width),
            ("height", m.height),
            ("rotation", m.rotation),
            ("feather", m.feather),
            ("corners", m.corners),
        ] {
            finite(&format!("mask.{name}"), value)?;
        }
        if let Some(shadow) = m.shadow {
            finite("mask.shadow", shadow)?;
        }
    }
    if let Some(k) = &clip.green_screen {
        finite("greenScreen.threshold", k.threshold)?;
        finite("greenScreen.feather", k.feather)?;
    }
    if let Some(hs) = &clip.hue_saturation {
        for shift in hs.shifts.values() {
            for value in [shift.hue, shift.saturation, shift.lightness] {
                finite("hueSaturation shift", value)?;
            }
        }
    }
    if let Some(lv) = &clip.levels {
        finite("levels.black", lv.black)?;
        finite("levels.white", lv.white)?;
        if let Some(mid) = lv.midtones {
            finite("levels.midtones", mid)?;
        }
    }
    if let Some(g) = &clip.grain {
        for (name, value) in [
            ("amount", g.amount),
            ("size", g.size),
            ("roughness", g.roughness),
        ] {
            finite(&format!("grain.{name}"), value)?;
        }
        if let Some(c) = g.chroma {
            finite("grain.chroma", c)?;
        }
    }
    if let Some(v) = &clip.voice_isolation {
        finite("voiceIsolation.amount", v.amount)?;
    }
    if let Some(eq) = &clip.eq {
        for (name, value) in [("bass", eq.bass), ("mid", eq.mid), ("treble", eq.treble)] {
            finite(&format!("eq.{name}"), value)?;
        }
    }
    Ok(())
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
pub(crate) fn standardized(path: &str) -> String {
    let absolute = path.starts_with('/');
    let joined = path_components(path).join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

/// `path` as seen from the folder `project_dir` (original
/// `stampRelativePaths`): shared leading components drop out and `..` climbs
/// out of the rest of `project_dir`.
pub(crate) fn relative_path(project_dir: &str, path: &str) -> String {
    let base = path_components(project_dir);
    let target = path_components(path);
    let shared = shared_prefix(&base, &target);
    join_relative(&base, &target, shared)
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
