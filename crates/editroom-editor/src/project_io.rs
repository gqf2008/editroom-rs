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
    ///
    /// `path` must be absolute: a relative path is refused with an error
    /// naming it, never resolved against the process working directory
    /// (Finder starts the app with `/` as cwd). Callers resolve relative
    /// paths against their own base first: [`resolve_open_path`] for the
    /// app (the current project's folder, or home), the process cwd for the
    /// CLI and scripts (`--open` / `open`), which print the resolved path.
    pub fn open(path: &Path) -> Result<Editor, EditorError> {
        let path = absolute_open_path(path)?;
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
    ///
    /// A relative `path` is resolved against the project's current file
    /// folder when it has one, or the user's home directory otherwise —
    /// never the process working directory (Finder launches the app with
    /// `/` as cwd). An absolute path is used as given; with neither a
    /// project file nor a home directory a relative path is refused.
    pub fn prepare_save(&self, path: &Path) -> Result<SavePrepared, EditorError> {
        let home = if path.is_absolute() { None } else { home_dir() };
        let path = resolve_save_path(self.project_path.as_deref(), home.as_deref(), path)?;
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

/// The user's home directory: `$HOME` on Unix and macOS, `%USERPROFILE%` on
/// Windows (falling back to `$HOME`); empty values count as unset. Same rule
/// as `editroom_magic::history::home_dir` (which this crate cannot reach:
/// its dependency list is limited to project/media/export/render).
fn home_dir() -> Option<PathBuf> {
    let non_empty = |value: Option<std::ffi::OsString>| value.filter(|value| !value.is_empty());
    if cfg!(windows) {
        non_empty(std::env::var_os("USERPROFILE"))
            .or_else(|| non_empty(std::env::var_os("HOME")))
            .map(PathBuf::from)
    } else {
        non_empty(std::env::var_os("HOME")).map(PathBuf::from)
    }
}

/// The Save As path rule: an absolute `path` is kept; a relative one is
/// joined to the folder of `project_path` when the project already has a
/// file, else to `home` — never the process cwd (Finder starts apps with
/// `/`, where `foo.room` is not writable). A relative path with neither a
/// project file nor a home directory is an error naming the path. Pure so
/// the rule is tested without changing the process environment or cwd.
fn resolve_save_path(
    project_path: Option<&Path>,
    home: Option<&Path>,
    path: &Path,
) -> Result<PathBuf, EditorError> {
    resolve_project_path(project_path, home, path, "save")
}

/// The app's Open path rule, the same as the Save As rule: an absolute
/// `path` is kept; a relative one is joined to the folder of the project
/// currently open (`current_project`), else the user's home directory —
/// never the process cwd. A drive-relative path, or a relative path with
/// neither a project file nor a home directory, is an error naming the path.
///
/// The CLI and scripts keep their documented cwd semantics and resolve
/// their `--open` / `open` argument before calling [`Editor::open`], which
/// refuses relative paths outright.
pub fn resolve_open_path(
    current_project: Option<&Path>,
    path: &Path,
) -> Result<PathBuf, EditorError> {
    let home = if path.is_absolute() { None } else { home_dir() };
    resolve_project_path(current_project, home.as_deref(), path, "open")
}

/// Shared core of [`resolve_save_path`] and [`resolve_open_path`]: absolute
/// paths are kept, relative ones join the project's folder or `home` (never
/// cwd), drive-relative paths and a missing base are refused. `verb` names
/// the operation in the error messages.
fn resolve_project_path(
    current_project: Option<&Path>,
    home: Option<&Path>,
    path: &Path,
    verb: &str,
) -> Result<PathBuf, EditorError> {
    if path.is_absolute() {
        return Ok(std::path::absolute(path)?);
    }
    // Windows drive-relative forms like `C:foo.room` have a prefix but no
    // root: `is_absolute()` is false and joining them to a base would
    // re-introduce the process cwd (or fail). Refuse them explicitly
    // instead of guessing a directory.
    if matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(_))
    ) {
        return Err(EditorError::Unsupported(format!(
            "cannot resolve the drive-relative {verb} path {}: use an absolute path with a root",
            path.display()
        )));
    }
    let base = current_project
        .and_then(Path::parent)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| {
            home.filter(|dir| !dir.as_os_str().is_empty())
                .map(Path::to_path_buf)
        });
    let Some(base) = base else {
        return Err(EditorError::Unsupported(format!(
            "cannot resolve the relative {verb} path {}: the project has no file yet and the home directory is unknown",
            path.display()
        )));
    };
    Ok(std::path::absolute(base.join(path))?)
}

/// [`Editor::open`]'s argument check: the path must be absolute, so opening
/// never silently depends on the process cwd. `std::path::absolute` only
/// normalises the spelling and never touches the filesystem.
fn absolute_open_path(path: &Path) -> Result<PathBuf, EditorError> {
    if !path.is_absolute() {
        return Err(EditorError::Unsupported(format!(
            "cannot open the relative project path {}: resolve it against an explicit folder first (resolve_open_path for the app, or the process cwd for CLI/script paths)",
            path.display()
        )));
    }
    Ok(std::path::absolute(path)?)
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

    /// Platform-native absolute paths so the resolution tests hold on Unix
    /// and Windows alike (`/work/...` is relative on Windows).
    fn platform_paths() -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        // (project file, home, absolute save target, project file at root)
        if cfg!(windows) {
            (
                PathBuf::from(r"C:\work\films\sub\film.room"),
                PathBuf::from(r"C:\home\tester"),
                PathBuf::from(r"C:\elsewhere\out.room"),
                PathBuf::from(r"C:\film.room"),
            )
        } else {
            (
                PathBuf::from("/work/films/sub/film.room"),
                PathBuf::from("/home/tester"),
                PathBuf::from("/elsewhere/out.room"),
                PathBuf::from("/film.room"),
            )
        }
    }

    #[test]
    fn resolve_save_path_uses_project_folder_home_and_never_cwd() {
        let (project, home, absolute, root_project) = platform_paths();
        let project = project.as_path();
        let home = home.as_path();
        let abs = |path: PathBuf| std::path::absolute(&path).expect("absolute");
        // Absolute paths are kept as given ('.' components normalised).
        assert_eq!(
            resolve_save_path(Some(project), Some(home), &absolute).expect("absolute"),
            abs(absolute.clone())
        );
        // A relative path beside an existing project file resolves against
        // its folder, not cwd and not home.
        let project_dir = project.parent().expect("project folder");
        assert_eq!(
            resolve_save_path(Some(project), Some(home), Path::new("out.room")).expect("project"),
            abs(project_dir.join("out.room"))
        );
        // `..` is kept for the OS to resolve (so symlinked parents behave
        // the way the kernel does) but the result is absolute.
        assert_eq!(
            resolve_save_path(Some(project), Some(home), Path::new("../other.room"))
                .expect("parent"),
            abs(project_dir.join("../other.room"))
        );
        // No project file yet: the home directory is the base.
        assert_eq!(
            resolve_save_path(None, Some(home), Path::new("new.room")).expect("home"),
            abs(home.join("new.room"))
        );
        // A project file at the filesystem root has a usable parent.
        assert_eq!(
            resolve_save_path(
                Some(root_project.as_path()),
                Some(home),
                Path::new("x.room")
            )
            .expect("root"),
            abs(root_project.parent().expect("root parent").join("x.room"))
        );
        // With neither a project file nor a home directory a relative path
        // is refused with a clear error; empty home counts as unset.
        for home in [None, Some(Path::new(""))] {
            let error = resolve_save_path(None, home, Path::new("foo.room"))
                .expect_err("no base for a relative path");
            assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
            assert!(error.to_string().contains("foo.room"), "{error}");
        }
        // An absolute path never needs a base.
        assert!(
            resolve_save_path(None, None, &absolute).is_ok(),
            "absolute paths do not consult home"
        );
    }

    #[test]
    fn resolve_open_path_uses_project_folder_home_and_refuses_relative_without_base() {
        let (project, home, absolute, root_project) = platform_paths();
        let project = project.as_path();
        let home = home.as_path();
        let abs = |path: PathBuf| std::path::absolute(&path).expect("absolute");
        // Absolute paths are kept as given.
        assert_eq!(
            resolve_project_path(Some(project), Some(home), &absolute, "open").expect("absolute"),
            abs(absolute.clone())
        );
        // A relative path beside an existing project file resolves against
        // its folder, not cwd and not home — same rule as Save As.
        let project_dir = project.parent().expect("project folder");
        assert_eq!(
            resolve_project_path(Some(project), Some(home), Path::new("next.room"), "open")
                .expect("project"),
            abs(project_dir.join("next.room"))
        );
        // No current project file: the home directory is the base.
        assert_eq!(
            resolve_project_path(None, Some(home), Path::new("next.room"), "open").expect("home"),
            abs(home.join("next.room"))
        );
        // A project file at the filesystem root has a usable parent.
        assert_eq!(
            resolve_project_path(
                Some(root_project.as_path()),
                Some(home),
                Path::new("x.room"),
                "open"
            )
            .expect("root"),
            abs(root_project.parent().expect("root parent").join("x.room"))
        );
        // Neither a project file nor a home directory: refused, naming the
        // operation and the path; empty home counts as unset.
        for home in [None, Some(Path::new(""))] {
            let error = resolve_project_path(None, home, Path::new("foo.room"), "open")
                .expect_err("no base for a relative open path");
            assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
            let text = error.to_string();
            assert!(text.contains("foo.room"), "{text}");
            assert!(text.contains("relative open path"), "{text}");
        }
        // An absolute path never needs a base.
        assert!(resolve_project_path(None, None, &absolute, "open").is_ok());

        // The public helper supplies the home directory when there is no
        // current project file.
        let resolved = resolve_open_path(None, Path::new("from-home.room"));
        match home_dir() {
            Some(home) => assert_eq!(
                resolved.expect("home"),
                std::path::absolute(home.join("from-home.room")).expect("absolute")
            ),
            None => assert!(resolved.is_err(), "no home directory: refused"),
        }
        // With a current project file it resolves beside that file.
        assert_eq!(
            resolve_open_path(Some(project), Path::new("next.room")).expect("project"),
            abs(project_dir.join("next.room"))
        );
    }

    #[test]
    fn open_refuses_relative_paths_instead_of_using_the_cwd() {
        let error = absolute_open_path(Path::new("relative.room"))
            .expect_err("a relative path is refused, not resolved against cwd");
        assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
        let text = error.to_string();
        assert!(
            text.contains("relative.room") && text.contains("relative"),
            "{text}"
        );
        let (_, _, absolute, _) = platform_paths();
        assert_eq!(
            absolute_open_path(&absolute).expect("absolute path"),
            std::path::absolute(&absolute).expect("absolute")
        );
        // `Editor::open` is the same rule: no file is needed to be refused.
        let error = match Editor::open(Path::new("relative.room")) {
            Ok(_) => panic!("Editor::open refuses relative paths"),
            Err(error) => error,
        };
        assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
        assert!(error.to_string().contains("relative.room"), "{error}");
    }

    #[cfg(windows)]
    #[test]
    fn drive_relative_open_paths_are_refused() {
        let project = Path::new(r"C:\work\film.room");
        let home = Path::new(r"C:\Users\tester");
        let error =
            resolve_project_path(Some(project), Some(home), Path::new(r"C:next.room"), "open")
                .expect_err("drive-relative path");
        assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
        assert!(error.to_string().contains("C:next.room"), "{error}");
        assert!(
            resolve_project_path(None, Some(home), Path::new(r"C:next.room"), "open").is_err(),
            "also refused without a project file"
        );
        assert!(
            resolve_project_path(
                Some(project),
                Some(home),
                Path::new(r"D:\out\next.room"),
                "open"
            )
            .is_ok()
        );
    }

    #[cfg(windows)]
    #[test]
    fn drive_relative_save_paths_are_refused() {
        // `C:foo.room` has a prefix but no root: joining it to a base would
        // resolve against the process cwd of that drive.
        let project = Path::new(r"C:\work\film.room");
        let home = Path::new(r"C:\Users\tester");
        let error = resolve_save_path(Some(project), Some(home), Path::new(r"C:foo.room"))
            .expect_err("drive-relative path");
        assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
        assert!(error.to_string().contains("C:foo.room"), "{error}");
        assert!(
            resolve_save_path(None, Some(home), Path::new(r"C:foo.room")).is_err(),
            "also refused without a project file"
        );
        // A rooted absolute path on a drive is still accepted.
        assert!(
            resolve_save_path(Some(project), Some(home), Path::new(r"D:\output\out.room")).is_ok()
        );
    }

    #[test]
    fn saving_a_relative_path_writes_beside_the_project_file() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().expect("cwd").join("target"));
        let dir = base
            .join("editroom-editor-tests")
            .join(format!("save-relative-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let project_dir = dir.join("project");
        std::fs::create_dir_all(&project_dir).expect("scratch dir");
        let mut editor = Editor::empty();
        editor.project_path = Some(project_dir.join("film.room"));
        let name = format!("out-{}.room", std::process::id());
        let prepared = editor
            .prepare_save(Path::new(&name))
            .expect("relative save resolves");
        let expected = project_dir.join(&name);
        assert_eq!(prepared.path(), expected);
        prepared.write().expect("write");
        assert!(expected.is_file(), "written beside the project file");
        assert!(
            !std::env::current_dir().expect("cwd").join(&name).exists(),
            "never resolved against the process cwd"
        );
        // An absolute target stays where it points.
        let absolute = dir.join("absolute.room");
        let prepared = editor
            .prepare_save(&absolute)
            .expect("absolute save resolves");
        assert_eq!(prepared.path(), absolute);
        prepared.write().expect("write absolute");
        assert!(absolute.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_save_without_a_project_file_targets_home() {
        let editor = Editor::empty();
        let name = format!("editroom-save-home-{}.room", std::process::id());
        match home_dir() {
            Some(home) => {
                let prepared = editor.prepare_save(Path::new(&name)).expect("resolves");
                let expected = std::path::absolute(home.join(&name)).expect("absolute");
                assert_eq!(prepared.path(), expected);
                assert_ne!(
                    prepared.path(),
                    std::path::absolute(std::env::current_dir().expect("cwd").join(&name))
                        .expect("absolute cwd"),
                    "cwd is not the base"
                );
                assert!(!prepared.path().exists(), "the test never writes");
            }
            None => {
                assert!(
                    editor.prepare_save(Path::new(&name)).is_err(),
                    "no home directory: a relative save is refused"
                );
            }
        }
    }
}
