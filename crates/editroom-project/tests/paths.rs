//! Relative media paths: stamping on save and finding media again after the
//! project folder moved (original `Project.stampRelativePaths` /
//! `resolveMovedMedia`, `Project.swift:555–595`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use uuid::Uuid;

use editroom_project::{Clip, ClipKind, MediaAsset, MediaKind, Project};

/// A scratch folder inside CARGO_TARGET_DIR (external volume; /tmp is off
/// limits on this machine).
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("project-paths")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn media_asset(id: Uuid, path: &str) -> MediaAsset {
    MediaAsset {
        id,
        path: path.to_string(),
        relative_path: None,
        playable_path: None,
        name: "A".to_string(),
        kind: MediaKind::Video,
        duration: 10.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
        other: BTreeMap::new(),
    }
}

fn video_clip(track_id: Uuid, asset_id: Uuid) -> Clip {
    Clip {
        id: Uuid::new_v4(),
        track_id,
        kind: ClipKind::Video,
        asset_id: Some(asset_id),
        start: 0.0,
        duration: 2.0,
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        link_id: None,
        other: BTreeMap::new(),
    }
}

fn project_with_media() -> (Project, Uuid, Uuid) {
    let mut project = Project::new(1920, 1080, 30.0);
    let asset_id = Uuid::new_v4();
    let track_id = project.video_tracks[0].id;
    project
        .assets
        .push(media_asset(asset_id, "/Volumes/Any/place/media/a.mov"));
    project.clips.push(video_clip(track_id, asset_id));
    (project, asset_id, track_id)
}

#[test]
fn stamping_writes_the_path_relative_to_the_project_folder() {
    let (mut project, asset_id, _) = project_with_media();
    project.stamp_relative_paths("/Volumes/Any/place/Films");
    let asset = project.asset(asset_id).expect("asset");
    assert_eq!(
        asset.relative_path.as_deref(),
        Some("../media/a.mov"),
        "one level up from the project folder, then down into media/"
    );
    assert_eq!(
        asset.path, "/Volumes/Any/place/media/a.mov",
        "the absolute path is kept"
    );
}

#[test]
fn a_moved_project_folder_finds_its_media_again() {
    let root = scratch("moved");
    let home = root.join("home");
    let project_dir = home.join("Films").join("My Film");
    let media_dir = home.join("Films").join("media");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    std::fs::create_dir_all(&media_dir).expect("media dir");
    std::fs::write(media_dir.join("a.mov"), b"media").expect("media file");

    let (mut project, asset_id, _) = project_with_media();
    // Point the asset at the real media folder for this test.
    project.assets[0].path = media_dir.join("a.mov").to_string_lossy().to_string();

    let file = project_dir.join("movie.room");
    project.save(&file).expect("save");
    let saved = Project::load(&file).expect("load");
    assert_eq!(
        saved
            .asset(asset_id)
            .expect("asset")
            .relative_path
            .as_deref(),
        Some("../media/a.mov"),
        "save stamps the copy it writes"
    );

    // Move the whole tree somewhere else, media and all.
    let moved_home = root.join("backup").join("home");
    std::fs::create_dir_all(root.join("backup")).expect("backup dir");
    std::fs::rename(&home, &moved_home).expect("move the folder");
    assert!(!file.exists(), "the old path is gone");

    let mut reopened = Project::load(moved_home.join("Films").join("My Film").join("movie.room"))
        .expect("load from the new place");
    assert_eq!(
        reopened.asset(asset_id).expect("asset").path,
        media_dir.join("a.mov").to_string_lossy().to_string(),
        "the saved absolute path no longer holds"
    );
    let found = reopened.resolve_moved_media(moved_home.join("Films").join("My Film"));
    assert_eq!(found, 1);
    assert_eq!(
        reopened.asset(asset_id).expect("asset").path,
        moved_home
            .join("Films")
            .join("media")
            .join("a.mov")
            .to_string_lossy()
            .to_string(),
        "found beside the project in its new home"
    );
}

#[test]
fn a_linked_folder_that_moved_drags_its_files_along() {
    let root = scratch("folder");
    let project_dir = root.join("proj");
    let media_dir = root.join("media");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    std::fs::create_dir_all(&media_dir).expect("media dir");
    std::fs::write(media_dir.join("b.mov"), b"media").expect("media file");

    let (mut project, _, _) = project_with_media();
    project.assets[0].path = media_dir.join("b.mov").to_string_lossy().to_string();
    // A folder brought in whole, carried verbatim in `other`.
    project.other.insert(
        "folders".to_string(),
        serde_json::json!([
            {"id": Uuid::new_v4().to_string(), "path": media_dir.to_string_lossy().to_string()}
        ]),
    );
    // Stamp for the project folder, as save would.
    let mut stamped = project.clone();
    stamped.stamp_relative_paths(&project_dir);
    let file = project_dir.join("movie.room");
    stamped.save(&file).expect("save");
    let mut reopened = Project::load(&file).expect("load");
    assert_eq!(
        reopened.other["folders"][0]["relativePath"],
        serde_json::json!("../media"),
        "folders are stamped too"
    );

    // Move everything below `root` one level down.
    let new_root = root.join("deeper");
    std::fs::create_dir_all(&new_root).expect("deeper dir");
    std::fs::rename(&project_dir, new_root.join("proj")).expect("move project");
    std::fs::rename(&media_dir, new_root.join("media")).expect("move media");

    let found = reopened.resolve_moved_media(new_root.join("proj"));
    // The original counts only assets found through their own relativePath;
    // files dragged along by a moved folder were already re-pointed by
    // movePaths, so they don't count.
    assert_eq!(found, 0);
    assert_eq!(
        reopened.assets[0].path,
        new_root
            .join("media")
            .join("b.mov")
            .to_string_lossy()
            .to_string(),
        "the file's path follows the folder"
    );
    assert_eq!(
        reopened.other["folders"][0]["path"],
        serde_json::json!(new_root.join("media").to_string_lossy().to_string()),
        "the folder's own path moves too"
    );
}

#[test]
fn media_that_is_still_where_it_was_is_left_alone() {
    let root = scratch("untouched");
    let media_dir = root.join("media");
    std::fs::create_dir_all(&media_dir).expect("media dir");
    std::fs::write(media_dir.join("a.mov"), b"media").expect("media file");

    let (mut project, asset_id, _) = project_with_media();
    project.assets[0].path = media_dir.join("a.mov").to_string_lossy().to_string();
    project
        .assets
        .push(media_asset(Uuid::new_v4(), "/Volumes/Nowhere/gone.mov"));

    let found = project.resolve_moved_media(root.join("proj"));
    assert_eq!(
        found, 0,
        "the file that exists stays; the missing one has no relativePath yet"
    );
    assert_eq!(
        project.asset(asset_id).expect("asset").path,
        media_dir.join("a.mov").to_string_lossy().to_string()
    );
    // Give the missing one a relativePath pointing at nothing: still unfound.
    let gone = &mut project.assets[1];
    gone.relative_path = Some("../media/nope.mov".to_string());
    let found = project.resolve_moved_media(&root);
    assert_eq!(found, 0);
    assert_eq!(project.assets[1].path, "/Volumes/Nowhere/gone.mov");
}

#[test]
fn a_stamped_project_round_trips_through_a_file() {
    let root = scratch("roundtrip-file");
    let (project, _, _) = project_with_media();
    let file = root.join("movie.room");
    project.save(&file).expect("save");
    let loaded = Project::load(&file).expect("load");

    let mut expected = project.clone();
    expected.stamp_relative_paths(&root);
    // Through the same normalization a load applies (clip defaults filled in).
    let expected = Project::from_json(&expected.to_json().expect("json")).expect("re-read");
    assert_eq!(loaded, expected, "save = stamp + write");
    let relative = loaded.assets[0].relative_path.clone().expect("stamped");
    assert!(
        relative.starts_with("../") && relative.ends_with("Any/place/media/a.mov"),
        "relative to the file's own folder: {relative}"
    );
}
