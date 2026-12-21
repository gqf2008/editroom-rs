//! The timeline's direct-manipulation rules against the original's numbers
//! (`UI/TimelineLayout.swift`, `UI/TimelineCanvas.swift`).

use editroom_editor::interaction::*;
use editroom_editor::timeline_map::{ClipRow, MarkerRow, TimelineSnapshot, TrackRow, snapshot};
use editroom_editor::{Edge, Editor, MarkerId};
use editroom_project::{
    AssetId, Clip, ClipId, ClipKind, Marker, MediaAsset, MediaKind, Project, Track, TrackId,
    TrackKind,
};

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
    track: TrackId,
    kind: ClipKind,
    asset_id: Option<AssetId>,
    start: f64,
    duration: f64,
    source_start: f64,
    link: Option<ClipId>,
) -> Clip {
    Clip {
        id,
        track_id: track,
        kind,
        asset_id,
        start,
        duration,
        source_start,
        link_id: link,
        ..Clip::default()
    }
}

/// A 30 fps project with two video and two audio tracks:
///
/// - V1: `video` at 0..4 (linked to `sound`), `later` at 6..8;
/// - V2 (locked): `locked` at 1..3;
/// - A1: `sound` at 0..4 (the sound of `video`); A2: `music` at 0..8;
/// - a marker "beat" at 2.5; in 1.0, out 7.0.
struct Sample {
    project: Project,
    v1: TrackId,
    v2: TrackId,
    a1: TrackId,
    a2: TrackId,
    video_asset: AssetId,
    music_asset: AssetId,
    video: ClipId,
    sound: ClipId,
    later: ClipId,
    music: ClipId,
    locked: ClipId,
    marker: MarkerId,
}

fn sample() -> Sample {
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
    let later = ClipId::new_v4();
    let music = ClipId::new_v4();
    let locked = ClipId::new_v4();
    project.clips.push(clip(
        video,
        v1,
        ClipKind::Video,
        Some(video_asset),
        0.0,
        4.0,
        0.0,
        Some(link),
    ));
    project.clips.push(clip(
        later,
        v1,
        ClipKind::Video,
        Some(video_asset),
        6.0,
        2.0,
        0.0,
        None,
    ));
    project.clips.push(clip(
        locked,
        v2,
        ClipKind::Video,
        Some(video_asset),
        1.0,
        2.0,
        0.0,
        None,
    ));
    project.clips.push(clip(
        sound,
        a1,
        ClipKind::Audio,
        Some(video_asset),
        0.0,
        4.0,
        0.0,
        Some(link),
    ));
    project.clips.push(clip(
        music,
        a2,
        ClipKind::Audio,
        Some(music_asset),
        0.0,
        8.0,
        0.0,
        None,
    ));
    project.video_tracks[1].locked = true;
    let marker = Marker::new(2.5, "beat");
    let marker_id = marker.id;
    project.markers = Some(vec![marker]);
    project.in_point = Some(1.0);
    project.out_point = Some(7.0);
    Sample {
        project,
        v1,
        v2,
        a1,
        a2,
        video_asset,
        music_asset,
        video,
        sound,
        later,
        music,
        locked,
        marker: marker_id,
    }
}

/// A plain trim fixture at 30 fps: V1 has `a` at 1..4 (source starts at 1 s,
/// source_limit 10 s) and `b` at 6..8; V2 has `c` at 2..4; nothing else.
struct TrimFixture {
    project: Project,
    v2: TrackId,
    a: ClipId,
    b: ClipId,
    c: ClipId,
}

fn trim_fixture() -> TrimFixture {
    let mut project = Project::new(1920, 1080, 30.0);
    let v1 = project.video_tracks[0].id;
    let v2 = project.video_tracks[1].id;
    let video_asset = AssetId::new_v4();
    let short_asset = AssetId::new_v4();
    project
        .assets
        .push(asset(video_asset, MediaKind::Video, "clip", 10.0, false));
    project
        .assets
        .push(asset(short_asset, MediaKind::Video, "short", 4.0, false));
    let a = ClipId::new_v4();
    let b = ClipId::new_v4();
    let c = ClipId::new_v4();
    project.clips.push(clip(
        a,
        v1,
        ClipKind::Video,
        Some(video_asset),
        1.0,
        3.0,
        1.0,
        None,
    ));
    project.clips.push(clip(
        b,
        v1,
        ClipKind::Video,
        Some(short_asset),
        6.0,
        2.0,
        0.0,
        None,
    ));
    project.clips.push(clip(
        c,
        v2,
        ClipKind::Video,
        Some(video_asset),
        2.0,
        2.0,
        0.0,
        None,
    ));
    TrimFixture {
        project,
        v2,
        a,
        b,
        c,
    }
}

fn geometry(snapshot: &TimelineSnapshot) -> TimelineGeometry {
    TimelineGeometry::for_timeline(snapshot, DEFAULT_PIXELS_PER_SECOND, DEFAULT_ROW_HEIGHT)
}

// ---------------------------------------------------------------- geometry

#[test]
fn rows_follow_the_original_layout() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);

    assert_eq!(geometry.pixels_per_second, 80.0);
    // TimelineLayout: zone 26, gap 1, divider 9, row height 62 (TimelineLayout.swift:5–8,38–59).
    assert_eq!(geometry.new_video_zone_y, 0.0);
    assert_eq!(geometry.new_audio_zone_y, 287.0);
    assert_eq!(geometry.content_height, 313.0);
    let rows: Vec<_> = geometry
        .rows
        .iter()
        .map(|row| (row.track, row.kind, row.y, row.height))
        .collect();
    assert_eq!(
        rows,
        vec![
            (None, TrackKind::Video, 0.0, 26.0),
            (Some(sample.v2), TrackKind::Video, 26.0, 62.0),
            (Some(sample.v1), TrackKind::Video, 89.0, 62.0),
            (Some(sample.a1), TrackKind::Audio, 161.0, 62.0),
            (Some(sample.a2), TrackKind::Audio, 224.0, 62.0),
            (None, TrackKind::Audio, 287.0, 26.0),
        ],
        "new-video strip, V2, V1, divider, A1, A2, new-audio strip"
    );
}

#[test]
fn caption_row_offsets_the_layout_by_its_row_and_gap() {
    let sample = sample();
    let mut timeline = snapshot(&sample.project);
    assert_eq!(
        geometry(&timeline).caption_y,
        None,
        "no caption track: no caption row"
    );
    timeline.captions = true;
    let layout = geometry(&timeline);
    // TimelineLayout: captionRow 30 + gap 1 above the video zone.
    assert_eq!(layout.caption_y, Some(0.0));
    assert_eq!(layout.new_video_zone_y, 31.0);
    assert_eq!(layout.new_audio_zone_y, 287.0 + 31.0);
    assert_eq!(layout.content_height, 313.0 + 31.0);
    let rows: Vec<_> = layout.rows.iter().map(|row| (row.track, row.y)).collect();
    assert_eq!(
        rows,
        vec![
            (None, 31.0),
            (Some(sample.v2), 57.0),
            (Some(sample.v1), 120.0),
            (Some(sample.a1), 192.0),
            (Some(sample.a2), 255.0),
            (None, 318.0),
        ]
    );
    // Every clip moves down with its track: V2's clip starts at vy 52 + 31.
    let clip = timeline
        .clips
        .iter()
        .find(|clip| clip.id == sample.video)
        .expect("video clip");
    assert_eq!(
        layout.clip_rect(clip),
        Some(Rect {
            x: 0.0,
            y: RULER_HEIGHT + 120.0,
            width: 320.0,
            height: 62.0,
        })
    );
    // The caption row is content y 0..30; its 1 pt gap and the video zone
    // resolve to no row.
    assert!(layout.in_caption_row(RULER_HEIGHT + 0.0));
    assert!(layout.in_caption_row(RULER_HEIGHT + 29.9));
    assert!(!layout.in_caption_row(RULER_HEIGHT + 30.0));
    assert!(!layout.in_caption_row(RULER_HEIGHT - 1.0));
    assert_eq!(layout.row_at(RULER_HEIGHT + 10.0).map(|r| r.track), None);
    assert_eq!(layout.row_at(RULER_HEIGHT + 30.5), None);
    assert_eq!(
        layout.row_at(RULER_HEIGHT + 31.0).map(|r| r.track),
        Some(None)
    );
    // Scrolled: the caption row follows content y 0..30.
    let mut scrolled = TimelineGeometry::for_timeline(&timeline, 80.0, 62.0);
    scrolled.scroll_y = 12.0;
    assert!(!scrolled.in_caption_row(RULER_HEIGHT + 20.0));
    assert!(scrolled.in_caption_row(RULER_HEIGHT + 10.0));
    // Caption block rects: at least 2 px wide (TimelineCanvas.captionRect).
    assert_eq!(
        layout.caption_rect(1.0, 2.0),
        Some(Rect {
            x: 80.0,
            y: RULER_HEIGHT,
            width: 80.0,
            height: CAPTION_ROW_HEIGHT,
        })
    );
    assert_eq!(layout.caption_rect(0.0, 0.001).map(|r| r.width), Some(2.0));
    assert_eq!(
        layout.caption_rect_content(1.0, 1.5),
        Some(Rect {
            x: 80.0,
            y: 0.0,
            width: 40.0,
            height: CAPTION_ROW_HEIGHT,
        })
    );
    assert_eq!(
        geometry(&snapshot(&sample.project)).caption_rect(0.0, 1.0),
        None
    );
}

#[test]
fn hit_test_reports_the_caption_row_before_the_tracks() {
    let sample = sample();
    let mut timeline = snapshot(&sample.project);
    timeline.captions = true;
    let layout = geometry(&timeline);
    // Ruler-height + content y 10: the caption row.
    assert_eq!(
        hit_test(&layout, &timeline, (100.0, RULER_HEIGHT + 10.0), 0.0),
        HitTarget::CaptionRow
    );
    // Its 1 pt gap below answers Nothing (not the new-video strip).
    assert_eq!(
        hit_test(&layout, &timeline, (100.0, RULER_HEIGHT + 30.5), 0.0),
        HitTarget::Nothing
    );
    // The new-video strip starts at content y 31.
    assert_eq!(
        hit_test(&layout, &timeline, (100.0, RULER_HEIGHT + 31.0), 0.0),
        HitTarget::NewVideoTrack
    );
    // A clip still hits on its shifted row (V1's clip: content y 120..182).
    assert_eq!(
        hit_test(&layout, &timeline, (100.0, RULER_HEIGHT + 150.0), 0.0),
        HitTarget::Clip { clip: sample.video }
    );
    // Without captions the same point is V2's locked clip's lane (empty) —
    // the layout matches the pre-caption behaviour.
    let plain = geometry(&snapshot(&sample.project));
    assert_eq!(
        hit_test(&plain, &snapshot(&sample.project), (10.0, 30.0), 0.0),
        HitTarget::NewVideoTrack
    );
}

#[test]
fn for_timeline_clamps_zoom_and_row_height_like_set_view() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let tiny = TimelineGeometry::for_timeline(&timeline, 0.0, 1.0);
    assert_eq!(tiny.pixels_per_second, MIN_PIXELS_PER_SECOND);
    assert_eq!(tiny.rows[1].height, MIN_ROW_HEIGHT);
    let huge = TimelineGeometry::for_timeline(&timeline, 1e9, 1000.0);
    assert_eq!(huge.pixels_per_second, MAX_PIXELS_PER_SECOND);
    assert_eq!(huge.rows[1].height, MAX_ROW_HEIGHT);
    let odd = TimelineGeometry::for_timeline(&timeline, 80.0, 62.4);
    assert_eq!(
        odd.rows[1].height, 62.0,
        "row height is rounded like setView"
    );
}

#[test]
fn x_and_time_round_trip_with_scroll() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let mut geometry = geometry(&timeline);
    assert_eq!(geometry.x(2.0), 160.0);
    assert_eq!(geometry.time(160.0), 2.0);
    geometry.scroll_x = 40.0;
    assert_eq!(geometry.x(2.0), 120.0, "scroll moves content left");
    assert_eq!(geometry.time(120.0), 2.0);
}

#[test]
fn clip_rect_is_start_to_end_on_its_rows_band() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let mut geometry = geometry(&timeline);
    let video = timeline
        .clips
        .iter()
        .find(|clip| clip.id == sample.video)
        .expect("video clip");
    assert_eq!(
        geometry.clip_rect(video),
        Some(Rect {
            x: 0.0,
            y: RULER_HEIGHT + 89.0,
            width: 320.0,
            height: 62.0,
        })
    );
    let later = timeline
        .clips
        .iter()
        .find(|clip| clip.id == sample.later)
        .expect("later clip");
    assert_eq!(
        geometry.clip_rect(later),
        Some(Rect {
            x: 480.0,
            y: RULER_HEIGHT + 89.0,
            width: 160.0,
            height: 62.0,
        })
    );
    geometry.scroll_x = 100.0;
    geometry.scroll_y = 10.0;
    let rect = geometry.clip_rect(later).expect("rect");
    assert_eq!(rect.x, 380.0);
    assert_eq!(rect.y, RULER_HEIGHT + 89.0 - 10.0);

    // A very short clip is still at least one pixel wide (TimelineCanvas.swift:266).
    let mut short = video.clone();
    short.duration = 0.001;
    assert_eq!(geometry.clip_rect(&short).expect("rect").width, 1.0);

    // A clip whose track is not in the snapshot has no rectangle.
    let mut on_unknown_track = video.clone();
    on_unknown_track.track = TrackId::new_v4();
    assert_eq!(geometry.clip_rect(&on_unknown_track), None);
}

#[test]
fn row_at_follows_the_lanes() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let mut geometry = geometry(&timeline);
    let view = |content_y: f64| RULER_HEIGHT + content_y;

    assert_eq!(geometry.row_at(10.0), None, "the ruler is not a row");
    assert_eq!(
        geometry.row_at(view(5.0)).map(|row| (row.track, row.kind)),
        Some((None, TrackKind::Video)),
        "the new-video strip"
    );
    assert_eq!(
        geometry.row_at(view(30.0)).and_then(|row| row.track),
        Some(sample.v2)
    );
    assert_eq!(
        geometry.row_at(view(100.0)).and_then(|row| row.track),
        Some(sample.v1)
    );
    // The 1 px gap below a row belongs to that row (lane(atY:), TimelineCanvas.swift:292).
    assert_eq!(
        geometry
            .row_at(view(89.0 + 62.0 + 0.5))
            .and_then(|row| row.track),
        Some(sample.v1)
    );
    // The 9 px divider is no row at all.
    assert_eq!(geometry.row_at(view(155.0)), None);
    assert_eq!(
        geometry.row_at(view(161.0)).and_then(|row| row.track),
        Some(sample.a1)
    );
    assert_eq!(
        geometry.row_at(view(224.0)).and_then(|row| row.track),
        Some(sample.a2)
    );
    // From the audio strip down, the original's lane is the new-audio lane.
    assert_eq!(
        geometry
            .row_at(view(287.0))
            .map(|row| (row.track, row.kind)),
        Some((None, TrackKind::Audio))
    );
    assert_eq!(
        geometry
            .row_at(view(400.0))
            .map(|row| (row.track, row.kind)),
        Some((None, TrackKind::Audio))
    );

    // Scrolled down by 40 px: the new-video strip is above the ruler now, so
    // view y 30 is cy = 44, inside V2.
    geometry.scroll_y = 40.0;
    assert_eq!(geometry.row_at(10.0), None, "the ruler is never a row");
    assert_eq!(
        geometry.row_at(30.0).and_then(|row| row.track),
        Some(sample.v2)
    );
    // Scrolled up by 20 px (content pushed down): nothing at the top, the
    // strip starts 20 px below the ruler.
    geometry.scroll_y = -20.0;
    assert_eq!(geometry.row_at(RULER_HEIGHT), None);
    assert_eq!(geometry.row_at(RULER_HEIGHT + 10.0), None);
    assert_eq!(
        geometry
            .row_at(RULER_HEIGHT + 30.0)
            .map(|row| (row.track, row.kind)),
        Some((None, TrackKind::Video))
    );
}

// ----------------------------------------------------------------- snapping

#[test]
fn snap_takes_the_nearest_target_within_eight_pixels() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline); // 80 px/s: 8 px is 0.1 s
    assert_eq!(geometry.snap(4.05, &[4.0]), Some((4.0, 4.0)));
    assert_eq!(
        geometry.snap(4.1, &[4.0]),
        Some((4.0, 4.0)),
        "8 px is inclusive"
    );
    assert_eq!(geometry.snap(4.11, &[4.0]), None, "past 8 px");
    assert_eq!(
        geometry.snap(4.0, &[3.0]),
        None,
        "a candidate on no target does not snap"
    );
    assert_eq!(
        geometry.snap(5.0, &[4.95, 5.05]),
        Some((4.95, 4.95)),
        "ties keep the earlier target, as the original's strict < does"
    );
    assert_eq!(
        geometry.snap(4.03, &[5.0, 4.0]),
        Some((4.0, 4.0)),
        "the nearest target wins, not the first"
    );
    // The fine distance the original passes for scrubbing and the cut tool.
    assert_eq!(
        geometry.snap_within(4.05, &[4.0], FINE_SNAP_PIXELS),
        Some((4.0, 4.0))
    );
    assert_eq!(
        geometry.snap_within(4.08, &[4.0], FINE_SNAP_PIXELS),
        None,
        "6 px is 0.075 s"
    );
}

#[test]
fn snap_targets_are_zero_markers_in_out_and_clip_edges() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let targets = snap_targets(&timeline, &[]);
    assert_eq!(
        targets,
        vec![
            0.0, 2.5, 1.0, 7.0, // zero, marker, in, out
            0.0, 4.0, // video
            6.0, 8.0, // later
            1.0, 3.0, // locked
            0.0, 4.0, // sound
            0.0, 8.0, // music
        ]
    );
    let without_video = snap_targets(&timeline, &[sample.video, sample.sound]);
    assert!(
        !without_video.contains(&4.0),
        "excluded clips' edges drop out"
    );
    assert!(without_video.contains(&6.0));
}

#[test]
fn edit_points_are_the_sorted_unique_clip_edges_markers_and_zero() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    assert_eq!(
        edit_points(&timeline),
        vec![0.0, 1.0, 2.5, 3.0, 4.0, 6.0, 8.0]
    );
}

// --------------------------------------------------------------- hit testing

#[test]
fn hit_test_in_the_ruler_prefers_playhead_then_marker_then_range_edge() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);
    let ruler_y = 10.0;

    // Nothing near anything: the ruler itself.
    assert_eq!(
        hit_test(&geometry, &timeline, (300.0, ruler_y), 0.0),
        HitTarget::Ruler
    );

    // The marker "beat" at 2.5 s is at x = 200 and its name is 4 chars ~ 24 px:
    // hit from mx - 4 to mx + 12 + width (TimelineCanvas.swift:1824).
    assert_eq!(
        hit_test(&geometry, &timeline, (196.0, ruler_y), 0.0),
        HitTarget::Marker(sample.marker)
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (235.0, ruler_y), 0.0),
        HitTarget::Marker(sample.marker)
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (195.5, ruler_y), 0.0),
        HitTarget::Ruler
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (236.5, ruler_y), 0.0),
        HitTarget::Ruler
    );

    // The playhead wins over the marker within 6 px (<= 6, TimelineCanvas.swift:547).
    assert_eq!(
        hit_test(&geometry, &timeline, (206.0, ruler_y), 2.5),
        HitTarget::Playhead
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (206.1, ruler_y), 2.5),
        HitTarget::Marker(sample.marker)
    );

    // The in point at 1.0 s (x = 80) and the out point at 7.0 s (x = 560): within 5 px, strict.
    assert_eq!(
        hit_test(&geometry, &timeline, (84.9, ruler_y), 0.0),
        HitTarget::RangeEdge { is_in: true }
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (85.0, ruler_y), 0.0),
        HitTarget::Ruler
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (555.1, ruler_y), 0.0),
        HitTarget::RangeEdge { is_in: false }
    );
    let _ = ruler_y;

    // The playhead line is not hit over the tracks (PlayheadView.hitTest is nil).
    let on_playhead_but_over_a_clip = hit_test(&geometry, &timeline, (160.0, 150.0), 2.0);
    assert_eq!(
        on_playhead_but_over_a_clip,
        HitTarget::Clip { clip: sample.video }
    );
    let over_empty_track = hit_test(
        &geometry,
        &timeline,
        (400.0, RULER_HEIGHT + 161.0 + 30.0),
        2.0,
    );
    assert_eq!(
        over_empty_track,
        HitTarget::TrackEmpty { track: sample.a1 },
        "the playhead line at x = 160 is not detected over the tracks"
    );
}

#[test]
fn hit_test_over_a_clip_finds_body_edges_gain_and_fade_dots() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);
    // V1's row is content y 89..151, view y 115..177. The video clip is x 0..320.
    let mid_y = 150.0;

    assert_eq!(
        hit_test(&geometry, &timeline, (160.0, mid_y), 0.0),
        HitTarget::Clip { clip: sample.video }
    );
    // Edge zone is min(7, max(2, width / 4)) = 7 px for a 320 px clip.
    assert_eq!(
        hit_test(&geometry, &timeline, (7.0, mid_y), 0.0),
        HitTarget::ClipEdge {
            clip: sample.video,
            edge: Edge::Head
        }
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (7.1, mid_y), 0.0),
        HitTarget::Clip { clip: sample.video }
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (313.0, mid_y), 0.0),
        HitTarget::ClipEdge {
            clip: sample.video,
            edge: Edge::Tail
        }
    );

    // The audio clip on A1 (view y 187..249) has a gain line 0.3 of the way down (0 dB).
    let a1_top = RULER_HEIGHT + 161.0;
    let gain_y = a1_top + gain_norm(0.0) * 62.0;
    assert_eq!(
        hit_test(&geometry, &timeline, (160.0, gain_y + 3.4), 0.0),
        HitTarget::GainLine { clip: sample.sound }
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (160.0, gain_y + 3.6), 0.0),
        HitTarget::Clip { clip: sample.sound }
    );
    // A negative gain moves the line down.
    let mut quiet = timeline.clone();
    let row = quiet
        .clips
        .iter_mut()
        .find(|clip| clip.id == sample.sound)
        .expect("sound");
    row.gain_db = -12.0;
    let quiet_y = a1_top + gain_norm(-12.0) * 62.0;
    assert!(quiet_y > gain_y);
    assert_eq!(
        hit_test(&geometry, &quiet, (160.0, quiet_y), 0.0),
        HitTarget::GainLine { clip: sample.sound }
    );
    let _ = sample.a1;
}

#[test]
fn hit_test_fade_dots_only_when_set_in_the_top_of_a_wide_enough_clip() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);
    let top = RULER_HEIGHT + 89.0;

    // No fade set: the top of the clip is still body/edge, never a dot.
    assert_eq!(
        hit_test(&geometry, &timeline, (160.0, top + 5.0), 0.0),
        HitTarget::Clip { clip: sample.video }
    );

    let mut faded = timeline.clone();
    let video = faded
        .clips
        .iter_mut()
        .find(|clip| clip.id == sample.video)
        .expect("video");
    video.fade_in = 1.0; // 80 px from the left edge
    video.fade_out = 2.0; // 160 px from the right edge: x = 320 - 160 = 160

    // Fade-in dot at x = 0 + 1.0 * 80 = 80, top 17 px only, within 7 px.
    assert_eq!(
        hit_test(&geometry, &faded, (80.0, top + 5.0), 0.0),
        HitTarget::FadeHandle {
            clip: sample.video,
            edge: Edge::Head
        }
    );
    assert_eq!(
        hit_test(&geometry, &faded, (87.0, top + 5.0), 0.0),
        HitTarget::FadeHandle {
            clip: sample.video,
            edge: Edge::Head
        }
    );
    assert_eq!(
        hit_test(&geometry, &faded, (88.0, top + 5.0), 0.0),
        HitTarget::Clip { clip: sample.video }
    );
    // Below the top 17 px the dot is not hit.
    assert_eq!(
        hit_test(&geometry, &faded, (80.0, top + 18.0), 0.0),
        HitTarget::Clip { clip: sample.video }
    );
    // The fade-out dot at x = 160.
    assert_eq!(
        hit_test(&geometry, &faded, (160.0, top + 5.0), 0.0),
        HitTarget::FadeHandle {
            clip: sample.video,
            edge: Edge::Tail
        }
    );

    // Overlapping dots (< 8 px apart): the longer fade takes the click; with
    // equal fades the side clicked decides (TimelineCanvas.swift:429–433).
    let mut overlap = timeline.clone();
    // width 320: fade in 2.0 -> hi = 160; fade out 2.0 -> ho = 160: both at 160.
    fade_pair(&mut overlap, sample.video, 2.0, 2.0);
    assert_eq!(
        hit_test(&geometry, &overlap, (155.0, top + 5.0), 0.0),
        HitTarget::FadeHandle {
            clip: sample.video,
            edge: Edge::Head
        },
        "equal fades: left of the dot is the fade in"
    );
    assert_eq!(
        hit_test(&geometry, &overlap, (165.0, top + 5.0), 0.0),
        HitTarget::FadeHandle {
            clip: sample.video,
            edge: Edge::Tail
        },
        "equal fades: right of the dot is the fade out"
    );
    // The longer fade wins even when clicked nearer the shorter one.
    fade_pair(&mut overlap, sample.video, 2.0, 2.05); // hi = 160, ho = 320 - 164 = 156
    assert_eq!(
        hit_test(&geometry, &overlap, (158.0, top + 5.0), 0.0),
        HitTarget::FadeHandle {
            clip: sample.video,
            edge: Edge::Tail
        },
        "the longer fade-out is on top"
    );

    // A clip 36 px wide or narrower has no dots (r.width > 36).
    let mut narrow = overlap.clone();
    let video = narrow
        .clips
        .iter_mut()
        .find(|clip| clip.id == sample.video)
        .expect("video");
    video.duration = 36.0 / 80.0;
    assert_eq!(
        hit_test(&geometry, &narrow, (18.0, top + 5.0), 0.0),
        HitTarget::Clip { clip: sample.video },
        "a 36 px clip has no fade dots: its top is the body"
    );
}

fn fade_pair(timeline: &mut TimelineSnapshot, id: ClipId, fade_in: f64, fade_out: f64) {
    let clip = timeline
        .clips
        .iter_mut()
        .find(|clip| clip.id == id)
        .expect("clip");
    clip.fade_in = fade_in;
    clip.fade_out = fade_out;
}

#[test]
fn hit_test_never_hits_locked_tracks_and_reports_lanes_elsewhere() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);
    // The locked clip on V2 is x 80..240, view y 52..114.
    assert_eq!(
        hit_test(&geometry, &timeline, (100.0, 80.0), 0.0),
        HitTarget::TrackEmpty { track: sample.v2 }
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (10.0, 30.0), 0.0),
        HitTarget::NewVideoTrack
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (10.0, RULER_HEIGHT + 290.0), 0.0),
        HitTarget::NewAudioTrack
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (10.0, RULER_HEIGHT + 155.0), 0.0),
        HitTarget::Nothing,
        "the divider between video and audio is no row"
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (10.0, RULER_HEIGHT + 400.0), 0.0),
        HitTarget::Nothing,
        "below the new-audio strip"
    );
    let _ = (sample.v1, sample.a1, sample.a2, sample.music, sample.later);
}

#[test]
fn hit_test_takes_the_first_clip_in_document_order() {
    let sample = sample();
    let mut timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);
    // Two clips on V1 over the same stretch: the one earlier in the document
    // (drawn first, underneath) is the one `hit(at:)` returns (TimelineCanvas.swift:419).
    let overlap = ClipId::new_v4();
    timeline.clips.push(ClipRow {
        id: overlap,
        track: sample.v1,
        kind: ClipKind::Video,
        asset: None,
        start: 0.0,
        duration: 4.0,
        source_start: 0.0,
        speed: 1.0,
        name: String::new(),
        linked: false,
        link: None,
        frozen: false,
        source_limit: None,
        fade_in: 0.0,
        fade_out: 0.0,
        gain_db: 0.0,
    });
    assert_eq!(
        hit_test(&geometry, &timeline, (160.0, 150.0), 0.0),
        HitTarget::Clip { clip: sample.video }
    );
}

// -------------------------------------------------------------------- trims

#[test]
fn trim_drag_follows_the_pointer_on_the_frame_grid() {
    let fixture = trim_fixture();
    let timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    let targets = snap_targets(&timeline, &[fixture.a]);

    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    assert_eq!(drag.clip(), fixture.a);
    assert_eq!(drag.edge(), Edge::Tail);
    assert_eq!(drag.kind(), TrimKind::Normal);
    assert_eq!(drag.group(), &[fixture.a]);

    // 4.1 is exactly 8 px from the end of c at 4.0: it snaps back there.
    let step = drag.update(&timeline, &geometry, 4.1, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 4.0,
            snapped_to: Some(4.0),
            limited: false
        }
    );
    // 4.2 is on the frame grid and away from every target.
    let step = drag.update(&timeline, &geometry, 4.2, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 4.2,
            snapped_to: None,
            limited: false
        }
    );
    // Off the frame grid: 4.22 * 30 = 126.6 -> 127 / 30.
    let step = drag.update(&timeline, &geometry, 4.22, &targets, 0.0);
    assert!((step.to - 127.0 / 30.0).abs() < 1e-9);
    assert_eq!(step.snapped_to, None);
    assert!(!step.limited);

    let edit = drag.finish().expect("the edge moved");
    assert_eq!(
        edit,
        TrimEdit {
            clip: fixture.a,
            edge: Edge::Tail,
            to: 127.0 / 30.0
        }
    );
}

#[test]
fn trim_drag_snaps_to_targets_and_the_playhead_unless_snapping_is_off() {
    let fixture = trim_fixture();
    let timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    let targets = snap_targets(&timeline, &[fixture.a]);
    // a's tail is at 4.0; b starts at 6.0 so the tail can reach 6.0.

    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    // Within 8 px (0.1 s) of b's head at 6.0? 6.0 - 5.95 = 0.05 -> snaps to 6.0,
    // which is also the neighbour limit so the clamp keeps it.
    let step = drag.update(&timeline, &geometry, 5.95, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 6.0,
            snapped_to: Some(6.0),
            limited: false
        },
        "the snap lands exactly on the neighbour limit: clamped == d"
    );

    // Snap to the playhead (4.0 + 0.9 = 4.9 vs playhead 5.0: 0.1 = 8 px, inclusive).
    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    let step = drag.update(&timeline, &geometry, 4.9, &targets, 5.0);
    assert_eq!(
        step,
        TrimStep {
            to: 5.0,
            snapped_to: Some(5.0),
            limited: false
        }
    );

    // Snapping off (⌘ held): the same pointer lands on the frame grid instead.
    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    let step = drag.update_with(&timeline, &geometry, 4.93, &targets, 5.0, false);
    assert_eq!(step.snapped_to, None);
    assert!(!step.limited);
    assert!(
        (step.to - 148.0 / 30.0).abs() < 1e-9,
        "4.93 * 30 = 147.9 -> 148"
    );
}

#[test]
fn trim_drag_stops_at_neighbours_minimum_length_and_source_ends() {
    let fixture = trim_fixture();
    let timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    let targets = snap_targets(&timeline, &[fixture.a]);

    // Tail into the next clip on the same track: b starts at 6.0.
    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    let step = drag.update(&timeline, &geometry, 7.0, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 6.0,
            snapped_to: None,
            limited: true
        }
    );

    // Tail shorter than a frame's minimum (max(MIN_CLIP, 1/fps) = 1/30 s):
    // the head is at 1.0 and the 1e-9 margin keeps the length inside what
    // `Editor::trim` accepts.
    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    let step = drag.update(&timeline, &geometry, 0.0, &targets, 0.0);
    assert!(step.limited);
    assert_eq!(step.snapped_to, None);
    assert!(step.to > 1.0 + 1.0 / 30.0);
    assert!((step.to - (1.0 + 1.0 / 30.0)).abs() < 1e-8);

    // Head cannot pull past the source's start: a starts at 1.0 with source
    // start 1.0 at speed 1, so it can go back 1.0 s, stopping just inside 0.0.
    let mut drag = TrimDrag::begin(fixture.a, Edge::Head, 1.0);
    let step = drag.update(&timeline, &geometry, -0.5, &targets, 0.0);
    assert!(step.limited);
    assert_eq!(step.snapped_to, None);
    assert!(step.to > 0.0 && step.to < 1e-8);

    // Head cannot shrink the clip below one frame: b's tail is 4.0 max ->
    // 4 - 1/30, kept a margin short.
    let mut drag = TrimDrag::begin(fixture.a, Edge::Head, 1.0);
    let step = drag.update(&timeline, &geometry, 5.0, &targets, 0.0);
    assert!(step.limited);
    assert!(step.to < 4.0 - 1.0 / 30.0);
    assert!((step.to - (4.0 - 1.0 / 30.0)).abs() < 1e-8);

    // Tail cannot run past the source's length. b: start 6.0, duration 2.0,
    // source_start 0, source_limit 4.0: at most 4 s long, so its end stops
    // just short of 10.0.
    let targets_b = snap_targets(&timeline, &[fixture.b]);
    let mut drag = TrimDrag::begin(fixture.b, Edge::Tail, 8.0);
    let step = drag.update(&timeline, &geometry, 12.0, &targets_b, 0.0);
    assert!(step.limited);
    assert_eq!(step.snapped_to, None);
    assert!(step.to < 10.0);
    assert!((step.to - 10.0).abs() < 1e-8);
}

#[test]
fn trim_drag_limits_are_shared_by_the_whole_group() {
    let fixture = trim_fixture();
    let timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    // a (V1, 1..4) and c (V2, 2..4) selected: a's tail can only reach 6.0
    // (b's head); c's could reach its source end (10.0). The common limit wins.
    let targets = snap_targets(&timeline, &[fixture.a, fixture.c]);
    let mut drag = TrimDrag::begin_group(&[fixture.a, fixture.c], fixture.a, Edge::Tail, 4.0);
    assert_eq!(drag.group(), &[fixture.a, fixture.c]);
    let step = drag.update(&timeline, &geometry, 8.0, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 6.0,
            snapped_to: None,
            limited: true
        }
    );
    let edits = drag.finish_group(&timeline);
    assert_eq!(
        edits,
        vec![
            TrimEdit {
                clip: fixture.a,
                edge: Edge::Tail,
                to: 6.0
            },
            TrimEdit {
                clip: fixture.c,
                edge: Edge::Tail,
                to: 6.0
            },
        ]
    );

    // The grabbed clip is always part of the group, first.
    let drag = TrimDrag::begin_group(&[fixture.c], fixture.a, Edge::Head, 1.0);
    assert_eq!(drag.group(), &[fixture.a, fixture.c]);
    assert_eq!(drag.clip(), fixture.a);
}

#[test]
fn trim_drag_finishes_with_none_when_nothing_moved() {
    let fixture = trim_fixture();
    let timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    let targets = snap_targets(&timeline, &[fixture.a]);

    // Never updated.
    let drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    assert_eq!(drag.finish(), None);

    // Updated with the pointer where it went down: the edge stays put.
    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    let step = drag.update(&timeline, &geometry, 4.0, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 4.0,
            snapped_to: Some(4.0),
            limited: false
        },
        "c ends at 4.0, so the edge sits on a snap target"
    );
    assert_eq!(drag.clone().finish(), None);
    assert!(drag.finish_group(&timeline).is_empty());

    // A grabbed clip that is not in the timeline yields a limited, unmoving step.
    let mut drag = TrimDrag::begin(ClipId::new_v4(), Edge::Head, 1.0);
    let step = drag.update(&timeline, &geometry, 2.0, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 2.0,
            snapped_to: None,
            limited: true
        }
    );
    assert_eq!(drag.finish(), None);
}

#[test]
fn sticky_trim_ignores_neighbours_and_applies_nothing() {
    let fixture = trim_fixture();
    let timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    let targets = snap_targets(&timeline, &[fixture.a]);
    // a's tail at 4.0 can reach 7.0 under sticky rules even though b starts
    // at 6.0: b would be carried along (TimelineCanvas.swift:996–1037).
    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0).with_kind(TrimKind::Sticky);
    assert_eq!(drag.kind(), TrimKind::Sticky);
    let step = drag.update(&timeline, &geometry, 7.0, &targets, 0.0);
    assert_eq!(
        step,
        TrimStep {
            to: 7.0,
            snapped_to: None,
            limited: false
        }
    );
    // The carried neighbours are not part of TrimEdit: nothing is applied.
    assert_eq!(drag.finish(), None);
    let drag = TrimDrag::begin_group(&[fixture.a, fixture.c], fixture.a, Edge::Tail, 4.0)
        .with_kind(TrimKind::Sticky);
    let mut drag = drag;
    drag.update(&timeline, &geometry, 5.0, &targets, 0.0);
    assert!(drag.finish_group(&timeline).is_empty());
}

// ---------------------------------------------------------------- selection

#[test]
fn selectable_group_expands_links_and_drops_locked_tracks() {
    let sample = sample();
    let timeline = snapshot(&sample.project);

    assert_eq!(
        selectable_group(&timeline, &[sample.video]),
        vec![sample.video, sample.sound],
        "the linked pair in snapshot order"
    );
    assert_eq!(
        selectable_group(&timeline, &[sample.sound]),
        vec![sample.video, sample.sound]
    );
    assert_eq!(
        selectable_group(&timeline, &[sample.later]),
        vec![sample.later],
        "an unlinked clip is its own group"
    );
    assert_eq!(
        selectable_group(&timeline, &[sample.locked]),
        Vec::<ClipId>::new(),
        "a clip on a locked track can't be selected"
    );
    assert_eq!(
        selectable_group(&timeline, &[ClipId::new_v4()]),
        Vec::<ClipId>::new(),
        "an id that is not in the timeline has no group"
    );
    assert_eq!(
        selectable_group(&timeline, &[sample.later, sample.video, sample.later]),
        vec![sample.video, sample.later, sample.sound],
        "duplicates collapse and order is the snapshot's (video, later, locked, sound, music)"
    );
}

#[test]
fn apply_click_selects_the_linked_group_with_shift_add_and_remove() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let mut selection = Vec::new();

    // Plain click: the clip and its linked partner replace the selection.
    apply_click(&timeline, sample.video, false, &mut selection);
    assert_eq!(selection, vec![sample.video, sample.sound]);

    // Plain click on another clip replaces it.
    apply_click(&timeline, sample.later, false, &mut selection);
    assert_eq!(selection, vec![sample.later]);

    // A plain click on a clip already in a multi-selection leaves the
    // selection alone (so the whole selection can be dragged).
    selection = vec![sample.later, sample.music];
    apply_click(&timeline, sample.later, false, &mut selection);
    assert_eq!(selection, vec![sample.later, sample.music]);

    // ⇧ adds the group.
    let mut selection = vec![sample.later];
    apply_click(&timeline, sample.video, true, &mut selection);
    assert_eq!(selection, vec![sample.later, sample.video, sample.sound]);

    // ⇧ on an already selected clip takes its whole group out.
    apply_click(&timeline, sample.video, true, &mut selection);
    assert_eq!(selection, vec![sample.later]);

    // Nothing happens on a locked track.
    let mut selection = vec![sample.later];
    apply_click(&timeline, sample.locked, false, &mut selection);
    assert_eq!(selection, vec![sample.later]);
    apply_click(&timeline, sample.locked, true, &mut selection);
    assert_eq!(selection, vec![sample.later]);
}

#[test]
fn marquee_takes_unlocked_clips_it_touches_and_their_links() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);

    // A box over the left part of V1's row only: x 0..100, view y 120..170.
    // It intersects `video` (x 0..320, view y 115..177) and not `later`.
    let boxed = marquee(
        &timeline,
        &geometry,
        (0.0, 120.0),
        (100.0, 170.0),
        &[],
        false,
    );
    assert_eq!(
        boxed,
        vec![sample.video, sample.sound],
        "the linked audio clip joins even though the box never reaches A1"
    );

    // ⇧ extends the existing selection instead of replacing it.
    let with_base = marquee(
        &timeline,
        &geometry,
        (0.0, 120.0),
        (100.0, 170.0),
        &[sample.later],
        true,
    );
    assert_eq!(with_base, vec![sample.video, sample.later, sample.sound]);

    // Without extend the base is replaced.
    let replaced = marquee(
        &timeline,
        &geometry,
        (0.0, 120.0),
        (100.0, 170.0),
        &[sample.later],
        false,
    );
    assert_eq!(replaced, vec![sample.video, sample.sound]);

    // A box over the locked V2 row takes nothing from it.
    let locked_only = marquee(
        &timeline,
        &geometry,
        (80.0, 55.0),
        (200.0, 110.0),
        &[],
        false,
    );
    assert!(locked_only.is_empty());

    // A box over the audio rows takes `music` and `sound` (and `video` through its link).
    let audio = marquee(
        &timeline,
        &geometry,
        (0.0, 190.0),
        (700.0, 310.0),
        &[],
        false,
    );
    assert_eq!(
        audio,
        vec![sample.video, sample.sound, sample.music],
        "snapshot order"
    );

    // Touching an edge only (zero-area overlap) is not an intersection.
    let touching = marquee(
        &timeline,
        &geometry,
        (320.0, 120.0),
        (400.0, 170.0),
        &[],
        false,
    );
    assert!(
        touching.is_empty(),
        "x = 320 is the clip's right edge: CGRect.intersects needs positive overlap"
    );
    let _ = (
        sample.v1,
        sample.a1,
        sample.a2,
        sample.marker,
        sample.video_asset,
        sample.music_asset,
    );
}

#[test]
fn retain_existing_drops_gone_clips_and_duplicates() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let alien = ClipId::new_v4();
    let mut selection = vec![sample.video, alien, sample.sound, sample.video];
    retain_existing(&timeline, &mut selection);
    assert_eq!(selection, vec![sample.video, sample.sound]);
}

// ------------------------------------------------------- cut tool and scrub

#[test]
fn cut_at_snaps_the_blade_and_refuses_within_half_a_frame_of_an_edge() {
    let fixture = trim_fixture();
    let mut timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    // `a` is 1..4 on V1, view y 115..177; `b` is 6..8; `c` is 2..4 on V2.
    let on_a = (160.0, 150.0); // x 160 = 2.0 s
    assert_eq!(
        cut_at(&timeline, &geometry, on_a, 0.0),
        Some((fixture.a, 2.0))
    );

    // Off the frame grid and away from targets: 2.22 * 30 = 66.6 -> 67 / 30.
    assert_eq!(
        cut_at(&timeline, &geometry, (2.22 * 80.0, 150.0), 0.0),
        Some((fixture.a, 67.0 / 30.0))
    );

    // Snaps within 6 px (0.075 s) to another clip's edge or the playhead:
    // the playhead at 2.5 (x = 200) — 2.48 is 0.02 away, so the cut goes there.
    assert_eq!(
        cut_at(&timeline, &geometry, (2.48 * 80.0, 150.0), 2.5),
        Some((fixture.a, 2.5))
    );
    // Snapping off (⌘ held): frame grid, not the playhead.
    assert_eq!(
        cut_at_with(&timeline, &geometry, (2.48 * 80.0, 150.0), 2.5, false),
        Some((fixture.a, 74.0 / 30.0))
    );

    // Half a frame (0.5 / 30) from the clip's start or end: nothing to cut.
    assert_eq!(
        cut_at(&timeline, &geometry, (1.01 * 80.0, 150.0), 0.0),
        None
    );
    assert_eq!(
        cut_at(&timeline, &geometry, (3.99 * 80.0, 150.0), 0.0),
        None
    );

    // In the gap between clips, in the ruler, or on a locked clip: no clip.
    assert_eq!(cut_at(&timeline, &geometry, (5.0 * 80.0, 150.0), 0.0), None);
    assert_eq!(cut_at(&timeline, &geometry, (160.0, 10.0), 0.0), None);

    timeline
        .tracks
        .iter_mut()
        .find(|row| row.id == fixture.v2)
        .expect("v2")
        .locked = true;
    assert_eq!(
        cut_at(
            &timeline,
            &geometry,
            (200.0, RULER_HEIGHT + 26.0 + 30.0),
            0.0
        ),
        None
    );
}

#[test]
fn scrub_time_snaps_to_targets_or_the_frame_grid_and_clamps_at_zero() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline); // 80 px/s, 30 fps; 6 px = 0.075 s

    // 1.5 s is on no target: the frame grid (45 frames).
    assert_eq!(scrub_time(&timeline, &geometry, 120.0, true), 1.5);
    // 1.48 s: within 0.075 of the in point at 1.0? No (0.48 away); frame grid.
    assert!((scrub_time(&timeline, &geometry, 1.48 * 80.0, true) - 44.0 / 30.0).abs() < 1e-9);
    // 3.98 s: 0.02 s from the video clip's end at 4.0 (a snap target) -> 4.0.
    assert_eq!(scrub_time(&timeline, &geometry, 3.98 * 80.0, true), 4.0);
    // The playhead is not a snap target for the scrub (snapTargets(excluding: [])).
    assert_eq!(
        scrub_time(&timeline, &geometry, 5.03 * 80.0, true),
        151.0 / 30.0
    );
    // Snapping off: only the frame grid.
    assert_eq!(
        scrub_time(&timeline, &geometry, 3.98 * 80.0, false),
        119.0 / 30.0
    );
    // Left of zero clamps to zero.
    assert_eq!(scrub_time(&timeline, &geometry, -40.0, true), 0.0);
    // Scrolled: view x maps through scroll_x.
    let mut scrolled = geometry.clone();
    scrolled.scroll_x = 80.0;
    assert_eq!(scrub_time(&timeline, &scrolled, 120.0, true), 2.5);
}

// ---------------------------------------------------------------- helpers

#[test]
fn gain_line_values_round_trip_and_land_where_the_original_puts_them() {
    assert!((gain_norm(0.0) - 0.3).abs() < 1e-12);
    assert!((gain_norm(12.0) - 0.1).abs() < 1e-12);
    assert!((gain_norm(-60.0) - 0.92).abs() < 1e-12);
    assert_eq!(gain_db(0.3), 0.0);
    assert_eq!(gain_db(0.1), 12.0);
    assert_eq!(gain_db(0.92), -60.0);
    assert_eq!(gain_db(0.0), 12.0, "clamped to 0.1");
    assert_eq!(gain_db(1.0), -60.0, "clamped to 0.92");
    assert_eq!(gain_db(gain_norm(-12.0)), -12.0);
}

#[test]
fn fade_handles_stay_inside_the_clip() {
    let sample = sample();
    let timeline = snapshot(&sample.project);
    let geometry = geometry(&timeline);
    let rect = Rect {
        x: 100.0,
        y: 0.0,
        width: 320.0,
        height: 62.0,
    };
    let mut clip = timeline
        .clips
        .iter()
        .find(|clip| clip.id == sample.video)
        .expect("video")
        .clone();
    clip.fade_in = 1.0;
    clip.fade_out = 1.0;
    assert_eq!(fade_handle_x(&geometry, &clip, rect, true), 180.0);
    assert_eq!(fade_handle_x(&geometry, &clip, rect, false), 340.0);
    clip.fade_in = 0.0;
    assert_eq!(
        fade_handle_x(&geometry, &clip, rect, true),
        106.0,
        "a zero fade keeps 6 px from the edge"
    );
    clip.fade_out = 100.0;
    assert_eq!(
        fade_handle_x(&geometry, &clip, rect, false),
        106.0,
        "a huge fade clamps to the left inset (max then min, like the original)"
    );
}

#[test]
fn hit_target_knows_its_clip() {
    let clip = ClipId::new_v4();
    assert_eq!(HitTarget::Clip { clip }.clip(), Some(clip));
    assert_eq!(
        HitTarget::ClipEdge {
            clip,
            edge: Edge::Head
        }
        .clip(),
        Some(clip)
    );
    assert_eq!(HitTarget::ClipLinkDot { clip }.clip(), Some(clip));
    assert_eq!(
        HitTarget::FadeHandle {
            clip,
            edge: Edge::Tail
        }
        .clip(),
        Some(clip)
    );
    assert_eq!(HitTarget::GainLine { clip }.clip(), Some(clip));
    assert_eq!(HitTarget::Ruler.clip(), None);
    assert_eq!(HitTarget::Nothing.clip(), None);
    let _ = (
        HitTarget::Playhead,
        HitTarget::Marker(MarkerId::new_v4()),
        HitTarget::RangeEdge { is_in: true },
        HitTarget::NewVideoTrack,
        HitTarget::NewAudioTrack,
        HitTarget::TrackEmpty {
            track: TrackId::new_v4(),
        },
    );
    let _ = (
        TrackRow {
            id: TrackId::new_v4(),
            kind: TrackKind::Video,
            index: 0,
            name: String::new(),
            hidden: false,
            muted: false,
            solo: false,
            locked: false,
            gain_db: 0.0,
        },
        MarkerRow {
            id: MarkerId::new_v4(),
            time: 0.0,
            name: String::new(),
            tint: Default::default(),
        },
    );
}

// ------------------------------------------------- regression: review P1/P2

struct ScratchFile(std::path::PathBuf);

impl Drop for ScratchFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn open_editor(name: &str, project: &Project) -> (Editor, ScratchFile) {
    let dir = std::env::temp_dir().join(format!(
        "editroom-editor-interaction-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let path = dir.join(format!("{name}.room"));
    std::fs::write(&path, project.to_json().expect("serialize project")).expect("write project");
    let editor = Editor::open(&path).expect("open project");
    (editor, ScratchFile(path))
}

/// Regression (P1): a trim drag's own `TrimEdit` must be accepted by
/// `Editor::trim`. Head limits can land an ulp past source start on a non-grid
/// source start (30 fps: start 2.0, source 0.1 -> 1.9) and the minimum-length
/// limit can land an ulp short of `MIN_CLIP` at 60 fps; both now keep a margin.
#[test]
fn trim_drag_edits_are_accepted_by_the_editor() {
    for fps in [30.0_f64, 60.0] {
        let mut project = Project::new(1920, 1080, fps);
        let asset_id = AssetId::new_v4();
        project
            .assets
            .push(asset(asset_id, MediaKind::Video, "long", 30.0, false));
        let mut clips = Vec::new();
        for &start in &[0.0_f64, 1.0, 2.0, 3.3] {
            for &source_start in &[0.0_f64, 0.1, 0.3] {
                for &duration in &[0.25_f64, 1.0, 2.0] {
                    let track = Track::new(TrackKind::Video);
                    let track_id = track.id;
                    project.video_tracks.push(track);
                    let id = ClipId::new_v4();
                    project.clips.push(clip(
                        id,
                        track_id,
                        ClipKind::Video,
                        Some(asset_id),
                        start,
                        duration,
                        source_start,
                        None,
                    ));
                    clips.push((id, start, duration));
                }
            }
        }
        let (mut editor, _scratch) = open_editor(&format!("trim-matrix-{fps}"), &project);
        let original = editor.project().clone();
        for (id, start, duration) in clips {
            let drags = [
                (Edge::Head, start, start - 1000.0),
                (Edge::Head, start, start + 1000.0),
                (Edge::Tail, start + duration, start + duration + 1000.0),
                (Edge::Tail, start + duration, start + duration - 1000.0),
            ];
            for (edge, from, to) in drags {
                let snapshot = editor.timeline_snapshot();
                let geometry = geometry(&snapshot);
                let targets = snap_targets(&snapshot, &[id]);
                let mut drag = TrimDrag::begin(id, edge, from);
                let step = drag.update_with(&snapshot, &geometry, to, &targets, 0.0, false);
                assert!(step.to.is_finite());
                if let Some(edit) = drag.finish() {
                    editor
                        .trim(edit.clip, edit.edge, edit.to)
                        .unwrap_or_else(|error| {
                            panic!(
                                "fps {fps} start {start} duration {duration} edge {edge:?} \
                                 to {} rejected: {error}",
                                edit.to
                            )
                        });
                    assert!(editor.undo(), "the trim recorded one undo step");
                    assert_eq!(editor.project(), &original);
                }
            }
        }
    }
}

/// The exact 30 fps case the review named: start 2.0, source_start 0.1, head
/// dragged to the left lands at 1.9 and must be accepted.
#[test]
fn trim_head_to_a_non_grid_source_start_is_accepted() {
    let mut project = Project::new(1920, 1080, 30.0);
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
        2.0,
        1.0,
        0.1,
        None,
    ));
    let snapshot = snapshot(&project);
    let geometry = geometry(&snapshot);
    let targets = snap_targets(&snapshot, &[id]);
    let mut drag = TrimDrag::begin(id, Edge::Head, 2.0);
    let step = drag.update_with(&snapshot, &geometry, 1.9, &targets, 0.0, false);
    assert!(step.limited);
    assert!(step.to >= 1.9 && step.to < 1.9 + 1e-8);
    let edit = drag.finish().expect("the edge moved");
    let mut project_after = project.clone();
    project_after
        .trim_head(id, edit.to)
        .expect("project.trimHead accepts the drag's own edit");
    let (mut editor, _scratch) = open_editor("trim-non-grid", &project);
    editor
        .trim(id, Edge::Head, edit.to)
        .expect("Editor::trim accepts the drag's own edit");
}

/// Group edits share one delta; each clip's own limits are part of the
/// intersection with their margins, so every edit is accepted.
#[test]
fn trim_group_edits_are_accepted_by_the_editor() {
    let mut project = Project::new(1920, 1080, 60.0);
    let asset_id = AssetId::new_v4();
    project
        .assets
        .push(asset(asset_id, MediaKind::Video, "long", 10.0, false));
    let mut ids = Vec::new();
    for (start, source_start, duration) in [(2.0_f64, 0.1_f64, 1.0_f64), (5.0, 0.05, 0.5)] {
        let track = Track::new(TrackKind::Video);
        let track_id = track.id;
        project.video_tracks.push(track);
        let id = ClipId::new_v4();
        project.clips.push(clip(
            id,
            track_id,
            ClipKind::Video,
            Some(asset_id),
            start,
            duration,
            source_start,
            None,
        ));
        ids.push((id, start, duration));
    }
    let (mut editor, _scratch) = open_editor("trim-group", &project);
    let original = editor.project().clone();
    for (edge, pointer) in [(Edge::Head, -100.0), (Edge::Tail, 100.0)] {
        let snapshot = editor.timeline_snapshot();
        let geometry = geometry(&snapshot);
        let mut drag = TrimDrag::begin_group(
            &[ids[0].0, ids[1].0],
            ids[0].0,
            edge,
            if edge == Edge::Head { 2.0 } else { 3.0 },
        );
        drag.update_with(&snapshot, &geometry, pointer, &[], 0.0, false);
        let edits = drag.finish_group(&snapshot);
        assert!(!edits.is_empty());
        for edit in edits {
            editor
                .trim(edit.clip, edit.edge, edit.to)
                .expect("Editor::trim accepts a group edit");
        }
        for _ in 0..2 {
            assert!(editor.undo());
        }
        assert_eq!(editor.project(), &original);
    }
}

/// P1/P2: a clip that disappears mid-drag invalidates the pending edit.
#[test]
fn a_grabbed_clip_that_disappears_invalidates_the_pending_edit() {
    let fixture = trim_fixture();
    let mut timeline = snapshot(&fixture.project);
    let geometry = geometry(&timeline);
    let targets = snap_targets(&timeline, &[fixture.a]);
    let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
    let step = drag.update(&timeline, &geometry, 5.0, &targets, 0.0);
    assert!(!step.limited);
    timeline.clips.retain(|clip| clip.id != fixture.a);
    let step = drag.update(&timeline, &geometry, 6.0, &targets, 0.0);
    assert!(step.limited);
    assert_eq!(drag.finish(), None, "no unvalidated edit on mouse-up");

    // finish_group refuses too when the grabbed clip is gone by mouse-up.
    let timeline = snapshot(&fixture.project);
    let mut drag = TrimDrag::begin_group(&[fixture.a, fixture.c], fixture.a, Edge::Tail, 4.0);
    drag.update(&timeline, &geometry, 5.0, &targets, 0.0);
    let mut without = timeline.clone();
    without.clips.retain(|clip| clip.id != fixture.a);
    assert!(drag.finish_group(&without).is_empty());
}

/// P2: `Rect::contains` is half-open at the max edges like `CGRect.contains`.
#[test]
fn rect_contains_is_half_open_at_the_max_edges() {
    let rect = Rect {
        x: 10.0,
        y: 20.0,
        width: 30.0,
        height: 40.0,
    };
    assert!(rect.contains(10.0, 20.0), "the min edges are included");
    assert!(rect.contains(39.999, 59.999));
    assert!(!rect.contains(40.0, 30.0), "the max x edge is excluded");
    assert!(!rect.contains(20.0, 60.0), "the max y edge is excluded");
    assert!(!rect.contains(9.999, 30.0));
    assert!(!rect.contains(20.0, 19.999));
}

/// P2: on a pixel-exact seam the clip that starts there owns the pixel, not
/// the one that ends there, and the row's bottom edge is not on the row.
#[test]
fn hit_test_at_a_seam_belongs_to_the_clip_that_starts_there() {
    let fixture = trim_fixture();
    let mut project = fixture.project;
    let v1 = project.video_tracks[0].id;
    let asset_id = project.assets[0].id;
    let d = ClipId::new_v4();
    project.clips.push(clip(
        d,
        v1,
        ClipKind::Video,
        Some(asset_id),
        4.0,
        1.0,
        0.0,
        None,
    ));
    let timeline = snapshot(&project);
    let geometry = geometry(&timeline);
    // `a` is 1..4 (x 80..320) and `d` is 4..5 (x 320..400) on V1.
    let mid_y = 150.0;
    assert_eq!(
        hit_test(&geometry, &timeline, (320.0, mid_y), 0.0),
        HitTarget::ClipEdge {
            clip: d,
            edge: Edge::Head
        },
        "the seam pixel belongs to the clip that starts at 4.0"
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (319.999, mid_y), 0.0),
        HitTarget::ClipEdge {
            clip: fixture.a,
            edge: Edge::Tail
        }
    );
    // V1's row ends at view y 177 (115 + 62): the bottom edge is not in it.
    assert_eq!(
        hit_test(&geometry, &timeline, (200.0, 177.0), 0.0),
        HitTarget::TrackEmpty { track: v1 }
    );
}

/// P2: `playsSource` is a kind decision (not `source_limit.is_some()`): a
/// video clip with a missing asset still may not drag its head before source
/// start (the project rejects that), while it has no known source end; a
/// frozen or image clip plays no source at all.
#[test]
fn trim_limits_follow_plays_source_not_source_limit() {
    // Missing asset, video kind, source_start 0.5 at start 2.0.
    let mut project = Project::new(1920, 1080, 30.0);
    let v1 = project.video_tracks[0].id;
    let missing = ClipId::new_v4();
    project.clips.push(clip(
        missing,
        v1,
        ClipKind::Video,
        None,
        2.0,
        1.0,
        0.5,
        None,
    ));
    let timeline = snapshot(&project);
    let row = timeline
        .clips
        .iter()
        .find(|row| row.id == missing)
        .expect("missing-asset clip");
    assert!(!row.frozen);
    assert_eq!(row.source_limit, None, "no asset, no known source end");
    let geom = geometry(&timeline);
    let targets = snap_targets(&timeline, &[missing]);

    // Head cannot pass source start (0.5 s before 2.0).
    let mut drag = TrimDrag::begin(missing, Edge::Head, 2.0);
    let step = drag.update_with(&timeline, &geom, -100.0, &targets, 0.0, false);
    assert!(step.limited);
    assert!(step.to > 1.5 && step.to < 1.5 + 1e-8);
    let mut after = project.clone();
    after
        .trim_head(missing, step.to)
        .expect("project.trimHead accepts the head limit");
    let source_at_to = 0.5 + (step.to - 2.0);
    assert!(source_at_to >= 0.0);

    // Tail has no source end (no asset): it can grow freely.
    let mut drag = TrimDrag::begin(missing, Edge::Tail, 3.0);
    let step = drag.update_with(&timeline, &geom, 10.0, &targets, 0.0, false);
    assert!(!step.limited);
    assert_eq!(step.to, 10.0);
    let mut after = project.clone();
    after
        .trim_tail(missing, step.to)
        .expect("project.trimTail has no limit without an asset");

    // A frozen video clip plays no source: its head may go to zero even
    // though its source_start is 0.5.
    let mut frozen_timeline = timeline.clone();
    let row = frozen_timeline
        .clips
        .iter_mut()
        .find(|row| row.id == missing)
        .expect("row");
    row.frozen = true;
    row.source_limit = None;
    let frozen_targets = snap_targets(&frozen_timeline, &[missing]);
    let mut drag = TrimDrag::begin(missing, Edge::Head, 2.0);
    let step = drag.update_with(&frozen_timeline, &geom, -100.0, &frozen_targets, 0.0, false);
    assert_eq!(step.to, 0.0, "a freeze frame has no source to hold it");

    // An image clip plays no source either.
    let mut image_project = Project::new(1920, 1080, 30.0);
    let v1 = image_project.video_tracks[0].id;
    let image = ClipId::new_v4();
    image_project
        .clips
        .push(clip(image, v1, ClipKind::Image, None, 2.0, 1.0, 0.5, None));
    let image_timeline = snapshot(&image_project);
    assert_eq!(image_timeline.clips[0].source_limit, None);
    let image_geometry = geometry(&image_timeline);
    let image_targets = snap_targets(&image_timeline, &[image]);
    let mut drag = TrimDrag::begin(image, Edge::Head, 2.0);
    let step = drag.update_with(
        &image_timeline,
        &image_geometry,
        -100.0,
        &image_targets,
        0.0,
        false,
    );
    assert_eq!(step.to, 0.0, "an image has no source to hold it");
    let mut after = image_project.clone();
    after
        .trim_head(image, step.to)
        .expect("project.trimHead accepts an image clip's head at zero");
}

/// P2: with no usable frame rate (0, negative, NaN, inf) nothing snaps or
/// divides by zero, and no value becomes infinite or NaN.
#[test]
fn no_usable_frame_rate_snaps_nothing_and_never_divides_by_zero() {
    for fps in [0.0_f64, -30.0, f64::NAN, f64::INFINITY] {
        assert_eq!(half_frame(fps), 0.0);
        assert_eq!(snap_frame(fps, 1.234), 1.234);
        let fixture = trim_fixture();
        let mut timeline = snapshot(&fixture.project);
        timeline.fps = fps;
        let geometry = geometry(&timeline);
        let targets = snap_targets(&timeline, &[fixture.a]);

        let mut drag = TrimDrag::begin(fixture.a, Edge::Tail, 4.0);
        let step = drag.update_with(&timeline, &geometry, 5.0, &targets, 0.0, false);
        assert!(step.to.is_finite(), "fps {fps}: finite trim step");
        let mut drag = TrimDrag::begin(fixture.a, Edge::Head, 1.0);
        let step = drag.update_with(&timeline, &geometry, -100.0, &targets, 0.0, false);
        assert!(step.to.is_finite(), "fps {fps}: finite head limit");

        let cut = cut_at(&timeline, &geometry, (2.5 * 80.0, 150.0), 0.0);
        assert!(
            cut.is_some_and(|(id, t)| id == fixture.a && t.is_finite()),
            "fps {fps}: the blade still cuts at a finite time"
        );
        let scrub = scrub_time(&timeline, &geometry, 2.5 * 80.0, false);
        assert!(scrub.is_finite() && scrub >= 0.0);
    }
}

/// P2: CJK marker names take two cells per character when hit-tested.
#[test]
fn marker_hit_measures_wide_characters_as_two_cells() {
    let sample = sample();
    let mut timeline = snapshot(&sample.project);
    timeline.markers[0].name = "节拍".to_owned();
    let geometry = geometry(&timeline);
    assert_eq!(marker_label_width("节拍"), 24.0);
    assert_eq!(marker_label_width("beat"), 24.0);
    // Marker at 2.5 s is x = 200; with two wide chars the hit box ends at
    // 200 + 12 + 24 = 236 (the old chars * 6 estimate stopped at 224).
    let ruler_y = 10.0;
    assert_eq!(
        hit_test(&geometry, &timeline, (232.0, ruler_y), 0.0),
        HitTarget::Marker(sample.marker)
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (236.0, ruler_y), 0.0),
        HitTarget::Marker(sample.marker)
    );
    assert_eq!(
        hit_test(&geometry, &timeline, (236.5, ruler_y), 0.0),
        HitTarget::Ruler
    );
}
