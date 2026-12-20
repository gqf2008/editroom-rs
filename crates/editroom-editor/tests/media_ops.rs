//! Asset removal / reload and the track operations the library and track
//! header menus drive: remove_assets, remove_folder, reload_assets,
//! rename_track, remove_track, set_duck — each one undo step.

mod common;

use std::path::Path;

use editroom_editor::Editor;

use common::{case_dir, editor_with_sequence, fixtures};
use editroom_project::{
    AssetId, Clip, ClipKind, Folder, MediaAsset, MediaKind, Project, TrackKind,
};

fn labels(editor: &editroom_editor::Editor) -> Vec<String> {
    editor.history().labels().map(str::to_owned).collect()
}

fn copy(from: &Path, to: &Path) {
    std::fs::copy(from, to).expect("copy fixture");
}

#[test]
fn removing_an_asset_takes_its_clips_and_undo_brings_everything_back() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let mut editor = Editor::empty();
    let imported = editor.import(&[fixtures.clip1.clone(), fixtures.clip2.clone()]);
    assert!(imported.failed.is_empty());
    editor
        .append_to_timeline(&imported.added, Default::default())
        .expect("clips");
    let before = editor.project().clone();
    assert_eq!(before.clips.len(), 4, "two linked video+audio pairs");

    // Removing an asset with nothing to do is not an undo step.
    assert_eq!(editor.remove_assets(&[]).expect("no-op"), 0);
    assert_eq!(editor.history().labels().count(), 2, "import, add");

    let victim = imported.added[1];
    let removed = editor.remove_assets(&[victim]).expect("remove");
    assert_eq!(removed, 1);
    assert!(editor.project().asset(victim).is_none());
    assert_eq!(
        editor.project().clips.len(),
        2,
        "the video and its linked sound are gone together"
    );
    assert!(
        editor
            .project()
            .clips
            .iter()
            .all(|clip| clip.asset_id == Some(imported.added[0])),
        "only the other asset's clips remain"
    );
    assert_eq!(
        labels(&editor).last().map(String::as_str),
        Some("Delete Media")
    );
    assert!(editor.is_dirty());

    assert!(editor.undo());
    assert_eq!(editor.project(), &before, "undo restores assets and clips");
    assert!(editor.redo());
    assert_eq!(editor.project().clips.len(), 2);
    assert!(editor.undo());
}

#[test]
fn linked_folders_hide_removed_files_and_prune_when_empty() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let dir = case_dir("linked-folders");
    let linked = dir.join("B-roll");
    let sub = linked.join("Drone");
    std::fs::create_dir_all(&sub).expect("linked dirs");
    let a_path = linked.join("a.mov");
    let b_path = sub.join("b.mov");
    let c_path = linked.join("c.mov");
    let loose_path = dir.join("loose.mov");
    for path in [&a_path, &b_path, &c_path, &loose_path] {
        std::fs::write(path, b"media").expect("write media");
    }
    let asset = |id: AssetId, path: &Path, name: &str| MediaAsset {
        id,
        path: path.to_string_lossy().into_owned(),
        relative_path: None,
        playable_path: None,
        name: name.to_string(),
        kind: MediaKind::Video,
        duration: 4.0,
        width: 320,
        height: 180,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
        other: Default::default(),
    };
    let mut project = Project::new(1920, 1080, 30.0);
    let (a, b, c, loose) = (
        editroom_project::Marker::new(0.0, "").id,
        editroom_project::Marker::new(0.0, "").id,
        editroom_project::Marker::new(0.0, "").id,
        editroom_project::Marker::new(0.0, "").id,
    );
    project.assets = vec![
        asset(a, &a_path, "a"),
        asset(b, &b_path, "b"),
        asset(c, &c_path, "c"),
        asset(loose, &loose_path, "loose"),
    ];
    project.folders = Some(vec![Folder::new(linked.to_string_lossy())]);
    let v1 = project.video_tracks[0].id;
    for (id, start) in [(a, 0.0), (b, 4.0), (c, 8.0), (loose, 12.0)] {
        project.clips.push(Clip {
            id: editroom_project::Marker::new(0.0, "").id,
            track_id: v1,
            kind: ClipKind::Video,
            asset_id: Some(id),
            start,
            duration: 4.0,
            ..Clip::default()
        });
    }
    let room = dir.join("folders.room");
    project.save(&room).expect("save");
    let mut editor = editroom_editor::Editor::open(&room).expect("open");
    let before = editor.project().clone();

    // Removing a file inside the linked folder hides its path in the folder,
    // so a folder scan does not bring it back.
    editor.remove_assets(&[a]).expect("remove a");
    assert!(editor.project().asset(a).is_none());
    assert_eq!(
        editor.project().hidden_media,
        Some(vec![a_path.to_string_lossy().into_owned()])
    );
    assert_eq!(
        editor.project().folders.as_ref().map(Vec::len),
        Some(1),
        "the folder still holds b and c"
    );

    // Removing the loose file leaves no hidden entry for it.
    editor.remove_assets(&[loose]).expect("remove loose");
    assert!(editor.project().asset(loose).is_none());
    assert_eq!(
        editor.project().hidden_media,
        Some(vec![a_path.to_string_lossy().into_owned()])
    );

    // Deleting the subfolder hides it (it is not a linked root) and removes
    // everything in it.
    editor
        .remove_folder(&sub.to_string_lossy())
        .expect("remove sub");
    assert!(editor.project().asset(b).is_none());
    let hidden = editor.project().hidden_media.clone().unwrap_or_default();
    assert!(hidden.contains(&a_path.to_string_lossy().into_owned()));
    assert!(hidden.contains(&sub.to_string_lossy().into_owned()));
    assert_eq!(editor.project().folders.as_ref().map(Vec::len), Some(1));
    assert_eq!(editor.project().clips.len(), 1, "only c's clip remains");

    // Removing the last file in the linked folder lets the folder go, with
    // every hidden entry (they live in no remaining folder).
    editor.remove_assets(&[c]).expect("remove c");
    assert!(editor.project().folders.is_none());
    assert!(editor.project().hidden_media.is_none());
    assert!(editor.project().clips.is_empty());

    // The whole chain undoes back to the opened document.
    while editor.undo() {}
    assert_eq!(editor.project(), &before);
}

#[test]
fn reloading_assets_refreshes_metadata_and_fits_shorter_clips() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = case_dir("reload");
    let media = dir.join("reload.mp4");
    copy(&fixtures.clip1, &media);
    let mut editor = Editor::empty();
    let imported = editor.import(std::slice::from_ref(&media));
    assert!(imported.failed.is_empty(), "{:?}", imported.failed);
    let id = imported.added[0];
    editor
        .append_to_timeline(&[id], Default::default())
        .expect("append");
    let four = editor.project().asset(id).expect("asset").duration;
    assert!((four - 4.0).abs() < 0.2, "{four}");
    let original_clips = editor.project().clips.clone();

    // Same file: nothing changes, no undo step.
    let same = editor.reload_assets(&[id]);
    assert_eq!(same.reloaded, 1);
    assert!(same.failed.is_empty());
    assert!(editor.project().clips == original_clips);
    let steps = editor.history().labels().count();

    // Swap in the 6 s clip: metadata follows, clips keep their 4 s.
    copy(&fixtures.clip3, &media);
    let longer = editor.reload_assets(&[id]);
    assert_eq!(longer.reloaded, 1);
    assert!(longer.failed.is_empty());
    let six = editor.project().asset(id).expect("asset").duration;
    assert!((six - 6.0).abs() < 0.2, "{six}");
    assert_eq!(editor.project().clips, original_clips);
    assert_eq!(steps + 1, editor.history().labels().count());
    assert_eq!(
        labels(&editor).last().map(String::as_str),
        Some("Reload from Disk")
    );

    // Swap in a 2 s 160×90 clip: the clips (video and linked audio) are cut
    // to fit the shorter file.
    let ffmpeg = editroom_export::locate_ffmpeg().expect("ffmpeg");
    let short = dir.join("short.mp4");
    common::run(
        &ffmpeg,
        &[
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=500:sample_rate=48000",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "28",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "30",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-t",
            "2",
        ],
        &short,
    );
    copy(&short, &media);
    let shorter = editor.reload_assets(&[id]);
    assert_eq!(shorter.reloaded, 1);
    let asset = editor.project().asset(id).expect("asset");
    assert!((asset.duration - 2.0).abs() < 0.15, "{}", asset.duration);
    assert_eq!((asset.width, asset.height), (160, 90));
    assert_eq!(editor.project().clips.len(), 2, "both clips kept");
    for clip in &editor.project().clips {
        assert!(
            clip.duration <= 2.05 && clip.duration > 1.5,
            "clip cut to the shorter source: {}",
            clip.duration
        );
        assert!(
            (clip.end() - clip.duration).abs() < 1e-9,
            "trimmed at the tail"
        );
    }

    // Undo restores the 6 s asset and the 4 s clips in one step.
    assert!(editor.undo());
    let asset = editor.project().asset(id).expect("asset");
    assert!((asset.duration - 6.0).abs() < 0.2, "{}", asset.duration);
    assert_eq!(editor.project().clips, original_clips);

    // A garbage file fails and leaves the asset as it was.
    std::fs::write(&media, b"not a media file").expect("overwrite");
    let failed = editor.reload_assets(&[id]);
    assert_eq!(failed.reloaded, 0);
    assert_eq!(failed.failed.len(), 1);
    assert_eq!(failed.failed[0].0, id);
    assert!((editor.project().asset(id).expect("asset").duration - 6.0).abs() < 0.2);

    // A missing file is skipped silently (the original's fileExists guard).
    std::fs::remove_file(&media).expect("remove");
    let missing = editor.reload_assets(&[id]);
    assert_eq!(missing.reloaded, 0);
    assert!(missing.failed.is_empty());
}

#[test]
fn renaming_removing_and_ducking_tracks_are_undoable() {
    let mut editor = editor_with_sequence();
    let before = editor.project().clone();
    let v2 = editor.project().video_tracks[1].id;
    let a1 = editor.project().audio_tracks[0].id;
    let a2 = editor.project().audio_tracks[1].id;
    let track = |editor: &editroom_editor::Editor, kind: TrackKind, index: usize| {
        let project = editor.project();
        match kind {
            TrackKind::Video => project.video_tracks[index].clone(),
            TrackKind::Audio => project.audio_tracks[index].clone(),
        }
    };

    // Rename trims the name; an empty name clears it.
    editor.rename_track(v2, "  B-roll  ").expect("rename");
    assert_eq!(
        track(&editor, TrackKind::Video, 1).name.as_deref(),
        Some("B-roll")
    );
    editor.rename_track(v2, "   ").expect("clear");
    assert_eq!(track(&editor, TrackKind::Video, 1).name, None);
    assert!(editor.undo());
    assert_eq!(
        track(&editor, TrackKind::Video, 1).name.as_deref(),
        Some("B-roll")
    );
    assert!(editor.undo());
    assert_eq!(track(&editor, TrackKind::Video, 1).name, None);

    // Duck: turn A2 down under A1, with a custom amount.
    editor.set_duck(a2, Some(a1), Some(-18.0)).expect("duck");
    let t = track(&editor, TrackKind::Audio, 1);
    assert_eq!(t.duck_under, Some(a1));
    assert_eq!(t.duck_db, -18.0);
    // Stop ducking keeps the amount.
    editor.set_duck(a2, None, None).expect("undeck");
    let t = track(&editor, TrackKind::Audio, 1);
    assert_eq!(t.duck_under, None);
    assert_eq!(t.duck_db, -18.0);

    // Deleting a track removes it and its clips; the last track of a kind
    // stays.
    let v2_clips = editor
        .project()
        .clips
        .iter()
        .filter(|c| c.track_id == v2)
        .count();
    assert_eq!(v2_clips, 0);
    editor.remove_track(v2).expect("remove v2");
    assert_eq!(editor.project().video_tracks.len(), 1);
    assert!(
        editor
            .remove_track(editor.project().video_tracks[0].id)
            .is_err()
    );

    // Back to the start in one undo per tracked change (the fixture itself
    // owns the first two steps: import and append).
    while editor.history().labels().count() > 2 {
        assert!(editor.undo());
    }
    assert_eq!(editor.project(), &before);
}
