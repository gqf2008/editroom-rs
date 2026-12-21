//! Timeline geometry and its pure helpers: time ↔ x mapping with scroll and
//! zoom, the ruler's tick interval, timecode formatting, and hit tests. No
//! GPUI types, so the unit tests at the bottom run headless.

use crate::view_model::{ClipKind, TimelineView, TrackKind, TrackView};

/// A point in lanes-local pixels (0 is the lanes' left edge, below the ruler).
#[allow(dead_code)]
pub type LanePoint = (f32, f32);

/// Horizontal mapping between time and pixels.
#[derive(Clone, Copy)]
pub struct XMap {
    /// Pixels per second.
    pub pps: f64,
    /// First visible time (the scroll position), in seconds.
    pub scroll_seconds: f64,
}

impl XMap {
    pub fn new(pps: f64, scroll_seconds: f64) -> Self {
        Self {
            pps,
            scroll_seconds,
        }
    }

    /// Lane x of a time.
    pub fn x(&self, t: f64) -> f32 {
        ((t - self.scroll_seconds) * self.pps) as f32
    }

    /// Time at a lane x.
    pub fn time(&self, x: f32) -> f64 {
        self.scroll_seconds + x as f64 / self.pps
    }
}

/// Vertical layout of the lanes, drawn order: + Video zone, V2…V1, divider,
/// A1…A2, + Audio zone (TimelineLayout.swift:38–59 with zone 26, gap 1,
/// divider 9, rows 56).
#[allow(dead_code)]
pub struct YLayout {
    /// Lane y of each band's top: zones, then one entry per track.
    pub video_zone_y: f32,
    pub track_y: Vec<f32>,
    pub divider_y: f32,
    pub audio_zone_y: f32,
    pub row_height: f32,
    pub content_height: f32,
    /// The caption track's row top (content y 0), `Some` only when the
    /// project has a caption track (`TimelineLayout.captionY`, above the
    /// video zone with its own 1 pt gap: `TimelineLayout.captionSpace`).
    pub caption_y: Option<f32>,
}

impl YLayout {
    /// Bands in draw order: + Video zone, video tracks, the 9pt divider,
    /// audio tracks, then the + Audio zone. The row tops and gaps are
    /// identical to `editroom_editor::interaction::TimelineGeometry::for_timeline`
    /// (the single layout rule the hit tests use): the zone is exactly 26 pt,
    /// every track row is followed by its 1 pt gap, and the 9 pt divider
    /// follows the last video row's gap. Both sides are locked together by
    /// `y_layout_matches_interaction_geometry` below.
    pub fn new(video_tracks: usize, audio_tracks: usize, row_height: f32) -> Self {
        Self::with_captions(video_tracks, audio_tracks, row_height, false)
    }

    /// [`YLayout::new`] plus the caption track's row at the top when
    /// `captions` is true (`TimelineLayout.init(project:rowHeight:)`,
    /// `TimelineLayout.swift:38–59`): 30 pt row + 1 pt gap before the video
    /// zone, shifting every row below it down. `false` gives exactly the
    /// caption-less layout.
    pub fn with_captions(
        video_tracks: usize,
        audio_tracks: usize,
        row_height: f32,
        captions: bool,
    ) -> Self {
        use editroom_editor::interaction::{
            CAPTION_ROW_HEIGHT, NEW_TRACK_ZONE_HEIGHT, ROW_GAP, VIDEO_AUDIO_DIVIDER_HEIGHT,
        };
        let mut y = 0.0_f32;
        let caption_y = if captions {
            let top = y;
            y += CAPTION_ROW_HEIGHT as f32 + ROW_GAP as f32;
            Some(top)
        } else {
            None
        };
        let video_zone_y = y;
        y += NEW_TRACK_ZONE_HEIGHT as f32;
        let mut track_y = Vec::with_capacity(video_tracks + audio_tracks);
        for _ in 0..video_tracks {
            track_y.push(y);
            y += row_height + ROW_GAP as f32;
        }
        let divider_y = y;
        y += VIDEO_AUDIO_DIVIDER_HEIGHT as f32;
        for _ in 0..audio_tracks {
            track_y.push(y);
            y += row_height + ROW_GAP as f32;
        }
        let audio_zone_y = y;
        y += NEW_TRACK_ZONE_HEIGHT as f32;
        Self {
            video_zone_y,
            track_y,
            divider_y,
            audio_zone_y,
            row_height,
            content_height: y,
            caption_y,
        }
    }

    /// Whether a lanes-local y (content pixels, below the ruler and before
    /// scroll) is on the caption track's row. Always false without captions.
    #[allow(dead_code)]
    pub fn in_caption_row(&self, content_y: f32) -> bool {
        use editroom_editor::interaction::CAPTION_ROW_HEIGHT;
        match self.caption_y {
            Some(top) => content_y >= top && content_y < top + CAPTION_ROW_HEIGHT as f32,
            None => false,
        }
    }

    /// Lane y of a track index (draw order).
    pub fn track_top(&self, track: usize) -> f32 {
        self.track_y.get(track).copied().unwrap_or(0.0)
    }

    /// Which band a y falls in: None for zones and the divider (Stage B's
    /// click routing starts here).
    #[allow(dead_code)]
    pub fn track_at(&self, y: f32) -> Option<usize> {
        for (i, top) in self.track_y.iter().enumerate() {
            if y >= *top && y < top + self.row_height + 1.0 {
                return Some(i);
            }
        }
        None
    }
}

/// What one cell of the track-header column is (see [`header_cells`]).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderCellKind {
    /// The C1 caption track's header (only with a caption track).
    Caption,
    /// The "+ Video" new-track zone.
    AddVideo,
    /// A track row: the index into the draw-order tracks list (Vn…V1, A1…An).
    Track(usize),
    /// The divider band between the video and the audio rows.
    Divider,
    /// The "+ Audio" new-track zone.
    AddAudio,
}

/// One cell of the track-header column: its kind and its band in content
/// pixels (0 = the top of the lanes area, below the ruler).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaderCell {
    pub kind: HeaderCellKind,
    pub top: f32,
    pub height: f32,
}

/// The track-header column's cells in draw order for a project's tracks:
/// the caption header (when the project has a caption track), the "+ Video"
/// zone, the video rows (as the tracks list gives them, Vn…V1), the
/// divider, the audio rows and the "+ Audio" zone. Every top and height is
/// the lanes' [`YLayout`] band (caption 30 + 1 pt gap, zone 26, track row
/// `row_height` + 1 pt gap, divider 9), so a header cell never drifts from
/// the lane it labels — the header column used to repeat the ruler corner
/// and let fixed-height cells shrink in its flex column, pushing C1 and the
/// A rows off their lanes.
#[allow(dead_code)]
pub fn header_cells(tracks: &[TrackView], captions: bool, row_height: f32) -> Vec<HeaderCell> {
    use editroom_editor::interaction::{
        CAPTION_ROW_HEIGHT, NEW_TRACK_ZONE_HEIGHT, ROW_GAP, VIDEO_AUDIO_DIVIDER_HEIGHT,
    };
    let video = tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Video)
        .count();
    let audio = tracks.len() - video;
    let layout = YLayout::with_captions(video, audio, row_height, captions);
    let mut cells = Vec::with_capacity(tracks.len() + 4);
    if let Some(top) = layout.caption_y {
        cells.push(HeaderCell {
            kind: HeaderCellKind::Caption,
            top,
            height: CAPTION_ROW_HEIGHT as f32 + ROW_GAP as f32,
        });
    }
    cells.push(HeaderCell {
        kind: HeaderCellKind::AddVideo,
        top: layout.video_zone_y,
        height: NEW_TRACK_ZONE_HEIGHT as f32,
    });
    let mut divider_drawn = false;
    for (index, track) in tracks.iter().enumerate() {
        if track.kind == TrackKind::Audio && !divider_drawn {
            cells.push(HeaderCell {
                kind: HeaderCellKind::Divider,
                top: layout.divider_y,
                height: VIDEO_AUDIO_DIVIDER_HEIGHT as f32,
            });
            divider_drawn = true;
        }
        cells.push(HeaderCell {
            kind: HeaderCellKind::Track(index),
            top: layout.track_top(index),
            height: row_height + ROW_GAP as f32,
        });
    }
    if !divider_drawn {
        cells.push(HeaderCell {
            kind: HeaderCellKind::Divider,
            top: layout.divider_y,
            height: VIDEO_AUDIO_DIVIDER_HEIGHT as f32,
        });
    }
    cells.push(HeaderCell {
        kind: HeaderCellKind::AddAudio,
        top: layout.audio_zone_y,
        height: NEW_TRACK_ZONE_HEIGHT as f32,
    });
    cells
}

/// The ruler's step: the first interval whose pixel width is at least 86
/// (`drawRuler`, TimelineCanvas.swift:1728–1736), with its subdivision count.
pub fn ruler_step(pps: f64) -> (f64, usize) {
    const STEPS: [(f64, usize); 14] = [
        (1.0, 4),
        (2.0, 4),
        (5.0, 5),
        (10.0, 5),
        (15.0, 3),
        (30.0, 6),
        (60.0, 6),
        (120.0, 4),
        (300.0, 5),
        (600.0, 5),
        (900.0, 3),
        (1800.0, 6),
        (3600.0, 6),
        (7200.0, 4),
    ];
    for (major, subdivisions) in STEPS {
        if major * pps >= 86.0 {
            return (major, subdivisions);
        }
    }
    *STEPS.last().expect("static steps are not empty")
}

/// `00:00:12:06` timecode from seconds and the project fps.
pub fn timecode(t: f64, fps: f64) -> String {
    let fps = if fps > 0.0 { fps } else { 30.0 };
    let total_frames = (t * fps).round() as i64;
    let frames = total_frames % fps.round() as i64;
    let total_seconds = total_frames.div_euclid(fps.round() as i64);
    let seconds = total_seconds.rem_euclid(60);
    let minutes = total_seconds.div_euclid(60).rem_euclid(60);
    let hours = total_seconds.div_euclid(3600);
    format!("{hours:02}:{minutes:02}:{seconds:02}:{frames:02}")
}

/// `1:06` / `3:12` style, for library rows and the ruler.
pub fn short_time(t: f64) -> String {
    let total = t.round() as i64;
    let s = total.rem_euclid(60);
    let m = total.div_euclid(60).rem_euclid(60);
    let h = total.div_euclid(3600);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// What a click on the lanes hits (the pure half of `TimelineCanvas.hit`).
/// Stage B's mouse handling routes through these.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// A clip's body; `trim_zone` is Some while the point sits in the edge
    /// strip (up to 7px, never more than a quarter of the clip).
    Clip {
        id: u64,
        trim_zone: Option<bool>,
    },
    Lanes,
}

/// Width of the trim strips, in pixels (edge = min(7, width/4), floor 2).
#[allow(dead_code)]
fn trim_edge(clip_width: f32) -> f32 {
    (7.0_f32).min(clip_width / 4.0).max(2.0)
}

/// Hit test one clip's rect against a point. `rect` is (left, top, width,
/// height) in lane pixels; the clip's edges become trim zones.
#[allow(dead_code)]
pub fn hit_clip(id: u64, rect: (f32, f32, f32, f32), p: LanePoint) -> Option<Hit> {
    let (left, top, width, height) = rect;
    let (x, y) = p;
    if x < left || x > left + width || y < top || y > top + height {
        return None;
    }
    let edge = trim_edge(width);
    let zone = if x - left <= edge {
        Some(true)
    } else if left + width - x <= edge {
        Some(false)
    } else {
        None
    };
    Some(Hit::Clip {
        id,
        trim_zone: zone,
    })
}

/// A clip id with its lane rect.
#[allow(dead_code)]
pub type ClipRect = (u64, (f32, f32, f32, f32));

/// The first clip (highest in draw order wins, like scanning project.clips in
/// order) whose rect contains the point.
#[allow(dead_code)]
pub fn hit_clips(timeline: &TimelineView, rects: &[ClipRect], p: LanePoint) -> Hit {
    for (id, rect) in rects {
        if let Some(hit) = hit_clip(*id, *rect, p) {
            return hit;
        }
    }
    let _ = timeline;
    Hit::Lanes
}

/// The ticked slider for the inspector's playback readout (mock `.ruler`):
/// needle position from a value in `range`, logarithmic like Speed.
#[allow(dead_code)]
pub fn needle(t: f64, range: (f64, f64), logarithmic: bool) -> f32 {
    let (lo, hi) = range;
    if logarithmic && lo > 0.0 {
        let t = t.max(lo).min(hi);
        ((t / lo).ln() / (hi / lo).ln()) as f32
    } else {
        ((t - lo) / (hi - lo)) as f32
    }
    .clamp(0.0, 1.0)
}

/// Whether a clip is audio-shaped for drawing.
#[allow(dead_code)]
pub fn is_audio(kind: ClipKind) -> bool {
    kind.is_audio()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecode_formats_frames_from_fps() {
        assert_eq!(timecode(0.0, 30.0), "00:00:00:00");
        // 12.2s at 30fps = 366 frames = 12s + 6 frames.
        assert_eq!(timecode(12.2, 30.0), "00:00:12:06");
        // 84.625s = 2538.75 frames → 2539 → 84s + 19 frames… wait: 84*30=2520,
        // +19 = 84s 19f. The transport shows 00:01:24:15 for 84.5s.
        assert_eq!(timecode(84.5, 30.0), "00:01:24:15");
        assert_eq!(timecode(3661.0 + 1.0 / 30.0, 30.0), "01:01:01:01");
    }

    #[test]
    fn timecode_zero_fps_falls_back_to_30() {
        assert_eq!(timecode(1.0, 0.0), "00:00:01:00");
    }

    #[test]
    fn ruler_step_selects_coarse_intervals_when_zoomed_out() {
        // The default fit: 50s across ~1300 lanes → ~26 px/s → 5s majors.
        let (major, sub) = ruler_step(26.0);
        assert_eq!(major, 5.0);
        assert_eq!(sub, 5);
        // Zoomed to 0–10s → 130 px/s → 1s majors with 4 subdivisions.
        let (major, sub) = ruler_step(130.0);
        assert_eq!(major, 1.0);
        assert_eq!(sub, 4);
        // Zoomed way out: 60s majors (30s would sit at only 60px).
        assert_eq!(ruler_step(2.0).0, 60.0);
        // Extremely far out: the last step.
        assert_eq!(ruler_step(0.01).0, 7200.0);
    }

    #[test]
    fn x_map_roundtrips_time_through_scroll_and_zoom() {
        let map = XMap::new(26.0, 7.0);
        let x = map.x(12.2);
        assert!((x - (12.2 - 7.0) * 26.0).abs() < 1e-4);
        assert!((map.time(x) - 12.2).abs() < 1e-6);
        // Off-screen times stay monotone.
        assert!(map.x(100.0) > map.x(50.0));
    }

    #[test]
    fn y_layout_rows_match_the_mock() {
        let layout = YLayout::new(2, 2, 56.0);
        // + Video zone (26 pt, no trailing gap), then V2, V1.
        assert_eq!(layout.video_zone_y, 0.0);
        assert_eq!(layout.track_top(0), 26.0);
        assert_eq!(layout.track_top(1), 83.0);
        // Divider at 140 (83+56+1), 9pt; A1, A2 after it.
        assert_eq!(layout.divider_y, 140.0);
        assert_eq!(layout.track_top(2), 149.0);
        assert_eq!(layout.track_top(3), 206.0);
        // The + Audio zone sits under the audio rows, at 263.
        assert_eq!(layout.audio_zone_y, 263.0);
        assert_eq!(layout.content_height, 289.0);
        // Point inside A2's lane resolves to track 3.
        assert_eq!(layout.track_at(210.0), Some(3));
        assert_eq!(layout.track_at(145.0), None); // the divider band
        assert_eq!(layout.track_at(10.0), None); // the + Video zone
        assert_eq!(layout.track_at(268.0), None); // the + Audio zone
    }

    #[test]
    fn y_layout_matches_interaction_geometry() {
        // Drawing (`lanes.rs` / `YLayout`) and hit testing
        // (`interaction::TimelineGeometry`) must use the same row tops; a
        // 1 pt drift here made the visual clip edges disagree with clicks.
        use editroom_editor::interaction::{ROW_GAP, TimelineGeometry};
        for row_height in [30.0_f32, 54.0, 62.0, 110.0] {
            let project = editroom_editor::Project::new(1920, 1080, 30.0);
            let snapshot = editroom_editor::timeline_map::snapshot(&project);
            let video = snapshot
                .tracks
                .iter()
                .filter(|t| t.kind == editroom_project::TrackKind::Video)
                .count();
            let audio = snapshot.tracks.len() - video;
            let layout = YLayout::new(video, audio, row_height);
            let geometry = TimelineGeometry::for_timeline(&snapshot, 100.0, row_height as f64);
            let track_rows: Vec<_> = geometry
                .rows
                .iter()
                .filter(|row| row.track.is_some())
                .collect();
            assert_eq!(track_rows.len(), layout.track_y.len());
            for (i, row) in track_rows.iter().enumerate() {
                assert_eq!(
                    layout.track_top(i) as f64,
                    row.y,
                    "row {i} top at row_height {row_height}"
                );
                assert_eq!(layout.row_height as f64, row.height);
            }
            // The divider starts after the last video row and its gap.
            let last_video = geometry
                .rows
                .iter()
                .rfind(|row| row.track.is_some() && row.kind == editroom_project::TrackKind::Video)
                .expect("video rows");
            assert_eq!(
                layout.divider_y as f64,
                last_video.y + last_video.height + ROW_GAP
            );
            // The + Audio zone is where the interaction layout puts its strip.
            assert_eq!(layout.audio_zone_y as f64, geometry.new_audio_zone_y);
            assert_eq!(
                layout.content_height as f64, geometry.content_height,
                "content height includes the + Audio zone"
            );
        }
    }

    #[test]
    fn y_layout_caption_row_matches_the_original_and_interaction_geometry() {
        let plain = YLayout::new(2, 2, 56.0);
        assert_eq!(plain.caption_y, None);
        let layout = YLayout::with_captions(2, 2, 56.0, true);
        assert_eq!(layout.caption_y, Some(0.0));
        // Everything shifts down by captionRow 30 + gap 1 (TimelineLayout).
        assert_eq!(layout.video_zone_y, plain.video_zone_y + 31.0);
        assert_eq!(layout.divider_y, plain.divider_y + 31.0);
        assert_eq!(layout.audio_zone_y, plain.audio_zone_y + 31.0);
        assert_eq!(layout.content_height, plain.content_height + 31.0);
        for (i, top) in plain.track_y.iter().enumerate() {
            assert_eq!(layout.track_top(i), top + 31.0);
        }
        assert!(layout.in_caption_row(0.0));
        assert!(layout.in_caption_row(29.5));
        assert!(!layout.in_caption_row(30.0));
        assert!(!plain.in_caption_row(0.0));
        // Locked together with the interaction layout, captions included.
        use editroom_editor::interaction::{ROW_GAP, TimelineGeometry};
        for row_height in [30.0_f32, 54.0, 62.0, 110.0] {
            let mut project = editroom_editor::Project::new(1920, 1080, 30.0);
            project.captions = Some(editroom_project::captions::CaptionTrack::default());
            let snapshot = editroom_editor::timeline_map::snapshot(&project);
            let video = snapshot
                .tracks
                .iter()
                .filter(|t| t.kind == editroom_project::TrackKind::Video)
                .count();
            let audio = snapshot.tracks.len() - video;
            let layout = YLayout::with_captions(video, audio, row_height, snapshot.captions);
            let geometry = TimelineGeometry::for_timeline(&snapshot, 100.0, row_height as f64);
            assert_eq!(
                layout.caption_y.map(f64::from),
                geometry.caption_y,
                "caption row at row_height {row_height}"
            );
            let track_rows: Vec<_> = geometry
                .rows
                .iter()
                .filter(|row| row.track.is_some())
                .collect();
            assert_eq!(track_rows.len(), layout.track_y.len());
            for (i, row) in track_rows.iter().enumerate() {
                assert_eq!(layout.track_top(i) as f64, row.y, "row {i} top");
                assert_eq!(layout.row_height as f64, row.height);
            }
            let last_video = geometry
                .rows
                .iter()
                .rfind(|row| row.track.is_some() && row.kind == editroom_project::TrackKind::Video)
                .expect("video rows");
            assert_eq!(
                layout.divider_y as f64,
                last_video.y + last_video.height + ROW_GAP
            );
            assert_eq!(layout.audio_zone_y as f64, geometry.new_audio_zone_y);
            assert_eq!(layout.content_height as f64, geometry.content_height);
        }
    }

    fn caption_track(kind: TrackKind, label: &str) -> TrackView {
        TrackView {
            id: 1,
            kind,
            label: label.into(),
            name: None,
            hidden: false,
            locked: false,
            muted: false,
            solo: false,
            gain_db: 0.0,
            duck_under: None,
            duck_db: -12.0,
            ducks_under: false,
        }
    }

    #[test]
    fn header_cells_align_with_the_lane_bands_with_and_without_captions() {
        use crate::theme;
        use editroom_editor::interaction::TimelineGeometry;
        let tracks = vec![
            caption_track(TrackKind::Video, "V2"),
            caption_track(TrackKind::Video, "V1"),
            caption_track(TrackKind::Audio, "A1"),
            caption_track(TrackKind::Audio, "A2"),
        ];
        for captions in [false, true] {
            let layout = YLayout::with_captions(2, 2, theme::TRACK_ROW_HEIGHT, captions);
            let cells = header_cells(&tracks, captions, theme::TRACK_ROW_HEIGHT);
            // Every cell starts where the previous one ended, the first at
            // the top of the lanes area and the last at the content height.
            assert_eq!(
                cells.first().map(|c| c.top),
                Some(0.0),
                "captions={captions}"
            );
            for pair in cells.windows(2) {
                assert!(
                    (pair[0].top + pair[0].height - pair[1].top).abs() < 1e-4,
                    "cells overlap or leave a gap: {:?} -> {:?}",
                    pair[0],
                    pair[1]
                );
            }
            let last = cells.last().expect("cells");
            assert!((last.top + last.height - layout.content_height).abs() < 1e-4);

            // Each kind sits exactly on its lane band.
            let top_of = |kind: HeaderCellKind| -> (f32, f32) {
                let cell = cells
                    .iter()
                    .find(|cell| cell.kind == kind)
                    .unwrap_or_else(|| panic!("no cell {kind:?}"));
                (cell.top, cell.height)
            };
            if captions {
                assert_eq!(
                    top_of(HeaderCellKind::Caption),
                    (0.0, 30.0 + 1.0),
                    "C1 header over the 30+1 pt caption row"
                );
            } else {
                assert!(
                    !cells
                        .iter()
                        .any(|cell| cell.kind == HeaderCellKind::Caption),
                    "no caption cell without a caption track"
                );
            }
            assert_eq!(
                top_of(HeaderCellKind::AddVideo),
                (layout.video_zone_y, 26.0)
            );
            // Track rows in the draw-order index the lanes use.
            let track_indices: Vec<usize> = cells
                .iter()
                .filter_map(|cell| match cell.kind {
                    HeaderCellKind::Track(i) => Some(i),
                    _ => None,
                })
                .collect();
            assert_eq!(track_indices, vec![0, 1, 2, 3]);
            for index in 0..tracks.len() {
                let (top, height) = top_of(HeaderCellKind::Track(index));
                assert_eq!(top, layout.track_top(index), "track {index} top");
                assert_eq!(height, theme::TRACK_ROW_HEIGHT + 1.0);
            }
            assert_eq!(top_of(HeaderCellKind::Divider), (layout.divider_y, 9.0));
            assert_eq!(
                top_of(HeaderCellKind::AddAudio),
                (layout.audio_zone_y, 26.0)
            );
            // The divider comes after the last video row and before A1.
            let order: Vec<HeaderCellKind> = cells.iter().map(|c| c.kind).collect();
            assert_eq!(
                order,
                vec![
                    HeaderCellKind::Caption,
                    HeaderCellKind::AddVideo,
                    HeaderCellKind::Track(0),
                    HeaderCellKind::Track(1),
                    HeaderCellKind::Divider,
                    HeaderCellKind::Track(2),
                    HeaderCellKind::Track(3),
                    HeaderCellKind::AddAudio,
                ]
                .into_iter()
                .filter(|kind| captions || *kind != HeaderCellKind::Caption)
                .collect::<Vec<_>>()
            );
            // And the same numbers the interaction geometry lays out.
            let mut project = editroom_editor::Project::new(1920, 1080, 30.0);
            project.captions = captions.then(editroom_project::captions::CaptionTrack::default);
            let snapshot = editroom_editor::timeline_map::snapshot(&project);
            let geometry =
                TimelineGeometry::for_timeline(&snapshot, 100.0, theme::TRACK_ROW_HEIGHT as f64);
            let lane_rows: Vec<(f64, f64)> = geometry
                .rows
                .iter()
                .filter(|row| row.track.is_some())
                .map(|row| (row.y, row.height))
                .collect();
            let header_rows: Vec<(f64, f64)> = cells
                .iter()
                .filter_map(|cell| match cell.kind {
                    HeaderCellKind::Track(_) => {
                        Some((f64::from(cell.top), f64::from(theme::TRACK_ROW_HEIGHT)))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(header_rows.len(), lane_rows.len());
            for (index, (lane, header)) in lane_rows.iter().zip(header_rows.iter()).enumerate() {
                assert_eq!(header.0, lane.0, "track row {index} top vs interaction");
                assert_eq!(header.1, lane.1, "track row {index} height vs interaction");
            }
        }
    }

    #[test]
    fn hit_test_finds_clips_and_trim_edges() {
        // A clip from x 100..300 in a lane y 0..56.
        let rect = (100.0, 0.0, 200.0, 56.0);
        assert_eq!(
            hit_clip(7, rect, (150.0, 28.0)),
            Some(Hit::Clip {
                id: 7,
                trim_zone: None
            })
        );
        assert_eq!(
            hit_clip(7, rect, (103.0, 28.0)),
            Some(Hit::Clip {
                id: 7,
                trim_zone: Some(true)
            })
        );
        assert_eq!(
            hit_clip(7, rect, (298.0, 28.0)),
            Some(Hit::Clip {
                id: 7,
                trim_zone: Some(false)
            })
        );
        assert_eq!(hit_clip(7, rect, (90.0, 28.0)), None);
        // A very short clip trims from its quarter-width edges, minimum 2px.
        let tiny = (0.0, 0.0, 10.0, 56.0);
        assert_eq!(
            hit_clip(1, tiny, (2.0, 28.0)),
            Some(Hit::Clip {
                id: 1,
                trim_zone: Some(true)
            })
        );
    }

    #[test]
    fn needle_maps_linear_and_log_ranges() {
        assert!((needle(0.0, (0.0, 1.0), false) - 0.0).abs() < 1e-6);
        assert!((needle(0.5, (0.0, 1.0), false) - 0.5).abs() < 1e-6);
        // Speed 10…5000 log: 200% sits at ln(20)/ln(500).
        let n = needle(200.0, (10.0, 5000.0), true);
        assert!((n - (20.0f64.ln() / 500.0f64.ln()) as f32).abs() < 1e-5);
        // Values outside the range clamp.
        assert_eq!(needle(-5.0, (0.0, 1.0), false), 0.0);
        assert_eq!(needle(9.0, (0.0, 1.0), false), 1.0);
    }
}
