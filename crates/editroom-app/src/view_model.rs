//! What the UI draws — plain data, no GPUI types except the images it paints.
//!
//! This is the seam for the real crates: `Backend` (see `backend.rs`) hands
//! these over, and once `editroom-project` / `editroom-media` land, a
//! `backend/real.rs` maps their types onto this one. Nothing in `view_model.rs`
//! mentions those crates, so the views can be built against stubs first.

use std::sync::Arc;

use gpui::RenderImage;

/// A media item's identity in the library.
pub type LibraryItemId = u64;
/// A clip's identity on the timeline.
pub type ClipId = u64;
/// A track's identity.
pub type TrackId = u64;
/// A marker's identity.
pub type MarkerId = u64;

/// Times are `f64` seconds everywhere: the timeline's zoom and hit tests are
/// pixel math on seconds, and the transport formats to timecode for display.
pub type Seconds = f64;

// ---- library ----------------------------------------------------------------

/// One row of the Media panel (`LibraryView`'s item): thumb, name,
/// `0:42 · 3840×2160`, an audio glyph instead of a picture for sound.
#[derive(Clone)]
#[allow(dead_code)]
pub struct LibraryItemView {
    pub id: LibraryItemId,
    pub name: String,
    pub duration: Seconds,
    /// Source pixels; 0×0 for audio-only items.
    pub width: u32,
    pub height: u32,
    pub audio_only: bool,
    /// The file the library item points at is gone from disk.
    pub offline: bool,
    pub selected: bool,
    /// The tile's picture, already rendered (backend generates and caches).
    pub thumb: Option<Arc<RenderImage>>,
    /// A white position line across the thumb while skimming (mock: `.scrub`).
    pub scrub: Option<f32>,
}

// ---- timeline ---------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrackKind {
    Video,
    Audio,
}

/// One track row (header + lane). Draw order: V2, V1 above the divider, then
/// A1, A2 (TimelineLayout.init: video tracks reversed, audio in order).
#[derive(Clone)]
#[allow(dead_code)]
pub struct TrackView {
    pub id: TrackId,
    pub kind: TrackKind,
    /// "V1", "A2"…
    pub label: String,
    /// Video: an eye. Audio: mute and solo.
    pub hidden: bool,
    pub locked: bool,
    pub muted: bool,
    pub solo: bool,
    /// Track gain, shown in the pill and drawn as the level meter.
    pub gain_db: f32,
    /// "ducks under A1" arrow beside the label.
    pub ducks_under: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClipKind {
    Video,
    Audio,
    Text,
}

impl ClipKind {
    #[allow(dead_code)]
    pub fn is_audio(self) -> bool {
        self == ClipKind::Audio
    }
}

/// Loudness peaks of an audio clip, mirrored around the centre line when
/// drawn (`drawWaveform`, TimelineCanvas.swift:2279–2360, and the mock's
/// "Mirrored waveforms"). Normalised 0…1; roughly `peaks_per_second` values.
#[derive(Clone)]
pub struct Waveform {
    pub peaks: Vec<f32>,
    pub peaks_per_second: f64,
}

/// One clip block on the timeline (`drawClip`'s inputs).
#[derive(Clone)]
#[allow(dead_code)]
pub struct ClipView {
    pub id: ClipId,
    /// Index into `TimelineView::tracks`.
    pub track: usize,
    pub kind: ClipKind,
    /// The label top-left ("Golden hour", "Ridge walk · 200%").
    pub name: String,
    /// Dim suffix after the name ("ducks under A1").
    pub note: Option<String>,
    pub start: Seconds,
    pub duration: Seconds,
    /// Speed shown in the label ("· 200%"); None means 100%.
    pub speed_percent: Option<u32>,
    /// A crossfade into this clip, in seconds; the lanes draw the hatched
    /// block over the cut (mock `.xfade`, TimelineCanvas's transition span).
    pub transition_in: Option<f32>,
    /// Track gain shown after the name on audio clips ("−16.0 dB").
    pub gain_db: f32,
    /// Fade handles, in seconds (the diagonal lines + corner dots).
    pub fade_in: f32,
    pub fade_out: f32,
    /// An offline clip: hatched block, no media behind it.
    pub offline: bool,
    /// A grade dot after the name ("● Graded").
    pub graded: bool,
    /// Width of one filmstrip frame in points (source aspect at row height).
    pub tile_w: f32,
    pub selected: bool,
    /// The linked clip (a video and its own sound).
    pub linked: Option<ClipId>,
    /// Which library item the clip shows (its thumb drives the filmstrip).
    pub source: Option<LibraryItemId>,
    /// Filmstrip frames (video), already rendered; the canvas cycles them.
    pub film_tiles: Option<Arc<[Arc<RenderImage>]>>,
    /// Waveform peaks (audio).
    pub waveform: Option<Arc<Waveform>>,
    /// The V2 title's overlay text drawn into the viewer while over this clip.
    pub title_text: Option<String>,
}

/// A coloured flag on the ruler with a faint line down through the tracks.
#[derive(Clone)]
#[allow(dead_code)]
pub struct MarkerView {
    pub id: MarkerId,
    pub time: Seconds,
    pub name: String,
    /// Palette hex of the flag (marker tints).
    pub color: u32,
}

/// The whole timeline the panel draws.
#[derive(Clone)]
pub struct TimelineView {
    pub tracks: Vec<TrackView>,
    pub clips: Vec<ClipView>,
    pub markers: Vec<MarkerView>,
    /// End of the last clip, for the ruler's extent and the scrollbars.
    pub duration: Seconds,
}

impl TimelineView {
    /// Index of the divider row (the 9pt band between video and audio).
    #[allow(dead_code)]
    pub fn video_count(&self) -> usize {
        self.tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .count()
    }

    #[allow(dead_code)]
    pub fn clip(&self, id: ClipId) -> Option<&ClipView> {
        self.clips.iter().find(|c| c.id == id)
    }
}

// ---- transport & inspector --------------------------------------------------

/// What the transport bar and viewer show.
#[derive(Clone)]
pub struct TransportState {
    /// The playhead (viewer + timeline draw it from this).
    pub position: Seconds,
    /// Total length ("00:01:24:15").
    pub duration: Seconds,
    pub fps: f64,
    pub playing: bool,
    /// The composed frame to show in the viewer, if one is ready.
    pub frame: Option<Arc<RenderImage>>,
    /// Text the current title clip burns into the picture ("The Coast").
    pub overlay_text: Option<String>,
    /// Loop on: the transport's repeat icon lights.
    pub loop_on: bool,
}

/// The inspector's numbers for the picked clip. Stage A draws them; the knobs
/// are live from here but nothing edits them yet.
#[derive(Clone)]
#[allow(dead_code)]
pub struct InspectorState {
    /// The header: clip name, track + range.
    pub clip_name: String,
    pub header_kind: ClipKind,
    pub track_label: String,
    pub range_start: Seconds,
    pub range_end: Seconds,
    /// PLAYBACK.
    pub speed_percent: u32,
    pub gain_db: f32,
    /// Speed slider needle, 0…1 (mock: 58%).
    pub speed_needle: f32,
    pub gain_needle: f32,
    /// TRANSFORM.
    pub scale: i32,
    pub x: i32,
    pub y: i32,
    /// COLOR wheel knobs, 0…1 each (SHADOWS, MID, HIGHLIGHTS).
    pub wheel_shadows: (f32, f32),
    pub wheel_mid: (f32, f32),
    pub wheel_highlights: (f32, f32),
    /// TRANSITIONS: a dot marks a transition waiting to be set.
    pub has_transition_dot: bool,
    /// Selected clip ids, for the empty-sequence fallback.
    pub selection_empty: bool,
    /// VIDEO FADE readouts, in seconds, from the selected video clip.
    pub fade_in: f32,
    pub fade_out: f32,
    /// AUDIO FADE readouts, in seconds, from the selected audio clip (or the
    /// linked audio twin of the selected video clip); 0 when there is none.
    pub audio_fade_in: f32,
    pub audio_fade_out: f32,
    /// GRADE's Exposure readout ("+0.00").
    pub grade_exposure: f32,
}

/// The background export job's state, as the export panel draws it.
#[derive(Clone)]
#[allow(dead_code)]
pub struct ExportView {
    /// The file being written.
    pub output: String,
    /// 0.0 … 1.0.
    pub progress: f64,
    pub phase: ExportPhase,
}

#[derive(Clone, PartialEq)]
#[allow(dead_code)]
pub enum ExportPhase {
    Running,
    Done(String),
    Failed(String),
}

/// Everything the UI draws in one pull.
#[derive(Clone)]
#[allow(dead_code)]
pub struct WorkspaceView {
    /// The project's name and save state; the title bar shows them for an
    /// editor-backed project (the demo shell keeps the app name).
    pub project_name: String,
    pub saved: bool,
    /// True when the snapshot is an editable `Editor` session.
    pub editable: bool,
    pub empty: bool,
    /// True once the background decodes have landed and the viewer frame
    /// for the current playhead is in place (capture waits for it).
    pub ready: bool,
    /// How many decode/probe calls failed since startup (each one was logged
    /// to stderr). The capture path refuses to report success when non-zero.
    pub decode_failures: usize,
    pub library: Vec<LibraryItemView>,
    pub timeline: TimelineView,
    pub transport: TransportState,
    pub inspector: InspectorState,
    /// The export job in flight or just finished, when there is one.
    pub export: Option<ExportView>,
    /// An error the backend wants on the status line (import, playback,
    /// export); `None` when there is nothing to report.
    pub status: Option<String>,
}
