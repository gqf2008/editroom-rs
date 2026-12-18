//! The rules of working on the timeline directly: where things are drawn,
//! what the pointer is on, what a trim drag does, what a click selects.
//!
//! **Contract (skeleton — implemented by the next team member).** Everything
//! here is pure functions over a [`TimelineSnapshot`] and a
//! [`TimelineGeometry`]; nothing calls into the editor. A view keeps the
//! geometry, rebuilds it when the snapshot changes, and asks these functions
//! on mouse events. The conventions and numbers are the original's
//! (`UI/TimelineLayout.swift`, `UI/TimelineCanvas.swift`).
//!
//! What is here to stay (the signatures) and what remains to be written
//! (the bodies that say so):
//!
//! - [`TimelineGeometry`] — built by [`TimelineGeometry::for_timeline`] —
//!   and its time ↔ x conversions are done.
//! - [`hit_test`] returns what the pointer is on ([`HitTarget`]); order of
//!   precedence as in the original (`TimelineCanvas.hit`, :414): markers and
//!   range edges in the ruler, the playhead, then clip fade dots, trim
//!   edges, the gain line of an audio clip, the clip body; clips on locked
//!   tracks are never hit.
//! - [`TrimDrag`] is the state machine of one trim: begin on mouse down,
//!   [`TrimDrag::update`] on each drag, [`TrimDrag::finish`] on mouse up
//!   hands back the edit to apply (or `None` when it didn't move). The
//!   target time snaps (to other clips' edges, the playhead, markers —
//!   within [`SNAP_PIXELS`], off while ⌘ is held) or to the frame grid, then
//!   is limited to what the clip's source allows (`Project::trimLimits` in
//!   the original). Sticky edges (the original's `updateStickyTrim`) are a
//!   later step.
//! - Selection: a click selects the clip **and what's linked to it**; clips
//!   on locked tracks can't be selected ([`apply_click`], [`selectable_group`]).

use std::collections::HashSet;

use editroom_project::{ClipId, TrackId, TrackKind};

use crate::timeline_map::{ClipRow, TimelineSnapshot};
use crate::{Edge, MarkerId};

/// Fewest and most pixels a second may be shown at (`TimelineViewState.minPPS`/`maxPPS`).
pub const MIN_PIXELS_PER_SECOND: f64 = 0.05;
pub const MAX_PIXELS_PER_SECOND: f64 = 2400.0;

/// Pixels per second a new timeline starts at.
pub const DEFAULT_PIXELS_PER_SECOND: f64 = 80.0;

/// The ruler's height (`TimelineLayout.ruler`).
pub const RULER_HEIGHT: f64 = 26.0;

/// The strips above the video tracks and below the audio tracks that drop
/// a clip on to make a new track (`TimelineLayout.zone`).
pub const NEW_TRACK_ZONE_HEIGHT: f64 = 26.0;

/// The strip between the video and the audio tracks (`TimelineLayout.divider`).
pub const VIDEO_AUDIO_DIVIDER_HEIGHT: f64 = 9.0;

/// The gap under every track row (`TimelineLayout.gap`).
pub const ROW_GAP: f64 = 1.0;

/// A track row's default height, and its range (`TimelineViewState.rowHeight`, `rowRange`).
pub const DEFAULT_ROW_HEIGHT: f64 = 62.0;
pub const MIN_ROW_HEIGHT: f64 = 30.0;
pub const MAX_ROW_HEIGHT: f64 = 110.0;

/// How close, in pixels, a dragged edge must come to something to snap to it
/// (`TimelineCanvas.snap(…, pixels: 8)`).
pub const SNAP_PIXELS: f64 = 8.0;

/// A rectangle in view pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    /// Whether the rectangle contains the point (edges included).
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }
}

/// One track's row: where it is, and which track it is. `track` is `None`
/// for the strips that make a new track.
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
    /// Every track row in display order (Vn … V1, A1 … An).
    pub rows: Vec<RowGeometry>,
    /// The "drop here for a new video track" strip (content pixels).
    pub new_video_zone_y: f64,
    /// The "drop here for a new audio track" strip (content pixels).
    pub new_audio_zone_y: f64,
    /// How tall the whole content is, for the scroll bar.
    pub content_height: f64,
}

impl TimelineGeometry {
    /// Lays the snapshot's tracks out at `pixels_per_second` and
    /// `row_height`, unscrolled — the original's `TimelineLayout(project:rowHeight:)`.
    pub fn for_timeline(
        timeline: &TimelineSnapshot,
        pixels_per_second: f64,
        row_height: f64,
    ) -> TimelineGeometry {
        let _ = (timeline, pixels_per_second, row_height);
        TimelineGeometry {
            pixels_per_second: 0.0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            rows: Vec::new(),
            new_video_zone_y: 0.0,
            new_audio_zone_y: 0.0,
            content_height: 0.0,
        }
    }

    /// The view x of timeline time `t`.
    pub fn x(&self, t: f64) -> f64 {
        t * self.pixels_per_second - self.scroll_x
    }

    /// The timeline time at view x.
    pub fn time(&self, x: f64) -> f64 {
        (x + self.scroll_x) / self.pixels_per_second
    }

    /// The row under view y, if the pointer is on one.
    pub fn row_at(&self, y: f64) -> Option<&RowGeometry> {
        let _ = y;
        None
    }

    /// Where a clip is drawn, in view pixels.
    pub fn clip_rect(&self, clip: &ClipRow) -> Option<Rect> {
        let _ = clip;
        None
    }

    /// Nearest `t` to snap to among `targets`, when one is within
    /// [`SNAP_PIXELS`]; returns the time and the target it snapped to.
    pub fn snap(&self, t: f64, targets: &[f64]) -> Option<(f64, f64)> {
        let _ = (t, targets);
        None
    }
}

/// What the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    /// The ruler away from its handles: dragging scrubs the playhead.
    Ruler,
    /// The playhead's line, in the ruler or the tracks.
    Playhead,
    /// A marker's flag.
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
    /// A clip's left or right edge: a drag trims.
    ClipEdge { clip: ClipId, edge: Edge },
    /// The dot joining a clip to its linked partner (a drag moves both).
    ClipLinkDot { clip: ClipId },
    /// A fade-in or fade-out handle (shown only once the fade is set).
    FadeHandle { clip: ClipId, edge: Edge },
    /// The level line of an audio clip (a drag changes its gain).
    GainLine { clip: ClipId },
    /// Below every track, or outside.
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
            | HitTarget::Nothing => None,
        }
    }
}

/// What the pointer at view `(x, y)` is on. `playhead` is where the playhead
/// is, in seconds: near it, the playhead wins over markers and the ruler.
pub fn hit_test(
    geometry: &TimelineGeometry,
    timeline: &TimelineSnapshot,
    point: (f64, f64),
    playhead: f64,
) -> HitTarget {
    let _ = (geometry, timeline, point, playhead);
    HitTarget::Nothing
}

/// Where a trim stands after one pointer move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrimStep {
    /// The time the edge would land at (snapped, and within the clip's limits).
    pub to: f64,
    /// The time it snapped to, when it did.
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

/// One trim drag, from mouse down to mouse up.
///
/// Every selected clip's same edge moves with it (as in the original and
/// Premiere); the step reports the grabbed clip's edge and the edit carries
/// the limits all the moving clips share.
#[derive(Clone, Debug)]
pub struct TrimDrag {
    clip: ClipId,
    edge: Edge,
}

impl TrimDrag {
    /// Starts trimming `edge` of `clip`; `pointer_time` is where the mouse
    /// went down, so the edge follows the pointer's movement from there.
    pub fn begin(clip: ClipId, edge: Edge, pointer_time: f64) -> TrimDrag {
        let _ = pointer_time;
        TrimDrag { clip, edge }
    }

    /// The grabbed clip.
    pub fn clip(&self) -> ClipId {
        self.clip
    }

    /// The edge being trimmed.
    pub fn edge(&self) -> Edge {
        self.edge
    }

    /// Where the edge would be with the pointer at `pointer_time`, snapped
    /// to `snap_targets` and limited to what the clips may do.
    pub fn update(
        &mut self,
        timeline: &TimelineSnapshot,
        geometry: &TimelineGeometry,
        pointer_time: f64,
        snap_targets: &[f64],
        playhead: f64,
    ) -> TrimStep {
        let _ = (timeline, geometry, snap_targets, playhead);
        TrimStep {
            to: pointer_time,
            snapped_to: None,
            limited: false,
        }
    }

    /// Ends the drag: the edit to apply, or `None` when the edge did not
    /// move (nothing to push on the undo stack).
    pub fn finish(self) -> Option<TrimEdit> {
        None
    }
}

/// The clips a selection of `clips` really means: them, what's linked to
/// them, less anything on a locked track (original
/// `project.unlocked(project.linked(ids))`). Order is the snapshot's.
pub fn selectable_group(timeline: &TimelineSnapshot, clips: &[ClipId]) -> Vec<ClipId> {
    let _ = (timeline, clips);
    Vec::new()
}

/// Applies a click on `clip` to `selection`: plain, the clip and its linked
/// partners replace the selection; with `extend` (⇧), the group is added or,
/// if already in, taken out. Nothing happens on a locked track.
pub fn apply_click(
    timeline: &TimelineSnapshot,
    clip: ClipId,
    extend: bool,
    selection: &mut Vec<ClipId>,
) {
    let _ = (timeline, clip, extend, selection);
}

/// A drag from empty track space over the rectangle `(a, b)` (view pixels):
/// the clips it touches, added to `base` (⇧ extends) or replacing it.
pub fn marquee(
    timeline: &TimelineSnapshot,
    geometry: &TimelineGeometry,
    a: (f64, f64),
    b: (f64, f64),
    base: &[ClipId],
    extend: bool,
) -> Vec<ClipId> {
    let _ = (timeline, geometry, a, b, base, extend);
    Vec::new()
}

/// Drops the selection's clips that are gone, after an edit or an undo.
pub fn retain_existing(timeline: &TimelineSnapshot, selection: &mut Vec<ClipId>) {
    let live: HashSet<ClipId> = timeline.clips.iter().map(|clip| clip.id).collect();
    selection.retain(|id| live.contains(id));
    let mut seen = HashSet::new();
    selection.retain(|id| seen.insert(*id));
}
