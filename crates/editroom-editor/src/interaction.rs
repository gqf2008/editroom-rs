//! The rules of working on the timeline directly: where things are drawn,
//! what the pointer is on, what a trim drag does, what a click selects.
//!
//! Everything here is pure functions over a [`TimelineSnapshot`] and a
//! [`TimelineGeometry`]; nothing calls into the editor. A view keeps the
//! geometry, rebuilds it when the snapshot changes, and asks these functions
//! on mouse events. The conventions and numbers are the original's
//! (`UI/TimelineLayout.swift`, `UI/TimelineCanvas.swift`).
//!
//! - [`TimelineGeometry`] — built by [`TimelineGeometry::for_timeline`] —
//!   lays the rows out like `TimelineLayout(project:rowHeight:)`
//!   (`TimelineLayout.swift:38–59`): the new-video strip, the video tracks
//!   from the highest down (`Vn … V1`), the divider, the audio tracks top
//!   down (`A1 … An`), the new-audio strip. Its time ↔ x conversions are the
//!   canvas's (`TimelineCanvas.swift:260–267`).
//! - [`hit_test`] returns what the pointer is on ([`HitTarget`]) in the
//!   original's order: in the ruler the playhead beats markers, markers beat
//!   the in/out range's edges, and the ruler takes the rest
//!   (`TimelineCanvas.swift:544–558`); over the tracks, a clip's fade dots,
//!   its trim edges, an audio clip's gain line, then its body
//!   (`TimelineCanvas.swift:414–446`), and clips on locked tracks are never
//!   hit. With no clip under the pointer the lane decides: the new-track
//!   strips or the track's empty space ([`HitTarget::TrackEmpty`]).
//! - [`TrimDrag`] is the state machine of one trim: begin on mouse down,
//!   [`TrimDrag::update`] on each drag, [`TrimDrag::finish`] (or
//!   [`TrimDrag::finish_group`] when a whole selection trims) on mouse up
//!   hands back the edit to apply (or `None` when it didn't move). The
//!   target time snaps (to other clips' edges, the playhead, markers, the
//!   in/out points — within [`SNAP_PIXELS`], off while ⌘ is held) or to the
//!   frame grid, then is limited to what the clips allow (`Project.trimLimits`,
//!   `Project.swift:778–796`). Sticky edges are expressed by
//!   [`TrimKind::Sticky`]; their carried neighbours belong to the editor and
//!   are not applied from here (see [`TrimKind`]).
//! - Selection: a click selects the clip **and what's linked to it**; clips
//!   on locked tracks can't be selected ([`apply_click`],
//!   [`selectable_group`]). A marquee takes every unlocked clip its box
//!   touches (`TimelineCanvas.swift:720–740`).
//! - The cut tool's blade ([`cut_at`]) and the ruler's scrub
//!   ([`scrub_time`]) are pure conversions too.
//!
//! What the original has that this module does not: dragging a diagram
//! (fade handles, gain line, marker flags, range edges, transitions) only
//! has its hit-tested values here — the original's drag math for them lives
//! in `TimelineCanvas.swift:667–719`; moving clips, autoscroll and the
//! sticky carry (`Project.carried`/`fits`) stay with the shell and the
//! editor. There is no ripple trim by dragging an edge in the original:
//! ripple trim is the Q/W commands (`EditorModel.swift:2175`).

use std::collections::HashSet;

use editroom_project::{ClipId, ClipKind, MIN_CLIP, TrackId, TrackKind};

use crate::timeline_map::{ClipRow, TimelineSnapshot};
use crate::{Edge, MarkerId};

/// Fewest and most pixels a second may be shown at (`TimelineViewState.minPPS`/`maxPPS`, `EditorModel.swift:18–19`).
pub const MIN_PIXELS_PER_SECOND: f64 = 0.05;
pub const MAX_PIXELS_PER_SECOND: f64 = 2400.0;

/// Pixels per second a new timeline starts at (`TimelineViewState.pps = 80`, `EditorModel.swift:21`).
pub const DEFAULT_PIXELS_PER_SECOND: f64 = 80.0;

/// The ruler's height (`TimelineLayout.ruler`, `TimelineLayout.swift:5`).
pub const RULER_HEIGHT: f64 = 26.0;

/// The strips above the video tracks and below the audio tracks that drop
/// a clip on to make a new track (`TimelineLayout.zone`, `TimelineLayout.swift:6`).
pub const NEW_TRACK_ZONE_HEIGHT: f64 = 26.0;

/// The strip between the video and the audio tracks (`TimelineLayout.divider`, `TimelineLayout.swift:8`).
pub const VIDEO_AUDIO_DIVIDER_HEIGHT: f64 = 9.0;

/// The gap under every track row (`TimelineLayout.gap`, `TimelineLayout.swift:7`).
pub const ROW_GAP: f64 = 1.0;

/// The caption track's row, above the video tracks (`TimelineLayout.captionRow`,
/// `TimelineLayout.swift:33`). It takes `CAPTION_ROW_HEIGHT + ROW_GAP` of
/// content height when the project has a caption track.
pub const CAPTION_ROW_HEIGHT: f64 = 30.0;

/// A track row's default height, and its range (`TimelineViewState.rowHeight`, `rowRange`, `EditorModel.swift:24,32`).
pub const DEFAULT_ROW_HEIGHT: f64 = 62.0;
pub const MIN_ROW_HEIGHT: f64 = 30.0;
pub const MAX_ROW_HEIGHT: f64 = 110.0;

/// How close, in pixels, a dragged edge must come to something to snap to it
/// (`TimelineCanvas.snap(…, pixels: 8)` default, `TimelineCanvas.swift:350`).
pub const SNAP_PIXELS: f64 = 8.0;

/// The snapping distance the original passes for scrubbing, the cut tool,
/// marker drags and range edges (`pixels: 6`, `TimelineCanvas.swift:505,696,715,811`).
pub const FINE_SNAP_PIXELS: f64 = 6.0;

/// How close, in pixels, the pointer must be to the playhead in the ruler for
/// a press to take the playhead (`abs(p.x - x(model.playhead)) <= 6`,
/// `TimelineCanvas.swift:547`).
pub const PLAYHEAD_HIT_HALF_WIDTH: f64 = 6.0;

/// How close, in pixels, the pointer must be to an in/out range edge
/// (`abs(p.x - x(edge)) < 5`, `TimelineCanvas.swift:1829–1834`).
pub const RANGE_EDGE_HIT_HALF_WIDTH: f64 = 5.0;

/// A marker's flag and name are hit from this far left of its time to the
/// end of its name (`p.x >= mx - 4`, `p.x <= mx + 12 + label width`,
/// `TimelineCanvas.swift:1821–1827`).
pub const MARKER_HIT_LEFT: f64 = 4.0;
pub const MARKER_HIT_LEAD: f64 = 12.0;

/// Rough advance of one character of a marker's name in pixels: the original
/// measures it in SF Mono 10 pt medium (`TimelineCanvas.swift:1811–1818`);
/// 10 pt SF Mono advances about 6 px a character. East Asian wide characters
/// (CJK, kana, Hangul, fullwidth forms) take two cells — see
/// [`marker_label_width`]. The shell may measure better, but the hit box has
/// to exist without a text layout.
pub const MARKER_LABEL_ADVANCE: f64 = 6.0;

/// Whether `c` is an East Asian wide/fullwidth character that takes two
/// cells in a monospaced font (the same main ranges as `EastAsianWidth`:
/// Hangul Jamo, CJK radicals and ideographs, kana, Hangul syllables,
/// fullwidth forms and the supplementary ideographic planes).
fn is_wide_char(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x3FFFD
    )
}

/// The width of a marker's name in pixels: [`MARKER_LABEL_ADVANCE`] per
/// narrow character and twice that per wide one, standing in for the
/// original's `NSAttributedString.size().width` in SF Mono 10 pt.
pub fn marker_label_width(name: &str) -> f64 {
    name.chars()
        .map(|c| {
            if is_wide_char(c) {
                MARKER_LABEL_ADVANCE * 2.0
            } else {
                MARKER_LABEL_ADVANCE
            }
        })
        .sum()
}

/// A clip's trim-edge hit zone is `min(7, max(2, width / 4))` wide
/// (`TimelineCanvas.swift:437`).
pub const CLIP_EDGE_MAX_HIT: f64 = 7.0;
pub const CLIP_EDGE_MIN_HIT: f64 = 2.0;

/// Fade dots: only on a clip wider than 36 px with a fade set, only in the
/// top 17 px of the clip, and only within 7 px of the dot
/// (`TimelineCanvas.swift:423–435`); the dot keeps 6 px from either edge
/// (`TimelineCanvas.swift:365–368`).
pub const FADE_HANDLE_MIN_WIDTH: f64 = 36.0;
pub const FADE_HANDLE_TOP: f64 = 17.0;
pub const FADE_HANDLE_HIT: f64 = 7.0;
pub const FADE_HANDLE_INSET: f64 = 6.0;
pub const FADE_HANDLE_OVERLAP: f64 = 8.0;

/// An audio clip's gain line is hit within 3.5 px of its level
/// (`TimelineCanvas.swift:440`).
pub const GAIN_LINE_HIT: f64 = 3.5;

/// A rectangle in view pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    /// Whether the rectangle contains the point: the min edges are included
    /// and the max edges are not, like `CGRect.contains` in the original
    /// (`TimelineCanvas.swift:420`). A clip ending at a seam does not own the
    /// pixel that starts the next one.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// Whether two rectangles overlap by a positive area — `CGRect.intersects`
    /// in the original (`TimelineCanvas.swift:728`): touching edges do not
    /// count.
    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }
}

/// One track's row: where it is, and which track it is. `track` is `None`
/// for the strips that make a new track (`new_video_zone_y` /
/// `new_audio_zone_y`), whose `y` and `height` in `rows` are the strip's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowGeometry {
    pub track: Option<TrackId>,
    pub kind: TrackKind,
    /// The row's top, in content pixels: below the ruler, before scrolling.
    pub y: f64,
    pub height: f64,
}

/// The timeline's layout: zoom, scroll, and where every row is.
///
/// Coordinates: **view** pixels are what the pointer reports, origin at the
/// top-left of the timeline view, the ruler occupying `0..RULER_HEIGHT`.
/// **Content** pixels start under the ruler, before scrolling.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineGeometry {
    /// Horizontal zoom.
    pub pixels_per_second: f64,
    /// How far the view is scrolled right, in pixels.
    pub scroll_x: f64,
    /// How far the view is scrolled down, in pixels.
    pub scroll_y: f64,
    /// Every row top to bottom, in display order: the new-video strip (its
    /// `track` is `None`), the track rows (`Vn … V1`, `A1 … An`), the
    /// new-audio strip (also `track: None`). The divider between video and
    /// audio is not a row: `row_at` answers `None` there.
    pub rows: Vec<RowGeometry>,
    /// The "drop here for a new video track" strip (content pixels).
    pub new_video_zone_y: f64,
    /// The "drop here for a new audio track" strip (content pixels).
    pub new_audio_zone_y: f64,
    /// How tall the whole content is, for the scroll bar.
    pub content_height: f64,
    /// The caption track's row top, in content pixels: `Some(0.0)` when the
    /// project has a caption track (the C1 row sits above the video zone,
    /// like the original `TimelineLayout.captionY`), `None` otherwise.
    pub caption_y: Option<f64>,
}

impl TimelineGeometry {
    /// Lays the snapshot's tracks out at `pixels_per_second` and
    /// `row_height`, unscrolled — the original's `TimelineLayout(project:rowHeight:)`
    /// (`TimelineLayout.swift:38–59`). A project with captions (`snapshot.captions`)
    /// puts the 30 pt C1 row plus its 1 pt gap above the video zone, exactly
    /// like `TimelineLayout.captionSpace`; without one the layout is unchanged.
    /// The zoom and the row height are held to the original's ranges
    /// (`TimelineViewState.rowRange` / `minPPS` / `maxPPS`), as `setView` does
    /// (`EditorModel.swift:1556–1568`).
    pub fn for_timeline(
        timeline: &TimelineSnapshot,
        pixels_per_second: f64,
        row_height: f64,
    ) -> TimelineGeometry {
        let pps = if pixels_per_second.is_finite() {
            pixels_per_second.clamp(MIN_PIXELS_PER_SECOND, MAX_PIXELS_PER_SECOND)
        } else {
            DEFAULT_PIXELS_PER_SECOND
        };
        let height = if row_height.is_finite() {
            row_height.clamp(MIN_ROW_HEIGHT, MAX_ROW_HEIGHT)
        } else {
            DEFAULT_ROW_HEIGHT
        }
        .round();
        let mut rows = Vec::with_capacity(timeline.tracks.len() + 2);
        let mut y = 0.0;
        let caption_y = if timeline.captions {
            let top = y;
            y += CAPTION_ROW_HEIGHT + ROW_GAP;
            Some(top)
        } else {
            None
        };
        let new_video_zone_y = y;
        rows.push(RowGeometry {
            track: None,
            kind: TrackKind::Video,
            y,
            height: NEW_TRACK_ZONE_HEIGHT,
        });
        y += NEW_TRACK_ZONE_HEIGHT;
        // `TimelineSnapshot::tracks` is already Vn … V1, A1 … An; keep each
        // kind in its own block so the divider lands between them whatever
        // order the snapshot lists them in.
        for track in timeline
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
        {
            rows.push(RowGeometry {
                track: Some(track.id),
                kind: TrackKind::Video,
                y,
                height,
            });
            y += height + ROW_GAP;
        }
        y += VIDEO_AUDIO_DIVIDER_HEIGHT;
        for track in timeline
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
        {
            rows.push(RowGeometry {
                track: Some(track.id),
                kind: TrackKind::Audio,
                y,
                height,
            });
            y += height + ROW_GAP;
        }
        let new_audio_zone_y = y;
        rows.push(RowGeometry {
            track: None,
            kind: TrackKind::Audio,
            y,
            height: NEW_TRACK_ZONE_HEIGHT,
        });
        y += NEW_TRACK_ZONE_HEIGHT;
        TimelineGeometry {
            pixels_per_second: pps,
            scroll_x: 0.0,
            scroll_y: 0.0,
            rows,
            new_video_zone_y,
            new_audio_zone_y,
            content_height: y,
            caption_y,
        }
    }

    /// Whether view `y` is on the caption track's row (`TimelineCanvas.inCaptionRow`,
    /// `TimelineCanvas.swift:277–281`). Always false without a caption track.
    pub fn in_caption_row(&self, view_y: f64) -> bool {
        if view_y < RULER_HEIGHT {
            return false;
        }
        let cy = view_y - RULER_HEIGHT + self.scroll_y;
        match self.caption_y {
            Some(top) => cy >= top && cy < top + CAPTION_ROW_HEIGHT,
            None => false,
        }
    }

    /// Where a caption block is drawn, in view pixels (`TimelineCanvas.captionRect`,
    /// `TimelineCanvas.swift:270–275`): from its start to its end, at least two
    /// pixels wide. `None` when the project has no caption track.
    pub fn caption_rect(&self, start: f64, end: f64) -> Option<Rect> {
        let top = self.caption_y?;
        let content = self.caption_rect_content(start, end)?;
        Some(Rect {
            x: content.x - self.scroll_x,
            y: RULER_HEIGHT + top - self.scroll_y,
            width: content.width,
            height: content.height,
        })
    }

    /// Where a caption block sits in content pixels (scroll not applied), for
    /// marquee drags that keep their origin in content coordinates like the
    /// original (`TimelineCanvas.swift:565–579`). `None` without captions.
    pub fn caption_rect_content(&self, start: f64, end: f64) -> Option<Rect> {
        let top = self.caption_y?;
        Some(Rect {
            x: start * self.pixels_per_second,
            y: top,
            width: ((end - start) * self.pixels_per_second).max(2.0),
            height: CAPTION_ROW_HEIGHT,
        })
    }

    /// The view x of timeline time `t` (`TimelineCanvas.x(_:)`, `TimelineCanvas.swift:260`).
    pub fn x(&self, t: f64) -> f64 {
        t * self.pixels_per_second - self.scroll_x
    }

    /// The timeline time at view x (`TimelineCanvas.time(atX:)`, `TimelineCanvas.swift:261`).
    pub fn time(&self, x: f64) -> f64 {
        (x + self.scroll_x) / self.pixels_per_second
    }

    /// The row under view y, if the pointer is on one — the original's
    /// `lane(atY:)` (`TimelineCanvas.swift:288–296`): the new-video strip
    /// above the video tracks, the new-audio strip from the bottom of the
    /// audio tracks down, a track row (the 1-px gap below a row counts as
    /// that row). The ruler, the divider and the gap under the video tracks
    /// answer `None`.
    pub fn row_at(&self, y: f64) -> Option<&RowGeometry> {
        if y < RULER_HEIGHT {
            return None;
        }
        let cy = y - RULER_HEIGHT + self.scroll_y;
        if cy < 0.0 {
            return None;
        }
        // The caption row (and its gap) is above the video zone: no row.
        if self.caption_y.is_some() && cy < self.new_video_zone_y {
            return None;
        }
        if cy >= self.new_video_zone_y && cy < self.new_video_zone_y + NEW_TRACK_ZONE_HEIGHT {
            return self.rows.iter().find(|row| {
                row.track.is_none()
                    && row.kind == TrackKind::Video
                    && row.y == self.new_video_zone_y
            });
        }
        if cy >= self.new_audio_zone_y {
            return self.rows.iter().find(|row| {
                row.track.is_none()
                    && row.kind == TrackKind::Audio
                    && row.y == self.new_audio_zone_y
            });
        }
        self.rows
            .iter()
            .find(|row| row.track.is_some() && cy >= row.y && cy < row.y + row.height + ROW_GAP)
    }

    /// Where a clip is drawn, in view pixels (`TimelineCanvas.rect(for:)`,
    /// `TimelineCanvas.swift:263–267`): from its start to its end on its
    /// track's row, at least one pixel wide. `None` when its track is not in
    /// the snapshot.
    pub fn clip_rect(&self, clip: &ClipRow) -> Option<Rect> {
        let row = self.rows.iter().find(|row| row.track == Some(clip.track))?;
        Some(Rect {
            x: self.x(clip.start),
            y: RULER_HEIGHT + row.y - self.scroll_y,
            width: (clip.duration * self.pixels_per_second).max(1.0),
            height: row.height,
        })
    }

    /// Nearest `t` to snap to among `targets`, when one is within
    /// [`SNAP_PIXELS`]; returns the time it snapped to and the target it
    /// snapped to (`TimelineCanvas.snap`, `TimelineCanvas.swift:350–361`).
    /// Ties keep the earlier target, as the original's strict `<` does.
    pub fn snap(&self, t: f64, targets: &[f64]) -> Option<(f64, f64)> {
        self.snap_within(t, targets, SNAP_PIXELS)
    }

    /// [`TimelineGeometry::snap`] with the snapping distance in pixels the
    /// caller wants (the original passes 6 for scrubbing, the cut tool,
    /// marker drags and range edges; 8 elsewhere). Returns the snapped time
    /// (`t + delta`) and the target time.
    pub fn snap_within(&self, t: f64, targets: &[f64], pixels: f64) -> Option<(f64, f64)> {
        if self.pixels_per_second <= 0.0 || !self.pixels_per_second.is_finite() {
            return None;
        }
        let threshold = pixels / self.pixels_per_second;
        let mut best: Option<(f64, f64)> = None;
        for &target in targets {
            let d = target - t;
            if d.abs() <= threshold
                && best.is_none_or(|(_, best_target)| d.abs() < (best_target - t).abs())
            {
                best = Some((t + d, target));
            }
        }
        best
    }
}

/// One frame in seconds; zero when the frame rate is not usable (not finite
/// or not positive), so nothing divides by zero or produces an infinity.
fn frame_period(fps: f64) -> f64 {
    if fps.is_finite() && fps > 0.0 {
        1.0 / fps
    } else {
        0.0
    }
}

/// Half a frame in seconds (`0.5 / fps`) — the original's split window and
/// marker tolerance; zero when the frame rate is not usable (not finite or
/// not positive), so nothing divides by zero or produces an infinity.
pub fn half_frame(fps: f64) -> f64 {
    if fps.is_finite() && fps > 0.0 {
        0.5 / fps
    } else {
        0.0
    }
}

/// The time at the frame grid nearest to `t` (`Project.snapFrame`,
/// `Project.swift:670`). With no usable frame rate (not finite or not
/// positive) the time is left as it is — nothing snaps.
pub fn snap_frame(fps: f64, t: f64) -> f64 {
    if !fps.is_finite() || fps <= 0.0 {
        return t;
    }
    (t * fps).round() / fps
}

/// The gain line's height in a clip, as a fraction from the top: 0 dB sits
/// at 0.3, +12 dB at 0.1, −60 dB at 0.92 (`TimelineCanvas.gainNorm`,
/// `TimelineCanvas.swift:370–372`).
pub fn gain_norm(db: f64) -> f64 {
    if db >= 0.0 {
        0.3 - (db / 12.0) * 0.2
    } else {
        0.3 + (-db / 60.0) * 0.62
    }
}

/// The dB level at a gain-line fraction, in tenths (`TimelineCanvas.gainDB`,
/// `TimelineCanvas.swift:374–378`). The drag clamps the fraction to
/// 0.1…0.92 (`TimelineCanvas.swift:375`) and reports −60 dB below −59.5 dB
/// (`TimelineCanvas.swift:684–685`).
pub fn gain_db(norm: f64) -> f64 {
    let n = norm.clamp(0.1, 0.92);
    let db = if n <= 0.3 {
        ((0.3 - n) / 0.2) * 12.0
    } else {
        -((n - 0.3) / 0.62) * 60.0
    };
    (db * 10.0).round() / 10.0
}

/// Where a clip's fade-in or fade-out dot sits, in view x
/// (`TimelineCanvas.fadeHandleX`, `TimelineCanvas.swift:365–368`): the fade's
/// length from the clip's edge, kept 6 px inside the clip.
pub fn fade_handle_x(
    geometry: &TimelineGeometry,
    clip: &ClipRow,
    rect: Rect,
    fade_in: bool,
) -> f64 {
    let raw = if fade_in {
        rect.x + clip.fade_in * geometry.pixels_per_second
    } else {
        rect.x + rect.width - clip.fade_out * geometry.pixels_per_second
    };
    raw.max(rect.x + FADE_HANDLE_INSET)
        .min(rect.x + rect.width - FADE_HANDLE_INSET)
}

/// Every clip edge, the timeline's zero and the in/out points — what things
/// snap to (original `Project.snapTargets(excluding:)`, `Project.swift:757–767`).
/// `excluding` leaves out the clips being dragged (a clip doesn't snap to
/// its own edges).
pub fn snap_targets(timeline: &TimelineSnapshot, excluding: &[ClipId]) -> Vec<f64> {
    let mut out = Vec::with_capacity(2 + timeline.markers.len() + 2 + timeline.clips.len() * 2);
    out.push(0.0);
    out.extend(timeline.markers.iter().map(|marker| marker.time));
    if let Some(t) = timeline.in_point {
        out.push(t);
    }
    if let Some(t) = timeline.out_point {
        out.push(t);
    }
    for clip in &timeline.clips {
        if excluding.contains(&clip.id) {
            continue;
        }
        out.push(clip.start);
        out.push(clip.end());
    }
    out
}

/// Sorted, de-duplicated edit points for jumping the playhead to the
/// previous or next edit (original `Project.editPoints`, `Project.swift:769–775`):
/// zero, every clip's start and end, and every marker's time.
pub fn edit_points(timeline: &TimelineSnapshot) -> Vec<f64> {
    let mut points = Vec::with_capacity(1 + timeline.clips.len() * 2 + timeline.markers.len());
    points.push(0.0);
    for clip in &timeline.clips {
        points.push(clip.start);
        points.push(clip.end());
    }
    for marker in &timeline.markers {
        points.push(marker.time);
    }
    points.sort_by(f64::total_cmp);
    points.dedup();
    points
}

/// What the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    /// The ruler away from its handles: dragging scrubs the playhead.
    Ruler,
    /// The playhead's line, in the ruler (`abs(p.x - x(playhead)) <= 6`,
    /// `TimelineCanvas.swift:547`). The original's playhead view lets
    /// clicks through (`PlayheadView.hitTest` returns nil) and the tracks
    /// area has no playhead hit, so this is only ever returned in the ruler.
    Playhead,
    /// A marker's flag or name (`TimelineCanvas.markerHit`, `TimelineCanvas.swift:1821–1827`).
    Marker(MarkerId),
    /// One end of the in/out range bar; `is_in` tells which.
    RangeEdge { is_in: bool },
    /// The strip above the video tracks.
    NewVideoTrack,
    /// The strip below the audio tracks.
    NewAudioTrack,
    /// A track's empty space (a click clears the selection, a drag marquees).
    TrackEmpty { track: TrackId },
    /// A clip's body: a click selects, a drag moves.
    Clip { clip: ClipId },
    /// A clip's left or right edge: a drag trims. `Edge::Head` is the left
    /// edge, `Edge::Tail` the right.
    ClipEdge { clip: ClipId, edge: Edge },
    /// The dot joining a clip to its linked partner (a drag moves both).
    ///
    /// The original has no such dot: a linked pair is shown by selecting
    /// both (`Project.linked`) and dragging either moves both
    /// (`TimelineCanvas.swift:657,864–906`). `hit_test` never returns this
    /// variant; it stays for an interface that draws one.
    ClipLinkDot { clip: ClipId },
    /// A fade-in or fade-out handle (shown only once the fade is set).
    /// `Edge::Head` is the fade-in dot, `Edge::Tail` the fade-out dot.
    FadeHandle { clip: ClipId, edge: Edge },
    /// The level line of an audio clip (a drag changes its gain).
    GainLine { clip: ClipId },
    /// The caption track's row (only with a caption track): caption blocks
    /// are hit in the app, which owns their layout (`TimelineCanvas.inCaptionRow`,
    /// `TimelineCanvas.swift:277–281`).
    CaptionRow,
    /// Between the tracks, or below the new-audio strip.
    Nothing,
}

impl HitTarget {
    /// The clip this target is part of, if any.
    pub fn clip(&self) -> Option<ClipId> {
        match self {
            HitTarget::Clip { clip }
            | HitTarget::ClipEdge { clip, .. }
            | HitTarget::ClipLinkDot { clip }
            | HitTarget::FadeHandle { clip, .. }
            | HitTarget::GainLine { clip } => Some(*clip),
            HitTarget::Ruler
            | HitTarget::Playhead
            | HitTarget::Marker(_)
            | HitTarget::RangeEdge { .. }
            | HitTarget::NewVideoTrack
            | HitTarget::NewAudioTrack
            | HitTarget::TrackEmpty { .. }
            | HitTarget::CaptionRow
            | HitTarget::Nothing => None,
        }
    }
}

/// The zone of a clip the pointer is in (`TimelineCanvas.hit`, the `Hit.zone`s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipZone {
    Body,
    Head,
    Tail,
    FadeIn,
    FadeOut,
    Gain,
}

/// Whether the track is locked in this snapshot (`Project.isLocked`).
fn track_locked(timeline: &TimelineSnapshot, track: TrackId) -> bool {
    timeline
        .tracks
        .iter()
        .any(|row| row.id == track && row.locked)
}

/// The clip under `point` and the zone of it, in document order (the order
/// the clips are drawn in), skipping clips on locked tracks — the original's
/// `hit(at:)` (`TimelineCanvas.swift:414–446`). `point.y` must be at or
/// below the ruler.
fn hit_clip(
    geometry: &TimelineGeometry,
    timeline: &TimelineSnapshot,
    point: (f64, f64),
) -> Option<(ClipId, ClipZone)> {
    let (px, py) = point;
    if py < RULER_HEIGHT {
        return None;
    }
    for clip in &timeline.clips {
        if track_locked(timeline, clip.track) {
            continue;
        }
        let Some(rect) = geometry.clip_rect(clip) else {
            continue;
        };
        if !rect.contains(px, py) {
            continue;
        }
        // Fade dots only for fades set: an unset fade has no dot to catch
        // the mouse, so a clip's edges always trim (`TimelineCanvas.swift:421–423`).
        let show_handles =
            rect.width > FADE_HANDLE_MIN_WIDTH && (clip.fade_in > 0.0 || clip.fade_out > 0.0);
        if show_handles && py < rect.y + FADE_HANDLE_TOP {
            let hi = fade_handle_x(geometry, clip, rect, true);
            let ho = fade_handle_x(geometry, clip, rect, false);
            let di = if clip.fade_in > 0.0 {
                (px - hi).abs()
            } else {
                f64::INFINITY
            };
            let dout = if clip.fade_out > 0.0 {
                (px - ho).abs()
            } else {
                f64::INFINITY
            };
            if di.min(dout) <= FADE_HANDLE_HIT {
                let mut take_in = di <= dout;
                // Overlapping dots: the one with the longer fade (the one
                // dragged there) is on top and takes the click; with equal
                // fades, the side clicked decides (`TimelineCanvas.swift:429–433`).
                if (hi - ho).abs() < FADE_HANDLE_OVERLAP
                    && clip.fade_in > 0.0
                    && clip.fade_out > 0.0
                {
                    take_in = if clip.fade_in != clip.fade_out {
                        clip.fade_in > clip.fade_out
                    } else {
                        px < hi
                    };
                }
                return Some((
                    clip.id,
                    if take_in {
                        ClipZone::FadeIn
                    } else {
                        ClipZone::FadeOut
                    },
                ));
            }
        }
        let edge = (rect.width / 4.0).clamp(CLIP_EDGE_MIN_HIT, CLIP_EDGE_MAX_HIT);
        if px - rect.x <= edge {
            return Some((clip.id, ClipZone::Head));
        }
        if rect.x + rect.width - px <= edge {
            return Some((clip.id, ClipZone::Tail));
        }
        if clip.kind == ClipKind::Audio
            && (py - (rect.y + gain_norm(clip.gain_db) * rect.height)).abs() <= GAIN_LINE_HIT
        {
            return Some((clip.id, ClipZone::Gain));
        }
        return Some((clip.id, ClipZone::Body));
    }
    None
}

/// The marker whose flag or name is under view x on the ruler; the last one
/// drawn (the latest by time) wins (`TimelineCanvas.markerHit`,
/// `TimelineCanvas.swift:1821–1827`; `Project.markerList` is sorted by time,
/// `Project.swift:730`).
fn marker_hit(
    geometry: &TimelineGeometry,
    timeline: &TimelineSnapshot,
    px: f64,
) -> Option<MarkerId> {
    let mut markers: Vec<_> = timeline.markers.iter().collect();
    markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    for marker in markers.into_iter().rev() {
        let mx = geometry.x(marker.time);
        let label_width = marker_label_width(&marker.name);
        if px >= mx - MARKER_HIT_LEFT && px <= mx + MARKER_HIT_LEAD + label_width {
            return Some(marker.id);
        }
    }
    None
}

/// One end of the in/out range bar under view x (`TimelineCanvas.rangeEdgeHit`,
/// `TimelineCanvas.swift:1829–1834`). The in point is tested first.
fn range_edge_hit(
    geometry: &TimelineGeometry,
    timeline: &TimelineSnapshot,
    px: f64,
) -> Option<bool> {
    if let Some(inn) = timeline.in_point
        && (px - geometry.x(inn)).abs() < RANGE_EDGE_HIT_HALF_WIDTH
    {
        return Some(true);
    }
    if let Some(out) = timeline.out_point
        && (px - geometry.x(out)).abs() < RANGE_EDGE_HIT_HALF_WIDTH
    {
        return Some(false);
    }
    None
}

/// What the pointer at view `(x, y)` is on. `playhead` is where the playhead
/// is, in seconds.
///
/// In the ruler (`y < RULER_HEIGHT`) the playhead wins within 6 px, then the
/// marker under the pointer (latest by time first), then the in/out range's
/// edges within 5 px, then [`HitTarget::Ruler`] — the original's
/// `mouseDown` order (`TimelineCanvas.swift:544–558`). Over the tracks the
/// first clip in document order whose rectangle holds the point decides,
/// skipping clips on locked tracks: fade dots (top 17 px, fades set), the
/// edges (`min(7, max(2, width/4))`), an audio clip's gain line (3.5 px),
/// then the body (`TimelineCanvas.swift:414–446`). With no clip hit, the
/// lane: [`HitTarget::NewVideoTrack`], [`HitTarget::NewAudioTrack`],
/// [`HitTarget::TrackEmpty`], or [`HitTarget::Nothing`] in the divider and
/// below the last strip.
pub fn hit_test(
    geometry: &TimelineGeometry,
    timeline: &TimelineSnapshot,
    point: (f64, f64),
    playhead: f64,
) -> HitTarget {
    let (px, py) = point;
    if py < RULER_HEIGHT {
        if (px - geometry.x(playhead)).abs() <= PLAYHEAD_HIT_HALF_WIDTH {
            return HitTarget::Playhead;
        }
        if let Some(id) = marker_hit(geometry, timeline, px) {
            return HitTarget::Marker(id);
        }
        if let Some(is_in) = range_edge_hit(geometry, timeline, px) {
            return HitTarget::RangeEdge { is_in };
        }
        return HitTarget::Ruler;
    }
    if geometry.in_caption_row(py) {
        return HitTarget::CaptionRow;
    }
    if let Some((clip, zone)) = hit_clip(geometry, timeline, point) {
        return match zone {
            ClipZone::Body => HitTarget::Clip { clip },
            ClipZone::Head => HitTarget::ClipEdge {
                clip,
                edge: Edge::Head,
            },
            ClipZone::Tail => HitTarget::ClipEdge {
                clip,
                edge: Edge::Tail,
            },
            ClipZone::FadeIn => HitTarget::FadeHandle {
                clip,
                edge: Edge::Head,
            },
            ClipZone::FadeOut => HitTarget::FadeHandle {
                clip,
                edge: Edge::Tail,
            },
            ClipZone::Gain => HitTarget::GainLine { clip },
        };
    }
    let cy = py - RULER_HEIGHT + geometry.scroll_y;
    if cy < 0.0 {
        return HitTarget::Nothing;
    }
    if cy >= geometry.new_video_zone_y && cy < geometry.new_video_zone_y + NEW_TRACK_ZONE_HEIGHT {
        return HitTarget::NewVideoTrack;
    }
    if cy >= geometry.new_audio_zone_y && cy < geometry.new_audio_zone_y + NEW_TRACK_ZONE_HEIGHT {
        return HitTarget::NewAudioTrack;
    }
    match geometry.row_at(py) {
        Some(row) => match row.track {
            Some(track) => HitTarget::TrackEmpty { track },
            None => HitTarget::Nothing,
        },
        None => HitTarget::Nothing,
    }
}

/// Where a trim stands after one pointer move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrimStep {
    /// The time the edge would land at (snapped, and within the clip's limits).
    pub to: f64,
    /// The time it snapped to, when it did — cleared when a limit stopped the
    /// edge short of the snap (`if clamped == d { snapLine = snapTarget }`,
    /// `TimelineCanvas.swift:937`).
    pub snapped_to: Option<f64>,
    /// Whether a limit (the clip's minimum length or its source's end)
    /// stopped the edge short of the pointer.
    pub limited: bool,
}

/// The edit a finished trim applies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrimEdit {
    pub clip: ClipId,
    pub edge: Edge,
    /// The timeline time the edge moves to, for [`crate::Editor::trim`].
    pub to: f64,
}

/// How a trim drag behaves (original `TimelineCanvas.updateTrim`,
/// `TimelineCanvas.swift:911–1065`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrimKind {
    /// Plain trimming: the edge snaps to targets, the frame grid and then to
    /// what the clips allow — the clip's own length and source, and its
    /// neighbours on the same track (`Project.trimLimits`,
    /// `Project.swift:778–796`).
    #[default]
    Normal,
    /// Sticky edges (the timeline toolbar's Sticky toggle, `R`, the original's
    /// `updateStickyTrim`, `TimelineCanvas.swift:996–1065`): neighbours move
    /// out of the way instead of stopping the edge, so only the clip's own
    /// length and source limit apply; trimming the head keeps the clip's
    /// start where it is (content comes off the front) and everything
    /// touching its end follows it.
    ///
    /// P1 expresses the intent only: the clips carried along
    /// (`Project.carried`/`fits`/`trimBlockers`, `Project.swift:1033–1129`)
    /// are not part of [`TrimEdit`], and `Editor::trim` trims one clip's
    /// edge. `TrimDrag::update` still reports where the edge would land
    /// under the sticky limits, and `finish` / `finish_group` apply nothing
    /// in this mode, so no edit is half-applied.
    Sticky,
}

/// One trim drag, from mouse down to mouse up.
///
/// Every selected clip's same edge moves with it (as in the original and
/// Premiere, `TimelineCanvas.swift:619–625`); the step reports the grabbed
/// clip's edge and the edit carries the limits all the moving clips share.
#[derive(Clone, Debug)]
pub struct TrimDrag {
    clip: ClipId,
    edge: Edge,
    kind: TrimKind,
    /// Where the pointer went down, in seconds: the edge follows its movement.
    pointer_time: f64,
    /// Every clip whose same edge moves with the grabbed one, in snapshot
    /// order (the grabbed clip is always in it).
    group: Vec<ClipId>,
    /// The last computed move in seconds, shared by the group.
    delta: Option<f64>,
    /// The last step.
    step: Option<TrimStep>,
}

impl TrimDrag {
    /// Starts trimming `edge` of `clip`; `pointer_time` is where the mouse
    /// went down, so the edge follows the pointer's movement from there.
    pub fn begin(clip: ClipId, edge: Edge, pointer_time: f64) -> TrimDrag {
        TrimDrag {
            clip,
            edge,
            kind: TrimKind::Normal,
            pointer_time,
            group: vec![clip],
            delta: None,
            step: None,
        }
    }

    /// Starts a trim of a whole selection: `grabbed`'s `edge` leads, and the
    /// same edge of every clip in `group` (the unlocked, linked-expanded
    /// selection, as `TimelineCanvas.swift:623–624` builds it) moves with it.
    pub fn begin_group(
        group: &[ClipId],
        grabbed: ClipId,
        edge: Edge,
        pointer_time: f64,
    ) -> TrimDrag {
        let mut clips = Vec::with_capacity(group.len() + 1);
        if !group.contains(&grabbed) {
            clips.push(grabbed);
        }
        for id in group {
            if !clips.contains(id) {
                clips.push(*id);
            }
        }
        TrimDrag {
            clip: grabbed,
            edge,
            kind: TrimKind::Normal,
            pointer_time,
            group: clips,
            delta: None,
            step: None,
        }
    }

    /// Switches the drag's kind (see [`TrimKind`]); chain it after
    /// [`TrimDrag::begin`] / [`TrimDrag::begin_group`].
    pub fn with_kind(mut self, kind: TrimKind) -> TrimDrag {
        self.kind = kind;
        self
    }

    /// The grabbed clip.
    pub fn clip(&self) -> ClipId {
        self.clip
    }

    /// The edge being trimmed.
    pub fn edge(&self) -> Edge {
        self.edge
    }

    /// The drag's kind.
    pub fn kind(&self) -> TrimKind {
        self.kind
    }

    /// Every clip whose same edge moves with the grabbed one, in the order
    /// the drag was given them.
    pub fn group(&self) -> &[ClipId] {
        &self.group
    }

    /// Where the edge would be with the pointer at `pointer_time`, snapped
    /// to `snap_targets` and the `playhead` and limited to what the clips may
    /// do — with snapping on (off while ⌘ is held: call
    /// [`TrimDrag::update_with`]).
    pub fn update(
        &mut self,
        timeline: &TimelineSnapshot,
        geometry: &TimelineGeometry,
        pointer_time: f64,
        snap_targets: &[f64],
        playhead: f64,
    ) -> TrimStep {
        self.update_with(
            timeline,
            geometry,
            pointer_time,
            snap_targets,
            playhead,
            true,
        )
    }

    /// [`TrimDrag::update`] with the snapping switch the shell works out:
    /// the original's `snappingActive` is `model.snapping != ⌘ held`
    /// (`TimelineCanvas.swift:346–348`), so pass `false` to turn snapping
    /// off (⌘ held). With snapping off the edge still lands on the frame
    /// grid.
    #[allow(clippy::too_many_arguments)]
    pub fn update_with(
        &mut self,
        timeline: &TimelineSnapshot,
        geometry: &TimelineGeometry,
        pointer_time: f64,
        snap_targets: &[f64],
        playhead: f64,
        snapping: bool,
    ) -> TrimStep {
        let Some(grabbed) = timeline.clips.iter().find(|clip| clip.id == self.clip) else {
            // The grabbed clip is gone: forget any earlier move and step
            // too, so `finish` cannot hand back an unvalidated `to`.
            self.delta = None;
            self.step = None;
            return TrimStep {
                to: pointer_time,
                snapped_to: None,
                limited: true,
            };
        };
        let edge_time = match self.edge {
            Edge::Head => grabbed.start,
            Edge::Tail => grabbed.end(),
        };
        let mut d = pointer_time - self.pointer_time;
        let mut snapped_to = None;
        // Snapping: the targets (with the playhead) within 8 px, else the
        // frame grid (`TimelineCanvas.swift:924–929`).
        if snapping {
            let mut targets = snap_targets.to_vec();
            targets.push(playhead);
            if let Some((snapped, target)) =
                geometry.snap_within(edge_time + d, &targets, SNAP_PIXELS)
            {
                d = snapped - edge_time;
                snapped_to = Some(target);
            } else {
                d = snap_frame(timeline.fps, edge_time + d) - edge_time;
            }
        } else {
            d = snap_frame(timeline.fps, edge_time + d) - edge_time;
        }
        // Limits: every moving clip's range, intersected
        // (`TimelineCanvas.swift:930–936`).
        let ids: HashSet<ClipId> = self.group.iter().copied().collect();
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        for id in &self.group {
            let Some(clip) = timeline.clips.iter().find(|clip| clip.id == *id) else {
                continue;
            };
            let (clip_lo, clip_hi) = match self.kind {
                TrimKind::Normal => trim_limits(timeline, clip, self.edge, &ids),
                TrimKind::Sticky => sticky_trim_limits(timeline, clip, self.edge),
            };
            lo = lo.max(clip_lo);
            hi = hi.min(clip_hi);
        }
        let clamped = d.max(lo).min(lo.max(hi));
        let limited = clamped != d;
        if limited {
            snapped_to = None;
        }
        self.delta = Some(clamped);
        let step = TrimStep {
            to: edge_time + clamped,
            snapped_to,
            limited,
        };
        self.step = Some(step);
        step
    }

    /// Ends the drag: the grabbed clip's edit to apply, or `None` when the
    /// edge did not move (nothing to push on the undo stack) or the drag is
    /// sticky ([`TrimKind::Sticky`], not applied through [`TrimEdit`]).
    pub fn finish(self) -> Option<TrimEdit> {
        if self.kind != TrimKind::Normal {
            return None;
        }
        let delta = self.delta?;
        if delta == 0.0 {
            return None;
        }
        let step = self.step?;
        Some(TrimEdit {
            clip: self.clip,
            edge: self.edge,
            to: step.to,
        })
    }

    /// Ends a group drag: one edit per moving clip — the same `delta` on
    /// each clip's edge of the same side — in the drag's clip order. Empty
    /// when nothing moved or the drag is sticky.
    pub fn finish_group(self, timeline: &TimelineSnapshot) -> Vec<TrimEdit> {
        if self.kind != TrimKind::Normal {
            return Vec::new();
        }
        let Some(delta) = self.delta else {
            return Vec::new();
        };
        if delta == 0.0 {
            return Vec::new();
        }
        if !timeline.clips.iter().any(|clip| clip.id == self.clip) {
            // The grabbed clip disappeared after the last update: the
            // shared delta no longer describes a valid edit.
            return Vec::new();
        }
        let mut edits = Vec::with_capacity(self.group.len());
        for id in &self.group {
            let Some(clip) = timeline.clips.iter().find(|clip| clip.id == *id) else {
                continue;
            };
            let to = match self.edge {
                Edge::Head => clip.start + delta,
                Edge::Tail => clip.end() + delta,
            };
            edits.push(TrimEdit {
                clip: *id,
                edge: self.edge,
                to,
            });
        }
        edits
    }
}

/// Whether the clip plays through its footage, so speed and source limits
/// apply (original `Clip.playsSource`, `Project.swift:220`): video and audio
/// clips do, pictures, solids, titles and freeze frames don't. Decided from
/// the kind and the freeze flag, not from `source_limit`: a clip whose
/// library item is missing still plays a source (its head may not go before
/// source start, as `Project.trimHead` enforces), it just has no known
/// source end to limit the tail by.
fn plays_source(clip: &ClipRow) -> bool {
    clip.kind.uses_source() && !clip.frozen
}

/// Timeline seconds to play footage from `s0` to `s1` at the clip's speed
/// (original `Clip.timelineSpan(from:to:)`, `SpeedRamp.swift:167–170`,
/// linear branch — P1 has no ramps).
fn timeline_span(clip: &ClipRow, from: f64, to: f64) -> f64 {
    if clip.speed > 1e-9 {
        (to - from) / clip.speed
    } else {
        0.0
    }
}

/// The safety margin, in timeline seconds, the trim limits keep inside the
/// values `Project.trimHead`/`trimTail` accept: a drag's edge lands on
/// `clip.start + delta` / `clip.end() + delta` in floating point, so a bound
/// computed in another order can overshoot by an ulp (`source_time_at` just
/// below zero, a length a ulp under the minimum) and `Editor::trim` would
/// reject the drag's own edit.
const TRIM_MARGIN: f64 = 1e-9;

/// The shortest a clip may become (`Project.trimLimits`): a frame, never
/// less than [`MIN_CLIP`]. With no usable frame rate only [`MIN_CLIP`] applies.
fn min_duration(fps: f64) -> f64 {
    MIN_CLIP.max(frame_period(fps))
}

/// The largest delta a head trim may move right (the clip's shortest
/// length), kept [`TRIM_MARGIN`] inside the accepted length. A clip already
/// at the minimum cannot shrink at all.
fn shrink_hi(duration: f64, min_dur: f64) -> f64 {
    let raw = duration - min_dur;
    if raw > 0.0 {
        (raw - TRIM_MARGIN).max(0.0)
    } else {
        raw
    }
}

/// The smallest delta a tail trim may move left (the clip's shortest
/// length), kept [`TRIM_MARGIN`] inside the accepted length. A clip already
/// at the minimum cannot shrink at all.
fn shrink_lo(duration: f64, min_dur: f64) -> f64 {
    let raw = min_dur - duration;
    if raw < 0.0 {
        (raw + TRIM_MARGIN).min(0.0)
    } else {
        raw
    }
}

/// The smallest delta a head trim may move left so the source never runs
/// before its start (`Project.trimHead` rejects `source_time_at(to) < 0`),
/// leaving [`TRIM_MARGIN`] seconds of source at the head. Never above zero,
/// so an unmoved pointer stays an unmoved pointer.
fn head_source_lo(clip: &ClipRow) -> f64 {
    if clip.speed > 1e-9 {
        (-clip.source_start + TRIM_MARGIN).min(0.0) / clip.speed
    } else {
        -timeline_span(clip, 0.0, clip.source_start)
    }
}

/// The largest delta a tail trim may move right so the source never runs
/// past its limit, staying [`TRIM_MARGIN`] inside it; a clip with no room
/// left cannot grow. With no useful speed the linear span is zero, as
/// [`timeline_span`] says.
fn tail_source_hi(clip: &ClipRow, limit: f64) -> f64 {
    let raw = timeline_span(clip, clip.source_start, limit) - clip.duration;
    if clip.speed > 1e-9 && raw >= 0.0 {
        let safe = (limit - clip.source_start - TRIM_MARGIN) / clip.speed - clip.duration;
        safe.max(0.0)
    } else {
        raw
    }
}

/// The delta range a clip's edge may move in, plain trimming: the clip's
/// minimum length, its source's starts and ends, and its neighbours on the
/// same track (original `Project.trimLimits(_:left:excluding:)`,
/// `Project.swift:778–796`). `ids` are the clips moving together: a clip
/// doesn't limit another clip that moves with it. The source and minimum
/// length bounds keep [`TRIM_MARGIN`] inside what `Editor::trim` accepts.
fn trim_limits(
    timeline: &TimelineSnapshot,
    clip: &ClipRow,
    edge: Edge,
    ids: &HashSet<ClipId>,
) -> (f64, f64) {
    let min_dur = min_duration(timeline.fps);
    let end = clip.end();
    let others = || {
        timeline
            .clips
            .iter()
            .filter(move |other| other.track == clip.track && !ids.contains(&other.id))
    };
    match edge {
        Edge::Head => {
            let prev_end = others()
                .filter(|other| other.end() <= clip.start + 1e-6)
                .map(|other| other.end())
                .fold(None, |best: Option<f64>, end| {
                    Some(best.map_or(end, |b| b.max(end)))
                })
                .unwrap_or(0.0);
            let mut lo = prev_end - clip.start;
            if plays_source(clip) {
                lo = lo.max(head_source_lo(clip));
            }
            let hi = shrink_hi(clip.duration, min_dur);
            (lo.min(hi), hi)
        }
        Edge::Tail => {
            let next_start = others()
                .filter(|other| other.start >= end - 1e-6)
                .map(|other| other.start)
                .fold(f64::INFINITY, f64::min);
            let mut hi = next_start - end;
            if let Some(limit) = clip.source_limit {
                hi = hi.min(tail_source_hi(clip, limit));
            }
            let lo = shrink_lo(clip.duration, min_dur);
            (lo, hi.max(lo))
        }
    }
}

/// The delta range a clip's edge may move in with sticky edges: only its own
/// length and source limit; neighbours are carried along instead of stopping
/// it (original `TimelineCanvas.updateStickyTrim`, `TimelineCanvas.swift:1010–1020`).
fn sticky_trim_limits(timeline: &TimelineSnapshot, clip: &ClipRow, edge: Edge) -> (f64, f64) {
    let min_dur = min_duration(timeline.fps);
    match edge {
        Edge::Head => {
            let mut lo = f64::NEG_INFINITY;
            if plays_source(clip) {
                lo = lo.max(head_source_lo(clip));
            }
            let hi = shrink_hi(clip.duration, min_dur);
            (lo, hi)
        }
        Edge::Tail => {
            let mut hi = f64::INFINITY;
            if let Some(limit) = clip.source_limit {
                hi = hi.min(tail_source_hi(clip, limit));
            }
            let lo = shrink_lo(clip.duration, min_dur);
            (lo, hi)
        }
    }
}

/// Expands `ids` to include everything sharing their link group (original
/// `Project.linked`, `Project.swift:718–722`). `order` yields every clip's
/// `(id, link)` in display/document order; the result is in that order and
/// without duplicates, whether or not the ids in `ids` are.
pub(crate) fn linked_in_order(
    order: impl Iterator<Item = (ClipId, Option<ClipId>)>,
    ids: &[ClipId],
) -> Vec<ClipId> {
    let order: Vec<(ClipId, Option<ClipId>)> = order.collect();
    let links: HashSet<ClipId> = order
        .iter()
        .filter(|(id, _)| ids.contains(id))
        .filter_map(|(_, link)| *link)
        .collect();
    let mut out: Vec<ClipId> = Vec::with_capacity(order.len());
    for (id, link) in order {
        if (ids.contains(&id) || link.is_some_and(|link| links.contains(&link)))
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}

/// Drops the ids on locked tracks (original `Project.unlocked`,
/// `Project.swift:685–689`), keeping `order`'s (display/document) order and
/// dropping duplicates. `is_locked` answers whether a track is locked.
pub(crate) fn unlocked_in_order(
    order: impl Iterator<Item = (ClipId, TrackId)>,
    is_locked: impl Fn(TrackId) -> bool,
    ids: &[ClipId],
) -> Vec<ClipId> {
    let mut out: Vec<ClipId> = Vec::new();
    for (id, track) in order {
        if ids.contains(&id) && !is_locked(track) && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Expands clip ids to everything linked to them: the clips themselves and
/// every clip sharing their link group (`Project.linked`, `Project.swift:718–722`),
/// in snapshot order and without duplicates.
fn linked(timeline: &TimelineSnapshot, clips: &[ClipId]) -> Vec<ClipId> {
    linked_in_order(
        timeline.clips.iter().map(|clip| (clip.id, clip.link)),
        clips,
    )
}

/// The clips a selection of `clips` really means: them, what's linked to
/// them, less anything on a locked track (original
/// `project.unlocked(project.linked(ids))`, `Project.swift:685–689,718–722`).
/// Order is the snapshot's.
pub fn selectable_group(timeline: &TimelineSnapshot, clips: &[ClipId]) -> Vec<ClipId> {
    let linked = linked(timeline, clips);
    unlocked_in_order(
        timeline.clips.iter().map(|clip| (clip.id, clip.track)),
        |track| track_locked(timeline, track),
        &linked,
    )
}

/// Applies a click on `clip` to `selection`: plain, the clip and its linked
/// partners replace the selection — unless the clip is already in the
/// selection, which a plain click leaves alone so a multi-selection can be
/// dragged; with `extend` (⇧), the group is added or, if already in, taken
/// out (`TimelineCanvas.swift:606–618`). Nothing happens on a locked track
/// or for a clip not in the timeline.
pub fn apply_click(
    timeline: &TimelineSnapshot,
    clip: ClipId,
    extend: bool,
    selection: &mut Vec<ClipId>,
) {
    let Some(row) = timeline.clips.iter().find(|row| row.id == clip) else {
        return;
    };
    if track_locked(timeline, row.track) {
        return;
    }
    let group = selectable_group(timeline, &[clip]);
    if extend {
        if selection.contains(&clip) {
            selection.retain(|id| !group.contains(id));
        } else {
            for id in group {
                if !selection.contains(&id) {
                    selection.push(id);
                }
            }
        }
    } else if !selection.contains(&clip) {
        *selection = group;
    }
}

/// A drag from empty track space over the rectangle `(a, b)` (view pixels):
/// the clips it touches, added to `base` (⇧ extends) or replacing it.
///
/// The original (`TimelineCanvas.swift:720–740`) boxes the content between
/// the drag's start and the pointer, takes every clip on an unlocked track
/// whose rectangle the box intersects (`CGRect.intersects`: a positive
/// overlap), then expands the result to its linked partners and drops what
/// is on locked tracks — `unlocked(linked(ids))`. Order is the snapshot's.
pub fn marquee(
    timeline: &TimelineSnapshot,
    geometry: &TimelineGeometry,
    a: (f64, f64),
    b: (f64, f64),
    base: &[ClipId],
    extend: bool,
) -> Vec<ClipId> {
    let box_rect = Rect {
        x: a.0.min(b.0),
        y: a.1.min(b.1),
        width: (a.0 - b.0).abs(),
        height: (a.1 - b.1).abs(),
    };
    let mut ids: Vec<ClipId> = if extend { base.to_vec() } else { Vec::new() };
    for clip in &timeline.clips {
        if track_locked(timeline, clip.track) {
            continue;
        }
        if let Some(rect) = geometry.clip_rect(clip)
            && rect.intersects(&box_rect)
            && !ids.contains(&clip.id)
        {
            ids.push(clip.id);
        }
    }
    selectable_group(timeline, &ids)
}

/// Drops the selection's clips that are gone, after an edit or an undo.
pub fn retain_existing(timeline: &TimelineSnapshot, selection: &mut Vec<ClipId>) {
    let live: HashSet<ClipId> = timeline.clips.iter().map(|clip| clip.id).collect();
    selection.retain(|id| live.contains(id));
    let mut seen = HashSet::new();
    selection.retain(|id| seen.insert(*id));
}

/// Where the cut tool would cut if clicked at view `point`: the clip under
/// the pointer and the time to split it at — the original's cut hover
/// (`TimelineCanvas.updateHover`, `TimelineCanvas.swift:500–511`).
///
/// The clip is whichever `hit(at:)` finds (any zone of an unlocked clip);
/// the time is the pointer's time, snapped within 6 px to the other clips'
/// edges, the markers, the in/out points and the playhead, or else the frame
/// grid. `None` when no clip is under the pointer or the time is within
/// half a frame of the clip's start or end (`minDur = 0.5 / fps`). Snapping
/// is on; for ⌘ held call [`cut_at_with`].
///
/// A click with a result calls `Editor::split(clip, at)` (the original's
/// `model.split(clip:at:)`, `EditorModel.swift:2316`), which also splits
/// the clip's linked partner.
pub fn cut_at(
    timeline: &TimelineSnapshot,
    geometry: &TimelineGeometry,
    point: (f64, f64),
    playhead: f64,
) -> Option<(ClipId, f64)> {
    cut_at_with(timeline, geometry, point, playhead, true)
}

/// [`cut_at`] with snapping switched the way the shell works it out (the
/// original's `snappingActive`, `TimelineCanvas.swift:346–348`: snapping on
/// and ⌘ not held); with `snapping` false the blade still lands on the frame
/// grid.
pub fn cut_at_with(
    timeline: &TimelineSnapshot,
    geometry: &TimelineGeometry,
    point: (f64, f64),
    playhead: f64,
    snapping: bool,
) -> Option<(ClipId, f64)> {
    let (clip, _) = hit_clip(geometry, timeline, point)?;
    let clip = timeline.clips.iter().find(|row| row.id == clip)?;
    let mut t = geometry.time(point.0);
    if snapping {
        let mut others = snap_targets(timeline, &[clip.id]);
        others.push(playhead);
        if let Some((snapped, _)) = geometry.snap_within(t, &others, FINE_SNAP_PIXELS) {
            t = snapped;
        } else {
            t = snap_frame(timeline.fps, t);
        }
    } else {
        t = snap_frame(timeline.fps, t);
    }
    let min_dur = half_frame(timeline.fps);
    if t > clip.start + min_dur && t < clip.end() - min_dur {
        Some((clip.id, t))
    } else {
        None
    }
}

/// The playhead time for the pointer at view x while dragging in the ruler:
/// the original's `scrub(to:)` (`TimelineCanvas.swift:809–816`) and
/// `EditorModel.scrub(to:)` (`EditorModel.swift:1381–1388`).
///
/// The pointer's time is clamped at zero, snapped within 6 px to the
/// timeline's snap targets (`Project.snapTargets`: zero, markers, the in/out
/// points and every clip's edges — the original excludes nothing when
/// scrubbing), or else to the frame grid, and then rounded to the nearest
/// frame (the original snaps to the frame after the snap too).
///
/// The original only scrubs from the ruler: pressing or dragging over empty
/// track space boxes a selection (`TimelineCanvas.swift:599–604`), and the
/// playhead line in the tracks is not a hit target. `snapping` is the
/// original's `snappingActive` (snapping on and ⌘ not held): with snapping
/// off only the frame grid applies.
pub fn scrub_time(
    timeline: &TimelineSnapshot,
    geometry: &TimelineGeometry,
    x: f64,
    snapping: bool,
) -> f64 {
    let mut t = geometry.time(x).max(0.0);
    if snapping {
        let targets = snap_targets(timeline, &[]);
        if let Some((snapped, _)) = geometry.snap_within(t, &targets, FINE_SNAP_PIXELS) {
            t = snapped;
        }
    }
    let frame = snap_frame(timeline.fps, t);
    if frame < 0.0 { 0.0 } else { frame }
}
