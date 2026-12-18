//! The editing operations, each checked against the original's semantics
//! (`Model/EditorModel.swift`, `Model/Project.swift`).

use std::collections::BTreeMap;

use uuid::Uuid;

use editroom_project::{
    Clip, ClipKind, EditError, MIN_CLIP, MediaAsset, MediaKind, Project, TrackKind,
};

/// A video asset with sound: 3.7 s at 25 fps.
fn asset(id: Uuid, kind: MediaKind, duration: f64, has_audio: bool) -> MediaAsset {
    MediaAsset {
        id,
        path: "/Volumes/Media/a.mov".to_string(),
        relative_path: None,
        playable_path: None,
        name: "A".to_string(),
        kind,
        duration,
        width: 1920,
        height: 1080,
        fps: 25.0,
        has_audio,
        bookmark: None,
        other: BTreeMap::new(),
    }
}

fn clip(
    track_id: Uuid,
    kind: ClipKind,
    asset_id: Option<Uuid>,
    start: f64,
    duration: f64,
    link_id: Option<Uuid>,
) -> Clip {
    Clip {
        id: Uuid::new_v4(),
        track_id,
        kind,
        asset_id,
        start,
        duration,
        source_start: 0.0,
        speed: 1.0,
        gain_db: 0.0,
        fade_in: 0.0,
        fade_out: 0.0,
        link_id,
        other: BTreeMap::new(),
    }
}

/// An empty project (2 video + 2 audio tracks) plus its track ids.
fn fresh() -> (Project, [Uuid; 4]) {
    let project = Project::new(1920, 1080, 25.0);
    let ids = [
        project.video_tracks[0].id,
        project.video_tracks[1].id,
        project.audio_tracks[0].id,
        project.audio_tracks[1].id,
    ];
    (project, ids)
}

#[test]
fn append_asset_puts_video_and_its_sound_on_both_tracks() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 3.7, true));

    let created = project
        .append_asset(asset_id, v1, a1)
        .expect("append onto empty tracks");
    assert_eq!(created.len(), 2);
    let video = project.clip(created[0]).expect("video clip").clone();
    let audio = project.clip(created[1]).expect("audio clip").clone();
    assert_eq!(video.kind, ClipKind::Video);
    assert_eq!(audio.kind, ClipKind::Audio);
    assert_eq!(video.track_id, v1);
    assert_eq!(audio.track_id, a1);
    // Media length snapped down to whole frames of 25 fps: 3.7 * 25 = 92.5 -> 92/25.
    assert_eq!(video.duration, 92.0 / 25.0);
    assert_eq!(audio.duration, video.duration);
    assert_eq!(video.start, 0.0);
    assert_eq!(audio.start, 0.0, "the sound plays in step with the picture");
    assert_eq!(video.link_id, audio.link_id, "the pair shares one link");
    assert!(video.link_id.is_some());

    // A second append lands after the first, and its pair gets a new link.
    let other = Uuid::new_v4();
    project
        .assets
        .push(asset(other, MediaKind::Video, 1.0, true));
    let second = project.append_asset(other, v1, a1).expect("second append");
    let second_video = project.clip(second[0]).expect("clip");
    assert_eq!(second_video.start, 92.0 / 25.0);
    assert_ne!(second_video.link_id, video.link_id);
}

#[test]
fn append_asset_routes_audio_and_stills_by_kind() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let audio_only = Uuid::new_v4();
    project
        .assets
        .push(asset(audio_only, MediaKind::Audio, 10.0, true));
    let created = project
        .append_asset(audio_only, v1, a1)
        .expect("audio-only asset");
    assert_eq!(created.len(), 1);
    let clip = project.clip(created[0]).expect("clip");
    assert_eq!(clip.kind, ClipKind::Audio);
    assert_eq!(clip.track_id, a1);
    assert_eq!(clip.link_id, None);

    let image = Uuid::new_v4();
    project
        .assets
        .push(asset(image, MediaKind::Image, 0.0, false));
    let created = project.append_asset(image, v1, a1).expect("still");
    let clip = project.clip(created[0]).expect("clip");
    assert_eq!(clip.kind, ClipKind::Image);
    assert_eq!(clip.track_id, v1);
    assert_eq!(clip.duration, 5.0, "stills play 5 seconds");
    assert!(!clip.uses_source());

    // A silent video gets no audio clip.
    let silent = Uuid::new_v4();
    project
        .assets
        .push(asset(silent, MediaKind::Video, 2.0, false));
    let created = project.append_asset(silent, v1, a1).expect("silent video");
    assert_eq!(created.len(), 1);
    assert_eq!(
        project.clip(created[0]).expect("clip").kind,
        ClipKind::Video
    );
}

#[test]
fn append_asset_validates_tracks_and_assets() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 3.0, true));

    let missing = Uuid::new_v4();
    assert!(
        matches!(
            project.append_asset(missing, v1, a1),
            Err(EditError::AssetNotFound(id)) if id == missing
        ),
        "a missing asset is an error naming it"
    );
    assert!(project.clips.is_empty(), "failed attempts add nothing");
}

#[test]
fn append_asset_rejects_wrong_or_missing_or_locked_tracks() {
    let (mut project, [_, v2, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 3.0, true));

    assert!(matches!(
        project.append_asset(asset_id, a1, a1),
        Err(EditError::WrongTrackKind {
            expected: TrackKind::Video,
            ..
        })
    ));
    assert!(matches!(
        project.append_asset(asset_id, Uuid::new_v4(), a1),
        Err(EditError::TrackNotFound(_))
    ));
    project.set_locked(v2, true).expect("lock");
    assert!(matches!(
        project.append_asset(asset_id, v2, a1),
        Err(EditError::TrackLocked { .. })
    ));
    // Nothing was added by the failed attempts.
    assert!(project.clips.is_empty());
}

#[test]
fn split_makes_two_pieces_with_reset_fades_and_source() {
    let (mut project, [v1, _, _, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 20.0, false));
    let mut base = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 10.0, None);
    base.source_start = 2.0;
    base.speed = 2.0;
    base.fade_in = 3.0;
    base.fade_out = 4.0;
    base.other.insert(
        "grade".to_string(),
        serde_json::json!({"look": "filmPrint"}),
    );
    let left_id = base.id;
    project.clips.push(base);

    let created = project.split(left_id, 4.0).expect("split");
    assert_eq!(created.len(), 1);
    let left = project.clips.iter().find(|c| c.start == 0.0).expect("left");
    let right = project.clip(created[0]).expect("right");
    assert_eq!(left.end(), 4.0);
    assert_eq!(left.fade_out, 0.0, "the left piece drops its fade-out");
    assert_eq!(right.start, 4.0);
    assert_eq!(right.duration, 6.0);
    assert_eq!(right.fade_in, 0.0, "the right piece drops its fade-in");
    // sourceStart follows the speed: 2 + (4 - 0) * 2 = 10.
    assert_eq!(right.source_start, 10.0);
    assert_eq!(left.source_start, 2.0);
    // Unmodelled fields carry over to both pieces.
    assert_eq!(right.other.get("grade"), left.other.get("grade"));
}

#[test]
fn split_moves_linked_partners_to_one_new_link() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 20.0, true));
    let link = Uuid::new_v4();
    let v = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 10.0, Some(link));
    let a = clip(a1, ClipKind::Audio, Some(asset_id), 0.0, 10.0, Some(link));
    let v_id = v.id;
    project.clips.push(v);
    project.clips.push(a);

    let created = project.split(v_id, 4.0).expect("split");
    assert_eq!(
        created.len(),
        2,
        "one call splits the clip and its linked partner, one right piece each"
    );
    let right_video = project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Video && c.start == 4.0)
        .expect("right video");
    let right_audio = project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Audio && c.start == 4.0)
        .expect("right audio");
    assert_eq!(
        right_video.link_id, right_audio.link_id,
        "both right pieces share one new link"
    );
    assert_ne!(
        right_video.link_id,
        Some(link),
        "the new link differs from the old"
    );
    let left_audio = project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Audio && c.start == 0.0)
        .expect("left audio");
    assert_eq!(
        left_audio.link_id,
        Some(link),
        "left pieces keep the old link"
    );
}

#[test]
fn split_near_an_edge_or_off_the_clip_is_a_no_op() {
    let (mut project, [v1, _, _, _]) = fresh();
    project
        .clips
        .push(clip(v1, ClipKind::Video, None, 0.0, 10.0, None));
    let id = project.clips[0].id;
    let frame = 0.5 / project.fps;
    // Within half a frame of the start: nothing to split, like the original.
    assert_eq!(
        project.split(id, frame - 1e-9).expect("at start edge"),
        Vec::<Uuid>::new()
    );
    assert_eq!(
        project.split(id, 10.0 + 1.0).expect("past the end"),
        Vec::<Uuid>::new()
    );
    assert_eq!(project.clips.len(), 1, "the clip is untouched");
    assert!(matches!(
        project.split(Uuid::new_v4(), 1.0),
        Err(EditError::ClipNotFound(_))
    ));
}

#[test]
fn split_at_playhead_takes_the_selection_or_everything_under() {
    let (mut project, [v1, v2, _, _]) = fresh();
    project
        .clips
        .push(clip(v1, ClipKind::Video, None, 0.0, 10.0, None));
    project
        .clips
        .push(clip(v2, ClipKind::Text, None, 0.0, 10.0, None));
    let on_v1 = project.clips[0].id;

    // Only the selected clip's track splits.
    let created = project
        .split_at_playhead(5.0, &[on_v1])
        .expect("selected split");
    assert_eq!(created.len(), 1);
    assert_eq!(project.clips.len(), 3);
    let text_clip = project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Text)
        .expect("text");
    assert_eq!(
        text_clip.duration, 10.0,
        "the unselected track is untouched"
    );

    // A selection that intersects nothing under the playhead falls back to
    // every clip under it, like the original (`selected.isEmpty ? under :
    // selected`).
    let not_under = project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Video && c.start == 5.0)
        .expect("right piece")
        .id;
    let created = project
        .split_at_playhead(2.0, &[not_under])
        .expect("fallback split");
    assert_eq!(created.len(), 2, "both clips crossing 2.0 split");

    // No selection: every clip under the playhead splits (two are).
    let created = project
        .split_at_playhead(7.5, &[])
        .expect("split all under");
    assert_eq!(created.len(), 2);
    assert_eq!(project.clips.len(), 7);
    // Locked tracks are left alone.
    project.set_locked(v2, true).expect("lock");
    let created = project
        .split_at_playhead(3.0, &[])
        .expect("split around locked");
    assert_eq!(created.len(), 1, "only the unlocked track's clip splits");
    assert!(
        created
            .iter()
            .all(|id| project.clip(*id).map(|c| c.track_id) != Some(v2)),
        "no new piece lands on the locked track"
    );
}

#[test]
fn trim_head_and_tail_move_start_duration_source() {
    let (mut project, [v1, _, _, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 20.0, false));
    let mut base = clip(v1, ClipKind::Video, Some(asset_id), 2.0, 8.0, None);
    base.source_start = 4.0;
    base.speed = 1.0;
    base.fade_out = 9.0;
    let id = base.id;
    project.clips.push(base);

    project.trim_head(id, 5.0).expect("head trim");
    let trimmed = project.clip(id).expect("clip");
    assert_eq!(trimmed.start, 5.0);
    assert_eq!(trimmed.duration, 5.0);
    assert_eq!(trimmed.source_start, 7.0);
    assert_eq!(trimmed.fade_out, 5.0, "fades clamp to the new duration");

    project.trim_tail(id, 7.0).expect("tail trim");
    let trimmed = project.clip(id).expect("clip");
    assert_eq!(trimmed.duration, 2.0);
    assert_eq!(
        trimmed.source_start, 7.0,
        "the tail trim keeps the source in point"
    );
}

#[test]
fn trim_enforces_minimum_length_and_source_bounds() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 6.0, false));
    project
        .clips
        .push(clip(v1, ClipKind::Video, Some(asset_id), 0.0, 5.0, None));
    let id = project.clips[0].id;

    // Past the end of the clip: shorter than the minimum.
    assert!(matches!(
        project.trim_head(id, 5.0 - MIN_CLIP + 1e-6),
        Err(EditError::TrimTooShort { .. })
    ));
    assert!(matches!(
        project.trim_tail(id, MIN_CLIP - 1e-6),
        Err(EditError::TrimTooShort { .. })
    ));
    // Past the source's start / duration.
    assert!(matches!(
        project.trim_head(id, -1.0),
        Err(EditError::TrimBeyondSource { source_limit, .. }) if source_limit == 0.0
    ));
    assert!(matches!(
        project.trim_tail(id, 7.0),
        Err(EditError::TrimBeyondSource { source_limit, .. }) if source_limit == 6.0
    ));
    // Exactly at the minimum is fine: max(MIN_CLIP, 1/fps) at 25 fps.
    let min_dur = MIN_CLIP.max(1.0 / project.fps);
    project.trim_tail(id, min_dur).expect("min length");
    assert_eq!(project.clip(id).expect("clip").duration, min_dur);
    // Unknown clips are errors naming the clip.
    let unknown = Uuid::new_v4();
    assert!(matches!(
        project.trim_head(unknown, 1.0),
        Err(EditError::ClipNotFound(missing)) if missing == unknown
    ));

    // Audio clips carry the same source limits.
    project
        .clips
        .push(clip(a1, ClipKind::Audio, Some(asset_id), 0.0, 5.0, None));
    let audio = project.clips[1].id;
    assert!(matches!(
        project.trim_tail(audio, 9.0),
        Err(EditError::TrimBeyondSource { .. })
    ));

    // Clips that don't play a source have no source limit; a freeze frame
    // doesn't move sourceStart.
    let mut frozen = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 5.0, None);
    frozen.source_start = 3.0;
    frozen
        .other
        .insert("freeze".to_string(), serde_json::json!(true));
    let frozen_id = frozen.id;
    project.clips.push(frozen);
    project
        .trim_tail(frozen_id, 9.0)
        .expect("freeze has no source limit");
    assert_eq!(project.clip(frozen_id).expect("clip").duration, 9.0);
    assert_eq!(
        project.clip(frozen_id).expect("clip").source_start,
        3.0,
        "freezes keep their source start"
    );

    // A speed-ramped clip refuses to trim.
    let mut ramped = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 5.0, None);
    ramped
        .other
        .insert("ramp".to_string(), serde_json::json!({"speed": 2}));
    let ramped_id = ramped.id;
    project.clips.push(ramped);
    assert!(matches!(
        project.trim_head(ramped_id, 1.0),
        Err(EditError::SpeedRampUnsupported { .. })
    ));
}

#[test]
fn delete_lifts_and_ripple_delete_closes_the_gap() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 30.0, true));
    let link = Uuid::new_v4();
    let first = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 4.0, Some(link));
    let first_audio = clip(a1, ClipKind::Audio, Some(asset_id), 0.0, 4.0, Some(link));
    let second = clip(v1, ClipKind::Video, Some(asset_id), 4.0, 4.0, None);
    let second_id = second.id;
    let first_id = first.id;
    project.clips.push(first);
    project.clips.push(first_audio);
    project.clips.push(second);

    // Lift: the video clip and its linked sound go, nothing moves.
    project.delete(&[first_id]).expect("lift");
    assert_eq!(project.clips.len(), 1);
    let survivor = project.clip(second_id).expect("clip");
    assert_eq!(survivor.start, 4.0, "lift leaves the gap");

    // Ripple: what follows slides left by the removed length.
    let third = clip(v1, ClipKind::Video, Some(asset_id), 8.0, 2.0, None);
    let third_id = third.id;
    project.clips.push(third);
    project.ripple_delete(&[second_id]).expect("ripple");
    let survivor = project.clip(third_id).expect("clip");
    assert_eq!(
        survivor.start, 4.0,
        "the clip after the deletion closes up by 4s"
    );
}

#[test]
fn delete_keeps_clips_on_locked_tracks() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 4.0, true));
    let link = Uuid::new_v4();
    let v = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 4.0, Some(link));
    let a = clip(a1, ClipKind::Audio, Some(asset_id), 0.0, 4.0, Some(link));
    let v_id = v.id;
    project.clips.push(v);
    project.clips.push(a);
    project.set_locked(v1, true).expect("lock");

    project
        .ripple_delete(&[v_id])
        .expect("delete around the locked track");
    assert_eq!(project.clips.len(), 1, "the locked track's clip stays");
    let left = project.clips[0].clone();
    assert_eq!(left.track_id, v1);
}

#[test]
fn markers_snap_and_refuse_duplicates() {
    let (mut project, _) = fresh();
    let marker = project.add_marker(2.04, "First").expect("marker");
    assert_eq!(
        marker.time, 2.04,
        "markers snap to the frame grid (51/25 s)"
    );
    assert_eq!(project.markers().len(), 1);

    // Within half a frame of it: rejected, naming the time.
    assert!(matches!(
        project.add_marker(2.02, "Again"),
        Err(EditError::MarkerAlreadyAt { .. })
    ));

    // The last marker deleted empties `markers` back to none.
    project.delete_marker(marker.id);
    assert_eq!(project.markers().len(), 0);
    assert!(
        project.markers.is_none(),
        "no markers means none, like the original"
    );

    // Deleting an unknown id is a no-op.
    project.add_marker(1.0, "Keep").expect("marker");
    project.delete_marker(Uuid::new_v4());
    assert_eq!(project.markers().len(), 1);
}

#[test]
fn in_out_points_and_track_switches_set() {
    let (mut project, [v1, _, _, _]) = fresh();
    project.set_in_point(Some(1.5));
    project.set_out_point(Some(8.0));
    assert_eq!(project.in_point, Some(1.5));
    assert_eq!(project.out_point, Some(8.0));
    project.set_out_point(None);
    assert_eq!(project.out_point, None);

    project.set_muted(v1, true).expect("mute");
    assert!(project.track(v1).expect("track").muted);
    project.set_solo(v1, true).expect("solo");
    project.set_hidden(v1, true).expect("hide");
    assert!(project.track(v1).expect("track").hidden);
    project.set_locked(v1, true).expect("lock");
    assert!(project.is_locked(v1));
    assert!(matches!(
        project.set_muted(Uuid::new_v4(), true),
        Err(EditError::TrackNotFound(_))
    ));

    project
        .clips
        .push(clip(v1, ClipKind::Video, None, 0.0, 1.0, None));
    project
        .set_clip_gain(project.clips[0].id, -3.5)
        .expect("gain");
    assert_eq!(
        project.clip(project.clips[0].id).expect("clip").gain_db,
        -3.5
    );
    assert!(matches!(
        project.set_clip_gain(Uuid::new_v4(), 0.0),
        Err(EditError::ClipNotFound(_))
    ));
}

#[test]
fn errors_display_specifically() {
    let unknown = Uuid::new_v4();
    assert_eq!(
        EditError::ClipNotFound(unknown).to_string(),
        format!("clip {unknown} is not in the project")
    );
    assert_eq!(
        EditError::TrimTooShort {
            clip_id: unknown,
            to: 1.0,
            min_duration: MIN_CLIP
        }
        .to_string(),
        format!(
            "trim of clip {unknown} to 1.000000s would leave it shorter than the minimum {:.6}s",
            MIN_CLIP
        )
    );
    assert!(format!("{}", EditError::BadDocument("no version".into())).contains("no version"));
}

#[test]
fn trim_stops_at_neighbours_on_the_same_track() {
    let (mut project, [v1, _, _, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 20.0, false));
    let first = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 4.0, None);
    let mut second = clip(v1, ClipKind::Video, Some(asset_id), 4.0, 4.0, None);
    second.source_start = 4.0;
    let (first_id, second_id) = (first.id, second.id);
    project.clips.push(first);
    project.clips.push(second);

    // The first clip's tail cannot grow into the second one.
    assert!(matches!(
        project.trim_tail(first_id, 5.0),
        Err(EditError::TrimOverlap { limit, .. }) if (limit - 4.0).abs() < 1e-9
    ));
    // The second clip's head cannot grow into the first one (the source has
    // room, so the neighbour is what stops it).
    assert!(matches!(
        project.trim_head(second_id, 3.0),
        Err(EditError::TrimOverlap { limit, .. }) if (limit - 4.0).abs() < 1e-9
    ));
    assert_eq!(project.clip(first_id).expect("first").end(), 4.0);
    assert_eq!(project.clip(second_id).expect("second").start, 4.0);
    // Trimming away from the neighbour is fine.
    project.trim_tail(first_id, 3.0).expect("shorten");
    project.trim_head(second_id, 5.0).expect("shorten");
    assert_eq!(project.clip(first_id).expect("first").end(), 3.0);
    assert_eq!(project.clip(second_id).expect("second").start, 5.0);
}

#[test]
fn trim_ignores_clips_moving_with_the_group_or_sharing_its_link() {
    let (mut project, [v1, _, _, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 20.0, true));
    let link = Uuid::new_v4();
    let first = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 4.0, Some(link));
    let second = clip(v1, ClipKind::Video, Some(asset_id), 4.0, 4.0, Some(link));
    let first_id = first.id;
    project.clips.push(first);
    project.clips.push(second);

    // A single trim ignores the same link group when checking neighbours
    // (the original's `trimLimits` excludes the linked clips moving along).
    project
        .trim_tail(first_id, 5.0)
        .expect("same link group does not block the trim");
    assert_eq!(project.clip(first_id).expect("first").end(), 5.0);

    // A group trim moves every listed clip by the same delta and excludes
    // all of them from each other's neighbour checks.
    let mut project2 = {
        let (mut p, [v1, _, _, _]) = fresh();
        p.assets.push(asset(asset_id, MediaKind::Video, 20.0, true));
        p.clips
            .push(clip(v1, ClipKind::Video, Some(asset_id), 0.0, 4.0, None));
        p.clips
            .push(clip(v1, ClipKind::Video, Some(asset_id), 4.0, 4.0, None));
        p
    };
    let ids: Vec<Uuid> = project2.clips.iter().map(|c| c.id).collect();
    project2
        .trim_group_tail(&ids, 5.0)
        .expect("group moves together");
    assert!((project2.clip(ids[0]).expect("a").end() - 5.0).abs() < 1e-9);
    assert!((project2.clip(ids[1]).expect("b").end() - 9.0).abs() < 1e-9);
}

#[test]
fn trim_minimum_length_follows_the_frame_rate() {
    let (mut project, [v1, _, _, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 10.0, false));
    let id = Uuid::new_v4();
    let mut c = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 5.0, None);
    c.id = id;
    project.clips.push(c);

    // 1/60 s is longer than MIN_CLIP but shorter than a 25 fps frame.
    let frame_min = MIN_CLIP.max(1.0 / project.fps);
    assert!(frame_min > MIN_CLIP);
    assert!(matches!(
        project.trim_tail(id, 1.0 / 60.0),
        Err(EditError::TrimTooShort { min_duration, .. })
            if (min_duration - frame_min).abs() < 1e-12
    ));
    assert_eq!(project.clip(id).expect("clip").duration, 5.0);

    // At 60 fps the floor is the frame itself (1/60 s), which is allowed.
    project.fps = 60.0;
    project
        .trim_tail(id, MIN_CLIP)
        .expect("one frame at 60 fps");
    assert!((project.clip(id).expect("clip").duration - MIN_CLIP).abs() < 1e-12);
}

#[test]
fn trim_head_never_starts_an_image_or_freeze_before_zero() {
    let (mut project, [v1, _, _, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 10.0, false));
    let image = clip(v1, ClipKind::Image, None, 0.0, 5.0, None);
    let mut frozen = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 5.0, None);
    frozen.source_start = 3.0;
    frozen
        .other
        .insert("freeze".to_string(), serde_json::json!(true));
    let (image_id, frozen_id) = (image.id, frozen.id);
    project.clips.push(image);
    project.clips.push(frozen);

    assert!(matches!(
        project.trim_head(image_id, -1.0),
        Err(EditError::TrimOverlap { limit, .. }) if limit == 0.0
    ));
    assert!(matches!(
        project.trim_head(frozen_id, -1.0),
        Err(EditError::TrimOverlap { limit, .. }) if limit == 0.0
    ));
    assert_eq!(project.clip(image_id).expect("image").start, 0.0);
    assert_eq!(project.clip(frozen_id).expect("freeze").start, 0.0);
}

#[test]
fn trim_group_moves_every_clip_or_none() {
    let (mut project, [v1, _, a1, _]) = fresh();
    let asset_id = Uuid::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, 20.0, true));
    let link = Uuid::new_v4();
    let video = clip(v1, ClipKind::Video, Some(asset_id), 0.0, 10.0, Some(link));
    let audio = clip(a1, ClipKind::Audio, Some(asset_id), 0.0, 10.0, Some(link));
    let (v_id, a_id) = (video.id, audio.id);
    project.clips.push(video);
    project.clips.push(audio);

    project
        .trim_group_tail(&[v_id, a_id], 6.0)
        .expect("tail trims both");
    assert_eq!(project.clip(v_id).expect("v").end(), 6.0);
    assert_eq!(project.clip(a_id).expect("a").end(), 6.0);
    project
        .trim_group_head(&[v_id, a_id], 2.0)
        .expect("head trims both");
    for id in [v_id, a_id] {
        let clip = project.clip(id).expect("clip");
        assert_eq!((clip.start, clip.duration), (2.0, 4.0));
        assert_eq!(clip.source_start, 2.0);
    }

    let before = project.clone();
    assert!(matches!(
        project.trim_group_tail(&[v_id, a_id], 20.5),
        Err(EditError::TrimBeyondSource { .. })
    ));
    assert!(project == before, "a failed group trim changes nothing");
    assert!(matches!(
        project.trim_group_tail(&[v_id, Uuid::new_v4()], 5.0),
        Err(EditError::ClipNotFound(_))
    ));
    assert!(project == before);
}
