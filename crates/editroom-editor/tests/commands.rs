//! The command table against a sample project: every command's enabled
//! condition and its run — the document effect, the undo label, and what the
//! shell is asked to do.

use std::path::PathBuf;

use editroom_editor::commands::{
    CommandContext, CommandId, CommandOutcome, ShellRequest, commands, find,
};
use editroom_editor::{AssetId, ClipId, Editor, EditorError, MarkerId};
use editroom_project::{
    Clip, ClipKind, Marker, MediaAsset, MediaKind, Project, TrackId as ProjectTrackId,
};

struct Sample {
    editor: Editor,
    path: PathBuf,
    video_asset: AssetId,
    music_asset: AssetId,
    video: ClipId,
    sound: ClipId,
    tail: ClipId,
    locked: ClipId,
    music: ClipId,
    marker: MarkerId,
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn asset(id: AssetId, kind: MediaKind, name: &str, duration: f64, has_audio: bool) -> MediaAsset {
    MediaAsset {
        id,
        path: format!("/m/{name}"),
        relative_path: None,
        playable_path: None,
        name: name.to_owned(),
        kind,
        duration,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio,
        bookmark: None,
        other: Default::default(),
    }
}

#[allow(clippy::too_many_arguments)]
fn clip(
    id: ClipId,
    track: ProjectTrackId,
    kind: ClipKind,
    asset_id: Option<AssetId>,
    start: f64,
    duration: f64,
    link: Option<ClipId>,
) -> Clip {
    Clip {
        id,
        track_id: track,
        kind,
        asset_id,
        start,
        duration,
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        link_id: link,
        other: Default::default(),
    }
}

/// Opens a sample project from a `.room` file in a scratch folder: 30 fps,
/// - V1: `video` 2..6 (linked to `sound`), `tail` 8..10;
/// - V2 (locked): `locked` 1..3;
/// - A1: `sound` 2..6; A2: `music` 0..8;
/// - a marker "one" at 1.0; no in/out points.
///
/// Edit points: 0, 1, 2, 3, 6, 8, 10.
fn open_sample(name: &str) -> Sample {
    let mut project = Project::new(1920, 1080, 30.0);
    let v1 = project.video_tracks[0].id;
    let v2 = project.video_tracks[1].id;
    let a1 = project.audio_tracks[0].id;
    let a2 = project.audio_tracks[1].id;
    let video_asset = AssetId::new_v4();
    let music_asset = AssetId::new_v4();
    project
        .assets
        .push(asset(video_asset, MediaKind::Video, "clip", 10.0, true));
    project
        .assets
        .push(asset(music_asset, MediaKind::Audio, "music", 8.0, false));
    let video = ClipId::new_v4();
    let sound = ClipId::new_v4();
    let link = ClipId::new_v4();
    let tail = ClipId::new_v4();
    let locked = ClipId::new_v4();
    let music = ClipId::new_v4();
    project.clips.push(clip(
        video,
        v1,
        ClipKind::Video,
        Some(video_asset),
        2.0,
        4.0,
        Some(link),
    ));
    project.clips.push(clip(
        tail,
        v1,
        ClipKind::Video,
        Some(video_asset),
        8.0,
        2.0,
        None,
    ));
    project.clips.push(clip(
        locked,
        v2,
        ClipKind::Video,
        Some(video_asset),
        1.0,
        2.0,
        None,
    ));
    project.clips.push(clip(
        sound,
        a1,
        ClipKind::Audio,
        Some(video_asset),
        2.0,
        4.0,
        Some(link),
    ));
    project.clips.push(clip(
        music,
        a2,
        ClipKind::Audio,
        Some(music_asset),
        0.0,
        8.0,
        None,
    ));
    project.video_tracks[1].locked = true;
    let marker = Marker::new(1.0, "one");
    let marker_id = marker.id;
    project.markers = Some(vec![marker]);

    let dir = std::env::temp_dir().join(format!("editroom-editor-commands-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let path = dir.join(format!("{name}.room"));
    std::fs::write(&path, project.to_json()).expect("write sample project");
    let editor = Editor::open(&path).expect("open sample project");
    Sample {
        editor,
        path,
        video_asset,
        music_asset,
        video,
        sound,
        tail,
        locked,
        music,
        marker: marker_id,
    }
}

fn context(playhead: f64, selection: &[ClipId]) -> CommandContext {
    CommandContext {
        playhead,
        selection: selection.to_vec(),
        pointer: None,
    }
}

fn enabled(editor: &Editor, id: &'static str, context: &CommandContext) -> bool {
    let spec = find(CommandId(id)).unwrap_or_else(|| panic!("{id} is in the table"));
    (spec.enabled)(editor, context)
}

fn run(
    editor: &mut Editor,
    id: &'static str,
    context: &CommandContext,
) -> Result<CommandOutcome, EditorError> {
    let spec = find(CommandId(id)).unwrap_or_else(|| panic!("{id} is in the table"));
    (spec.run)(editor, context)
}

fn labels(editor: &Editor) -> Vec<String> {
    editor.history().labels().map(str::to_owned).collect()
}

// ------------------------------------------------------------------ the table

#[test]
fn the_table_holds_the_43_p1_commands() {
    assert_eq!(commands().len(), 43);
    for id in [
        "new",
        "open",
        "save",
        "saveAs",
        "importMedia",
        "export",
        "closeTab",
        "undo",
        "redo",
        "playPause",
        "stepBack",
        "stepForward",
        "previousEdit",
        "nextEdit",
        "goToStart",
        "goToEnd",
        "loop",
        "fullScreenViewer",
        "selectTool",
        "cutTool",
        "thumbnails",
        "snapping",
        "sticky",
        "skimming",
        "audioScrubbing",
        "split",
        "detachAudio",
        "duplicate",
        "freezeFrame",
        "revealInMedia",
        "delete",
        "rippleDelete",
        "rippleTrimStart",
        "rippleTrimEnd",
        "addText",
        "addMarker",
        "clearMarkers",
        "setIn",
        "setOut",
        "clearInOut",
        "zoomIn",
        "zoomOut",
        "zoomToFit",
    ] {
        assert!(find(CommandId(id)).is_some(), "{id} should be in the table");
    }
    for id in [
        "previousTab",
        "nextTab",
        "addDissolve",
        "reverse",
        "copyGrade",
    ] {
        assert!(find(CommandId(id)).is_none(), "{id} is P2");
    }
}

// ------------------------------------------------------------- enabled checks

#[test]
fn a_fresh_editor_enables_only_what_needs_nothing() {
    let editor = Editor::empty();
    let empty = context(0.0, &[]);
    for id in [
        "undo",
        "redo",
        "split",
        "detachAudio",
        "duplicate",
        "freezeFrame",
        "revealInMedia",
        "delete",
        "rippleDelete",
        "rippleTrimStart",
        "rippleTrimEnd",
        "clearMarkers",
        "clearInOut",
    ] {
        assert!(
            !enabled(&editor, id, &empty),
            "{id} must be disabled on an empty project"
        );
    }
    for id in [
        "new",
        "open",
        "save",
        "saveAs",
        "importMedia",
        "export",
        "closeTab",
        "playPause",
        "stepBack",
        "stepForward",
        "previousEdit",
        "nextEdit",
        "goToStart",
        "goToEnd",
        "loop",
        "fullScreenViewer",
        "selectTool",
        "cutTool",
        "thumbnails",
        "snapping",
        "sticky",
        "skimming",
        "audioScrubbing",
        "addText",
        "addMarker",
        "setIn",
        "setOut",
        "zoomIn",
        "zoomOut",
        "zoomToFit",
    ] {
        assert!(enabled(&editor, id, &empty), "{id} is always available");
    }
}

#[test]
fn the_editing_commands_follow_the_originals_enabled_conditions() {
    let mut sample = open_sample("enabled");
    let editor = &sample.editor;

    // At 4.0 with nothing selected: clips under the playhead are video
    // (2..6), sound (2..6) and music (0..8).
    let none = context(4.0, &[]);
    assert!(enabled(editor, "split", &none), "clips under the playhead");
    assert!(enabled(editor, "rippleTrimStart", &none) && enabled(editor, "rippleTrimEnd", &none));
    assert!(
        !enabled(editor, "delete", &none),
        "Delete needs a selection"
    );
    assert!(!enabled(editor, "rippleDelete", &none));
    assert!(!enabled(editor, "detachAudio", &none));
    assert!(!enabled(editor, "duplicate", &none));
    assert!(!enabled(editor, "freezeFrame", &none));
    assert!(!enabled(editor, "revealInMedia", &none));
    assert!(
        enabled(editor, "clearMarkers", &none),
        "the sample has a marker"
    );
    assert!(!enabled(editor, "clearInOut", &none));
    assert!(!enabled(editor, "undo", &none) && !enabled(editor, "redo", &none));

    // The linked video clip selected at the playhead.
    let video = context(4.0, &[sample.video]);
    assert!(enabled(editor, "delete", &video));
    assert!(enabled(editor, "rippleDelete", &video));
    assert!(enabled(editor, "detachAudio", &video), "it is linked");
    assert!(enabled(editor, "duplicate", &video));
    assert!(
        enabled(editor, "freezeFrame", &video),
        "a selected video clip under the playhead"
    );
    assert!(enabled(editor, "revealInMedia", &video));

    // The unlinked audio clip: no detach, no freeze frame (not video).
    let music = context(4.0, &[sample.music]);
    assert!(!enabled(editor, "detachAudio", &music));
    assert!(!enabled(editor, "freezeFrame", &music));
    assert!(enabled(editor, "duplicate", &music));
    assert!(enabled(editor, "revealInMedia", &music));

    // A clip on the locked track: can't duplicate (nothing unlocked), can't
    // freeze; Delete is enabled like the original's canDeleteSelected
    // (selection is not empty) but does nothing when run.
    let locked = context(1.5, &[sample.locked]);
    assert!(!enabled(editor, "duplicate", &locked));
    assert!(!enabled(editor, "freezeFrame", &locked));
    assert!(enabled(editor, "delete", &locked));
    assert!(enabled(editor, "revealInMedia", &locked));

    // Freeze needs the playhead under the selected video clip (2..6).
    assert!(!enabled(
        editor,
        "freezeFrame",
        &context(7.0, &[sample.video])
    ));
    assert!(enabled(
        editor,
        "freezeFrame",
        &context(5.5, &[sample.video])
    ));
    assert!(
        !enabled(editor, "freezeFrame", &context(5.99, &[sample.video])),
        "5.99 snaps to 6.0, the frame after the clip's end"
    );

    // Nothing strictly under the playhead at 0.0: no split, no ripple trim.
    let start = context(0.0, &[]);
    assert!(!enabled(editor, "split", &start));
    assert!(!enabled(editor, "rippleTrimStart", &start));
    assert!(!enabled(editor, "rippleTrimEnd", &start));

    // At 7.0 only `music` (0..8) is under the playhead.
    let late = context(7.0, &[]);
    assert!(enabled(editor, "split", &late));
    assert!(enabled(editor, "rippleTrimStart", &late));
    assert!(enabled(editor, "rippleTrimEnd", &late));

    // A selection on an unlocked clip but the playhead elsewhere: still
    // splittable (falls back to every clip under the playhead).
    let elsewhere = context(4.0, &[sample.tail]);
    assert!(enabled(editor, "split", &elsewhere));

    // After setting the in and out points, Clear In and Out turns on.
    sample.editor.set_in_point(Some(2.0));
    assert!(enabled(&sample.editor, "clearInOut", &none));
}

// --------------------------------------------------------- playhead outcomes

#[test]
fn playhead_commands_report_the_new_position() {
    let mut sample = open_sample("playhead");
    let none = context(0.0, &[]);

    assert_eq!(
        run(&mut sample.editor, "goToStart", &context(5.0, &[])).expect("run"),
        CommandOutcome::playhead(0.0)
    );
    assert_eq!(
        run(&mut sample.editor, "goToEnd", &none).expect("run"),
        CommandOutcome::playhead(10.0)
    );

    // One frame is 1/30 s; the result is snapped to the frame grid and held
    // at zero.
    let at = |t: f64| CommandContext {
        playhead: t,
        selection: Vec::new(),
        pointer: None,
    };
    assert_eq!(
        run(&mut sample.editor, "stepBack", &at(0.0))
            .expect("run")
            .playhead,
        Some(0.0)
    );
    let forward = run(&mut sample.editor, "stepForward", &at(1.0))
        .expect("run")
        .playhead
        .unwrap();
    assert!((forward - (1.0 + 1.0 / 30.0)).abs() < 1e-9);
    let back = run(&mut sample.editor, "stepBack", &at(1.0))
        .expect("run")
        .playhead
        .unwrap();
    assert!((back - (1.0 - 1.0 / 30.0)).abs() < 1e-9);
    // Off the grid: 0.01 + 1/30 = 0.0433 -> frame 1 (0.0333).
    let snapped = run(&mut sample.editor, "stepForward", &at(0.01))
        .expect("run")
        .playhead
        .unwrap();
    assert!((snapped - 1.0 / 30.0).abs() < 1e-9);

    // Edit points are 0, 1, 2, 3, 6, 8, 10; within half a frame counts as
    // being on the point (EditorModel.swift:1452–1458).
    assert_eq!(
        run(&mut sample.editor, "previousEdit", &at(4.0))
            .expect("run")
            .playhead,
        Some(3.0)
    );
    assert_eq!(
        run(&mut sample.editor, "nextEdit", &at(4.0))
            .expect("run")
            .playhead,
        Some(6.0)
    );
    assert_eq!(
        run(&mut sample.editor, "previousEdit", &at(2.01))
            .expect("run")
            .playhead,
        Some(1.0),
        "2.0 is within half a frame of the playhead, so it is skipped"
    );
    assert_eq!(
        run(&mut sample.editor, "previousEdit", &at(2.06))
            .expect("run")
            .playhead,
        Some(2.0)
    );
    assert_eq!(
        run(&mut sample.editor, "nextEdit", &at(1.0))
            .expect("run")
            .playhead,
        Some(2.0),
        "half a frame past 1.0 skips its own point"
    );
    assert_eq!(
        run(&mut sample.editor, "previousEdit", &at(0.0))
            .expect("run")
            .playhead,
        None,
        "nothing before zero: the playhead stays"
    );
    assert_eq!(
        run(&mut sample.editor, "nextEdit", &at(10.0))
            .expect("run")
            .playhead,
        None,
        "nothing after the last edit"
    );
    assert!(
        labels(&sample.editor).is_empty(),
        "moving the playhead is no undo step"
    );
}

#[test]
fn shell_commands_ask_the_shell_without_touching_the_document() {
    let mut sample = open_sample("shell");
    let none = context(0.0, &[]);
    let expected = [
        ("new", ShellRequest::NewProject),
        ("open", ShellRequest::OpenProject),
        ("saveAs", ShellRequest::SaveAs),
        ("importMedia", ShellRequest::ImportMedia),
        ("export", ShellRequest::ShowExport),
        ("closeTab", ShellRequest::CloseTab),
        ("playPause", ShellRequest::TogglePlay),
        ("loop", ShellRequest::ToggleLoop),
        ("fullScreenViewer", ShellRequest::ToggleFullScreenViewer),
        ("selectTool", ShellRequest::SelectTool),
        ("cutTool", ShellRequest::CutTool),
        ("snapping", ShellRequest::ToggleSnapping),
        ("sticky", ShellRequest::ToggleStickyEdges),
        ("skimming", ShellRequest::ToggleSkimming),
        ("audioScrubbing", ShellRequest::ToggleAudioScrubbing),
        ("thumbnails", ShellRequest::ToggleFilmstrips),
        ("zoomIn", ShellRequest::ZoomIn),
        ("zoomOut", ShellRequest::ZoomOut),
        ("zoomToFit", ShellRequest::ZoomToFit),
    ];
    let revision = sample.editor.revision();
    for (id, request) in expected {
        let outcome = run(&mut sample.editor, id, &none).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(outcome, CommandOutcome::shell(request), "{id}");
    }
    assert_eq!(
        sample.editor.revision(),
        revision,
        "none of these edits the document"
    );
    assert!(labels(&sample.editor).is_empty());
}

#[test]
fn reveal_in_media_picks_the_earliest_selected_clip_with_a_library_item() {
    let mut sample = open_sample("reveal");
    let none = context(0.0, &[]);
    let video_asset = sample.video_asset;
    let music_asset = sample.music_asset;
    let linked = context(0.0, &[sample.sound]);
    assert_eq!(
        run(&mut sample.editor, "revealInMedia", &linked).expect("run"),
        CommandOutcome::shell(ShellRequest::RevealInMedia(video_asset)),
        "the sound's library item is the video's"
    );
    let music = context(0.0, &[sample.music]);
    assert_eq!(
        run(&mut sample.editor, "revealInMedia", &music).expect("run"),
        CommandOutcome::shell(ShellRequest::RevealInMedia(music_asset))
    );
    // music starts at 0, video at 2: music is the earliest.
    let both = context(0.0, &[sample.video, sample.music]);
    assert_eq!(
        run(&mut sample.editor, "revealInMedia", &both).expect("run"),
        CommandOutcome::shell(ShellRequest::RevealInMedia(music_asset))
    );
    // A locked track's clip still reveals (the original doesn't filter it).
    let locked = context(0.0, &[sample.locked]);
    assert_eq!(
        run(&mut sample.editor, "revealInMedia", &locked).expect("run"),
        CommandOutcome::shell(ShellRequest::RevealInMedia(video_asset))
    );
    assert!(labels(&sample.editor).is_empty());
    let _ = none;
}

// ------------------------------------------------------ editing and undo

#[test]
fn split_splits_the_selection_and_its_links_as_one_step() {
    let mut sample = open_sample("split");
    let undo_before = labels(&sample.editor).len();

    // Selected clip under the playhead: only it and its linked sound split.
    let ctx = context(4.0, &[sample.video]);
    assert_eq!(
        run(&mut sample.editor, "split", &ctx).expect("split"),
        CommandOutcome::none()
    );
    assert_eq!(labels(&sample.editor), ["Split at Playhead"]);
    let clips = &sample.editor.project().clips;
    assert_eq!(
        clips.len(),
        7,
        "video and sound became two clips each; music untouched"
    );
    let video_left: Vec<_> = clips
        .iter()
        .filter(|clip| {
            clip.track_id == sample.editor.project().video_tracks[0].id
                && clip.start < 4.0
                && clip.end() > 2.0
        })
        .collect();
    assert_eq!(video_left.len(), 1);
    assert_eq!((video_left[0].start, video_left[0].duration), (2.0, 2.0));
    let music: Vec<_> = clips
        .iter()
        .filter(|clip| {
            clip.id == sample.music
                || (clip.kind == ClipKind::Audio
                    && clip.track_id == sample.editor.project().audio_tracks[1].id)
        })
        .collect();
    assert_eq!(
        music.len(),
        1,
        "music is not linked to the selection: not split"
    );
    assert_eq!(music[0].duration, 8.0);

    // Undo and redo through the commands.
    let can = context(4.0, &[sample.video]);
    assert!(enabled(&sample.editor, "undo", &can));
    assert_eq!(
        run(&mut sample.editor, "undo", &can).expect("undo"),
        CommandOutcome::none()
    );
    assert_eq!(sample.editor.project().clips.len(), 5);
    assert_eq!(
        labels(&sample.editor).len(),
        undo_before,
        "undo popped the step"
    );
    assert!(enabled(&sample.editor, "redo", &can));
    run(&mut sample.editor, "redo", &can).expect("redo");
    assert_eq!(sample.editor.project().clips.len(), 7);

    // Nothing selected: every clip under the playhead splits, music too.
    let mut sample = open_sample("split-all");
    let ctx = context(4.0, &[]);
    run(&mut sample.editor, "split", &ctx).expect("split");
    let clips = &sample.editor.project().clips;
    assert_eq!(clips.len(), 8, "video, sound and music each became two");
    assert_eq!(labels(&sample.editor), ["Split at Playhead"]);

    // Nothing under the playhead: no step.
    let mut sample = open_sample("split-none");
    let ctx = context(7.0, &[sample.tail]);
    run(&mut sample.editor, "split", &ctx).expect("split");
    // Only music (0..8) is under 7.0, unselected: it splits.
    assert_eq!(labels(&sample.editor), ["Split at Playhead"]);

    let mut sample = open_sample("split-nothing");
    let ctx = context(0.0, &[]);
    assert!(!enabled(&sample.editor, "split", &ctx));
    run(&mut sample.editor, "split", &ctx).expect("split");
    assert!(labels(&sample.editor).is_empty());
}

#[test]
fn delete_and_ripple_delete_lift_linked_clips_and_record_one_step() {
    let mut sample = open_sample("delete");
    let ctx = context(4.0, &[sample.video]);
    run(&mut sample.editor, "delete", &ctx).expect("delete");
    assert_eq!(labels(&sample.editor), ["Delete"]);
    let clips = &sample.editor.project().clips;
    assert_eq!(clips.len(), 3, "video and its linked sound are gone");
    assert!(
        clips
            .iter()
            .all(|clip| clip.id != sample.video && clip.id != sample.sound)
    );
    assert!(
        clips.iter().any(|clip| clip.id == sample.locked),
        "the locked track is left alone"
    );
    run(&mut sample.editor, "undo", &ctx).expect("undo");
    assert_eq!(sample.editor.project().clips.len(), 5);

    // Ripple Delete: the tail clip on V1 (8..10) slides left by the 4 s removed.
    let mut sample = open_sample("ripple-delete");
    let ctx = context(4.0, &[sample.sound]);
    run(&mut sample.editor, "rippleDelete", &ctx).expect("ripple delete");
    assert_eq!(labels(&sample.editor), ["Ripple Delete"]);
    let tail = sample
        .editor
        .project()
        .clips
        .iter()
        .find(|clip| clip.id == sample.tail)
        .expect("tail clip");
    assert_eq!(
        (tail.start, tail.duration),
        (4.0, 2.0),
        "slid left to close the gap"
    );
    let music = sample
        .editor
        .project()
        .clips
        .iter()
        .find(|clip| clip.id == sample.music)
        .expect("music");
    assert_eq!(music.start, 0.0, "other tracks stay put");

    // A selection on a locked track: enabled like the original, but no step.
    let mut sample = open_sample("delete-locked");
    let ctx = context(1.5, &[sample.locked]);
    run(&mut sample.editor, "delete", &ctx).expect("delete");
    assert!(labels(&sample.editor).is_empty());
    assert_eq!(sample.editor.project().clips.len(), 5);
    assert!(!sample.editor.is_dirty());
}

#[test]
fn markers_and_in_out_points_are_single_steps() {
    let mut sample = open_sample("markers");
    let before = sample.editor.project().markers().len();

    // Add Marker at 4.0: named "Marker 2" (one is already there).
    let ctx = context(4.0, &[]);
    run(&mut sample.editor, "addMarker", &ctx).expect("add marker");
    assert_eq!(labels(&sample.editor), ["Add Marker"]);
    let markers = sample.editor.project().markers();
    assert_eq!(markers.len(), before + 1);
    assert_eq!(markers.last().expect("new marker").name, "Marker 2");
    assert_eq!(markers.last().expect("new marker").time, 4.0);

    // Off the grid: the playhead snaps to the nearest frame (4.01 -> 4.0).
    let mut sample = open_sample("markers-snap");
    let ctx = context(4.01, &[]);
    run(&mut sample.editor, "addMarker", &ctx).expect("add marker");
    assert_eq!(
        sample.editor.project().markers().last().expect("new").time,
        4.0,
        "4.01 snaps to frame 120"
    );

    // A marker already within half a frame: open its panel instead.
    let mut sample = open_sample("markers-existing");
    let ctx = context(1.0, &[]);
    let outcome = run(&mut sample.editor, "addMarker", &ctx).expect("add marker");
    assert_eq!(
        outcome,
        CommandOutcome::shell(ShellRequest::EditMarker(sample.marker))
    );
    assert!(
        labels(&sample.editor).is_empty(),
        "no marker added, no step"
    );
    assert_eq!(sample.editor.project().markers().len(), 1);

    // Set In / Set Out, then Clear In and Out as one step.
    let mut sample = open_sample("in-out");
    run(&mut sample.editor, "setIn", &context(2.0, &[])).expect("set in");
    run(&mut sample.editor, "setOut", &context(6.0, &[])).expect("set out");
    assert_eq!(labels(&sample.editor), ["Set In", "Set Out"]);
    let project = sample.editor.project();
    assert_eq!(
        (project.in_point, project.out_point),
        (Some(2.0), Some(6.0))
    );
    let ctx = context(0.0, &[]);
    assert!(enabled(&sample.editor, "clearInOut", &ctx));
    run(&mut sample.editor, "clearInOut", &ctx).expect("clear");
    assert_eq!(
        labels(&sample.editor),
        ["Set In", "Set Out", "Clear In and Out"]
    );
    assert_eq!(
        (
            sample.editor.project().in_point,
            sample.editor.project().out_point
        ),
        (None, None)
    );
    assert!(!enabled(&sample.editor, "clearInOut", &ctx));
    // One undo takes both points back.
    run(&mut sample.editor, "undo", &ctx).expect("undo");
    assert_eq!(
        (
            sample.editor.project().in_point,
            sample.editor.project().out_point
        ),
        (Some(2.0), Some(6.0))
    );

    // Setting an in point at or after the out point clears the out point
    // (EditorModel.swift:1260–1266).
    let mut sample = open_sample("in-after-out");
    run(&mut sample.editor, "setIn", &context(2.0, &[])).expect("set in");
    run(&mut sample.editor, "setOut", &context(6.0, &[])).expect("set out");
    run(&mut sample.editor, "setIn", &context(7.0, &[])).expect("set in");
    let project = sample.editor.project();
    assert_eq!((project.in_point, project.out_point), (Some(7.0), None));
    assert_eq!(labels(&sample.editor), ["Set In", "Set Out", "Set In"]);

    // Clear All Markers is one step and empties the list.
    let mut sample = open_sample("clear-markers");
    let ctx = context(0.0, &[]);
    assert!(enabled(&sample.editor, "clearMarkers", &ctx));
    run(&mut sample.editor, "clearMarkers", &ctx).expect("clear markers");
    assert_eq!(labels(&sample.editor), ["Clear All Markers"]);
    assert!(sample.editor.project().markers().is_empty());
    assert!(sample.editor.project().markers.is_none());
    assert!(!enabled(&sample.editor, "clearMarkers", &ctx));
    run(&mut sample.editor, "clearMarkers", &ctx).expect("no-op");
    assert_eq!(
        labels(&sample.editor).len(),
        1,
        "nothing to clear is no step"
    );
}

#[test]
fn save_writes_the_open_file_and_asks_for_a_path_when_there_is_none() {
    // The sample is opened from a file: Save writes it and clears the dirty flag.
    let mut sample = open_sample("save");
    let ctx = context(4.0, &[sample.video]);
    run(&mut sample.editor, "delete", &ctx).expect("delete");
    assert!(sample.editor.is_dirty());
    let outcome = run(&mut sample.editor, "save", &ctx).expect("save");
    assert_eq!(outcome, CommandOutcome::none());
    assert!(!sample.editor.is_dirty());
    let saved = Project::load(&sample.path).expect("saved project reads back");
    assert_eq!(saved.clips.len(), 3, "the delete was written");

    // Nothing open: Save is Save As (the shell asks for a path).
    let mut editor = Editor::empty();
    let outcome = run(&mut editor, "save", &ctx).expect("save");
    assert_eq!(outcome, CommandOutcome::shell(ShellRequest::SaveAs));
    assert_eq!(editor.project_path(), None);
}

#[test]
fn commands_the_project_cannot_do_yet_report_unimplemented() {
    let mut sample = open_sample("unimplemented");
    let ctx = context(4.0, &[sample.video]);
    for id in [
        "detachAudio",
        "duplicate",
        "freezeFrame",
        "rippleTrimStart",
        "rippleTrimEnd",
        "addText",
    ] {
        assert!(
            enabled(&sample.editor, id, &ctx),
            "{id} is enabled per the original"
        );
        match run(&mut sample.editor, id, &ctx) {
            Err(EditorError::Unimplemented(message)) => {
                assert!(message.contains("commands:"), "{id}: {message}");
            }
            other => panic!("{id} should report Unimplemented, got {other:?}"),
        }
        assert!(labels(&sample.editor).is_empty(), "{id} changes nothing");
    }
}

#[test]
fn every_command_runs_on_the_sample_without_panicking() {
    // One fresh sample per command, at a playhead and selection where most
    // editing commands are enabled.
    let unimplemented = [
        "detachAudio",
        "duplicate",
        "freezeFrame",
        "rippleTrimStart",
        "rippleTrimEnd",
        "addText",
    ];
    // Commands that are enabled but legitimately leave the document alone:
    // each has to say why here.
    let exempt_no_op = [(
        "save",
        "writes the open project file; the document state itself does not change",
    )];
    let mut ok = 0;
    for spec in commands() {
        let mut sample = open_sample("every");
        let ctx = context(4.0, &[sample.video]);
        let is_enabled = (spec.enabled)(&sample.editor, &ctx);
        let before_revision = sample.editor.revision();
        let before_project = sample.editor.project().clone();
        let result = (spec.run)(&mut sample.editor, &ctx);
        match result {
            Ok(outcome) => {
                assert!(
                    outcome.playhead.is_none() || outcome.shell.is_none(),
                    "{}: an outcome carries one or the other",
                    spec.id.0
                );
                if is_enabled && outcome == CommandOutcome::none() {
                    let changed = sample.editor.revision() != before_revision
                        || sample.editor.project() != &before_project;
                    let exempt = exempt_no_op.iter().any(|(id, _)| *id == spec.id.0);
                    assert!(
                        changed || exempt,
                        "{}: enabled command returned Ok(none) without changing anything \
                         (and is not a documented exemption)",
                        spec.id.0
                    );
                }
                ok += 1;
            }
            Err(EditorError::Unimplemented(_)) => {
                assert!(
                    unimplemented.contains(&spec.id.0),
                    "{} is not expected to be unimplemented",
                    spec.id.0
                );
            }
            Err(other) => panic!("{} failed: {other}", spec.id.0),
        }
    }
    assert!(ok >= 35, "most commands run: {ok}");
}

// ------------------------------------------- review P1/P2 regressions

struct Custom {
    editor: Editor,
    path: PathBuf,
}

impl Drop for Custom {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn open_custom(name: &str, project: &Project) -> Custom {
    let dir = std::env::temp_dir().join(format!("editroom-editor-commands-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let path = dir.join(format!("{name}.room"));
    std::fs::write(&path, project.to_json()).expect("write project");
    let editor = Editor::open(&path).expect("open project");
    Custom { editor, path }
}

/// A 30 fps project with one video track, one 10 s asset and the clips given
/// as `(start, duration, speed, ramped)`.
fn project_with_clips(name: &str, clips: &[(f64, f64, f64, bool)]) -> Custom {
    let mut project = Project::new(1920, 1080, 30.0);
    let v1 = project.video_tracks[0].id;
    let asset_id = AssetId::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, "clip", 10.0, false));
    for &(start, duration, speed, _ramped) in clips {
        let mut row = clip(
            ClipId::new_v4(),
            v1,
            ClipKind::Video,
            Some(asset_id),
            start,
            duration,
            None,
        );
        row.speed = speed;
        project.clips.push(row);
    }
    let mut project = project;
    if clips.iter().any(|&(_, _, _, ramped)| ramped) {
        let json = project.to_json().replace(
            "\"speed\": 2.0",
            "\"speed\": 2.0, \"ramp\": {\"speed\": 2.0}",
        );
        project = Project::from_json(&json).expect("ramped project");
    }
    open_custom(name, &project)
}

/// P1: goToEnd / previousEdit / nextEdit all honour the
/// `CommandOutcome::playhead` contract: `max(0, snapFrame(t))`.
#[test]
fn playhead_jumps_snap_to_the_frame_grid_and_clamp_at_zero() {
    // Non-grid clip edges at 0.51..1.51 (30 fps snaps them to 0.5 and 1.5).
    let mut sample = project_with_clips("playhead-snap", &[(0.51, 1.0, 1.0, false)]);
    let at = |t: f64| context(t, &[]);
    assert_eq!(
        run(&mut sample.editor, "previousEdit", &at(0.8))
            .expect("run")
            .playhead,
        Some(0.5),
        "0.51 snaps to the frame grid at 0.5"
    );
    assert_eq!(
        run(&mut sample.editor, "nextEdit", &at(0.8))
            .expect("run")
            .playhead,
        Some(1.5),
        "1.51 snaps to 1.5"
    );
    let duration = sample.editor.project().duration();
    assert!((duration - 1.51).abs() < 1e-12);
    assert_eq!(
        run(&mut sample.editor, "goToEnd", &at(0.0))
            .expect("run")
            .playhead,
        Some(1.5),
        "goToEnd snaps the clip's non-grid end to the frame grid"
    );

    // A clip starting before zero: the edit point off the front clamps to 0.
    let mut negative = project_with_clips("playhead-negative", &[(-0.5, 1.0, 1.0, false)]);
    assert_eq!(
        run(&mut negative.editor, "previousEdit", &at(0.0))
            .expect("run")
            .playhead,
        Some(0.0),
        "the edit at -0.5 is clamped to zero"
    );
    assert_eq!(
        run(&mut negative.editor, "nextEdit", &at(-1.0))
            .expect("run")
            .playhead,
        Some(0.0),
        "a jump to a negative edit lands at zero"
    );
    for (id, t) in [("goToEnd", 0.0), ("stepBack", 0.0), ("stepForward", 0.0)] {
        let p = run(&mut negative.editor, id, &at(t))
            .expect("run")
            .playhead
            .expect("playhead");
        assert!(p >= 0.0 && p.is_finite(), "{id}: {p}");
    }
}

/// P1/P2: Split's enabled condition is the same fact as what
/// `Project::split_at_playhead` actually splits — ramped clips, the half-frame
/// window and non-grid playheads included.
#[test]
fn split_enabled_agrees_with_what_split_at_playhead_actually_splits() {
    let mut custom = project_with_clips(
        "split-consistency",
        &[(2.0, 4.0, 1.0, false), (2.0, 4.0, 2.0, true)],
    );
    let clips: Vec<_> = custom
        .editor
        .project()
        .clips
        .iter()
        .map(|clip| (clip.id, clip.speed > 1.5))
        .collect();
    let plain = clips.iter().find(|(_, ramp)| !ramp).expect("plain").0;
    let ramped = clips.iter().find(|(_, ramp)| *ramp).expect("ramped").0;

    let playheads = [
        0.0, 1.5, 2.0, 2.01, 2.016, 2.02, 3.0, 4.0, 4.007, 5.98, 5.99, 6.0, 7.0,
    ];
    let selections: Vec<Vec<ClipId>> = vec![
        Vec::new(),
        vec![plain],
        vec![ramped],
        vec![plain, ramped],
        vec![plain, plain],
    ];
    for t in playheads {
        for selection in &selections {
            let mut expected_project = custom.editor.project().clone();
            let expected = expected_project
                .split_at_playhead(t, selection)
                .expect("split_at_playhead");
            let ctx = context(t, selection);
            let is_enabled = enabled(&custom.editor, "split", &ctx);
            assert_eq!(
                is_enabled,
                !expected.is_empty(),
                "t={t} selection={selection:?}: enabled disagrees with split_at_playhead"
            );
            if is_enabled {
                let before = labels(&custom.editor).len();
                let revision = custom.editor.revision();
                let outcome = run(&mut custom.editor, "split", &ctx).expect("split");
                assert_eq!(outcome, CommandOutcome::none());
                assert_eq!(
                    labels(&custom.editor).len(),
                    before + 1,
                    "t={t}: an enabled split records one undo step"
                );
                assert_ne!(custom.editor.revision(), revision);
                assert!(custom.editor.undo());
                assert_eq!(
                    custom.editor.project().clips.len(),
                    2,
                    "undone back to the input"
                );
            } else {
                let before = labels(&custom.editor).len();
                let outcome = run(&mut custom.editor, "split", &ctx).expect("split");
                assert_eq!(outcome, CommandOutcome::none());
                assert_eq!(
                    labels(&custom.editor).len(),
                    before,
                    "t={t}: a disabled split records no step"
                );
            }
        }
    }

    // The named cases explicitly: ramped only, half-frame window, non-grid.
    let ramped_ctx = context(4.0, &[ramped]);
    assert!(!enabled(&custom.editor, "split", &ramped_ctx));
    assert_eq!(
        run(&mut custom.editor, "split", &ramped_ctx).expect("split"),
        CommandOutcome::none()
    );
    assert!(
        labels(&custom.editor).is_empty(),
        "a ramped clip does not split"
    );

    let half_ctx = context(2.01, &[plain]);
    assert!(
        !enabled(&custom.editor, "split", &half_ctx),
        "2.01 is within half a frame of the clip's start at 2.0"
    );
    let gridless = context(4.007, &[plain]);
    assert!(enabled(&custom.editor, "split", &gridless));
    run(&mut custom.editor, "split", &gridless).expect("split");
    assert_eq!(
        labels(&custom.editor),
        ["Split at Playhead"],
        "a non-grid playhead splits when it is clear of the edges"
    );
}

/// P2: with no usable frame rate the commands never divide by zero or produce
/// a non-finite playhead.
#[test]
fn commands_survive_a_zero_frame_rate() {
    let mut project = Project::new(1920, 1080, 0.0);
    let v1 = project.video_tracks[0].id;
    let asset_id = AssetId::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, "clip", 10.0, false));
    let id = ClipId::new_v4();
    project.clips.push(clip(
        id,
        v1,
        ClipKind::Video,
        Some(asset_id),
        1.0,
        2.0,
        None,
    ));
    let mut custom = open_custom("zero-fps", &project);
    let at = |t: f64| context(t, &[]);
    for id in [
        "stepBack",
        "stepForward",
        "goToStart",
        "goToEnd",
        "previousEdit",
        "nextEdit",
    ] {
        if let Some(t) = run(&mut custom.editor, id, &at(1.5)).expect("run").playhead {
            assert!(t.is_finite() && t >= 0.0, "{id}: {t}");
        }
    }
    // Split has no half-frame window to work with at fps 0; the project's own
    // splitter produces nothing there, so enabled is false rather than
    // promising a no-op.
    assert!(
        !enabled(&custom.editor, "split", &context(1.5, &[id])),
        "split is disabled when the project's half-frame window is unusable"
    );
    // Ripple trim's range check cannot subtract an infinity.
    let _ = enabled(&custom.editor, "rippleTrimStart", &at(1.5));
    let _ = enabled(&custom.editor, "rippleTrimEnd", &at(1.5));
    // Add Marker records the un-snapped playhead instead of letting the
    // project's unguarded snap divide by zero.
    run(&mut custom.editor, "addMarker", &at(1.5)).expect("addMarker");
    let marker = &custom.editor.project().markers()[0];
    assert!(marker.time.is_finite());
    assert_eq!(marker.time, 1.5);
    assert_eq!(labels(&custom.editor), ["Add Marker"]);
}
