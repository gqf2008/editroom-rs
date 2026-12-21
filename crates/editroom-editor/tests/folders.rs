//! Linked folders on disk (issue 39): importing a folder, scanning it,
//! Reload Folder from Disk, locating a moved folder, `adoptReplacements` and
//! the `syncFolders` run when a project opens — each following the original
//! `MediaFolders.swift` / `EditorModel.swift` rules, one undo step per
//! action.

mod common;

use std::path::{Path, PathBuf};

use common::{case_dir, fixtures};
use editroom_editor::Editor;

fn path_text(path: &Path) -> String {
    editroom_project::folders::standardized_path(&path.to_string_lossy())
}

fn copy_fixture(src: &Path, dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).expect("media dir");
    let dst = dir.join(name);
    std::fs::copy(src, &dst).expect("copy fixture");
    dst
}

fn names(editor: &Editor) -> Vec<String> {
    let mut out: Vec<String> = editor
        .project()
        .assets
        .iter()
        .map(|asset| asset.name.clone())
        .collect();
    out.sort();
    out
}

fn labels(editor: &Editor) -> Vec<String> {
    editor.history().labels().map(str::to_owned).collect()
}

#[test]
fn importing_a_folder_links_it_and_skips_hidden_and_package_files() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("import-folder");
    let root = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &root, "a.mp4");
    copy_fixture(&fixtures.voice, &root.join("Drone"), "b.wav");
    copy_fixture(&fixtures.clip1, &root, ".hidden.mp4");
    copy_fixture(
        &fixtures.clip1,
        &root.join("Player.app/Contents"),
        "inside.mp4",
    );
    std::fs::write(root.join("notes.txt"), b"not media").expect("notes");

    let mut editor = Editor::empty();
    let outcome = editor.import_folder(&root);
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(outcome.folders.len(), 1, "one linked folder");
    let folder = &outcome.folders[0];
    assert_eq!(folder.path, path_text(&root));
    assert!(outcome.empty_folders.is_empty());
    let project = editor.project();
    assert_eq!(
        project.folders.as_ref().map(Vec::len),
        Some(1),
        "the folder is in Project.folders"
    );
    // a.mp4 and Drone/b.wav come in — the hidden file and the app bundle's
    // contents are never looked at, and the note is not media.
    assert!(
        project
            .assets
            .iter()
            .any(|asset| asset.path == path_text(&root.join("a.mp4")))
    );
    assert!(
        project
            .assets
            .iter()
            .any(|asset| asset.path == path_text(&root.join("Drone/b.wav")))
    );
    assert!(
        !project
            .assets
            .iter()
            .any(|asset| asset.path.contains(".hidden") || asset.path.contains("Player.app")),
        "hidden files and packages are skipped: {:?}",
        project
            .assets
            .iter()
            .map(|a| a.path.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(labels(&editor).last().map(String::as_str), Some("Import"));

    // Undo takes the linked folder and its items out together (one step);
    // redo puts them back.
    let before = editor.project().clone();
    assert!(editor.undo());
    assert!(editor.project().folders.is_none());
    assert!(editor.project().assets.is_empty());
    assert!(editor.redo());
    assert_eq!(editor.project(), &before);

    // Importing a folder inside the linked one adds its new files without
    // linking it again.
    let sub = root.join("Drone");
    copy_fixture(&fixtures.clip2, &sub, "c.mp4");
    let nested = editor.import_folder(&sub);
    assert!(nested.folders.is_empty(), "inside a linked folder");
    assert_eq!(editor.project().folders.as_ref().map(Vec::len), Some(1));
    assert!(
        editor
            .project()
            .assets
            .iter()
            .any(|asset| asset.path == path_text(&sub.join("c.mp4")))
    );
    // Importing it again changes nothing and records no step.
    let steps = labels(&editor).len();
    let again = editor.import_folder(&sub);
    assert!(again.failed.is_empty());
    assert_eq!(labels(&editor).len(), steps);

    // A folder that holds a linked folder takes it over: one linked folder.
    let mut editor = Editor::empty();
    let child = editor.import_folder(&sub);
    assert_eq!(child.folders.len(), 1);
    assert_eq!(child.folders[0].path, path_text(&sub));
    let parent = editor.import_folder(&root);
    assert_eq!(parent.folders.len(), 1);
    assert_eq!(parent.folders[0].path, path_text(&root));
    let folders = editor.project().folders.as_ref().expect("folders");
    assert_eq!(folders.len(), 1, "the nested linked folder is merged in");
    assert_eq!(folders[0].path, path_text(&root));
    // Every media file under it is in the library now (a.mp4, b.wav, c.mp4,
    // and the image-named file whose bytes are not an image is reported).
    assert!(names(&editor).contains(&"a".to_string()));
    assert!(names(&editor).contains(&"b".to_string()));
    assert!(names(&editor).contains(&"c".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn importing_an_empty_folder_reports_it_and_links_nothing() {
    let Some(_fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("empty-folder");
    let empty = dir.join("Empty");
    std::fs::create_dir_all(&empty).expect("empty dir");
    let hidden_only = dir.join("HiddenOnly");
    std::fs::create_dir_all(&hidden_only).expect("hidden dir");
    std::fs::write(hidden_only.join(".secret.mov"), b"x").expect("hidden");
    let mut editor = Editor::empty();
    let outcome = editor.import_folder(&empty);
    assert!(outcome.folders.is_empty());
    assert_eq!(outcome.empty_folders, [path_text(&empty)]);
    assert!(editor.project().folders.is_none());
    assert!(editor.project().assets.is_empty());
    assert!(!editor.is_dirty(), "an empty folder changes nothing");
    assert_eq!(labels(&editor).len(), 0);

    let hidden = editor.import_folder(&hidden_only);
    assert!(hidden.folders.is_empty());
    assert_eq!(hidden.empty_folders, [path_text(&hidden_only)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_package_folder_is_not_linked() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("package-import");
    let app = dir.join("Player.app");
    copy_fixture(&fixtures.clip1, &app.join("Contents"), "inside.mp4");
    let mut editor = Editor::empty();
    // Handed in as a path, a package is treated as a file (the original
    // checks `isPackage` before linking a folder), so the probe refuses it
    // and nothing is linked.
    let outcome = editor.import(std::slice::from_ref(&app));
    assert!(outcome.folders.is_empty());
    assert_eq!(outcome.failed.len(), 1, "{:?}", outcome.failed);
    assert_eq!(outcome.failed[0].0, app.clone());
    assert!(editor.project().folders.is_none());
    assert!(editor.project().assets.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reload_folder_brings_in_new_files_and_drops_deleted_unused_ones() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("reload-folder");
    let folder = dir.join("B-roll");
    let a = copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    assert!(imported.failed.is_empty());
    let a_id = *imported.added.first().expect("a imported");
    editor
        .append_to_timeline(&[a_id], Default::default())
        .expect("clip uses a");
    assert_eq!(editor.project().clips.len(), 2, "video and its sound");

    // A new file in the folder comes in on Reload Folder from Disk.
    let b = copy_fixture(&fixtures.clip2, &folder, "b.mp4");
    let steps = labels(&editor).len();
    let outcome = editor.reload_folder(&path_text(&folder)).expect("reload");
    assert_eq!(outcome.sync.added, 1);
    assert!(outcome.sync.changed, "the new file changed the document");
    assert!(outcome.sync.new_assets.len() == 1);
    assert_eq!(labels(&editor).len(), steps + 1, "one undo step");
    assert_eq!(
        labels(&editor).last().map(String::as_str),
        Some("Reload Folder")
    );
    let b_id = editor
        .project()
        .assets
        .iter()
        .find(|asset| asset.path == path_text(&b))
        .expect("b is in the library")
        .id;
    assert_eq!(outcome.reload.reloaded, 2, "a and b probed again");
    assert!(outcome.reload.failed.is_empty());

    // Deleting an unused file from disk drops it from the library; the
    // timeline clip's file stays (used items are kept, shown offline).
    std::fs::remove_file(&b).expect("delete b");
    std::fs::remove_file(&a).expect("delete a");
    let outcome = editor.reload_folder(&path_text(&folder)).expect("reload");
    assert_eq!(outcome.sync.removed, 1, "only the unused b leaves");
    assert!(editor.project().asset(b_id).is_none());
    assert!(editor.project().asset(a_id).is_some(), "a is used");
    assert_eq!(editor.project().clips.len(), 2, "a's clips stay");

    // Hidden entries (removed from a linked folder by hand) do not come
    // back on reload.
    std::fs::remove_file(&a).ok();
    // Bring back a file that is hidden: write a new valid file then hide it
    // through the library's delete (which records hiddenMedia).
    let c = copy_fixture(&fixtures.clip2, &folder, "c.mp4");
    let reloaded = editor.reload_folder(&path_text(&folder)).expect("reload");
    assert!(reloaded.sync.added >= 1);
    let c_id = editor
        .project()
        .assets
        .iter()
        .find(|asset| asset.path == path_text(&c))
        .expect("c")
        .id;
    editor.remove_assets(&[c_id]).expect("hide c");
    assert!(
        editor
            .project()
            .hidden_media
            .as_ref()
            .is_some_and(|hidden| hidden.contains(&path_text(&c)))
    );
    let outcome = editor.reload_folder(&path_text(&folder)).expect("reload");
    assert_eq!(outcome.sync.added, 0, "hidden files stay out");
    assert!(editor.project().asset(c_id).is_none());

    // Importing the folder again on purpose brings everything back.
    let again = editor.import_folder(&folder);
    assert!(
        again.added.iter().any(|id| editor
            .project()
            .asset(*id)
            .is_some_and(|a| a.path == path_text(&c))),
        "re-importing the folder un-hides its files"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reload_folder_adopts_a_same_name_replacement_in_another_format() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    // Two same-name files in other formats: not the one obvious match, so
    // nothing is adopted (both come in as new items instead).
    let dir = case_dir("adopt-ambiguous");
    let folder = dir.join("B-roll");
    let old = copy_fixture(&fixtures.clip3, &folder, "beach.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    let id = *imported.added.first().expect("imported");
    editor
        .append_to_timeline(&[id], Default::default())
        .expect("clip");
    std::fs::remove_file(&old).expect("delete old");
    copy_fixture(&fixtures.clip1, &folder, "beach.mov");
    copy_fixture(&fixtures.clip2, &folder, "beach.mkv");
    let outcome = editor.sync_folders();
    assert_eq!(outcome.replaced, 0, "ambiguous: two candidates");
    assert_eq!(
        outcome.added, 2,
        "both new files come in as their own items"
    );
    assert_eq!(
        editor.project().asset(id).map(|a| a.path.clone()),
        Some(path_text(&old)),
        "the missing item keeps its place"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // One same-name file in another format: the missing item takes it,
    // keeping its id and name, and its clip is fitted to the shorter file.
    let dir = case_dir("adopt-unique");
    let folder = dir.join("B-roll");
    let old = copy_fixture(&fixtures.clip3, &folder, "beach.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    let id = *imported.added.first().expect("imported");
    editor
        .append_to_timeline(&[id], Default::default())
        .expect("clip");
    assert!((editor.project().clips[0].duration - 6.0).abs() < 0.2);
    std::fs::remove_file(&old).expect("delete old");
    copy_fixture(&fixtures.clip1, &folder, "beach.mov");
    let outcome = editor.sync_folders();
    assert_eq!(outcome.replaced, 1, "{outcome:?}");
    assert_eq!(outcome.added, 0, "the replacement is not a second item");
    let asset = editor.project().asset(id).expect("same id");
    assert_eq!(asset.path, path_text(&folder.join("beach.mov")));
    assert_eq!(asset.name, "beach");
    assert!(asset.relative_path.is_none());
    let clip = editor.project().clips[0].clone();
    assert!(
        clip.duration <= 4.0 + 0.05,
        "clip fitted to the shorter replacement: {}",
        clip.duration
    );
    assert!(editor.undo(), "sync is one undo step");
    assert!(
        editor
            .project()
            .asset(id)
            .unwrap()
            .path
            .ends_with("beach.mp4")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_folders_at_open_adds_new_files_and_removes_deleted_unused_ones() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("open-sync");
    let folder = dir.join("B-roll");
    let a = copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let b = copy_fixture(&fixtures.clip2, &folder, "b.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    assert_eq!(imported.added.len(), 2);
    let a_id = editor
        .project()
        .assets
        .iter()
        .find(|asset| asset.path == path_text(&a))
        .unwrap()
        .id;
    editor
        .append_to_timeline(&[a_id], Default::default())
        .expect("clip uses a");
    let room = dir.join("cut.room");
    editor.save(&room).expect("save");
    drop(editor);

    // While closed: b is deleted (unused), a is deleted (used), c is added.
    std::fs::remove_file(&b).expect("delete b");
    std::fs::remove_file(&a).expect("delete a");
    let c = copy_fixture(&fixtures.voice, &folder, "c.wav");

    let opened = Editor::open(&room).expect("open");
    let project = opened.project();
    assert!(
        project
            .assets
            .iter()
            .all(|asset| asset.path != path_text(&b)),
        "the unused deleted file left the library"
    );
    assert!(
        project.asset(a_id).is_some(),
        "the used file stays, shown offline"
    );
    assert!(
        project
            .assets
            .iter()
            .any(|asset| asset.path == path_text(&c)),
        "the new file came in when the project opened"
    );
    assert_eq!(opened.title(), "cut");
    assert!(
        opened.history().labels().count() == 0,
        "the sync at open is not an undo step"
    );
    assert!(
        opened.is_dirty(),
        "the library changed from the saved document"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hidden_subfolders_and_unreadable_files_stay_out_of_a_sync() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("sync-hidden");
    let folder = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    copy_fixture(&fixtures.clip2, &folder.join("Drone"), "b.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    assert_eq!(imported.added.len(), 2);
    // Removing the subfolder hides it (not a linked root).
    editor
        .remove_folder(&path_text(&folder.join("Drone")))
        .expect("hide subfolder");
    copy_fixture(&fixtures.clip1, &folder.join("Drone"), "new.mp4");
    // A broken file and a hidden file beside the linked root.
    std::fs::write(folder.join("broken.mp4"), b"not media").expect("broken");
    copy_fixture(&fixtures.clip1, &folder, ".hidden.mp4");

    let outcome = editor.sync_folders();
    assert_eq!(
        outcome.added, 0,
        "hidden subfolder and hidden file stay out"
    );
    assert_eq!(outcome.failed.len(), 1, "{:?}", outcome.failed);
    assert_eq!(
        outcome.failed[0].0,
        PathBuf::from(path_text(&folder.join("broken.mp4")))
    );
    // The unreadable file is remembered: a second sync does not try it
    // again (original `EditorModel.unreadable`).
    let again = editor.sync_folders();
    assert_eq!(again.failed.len(), 0);
    assert!(!again.changed);

    // Un-hiding the subfolder by importing it brings its files in.
    let sub = editor.import_folder(&folder.join("Drone"));
    assert!(sub.failed.is_empty());
    assert!(
        editor
            .project()
            .assets
            .iter()
            .any(|asset| asset.path == path_text(&folder.join("Drone/new.mp4")))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn sync_folders_follows_a_renamed_file_by_bookmark() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("bookmark-rename");
    let folder = dir.join("B-roll");
    let before = copy_fixture(&fixtures.clip1, &folder, "clip.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    let id = *imported.added.first().expect("imported");
    editor
        .append_to_timeline(&[id], Default::default())
        .expect("clip");
    std::fs::rename(&before, folder.join("renamed.mp4")).expect("rename");
    let outcome = editor.sync_folders();
    assert_eq!(outcome.assets_relocated, 1, "{outcome:?}");
    assert_eq!(
        editor.project().assets.len(),
        1,
        "the renamed file is the same item, not a new one"
    );
    let asset = editor.project().asset(id).expect("same id");
    assert_eq!(asset.path, path_text(&folder.join("renamed.mp4")));
    assert_eq!(asset.name, "renamed", "the default name follows the rename");
    assert_eq!(editor.project().clips.len(), 2, "the clip follows the item");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn locating_a_folder_moves_its_items_and_restamps_relative_paths() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("locate-folder");
    let old = dir.join("Old");
    copy_fixture(&fixtures.clip1, &old, "a.mp4");
    copy_fixture(&fixtures.voice, &old.join("Drone"), "b.wav");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&old);
    assert_eq!(imported.added.len(), 2);
    let a_id = editor
        .project()
        .assets
        .iter()
        .find(|asset| asset.path.ends_with("/Old/a.mp4"))
        .expect("a")
        .id;
    let b_id = editor
        .project()
        .assets
        .iter()
        .find(|asset| asset.path.ends_with("/Old/Drone/b.wav"))
        .expect("b")
        .id;
    // b is taken out of the folder by hand: its path is left out
    // (`hiddenMedia`) and must follow the folder when it is located.
    editor.remove_assets(&[b_id]).expect("hide b");
    editor
        .append_to_timeline(&[a_id], Default::default())
        .expect("clip");
    let room = dir.join("cut.room");
    editor.save(&room).expect("save");
    assert_eq!(
        editor
            .project()
            .assets
            .iter()
            .find(|asset| asset.id == a_id)
            .unwrap()
            .relative_path
            .as_deref(),
        Some("Old/a.mp4")
    );
    let before = editor.project().clone();

    // The folder moves on disk; a new file sits in it.
    let new = dir.join("New");
    std::fs::rename(&old, &new).expect("move folder");
    copy_fixture(&fixtures.clip2, &new, "c.mp4");

    // A path that is not a folder is refused and changes nothing.
    let error = editor
        .locate_folder(&path_text(&old), &dir.join("does-not-exist"))
        .expect_err("not a folder");
    assert!(error.to_string().contains("not a folder"), "{error}");
    assert_eq!(editor.project(), &before);

    let outcome = editor
        .locate_folder(&path_text(&old), &new)
        .expect("locate");
    assert!(outcome.changed);
    let project = editor.project();
    let folders = project.folders.as_ref().expect("folder");
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].path, path_text(&new));
    assert_eq!(folders[0].relative_path.as_deref(), Some("New"));
    let a = project.asset(a_id).expect("a keeps its id");
    assert_eq!(a.path, path_text(&new.join("a.mp4")));
    assert_eq!(a.relative_path.as_deref(), Some("New/a.mp4"));
    assert!(
        project
            .assets
            .iter()
            .any(|asset| asset.path.ends_with("/New/c.mp4"))
    );
    assert!(
        !project
            .assets
            .iter()
            .any(|asset| asset.path.ends_with("/b.wav")),
        "the hidden file stays out of the library"
    );
    assert_eq!(
        project.hidden_media,
        Some(vec![path_text(&new.join("Drone/b.wav"))]),
        "hiddenMedia follows the moved folder"
    );
    assert_eq!(project.clips.len(), 2, "the clip still points at a");
    assert_eq!(
        labels(&editor).last().map(String::as_str),
        Some("Locate Folder")
    );

    // One undo step goes back to the old path.
    assert!(editor.undo());
    assert_eq!(editor.project(), &before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_folders_link_and_unhide_rules_hold_through_import() {
    // Importing a file that was hidden inside a linked folder brings it back
    // (original: a file brought in by hand is no longer left out).
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("unhide-import");
    let folder = dir.join("B-roll");
    let a = copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    copy_fixture(&fixtures.clip2, &folder, "b.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    assert_eq!(imported.added.len(), 2);
    let id = editor
        .project()
        .assets
        .iter()
        .find(|asset| asset.path == path_text(&a))
        .expect("a")
        .id;
    editor.remove_assets(&[id]).expect("hide a");
    assert_eq!(editor.project().assets.len(), 1);
    assert_eq!(
        editor.project().hidden_media,
        Some(vec![path_text(&a)]),
        "the removed file is left out of the linked folder"
    );
    let outcome = editor.import(std::slice::from_ref(&a));
    assert!(outcome.failed.is_empty());
    assert_eq!(outcome.added.len(), 1);
    assert!(editor.project().asset(outcome.added[0]).is_some());
    assert!(
        editor.project().hidden_media.is_none(),
        "the hidden entry is dropped"
    );
    assert_eq!(editor.project().folders.as_ref().map(Vec::len), Some(1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn importing_a_parent_and_its_child_together_does_not_call_the_child_empty() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("parent-child-import");
    let parent = dir.join("B-roll");
    let child = parent.join("Drone");
    copy_fixture(&fixtures.clip1, &parent, "a.mp4");
    copy_fixture(&fixtures.voice, &child, "b.wav");
    let empty = dir.join("Empty");
    std::fs::create_dir_all(&empty).expect("empty");
    let mut editor = Editor::empty();
    // Child before parent (the order that used to merge the child away and
    // then report it as having no media), plus a genuinely empty folder.
    let outcome = editor.import(&[child.clone(), parent.clone(), empty.clone()]);
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(
        outcome.empty_folders,
        [path_text(&empty)],
        "only the truly empty folder is reported"
    );
    let folders = editor.project().folders.as_ref().expect("folders");
    assert_eq!(folders.len(), 1, "the child merged into the parent");
    assert_eq!(folders[0].path, path_text(&parent));
    assert_eq!(editor.project().assets.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reimporting_a_changed_file_refreshes_its_metadata_in_the_same_step() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("reimport-changed");
    let media = copy_fixture(&fixtures.clip1, &dir, "clip.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import(std::slice::from_ref(&media));
    let id = *imported.added.first().expect("imported");
    let asset = editor.project().asset(id).expect("asset");
    assert!((asset.duration - 4.0).abs() < 0.2, "{}", asset.duration);
    assert_eq!(labels(&editor), ["Import"]);

    // The file is replaced by a 6 s clip of the same kind.
    std::fs::copy(&fixtures.clip3, &media).expect("replace file");
    let again = editor.import(std::slice::from_ref(&media));
    assert_eq!(again.added, [id], "same library item");
    assert!(again.failed.is_empty());
    let asset = editor.project().asset(id).expect("asset");
    assert!(
        (asset.duration - 6.0).abs() < 0.2,
        "metadata refreshed from the changed file: {}",
        asset.duration
    );
    assert_eq!(
        labels(&editor),
        ["Import", "Import"],
        "the refresh is part of the import step"
    );
    // One undo brings the old metadata back.
    assert!(editor.undo());
    let asset = editor.project().asset(id).expect("asset");
    assert!((asset.duration - 4.0).abs() < 0.2, "{}", asset.duration);

    // Unchanged file: re-importing changes nothing and records no step.
    let steps = labels(&editor).len();
    let unchanged = editor.import(std::slice::from_ref(&media));
    assert_eq!(unchanged.added, [id]);
    assert_eq!(labels(&editor).len(), steps);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reimporting_a_returned_file_refreshes_it_after_it_came_back_changed() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("reimport-offline-back");
    let media = copy_fixture(&fixtures.clip1, &dir, "clip.mp4");
    let mut editor = Editor::empty();
    let id = *editor
        .import(std::slice::from_ref(&media))
        .added
        .first()
        .unwrap();
    std::fs::remove_file(&media).expect("file goes away");
    // While it is gone the item is still returned, unchanged.
    let offline = editor.import(std::slice::from_ref(&media));
    assert_eq!(offline.added, [id]);
    assert!((editor.project().asset(id).unwrap().duration - 4.0).abs() < 0.2);
    // It comes back as another (longer) clip: the returned item is probed
    // again and refreshed.
    std::fs::copy(&fixtures.clip3, &media).expect("restore file");
    let returned = editor.import(std::slice::from_ref(&media));
    assert_eq!(returned.added, [id]);
    let asset = editor.project().asset(id).expect("asset");
    assert!(
        (asset.duration - 6.0).abs() < 0.2,
        "metadata refreshed when the file came back changed: {}",
        asset.duration
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn locate_refuses_an_unknown_still_present_linked_or_occupied_folder() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("locate-guards");
    let old = dir.join("Old");
    let other = dir.join("Other");
    copy_fixture(&fixtures.clip1, &old, "a.mp4");
    copy_fixture(&fixtures.voice, &other, "o.wav");
    let mut editor = Editor::empty();
    editor.import(&[old.clone(), other.clone()]);
    assert_eq!(editor.project().folders.as_ref().map(Vec::len), Some(2));

    let error = editor
        .locate_folder("/no/such/linked-folder", &dir)
        .expect_err("unknown folder");
    assert!(
        error.to_string().contains("is not a linked folder"),
        "{error}"
    );

    let target = dir.join("Target");
    std::fs::create_dir_all(&target).expect("target");
    // A linked folder that is still on disk cannot be located.
    let error = editor
        .locate_folder(&path_text(&other), &target)
        .expect_err("not missing");
    assert!(
        error.to_string().contains("is not a missing folder"),
        "{error}"
    );

    // The old folder moves on disk: now it is missing and can be located.
    let moved = dir.join("Moved");
    std::fs::rename(&old, &moved).expect("move old");
    // ... but not onto another linked folder's path.
    let error = editor
        .locate_folder(&path_text(&old), &other)
        .expect_err("already linked");
    assert!(
        error.to_string().contains("is already a linked folder"),
        "{error}"
    );
    // ... and not onto a folder holding media of the project.
    let occupied = dir.join("Occupied");
    std::fs::create_dir_all(&occupied).expect("occupied");
    let loose = copy_fixture(&fixtures.clip2, &occupied, "loose.mp4");
    let loose_import = editor.import(std::slice::from_ref(&loose));
    assert!(loose_import.failed.is_empty());
    let error = editor
        .locate_folder(&path_text(&old), &occupied)
        .expect_err("media already there");
    assert!(error.to_string().contains("already holds media"), "{error}");
    // Nothing changed in those refused attempts.
    let folders = editor.project().folders.as_ref().expect("folders");
    assert!(folders.iter().any(|folder| folder.path == path_text(&old)));
    // The valid target still works.
    let outcome = editor
        .locate_folder(&path_text(&old), &moved)
        .expect("locate");
    assert!(outcome.changed);
    let folders = editor.project().folders.as_ref().expect("folders");
    assert!(
        folders
            .iter()
            .any(|folder| folder.path == path_text(&moved))
    );
    assert!(
        !folders.iter().any(|folder| folder.path == path_text(&old)),
        "the folder moved to its new path"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sync_changed_flag_follows_the_document() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("sync-changed-flag");
    let folder = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    assert_eq!(imported.added.len(), 1);
    let quiet = editor.sync_folders();
    assert!(!quiet.changed, "nothing changed on disk");
    let b = copy_fixture(&fixtures.clip2, &folder, "b.mp4");
    let added = editor.sync_folders();
    assert!(added.changed, "a new file came in");
    assert_eq!(added.added, 1);
    std::fs::remove_file(&b).expect("delete b");
    let removed = editor.sync_folders();
    assert!(removed.changed, "the deleted file left the library");
    assert_eq!(removed.removed, 1);
    let quiet = editor.sync_folders();
    assert!(!quiet.changed);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn sync_follows_a_rename_under_the_tmp_spelling() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = std::path::PathBuf::from("/tmp").join(format!(
        "editroom-folders8-tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("B-roll");
    let before = copy_fixture(&fixtures.clip1, &folder, "clip.mp4");
    let folder_text = path_text(&folder);
    assert!(folder_text.starts_with("/tmp/"), "{folder_text}");
    let mut editor = Editor::empty();
    let imported = editor.import_folder(&folder);
    let id = *imported.added.first().expect("imported");
    std::fs::rename(&before, folder.join("renamed.mp4")).expect("rename");
    let outcome = editor.sync_folders();
    assert_eq!(outcome.assets_relocated, 1, "{outcome:?}");
    let asset = editor.project().asset(id).expect("same item");
    assert_eq!(asset.path, path_text(&folder.join("renamed.mp4")));
    assert!(
        !asset.path.starts_with("/private/"),
        "the resolved path keeps the /tmp spelling: {}",
        asset.path
    );
    assert!(
        editroom_project::Folder::contains(&folder_text, &asset.path),
        "the item still sits inside its linked folder: {}",
        asset.path
    );
    assert_eq!(
        editor.project().folders.as_ref().unwrap()[0].path,
        folder_text
    );
    assert_eq!(editor.project().assets.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scan_import_plan_skips_known_items_and_reports_probe_failures() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("scan-import-plan");
    let folder = dir.join("B-roll");
    let a = copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let broken = copy_fixture(&fixtures.broken, &folder, "broken.mp4");
    let loose = copy_fixture(&fixtures.voice, &dir, "loose.wav");
    let missing = dir.join("missing.mp4");
    let known: std::collections::HashSet<String> = [path_text(&a)].into_iter().collect();
    let plan = editroom_editor::scan_import_paths(
        &[folder.clone(), loose.clone(), missing.clone()],
        &known,
    );
    assert_eq!(plan.folders.len(), 1);
    assert_eq!(plan.folders[0].path, path_text(&folder));
    assert_eq!(plan.folders[0].files, [path_text(&a), path_text(&broken)]);
    assert_eq!(plan.direct_files.len(), 2);
    assert!(
        plan.assets
            .iter()
            .all(|asset| asset.path == path_text(&loose)),
        "the known file is not probed again; the loose wav is"
    );
    assert_eq!(plan.assets.len(), 1);
    let failed_paths: Vec<String> = plan
        .failed
        .iter()
        .map(|(path, _)| path_text(path))
        .collect();
    assert!(
        failed_paths.contains(&path_text(&broken)),
        "{failed_paths:?}"
    );
    assert!(
        failed_paths.contains(&path_text(&missing)),
        "{failed_paths:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn folder_job_plan_and_apply_match_the_synchronous_methods() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("plan-apply");
    let folder = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let mut sync_editor = Editor::empty();
    sync_editor.import_folder(&folder);
    let mut plan_editor = Editor::empty();
    plan_editor.import_folder(&folder);
    // A new file and a broken one appear in the folder.
    copy_fixture(&fixtures.clip2, &folder, "b.mp4");
    std::fs::write(folder.join("broken.mp4"), b"not media").expect("broken");

    // Synchronous path.
    let sync_outcome = sync_editor
        .reload_folder(&path_text(&folder))
        .expect("reload");
    // Worker-shaped path: plan from a context snapshot, apply on the UI thread.
    let context = plan_editor.folder_job_context();
    let plan = context
        .plan(&editroom_editor::FolderJob::Reload {
            folder: path_text(&folder),
        })
        .expect("plan");
    let applied = plan_editor.apply_folder_plan(plan).expect("apply");
    let editroom_editor::FolderApplied::Reload(plan_outcome) = applied else {
        panic!("a reload plan applies as a reload");
    };
    assert_eq!(plan_outcome.reload.reloaded, sync_outcome.reload.reloaded);
    assert_eq!(plan_outcome.sync.added, sync_outcome.sync.added);
    assert_eq!(plan_outcome.sync.changed, sync_outcome.sync.changed);
    assert_eq!(
        plan_outcome.sync.failed.len(),
        sync_outcome.sync.failed.len(),
        "the broken file is a warning in both paths"
    );
    assert_eq!(plan_outcome.sync.failed.len(), 1);
    // Same library and folders (the newly probed item gets its own random
    // id in each editor, so compare what the document holds by path).
    let signature = |editor: &Editor| {
        let mut assets: Vec<(String, String, u64, bool)> = editor
            .project()
            .assets
            .iter()
            .map(|asset| {
                (
                    asset.path.clone(),
                    asset.name.clone(),
                    asset.duration.to_bits(),
                    asset.bookmark.is_some(),
                )
            })
            .collect();
        assets.sort();
        let folders: Vec<String> = editor
            .project()
            .folders
            .as_ref()
            .map(|list| list.iter().map(|folder| folder.path.clone()).collect())
            .unwrap_or_default();
        (assets, folders, editor.project().hidden_media.clone())
    };
    assert_eq!(signature(&plan_editor), signature(&sync_editor));
    assert_eq!(
        plan_editor.history().labels().last(),
        Some("Reload Folder"),
        "the applied plan is one undo step"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_planned_sync_does_not_add_or_move_files_after_their_folder_is_removed() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("sync-plan-removed-folder");
    let folder = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let mut editor = Editor::empty();
    editor.import_folder(&folder);
    // A new file appears; the worker plans the sync and finds it.
    copy_fixture(&fixtures.clip2, &folder, "b.mp4");
    let context = editor.folder_job_context();
    let plan = context
        .plan(&editroom_editor::FolderJob::Sync)
        .expect("plan");
    // The user deletes the folder from the project before the plan applies.
    editor
        .remove_folder(&path_text(&folder))
        .expect("remove folder");
    assert!(editor.project().assets.is_empty());
    let applied = editor.apply_folder_plan(plan).expect("apply");
    let editroom_editor::FolderApplied::Sync(outcome) = applied else {
        panic!("a sync plan applies as a sync");
    };
    assert_eq!(outcome.added, 0, "no file comes back as a loose item");
    assert!(outcome.new_assets.is_empty());
    assert!(
        editor.project().assets.is_empty(),
        "the removed folder's files stay out of the library"
    );
    assert!(editor.project().folders.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_planned_folder_move_is_skipped_when_the_folder_was_removed_meanwhile() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("sync-plan-removed-move");
    let folder = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let mut editor = Editor::empty();
    editor.import_folder(&folder);
    let new = dir.join("Moved");
    std::fs::rename(&folder, &new).expect("move folder");
    let context = editor.folder_job_context();
    let plan = context
        .plan(&editroom_editor::FolderJob::Sync)
        .expect("plan");
    editor
        .remove_folder(&path_text(&folder))
        .expect("remove folder");
    let applied = editor.apply_folder_plan(plan).expect("apply");
    let editroom_editor::FolderApplied::Sync(outcome) = applied else {
        panic!("a sync plan applies as a sync");
    };
    assert_eq!(outcome.folders_relocated, 0);
    assert!(editor.project().folders.is_none());
    assert!(editor.project().assets.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_noop_sync_plan_does_not_split_an_open_live_edit() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("noop-sync-live-edit");
    let folder = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let mut editor = Editor::empty();
    editor.import_folder(&folder);
    // A live edit is open (marker rename): its first half is not yet an
    // undo step.
    let marker = editor.add_marker(1.0, "Cue").expect("marker");
    let id = marker.id;
    editor.rename_marker(id, "One");
    assert_eq!(labels(&editor), ["Import", "Add Marker"]);
    // Nothing changed on disk: the worker's Sync plan is empty. Applying it
    // must leave the open session alone (the original commits the live edit
    // only when the synced project differs, EditorModel.swift:1781–1782).
    let context = editor.folder_job_context();
    let plan = context
        .plan(&editroom_editor::FolderJob::Sync)
        .expect("plan");
    let applied = editor.apply_folder_plan(plan).expect("apply");
    let editroom_editor::FolderApplied::Sync(outcome) = applied else {
        panic!("a sync plan applies as a sync");
    };
    assert!(!outcome.changed, "nothing changed on disk");
    assert_eq!(
        labels(&editor),
        ["Import", "Add Marker"],
        "no new undo step"
    );
    // The session is still open: a second rename joins it, and the whole
    // session commits as ONE step.
    editor.rename_marker(id, "Two");
    editor.end_live_edit();
    assert_eq!(labels(&editor), ["Import", "Add Marker", "Rename Marker"]);
    assert!(editor.undo());
    assert_eq!(
        editor.project().markers()[0].name,
        "Cue",
        "one undo goes back before the whole live session"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_changing_sync_plan_commits_an_open_live_edit_as_its_own_earlier_step() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("changing-sync-live-edit");
    let folder = dir.join("B-roll");
    copy_fixture(&fixtures.clip1, &folder, "a.mp4");
    let mut editor = Editor::empty();
    editor.import_folder(&folder);
    let marker = editor.add_marker(1.0, "Cue").expect("marker");
    let id = marker.id;
    editor.rename_marker(id, "One");
    // A new file appears while the live edit is open: the sync does change
    // the document, so the live edit is settled as its own earlier step and
    // the sync change is the next one (the original's `mutate`).
    copy_fixture(&fixtures.clip2, &folder, "b.mp4");
    let context = editor.folder_job_context();
    let plan = context
        .plan(&editroom_editor::FolderJob::Sync)
        .expect("plan");
    let applied = editor.apply_folder_plan(plan).expect("apply");
    let editroom_editor::FolderApplied::Sync(outcome) = applied else {
        panic!("a sync plan applies as a sync");
    };
    assert!(outcome.changed, "the new file came in");
    assert_eq!(outcome.added, 1);
    assert_eq!(
        labels(&editor),
        ["Import", "Add Marker", "Rename Marker", "Sync Folders"]
    );
    assert!(editor.undo(), "undo the sync change");
    assert_eq!(editor.project().assets.len(), 1);
    assert_eq!(
        editor.project().markers()[0].name,
        "One",
        "the live edit was committed as its own step"
    );
    assert!(editor.undo(), "undo the committed live edit");
    assert_eq!(editor.project().markers()[0].name, "Cue");
    let _ = std::fs::remove_dir_all(&dir);
}
