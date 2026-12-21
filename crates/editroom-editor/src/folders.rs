//! Media folders on disk: importing folders, reloading them, locating a
//! moved folder, and bringing the project up to date with the disk
//! (`EditorModel.syncFolders`, `EditorModel.swift:1762–1795`, and friends).
//!
//! The folder scan itself lives in `editroom_project::folders` (pure file
//! system work); the platform bookmark calls live in `editroom_media::bookmark`
//! (macOS NSURL bookmarks, `None` on other platforms); this module puts them
//! together with the editor's undo steps and media probing, following the
//! original's order and rules.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use editroom_project::folders::standardized_path;
use editroom_project::{AssetId, Folder, MediaAsset, MediaTree, Project};

use crate::document::{IMPORT_LABEL, ReloadOutcome};
use crate::import::{ImportOutcome, probe_asset};
use crate::visuals::THUMBNAIL_WIDTH;
use crate::{Editor, EditorError};

/// The undo label of "Reload Folder from Disk".
const LABEL_RELOAD_FOLDER: &str = "Reload Folder";
/// The undo label of locating a linked folder.
const LABEL_LOCATE_FOLDER: &str = "Locate Folder";
/// The undo label of a folder sync (Reload Folder from Disk, opening a
/// project's sync, or an explicit sync).
const LABEL_SYNC_FOLDERS: &str = "Sync Folders";

/// One folder handed to an import with the media files found in it
/// (recursively, hidden files and package descendants skipped). Built on a
/// worker thread for the shell's background import, or by [`Editor::import`]
/// directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderScan {
    /// The folder as it will be linked (absolute, lexically standardized).
    pub path: String,
    /// Its media files, in scan order.
    pub files: Vec<String>,
}

/// What one sync with the disk did (`Editor::sync_folders`).
#[derive(Debug, Default)]
pub struct SyncOutcome {
    /// Linked folders found again by their bookmark.
    pub folders_relocated: usize,
    /// Assets found again by their bookmark.
    pub assets_relocated: usize,
    /// Missing assets replaced by a same-name file in another format
    /// (`adoptReplacements`).
    pub replaced: usize,
    /// Unused assets deleted from an existing linked folder removed from the
    /// library.
    pub removed: usize,
    /// New files in linked folders imported.
    pub added: usize,
    /// Files in linked folders that could not be read.
    pub failed: Vec<(PathBuf, EditorError)>,
    /// The library items just added (thumbnails are requested for them).
    pub new_assets: Vec<AssetId>,
    /// Assets whose files changed (moved, replaced, removed): their cached
    /// posters, filmstrips and waveforms are dropped.
    pub invalidate: Vec<AssetId>,
    /// Whether the document changed at all.
    pub changed: bool,
}

/// What one [`Editor::reload_folder`] did: the folder sync, followed by
/// reloading the probed metadata of every item under the folder (original
/// `reloadFolder` = `syncFolders()` then `reloadMedia(ids)`).
#[derive(Debug, Default)]
pub struct ReloadFolderOutcome {
    /// The sync that ran first.
    pub sync: SyncOutcome,
    /// The metadata reload of the folder's items.
    pub reload: ReloadOutcome,
}

/// A bookmark for `path` as the project stores it (`None` off macOS).
fn make_bookmark(path: &str) -> Option<String> {
    editroom_media::bookmark::make(path)
}

/// Where a bookmarked file or folder is now, lexically standardized
/// (original `Bookmark.resolve`).
fn resolve_bookmark(bookmark: Option<&str>) -> Option<String> {
    let path = editroom_media::bookmark::resolve(bookmark?)?;
    Some(standardized_path(&path))
}

/// A renamed file's name without its extension (`deletingPathExtension()
/// .lastPathComponent`).
fn file_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| {
            Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string())
        })
}

/// Gives older projects bookmarks for files and folders that are where they
/// were (original `EditorModel.load`, `EditorModel.swift:3222–3224`): run
/// when a project opens, before the document's clean state is settled, so
/// the new bookmarks alone do not mark it dirty.
pub(crate) fn fill_missing_bookmarks(project: &mut Project) {
    for asset in &mut project.assets {
        if asset.bookmark.is_none() && Path::new(&asset.path).exists() {
            asset.bookmark = make_bookmark(&asset.path);
        }
    }
    if let Some(folders) = &mut project.folders {
        for folder in folders {
            if folder.bookmark.is_none() && Folder::is_folder(&folder.path) {
                folder.bookmark = make_bookmark(&folder.path);
            }
        }
    }
}

/// Probes `path` as a replacement for `old`: same id and name, the new
/// file's metadata (original `MediaStore.importFile(_:replacing:)`: the new
/// file must be the same kind of media).
pub(crate) fn probe_replacing(path: &Path, old: &MediaAsset) -> Result<MediaAsset, EditorError> {
    let probed = probe_asset(path)?;
    if probed.kind != old.kind {
        return Err(EditorError::Unsupported(format!(
            "cannot point a {:?} item at {} ({:?})",
            old.kind,
            path.display(),
            probed.kind
        )));
    }
    Ok(MediaAsset {
        id: old.id,
        path: probed.path,
        relative_path: old.relative_path.clone(),
        playable_path: probed.playable_path,
        name: old.name.clone(),
        kind: probed.kind,
        duration: probed.duration,
        width: probed.width,
        height: probed.height,
        fps: probed.fps,
        has_audio: probed.has_audio,
        bookmark: None,
        other: probed.other,
    })
}

/// Adds one probed asset to the project unless its path is already there;
/// records the library item in `outcome.added` (deduplicated) and in
/// `new_ids` when it was really added.
fn add_imported(
    project: &mut Project,
    mut asset: MediaAsset,
    outcome: &mut ImportOutcome,
    new_ids: &mut Vec<AssetId>,
) {
    if let Some(existing) = project.assets.iter().find(|item| item.path == asset.path) {
        let id = existing.id;
        if !outcome.added.contains(&id) {
            outcome.added.push(id);
        }
        return;
    }
    asset.bookmark = make_bookmark(&asset.path);
    let id = asset.id;
    project.assets.push(asset);
    if !outcome.added.contains(&id) {
        outcome.added.push(id);
    }
    if !new_ids.contains(&id) {
        new_ids.push(id);
    }
}

/// The paths in `old_path`'s folder that could replace it
/// (`adoptReplacements`, `EditorModel.swift:1840–1877`): a file with the same
/// stem (case-insensitive) and another extension that is media and neither
/// used by a library item nor already taken.
fn replacement_matches(
    old_path: &str,
    used: &HashSet<String>,
    taken: &HashSet<String>,
) -> Vec<String> {
    let old = Path::new(old_path);
    let (Some(dir), Some(name)) = (old.parent(), old.file_name()) else {
        return Vec::new();
    };
    let stem = Path::new(name)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let old_extension = old
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let candidate = entry.path();
        let candidate_stem = candidate
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if candidate_stem != stem {
            continue;
        }
        let candidate_extension = candidate
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if candidate_extension == old_extension {
            continue;
        }
        if !editroom_project::folders::is_media_path(&candidate) {
            continue;
        }
        let path = standardized_path(&candidate.to_string_lossy());
        if used.contains(&path) || taken.contains(&path) {
            continue;
        }
        matches.push(path);
    }
    matches
}

/// The probed metadata and the probe failures of a reload run: `(fresh,
/// failed)`.
pub(crate) type ReloadProbe = (Vec<(AssetId, MediaAsset)>, Vec<(AssetId, EditorError)>);

/// Probes the existing files of `assets` for a metadata reload (the original
/// `reloadMedia`'s `fileExists` guard; missing files are skipped).
pub(crate) fn probe_reload(project: &Project, assets: &[AssetId]) -> ReloadProbe {
    let existing: Vec<AssetId> = assets
        .iter()
        .copied()
        .filter(|id| {
            project
                .asset(*id)
                .is_some_and(|asset| Path::new(&asset.path).exists())
        })
        .collect();
    let mut fresh = Vec::new();
    let mut failed = Vec::new();
    for id in existing {
        let Some(asset) = project.asset(id) else {
            continue;
        };
        match probe_asset(Path::new(&asset.path)) {
            Ok(probed) => fresh.push((id, probed)),
            Err(error) => failed.push((id, error)),
        }
    }
    (fresh, failed)
}

/// Applies probed metadata to the project: refreshes `playablePath`,
/// `duration`, `width`, `height`, `fps` and `hasAudio` for every asset that
/// changed and fits clips of any asset that got shorter (original
/// `reloadMedia`). Returns whether anything changed.
pub(crate) fn apply_reload(project: &mut Project, fresh: &[(AssetId, MediaAsset)]) -> bool {
    let ids: Vec<AssetId> = fresh.iter().map(|(id, _)| *id).collect();
    let mut changed = false;
    for (id, probed) in fresh {
        let Some(index) = project.assets.iter().position(|item| item.id == *id) else {
            continue;
        };
        let asset = &mut project.assets[index];
        if asset.playable_path != probed.playable_path
            || asset.duration != probed.duration
            || asset.width != probed.width
            || asset.height != probed.height
            || asset.fps != probed.fps
            || asset.has_audio != probed.has_audio
        {
            asset.playable_path = probed.playable_path.clone();
            asset.duration = probed.duration;
            asset.width = probed.width;
            asset.height = probed.height;
            asset.fps = probed.fps;
            asset.has_audio = probed.has_audio;
            changed = true;
        }
    }
    if changed {
        project.fit_clips_to_media(&ids);
    }
    changed
}

/// Brings a project up to date with the disk, following the original
/// `syncFolders` step by step (`EditorModel.swift:1762–1795`):
///
/// 1. linked folders whose path is gone are looked for by bookmark, and
///    everything under them moves with them (`move_paths`);
/// 2. assets whose file is gone are looked for by bookmark (a renamed file's
///    default name follows it);
/// 3. the moved items are probed again at their new paths;
/// 4. missing items take a lone same-name file in another format beside
///    where they were (`adoptReplacements`), and their clips are fitted;
/// 5. unused items deleted from a linked folder that still exists are
///    removed from the library (used ones stay, shown offline);
/// 6. new media in linked folders is imported, skipping hidden files and
///    files already tried and found unreadable.
pub(crate) fn sync_project(project: &mut Project, unreadable: &mut HashSet<String>) -> SyncOutcome {
    let mut outcome = SyncOutcome::default();

    // 1. Linked folders that moved on their drive (by bookmark).
    let mut p = project.clone();
    let mut moved: Vec<AssetId> = Vec::new();
    for folder in p.folders.clone().unwrap_or_default() {
        if Folder::is_folder(&folder.path) {
            continue;
        }
        let Some(now) = resolve_bookmark(folder.bookmark.as_deref()) else {
            continue;
        };
        if !Folder::is_folder(&now) {
            continue;
        }
        moved.extend(
            p.assets
                .iter()
                .filter(|asset| Folder::contains(&folder.path, &asset.path))
                .map(|asset| asset.id),
        );
        p.move_paths(&folder.path, &now);
        outcome.folders_relocated += 1;
    }

    // 2. Assets that moved on their drive (by bookmark).
    for asset in &mut p.assets {
        if Path::new(&asset.path).exists() {
            continue;
        }
        let Some(now) = resolve_bookmark(asset.bookmark.as_deref()) else {
            continue;
        };
        if now == asset.path {
            continue;
        }
        // A renamed file's new name shows unless the item was given a name
        // of its own.
        let was_named = file_stem(&asset.path);
        if asset.name == was_named {
            asset.name = file_stem(&now);
        }
        asset.path = now;
        moved.push(asset.id);
        outcome.assets_relocated += 1;
    }
    if p.assets != project.assets
        || p.folders != project.folders
        || p.hidden_media != project.hidden_media
    {
        project.assets = p.assets;
        project.folders = p.folders;
        project.hidden_media = p.hidden_media;
    }

    // 3. Re-probe moved items at their new paths (original `reopenMedia`):
    //    metadata refreshed, the new bookmark, the saved relativePath kept.
    moved.sort();
    moved.dedup();
    for id in &moved {
        let Some(index) = project.assets.iter().position(|item| item.id == *id) else {
            continue;
        };
        let old = project.assets[index].clone();
        if !Path::new(&old.path).exists() {
            continue;
        }
        if let Ok(mut fresh) = probe_replacing(Path::new(&old.path), &old) {
            fresh.bookmark = make_bookmark(&fresh.path);
            fresh.relative_path = old.relative_path.clone();
            project.assets[index] = fresh;
            outcome.invalidate.push(*id);
        }
    }

    // 4. A missing item with exactly one same-name file in another format
    //    beside where it was takes that file, keeping its clips.
    let used: HashSet<String> = project
        .assets
        .iter()
        .map(|asset| standardized_path(&asset.path))
        .collect();
    let mut taken: HashSet<String> = HashSet::new();
    let missing: Vec<AssetId> = project
        .assets
        .iter()
        .filter(|asset| !Path::new(&asset.path).exists())
        .map(|asset| asset.id)
        .collect();
    let mut replaced: Vec<AssetId> = Vec::new();
    for old_id in missing {
        let Some(index) = project.assets.iter().position(|item| item.id == old_id) else {
            continue;
        };
        let old = project.assets[index].clone();
        let matches = replacement_matches(&old.path, &used, &taken);
        if matches.len() != 1 {
            continue;
        }
        let new_path = &matches[0];
        let Ok(mut fresh) = probe_replacing(Path::new(new_path), &old) else {
            continue;
        };
        taken.insert(new_path.clone());
        fresh.bookmark = make_bookmark(&fresh.path);
        fresh.relative_path = None;
        project.assets[index] = fresh;
        replaced.push(old_id);
        outcome.replaced += 1;
        outcome.invalidate.push(old_id);
    }
    if !replaced.is_empty() {
        project.fit_clips_to_media(&replaced);
    }

    // 5. Deleted from a linked folder that is still there, and not used on
    //    the timeline: gone from the library too. Used items stay, shown
    //    offline, so the edit doesn't lose a clip without a word.
    let used_clips: HashSet<AssetId> = project
        .clips
        .iter()
        .filter_map(|clip| clip.asset_id)
        .collect();
    let gone: Vec<AssetId> = project
        .assets
        .iter()
        .filter(|asset| {
            !used_clips.contains(&asset.id)
                && !Path::new(&asset.path).exists()
                && project
                    .linked_folder(&asset.path)
                    .is_some_and(|folder| Folder::is_folder(&folder.path))
        })
        .map(|asset| asset.id)
        .collect();
    if !gone.is_empty() {
        project.assets.retain(|asset| !gone.contains(&asset.id));
        outcome.removed += gone.len();
        outcome.invalidate.extend(gone);
    }

    // 6. Files added to linked folders on disk come in.
    let folders: Vec<Folder> = project.folders.clone().unwrap_or_default();
    let mut added_any = false;
    for folder in &folders {
        if !Folder::is_folder(&folder.path) {
            continue;
        }
        let have: HashSet<String> = project
            .assets
            .iter()
            .map(|asset| asset.path.clone())
            .collect();
        for file in Folder::media_files(&folder.path) {
            if have.contains(&file) || project.is_hidden(&file) || unreadable.contains(&file) {
                continue;
            }
            match probe_asset(Path::new(&file)) {
                Ok(mut asset) => {
                    asset.bookmark = make_bookmark(&asset.path);
                    let id = asset.id;
                    project.assets.push(asset);
                    outcome.new_assets.push(id);
                    outcome.added += 1;
                    added_any = true;
                }
                Err(error) => {
                    unreadable.insert(file.clone());
                    outcome.failed.push((PathBuf::from(file), error));
                }
            }
        }
    }
    if added_any {
        // The original imports the new files through `importFiles`, which
        // prunes linked folders left with nothing in them.
        project.prune_folders();
    }
    outcome
}

impl Editor {
    /// Imports files and folders into the media library (original
    /// `EditorModel.importFiles`, `EditorModel.swift:1611–1681`):
    ///
    /// - a folder (not a package) becomes a linked folder — everything left
    ///   out of it comes back, linked folders inside it become part of it,
    ///   and a folder already inside a linked one is not linked again — and
    ///   every media file in it and its subfolders is imported;
    /// - a file (or a package) is imported as it is, and any hidden entry
    ///   holding it is dropped.
    ///
    /// Each file is probed once (a file already in the library is not added
    /// twice). One undo step labelled `Import`; thumbnails are queued for
    /// what was added.
    pub fn import(&mut self, paths: &[PathBuf]) -> ImportOutcome {
        let known: HashSet<String> = self
            .project
            .assets
            .iter()
            .map(|asset| asset.path.clone())
            .collect();
        let mut scans: Vec<FolderScan> = Vec::new();
        let mut direct_files: Vec<PathBuf> = Vec::new();
        let mut to_probe: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut failed: Vec<(PathBuf, EditorError)> = Vec::new();
        for path in paths {
            let absolute = match std::path::absolute(path) {
                Ok(absolute) => standardized_path(&absolute.to_string_lossy()),
                Err(error) => {
                    failed.push((path.clone(), EditorError::Io(error)));
                    continue;
                }
            };
            if Folder::is_folder(&absolute) && !Folder::is_package(&absolute) {
                let files = Folder::media_files(&absolute);
                for file in &files {
                    if !known.contains(file) && seen.insert(file.clone()) {
                        to_probe.push(file.clone());
                    }
                }
                scans.push(FolderScan {
                    path: absolute,
                    files,
                });
            } else {
                if !known.contains(&absolute) && seen.insert(absolute.clone()) {
                    to_probe.push(absolute.clone());
                }
                direct_files.push(PathBuf::from(absolute));
            }
        }
        let mut assets = Vec::new();
        for file in to_probe {
            match probe_asset(Path::new(&file)) {
                Ok(asset) => assets.push(asset),
                Err(error) => failed.push((PathBuf::from(file), error)),
            }
        }
        self.import_scanned(scans, direct_files, assets, failed)
    }

    /// Imports one folder as a linked folder (see [`Editor::import`]).
    pub fn import_folder(&mut self, path: &Path) -> ImportOutcome {
        self.import(std::slice::from_ref(&path.to_path_buf()))
    }

    /// Applies an import whose folder scans and probes were done elsewhere
    /// (the shell's background worker): the probed `assets` and `failed`
    /// results are matched to the scanned folders and `direct_files` by
    /// path. One undo step labelled `Import`.
    pub fn import_scanned(
        &mut self,
        scans: Vec<FolderScan>,
        direct_files: Vec<PathBuf>,
        assets: Vec<MediaAsset>,
        failed: Vec<(PathBuf, EditorError)>,
    ) -> ImportOutcome {
        self.commit_live();
        let before = self.project.clone();
        let mut outcome = ImportOutcome::default();
        for scan in &scans {
            let bookmark = make_bookmark(&scan.path);
            let (folder, _nested) = self.project.link_folder(&scan.path, bookmark);
            if let Some(folder) = folder {
                outcome.folders.push(folder);
            }
        }
        for file in &direct_files {
            self.project.unhide_path(&file.to_string_lossy());
        }
        let mut probed: HashMap<String, MediaAsset> = assets
            .into_iter()
            .map(|asset| (asset.path.clone(), asset))
            .collect();
        let mut failed: HashMap<String, EditorError> = failed
            .into_iter()
            .map(|(path, error)| (standardized_path(&path.to_string_lossy()), error))
            .collect();
        let mut new_ids: Vec<AssetId> = Vec::new();
        // Files found in the scanned folders, in scan order.
        for scan in &scans {
            for file in &scan.files {
                if self.project.is_hidden(file) {
                    continue;
                }
                if let Some(asset) = probed.remove(file) {
                    add_imported(&mut self.project, asset, &mut outcome, &mut new_ids);
                } else if let Some(error) = failed.remove(file) {
                    self.unreadable.insert(file.clone());
                    outcome.failed.push((PathBuf::from(file), error));
                } else if let Some(existing) =
                    self.project.assets.iter().find(|item| item.path == *file)
                {
                    let id = existing.id;
                    if !outcome.added.contains(&id) {
                        outcome.added.push(id);
                    }
                }
            }
        }
        // Files (and package folders) handed in directly.
        for file in &direct_files {
            let text = standardized_path(&file.to_string_lossy());
            if let Some(asset) = probed.remove(&text) {
                add_imported(&mut self.project, asset, &mut outcome, &mut new_ids);
            } else if let Some(error) = failed.remove(&text) {
                self.unreadable.insert(text.clone());
                outcome.failed.push((file.clone(), error));
            } else if let Some(existing) = self.project.assets.iter().find(|item| item.path == text)
            {
                let id = existing.id;
                if !outcome.added.contains(&id) {
                    outcome.added.push(id);
                }
            }
        }
        // A linked folder with no media in it is let go again, as the
        // original prunes `importingFolders` after the files came in.
        self.project.prune_folders();
        let project_folders = self.project.folders.clone().unwrap_or_default();
        let (kept, empty): (Vec<Folder>, Vec<Folder>) =
            outcome.folders.drain(..).partition(|folder| {
                project_folders
                    .iter()
                    .any(|linked| linked.path == folder.path)
            });
        outcome.folders = kept;
        outcome
            .empty_folders
            .extend(empty.into_iter().map(|folder| folder.path));
        if self.changed_since(before, IMPORT_LABEL) {
            for asset in &outcome.added {
                self.request_thumbnail(*asset, THUMBNAIL_WIDTH);
            }
        }
        outcome
    }

    /// Brings the Media panel up to date with the disk (original
    /// `EditorModel.syncFolders`): linked folders and files renamed or moved
    /// on their drive are followed, missing items adopt a lone replacement,
    /// files deleted from existing linked folders leave the library (used
    /// ones stay offline), and files added to linked folders come in. One
    /// undo step labelled `Sync Folders` when anything changed.
    pub fn sync_folders(&mut self) -> SyncOutcome {
        self.commit_live();
        let before = self.project.clone();
        let mut outcome = sync_project(&mut self.project, &mut self.unreadable);
        let changed = self.changed_since(before, LABEL_SYNC_FOLDERS);
        if changed {
            for id in &outcome.new_assets {
                self.request_thumbnail(*id, THUMBNAIL_WIDTH);
            }
            for id in &outcome.invalidate {
                self.visuals.invalidate_asset(*id);
            }
        }
        outcome.changed = changed;
        outcome
    }

    /// Reload Folder from Disk (original `EditorModel.reloadFolder`):
    /// syncs the project with the disk, then probes every item under
    /// `folder` again as its file is now and fits clips of files that got
    /// shorter. One undo step labelled `Reload Folder` when anything
    /// changed.
    pub fn reload_folder(&mut self, folder: &str) -> Result<ReloadFolderOutcome, EditorError> {
        self.commit_live();
        let before = self.project.clone();
        let sync = sync_project(&mut self.project, &mut self.unreadable);
        let ids: Vec<AssetId> = MediaTree::new(&self.project)
            .assets_under(folder, &self.project.assets)
            .into_iter()
            .map(|asset| asset.id)
            .collect();
        let (fresh, failed) = probe_reload(&self.project, &ids);
        apply_reload(&mut self.project, &fresh);
        let changed = self.changed_since(before, LABEL_RELOAD_FOLDER);
        let reloaded = fresh.len();
        if changed {
            for id in &sync.new_assets {
                self.request_thumbnail(*id, THUMBNAIL_WIDTH);
            }
            for id in &sync.invalidate {
                self.visuals.invalidate_asset(*id);
            }
            if reloaded > 0 {
                for id in &ids {
                    self.visuals.invalidate_asset(*id);
                }
            }
        }
        Ok(ReloadFolderOutcome {
            sync,
            reload: ReloadOutcome { reloaded, failed },
        })
    }

    /// Points a linked folder and everything in it at where it is now
    /// (original `EditorModel.relinkFolder(from:to:)`, `EditorModel.swift:1893–1909`):
    /// the folder's and its items' paths move, the folder gets a fresh
    /// bookmark, its saved relative paths are restamped (or dropped when the
    /// project has no file yet), the items are probed again at the new
    /// place, and the project is synced with the disk (new files in the
    /// folder come in). One undo step labelled `Locate Folder`.
    pub fn locate_folder(&mut self, old: &str, new: &Path) -> Result<SyncOutcome, EditorError> {
        let absolute = std::path::absolute(new)?;
        let new = standardized_path(&absolute.to_string_lossy());
        if !Folder::is_folder(&new) {
            return Err(EditorError::Unsupported(format!(
                "{} is not a folder",
                absolute.display()
            )));
        }
        self.commit_live();
        let before = self.project.clone();
        // `movePaths` matches `old` + "/" exactly; a stored path with a
        // trailing slash (hand-edited project) is trimmed first.
        let old = if old.len() > 1 {
            old.trim_end_matches('/')
        } else {
            old
        };
        let ids: Vec<AssetId> = self
            .project
            .assets
            .iter()
            .filter(|asset| Folder::contains(old, &asset.path))
            .map(|asset| asset.id)
            .collect();
        self.project.move_paths(old, &new);
        if let Some(folders) = &mut self.project.folders
            && let Some(folder) = folders.iter_mut().find(|folder| folder.path == new)
        {
            folder.bookmark = make_bookmark(&new);
        }
        // The saved relativePath follows the move; without a project file
        // yet the stale value is dropped (a save stamps fresh ones anyway).
        let project_dir = self
            .project_path
            .as_ref()
            .and_then(|path| path.parent().map(|dir| dir.to_string_lossy().into_owned()));
        if let Some(folders) = &mut self.project.folders {
            for folder in folders
                .iter_mut()
                .filter(|f| Folder::contains(&new, &f.path))
            {
                folder.relative_path = project_dir
                    .as_deref()
                    .map(|dir| editroom_project::folders::relative_path_from(dir, &folder.path));
            }
        }
        for asset in &mut self.project.assets {
            if Folder::contains(&new, &asset.path) {
                asset.relative_path = project_dir
                    .as_deref()
                    .map(|dir| editroom_project::folders::relative_path_from(dir, &asset.path));
            }
        }
        // Re-probe the moved items at their new paths (original `reopenMedia`).
        let mut invalidate: Vec<AssetId> = Vec::new();
        for id in &ids {
            let Some(index) = self.project.assets.iter().position(|item| item.id == *id) else {
                continue;
            };
            let old_asset = self.project.assets[index].clone();
            if !Path::new(&old_asset.path).exists() {
                continue;
            }
            if let Ok(mut fresh) = probe_replacing(Path::new(&old_asset.path), &old_asset) {
                fresh.bookmark = make_bookmark(&fresh.path);
                fresh.relative_path = old_asset.relative_path.clone();
                self.project.assets[index] = fresh;
                invalidate.push(*id);
            }
        }
        // Follow new files and deletions in the folder.
        let mut outcome = sync_project(&mut self.project, &mut self.unreadable);
        let changed = self.changed_since(before, LABEL_LOCATE_FOLDER);
        outcome.invalidate.extend(invalidate);
        if changed {
            for id in &outcome.new_assets {
                self.request_thumbnail(*id, THUMBNAIL_WIDTH);
            }
            outcome.invalidate.sort();
            outcome.invalidate.dedup();
            for id in &outcome.invalidate {
                self.visuals.invalidate_asset(*id);
            }
        }
        outcome.changed = changed;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_matches_one_same_stem_file_in_another_format() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-editor-tests"));
        let dir = base.join(format!(
            "replace-matches-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let old = dir.join("Beach.MP4");
        std::fs::write(dir.join("beach.mov"), b"x").expect("mov");
        std::fs::write(dir.join("beach.mkv"), b"x").expect("mkv");
        std::fs::write(dir.join("beach.txt"), b"x").expect("txt");
        std::fs::write(dir.join("beach.mp4"), b"x").expect("same ext");
        std::fs::write(dir.join("Beach.mp4"), b"x").expect("same ext, case");
        std::fs::create_dir_all(dir.join("beach.png")).expect("dir named like media");
        let old_text = old.to_string_lossy().into_owned();
        let used = HashSet::new();
        let taken = HashSet::new();
        let mut found = replacement_matches(&old_text, &used, &taken);
        found.sort();
        assert_eq!(
            found,
            [
                standardized_path(&dir.join("beach.mkv").to_string_lossy()),
                standardized_path(&dir.join("beach.mov").to_string_lossy()),
                standardized_path(&dir.join("beach.png").to_string_lossy()),
            ],
            "same stem (any case), other extension, media only"
        );
        // A file already used by the library is not a candidate.
        let mut used = HashSet::new();
        used.insert(standardized_path(&dir.join("beach.mov").to_string_lossy()));
        let mut found = replacement_matches(&old_text, &used, &taken);
        found.sort();
        assert_eq!(
            found,
            [
                standardized_path(&dir.join("beach.mkv").to_string_lossy()),
                standardized_path(&dir.join("beach.png").to_string_lossy()),
            ]
        );
        // Nor is one already taken.
        let mut taken = HashSet::new();
        taken.insert(standardized_path(&dir.join("beach.mkv").to_string_lossy()));
        let found = replacement_matches(&old_text, &used, &taken);
        assert_eq!(
            found,
            [standardized_path(&dir.join("beach.png").to_string_lossy())]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
