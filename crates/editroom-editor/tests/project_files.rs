//! Project files: a round trip through `.room`, relative paths and media
//! found again after the project folder moved, and the atomic write.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{case_dir, fixtures, wait_for_jobs};
use editroom_editor::{Editor, EditorError, is_project_file};
use editroom_project::Project;

fn copy_into(src: &Path, dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("media folder");
    let dst = dir.join(name);
    std::fs::copy(src, &dst).expect("copy fixture");
    dst
}

/// File names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn save_writes_relative_paths_and_open_round_trips() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("roundtrip");
    let media = dir.join("media");
    let clip = copy_into(&fixtures.clip1, &media, "clip1.mp4");
    let voice = copy_into(&fixtures.voice, &media, "voice.wav");

    let mut editor = Editor::empty();
    let imported = editor.import(&[clip, voice]);
    assert!(imported.failed.is_empty());
    editor
        .append_to_timeline(&imported.added, Default::default())
        .expect("clips");
    let room = dir.join("cut.room");
    editor.save(&room).expect("save");

    assert!(!editor.is_dirty());
    assert_eq!(editor.title(), "cut");
    assert_eq!(editor.project_path(), Some(room.as_path()));
    assert!(is_project_file(&room));
    for asset in &editor.project().assets {
        let relative = asset.relative_path.as_deref().expect("stamped");
        assert!(relative.starts_with("media/"), "{relative}");
    }
    let text = std::fs::read_to_string(&room).expect("read back");
    assert!(text.contains("\"version\": 1"), "{text}");
    assert!(
        text.contains("\"relativePath\": \"media/clip1.mp4\""),
        "{text}"
    );
    assert!(
        text.contains("\"linkID\""),
        "the linked pair is in the file"
    );
    assert_eq!(
        names_in(&dir),
        ["cut.room", "media"],
        "no scratch file left behind"
    );

    // An edit after the save stays in memory only.
    let first_clip = editor.project().clips[0].id;
    editor.split(first_clip, 2.0).expect("split");
    assert!(editor.is_dirty());

    let opened = Editor::open(&room).expect("open");
    assert!(!opened.is_dirty());
    assert_eq!(opened.title(), "cut");
    assert_eq!(opened.project_path(), Some(room.as_path()));
    assert!(!opened.history().can_undo());
    assert_eq!(opened.project().clips.len(), 3, "the split was not saved");
    assert_eq!(opened.project().assets, editor.project().assets);
    let on_disk = Project::load(&room).expect("load");
    assert!(opened.project() == &on_disk);
    assert!(opened.pending_jobs() >= 1, "posters are queued on open");
    assert!(
        editor.split(first_clip, 3.0).is_ok(),
        "the editor is still usable"
    );
}

#[test]
fn a_project_folder_moved_as_a_whole_finds_its_media_again() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("moved");
    let project_dir = dir.join("Project");
    let media = project_dir.join("media");
    let clip = copy_into(&fixtures.clip1, &media, "clip1.mp4");
    let voice = copy_into(&fixtures.voice, &media, "voice.wav");
    let mut editor = Editor::empty();
    let imported = editor.import(&[clip, voice]);
    editor
        .append_to_timeline(&imported.added, Default::default())
        .expect("clips");
    let room = project_dir.join("Film.room");
    editor.save(&room).expect("save");
    drop(editor);

    // The whole folder moves elsewhere on the disk.
    let moved = dir.join("Elsewhere");
    std::fs::rename(&project_dir, &moved).expect("move folder");
    assert!(!room.exists());

    let opened = Editor::open(&moved.join("Film.room")).expect("open moved");
    assert_eq!(opened.title(), "Film");
    for asset in &opened.project().assets {
        let path = Path::new(&asset.path);
        assert!(
            path.starts_with(&moved),
            "{} should have followed the project",
            path.display()
        );
        assert!(path.is_file(), "{} exists", path.display());
    }
    assert_eq!(opened.project().clips.len(), 3);
}

#[test]
fn open_leaves_a_path_alone_when_the_file_is_still_where_it_was_saved() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("still-here");
    let mut editor = Editor::empty();
    let imported = editor.import(std::slice::from_ref(&fixtures.clip1));
    editor
        .append_to_timeline(&imported.added, Default::default())
        .expect("clips");
    let room = dir.join("Film.room");
    editor.save(&room).expect("save");

    let opened = Editor::open(&room).expect("open");
    let asset = &opened.project().assets[0];
    assert_eq!(Path::new(&asset.path), fixtures.clip1.as_path());
    assert_eq!(
        asset.relative_path.as_deref(),
        Some("../media/clip1.mp4"),
        "the relative path climbs out of the project folder"
    );
}

#[test]
fn saving_is_atomic_and_a_failed_save_leaves_the_old_file_alone() {
    let dir = case_dir("atomic");
    let room = dir.join("cut.room");
    let mut editor = Editor::empty();
    editor.save(&room).expect("first save");
    let original = std::fs::read_to_string(&room).expect("read");
    let mode = std::fs::metadata(&dir).expect("meta").permissions();

    // A folder that can't be written to: the scratch file can't be made and
    // the destination is untouched.
    let mut readonly = mode.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&dir, readonly).expect("read-only");
    editor
        .add_marker(1.0, "after the first save")
        .expect("marker");
    let error = editor.save(&room).expect_err("save must fail");
    assert!(matches!(error, EditorError::Io(_)), "{error}");
    assert_eq!(
        std::fs::read_to_string(&room).expect("still there"),
        original,
        "the old document is intact"
    );
    assert!(editor.is_dirty());
    assert_eq!(editor.project_path(), Some(room.as_path()));
    std::fs::set_permissions(&dir, mode).expect("writable again");
    assert_eq!(names_in(&dir), ["cut.room"], "no scratch file left behind");

    editor.save(&room).expect("save works again");
    assert!(!editor.is_dirty());
    let updated = std::fs::read_to_string(&room).expect("read");
    assert!(updated.contains("after the first save"));
    assert_eq!(names_in(&dir), ["cut.room"], "still no scratch file");
    let loaded = Project::load(&room).expect("load");
    assert_eq!(loaded.markers().len(), 1);
}

/// A lexical relative path from directory `from` to path `to` (both
/// absolute), using `..` to climb out of `from`.
fn relative_to(from: &Path, to: &Path) -> PathBuf {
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

#[test]
fn relative_save_resolves_beside_the_project_file_and_open_from_the_current_folder() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("relative-save");
    let media = dir.join("media");
    let clip = copy_into(&fixtures.clip1, &media, "clip1.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import(std::slice::from_ref(&clip));
    editor
        .append_to_timeline(&imported.added, Default::default())
        .expect("clips");

    // Establish the project file with an absolute path first.
    let absolute_room = dir.join("cut.room");
    editor.save(&absolute_room).expect("save absolute");
    assert_eq!(editor.title(), "cut");
    assert_eq!(editor.project_path(), Some(absolute_room.as_path()));
    assert_eq!(
        editor.project().assets[0].relative_path.as_deref(),
        Some("media/clip1.mp4"),
        "relativePath is computed from the absolute project folder"
    );
    assert!(absolute_room.is_file());

    // A relative Save As now resolves against the project's current file
    // folder — not the process cwd (issue 30).
    editor
        .save(Path::new("cut-next.room"))
        .expect("save relative");
    let beside = dir.join("cut-next.room");
    assert_eq!(editor.title(), "cut-next");
    assert_eq!(editor.project_path(), Some(beside.as_path()));
    assert!(beside.is_file(), "relative save landed beside the project");
    assert_eq!(
        editor.project().assets[0].relative_path.as_deref(),
        Some("media/clip1.mp4"),
        "relativePath follows the new project folder"
    );

    // `..` is kept for the OS: a project in a subfolder saving "../up.room"
    // lands one folder up, and the saved path resolves to that file.
    let nested = dir.join("nested");
    std::fs::create_dir_all(&nested).expect("nested folder");
    editor
        .save(&nested.join("film.room"))
        .expect("save in subfolder");
    editor.save(Path::new("../up.room")).expect("save with ..");
    let up = dir.join("up.room");
    assert!(up.is_file(), ".. resolved by the OS when written");
    assert_eq!(
        std::fs::canonicalize(editor.project_path().expect("project path")).expect("canonical"),
        std::fs::canonicalize(&up).expect("canonical"),
        "the stored project path names the same file"
    );

    // Opening a relative path never uses the process cwd: `Editor::open`
    // refuses it, and `resolve_open_path` resolves it beside the current
    // project's file (or home when there is none), the Save As rule (issue 41).
    let cwd = std::env::current_dir().expect("cwd");
    let relative_room = relative_to(&cwd, &beside);
    assert!(relative_room.is_relative());
    let error = match Editor::open(&relative_room) {
        Ok(_) => panic!("a relative open is refused"),
        Err(error) => error,
    };
    assert!(matches!(error, EditorError::Unsupported(_)), "{error:?}");
    assert!(error.to_string().contains("relative"), "{error}");

    let resolved = editroom_editor::resolve_open_path(Some(&beside), Path::new("cut-next.room"))
        .expect("a relative path resolves beside the current project");
    assert_eq!(resolved, beside, "beside the open project's file, not cwd");
    let opened = Editor::open(&resolved).expect("open resolved");
    assert_eq!(opened.title(), "cut-next");
    assert_eq!(opened.project_path(), Some(resolved.as_path()));
    let asset = &opened.project().assets[0];
    assert_eq!(asset.relative_path.as_deref(), Some("media/clip1.mp4"));
    assert!(Path::new(&asset.path).is_absolute());
    assert!(Path::new(&asset.path).is_file(), "{}", asset.path);
}

#[test]
fn a_failed_save_does_not_stamp_the_in_memory_project() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("failed-stamp");
    let media = dir.join("media");
    let clip = copy_into(&fixtures.clip1, &media, "clip1.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import(std::slice::from_ref(&clip));
    editor
        .append_to_timeline(&imported.added, Default::default())
        .expect("clips");
    assert_eq!(editor.project().assets[0].relative_path, None);

    let mode = std::fs::metadata(&dir).expect("meta").permissions();
    let mut readonly = mode.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&dir, readonly).expect("read-only");
    let room = dir.join("cut.room");
    let error = editor.save(&room).expect_err("save must fail");
    assert!(matches!(error, EditorError::Io(_)), "{error}");
    assert_eq!(
        editor.project().assets[0].relative_path,
        None,
        "the failed save did not mutate the document in memory"
    );
    assert!(editor.is_dirty());
    assert_eq!(editor.project_path(), None);
    assert_eq!(editor.title(), "Untitled");
    std::fs::set_permissions(&dir, mode).expect("writable again");
}

#[test]
fn missing_assets_finds_lost_media_and_relink_restores_it_as_one_step() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("relink");
    let media = dir.join("media");
    let clip = copy_into(&fixtures.clip1, &media, "clip1.mp4");
    let mut editor = Editor::empty();
    let added = editor.import(std::slice::from_ref(&clip)).added;
    let asset_id = added[0];
    editor
        .append_to_timeline(&added, Default::default())
        .expect("clips");
    assert!(editor.missing_assets().is_empty());
    wait_for_jobs(&mut editor, Duration::from_secs(120));
    assert!(editor.library()[0].thumb.is_some(), "a poster was cached");

    std::fs::remove_file(&clip).expect("the media goes away");
    assert_eq!(editor.missing_assets(), vec![asset_id]);
    let before = editor.project().clone();
    let revision = editor.revision();
    let steps = editor.history().labels().count();

    let moved_dir = dir.join("moved");
    std::fs::create_dir_all(&moved_dir).expect("moved dir");
    let moved = copy_into(&fixtures.clip3, &moved_dir, "clip1-elsewhere.mp4");
    editor.relink(asset_id, &moved).expect("relink");
    assert!(editor.missing_assets().is_empty());
    let asset = editor.project().asset(asset_id).expect("asset");
    assert_eq!(
        Path::new(&asset.path),
        std::path::absolute(&moved).expect("absolute").as_path()
    );
    assert_eq!(asset.name, "clip1", "the library item keeps its name");
    assert!((asset.duration - 6.0).abs() < 0.1, "duration re-probed");
    assert!(asset.relative_path.is_none(), "stamped again on save");
    assert_eq!(editor.history().labels().count(), steps + 1);
    assert_eq!(editor.history().labels().last(), Some("Relink"));
    assert_eq!(editor.revision(), revision + 1);
    assert!(
        editor.library()[0].thumb.is_none(),
        "the poster of the old path was invalidated"
    );

    assert!(editor.undo(), "relink is one undo step");
    assert!(*editor.project() == before);
    assert_eq!(editor.missing_assets(), vec![asset_id]);
    assert_eq!(editor.history().labels().count(), steps);
}

#[test]
fn relink_refuses_a_wrong_kind_or_unreadable_file_without_changing_anything() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("relink-bad");
    let clip = copy_into(&fixtures.clip1, &dir.join("media"), "clip1.mp4");
    let voice = copy_into(&fixtures.voice, &dir.join("media"), "voice.wav");
    let mut editor = Editor::empty();
    let added = editor.import(std::slice::from_ref(&clip)).added;
    let asset_id = added[0];
    let before = editor.project().clone();
    let revision = editor.revision();
    let steps = editor.history().labels().count();

    let error = editor.relink(asset_id, &voice).unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    let error = editor
        .relink(asset_id, Path::new("/nonexistent/editroom-rs/nope.mp4"))
        .unwrap_err();
    assert!(matches!(error, EditorError::Media(_)), "{error}");
    assert!(*editor.project() == before);
    assert_eq!(editor.revision(), revision);
    assert_eq!(editor.history().labels().count(), steps);
}
