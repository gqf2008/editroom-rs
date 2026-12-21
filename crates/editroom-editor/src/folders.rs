//! Media folders on disk: importing folders, reloading them, locating a
//! moved folder, and bringing the project up to date with the disk
//! (`EditorModel.syncFolders`, `EditorModel.swift:1762–1795`, and friends).
//!
//! The folder scan itself lives in `editroom_project::folders` (pure file
//! system work); the platform bookmark calls live in `editroom_media::bookmark`
//! (macOS NSURL bookmarks, `None` on other platforms); this module puts them
//! together with the editor's undo steps and media probing, following the
//! original's order and rules.
//!
//! Disk work is split into a plan and an apply step: [`FolderJobContext`]
//! captures what a folder job reads from the document, [`FolderJobContext::plan`]
//! scans the disk, resolves bookmarks and probes files (safe on a worker
//! thread), and [`Editor::apply_folder_plan`] applies the plan to the live
//! document on the UI thread as one undo step.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

/// What an import's paths resolve to, before anything is applied to the
/// document: the folders to link (with their scanned files), the files (and
/// package folders) handed in directly, the probed new files and the probe
/// failures.
#[derive(Debug, Default)]
pub struct ImportScanPlan {
    /// Linked folders to create, with every media file in each.
    pub folders: Vec<FolderScan>,
    /// Files (and package folders) handed in directly.
    pub direct_files: Vec<PathBuf>,
    /// Probed library items for files not already in the library.
    pub assets: Vec<MediaAsset>,
    /// Files that could not be read, each with why.
    pub failed: Vec<(PathBuf, EditorError)>,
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
    /// Assets whose files changed (moved, replaced, removed, reloaded): their
    /// cached posters, filmstrips and waveforms are dropped.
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

/// One folder operation the shell can compute on a worker thread and apply
/// on the UI thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderJob {
    /// `Editor::sync_folders`.
    Sync,
    /// `Editor::reload_folder`.
    Reload { folder: String },
    /// `Editor::locate_folder`.
    Locate { old: String, new: PathBuf },
}

/// What applying a [`FolderPlan`] did.
#[derive(Debug)]
pub enum FolderApplied {
    /// A sync or a locate (both report the sync's summary).
    Sync(SyncOutcome),
    /// Reload Folder from Disk (sync + metadata reload).
    Reload(ReloadFolderOutcome),
}

/// A snapshot of what a folder job reads from the document, for running the
/// disk scan, bookmark resolution and probes off the UI thread (see
/// [`FolderJobContext::plan`]).
#[derive(Clone, Debug)]
pub struct FolderJobContext {
    project: Project,
    unreadable: HashSet<String>,
}

impl FolderJobContext {
    /// Computes the plan for `job` — directory scans, bookmark resolution and
    /// media probes — without touching the editor or the live document.
    pub fn plan(&self, job: &FolderJob) -> Result<FolderPlan, EditorError> {
        match job {
            FolderJob::Sync => {
                let (sync, _) = plan_sync(&self.project, &self.unreadable);
                Ok(FolderPlan {
                    kind: PlanKind::Sync(sync),
                })
            }
            FolderJob::Reload { folder } => {
                let plan = plan_reload(&self.project, &self.unreadable, folder);
                Ok(FolderPlan {
                    kind: PlanKind::Reload(plan),
                })
            }
            FolderJob::Locate { old, new } => {
                let plan = plan_locate(&self.project, old, new, &self.unreadable)?;
                Ok(FolderPlan {
                    kind: PlanKind::Locate(plan),
                })
            }
        }
    }
}

/// A folder change computed off the UI thread (see
/// [`FolderJobContext::plan`]), applied by [`Editor::apply_folder_plan`].
#[derive(Debug)]
pub struct FolderPlan {
    kind: PlanKind,
}

#[derive(Debug)]
enum PlanKind {
    Sync(SyncPlan),
    Reload(ReloadPlan),
    Locate(LocatePlan),
}

/// The size and modification time of a file, for noticing that a library
/// item's file changed on disk (the original `MediaStore.FileStamp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

/// The file stamp of `path`, or `None` when it is not a readable file.
pub(crate) fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(FileStamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

#[derive(Debug, Default)]
struct SyncPlan {
    /// Folder prefixes found again by bookmark: old -> new.
    folder_moves: Vec<(String, String)>,
    /// Assets whose file was found again by bookmark.
    asset_moves: Vec<AssetMove>,
    /// Fresh metadata for moved assets, probed at the new path.
    probed_moves: Vec<MovedAsset>,
    /// Missing assets that adopt a lone same-name file in another format.
    replacements: Vec<ReplacementPlan>,
    /// Unused assets deleted from an existing linked folder.
    gone: Vec<GonePlan>,
    /// New files in linked folders, probed and ready to add.
    added: Vec<MediaAsset>,
    /// Files in linked folders that failed to probe.
    failed: Vec<(PathBuf, EditorError)>,
    /// Failed paths recorded as unreadable for the session.
    unreadable_added: Vec<String>,
    /// Whether the original's import step (which prunes empty linked
    /// folders) runs: it did when any new file was found.
    prune: bool,
}

#[derive(Debug)]
struct AssetMove {
    id: AssetId,
    old_path: String,
    new_path: String,
    old_name: String,
    new_name: String,
}

#[derive(Debug)]
struct MovedAsset {
    id: AssetId,
    expected_path: String,
    fresh: MediaAsset,
}

#[derive(Debug)]
struct ReplacementPlan {
    id: AssetId,
    expected_path: String,
    fresh: MediaAsset,
}

#[derive(Debug)]
struct GonePlan {
    id: AssetId,
    path: String,
}

#[derive(Debug)]
struct ReloadPlan {
    sync: SyncPlan,
    fresh: Vec<(AssetId, MediaAsset)>,
    failed: Vec<(AssetId, EditorError)>,
}

#[derive(Debug)]
struct LocatePlan {
    /// The linked folder's path as stored when the plan was made.
    old_stored: String,
    /// The same path without a trailing slash (for `move_paths` and
    /// `Folder::contains`).
    old_clean: String,
    /// The folder's new, lexically standardized absolute path.
    new: String,
    /// Fresh metadata for the items that moved with it, probed at their new
    /// paths.
    probed: Vec<ProbedLocate>,
    /// The sync that follows the relocation.
    sync: SyncPlan,
}

#[derive(Debug)]
struct ProbedLocate {
    id: AssetId,
    expected_path: String,
    fresh: MediaAsset,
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
/// `reloadMedia`). Returns the assets whose probe was applied (an item whose
/// path changed since the probe is skipped).
pub(crate) fn apply_reload(project: &mut Project, fresh: &[(AssetId, MediaAsset)]) -> Vec<AssetId> {
    let mut applied = Vec::new();
    let mut changed = false;
    for (id, probed) in fresh {
        let Some(index) = project.assets.iter().position(|item| item.id == *id) else {
            continue;
        };
        let asset = &mut project.assets[index];
        if standardized_path(&asset.path) != standardized_path(&probed.path) {
            continue;
        }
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
        applied.push(*id);
    }
    if changed {
        project.fit_clips_to_media(&applied);
    }
    applied
}

/// Scans `paths` for an import: folders are scanned with the project's folder
/// rules (`Folder::media_files`; hidden files and package descendants
/// skipped), files already in `known` are not probed again, and every other
/// file is probed once. Shared by [`Editor::import`] and the shell's
/// background import worker.
pub fn scan_import_paths(paths: &[PathBuf], known: &HashSet<String>) -> ImportScanPlan {
    let mut plan = ImportScanPlan::default();
    let mut to_probe: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for path in paths {
        let absolute = match std::path::absolute(path) {
            Ok(absolute) => standardized_path(&absolute.to_string_lossy()),
            Err(error) => {
                plan.failed.push((path.clone(), EditorError::Io(error)));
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
            plan.folders.push(FolderScan {
                path: absolute,
                files,
            });
        } else {
            if !known.contains(&absolute) && seen.insert(absolute.clone()) {
                to_probe.push(absolute.clone());
            }
            plan.direct_files.push(PathBuf::from(absolute));
        }
    }
    for file in to_probe {
        match probe_asset(Path::new(&file)) {
            Ok(asset) => plan.assets.push(asset),
            Err(error) => plan.failed.push((PathBuf::from(file), error)),
        }
    }
    plan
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

/// Plans one sync with the disk, following the original `syncFolders` step
/// by step (`EditorModel.swift:1762–1795`), and returns the plan together
/// with a simulated document after it:
///
/// 1. linked folders whose path is gone are looked for by bookmark;
/// 2. assets whose file is gone are looked for by bookmark (a renamed file's
///    default name follows it);
/// 3. the moved items are probed again at their new paths;
/// 4. missing items take a lone same-name file in another format beside
///    where they were (`adoptReplacements`);
/// 5. unused items deleted from a linked folder that still exists are
///    removed from the library (used ones stay, shown offline);
/// 6. new media in linked folders is imported, skipping hidden files and
///    files already tried and found unreadable.
fn plan_sync(project: &Project, unreadable: &HashSet<String>) -> (SyncPlan, Project) {
    let mut plan = SyncPlan::default();
    let mut p = project.clone();
    let mut moved: Vec<AssetId> = Vec::new();

    // 1. Linked folders that moved on their drive (by bookmark).
    for folder in project.folders.clone().unwrap_or_default() {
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
        plan.folder_moves.push((folder.path.clone(), now));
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
        let old_path = asset.path.clone();
        let old_name = asset.name.clone();
        // A renamed file's new name shows unless the item was given a name
        // of its own.
        let was_named = file_stem(&asset.path);
        if asset.name == was_named {
            asset.name = file_stem(&now);
        }
        asset.path = now.clone();
        moved.push(asset.id);
        plan.asset_moves.push(AssetMove {
            id: asset.id,
            old_path,
            new_path: now,
            old_name,
            new_name: asset.name.clone(),
        });
    }

    // 3. Re-probe moved items at their new paths (original `reopenMedia`):
    //    metadata refreshed, the new bookmark, the saved relativePath kept.
    moved.sort();
    moved.dedup();
    for id in &moved {
        let Some(index) = p.assets.iter().position(|item| item.id == *id) else {
            continue;
        };
        let old = p.assets[index].clone();
        if !Path::new(&old.path).exists() {
            continue;
        }
        if let Ok(mut fresh) = probe_replacing(Path::new(&old.path), &old) {
            fresh.bookmark = make_bookmark(&fresh.path);
            fresh.relative_path = old.relative_path.clone();
            let expected_path = old.path.clone();
            p.assets[index] = fresh.clone();
            plan.probed_moves.push(MovedAsset {
                id: *id,
                expected_path,
                fresh,
            });
        }
    }

    // 4. A missing item with exactly one same-name file in another format
    //    beside where it was takes that file, keeping its clips.
    let used: HashSet<String> = p
        .assets
        .iter()
        .map(|asset| standardized_path(&asset.path))
        .collect();
    let mut taken: HashSet<String> = HashSet::new();
    let missing: Vec<AssetId> = p
        .assets
        .iter()
        .filter(|asset| !Path::new(&asset.path).exists())
        .map(|asset| asset.id)
        .collect();
    for old_id in missing {
        let Some(index) = p.assets.iter().position(|item| item.id == old_id) else {
            continue;
        };
        let old = p.assets[index].clone();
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
        let expected_path = old.path.clone();
        p.assets[index] = fresh.clone();
        plan.replacements.push(ReplacementPlan {
            id: old_id,
            expected_path,
            fresh,
        });
    }

    // 5. Deleted from a linked folder that is still there, and not used on
    //    the timeline: gone from the library too. Used items stay, shown
    //    offline, so the edit doesn't lose a clip without a word.
    let used_clips: HashSet<AssetId> = p.clips.iter().filter_map(|clip| clip.asset_id).collect();
    let gone: Vec<AssetId> = p
        .assets
        .iter()
        .filter(|asset| {
            !used_clips.contains(&asset.id)
                && !Path::new(&asset.path).exists()
                && p.linked_folder(&asset.path)
                    .is_some_and(|folder| Folder::is_folder(&folder.path))
        })
        .map(|asset| asset.id)
        .collect();
    for id in &gone {
        if let Some(asset) = p.assets.iter().find(|asset| asset.id == *id) {
            plan.gone.push(GonePlan {
                id: *id,
                path: asset.path.clone(),
            });
        }
    }
    p.assets.retain(|asset| !gone.contains(&asset.id));

    // 6. Files added to linked folders on disk come in.
    let folders: Vec<Folder> = p.folders.clone().unwrap_or_default();
    let mut found_any = false;
    for folder in &folders {
        if !Folder::is_folder(&folder.path) {
            continue;
        }
        let have: HashSet<String> = p.assets.iter().map(|asset| asset.path.clone()).collect();
        for file in Folder::media_files(&folder.path) {
            if have.contains(&file)
                || p.is_hidden(&file)
                || unreadable.contains(&file)
                || plan.unreadable_added.contains(&file)
            {
                continue;
            }
            found_any = true;
            match probe_asset(Path::new(&file)) {
                Ok(mut asset) => {
                    asset.bookmark = make_bookmark(&asset.path);
                    p.assets.push(asset.clone());
                    plan.added.push(asset);
                }
                Err(error) => {
                    plan.unreadable_added.push(file.clone());
                    plan.failed.push((PathBuf::from(file), error));
                }
            }
        }
    }
    plan.prune = found_any;
    if plan.prune {
        // The original imports the new files through `importFiles`, which
        // prunes linked folders left with nothing in them.
        p.prune_folders();
    }
    (plan, p)
}

/// Applies a sync plan to the live document. Each part is re-checked
/// against the document as it is now (the worker may have taken a while):
/// moves apply only to items still at the planned paths, removals skip items
/// that got used by a clip meanwhile, additions skip paths already present
/// or now hidden.
fn apply_sync_plan(
    project: &mut Project,
    plan: SyncPlan,
    unreadable: &mut HashSet<String>,
) -> SyncOutcome {
    let SyncPlan {
        folder_moves,
        asset_moves,
        probed_moves,
        replacements,
        gone,
        added,
        failed,
        unreadable_added,
        prune,
    } = plan;
    let mut outcome = SyncOutcome {
        failed,
        ..Default::default()
    };
    for (old, new) in folder_moves {
        // The folder must still be linked in the live document and still be
        // missing on disk (the user may have removed it from the project, or
        // restored a directory at the old path, while the worker scanned).
        let still_linked = project
            .folders
            .as_ref()
            .is_some_and(|folders| folders.iter().any(|folder| folder.path == old));
        if !still_linked || Folder::is_folder(&old) {
            continue;
        }
        project.move_paths(&old, &new);
        outcome.folders_relocated += 1;
    }
    for moved in asset_moves {
        let Some(asset) = project.assets.iter_mut().find(|a| a.id == moved.id) else {
            continue;
        };
        if asset.path != moved.old_path && asset.path != moved.new_path {
            continue;
        }
        asset.path = moved.new_path;
        if asset.name == moved.old_name {
            asset.name = moved.new_name;
        }
        outcome.assets_relocated += 1;
    }
    for probed in probed_moves {
        let Some(asset) = project.assets.iter_mut().find(|a| a.id == probed.id) else {
            continue;
        };
        if asset.path != probed.expected_path {
            continue;
        }
        asset.playable_path = probed.fresh.playable_path;
        asset.kind = probed.fresh.kind;
        asset.duration = probed.fresh.duration;
        asset.width = probed.fresh.width;
        asset.height = probed.fresh.height;
        asset.fps = probed.fresh.fps;
        asset.has_audio = probed.fresh.has_audio;
        asset.bookmark = probed.fresh.bookmark;
        outcome.invalidate.push(probed.id);
    }
    let mut replaced_ids = Vec::new();
    for replacement in replacements {
        let Some(asset) = project.assets.iter_mut().find(|a| a.id == replacement.id) else {
            continue;
        };
        if asset.path != replacement.expected_path || Path::new(&asset.path).exists() {
            continue;
        }
        let mut fresh = replacement.fresh;
        fresh.id = asset.id;
        fresh.name = asset.name.clone();
        fresh.relative_path = None;
        fresh.other = asset.other.clone();
        *asset = fresh;
        replaced_ids.push(replacement.id);
        outcome.replaced += 1;
        outcome.invalidate.push(replacement.id);
    }
    if !replaced_ids.is_empty() {
        project.fit_clips_to_media(&replaced_ids);
    }
    let used_clips: HashSet<AssetId> = project.clips.iter().filter_map(|c| c.asset_id).collect();
    for gone in gone {
        if used_clips.contains(&gone.id) {
            continue;
        }
        let Some(index) = project
            .assets
            .iter()
            .position(|asset| asset.id == gone.id && asset.path == gone.path)
        else {
            continue;
        };
        if Path::new(&gone.path).exists() {
            continue;
        }
        project.assets.remove(index);
        outcome.removed += 1;
        outcome.invalidate.push(gone.id);
    }
    for asset in added {
        if project.assets.iter().any(|a| a.path == asset.path) {
            continue;
        }
        // The folder the file was found in must still be linked: if the user
        // deleted the folder (or undid its import) while the worker scanned,
        // its files must not come back as loose items.
        if project.linked_folder(&asset.path).is_none() {
            continue;
        }
        if project.is_hidden(&asset.path) {
            continue;
        }
        let id = asset.id;
        project.assets.push(asset);
        outcome.new_assets.push(id);
        outcome.added += 1;
    }
    if prune {
        project.prune_folders();
    }
    unreadable.extend(unreadable_added);
    outcome
}

/// Plans Reload Folder from Disk: the sync, then a metadata probe of every
/// item under `folder` as the document looks after the sync.
fn plan_reload(project: &Project, unreadable: &HashSet<String>, folder: &str) -> ReloadPlan {
    let (sync, after_sync) = plan_sync(project, unreadable);
    let ids: Vec<AssetId> = MediaTree::new(&after_sync)
        .assets_under(folder, &after_sync.assets)
        .into_iter()
        .map(|asset| asset.id)
        .collect();
    let (fresh, failed) = probe_reload(&after_sync, &ids);
    ReloadPlan {
        sync,
        fresh,
        failed,
    }
}

/// Applies a reload plan: the sync first, then the probed metadata (with
/// clips fitted to shorter files).
fn apply_reload_plan(
    project: &mut Project,
    plan: ReloadPlan,
    unreadable: &mut HashSet<String>,
) -> ReloadFolderOutcome {
    let mut sync = apply_sync_plan(project, plan.sync, unreadable);
    let applied = apply_reload(project, &plan.fresh);
    let reloaded = applied.len();
    sync.invalidate.extend(applied);
    ReloadFolderOutcome {
        sync,
        reload: ReloadOutcome {
            reloaded,
            failed: plan.failed,
        },
    }
}

/// Checks that locating `old_stored` at `new` is still allowed on `project`:
/// `old_stored` is a linked folder that is missing, `new` is not inside it,
/// is not another linked folder and holds no other asset in the project.
fn validate_locate(
    project: &Project,
    old_stored: &str,
    old_clean: &str,
    new: &str,
) -> Result<(), EditorError> {
    let Some(folder) = project
        .folders
        .as_ref()
        .and_then(|folders| folders.iter().find(|folder| folder.path == old_stored))
    else {
        return Err(EditorError::Unsupported(format!(
            "{old_stored} is not a linked folder"
        )));
    };
    if Folder::is_folder(&folder.path) {
        return Err(EditorError::Unsupported(format!(
            "{} is not a missing folder",
            folder.path
        )));
    }
    if Folder::contains(old_clean, new) {
        return Err(EditorError::Unsupported(format!(
            "cannot locate {old_clean} inside itself ({new})"
        )));
    }
    if let Some(folders) = &project.folders
        && folders
            .iter()
            .any(|other| other.path != folder.path && other.path.trim_end_matches('/') == new)
    {
        return Err(EditorError::Unsupported(format!(
            "{new} is already a linked folder"
        )));
    }
    if let Some(asset) = project.assets.iter().find(|asset| {
        !Folder::contains(old_clean, &asset.path) && Folder::contains(new, &asset.path)
    }) {
        return Err(EditorError::Unsupported(format!(
            "{new} already holds media in the project ({})",
            asset.path
        )));
    }
    Ok(())
}

/// Plans locating a linked folder (original `relinkFolder`): validates the
/// move, simulates the relocation and probes the moved items, then plans the
/// sync that follows at the new place.
fn plan_locate(
    project: &Project,
    old: &str,
    new: &Path,
    unreadable: &HashSet<String>,
) -> Result<LocatePlan, EditorError> {
    let absolute = std::path::absolute(new)?;
    let new = standardized_path(&absolute.to_string_lossy());
    if !Folder::is_folder(&new) {
        return Err(EditorError::Unsupported(format!("{new} is not a folder")));
    }
    let old_norm = old.trim_end_matches('/');
    let old_clean = if old_norm.is_empty() { old } else { old_norm };
    if Folder::contains(old_clean, &new) {
        return Err(EditorError::Unsupported(format!(
            "cannot locate {old_clean} inside itself ({new})"
        )));
    }
    let folder = project
        .folders
        .as_ref()
        .and_then(|folders| {
            folders
                .iter()
                .find(|folder| folder.path == old || folder.path.trim_end_matches('/') == old_clean)
        })
        .cloned()
        .ok_or_else(|| EditorError::Unsupported(format!("{old} is not a linked folder")))?;
    if Folder::is_folder(&folder.path) {
        return Err(EditorError::Unsupported(format!(
            "{} is not a missing folder",
            folder.path
        )));
    }
    validate_locate(project, &folder.path, old_clean, &new)?;

    let mut p = project.clone();
    let moved_ids: Vec<AssetId> = p
        .assets
        .iter()
        .filter(|asset| Folder::contains(old_clean, &asset.path))
        .map(|asset| asset.id)
        .collect();
    p.move_paths(old_clean, &new);
    if let Some(folders) = &mut p.folders
        && let Some(found) = folders.iter_mut().find(|found| {
            found.path == folder.path
                || found.path.trim_end_matches('/') == old_clean
                || found.path.trim_end_matches('/') == new
        })
    {
        found.path = new.clone();
        found.bookmark = make_bookmark(&new);
    }
    let mut probed = Vec::new();
    for id in &moved_ids {
        let Some(index) = p.assets.iter().position(|asset| asset.id == *id) else {
            continue;
        };
        let old_asset = p.assets[index].clone();
        if !Path::new(&old_asset.path).exists() {
            continue;
        }
        if let Ok(mut fresh) = probe_replacing(Path::new(&old_asset.path), &old_asset) {
            fresh.bookmark = make_bookmark(&fresh.path);
            fresh.relative_path = old_asset.relative_path.clone();
            let expected_path = old_asset.path.clone();
            p.assets[index] = fresh.clone();
            probed.push(ProbedLocate {
                id: *id,
                expected_path,
                fresh,
            });
        }
    }
    let (sync, _) = plan_sync(&p, unreadable);
    Ok(LocatePlan {
        old_stored: folder.path,
        old_clean: old_clean.to_string(),
        new,
        probed,
        sync,
    })
}

/// Applies a locate plan to the live document: re-validates it, moves the
/// folder and its items, refreshes the bookmark and relative paths, applies
/// the probed metadata and the sync planned at the new place.
fn apply_locate_plan(
    project: &mut Project,
    project_dir: Option<&str>,
    plan: LocatePlan,
    unreadable: &mut HashSet<String>,
) -> Result<SyncOutcome, EditorError> {
    let LocatePlan {
        old_stored,
        old_clean,
        new,
        probed,
        sync,
    } = plan;
    if !Folder::is_folder(&new) {
        return Err(EditorError::Unsupported(format!("{new} is not a folder")));
    }
    validate_locate(project, &old_stored, &old_clean, &new)?;
    project.move_paths(&old_clean, &new);
    if let Some(folders) = &mut project.folders
        && let Some(found) = folders.iter_mut().find(|found| {
            found.path == old_stored
                || found.path.trim_end_matches('/') == old_clean
                || found.path.trim_end_matches('/') == new
        })
    {
        found.path = new.clone();
        found.bookmark = make_bookmark(&new);
    }
    // The saved relativePath follows the move; without a project file yet
    // the stale value is dropped (a save stamps fresh ones anyway).
    if let Some(folders) = &mut project.folders {
        for folder in folders
            .iter_mut()
            .filter(|folder| Folder::contains(&new, &folder.path))
        {
            folder.relative_path = project_dir
                .map(|dir| editroom_project::folders::relative_path_from(dir, &folder.path));
        }
    }
    for asset in &mut project.assets {
        if Folder::contains(&new, &asset.path) {
            asset.relative_path = project_dir
                .map(|dir| editroom_project::folders::relative_path_from(dir, &asset.path));
        }
    }
    let mut invalidate = Vec::new();
    for moved in probed {
        let Some(asset) = project.assets.iter_mut().find(|a| a.id == moved.id) else {
            continue;
        };
        if asset.path != moved.expected_path {
            continue;
        }
        asset.playable_path = moved.fresh.playable_path;
        asset.kind = moved.fresh.kind;
        asset.duration = moved.fresh.duration;
        asset.width = moved.fresh.width;
        asset.height = moved.fresh.height;
        asset.fps = moved.fresh.fps;
        asset.has_audio = moved.fresh.has_audio;
        asset.bookmark = moved.fresh.bookmark;
        invalidate.push(moved.id);
    }
    let mut outcome = apply_sync_plan(project, sync, unreadable);
    outcome.invalidate.extend(invalidate);
    Ok(outcome)
}

impl Editor {
    /// A snapshot of what a folder job reads from the document, for running
    /// [`FolderJobContext::plan`] on a worker thread.
    pub fn folder_job_context(&self) -> FolderJobContext {
        FolderJobContext {
            project: self.project.clone(),
            unreadable: self.unreadable.clone(),
        }
    }

    /// Remember the size and modification time of the files of `ids` (or
    /// forget items that are gone), so a later import notice a file that
    /// changed on disk.
    pub(crate) fn refresh_stamps(&mut self, ids: &[AssetId]) {
        for id in ids {
            let stamp = self
                .project
                .asset(*id)
                .and_then(|asset| file_stamp(Path::new(&asset.path)));
            match stamp {
                Some(stamp) => {
                    self.stamps.insert(*id, stamp);
                }
                None => {
                    self.stamps.remove(id);
                }
            }
        }
    }

    /// Applies a folder plan computed by [`FolderJobContext::plan`] to the
    /// live document as one undo step (labelled per job), queues thumbnails
    /// for added items and drops the caches of changed ones. A locate plan
    /// is re-validated against the document first; when that fails nothing
    /// changes.
    ///
    /// The plan is applied to a staged copy first: one that leaves the
    /// document as it is (a background Sync that found nothing, a Reload
    /// with no change, or a locate plan that no longer validates) does not
    /// touch the undo history, the revision or an open live edit. The
    /// original commits the live edit only inside its "the synced project
    /// differs" branch (`EditorModel.swift:1781–1782`), so an empty sync
    /// landing in the middle of caption typing or a slider drag never
    /// splits that live session into two undo steps (issue 43). A plan that
    /// does change the document settles the open live edit as its own
    /// earlier step (the original `mutate`'s `commitLive`) and records the
    /// change as the next one.
    pub fn apply_folder_plan(&mut self, plan: FolderPlan) -> Result<FolderApplied, EditorError> {
        let before = self.project.clone();
        let mut staged = self.project.clone();
        let mut unreadable = self.unreadable.clone();
        let project_dir = self
            .project_path
            .as_ref()
            .and_then(|path| path.parent().map(|dir| dir.to_string_lossy().into_owned()));
        let (label, mut applied) = match plan.kind {
            PlanKind::Sync(sync) => (
                LABEL_SYNC_FOLDERS,
                FolderApplied::Sync(apply_sync_plan(&mut staged, sync, &mut unreadable)),
            ),
            PlanKind::Reload(reload) => (
                LABEL_RELOAD_FOLDER,
                FolderApplied::Reload(apply_reload_plan(&mut staged, reload, &mut unreadable)),
            ),
            PlanKind::Locate(locate) => (
                LABEL_LOCATE_FOLDER,
                FolderApplied::Sync(apply_locate_plan(
                    &mut staged,
                    project_dir.as_deref(),
                    locate,
                    &mut unreadable,
                )?),
            ),
        };
        if staged == before {
            // Nothing in the document changed: keep the paths the failed
            // probes recorded (they are not part of the document) and leave
            // the project, the undo history and any open live edit alone.
            self.unreadable = unreadable;
            return Ok(applied);
        }
        self.commit_live();
        self.project = staged;
        self.unreadable = unreadable;
        let sync = match &mut applied {
            FolderApplied::Sync(outcome) => outcome,
            FolderApplied::Reload(outcome) => &mut outcome.sync,
        };
        sync.changed = self.changed_since(before, label);
        for id in &sync.new_assets {
            self.request_thumbnail(*id, THUMBNAIL_WIDTH);
        }
        for id in &sync.invalidate {
            self.visuals.invalidate_asset(*id);
        }
        let mut touched = sync.new_assets.clone();
        touched.extend(sync.invalidate.iter().copied());
        self.refresh_stamps(&touched);
        Ok(applied)
    }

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
    /// twice; an existing item whose file changed on disk is probed again,
    /// as the original `reopenReturned` does). One undo step labelled
    /// `Import`; thumbnails are queued for what was added.
    pub fn import(&mut self, paths: &[PathBuf]) -> ImportOutcome {
        let known: HashSet<String> = self
            .project
            .assets
            .iter()
            .map(|asset| asset.path.clone())
            .collect();
        let plan = scan_import_paths(paths, &known);
        self.import_scanned(plan.folders, plan.direct_files, plan.assets, plan.failed)
    }

    /// Imports one folder as a linked folder (see [`Editor::import`]).
    pub fn import_folder(&mut self, path: &Path) -> ImportOutcome {
        self.import(std::slice::from_ref(&path.to_path_buf()))
    }

    /// Applies an import whose folder scans and probes were done elsewhere
    /// (the shell's background worker): the probed `assets` and `failed`
    /// results are matched to the scanned folders and `direct_files` by
    /// path. One undo step labelled `Import`.
    ///
    /// Items already in the library are returned as they are (`added`), and
    /// one whose file changed on disk since it was last probed is probed
    /// again and refreshed (original `importFiles` → `reopenReturned`), in
    /// the same undo step.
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
        // New items remember their file's stamp.
        let mut touched = new_ids.clone();
        // Returned items (already in the library): one whose file changed on
        // disk is probed again (original `reopenReturned`).
        let returned: Vec<AssetId> = outcome
            .added
            .iter()
            .copied()
            .filter(|id| !new_ids.contains(id))
            .collect();
        for id in returned {
            let Some(asset) = self.project.asset(id) else {
                continue;
            };
            let Some(stamp) = file_stamp(Path::new(&asset.path)) else {
                continue;
            };
            if self.stamps.get(&id) == Some(&stamp) {
                continue;
            }
            let (fresh, _failed) = probe_reload(&self.project, &[id]);
            if fresh.is_empty() {
                continue;
            }
            let applied = apply_reload(&mut self.project, &fresh);
            for applied_id in applied {
                self.stamps.insert(applied_id, stamp);
                touched.push(applied_id);
            }
        }
        // A linked folder with no media in it is let go again, as the
        // original prunes `importingFolders` after the files came in. A
        // subfolder merged into another linked folder (parent and child
        // imported together) is not reported as empty.
        self.project.prune_folders();
        let project_folders = self.project.folders.clone().unwrap_or_default();
        let (kept, empty): (Vec<Folder>, Vec<Folder>) =
            outcome.folders.drain(..).partition(|folder| {
                project_folders
                    .iter()
                    .any(|linked| linked.path == folder.path)
                    || self.project.linked_folder(&folder.path).is_some()
            });
        outcome.folders = kept;
        outcome
            .empty_folders
            .extend(empty.into_iter().map(|folder| folder.path));
        self.refresh_stamps(&touched);
        let changed = self.changed_since(before, IMPORT_LABEL);
        for id in &touched {
            if !new_ids.contains(id) {
                self.visuals.invalidate_asset(*id);
            }
        }
        if changed {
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
        let context = self.folder_job_context();
        match context
            .plan(&FolderJob::Sync)
            .and_then(|plan| self.apply_folder_plan(plan))
        {
            Ok(FolderApplied::Sync(outcome)) => outcome,
            _ => SyncOutcome::default(),
        }
    }

    /// Reload Folder from Disk (original `EditorModel.reloadFolder`):
    /// syncs the project with the disk, then probes every item under
    /// `folder` again as its file is now and fits clips of files that got
    /// shorter. One undo step labelled `Reload Folder` when anything
    /// changed.
    pub fn reload_folder(&mut self, folder: &str) -> Result<ReloadFolderOutcome, EditorError> {
        let context = self.folder_job_context();
        let plan = context.plan(&FolderJob::Reload {
            folder: folder.to_string(),
        })?;
        match self.apply_folder_plan(plan)? {
            FolderApplied::Reload(outcome) => Ok(outcome),
            FolderApplied::Sync(_) => unreachable!("a reload plan applies as a reload"),
        }
    }

    /// Points a linked folder and everything in it at where it is now
    /// (original `EditorModel.relinkFolder(from:to:)`, `EditorModel.swift:1893–1909`):
    /// the folder's and its items' paths move, the folder gets a fresh
    /// bookmark, its saved relative paths are restamped (or dropped when the
    /// project has no file yet), the items are probed again at the new
    /// place, and the project is synced with the disk (new files in the
    /// folder come in). One undo step labelled `Locate Folder`.
    ///
    /// `old` must be a linked folder that is currently missing; `new` must
    /// be an existing folder that is not inside `old`, not another linked
    /// folder and holds no other media of the project.
    pub fn locate_folder(&mut self, old: &str, new: &Path) -> Result<SyncOutcome, EditorError> {
        let context = self.folder_job_context();
        let plan = context.plan(&FolderJob::Locate {
            old: old.to_string(),
            new: new.to_path_buf(),
        })?;
        match self.apply_folder_plan(plan)? {
            FolderApplied::Sync(outcome) => Ok(outcome),
            FolderApplied::Reload(_) => unreachable!("a locate plan applies as a sync"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_refuses_a_target_inside_the_moved_folder() {
        let mut project = Project::new(1920, 1080, 30.0);
        project.folders = Some(vec![Folder::new("/m/Old")]);
        let error =
            validate_locate(&project, "/m/Old", "/m/Old", "/m/Old/Sub").expect_err("inside itself");
        assert!(error.to_string().contains("inside itself"), "{error}");
    }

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
