//! The document session: importing, putting clips on the timeline, and every
//! edit as one labelled undo step that sets the dirty flag.

mod common;

use std::path::Path;

use common::{case_dir, editor_with_sequence, fixtures};
use editroom_editor::{
    Edge, Editor, EditorError, ExportShape, MoveOptions, TimelineTarget, TrackSwitch,
};
use editroom_project::{ClipKind, EditError, MediaKind};

fn labels(editor: &Editor) -> Vec<String> {
    editor.history().labels().map(str::to_owned).collect()
}

/// The video clips on V1, earliest first.
fn video_clips(editor: &Editor) -> Vec<editroom_project::Clip> {
    let v1 = editor.project().video_tracks[0].id;
    let mut clips: Vec<_> = editor
        .project()
        .clips
        .iter()
        .filter(|clip| clip.track_id == v1 && clip.kind == ClipKind::Video)
        .cloned()
        .collect();
    clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    clips
}

/// An id no clip or asset has: a marker's.
fn alien_id(editor: &mut Editor) -> editroom_project::ClipId {
    editor.add_marker(99.0, "alien").expect("marker").id
}

#[test]
fn import_separates_readable_files_from_unreadable_ones() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let mut editor = Editor::empty();
    assert_eq!(editor.title(), "Untitled");
    assert_eq!(editor.project_path(), None);
    assert!(!editor.is_dirty());
    assert_eq!(editor.revision(), 0);

    let outcome = editor.import(&[
        fixtures.clip1.clone(),
        fixtures.broken.clone(),
        fixtures.voice.clone(),
        fixtures.clip2.clone(),
        fixtures.clip3.clone(),
    ]);

    assert_eq!(outcome.added.len(), 4, "three clips and the voice");
    assert_eq!(outcome.failed.len(), 1, "the broken file alone");
    assert_eq!(outcome.failed[0].0, fixtures.broken);
    assert!(editor.is_dirty(), "adding media is a change");
    assert_eq!(labels(&editor), ["Import"], "the whole import is one step");

    let clip = editor.project().asset(outcome.added[0]).expect("clip1");
    assert_eq!(clip.name, "clip1");
    assert_eq!(clip.kind, MediaKind::Video);
    assert!(clip.has_audio);
    assert_eq!((clip.width, clip.height), (320, 180));
    assert!((clip.fps - 30.0).abs() < 0.01, "{}", clip.fps);
    assert!((clip.duration - 4.0).abs() < 0.1, "{}", clip.duration);
    assert_eq!(Path::new(&clip.path), fixtures.clip1.as_path());
    assert!(Path::new(&clip.path).is_absolute());
    assert_eq!(clip.relative_path, None, "stamped only on save");

    let voice = editor.project().asset(outcome.added[1]).expect("voice");
    assert_eq!(voice.kind, MediaKind::Audio);
    assert_eq!((voice.width, voice.height, voice.fps), (0, 0, 0.0));
    assert!((voice.duration - 3.0).abs() < 0.05, "{}", voice.duration);
    assert!(voice.has_audio);

    let library = editor.library();
    assert_eq!(
        library
            .iter()
            .map(|item| item.asset.name.as_str())
            .collect::<Vec<_>>(),
        ["clip1", "voice", "clip2", "clip3"],
        "import order"
    );
    assert!(
        library.iter().all(|item| item.thumb.is_none()),
        "no poster yet"
    );
    assert!(
        editor.pending_jobs() >= 3,
        "a poster is queued for each picture: {}",
        editor.pending_jobs()
    );
}

#[test]
fn importing_a_file_already_in_the_library_adds_nothing() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let mut editor = Editor::empty();
    let first = editor.import(&[fixtures.clip1.clone(), fixtures.broken.clone()]);
    let again = editor.import(&[fixtures.clip1.clone(), fixtures.broken.clone()]);
    assert_eq!(again.added, first.added, "the same item, not a second one");
    assert_eq!(again.failed.len(), 1, "the broken file is reported again");
    assert_eq!(editor.project().assets.len(), 1);
    assert_eq!(editor.revision(), 1, "nothing changed the second time");
    assert_eq!(labels(&editor), ["Import"]);

    let empty = editor.import(&[]);
    assert!(empty.added.is_empty() && empty.failed.is_empty());
    assert_eq!(editor.revision(), 1);
}

#[test]
fn append_puts_video_on_v1_and_its_sound_on_a1() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let editor = editor_with_sequence();
    assert_eq!(
        labels(&editor),
        ["Import", "Add to Timeline"],
        "one step for the call"
    );

    let project = editor.project();
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    assert_eq!(project.clips.len(), 7, "three linked pairs and the voice");

    let videos = video_clips(&editor);
    assert_eq!(videos.len(), 3);
    let starts = [0.0, 4.0, 8.0];
    let durations = [4.0, 4.0, 6.0];
    for (index, clip) in videos.iter().enumerate() {
        assert_eq!(clip.track_id, v1, "every picture on V1");
        assert_eq!(
            (clip.start, clip.duration),
            (starts[index], durations[index])
        );
        assert_eq!(clip.source_start, 0.0);
        let link = clip.link_id.expect("a clip with sound is linked");
        let sound: Vec<_> = project
            .clips
            .iter()
            .filter(|other| other.link_id == Some(link))
            .collect();
        assert_eq!(sound.len(), 2, "the picture and its own sound");
        let audio = sound
            .iter()
            .find(|other| other.kind == ClipKind::Audio)
            .expect("the sound");
        assert_eq!(audio.track_id, a1, "the sound on A1");
        assert_eq!((audio.start, audio.duration), (clip.start, clip.duration));
        assert_eq!(audio.asset_id, clip.asset_id);
    }

    let voice: Vec<_> = project
        .clips
        .iter()
        .filter(|clip| clip.kind == ClipKind::Audio && clip.link_id.is_none())
        .collect();
    assert_eq!(
        voice.len(),
        1,
        "audio-only media goes to the audio track alone"
    );
    assert_eq!(voice[0].track_id, a1);
    assert_eq!(voice[0].start, 14.0, "after the last clip on A1");
    assert!((voice[0].duration - 3.0).abs() < 1e-9);

    let snapshot = editor.timeline_snapshot();
    assert_eq!(snapshot.clips.len(), 7);
    assert_eq!(
        (snapshot.width, snapshot.height, snapshot.fps),
        (1920, 1080, 30.0)
    );
    assert_eq!(snapshot.duration, 17.0);
}

#[test]
fn append_targets_tracks_by_index_and_refuses_what_is_not_there() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let mut editor = Editor::empty();
    let imported = editor.import(&[fixtures.clip1.clone(), fixtures.voice.clone()]);
    let alien = alien_id(&mut editor);
    let revision = editor.revision();

    assert!(
        editor
            .append_to_timeline(&[], TimelineTarget::default())
            .expect("nothing")
            .is_empty()
    );
    assert_eq!(
        editor.revision(),
        revision,
        "appending nothing is not a change"
    );

    let error = editor
        .append_to_timeline(&imported.added[0..1], TimelineTarget::new(5, 0))
        .unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    assert_eq!(editor.revision(), revision);

    let error = editor
        .append_to_timeline(&[imported.added[0], alien], TimelineTarget::default())
        .unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::AssetNotFound(_))),
        "{error}"
    );
    assert!(editor.project().clips.is_empty(), "all or nothing");
    assert_eq!(editor.revision(), revision);

    let created = editor
        .append_to_timeline(&imported.added, TimelineTarget::new(1, 1))
        .expect("clips");
    assert_eq!(created.len(), 3);
    let project = editor.project();
    for clip in &project.clips {
        let (kind, index) = project.track_index(clip.track_id).expect("track");
        assert_eq!(index, 1, "{} clips land on the second track", kind);
    }
}

#[test]
fn every_edit_is_one_labelled_undo_step_and_sets_the_dirty_flag() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let room = case_dir("labels").join("cut.room");
    editor.save(&room).expect("save");
    assert!(!editor.is_dirty());

    let project = editor.project();
    let v1 = project.video_tracks[0].id;
    let a1 = project.audio_tracks[0].id;
    let a2 = project.audio_tracks[1].id;
    let videos = video_clips(&editor);
    let (_first, second, third) = (videos[0].id, videos[1].id, videos[2].id);
    let sound_of_first = project
        .clips
        .iter()
        .find(|clip| clip.link_id == videos[0].link_id && clip.kind == ClipKind::Audio)
        .expect("sound")
        .id;

    let pieces = editor.split_at(2.0, &[]).expect("split at playhead");
    assert_eq!(pieces.len(), 2, "the first clip and its sound");
    let pieces2 = editor.split(second, 6.0).expect("split");
    assert_eq!(pieces2.len(), 2);
    editor.trim(third, Edge::Head, 9.0).expect("trim head");
    editor.trim(third, Edge::Tail, 12.0).expect("trim tail");
    editor.delete(&[pieces[1]], false).expect("delete");
    assert!(
        editor.project().clip(pieces[0]).is_none(),
        "lifting one of a linked pair lifts both"
    );
    editor.delete(&[pieces2[0]], true).expect("ripple delete");
    let later = video_clips(&editor);
    assert_eq!(later.last().expect("third").start, 7.0, "the gap closed");

    let marker = editor.add_marker(3.0, "").expect("marker");
    assert_eq!(marker.name, "Marker 1", "an unnamed marker is numbered");
    editor.add_marker(5.0, "Cue").expect("marker");
    editor.delete_marker(marker.id);

    editor.set_in_point(Some(1.004)).expect("in point");
    editor.set_out_point(Some(9.0)).expect("out point");
    editor
        .set_track_switch(a1, TrackSwitch::Muted, true)
        .expect("mute");
    editor
        .set_track_switch(a2, TrackSwitch::Solo, true)
        .expect("solo");
    editor.set_clip_gain(sound_of_first, -6.0).expect("gain");
    editor
        .set_track_switch(v1, TrackSwitch::Locked, true)
        .expect("lock");

    assert!(editor.is_dirty());
    assert_eq!(
        labels(&editor),
        [
            "Import",
            "Add to Timeline",
            "Split at Playhead",
            "Split",
            "Trim",
            "Trim",
            "Delete",
            "Ripple Delete",
            "Add Marker",
            "Add Marker",
            "Delete Marker",
            "Set In",
            "Set Out",
            "Mute Track",
            "Solo Track",
            "Set Gain",
            "Lock Track",
        ]
    );

    let project = editor.project();
    assert_eq!(project.in_point, Some(1.0), "snapped to the frame grid");
    assert_eq!(project.out_point, Some(9.0));
    assert_eq!(project.markers().len(), 1);
    assert_eq!(project.markers()[0].name, "Cue");
    assert!(project.track(a1).expect("a1").muted);
    assert!(project.track(a2).expect("a2").solo);
    assert!(project.track(v1).expect("v1").locked);
    let sound = project.clip(sound_of_first).expect("sound");
    assert_eq!(sound.gain_db, -6.0);

    // Undo everything, one step at a time, back to the saved cut.
    let saved = editroom_project::Project::load(&room).expect("reload");
    let mut undone = 0;
    while editor.history().labels().count() > 2 {
        assert!(editor.undo());
        undone += 1;
    }
    assert_eq!(undone, 15, "every step after the save, one at a time");
    assert!(
        *editor.project() == saved,
        "undo walks back to the saved document"
    );
    assert_eq!(labels(&editor), ["Import", "Add to Timeline"]);
    assert!(editor.is_dirty(), "an undo is a change to the file on disk");
}

#[test]
fn undo_and_redo_walk_the_steps_back_and_forth() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut bare = Editor::empty();
    assert!(!bare.undo() && !bare.redo(), "nothing to walk yet");
    let mut editor = editor_with_sequence();
    let base = editor.project().clone();

    let third = video_clips(&editor)[2].id;
    editor.split_at(2.0, &[]).expect("split");
    editor.trim(third, Edge::Tail, 10.0).expect("trim");
    let after = editor.project().clone();
    let final_revision = editor.revision();

    assert!(editor.undo());
    assert!(editor.undo());
    assert!(*editor.project() == base);
    assert_eq!(
        editor.revision(),
        final_revision + 2,
        "an undo is a revision too"
    );
    assert_eq!(
        editor.history().labels().count(),
        2,
        "import and add remain"
    );
    assert!(editor.redo());
    assert!(editor.redo());
    assert!(*editor.project() == after);
    assert!(!editor.redo());

    assert!(editor.undo());
    editor.add_marker(1.0, "x").expect("marker");
    assert!(
        !editor.history().can_redo(),
        "a new step drops the redo tail"
    );
    assert_eq!(
        labels(&editor),
        [
            "Import",
            "Add to Timeline",
            "Split at Playhead",
            "Add Marker"
        ]
    );
}

#[test]
fn edits_that_change_nothing_record_no_step() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let alien = alien_id(&mut editor);
    let revision = editor.revision();
    let before = editor.project().clone();
    let first = video_clips(&editor)[0].id;
    let (v1, a1) = (
        editor.project().video_tracks[0].id,
        editor.project().audio_tracks[0].id,
    );

    assert!(
        editor
            .split_at(100.0, &[])
            .expect("nothing under")
            .is_empty()
    );
    assert!(
        editor
            .split(first, 0.01)
            .expect("too near the start")
            .is_empty()
    );
    editor
        .delete(&[alien], false)
        .expect("unknown clip is a no-op");
    editor
        .delete(&[alien], true)
        .expect("unknown clip is a no-op");
    editor.set_in_point(None).expect("clear in");
    editor.set_out_point(None).expect("clear out");
    editor.delete_marker(v1);
    editor
        .set_track_switch(a1, TrackSwitch::Muted, false)
        .expect("already unmuted");
    assert!(matches!(
        editor.set_in_point(Some(f64::NAN)).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.set_out_point(Some(f64::INFINITY)).unwrap_err(),
        EditorError::Unsupported(_)
    ));

    assert!(
        *editor.project() == before,
        "nothing of the above changed the document"
    );
    assert_eq!(editor.revision(), revision, "no change, no step");
    assert_eq!(labels(&editor), ["Import", "Add to Timeline", "Add Marker"]);
}

#[test]
fn refused_edits_leave_the_document_untouched() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let alien = alien_id(&mut editor);
    let videos = video_clips(&editor);
    let (first, third) = (videos[0].id, videos[2].id);
    let before = editor.project().clone();
    let revision = editor.revision();

    let error = editor.trim(first, Edge::Tail, 20.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrimBeyondSource { .. })),
        "{error}"
    );
    let error = editor.trim(first, Edge::Head, 3.99).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrimTooShort { .. })),
        "{error}"
    );
    let error = editor.trim(first, Edge::Head, -1.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrimBeyondSource { .. })),
        "{error}"
    );
    let error = editor.split(alien, 1.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::ClipNotFound(_))),
        "{error}"
    );
    let error = editor.add_marker(f64::NAN, "x").unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    let error = editor.split_at(f64::NAN, &[]).unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    let error = editor.set_clip_gain(first, f64::NAN).unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    let error = editor.move_clips(&[first], f64::NAN).unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    let error = editor
        .move_clips_with(
            &[first],
            0.0,
            MoveOptions {
                track_delta: 9,
                snap_tolerance: None,
            },
        )
        .unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrackOutOfRange { .. })),
        "{error}"
    );

    assert!(
        *editor.project() == before,
        "every refusal put the document back"
    );
    assert_eq!(editor.revision(), revision);

    // A locked track's clips can't be trimmed or changed by hand.
    let v1 = editor.project().video_tracks[0].id;
    editor
        .set_track_switch(v1, TrackSwitch::Locked, true)
        .expect("lock");
    let locked = editor.project().clone();
    let error = editor.trim(third, Edge::Tail, 10.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrackLocked { .. })),
        "{error}"
    );
    let error = editor.set_clip_gain(third, 1.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrackLocked { .. })),
        "{error}"
    );
    assert!(*editor.project() == locked);
}

#[test]
fn markers_points_and_switches_follow_the_original() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let marker = editor.add_marker(3.0, "Cue").expect("marker");
    assert_eq!(marker.time, 3.0);
    let error = editor.add_marker(3.01, "too close").unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::MarkerAlreadyAt { .. })),
        "{error}"
    );
    assert_eq!(
        editor.add_marker(2.008, "").expect("marker").time,
        2.0,
        "nearest frame"
    );

    editor.set_out_point(Some(1.0)).expect("out");
    editor.set_in_point(Some(2.0)).expect("in");
    assert_eq!(
        editor.project().out_point,
        None,
        "an out point at or before the in point goes"
    );
    assert_eq!(editor.project().in_point, Some(2.0));
    editor.set_out_point(Some(5.0)).expect("out");
    editor.set_in_point(Some(5.0)).expect("in");
    assert_eq!(editor.project().in_point, Some(5.0));
    assert_eq!(
        editor.project().out_point,
        None,
        "the out point the new in point reached goes"
    );

    let (v1, a1) = (
        editor.project().video_tracks[0].id,
        editor.project().audio_tracks[0].id,
    );
    editor
        .set_track_switch(a1, TrackSwitch::Solo, true)
        .expect("solo");
    assert!(editor.project().track(a1).expect("a1").solo);
    let error = editor
        .set_track_switch(a1, TrackSwitch::Hidden, true)
        .unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    let error = editor
        .set_track_switch(v1, TrackSwitch::Solo, true)
        .unwrap_err();
    assert!(matches!(error, EditorError::Unsupported(_)), "{error}");
    let error = editor
        .set_track_switch(marker.id, TrackSwitch::Locked, true)
        .unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrackNotFound(_))),
        "{error}"
    );
    let a2 = editor.project().audio_tracks[1].id;
    assert!(
        !editor
            .project()
            .is_audible(editor.project().track(a2).expect("a2"))
    );
    assert_eq!(
        labels(&editor),
        [
            "Import",
            "Add to Timeline",
            "Add Marker",
            "Add Marker",
            "Set Out",
            "Set In",
            "Set Out",
            "Set In",
            "Solo Track"
        ],
        "each change that stuck is a step; refusals are not"
    );
}

#[test]
fn trim_group_trims_linked_clips_together_as_one_undo_step() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let video = video_clips(&editor)[0].clone();
    let audio = editor
        .project()
        .clips
        .iter()
        .find(|clip| clip.link_id == video.link_id && clip.kind == ClipKind::Audio)
        .expect("the sound of the first clip")
        .clone();
    let steps_before = editor.history().labels().count();
    let revision = editor.revision();

    editor
        .trim_group(&[video.id, audio.id], Edge::Tail, 2.0)
        .expect("group tail trim");
    for id in [video.id, audio.id] {
        let clip = editor.project().clip(id).expect("clip");
        assert_eq!((clip.start, clip.duration), (0.0, 2.0), "both trimmed");
        assert_eq!(clip.source_start, 0.0);
    }
    assert_eq!(
        editor.history().labels().count(),
        steps_before + 1,
        "one undo step for the whole group"
    );
    assert_eq!(editor.history().labels().last(), Some("Trim"));
    assert_eq!(editor.revision(), revision + 1);

    assert!(editor.undo());
    for id in [video.id, audio.id] {
        let clip = editor.project().clip(id).expect("clip");
        assert_eq!(
            (clip.start, clip.duration),
            (0.0, 4.0),
            "undo restores both"
        );
    }
}

#[test]
fn trim_group_is_all_or_nothing_on_limits_and_locks() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let video = video_clips(&editor)[0].clone();
    let audio = editor
        .project()
        .clips
        .iter()
        .find(|clip| clip.link_id == video.link_id && clip.kind == ClipKind::Audio)
        .expect("sound")
        .clone();
    let before = editor.project().clone();
    let revision = editor.revision();
    let labels_before = labels(&editor);

    // Past the source end: nothing moves, no step is recorded.
    let error = editor
        .trim_group(&[video.id, audio.id], Edge::Tail, 20.0)
        .unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrimBeyondSource { .. })),
        "{error}"
    );
    assert!(*editor.project() == before);
    assert_eq!(editor.revision(), revision);
    assert_eq!(labels(&editor), labels_before);

    // A locked track in the group refuses the whole trim.
    let a1 = editor.project().audio_tracks[0].id;
    editor
        .set_track_switch(a1, TrackSwitch::Locked, true)
        .expect("lock");
    let locked = editor.project().clone();
    let locked_revision = editor.revision();
    let error = editor
        .trim_group(&[video.id, audio.id], Edge::Tail, 3.0)
        .unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrackLocked { .. })),
        "{error}"
    );
    assert!(*editor.project() == locked);
    assert_eq!(editor.revision(), locked_revision);
}

#[test]
fn trim_refuses_to_overlap_a_neighbour_or_leave_less_than_a_frame() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let first = video_clips(&editor)[0].id;
    let pieces = editor.split(first, 2.0).expect("split");
    assert_eq!(pieces.len(), 2, "the picture and its sound split");
    let v1 = editor.project().video_tracks[0].id;
    let video_pieces: Vec<_> = editor
        .project()
        .clips
        .iter()
        .filter(|clip| clip.track_id == v1 && clip.kind == ClipKind::Video)
        .cloned()
        .collect();
    let left = video_pieces
        .iter()
        .find(|clip| clip.start == 0.0)
        .expect("left picture")
        .clone();
    let right = video_pieces
        .iter()
        .find(|clip| clip.start == 2.0)
        .expect("right picture")
        .clone();
    let before = editor.project().clone();
    let revision = editor.revision();

    // Extending the left piece's tail over the right piece is refused.
    let error = editor.trim(left.id, Edge::Tail, 3.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrimOverlap { limit, .. }) if (limit - 2.0).abs() < 1e-9),
        "{error}"
    );
    // Extending the right piece's head over the left piece is refused.
    let error = editor.trim(right.id, Edge::Head, 1.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrimOverlap { limit, .. }) if (limit - 2.0).abs() < 1e-9),
        "{error}"
    );
    // 0.03 s is above MIN_CLIP (1/60) but below one frame at 30 fps.
    let error = editor.trim(left.id, Edge::Tail, 0.03).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrimTooShort { min_duration, .. }) if (min_duration - 1.0 / 30.0).abs() < 1e-12),
        "{error}"
    );
    assert!(*editor.project() == before);
    assert_eq!(editor.revision(), revision);
}

#[test]
fn split_on_a_locked_track_is_refused() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let first = video_clips(&editor)[0].clone();
    let (v1, a1) = (
        editor.project().video_tracks[0].id,
        editor.project().audio_tracks[0].id,
    );
    editor
        .set_track_switch(v1, TrackSwitch::Locked, true)
        .expect("lock video");
    let before = editor.project().clone();
    let revision = editor.revision();
    let error = editor.split(first.id, 2.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrackLocked { .. })),
        "{error}"
    );
    assert!(*editor.project() == before);
    assert_eq!(editor.revision(), revision);

    // A locked linked partner also refuses the split before anything is cut.
    editor
        .set_track_switch(v1, TrackSwitch::Locked, false)
        .expect("unlock video");
    editor
        .set_track_switch(a1, TrackSwitch::Locked, true)
        .expect("lock audio");
    let locked = editor.project().clone();
    let locked_revision = editor.revision();
    let error = editor.split(first.id, 2.0).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::TrackLocked { .. })),
        "{error}"
    );
    assert!(*editor.project() == locked);
    assert_eq!(editor.revision(), locked_revision);
}

#[test]
fn clear_in_out_clears_both_as_one_undo_step() {
    let mut editor = Editor::empty();
    editor.clear_in_out();
    assert_eq!(labels(&editor), Vec::<String>::new(), "nothing to clear");

    editor.set_in_point(Some(1.0)).expect("in");
    editor.set_out_point(Some(4.0)).expect("out");
    assert_eq!(editor.project().in_point, Some(1.0));
    assert_eq!(editor.project().out_point, Some(4.0));
    let revision = editor.revision();
    let steps = editor.history().labels().count();

    editor.clear_in_out();
    assert_eq!(editor.project().in_point, None);
    assert_eq!(editor.project().out_point, None);
    assert_eq!(
        editor.history().labels().count(),
        steps + 1,
        "one step clears both points"
    );
    assert_eq!(editor.history().labels().last(), Some("Clear In and Out"));
    assert_eq!(editor.revision(), revision + 1);

    editor.clear_in_out();
    assert_eq!(editor.history().labels().count(), steps + 1, "no-op");
    assert!(editor.undo());
    assert_eq!(editor.project().in_point, Some(1.0));
    assert_eq!(editor.project().out_point, Some(4.0));
}

#[test]
fn times_that_overflow_the_frame_grid_are_refused_and_saves_stay_readable() {
    let mut editor = Editor::empty();
    let huge = 1e308;
    let alien = alien_id(&mut editor);
    let revision = editor.revision();
    let steps = editor.history().labels().count();

    assert!(matches!(
        editor.split_at(huge, &[]).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.split(alien, huge).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.trim(alien, Edge::Head, huge).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.add_marker(huge, "x").unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.move_clips(&[], huge).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.set_in_point(Some(huge)).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.set_out_point(Some(-huge)).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert_eq!(editor.project().in_point, None);
    assert_eq!(editor.project().out_point, None);
    assert_eq!(editor.revision(), revision);
    assert_eq!(editor.history().labels().count(), steps);

    let room = case_dir("huge-times").join("cut.room");
    editor.save(&room).expect("saving stays valid");
    let text = std::fs::read_to_string(&room).expect("read back");
    assert!(!text.contains("null"), "no non-finite number became null");
    let opened = Editor::open(&room).expect("the saved file opens again");
    assert_eq!(opened.project().in_point, None);
}

#[test]
fn importing_the_same_file_twice_in_one_call_adds_it_once() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let mut editor = Editor::empty();
    let outcome = editor.import(&[fixtures.clip1.clone(), fixtures.clip1.clone()]);
    assert_eq!(outcome.added.len(), 1, "one library item, not two ids");
    assert!(outcome.failed.is_empty());
    assert_eq!(editor.project().assets.len(), 1);
    assert_eq!(editor.revision(), 1, "still one import step");
    assert_eq!(labels(&editor), ["Import"]);
}

#[test]
fn full_parity_edits_are_one_step_each() {
    if fixtures().is_none() {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    }
    let mut editor = editor_with_sequence();
    let videos = video_clips(&editor);
    let first = videos[0].id;
    let steps = labels(&editor).len();

    // move_clips now moves and records one step.
    let before = editor.project().clip(first).expect("clip").start;
    editor.move_clips(&[first], 1.0).expect("move");
    assert_eq!(editor.history().labels().count(), steps + 1);
    assert_eq!(editor.history().labels().last(), Some("Move"));
    assert!((editor.project().clip(first).expect("clip").start - (before + 1.0)).abs() < 1e-9);
    assert!(editor.undo());

    // Sticky trim records one step and carries the neighbour: shrink the
    // linked first pair by 0.5 s; the next clip slides left with it.
    let link = editor.project().clip(first).expect("first").link_id;
    let group: Vec<_> = editor
        .project()
        .clips
        .iter()
        .filter(|c| c.link_id.is_some() && c.link_id == link)
        .map(|c| c.id)
        .collect();
    let next_start = editor
        .project()
        .clips
        .iter()
        .filter(|c| c.track_id == editor.project().video_tracks[0].id && !group.contains(&c.id))
        .map(|c| c.start)
        .fold(f64::INFINITY, f64::min);
    let applied = editor
        .sticky_trim(&group, Edge::Tail, -0.5)
        .expect("sticky");
    assert!((applied + 0.5).abs() < 1e-9, "applied {applied}");
    assert_eq!(editor.history().labels().last(), Some("Sticky Trim"));
    let followed = editor
        .project()
        .clips
        .iter()
        .filter(|c| c.track_id == editor.project().video_tracks[0].id && !group.contains(&c.id))
        .map(|c| c.start)
        .fold(f64::INFINITY, f64::min);
    assert!((followed - (next_start - 0.5)).abs() < 1e-9);
    assert!(editor.undo());

    // Grade, fades, equalizer, transition, speed each one step.
    editor
        .set_grade(
            first,
            Some(editroom_editor::ColorGrade {
                exposure: 0.3,
                ..Default::default()
            }),
        )
        .expect("grade");
    assert_eq!(editor.history().labels().last(), Some("Set Grade"));
    editor.clear_grade(first).expect("clear grade");
    assert_eq!(editor.history().labels().last(), Some("Clear Grade"));
    editor
        .set_fade(
            first,
            0.4,
            0.2,
            Some(editroom_editor::FadeCurve::Smooth),
            None,
        )
        .expect("fade");
    assert_eq!(editor.history().labels().last(), Some("Set Fades"));
    let audio = editor
        .project()
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Audio)
        .expect("audio clip")
        .id;
    editor
        .set_eq(
            audio,
            Some(editroom_editor::Equalizer::new(-2.0, 1.0, 2.0, true)),
        )
        .expect("eq");
    assert_eq!(editor.history().labels().last(), Some("Set Equalizer"));
    editor.set_speed(&[first], 2.0, false).expect("speed");
    assert_eq!(editor.history().labels().last(), Some("Set Speed"));
    editor.set_speed(&[first], 1.0, false).expect("speed back");

    // Export settings live on the editor and feed the render plan.
    assert_eq!(editor.export_settings().loudness, None);
    editor.set_loudness_target(Some(-14.0)).expect("loudness");
    editor
        .set_reframe(ExportShape::Vertical, (1.5, 0.5))
        .expect("reframe");
    assert_eq!(editor.export_settings().loudness, Some(-14.0));
    assert_eq!(editor.export_settings().shape, ExportShape::Vertical);
    assert_eq!(editor.export_settings().reframe, (1.0, 0.5));
    assert!(editor.set_loudness_target(Some(f64::NAN)).is_err());
    let plan = editor.render_plan();
    assert_eq!((plan.output.width, plan.output.height), (1080, 1920));
    assert_eq!(plan.audio.loudness.target_lufs, Some(-14.0));
    assert!(!plan.audio.clips.is_empty());
    assert!(!plan.layers.is_empty());
    assert_eq!(
        editor
            .render_plan_with(&editroom_editor::ExportSettings::default())
            .output
            .height,
        1080
    );
}

#[test]
fn relink_refreshes_missing_assets_immediately() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let mut editor = Editor::empty();
    let imported = editor.import(std::slice::from_ref(&fixtures.clip1));
    let asset = imported.added[0];
    // A saved project whose asset points at a file that is gone.
    let mut project = editor.project().clone();
    project.assets[0].path = fixtures.scratch.join("gone-clip.mp4").display().to_string();
    project.assets[0].relative_path = None;
    // No bookmark either: a bookmark made for clip1 would find clip1 again
    // when the project opens (`syncFolders` follows moved files by bookmark).
    project.assets[0].bookmark = None;
    let path = case_dir("relink").join("missing.room");
    project.save(&path).expect("save");
    let mut editor = Editor::open(&path).expect("open");
    assert_eq!(editor.missing_assets(), vec![asset]);
    let revision = editor.revision();
    editor.relink(asset, &fixtures.clip1).expect("relink");
    assert_eq!(editor.revision(), revision + 1);
    assert!(
        editor.missing_assets().is_empty(),
        "missing_assets reflects the relinked path at once"
    );
    // Relinking to something that isn't media fails and changes nothing.
    let before = editor.project().clone();
    assert!(editor.relink(asset, &fixtures.broken).is_err());
    assert_eq!(editor.project(), &before);
}

#[test]
fn validated_setters_refuse_bad_numbers_and_keep_state() {
    let Some(fixtures) = fixtures() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let _ = fixtures;
    let mut editor = editor_with_sequence();
    let videos = video_clips(&editor);
    let first = videos[0].id;
    let audio = editor
        .project()
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Audio)
        .expect("audio")
        .id;

    // In/out points: an invalid Some is an error and keeps the old value;
    // None still clears.
    editor.set_in_point(Some(2.0)).expect("set in");
    let before = editor.project().clone();
    let revision = editor.revision();
    assert!(matches!(
        editor.set_in_point(Some(f64::NAN)).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.set_out_point(Some(f64::INFINITY)).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert_eq!(editor.project().in_point, Some(2.0), "the in point stays");
    assert_eq!(editor.project().out_point, None);
    assert_eq!(editor.revision(), revision);
    assert_eq!(editor.project().clips, before.clips);
    editor.set_in_point(None).expect("clear in");
    assert_eq!(editor.project().in_point, None);

    // Transition: NaN or negative duration refused.
    assert!(
        editor
            .set_transition(
                first,
                Some(editroom_editor::Transition {
                    kind: editroom_editor::TransitionKind::Dissolve,
                    duration: f64::NAN,
                    other: Default::default(),
                })
            )
            .is_err()
    );
    assert!(
        editor
            .set_transition(
                first,
                Some(editroom_editor::Transition {
                    kind: editroom_editor::TransitionKind::Dissolve,
                    duration: -1.0,
                    other: Default::default(),
                })
            )
            .is_err()
    );
    assert!(
        editor
            .project()
            .clip(first)
            .expect("first")
            .transition_in
            .is_none()
    );

    // Ramp points must be finite.
    assert!(
        editor
            .set_ramp(&[first], 1.0, (0.0, f64::NAN, 0.5, 1.0), 2.0, 0.5, false)
            .is_err()
    );
    assert!(editor.project().clip(first).expect("first").ramp.is_none());

    // Grade numbers must be finite.
    assert!(
        editor
            .set_grade(
                first,
                Some(editroom_editor::ColorGrade {
                    exposure: f64::NAN,
                    ..Default::default()
                })
            )
            .is_err()
    );
    assert!(editor.project().clip(first).expect("first").grade.is_none());

    // Equalizer gains must be finite (not silently clamped).
    assert!(
        editor
            .set_eq(
                audio,
                Some(editroom_editor::Equalizer::new(f64::NAN, 0.0, 0.0, false))
            )
            .is_err()
    );
    assert!(editor.project().clip(audio).expect("audio").eq.is_none());

    // Fades: a None curve keeps the curve already set.
    editor
        .set_fade(
            first,
            0.5,
            0.0,
            Some(editroom_editor::FadeCurve::EaseIn),
            None,
        )
        .expect("fade with curve");
    assert_eq!(
        editor.project().clip(first).expect("first").fade_in_curve,
        Some(editroom_editor::FadeCurve::EaseIn)
    );
    editor
        .set_fade(first, 0.25, 0.0, None, None)
        .expect("fade keeping curve");
    let clip = editor.project().clip(first).expect("first");
    assert_eq!(clip.fade_in, 0.25);
    assert_eq!(
        clip.fade_in_curve,
        Some(editroom_editor::FadeCurve::EaseIn),
        "None leaves the existing curve alone"
    );

    // Export settings validation.
    let previous = editor.export_settings().clone();
    assert!(
        editor
            .set_reframe(ExportShape::Vertical, (f64::NAN, 0.5))
            .is_err()
    );
    assert!(
        editor
            .set_export_crop(Some(editroom_editor::NormalizedCrop {
                x: 0.8,
                y: 0.0,
                width: 0.5,
                height: 1.0,
            }))
            .is_err(),
        "a crop outside the frame is refused"
    );
    assert!(
        editor
            .set_export_crop(Some(editroom_editor::NormalizedCrop {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 1.0,
            }))
            .is_err()
    );
    assert!(
        editor
            .set_export_settings(editroom_editor::ExportSettings {
                loudness: Some(f64::NAN),
                ..Default::default()
            })
            .is_err()
    );
    assert!(
        editor
            .set_export_settings(editroom_editor::ExportSettings {
                true_peak_db: Some(f64::INFINITY),
                ..Default::default()
            })
            .is_err()
    );
    assert!(
        editor
            .set_export_settings(editroom_editor::ExportSettings {
                custom_size: Some((0, 1080)),
                ..Default::default()
            })
            .is_err()
    );
    assert_eq!(
        editor.export_settings(),
        &previous,
        "a refused settings set leaves the old one"
    );
    editor
        .set_export_crop(Some(editroom_editor::NormalizedCrop {
            x: 0.1,
            y: 0.1,
            width: 0.5,
            height: 0.5,
        }))
        .expect("valid crop");
    editor.set_export_crop(None).expect("clear crop");
    editor.set_true_peak(Some(-2.0)).expect("ceiling");
    assert_eq!(editor.export_settings().true_peak_db, Some(-2.0));
    editor.set_true_peak(None).expect("format default ceiling");
    assert_eq!(editor.export_settings().true_peak_db, None);
    editor
        .set_export_settings(editroom_editor::ExportSettings {
            format: editroom_editor::ExportFormat::Wav,
            ..Default::default()
        })
        .expect("valid settings");
    assert_eq!(
        editor.export_settings().ceiling_db(),
        -1.1,
        "WAV default ceiling"
    );

    // Move upper bound: an absurd but finite delta is refused, nothing moves.
    let before_move = editor.project().clone();
    let error = editor.move_clips(&[first], 1.0e12).unwrap_err();
    assert!(
        matches!(error, EditorError::Edit(EditError::InvalidValue { .. })),
        "{error}"
    );
    assert_eq!(editor.project(), &before_move);

    // set_hdr: a no-op when already in that range (no step, no settings lock).
    let mut hdr = Editor::empty();
    hdr.set_hdr(false).expect("same range");
    assert!(hdr.history().labels().next().is_none());
    assert!(!hdr.project().settings_locked);
    hdr.set_hdr(true).expect("turn hdr on");
    assert_eq!(hdr.history().labels().last(), Some("Set Dynamic Range"));
    assert!(hdr.project().settings_locked);
    let steps = hdr.history().labels().count();
    hdr.set_hdr(true).expect("already hdr");
    assert_eq!(
        hdr.history().labels().count(),
        steps,
        "no step when unchanged"
    );
}

#[test]
fn marker_edits_share_live_undo_steps_and_refuse_bad_times() {
    use editroom_project::MarkerTint;

    let mut editor = Editor::empty();
    let marker = editor.add_marker(2.0, "Cue").expect("marker");
    let find = |editor: &Editor| {
        editor
            .project()
            .markers()
            .iter()
            .find(|m| m.id == marker.id)
            .cloned()
            .expect("marker still there")
    };
    let base = labels(&editor).len();

    // Typing a name: the live session defers its step until it ends, then
    // records one step for the whole session.
    editor.rename_marker(marker.id, "In");
    editor.rename_marker(marker.id, "Intro");
    assert_eq!(find(&editor).name, "Intro");
    assert_eq!(labels(&editor).len(), base, "live edits defer their step");
    assert!(editor.can_undo(), "the pending live change is undoable");
    editor.end_live_edit();
    assert_eq!(labels(&editor).len(), base + 1);
    assert_eq!(
        labels(&editor).last().map(String::as_str),
        Some("Rename Marker")
    );
    assert!(editor.undo());
    assert_eq!(find(&editor).name, "Cue");
    assert_eq!(labels(&editor).len(), base, "the rename was a single step");
    assert!(editor.redo());
    assert_eq!(find(&editor).name, "Intro");

    // Undo commits a pending live session first, then undoes it.
    editor.rename_marker(marker.id, "Intro two");
    assert_eq!(labels(&editor).len(), base + 1);
    assert!(editor.undo());
    assert_eq!(find(&editor).name, "Intro");
    assert_eq!(labels(&editor).len(), base + 1);
    assert!(editor.redo());
    assert_eq!(find(&editor).name, "Intro two");
    editor.end_live_edit();

    // A session that returns to its starting value records no step.
    editor.rename_marker(marker.id, "Temp");
    editor.rename_marker(marker.id, "Intro two");
    editor.end_live_edit();
    assert_eq!(
        labels(&editor).len(),
        base + 2,
        "returning to the starting name adds no step"
    );

    // Tint: one plain step.
    editor.set_marker_tint(marker.id, MarkerTint::Red);
    assert_eq!(find(&editor).tint, MarkerTint::Red);
    assert_eq!(
        labels(&editor).last().map(String::as_str),
        Some("Set Marker Tint")
    );

    // Dragging: every move call coalesces into one deferred step, snapped
    // to frames, committed when the drag ends.
    let before_move = labels(&editor).len();
    editor.move_marker(marker.id, 3.01).expect("move");
    assert_eq!(find(&editor).time, 3.0, "3.01 s snaps to the 30 fps grid");
    editor.move_marker(marker.id, 4.02).expect("move");
    let fourth = 121.0 / 30.0;
    assert!(
        (find(&editor).time - fourth).abs() < 1e-9,
        "snapped to frame 121"
    );
    assert_eq!(labels(&editor).len(), before_move);
    editor.end_live_edit();
    assert_eq!(labels(&editor).len(), before_move + 1);
    assert_eq!(
        labels(&editor).last().map(String::as_str),
        Some("Move Marker")
    );
    assert!(editor.undo());
    assert_eq!(find(&editor).time, 2.0, "one undo for the whole drag");
    assert!(editor.redo());
    assert!((find(&editor).time - fourth).abs() < 1e-9);

    // A drag that slips out past the threshold and back to the starting
    // frame commits nothing and leaves the undo stack alone.
    let before_slip = labels(&editor).len();
    editor.move_marker(marker.id, 5.0).expect("out");
    editor.move_marker(marker.id, fourth).expect("back");
    editor.end_live_edit();
    assert_eq!(labels(&editor).len(), before_slip, "no empty undo step");
    assert!((find(&editor).time - fourth).abs() < 1e-9);

    // Another edit closes the live key: a later move is its own step.
    editor.set_marker_tint(marker.id, MarkerTint::Blue);
    let before_second = labels(&editor).len();
    editor.move_marker(marker.id, 5.0).expect("move");
    assert_eq!(labels(&editor).len(), before_second);
    // Undo closes a pending live edit too.
    assert!(editor.undo());
    assert_eq!(labels(&editor).len(), before_second);
    editor.move_marker(marker.id, 6.0).expect("move");
    editor.end_live_edit();
    assert_eq!(labels(&editor).len(), before_second + 1);

    // Typing after an undo is a new step, not merged with the undone one.
    editor.rename_marker(marker.id, "a");
    let before_undo = labels(&editor).len();
    assert!(editor.undo());
    assert_eq!(labels(&editor).len(), before_undo);
    editor.rename_marker(marker.id, "b");
    editor.end_live_edit();
    assert_eq!(labels(&editor).len(), before_undo + 1);

    // Bad times are refused before anything changes.
    let snapshot = editor.project().clone();
    let revision = editor.revision();
    let steps = labels(&editor).len();
    assert!(matches!(
        editor.move_marker(marker.id, f64::NAN).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(matches!(
        editor.move_marker(marker.id, f64::MAX).unwrap_err(),
        EditorError::Unsupported(_)
    ));
    assert!(*editor.project() == snapshot);
    assert_eq!(editor.revision(), revision);
    assert_eq!(labels(&editor).len(), steps);

    // An unknown id changes nothing, records no step and does not panic.
    let stranger = editroom_project::Marker::new(0.0, "").id;
    editor.rename_marker(stranger, "nobody");
    editor.set_marker_tint(stranger, MarkerTint::Green);
    editor
        .move_marker(stranger, 1.0)
        .expect("unknown id is a no-op");
    assert_eq!(labels(&editor).len(), steps);
    assert_eq!(editor.revision(), revision);
    assert_eq!(editor.project().markers().len(), 1);
}
