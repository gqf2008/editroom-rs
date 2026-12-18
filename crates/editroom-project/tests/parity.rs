//! The full-parity editing operations: move, ripple and sticky trim, freeze
//! frames, duplicate, titles, reverse, transitions, speed retiming, grade
//! and property paste, captions and level matching — checked against the
//! original's `Model/Project.swift` and `Model/EditorModel.swift`.

use std::collections::BTreeMap;

use uuid::Uuid;

use editroom_project::{
    Clip, ClipKind, ColorGrade, EditError, Equalizer, EqualizerPreset, ExportSettings, FadeCurve,
    HueSaturation, LevelsAdjust, MediaAsset, MediaKind, MoveOptions, Project, SpeedRamp, TextStyle,
    TrackKind, Transition, TransitionKind,
};

const EPS: f64 = 1e-6;

fn asset(id: Uuid, kind: MediaKind, duration: f64, has_audio: bool) -> MediaAsset {
    MediaAsset {
        id,
        path: format!("/media/{id}.mov"),
        relative_path: None,
        playable_path: None,
        name: "media".into(),
        kind,
        duration,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio,
        bookmark: None,
        other: BTreeMap::new(),
    }
}

fn clip(track: Uuid, kind: ClipKind, asset: Option<Uuid>, start: f64, duration: f64) -> Clip {
    Clip {
        id: Uuid::new_v4(),
        track_id: track,
        kind,
        asset_id: asset,
        start,
        duration,
        ..Clip::default()
    }
}

struct Fixture {
    project: Project,
    v1: Uuid,
    v2: Uuid,
    a1: Uuid,
    a2: Uuid,
    video_asset: Uuid,
    audio_asset: Uuid,
}

fn fixture() -> Fixture {
    let mut project = Project::new(1920, 1080, 30.0);
    let video_asset = Uuid::new_v4();
    let audio_asset = Uuid::new_v4();
    project
        .assets
        .push(asset(video_asset, MediaKind::Video, 20.0, true));
    project
        .assets
        .push(asset(audio_asset, MediaKind::Audio, 20.0, true));
    let v1 = project.video_tracks[0].id;
    let v2 = project.video_tracks[1].id;
    let a1 = project.audio_tracks[0].id;
    let a2 = project.audio_tracks[1].id;
    Fixture {
        project,
        v1,
        v2,
        a1,
        a2,
        video_asset,
        audio_asset,
    }
}

fn at(clip: &Clip) -> (f64, f64) {
    (clip.start, clip.end())
}

fn assert_pair(clip: &Clip, start: f64, end: f64) {
    assert!(
        (clip.start - start).abs() < EPS && (clip.end() - end).abs() < EPS,
        "expected {start}..{end}, got {}..{}",
        clip.start,
        clip.end()
    );
}

#[test]
fn move_clips_moves_linked_group_clamps_snaps_and_validates_tracks() {
    let mut f = fixture();
    let link = Uuid::new_v4();
    let mut video = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 2.0);
    video.link_id = Some(link);
    let mut sound = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 2.0);
    sound.link_id = Some(link);
    let other = clip(f.v1, ClipKind::Video, Some(f.video_asset), 4.0, 2.0);
    let (vid, sid, oid) = (video.id, sound.id, other.id);
    f.project.clips.extend([video, sound, other]);

    // Moving the video moves its linked sound by the same delta.
    let applied = f
        .project
        .move_clips(&[vid], 1.0, MoveOptions::default())
        .expect("move");
    assert_eq!(applied, 1.0);
    assert_pair(f.project.clip(vid).expect("v"), 1.0, 3.0);
    assert_pair(f.project.clip(sid).expect("s"), 1.0, 3.0);
    assert_pair(f.project.clip(oid).expect("o"), 4.0, 6.0);

    // Snapping pulls the moved edge to a stationary edge within tolerance:
    // vid 1..3 + 1.1 would end at 4.1; other starts at 4.0.
    let applied = f
        .project
        .move_clips(
            &[vid],
            1.1,
            MoveOptions {
                track_delta: 0,
                snap_tolerance: Some(0.2),
            },
        )
        .expect("snapped move");
    assert!((applied - 1.0).abs() < 1e-9, "snapped delta {applied}");
    assert_pair(f.project.clip(vid).expect("v"), 2.0, 4.0);

    // Time boundary: never before zero.
    let applied = f
        .project
        .move_clips(&[vid], -100.0, MoveOptions::default())
        .expect("clamped move");
    assert!((applied + 2.0).abs() < 1e-9, "{applied}");
    assert_pair(f.project.clip(vid).expect("v"), 0.0, 2.0);
    assert_pair(f.project.clip(sid).expect("s"), 0.0, 2.0);

    // Overwriting: dropped onto the other clip, the other clip is trimmed.
    let applied = f
        .project
        .move_clips(&[vid], 3.0, MoveOptions::default())
        .expect("overwrite move");
    assert_eq!(applied, 3.0);
    assert_pair(f.project.clip(vid).expect("v"), 3.0, 5.0);
    assert_pair(f.project.clip(oid).expect("other"), 5.0, 6.0);

    // Track move: V1 to V2 takes the sound from A1 to A2 too.
    let applied = f
        .project
        .move_clips(
            &[vid],
            0.0,
            MoveOptions {
                track_delta: 1,
                snap_tolerance: None,
            },
        )
        .expect("track move");
    assert_eq!(applied, 0.0);
    assert_eq!(f.project.clip(vid).expect("v").track_id, f.v2);
    assert_eq!(f.project.clip(sid).expect("s").track_id, f.a2);

    // Out-of-range track move is refused without changing anything.
    let before = f.project.clone();
    let err = f
        .project
        .move_clips(
            &[vid],
            0.0,
            MoveOptions {
                track_delta: 5,
                snap_tolerance: None,
            },
        )
        .expect_err("out of range");
    assert!(matches!(err, EditError::TrackOutOfRange { .. }), "{err}");
    assert_eq!(f.project, before);

    // Moving onto a locked track is refused (vid is on V2 now; V1 is locked).
    f.project.video_tracks[0].locked = true;
    let err = f
        .project
        .move_clips(
            &[vid],
            0.0,
            MoveOptions {
                track_delta: -1,
                snap_tolerance: None,
            },
        )
        .expect_err("locked destination");
    assert!(matches!(err, EditError::TrackLocked { .. }), "{err}");
}

#[test]
fn replace_edit_trims_splits_and_relinks_overwritten_clips() {
    let mut f = fixture();
    let link = Uuid::new_v4();
    let mut long_video = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 10.0);
    long_video.link_id = Some(link);
    let mut long_sound = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 10.0);
    long_sound.link_id = Some(link);
    let mut overlay = clip(f.v1, ClipKind::Video, Some(f.video_asset), 2.0, 2.0);
    overlay.link_id = None;
    let overlay_sound = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 2.0, 2.0);
    let (lv, ls, ov) = (long_video.id, long_sound.id, overlay.id);
    let ovs = overlay_sound.id;
    f.project
        .clips
        .extend([long_video, long_sound, overlay, overlay_sound]);
    f.project.resolve_overlaps(&[ov, ovs]);
    // Both the video and its sound were split at 2..4; the right-hand
    // pieces are linked to each other with a new link.
    let rights: Vec<&Clip> = f
        .project
        .clips
        .iter()
        .filter(|c| c.id != lv && c.id != ls && c.id != ov && c.id != ovs)
        .collect();
    assert_eq!(rights.len(), 2, "one right piece each for video and sound");
    let mut kinds: Vec<ClipKind> = rights.iter().map(|c| c.kind).collect();
    kinds.sort_by_key(|k| format!("{k:?}"));
    assert_eq!(kinds, vec![ClipKind::Audio, ClipKind::Video]);
    assert_eq!(rights[0].link_id, rights[1].link_id);
    assert!(rights[0].link_id.is_some());
    assert_ne!(rights[0].link_id, Some(link));
    for right in &rights {
        assert_pair(right, 4.0, 10.0);
    }
    let left_v = f.project.clip(lv).expect("left video");
    assert_pair(left_v, 0.0, 2.0);
    assert_eq!(left_v.fade_out, 0.0);
    let left_s = f.project.clip(ls).expect("left sound");
    assert_pair(left_s, 0.0, 2.0);
    // The overlay stays untouched.
    assert_pair(f.project.clip(ov).expect("overlay"), 2.0, 4.0);
    assert_pair(f.project.clip(ovs).expect("overlay sound"), 2.0, 4.0);
}

#[test]
fn ripple_remove_cuts_at_both_ends_and_closes_the_gap_on_its_tracks() {
    let mut f = fixture();
    let v = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 6.0);
    let a = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 6.0);
    let locked_track = f.a2;
    let l = clip(locked_track, ClipKind::Audio, Some(f.audio_asset), 0.0, 6.0);
    let vid = v.id;
    f.project.clips.extend([v, a]);
    f.project.clips.push(l);
    f.project.set_locked(locked_track, true).expect("lock");
    f.project
        .ripple_remove(2.0, 4.0, &[f.v1, f.a1, locked_track]);
    // The 0..6 clip on V1 became 0..2 and 4..6; the 4..6 piece slid left
    // to 2..4.
    let on_v1: Vec<&Clip> = f
        .project
        .clips
        .iter()
        .filter(|c| c.track_id == f.v1)
        .collect();
    assert_eq!(on_v1.len(), 2);
    let mut spans: Vec<(f64, f64)> = on_v1.iter().copied().map(at).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(
        (spans[0].0 - 0.0).abs() < EPS && (spans[0].1 - 2.0).abs() < EPS,
        "{spans:?}"
    );
    assert!(
        (spans[1].0 - 2.0).abs() < EPS && (spans[1].1 - 4.0).abs() < EPS,
        "{spans:?}"
    );
    // A1 (unlocked, in the list) follows the same cut and shift.
    let on_a1: Vec<&Clip> = f
        .project
        .clips
        .iter()
        .filter(|c| c.track_id == f.a1)
        .collect();
    assert_eq!(on_a1.len(), 2);
    // The locked track is untouched.
    let locked: Vec<&Clip> = f
        .project
        .clips
        .iter()
        .filter(|c| c.track_id == locked_track)
        .collect();
    assert_eq!(locked.len(), 1);
    assert_pair(locked[0], 0.0, 6.0);
    let _ = vid;
}

#[test]
fn sticky_trim_carries_touching_neighbours_and_stops_at_blockers() {
    let mut f = fixture();
    let a = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 2.0);
    let b = clip(f.v1, ClipKind::Video, Some(f.video_asset), 2.0, 2.0);
    let c = clip(f.v1, ClipKind::Video, Some(f.video_asset), 4.0, 2.0);
    let (aid, bid, cid) = (a.id, b.id, c.id);
    f.project.clips.extend([a, b, c]);
    // Grow A's tail by 1 s: B and C ride along.
    let applied = f
        .project
        .sticky_trim_group(&[aid], false, 1.0)
        .expect("sticky trim");
    assert!((applied - 1.0).abs() < 1e-9);
    assert_pair(f.project.clip(aid).expect("a"), 0.0, 3.0);
    assert_pair(f.project.clip(bid).expect("b"), 3.0, 5.0);
    assert_pair(f.project.clip(cid).expect("c"), 5.0, 7.0);

    // Shrink A's tail back by 1 s: everything follows left again.
    let applied = f
        .project
        .sticky_trim_group(&[aid], false, -1.0)
        .expect("sticky shrink");
    assert!((applied + 1.0).abs() < 1e-9);
    assert_pair(f.project.clip(bid).expect("b"), 2.0, 4.0);
    assert_pair(f.project.clip(cid).expect("c"), 4.0, 6.0);

    // A linked pair rides along too, and so does whatever it runs into on
    // an unlocked track (the original carries the blocker with it).
    let link = Uuid::new_v4();
    let mut d = clip(f.v1, ClipKind::Video, Some(f.video_asset), 6.0, 2.0);
    d.link_id = Some(link);
    let mut d_sound = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 6.0, 2.0);
    d_sound.link_id = Some(link);
    let blocker = clip(f.a1, ClipKind::Audio, Some(f.audio_asset), 9.0, 1.0);
    let (did, dsid, blid) = (d.id, d_sound.id, blocker.id);
    f.project.clips.extend([d, d_sound, blocker]);
    let applied = f
        .project
        .sticky_trim_group(&[cid], false, 3.0)
        .expect("sticky carry");
    assert!((applied - 3.0).abs() < 1e-9, "moved {applied}");
    assert_pair(f.project.clip(cid).expect("c"), 4.0, 9.0);
    assert_pair(f.project.clip(did).expect("d"), 9.0, 11.0);
    assert_pair(f.project.clip(dsid).expect("d sound"), 9.0, 11.0);
    assert_pair(f.project.clip(blid).expect("blocker carried"), 11.0, 12.0);

    // fits and trim_blockers flag an overlap directly, for the UI's drag
    // feedback and the shell's bisection.
    let mut changed = BTreeMap::new();
    let mut pushed = clip(f.v1, ClipKind::Video, Some(f.video_asset), 8.0, 4.0);
    pushed.id = did;
    changed.insert(did, pushed);
    assert!(!f.project.fits(&changed));
    let blockers = f.project.trim_blockers(&changed);
    assert!(!blockers.is_empty());
}

#[test]
fn sticky_head_trim_keeps_the_clip_start_and_reveals_earlier_footage() {
    let mut f = fixture();
    let mut a = clip(f.v1, ClipKind::Video, Some(f.video_asset), 2.0, 2.0);
    a.source_start = 3.0;
    let aid = a.id;
    f.project.clips.push(a);
    let applied = f
        .project
        .sticky_trim_group(&[aid], true, -1.0)
        .expect("sticky head");
    assert!((applied + 1.0).abs() < 1e-9);
    let after = f.project.clip(aid).expect("a");
    assert_pair(after, 2.0, 5.0);
    assert!((after.source_start - 2.0).abs() < 1e-9);
    // Extending past the start of the source is clamped.
    let applied = f
        .project
        .sticky_trim_group(&[aid], true, -10.0)
        .expect("clamped sticky head");
    assert!(
        (applied + 2.0).abs() < 1e-9,
        "only two seconds of head room: {applied}"
    );
    assert!((f.project.clip(aid).expect("a").source_start - 0.0).abs() < 1e-9);
}

#[test]
fn freeze_frame_splits_shifts_and_holds_the_frame() {
    let mut f = fixture();
    let mut video = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 4.0);
    video.source_start = 1.0;
    video.grade = Some(ColorGrade {
        exposure: 0.5,
        ..Default::default()
    });
    let link = Uuid::new_v4();
    video.link_id = Some(link);
    let mut sound = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    sound.link_id = Some(link);
    let tail = clip(f.v1, ClipKind::Video, Some(f.video_asset), 4.0, 2.0);
    let (vid, sid, tid) = (video.id, sound.id, tail.id);
    f.project.clips.extend([video, sound, tail]);

    let freeze_id = f.project.freeze_frame(vid, 2.0, 2.0).expect("freeze");
    let freeze = f.project.clip(freeze_id).expect("freeze clip").clone();
    assert_eq!(freeze.kind, ClipKind::Video);
    assert!(freeze.is_freeze());
    assert_pair(&freeze, 2.0, 4.0);
    // The frame held is the one at t=2: source_start 1 + 2 = 3.
    assert!((freeze.source_start - 3.0).abs() < 1e-9);
    assert_eq!(freeze.track_id, f.v1);
    assert_eq!(freeze.asset_id, Some(f.video_asset));
    assert!(
        freeze.grade.is_some(),
        "grade is copied onto the freeze frame"
    );
    // The original clip was split at 2: left 0..2 stays, the right piece
    // and the tail shifted right by the hold. Sound too.
    let left = f.project.clip(vid).expect("left");
    assert_pair(left, 0.0, 2.0);
    let right_video = f
        .project
        .clips
        .iter()
        .filter(|c| c.track_id == f.v1 && c.kind == ClipKind::Video && !c.is_freeze())
        .map(at)
        .collect::<Vec<_>>();
    assert!(
        right_video.contains(&(4.0, 6.0)),
        "right piece shifted: {right_video:?}"
    );
    assert!(
        right_video.contains(&(6.0, 8.0)),
        "tail shifted: {right_video:?}"
    );
    let right_sound = f
        .project
        .clips
        .iter()
        .filter(|c| c.track_id == f.a1 && c.kind == ClipKind::Audio)
        .map(at)
        .collect::<Vec<_>>();
    assert!(
        right_sound.contains(&(4.0, 6.0)),
        "sound shifted: {right_sound:?}"
    );
    // Freeze frame is not a valid target itself, nor an audio clip.
    assert!(f.project.freeze_frame(freeze_id, 3.0, 1.0).is_err());
    assert!(matches!(
        f.project.freeze_frame(sid, 1.0, 1.0),
        Err(EditError::InvalidValue { .. })
    ));
    let _ = tid;
}

#[test]
fn duplicate_copies_links_and_lands_right_after() {
    let mut f = fixture();
    let link = Uuid::new_v4();
    let mut video = clip(f.v1, ClipKind::Video, Some(f.video_asset), 2.0, 2.0);
    video.link_id = Some(link);
    let mut sound = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 2.0, 2.0);
    sound.link_id = Some(link);
    let vid = video.id;
    f.project.clips.extend([video, sound]);
    let copies = f.project.duplicate_clips(&[vid]).expect("duplicate");
    assert_eq!(copies.len(), 2);
    let copied_v = f
        .project
        .clips
        .iter()
        .find(|c| c.id == copies[0])
        .expect("copy");
    let copied_a = f
        .project
        .clips
        .iter()
        .find(|c| c.id == copies[1])
        .expect("copy");
    assert_pair(copied_v, 4.0, 6.0);
    assert_pair(copied_a, 4.0, 6.0);
    assert_eq!(copied_v.kind, ClipKind::Video);
    assert_eq!(copied_a.kind, ClipKind::Audio);
    assert!(copied_v.link_id.is_some());
    assert_eq!(copied_v.link_id, copied_a.link_id);
    assert_ne!(copied_v.link_id, Some(link), "copies get a fresh link");
    assert_ne!(copied_v.id, vid);
    // On a locked track only the unlocked partner copies.
    f.project.video_tracks[0].locked = true;
    let more = f.project.duplicate_clips(&[vid]).expect("locked");
    assert_eq!(more.len(), 1);
    assert_eq!(f.project.clip(more[0]).expect("copy").kind, ClipKind::Audio);
}

#[test]
fn add_text_uses_the_first_free_video_spot_or_a_new_track() {
    let mut f = fixture();
    let busy = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 10.0);
    f.project.clips.push(busy);
    let first = f.project.add_text_clip(0.0).expect("text");
    let c = f.project.clip(first).expect("text clip");
    assert_eq!(c.kind, ClipKind::Text);
    assert_eq!(c.track_id, f.v2, "lands on the next free video track");
    assert_pair(c, 0.0, 5.0);
    assert_eq!(c.text, TextStyle::default());
    assert!(c.asset_id.is_none());
    // V2 is now busy at 0..5; at 6 s V2's next free spot is 5.. no: the
    // spot at 6..11 on V2 is earlier than V1's 10..15, so it goes to V2.
    let second = f.project.add_text_clip(6.0).expect("second text");
    let c2 = f.project.clip(second).expect("text clip 2");
    assert_eq!(c2.track_id, f.v2);
    assert_pair(c2, 6.0, 11.0);
    // At 20 s both tracks are free; the lower track (V1) wins the tie.
    let solid = f.project.add_solid_clip(20.0).expect("solid");
    let cs = f.project.clip(solid).expect("solid clip");
    assert_eq!(cs.kind, ClipKind::Solid);
    assert_pair(cs, 20.0, 25.0);
    assert_eq!(cs.track_id, f.v1);
}

#[test]
fn reverse_mirrors_source_start_and_ramp_and_reversing_again_restores() {
    let mut f = fixture();
    let link = Uuid::new_v4();
    let mut v = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 4.0);
    v.source_start = 2.0;
    v.ramp = Some(SpeedRamp {
        in_from: 2.0,
        in_to: 2.5,
        out_from: 5.5,
        out_to: 6.0,
        start_speed: 2.0,
        end_speed: 0.5,
        other: BTreeMap::new(),
    });
    v.link_id = Some(link);
    let mut a = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    a.source_start = 2.0;
    a.link_id = Some(link);
    let vid = v.id;
    let aid = a.id;
    f.project.clips.extend([v, a]);
    let covered = 2.0 + f.project.clip(vid).expect("before").source_length();
    let group = f.project.reverse_clips(&[vid]).expect("reverse");
    assert_eq!(group.len(), 2);
    let rv = f.project.clip(vid).expect("video").clone();
    assert!(rv.plays_backwards());
    assert!(
        (rv.source_start - (20.0 - covered)).abs() < 1e-9,
        "20 - (2 + source length): {} vs {}",
        rv.source_start,
        20.0 - covered
    );
    let ramp = rv.ramp.expect("mirrored ramp");
    assert!((ramp.in_from - (20.0 - 6.0)).abs() < 1e-9);
    assert!((ramp.in_to - (20.0 - 5.5)).abs() < 1e-9);
    assert!((ramp.out_from - (20.0 - 2.5)).abs() < 1e-9);
    assert!((ramp.out_to - (20.0 - 2.0)).abs() < 1e-9);
    assert_eq!((ramp.start_speed, ramp.end_speed), (0.5, 2.0));
    let ra = f.project.clip(aid).expect("audio").clone();
    assert!(ra.plays_backwards());
    assert!((ra.source_start - 14.0).abs() < 1e-9, "20 - (2 + 4)");
    // Reversing again restores everything.
    f.project.reverse_clips(&[vid]).expect("reverse back");
    let back = f.project.clip(vid).expect("video back");
    assert!(!back.plays_backwards());
    assert!(
        (back.source_start - 2.0).abs() < 1e-9,
        "{}",
        back.source_start
    );
    assert!((back.ramp.as_ref().expect("ramp").in_from - 2.0).abs() < 1e-9);
    assert!(!f.project.clip(aid).expect("audio back").plays_backwards());
}

#[test]
fn transitions_set_remove_and_make_room() {
    let mut f = fixture();
    let mut a = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 4.0);
    a.source_start = 0.0;
    let mut b = clip(f.v1, ClipKind::Video, Some(f.video_asset), 4.0, 4.0);
    b.source_start = 0.0;
    let (aid, bid) = (a.id, b.id);
    f.project.clips.extend([a, b]);
    // The asset is 20 s long, so a has 12 s of tail room: no room needed.
    f.project
        .set_transition(
            bid,
            Some(Transition {
                kind: TransitionKind::Dissolve,
                duration: 1.0,
                other: BTreeMap::new(),
            }),
        )
        .expect("set transition");
    let span = f
        .project
        .transition_span(
            f.project.clip(aid).expect("a"),
            f.project.clip(bid).expect("b"),
        )
        .expect("span");
    assert!((span.start - 4.0).abs() < 1e-9);
    assert!((span.end - 5.0).abs() < 1e-9);
    assert!(
        !span.from_head,
        "a's tail room is used: the span starts at the cut"
    );
    let plan_a = f.project.transition_plan(f.project.clip(aid).expect("a"));
    assert!((plan_a.tail_out - 1.0).abs() < 1e-9);
    let plan_b = f.project.transition_plan(f.project.clip(bid).expect("b"));
    assert!(plan_b.reveal.is_some());
    assert!((plan_b.lead_in - 0.0).abs() < 1e-9);

    // A clip with no tail room: the dissolve trims the incoming clip and
    // shifts what follows left.
    let mut g = fixture();
    let id = Uuid::new_v4();
    g.project
        .assets
        .push(asset(id, MediaKind::Video, 8.0, false));
    let mut a2 = clip(g.v1, ClipKind::Video, Some(id), 0.0, 4.0);
    a2.source_start = 4.0;
    let mut b2 = clip(g.v1, ClipKind::Video, Some(id), 4.0, 4.0);
    b2.source_start = 0.0;
    let after = clip(g.v1, ClipKind::Video, Some(id), 8.0, 2.0);
    let after_id = after.id;
    let (a2id, b2id) = (a2.id, b2.id);
    g.project.clips.extend([a2, b2, after]);
    g.project
        .set_transition(
            b2id,
            Some(Transition {
                kind: TransitionKind::Dissolve,
                duration: 1.0,
                other: BTreeMap::new(),
            }),
        )
        .expect("set transition with room");
    let b_now = g.project.clip(b2id).expect("b2").clone();
    assert!(
        (b_now.source_start - 1.0).abs() < 1e-9,
        "one second trimmed from the head"
    );
    assert!((b_now.duration - 3.0).abs() < 1e-9);
    assert_pair(&b_now, 4.0, 7.0);
    let after_now = g.project.clip(after_id).expect("after");
    assert_pair(after_now, 7.0, 9.0);
    let span2 = g
        .project
        .transition_span(
            g.project.clip(a2id).expect("a2"),
            g.project.clip(b2id).expect("b2"),
        )
        .expect("span after room");
    assert!(span2.from_head);
    assert!((span2.start - 3.0).abs() < 1e-9);

    // Removing the transition clears it.
    g.project.set_transition(b2id, None).expect("remove");
    assert!(g.project.clip(b2id).expect("b2").transition_in.is_none());

    // dissolve_target picks the cut nearest the playhead.
    let mut h = fixture();
    let p = clip(h.v1, ClipKind::Video, Some(h.video_asset), 0.0, 2.0);
    let q = clip(h.v1, ClipKind::Video, Some(h.video_asset), 2.0, 2.0);
    let r = clip(h.v1, ClipKind::Video, Some(h.video_asset), 4.0, 2.0);
    let (pid, qid, rid) = (p.id, q.id, r.id);
    h.project.clips.extend([p, q, r]);
    // Add Dissolve only has a target when a clip is selected (original
    // dissolveTarget): the cut nearest the playhead, either end of a
    // picked clip.
    assert_eq!(h.project.dissolve_target(1.8, &[]), None);
    assert_eq!(h.project.dissolve_target(1.8, &[qid]), Some(qid));
    assert_eq!(
        h.project.dissolve_target(1.8, &[pid]),
        Some(qid),
        "the cut into q"
    );
    assert_eq!(h.project.dissolve_target(3.9, &[rid]), Some(rid));
    assert_eq!(
        h.project.dissolve_target(3.9, &[qid]),
        Some(rid),
        "the cut out of q"
    );
    assert_eq!(h.project.dissolve_target(0.0, &[rid]), Some(rid));
}

#[test]
fn set_speed_keeps_footage_butts_neighbours_and_ramps_follow() {
    let mut f = fixture();
    let a = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 4.0);
    let b = clip(f.v1, ClipKind::Video, Some(f.video_asset), 4.0, 2.0);
    let (aid, bid) = (a.id, b.id);
    f.project.clips.extend([a, b]);
    f.project.set_speed(&[aid], 2.0, false).expect("speed");
    let a2 = f.project.clip(aid).expect("a").clone();
    assert_pair(&a2, 0.0, 2.0);
    assert_eq!(a2.speed, 2.0);
    assert!((a2.source_length() - 4.0).abs() < 1e-9);
    let b2 = f.project.clip(bid).expect("b");
    assert_pair(b2, 4.0, 6.0);
    // Selecting both clips retimes both: they stay butted together.
    let mut f2 = fixture();
    let a = clip(f2.v1, ClipKind::Video, Some(f2.video_asset), 0.0, 4.0);
    let b = clip(f2.v1, ClipKind::Video, Some(f2.video_asset), 4.0, 2.0);
    let (a2id, b2id) = (a.id, b.id);
    f2.project.clips.extend([a, b]);
    f2.project
        .set_speed(&[a2id, b2id], 2.0, false)
        .expect("both speed");
    assert_pair(f2.project.clip(a2id).expect("a"), 0.0, 2.0);
    assert_pair(f2.project.clip(b2id).expect("b"), 2.0, 3.0);
    // Speed clamps and refuses non-finite values.
    assert!(f.project.set_speed(&[aid], f64::NAN, false).is_err());
    assert!(f.project.set_speed(&[aid], 0.0, false).is_err());
    f.project.set_speed(&[aid], 1000.0, false).expect("clamped");
    assert_eq!(f.project.clip(aid).expect("a").speed, 100.0);

    // A ramp: the drawn curve lives in source seconds and the clip keeps
    // its footage.
    let mut g = fixture();
    let c = clip(g.v1, ClipKind::Video, Some(g.video_asset), 0.0, 4.0);
    let cid = c.id;
    g.project.clips.push(c);
    g.project
        .set_ramp(&[cid], 1.0, (0.1, 0.25, 0.75, 0.9), 2.0, 0.5, false)
        .expect("ramp");
    let rc = g.project.clip(cid).expect("c").clone();
    let ramp = rc.ramp.clone().expect("ramp set");
    assert!((ramp.start_speed - 2.0).abs() < 1e-9);
    assert!((ramp.end_speed - 0.5).abs() < 1e-9);
    assert!(rc.is_ramped());
    assert!(ramp.in_from < ramp.in_to);
    // Length follows the preserved 4 s of footage.
    assert!(
        (rc.source_length() - 4.0).abs() < 0.04,
        "length keeps the footage within a frame: {}",
        rc.source_length()
    );
}

#[test]
fn grade_and_properties_copy_paste() {
    let mut f = fixture();
    let mut source = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 4.0);
    source.grade = Some(ColorGrade {
        exposure: 0.75,
        saturation: 10.0,
        ..Default::default()
    });
    source.hue_saturation = Some(HueSaturation::default());
    source.levels = Some(LevelsAdjust {
        white: 240.0,
        ..Default::default()
    });
    source.fade_in = 1.0;
    source.fade_out = 0.5;
    source.fade_in_curve = Some(FadeCurve::EaseIn);
    source.transform = Some(editroom_project::ClipTransform {
        scale: 2.0,
        x: 0.1,
        ..Default::default()
    });
    source.mask = Some(editroom_project::ClipMask::default());
    source.eq = Some(EqualizerPreset::ClearerVoice.equalizer());
    let mut sound = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    sound.gain_db = -4.0;
    sound.eq = Some(EqualizerPreset::Crisper.equalizer());
    sound.fade_in = 0.5;
    let link = Uuid::new_v4();
    source.link_id = Some(link);
    sound.link_id = Some(link);
    let target = clip(f.v1, ClipKind::Video, Some(f.video_asset), 6.0, 4.0);
    let target_audio = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 6.0, 4.0);
    let (sid, vid, tid, taid) = (source.id, sound.id, target.id, target_audio.id);
    f.project
        .clips
        .extend([source, sound, target, target_audio]);

    // Grade copy/paste hits video and images only, replacing their grade.
    let copy = f.project.grade_copy_of(sid).expect("grade copy");
    assert!(!copy.is_empty());
    assert_eq!(
        f.project.paste_grade(&[tid, taid], &copy).expect("paste"),
        1,
        "the audio clip is not gradable"
    );
    let t = f.project.clip(tid).expect("target");
    assert_eq!(t.grade.as_ref().expect("grade").exposure, 0.75);
    assert!(t.hue_saturation.is_some());
    assert_eq!(t.levels.as_ref().expect("levels").white, 240.0);
    assert!(f.project.clip(taid).expect("audio").grade.is_none());
    // Clearing takes the grade group off.
    f.project.clear_grade(tid).expect("clear");
    let t = f.project.clip(tid).expect("target");
    assert!(t.grade.is_none() && t.hue_saturation.is_none() && t.levels.is_none());

    // Properties copy from a single linked pair (picture + sound).
    assert!(
        f.project.copied_properties(&[tid, taid]).is_none(),
        "two unlinked clips are two groups"
    );
    let props = f
        .project
        .copied_properties(&[sid, vid])
        .expect("linked pair");
    assert!(props.picture.is_some());
    assert!(props.sound.is_some());
    let touched = f
        .project
        .paste_properties(&[tid, taid], &props)
        .expect("paste props");
    assert_eq!(touched, 2);
    let target_after = f.project.clip(tid).expect("target");
    assert_eq!(
        target_after.transform.as_ref().expect("transform").scale,
        2.0
    );
    assert_eq!(target_after.fade_in, 1.0);
    assert_eq!(target_after.fade_in_curve, Some(FadeCurve::EaseIn));
    assert_eq!(target_after.grade.as_ref().expect("grade").exposure, 0.75);
    assert!(target_after.mask.is_some());
    assert!(
        target_after.eq.is_none(),
        "pasteProperties does not copy a picture's eq"
    );
    let audio_after = f.project.clip(taid).expect("audio after");
    assert_eq!(audio_after.gain_db, -4.0);
    assert_eq!(audio_after.fade_in, 0.5);
    assert_eq!(
        audio_after.eq.as_ref().expect("eq").preset(),
        Some(EqualizerPreset::Crisper)
    );
    assert!(f.project.can_reset_properties(&[tid]));
    f.project.reset_properties(&[tid]);
    let reset = f.project.clip(tid).expect("reset target");
    assert!(reset.transform.is_none());
    assert_eq!(reset.fade_in, 0.0);
    assert!(reset.grade.as_ref().is_some_and(|g| g.is_neutral()));
    f.project.remove_effects(&[tid]);
    assert!(f.project.clip(tid).expect("removed").grade.is_none());
}

#[test]
fn captions_track_targets_fixes_and_removal() {
    let mut f = fixture();
    let link = Uuid::new_v4();
    let mut v = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 4.0);
    v.link_id = Some(link);
    let mut a = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    a.link_id = Some(link);
    let music = clip(f.a2, ClipKind::Audio, Some(f.audio_asset), 0.0, 4.0);
    let (vid, aid, mid) = (v.id, a.id, music.id);
    f.project.clips.extend([v, a, music]);
    // Default caption targets: the sound of video files and voiceover
    // tracks, not music on its own.
    assert_eq!(f.project.default_caption_targets(), vec![aid]);
    assert_eq!(f.project.caption_targets(&[vid]), vec![aid]);
    assert_eq!(f.project.add_captions(&[aid, mid]), 2);
    assert!(f.project.captions.is_some());
    assert!(f.project.clip(aid).expect("a").is_captioned());
    assert_eq!(f.project.captioned_clips().len(), 2);

    // A retyped caption writes a fix by file.
    let block = editroom_project::CaptionBlock {
        clip_id: aid,
        asset_id: f.video_asset,
        start: 0.0,
        end: 1.0,
        words: vec![editroom_project::captions::CaptionWord {
            start: 0.0,
            end: 1.0,
            text: "hello".into(),
            source: 0.5,
            covers: vec![0.5],
        }],
    };
    f.project.set_caption_text(&block, "hi there");
    let fixes = f
        .project
        .caption_fixes
        .as_ref()
        .and_then(|m| m.get(&f.video_asset))
        .expect("fix recorded");
    assert_eq!(fixes.len(), 1);
    assert_eq!(fixes[0].start, 0.5);
    assert_eq!(fixes[0].text, "hi there");

    // Removing the last captions drops the track and the fixes.
    f.project.remove_captions(&[aid, mid]);
    assert!(f.project.captions.is_none());
    assert!(f.project.caption_fixes.is_none());
    assert!(!f.project.clip(aid).expect("a").is_captioned());
}

#[test]
fn level_gains_match_original_math() {
    let mut f = fixture();
    let a = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    let b = clip(f.a2, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    let (aid, bid) = (a.id, b.id);
    f.project.clips.extend([a, b]);
    // Plain: both to -20 dB envelope.
    let gains = f
        .project
        .level_gains(&[(aid, -30.0, -20.0), (bid, -10.0, -2.0)], false);
    let map: BTreeMap<Uuid, f64> = gains.into_iter().collect();
    assert_eq!(map[&aid], 10.0);
    assert_eq!(map[&bid], -10.0);
    // Clamped to -24...12.
    let gains = f.project.level_gains(&[(aid, -80.0, -70.0)], false);
    assert_eq!(gains[0].1, 12.0);
    // matchOutput: the median output level is the meeting point and the
    // true-peak ceiling keeps clips under -1 dB.
    f.project.audio_tracks[0].gain_db = 3.0;
    let gains = f
        .project
        .level_gains(&[(aid, -20.0, -10.0), (bid, -18.0, -5.0)], true);
    let map: BTreeMap<Uuid, f64> = gains.into_iter().collect();
    for (id, gain) in &map {
        assert!(gain.is_finite(), "{id}: {gain}");
    }
    f.project.set_audio_levels(&[(aid, map[&aid])]);
    assert_eq!(f.project.clip(aid).expect("a").gain_db, map[&aid]);
}

#[test]
fn close_all_gaps_and_delete_gap_pull_clips_left() {
    let mut f = fixture();
    let a = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 2.0);
    let b = clip(f.v1, ClipKind::Video, Some(f.video_asset), 5.0, 2.0);
    let bid = b.id;
    let c = clip(f.v1, ClipKind::Video, Some(f.video_asset), 9.0, 2.0);
    let cid = c.id;
    f.project.clips.extend([a, b, c]);
    assert!(f.project.delete_gap(f.v1, 3.0));
    assert_pair(f.project.clip(bid).expect("b"), 2.0, 4.0);
    assert_pair(f.project.clip(cid).expect("c"), 6.0, 8.0);
    f.project.close_all_gaps(f.v1);
    assert_pair(f.project.clip(cid).expect("c"), 4.0, 6.0);
}

#[test]
fn set_fades_eq_sequence_and_duck() {
    let mut f = fixture();
    let mut a = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    a.fade_in = 2.0;
    let aid = a.id;
    f.project.clips.push(a);
    f.project
        .set_fades(
            aid,
            3.0,
            3.0,
            Some(FadeCurve::Smooth),
            Some(FadeCurve::EaseOut),
        )
        .expect("fades");
    let c = f.project.clip(aid).expect("a");
    assert_eq!(c.fade_in, 3.0);
    assert_eq!(
        c.fade_out, 1.0,
        "fade out clamps to what the fade in leaves"
    );
    assert_eq!(c.in_curve(), FadeCurve::Smooth);
    assert_eq!(c.out_curve(), FadeCurve::EaseOut);
    assert!(f.project.set_fades(aid, f64::NAN, 0.0, None, None).is_err());

    f.project
        .set_clip_eq(aid, Some(Equalizer::new(99.0, 0.0, 0.0, false)))
        .expect("eq");
    assert_eq!(
        f.project
            .clip(aid)
            .expect("a")
            .eq
            .as_ref()
            .expect("eq")
            .bass,
        12.0
    );
    let spans = f.project.equalizer_spans();
    assert_eq!(spans.get(&f.a1).map(Vec::len), Some(1));
    f.project.set_clip_eq(aid, None).expect("clear eq");
    assert!(f.project.equalizer_spans().is_empty());

    f.project.set_track_gain(f.a1, -6.0).expect("gain");
    f.project
        .set_duck(f.a2, Some(f.a1), Some(-18.0))
        .expect("duck");
    let a2 = f.project.track(f.a2).expect("a2");
    assert_eq!(a2.duck_under, Some(f.a1));
    assert_eq!(a2.duck_db, -18.0);
    f.project.set_duck(f.a2, None, None).expect("unduck");
    assert!(f.project.track(f.a2).expect("a2").duck_under.is_none());

    f.project.set_sequence(1280, 720).expect("sequence");
    assert_eq!((f.project.width, f.project.height), (1280, 720));
    assert!(f.project.settings_locked);
    assert!(f.project.set_sequence(0, 720).is_err());
    assert!(f.project.set_fps(0.0).is_err());
    f.project.set_fps(24.0).expect("fps");
    assert_eq!(f.project.fps, 24.0);
    f.project.set_hdr(true);
    assert_eq!(f.project.hdr, Some(true));
    assert!(f.project.settings_locked);

    let new_track = f.project.add_track(TrackKind::Audio);
    f.project
        .rename_track(new_track, "  Voice  ")
        .expect("rename");
    assert_eq!(
        f.project.track(new_track).expect("new").name.as_deref(),
        Some("Voice")
    );
    assert!(f.project.remove_track(new_track));
    assert!(f.project.track(new_track).is_none());
}

#[test]
fn export_settings_serialize_and_render_plan_compiles() {
    let mut f = fixture();
    let a = clip(f.v1, ClipKind::Video, Some(f.video_asset), 0.0, 4.0);
    let s = clip(f.a1, ClipKind::Audio, Some(f.video_asset), 0.0, 4.0);
    f.project.clips.extend([a, s]);
    let settings: ExportSettings = serde_json::from_str(
        r#"{"loudness":-14,"shape":"vertical","truePeakDb":-1.0,"includeAudio":true}"#,
    )
    .expect("settings");
    assert_eq!(settings.loudness, Some(-14.0));
    assert_eq!(settings.render_size(1920, 1080), (1080, 1920));
    let plan = editroom_project::render::RenderPlan::compile(&f.project, &settings);
    assert_eq!(plan.layers.len(), 1);
    assert_eq!(plan.audio.clips.len(), 1);
    assert_eq!(plan.audio.loudness.target_lufs, Some(-14.0));
    assert_eq!(
        plan.audio.loudness.true_peak_db, -1.0,
        "an explicit true-peak ceiling is used as given"
    );
    assert_eq!(plan.frame_count, 120);
}
