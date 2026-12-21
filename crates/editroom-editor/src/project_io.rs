//! Project files: the original's `.room` (and the older `.cutplay`)
//! documents, read and written.
//!
//! Reading is `editroom_project::Project::load`; on top of it, opening a
//! project in the editor finds media that moved with the project folder
//! (`Project::resolve_moved_media`) and queues a poster for every item.
//!
//! Writing is atomic: the text goes to a temporary file in the same folder,
//! is flushed to disk, and is renamed over the destination — the original's
//! `Data.write(to:options:.atomic)` (`EditorModel.write(to:)`,
//! `EditorModel.swift:3199`). `editroom_project::Project::save` writes the
//! destination in place (`std::fs::write`, `project.rs:389`), which a crash
//! midway would leave truncated; it is not used here.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use editroom_project::{MediaKind, Project};

use crate::Editor;
use crate::error::EditorError;
use crate::visuals::THUMBNAIL_WIDTH;

/// The extensions project files carry (`EditorModel.projectExtensions`).
pub const PROJECT_EXTENSIONS: [&str; 2] = ["room", "cutplay"];

/// Tells a project file from media by its extension, case-insensitively —
/// how the original routes files handed to it (`EditorModel.isProjectFile`).
pub fn is_project_file(path: &Path) -> bool {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|ext| PROJECT_EXTENSIONS.contains(&ext.as_str()))
}

/// Tells the folder of the file being saved in scratch files' names.
static SCRATCH_COUNTER: AtomicU32 = AtomicU32::new(0);

impl Editor {
    /// Opens a project file: reads the document, points assets whose file
    /// moved — along with the project folder — at the file in the same place
    /// relative to it (`Project::resolve_moved_media`), and queues a poster
    /// for every video and image item. The result is not dirty, has an empty
    /// undo stack and is titled after the file.
    ///
    /// The extension is not checked: any file that parses as a project
    /// document opens (the original's `Workspace.open` only checks that the
    /// file exists; the Open panel filters with [`is_project_file`]).
    pub fn open(path: &Path) -> Result<Editor, EditorError> {
        let path = std::path::absolute(path)?;
        let project = Project::load(&path)?;
        let mut editor = Editor::with_project(project);
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let found = editor.project.resolve_moved_media(&folder);
        if found > 0 {
            eprintln!(
                "editroom-editor: {found} media file(s) of {} found again beside the project",
                path.display()
            );
        }
        editor.project_path = Some(path.clone());
        editor.title = title_of(&path);
        // Older projects get bookmarks for what is where it was (the
        // original load's step, before the document is clean).
        crate::folders::fill_missing_bookmarks(&mut editor.project);
        editor.dirty = false;
        let existing_ids: Vec<_> = editor.project.assets.iter().map(|asset| asset.id).collect();
        editor.refresh_stamps(&existing_ids);
        // What the original does as soon as a project loads (`load`'s
        // `Task { await syncFolders() }`, EditorModel.swift:3248): find
        // moved folders/files by bookmark, adopt replacements, drop unused
        // files deleted from linked folders and bring in new ones. The
        // editor's undo stack starts empty; a sync that changed the document
        // marks it dirty, as in the original.
        let sync = match editor
            .folder_job_context()
            .plan(&crate::folders::FolderJob::Sync)
        {
            Ok(plan) => match editor.apply_folder_plan(plan) {
                Ok(crate::folders::FolderApplied::Sync(outcome)) => outcome,
                _ => crate::folders::SyncOutcome::default(),
            },
            Err(error) => {
                eprintln!("editroom-editor: folder sync failed: {error}");
                crate::folders::SyncOutcome::default()
            }
        };
        // Opening starts with an empty undo stack: the sync that runs at
        // open is part of opening, not an undoable edit (original `load`).
        editor.history = crate::History::new();
        let mut touched: Vec<_> = existing_ids;
        touched.extend(sync.new_assets.iter().copied());
        touched.extend(sync.invalidate.iter().copied());
        editor.refresh_stamps(&touched);
        let assets: Vec<_> = editor
            .project
            .assets
            .iter()
            .filter(|asset| asset.kind != MediaKind::Audio)
            .map(|asset| asset.id)
            .collect();
        for asset in assets {
            editor.request_thumbnail(asset, THUMBNAIL_WIDTH);
        }
        Ok(editor)
    }

    /// Saves the project to `path`, atomically, and makes `path` the
    /// project's file: the title follows it and the document is no longer
    /// dirty. Each asset's `relativePath` is written relative to the file's
    /// folder (`Project::stampRelativePaths`), in the file and in memory.
    pub fn save(&mut self, path: &Path) -> Result<(), EditorError> {
        let prepared = self.prepare_save(path)?;
        let prepared = prepared.write()?;
        self.finish_save(prepared);
        Ok(())
    }

    /// The first half of a save, done on the editor thread: resolves the
    /// target (refusing a directory), stamps a copy of the project for the
    /// file's folder and captures the revision. [`SavePrepared::write`] does
    /// the blocking serialise + fsync + rename on a worker thread and
    /// [`Editor::finish_save`] applies the result back on the editor thread.
    pub fn prepare_save(&self, path: &Path) -> Result<SavePrepared, EditorError> {
        let path = std::path::absolute(path)?;
        if let Ok(metadata) = std::fs::metadata(&path)
            && !metadata.is_file()
        {
            return Err(EditorError::Unsupported(format!(
                "cannot save the project to {}: the target is not a regular file",
                path.display()
            )));
        }
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        // Stamp a copy: a failed write must leave the document in memory as
        // it was (and the file it last saved to, if any, un-stamped).
        let mut saved = self.project.clone();
        saved.stamp_relative_paths(&folder);
        Ok(SavePrepared {
            project: saved,
            path,
            revision: self.revision,
        })
    }

    /// The second half of a save, on the editor thread after the file was
    /// written: makes `path` the project's file and clears the dirty flag —
    /// but only when no edit happened while the write was in flight, so a
    /// concurrent edit is not silently forgotten.
    pub fn finish_save(&mut self, prepared: SavePrepared) {
        if self.revision == prepared.revision {
            // The file holds the current (live) value: settle the open live
            // session first, as the original `write(to:)` calls
            // `commitLive()` before clearing `isDirty`. A later live change
            // that returns to the pre-live value is then compared against
            // the value actually saved, not a stale snapshot.
            self.end_live_edit();
            self.project = prepared.project;
            self.dirty = false;
        }
        self.project_path = Some(prepared.path.clone());
        self.title = title_of(&prepared.path);
    }
}

/// A save ready to be written on a worker thread ([`Editor::prepare_save`]).
#[derive(Debug)]
pub struct SavePrepared {
    project: Project,
    path: PathBuf,
    revision: u64,
}

impl SavePrepared {
    /// The target file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes the stamped project atomically (temp file + fsync + rename).
    /// Returns `self` so [`Editor::finish_save`] can update the session.
    pub fn write(self) -> Result<SavePrepared, EditorError> {
        write_project_atomic(&self.project, &self.path).map(|()| self)
    }
}

/// The project's title: the file name without its extension.
fn title_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".to_owned())
}

/// Writes the project's document to `path` so that `path` is never a
/// half-written file: the text is written to a scratch file beside it,
/// flushed, and renamed over it.
pub(crate) fn write_project_atomic(project: &Project, path: &Path) -> Result<(), EditorError> {
    let text = project.to_json()?;
    let folder = path.parent().unwrap_or(Path::new(""));
    let name = path.file_name().unwrap_or(OsStr::new("project.room"));
    let scratch: PathBuf = folder.join(format!(
        ".{}.{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = write_and_rename(&scratch, path, text.as_bytes());
    if written.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    written.map_err(EditorError::Io)
}

/// The three steps, so that an error says which one failed.
fn write_and_rename(scratch: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(scratch)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(scratch, path)?;
    // Make the rename itself durable too, where the system lets a folder be
    // opened (POSIX). Not possible everywhere, and not worth failing for.
    if let Some(folder) = path.parent()
        && let Ok(folder) = std::fs::File::open(folder)
    {
        let _ = folder.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_files_are_known_by_extension() {
        assert!(is_project_file(Path::new("/a/b/Film.ROOM")));
        assert!(is_project_file(Path::new("/a/b/Old.cutplay")));
        assert!(!is_project_file(Path::new("/a/b/clip.mp4")));
        assert!(!is_project_file(Path::new("/a/b/noextension")));
        assert!(PROJECT_EXTENSIONS.contains(&"room") && PROJECT_EXTENSIONS.contains(&"cutplay"));
    }

    #[test]
    fn title_is_the_file_stem() {
        assert_eq!(title_of(Path::new("/a/b/Film.room")), "Film");
        assert_eq!(title_of(Path::new("x")), "x");
        assert_eq!(title_of(Path::new("/")), "Untitled");
    }

    #[test]
    fn saving_to_a_directory_is_refused() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base.join("editroom-editor-tests").join("save-dir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let mut editor = Editor::empty();
        let error = editor
            .save(&dir)
            .expect_err("a directory cannot be a project file");
        assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
        assert!(
            editor.project_path().is_none(),
            "the failed save changed nothing"
        );
    }
}
